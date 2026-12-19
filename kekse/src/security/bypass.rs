use std::sync::Arc;

use chrono::Utc;

use crate::bot::{
    apply_guild_theme, check_invoker_admin_or_owner, has_permission, invoker_id,
    is_valid_snowflake, reply_ephemeral, truncate_runes, DiscordClient, DiscordError, Embed,
    EmbedField, Interaction, InteractionResponse, InteractionResponseData, InteractionResponseType,
    ModAuditEntry, ModAuditLogger, Permissions, DEFAULT_EMBED_COLOR, EPHEMERAL_FLAG,
};
use crate::store::{
    BypassScope, BypassTargetKind, GuildRepo, SecurityRepo, StoreError, WhitelistEntry,
};

#[derive(Clone)]
pub struct BypassService {
    security: Arc<SecurityRepo>,
    guilds: Option<Arc<GuildRepo>>,
    audit: Option<Arc<dyn ModAuditLogger>>,
    default_embed_color: u32,
}

impl std::fmt::Debug for BypassService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BypassService").finish_non_exhaustive()
    }
}

impl BypassService {
    pub fn new(security: Arc<SecurityRepo>) -> Self {
        Self {
            security,
            guilds: None,
            audit: None,
            default_embed_color: DEFAULT_EMBED_COLOR,
        }
    }

    pub fn with_deps(
        security: Arc<SecurityRepo>,
        guilds: Option<Arc<GuildRepo>>,
        audit: Option<Arc<dyn ModAuditLogger>>,
    ) -> Self {
        Self {
            security,
            guilds,
            audit,
            default_embed_color: DEFAULT_EMBED_COLOR,
        }
    }

    pub fn with_embed_color(mut self, default_embed_color: u32) -> Self {
        self.default_embed_color = default_embed_color;
        self
    }

    pub async fn is_bypassed(
        &self,
        guild_id: &str,
        channel_id: &str,
        user_id: &str,
        member_roles: &[String],
        scope: BypassScope,
    ) -> Result<bool, StoreError> {
        if guild_id.is_empty() {
            return Ok(false);
        }
        self.security
            .is_bypassed(guild_id, channel_id, user_id, member_roles, scope.as_str())
            .await
    }

    pub async fn add_entry(
        &self,
        guild_id: &str,
        target_kind: BypassTargetKind,
        target_id: &str,
        scope: BypassScope,
        added_by: &str,
    ) -> Result<WhitelistEntry, String> {
        let clean_id = parse_target_id(target_id)?;
        if target_kind == BypassTargetKind::Role && clean_id == guild_id {
            return Err("Cannot add @everyone role to bypass list.".to_string());
        }

        let entry = WhitelistEntry {
            guild_id: guild_id.to_string(),
            target_kind: target_kind.as_str().to_string(),
            target_id: clean_id,
            scope: scope.as_str().to_string(),
            added_by: added_by.to_string(),
            created_at_ms: Utc::now().timestamp_millis(),
        };

        self.security
            .add_whitelist(entry.clone())
            .await
            .map_err(|e| format!("Failed to save bypass entry: {e}"))?;

        Ok(entry)
    }

    pub async fn remove_entry(
        &self,
        guild_id: &str,
        target_kind: BypassTargetKind,
        target_id: &str,
        scope: BypassScope,
    ) -> Result<bool, String> {
        let clean_id = parse_target_id(target_id)?;
        self.security
            .remove_whitelist(guild_id, target_kind.as_str(), &clean_id, scope.as_str())
            .await
            .map_err(|e| format!("Failed to remove bypass entry: {e}"))
    }

    pub async fn list_entries(
        &self,
        guild_id: &str,
        scope_filter: Option<BypassScope>,
    ) -> Result<Vec<WhitelistEntry>, String> {
        let mut entries = self
            .security
            .list_whitelist(guild_id)
            .await
            .map_err(|e| format!("Failed to list bypass entries: {e}"))?;
        if let Some(scope) = scope_filter {
            entries.retain(|e| e.scope == scope.as_str());
        }
        Ok(entries)
    }

    pub async fn handle_bypass_command(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        if interaction.guild_id.is_empty() {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "This command can only be used inside a server.",
            )
            .await;
            return;
        }
        let Some(data) = interaction.application_command_data() else {
            return;
        };

        let actor_id = invoker_id(&interaction);
        let Some((sub_name, sub_opts)) = data.subcommand() else {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "Please specify a subcommand: `add`, `remove`, or `list`.",
            )
            .await;
            return;
        };

        match sub_name {
            "list" => {
                if !self
                    .has_scope_permission(
                        client.as_ref(),
                        &interaction,
                        &actor_id,
                        Permissions::MANAGE_GUILD,
                    )
                    .await
                {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        "You need Manage Server permission to view bypass entries.",
                    )
                    .await;
                    return;
                }

                let scope_filter = match get_str_opt(sub_opts, "scope") {
                    Some(raw) if !raw.trim().is_empty() => match BypassScope::from_str_opt(raw) {
                        Some(s) => Some(s),
                        None => {
                            reply_ephemeral(
                                client.as_ref(),
                                &interaction,
                                &format!("Invalid bypass scope `{raw}`."),
                            )
                            .await;
                            return;
                        }
                    },
                    _ => None,
                };

                match self.list_entries(&interaction.guild_id, scope_filter).await {
                    Ok(entries) => {
                        let embed = self
                            .build_list_embed(&interaction.guild_id, &entries, scope_filter)
                            .await;
                        let resp = InteractionResponse {
                            kind: InteractionResponseType::ChannelMessageWithSource,
                            data: Some(InteractionResponseData {
                                embeds: vec![embed],
                                flags: EPHEMERAL_FLAG,
                                ..Default::default()
                            }),
                        };
                        let _ = client.interaction_respond(&interaction, resp).await;
                    }
                    Err(err) => reply_ephemeral(client.as_ref(), &interaction, &err).await,
                }
            }
            "add" => {
                let Some(scope_raw) = get_str_opt(sub_opts, "scope") else {
                    reply_ephemeral(client.as_ref(), &interaction, "Bypass scope is required.")
                        .await;
                    return;
                };
                let Some(scope) = BypassScope::from_str_opt(scope_raw) else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        &format!("Invalid bypass scope `{scope_raw}`."),
                    )
                    .await;
                    return;
                };

                let req_perm = required_perm_for_scope(scope);
                if !self
                    .has_scope_permission(client.as_ref(), &interaction, &actor_id, req_perm)
                    .await
                {
                    let msg = if req_perm == Permissions::ADMINISTRATOR {
                        "Administrator or server owner permission is required for `all`, `anti_nuke`, and `webhook` bypass scopes."
                    } else {
                        "Manage Server permission is required for filter bypass scopes."
                    };
                    reply_ephemeral(client.as_ref(), &interaction, msg).await;
                    return;
                }

                let (target_kind, target_id) = match resolve_target_from_options(
                    client.as_ref(),
                    &interaction.guild_id,
                    sub_opts,
                )
                .await
                {
                    Ok(t) => t,
                    Err(err) => {
                        reply_ephemeral(client.as_ref(), &interaction, &err).await;
                        return;
                    }
                };

                match self
                    .add_entry(
                        &interaction.guild_id,
                        target_kind,
                        &target_id,
                        scope,
                        &actor_id,
                    )
                    .await
                {
                    Ok(entry) => {
                        let target_disp = format_target_ref(&entry.target_kind, &entry.target_id);
                        if let Some(audit) = &self.audit {
                            audit
                                .log_bot_action(
                                    client.clone(),
                                    ModAuditEntry {
                                        guild_id: interaction.guild_id.clone(),
                                        event_type: "bot_bypass".to_string(),
                                        action: "Bypass Added".to_string(),
                                        target_id: entry.target_id.clone(),
                                        moderator_id: actor_id,
                                        reason: format!(
                                            "{} bypass added for scope `{}`",
                                            entry.target_kind, entry.scope
                                        ),
                                        details: target_disp.clone(),
                                    },
                                )
                                .await;
                        }
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            &format!(
                                "Added {} bypass for {} on scope `{}`.",
                                entry.target_kind, target_disp, entry.scope
                            ),
                        )
                        .await;
                    }
                    Err(err) => reply_ephemeral(client.as_ref(), &interaction, &err).await,
                }
            }
            "remove" => {
                let Some(scope_raw) = get_str_opt(sub_opts, "scope") else {
                    reply_ephemeral(client.as_ref(), &interaction, "Bypass scope is required.")
                        .await;
                    return;
                };
                let Some(scope) = BypassScope::from_str_opt(scope_raw) else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        &format!("Invalid bypass scope `{scope_raw}`."),
                    )
                    .await;
                    return;
                };

                let req_perm = required_perm_for_scope(scope);
                if !self
                    .has_scope_permission(client.as_ref(), &interaction, &actor_id, req_perm)
                    .await
                {
                    let msg = if req_perm == Permissions::ADMINISTRATOR {
                        "Administrator or server owner permission is required for `all`, `anti_nuke`, and `webhook` bypass scopes."
                    } else {
                        "Manage Server permission is required for filter bypass scopes."
                    };
                    reply_ephemeral(client.as_ref(), &interaction, msg).await;
                    return;
                }

                let (target_kind, target_id) = match resolve_target_from_options(
                    client.as_ref(),
                    &interaction.guild_id,
                    sub_opts,
                )
                .await
                {
                    Ok(t) => t,
                    Err(err) => {
                        reply_ephemeral(client.as_ref(), &interaction, &err).await;
                        return;
                    }
                };

                match self
                    .remove_entry(&interaction.guild_id, target_kind, &target_id, scope)
                    .await
                {
                    Ok(true) => {
                        let target_disp = format_target_ref(target_kind.as_str(), &target_id);
                        if let Some(audit) = &self.audit {
                            audit
                                .log_bot_action(
                                    client.clone(),
                                    ModAuditEntry {
                                        guild_id: interaction.guild_id.clone(),
                                        event_type: "bot_bypass".to_string(),
                                        action: "Bypass Removed".to_string(),
                                        target_id: target_id.clone(),
                                        moderator_id: actor_id,
                                        reason: format!(
                                            "{} bypass removed for scope `{}`",
                                            target_kind.as_str(),
                                            scope.as_str()
                                        ),
                                        details: target_disp.clone(),
                                    },
                                )
                                .await;
                        }
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            &format!(
                                "Removed {} bypass for {} on scope `{}`.",
                                target_kind.as_str(),
                                target_disp,
                                scope.as_str()
                            ),
                        )
                        .await;
                    }
                    Ok(false) => {
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            "No matching bypass entry was found.",
                        )
                        .await;
                    }
                    Err(err) => reply_ephemeral(client.as_ref(), &interaction, &err).await,
                }
            }
            _ => {
                reply_ephemeral(client.as_ref(), &interaction, "Unknown bypass subcommand.").await;
            }
        }
    }

    async fn has_scope_permission(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        actor_id: &str,
        required_perm: u64,
    ) -> bool {
        if let Ok(owner_id) = client.guild_owner_id(&interaction.guild_id).await {
            if !owner_id.is_empty() && actor_id == owner_id {
                return true;
            }
        }
        if let Some(member) = interaction.member.as_ref() {
            return has_permission(Some(member), required_perm);
        }
        if required_perm == Permissions::ADMINISTRATOR {
            check_invoker_admin_or_owner(client, &interaction.guild_id, actor_id)
                .await
                .is_ok()
        } else if let Ok(perms) = client
            .guild_member_permissions(&interaction.guild_id, actor_id)
            .await
        {
            (perms & required_perm) == required_perm
                || (perms & Permissions::ADMINISTRATOR) == Permissions::ADMINISTRATOR
        } else {
            false
        }
    }

    async fn build_list_embed(
        &self,
        guild_id: &str,
        entries: &[WhitelistEntry],
        scope_filter: Option<BypassScope>,
    ) -> Embed {
        let title = match scope_filter {
            Some(s) => format!("Security Bypass List ({})", s.as_str()),
            None => "Security Bypass List".to_string(),
        };

        let description = if entries.is_empty() {
            "No bypass entries configured.".to_string()
        } else {
            let mut lines = Vec::with_capacity(entries.len());
            for e in entries {
                let target_ref = format_target_ref(&e.target_kind, &e.target_id);
                lines.push(format!(
                    "• `{}` — {} (`{}`)",
                    e.scope, target_ref, e.target_kind
                ));
            }
            truncate_runes(&lines.join("\n"), 4096)
        };

        let mut embed = Embed {
            title: truncate_runes(&title, 256),
            description,
            fields: vec![EmbedField {
                name: "Total Entries".to_string(),
                value: entries.len().to_string(),
                inline: true,
            }],
            ..Default::default()
        };

        if let Some(guilds) = &self.guilds {
            if let Ok(theme) = guilds.get(guild_id).await {
                apply_guild_theme(
                    &mut embed,
                    &theme.embed_color,
                    &theme.embed_footer,
                    self.default_embed_color,
                );
                super::sanitize_embed_bounds(&mut embed);
                return embed;
            }
        }
        embed.color = Some(self.default_embed_color);
        super::sanitize_embed_bounds(&mut embed);
        embed
    }
}

pub fn required_perm_for_scope(scope: BypassScope) -> u64 {
    match scope {
        BypassScope::All | BypassScope::AntiNuke | BypassScope::Webhook => {
            Permissions::ADMINISTRATOR
        }
        BypassScope::FileFilter
        | BypassScope::LinkFilter
        | BypassScope::Honeypot
        | BypassScope::AntiRaid => Permissions::MANAGE_GUILD,
    }
}

pub fn parse_target_id(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Target ID cannot be empty.".to_string());
    }
    let unwrapped = if let Some(inner) = trimmed
        .strip_prefix("<@&")
        .and_then(|s| s.strip_suffix('>'))
    {
        inner
    } else if let Some(inner) = trimmed
        .strip_prefix("<@!")
        .and_then(|s| s.strip_suffix('>'))
    {
        inner
    } else if let Some(inner) = trimmed.strip_prefix("<@").and_then(|s| s.strip_suffix('>')) {
        inner
    } else if let Some(inner) = trimmed.strip_prefix("<#").and_then(|s| s.strip_suffix('>')) {
        inner
    } else {
        trimmed
    };

    let clean = unwrapped.trim();
    if clean.is_empty() || clean.chars().any(char::is_whitespace) {
        return Err("Target ID is invalid or contains whitespace.".to_string());
    }
    if !is_valid_snowflake(clean) {
        return Err("Target ID must be a valid Discord snowflake ID.".to_string());
    }
    Ok(clean.to_string())
}

async fn resolve_target_from_options(
    client: &dyn DiscordClient,
    guild_id: &str,
    opts: &[crate::bot::CommandOption],
) -> Result<(BypassTargetKind, String), String> {
    let user_opt = get_user_opt(opts, "user");
    let channel_opt = get_channel_opt(opts, "channel");
    let role_opt = get_str_opt(opts, "role");

    let count = usize::from(user_opt.is_some())
        + usize::from(channel_opt.is_some())
        + usize::from(role_opt.is_some());
    if count == 0 {
        return Err("Please provide one target: `user`, `channel`, or `role`.".to_string());
    }
    if count > 1 {
        return Err(
            "Please provide only one target (`user`, `channel`, or `role`) at a time.".to_string(),
        );
    }

    if let Some(uid) = user_opt {
        return Ok((BypassTargetKind::User, parse_target_id(uid)?));
    }
    if let Some(cid) = channel_opt {
        return Ok((BypassTargetKind::Channel, parse_target_id(cid)?));
    }
    let Some(role_raw) = role_opt else {
        return Err("Please provide one target: `user`, `channel`, or `role`.".to_string());
    };
    let role_trimmed = role_raw.trim();
    if role_trimmed.is_empty() {
        return Err("Target role cannot be empty.".to_string());
    }
    let snowflake_opt = parse_target_id(role_trimmed).ok();
    match client.guild_roles_list(guild_id).await {
        Ok(roles) => {
            if let Some(ref sf) = snowflake_opt {
                if let Some(by_id) = roles.iter().find(|r| r.id == *sf) {
                    return Ok((BypassTargetKind::Role, by_id.id.clone()));
                }
            }
            if let Some(by_name) = roles
                .iter()
                .find(|r| r.name.eq_ignore_ascii_case(role_trimmed))
            {
                return Ok((BypassTargetKind::Role, by_name.id.clone()));
            }
            if let Some(sf) = snowflake_opt {
                return Ok((BypassTargetKind::Role, sf));
            }
            Err(format!(
                "Role `{role_trimmed}` was not found in this server. Provide a valid role ID, mention, or exact role name."
            ))
        }
        Err(DiscordError::NilSession) => {
            if let Some(sf) = snowflake_opt {
                Ok((BypassTargetKind::Role, sf))
            } else {
                Err("Role target must be a valid role ID or mention.".to_string())
            }
        }
        Err(err) => {
            if let Some(sf) = snowflake_opt {
                Ok((BypassTargetKind::Role, sf))
            } else {
                Err(format!("Failed to resolve role `{role_trimmed}`: {err}"))
            }
        }
    }
}

fn format_target_ref(kind: &str, id: &str) -> String {
    match kind {
        "role" => format!("<@&{id}> (`{id}`)"),
        "channel" => format!("<#{id}> (`{id}`)"),
        _ => format!("<@{id}> (`{id}`)"),
    }
}

fn get_str_opt<'a>(opts: &'a [crate::bot::CommandOption], name: &str) -> Option<&'a str> {
    opts.iter()
        .find(|o| o.name == name)
        .and_then(|o| match &o.value {
            crate::bot::CommandOptionValue::String(v) => Some(v.as_str()),
            _ => None,
        })
}

fn get_user_opt<'a>(opts: &'a [crate::bot::CommandOption], name: &str) -> Option<&'a str> {
    opts.iter()
        .find(|o| o.name == name)
        .and_then(|o| match &o.value {
            crate::bot::CommandOptionValue::User(v) => Some(v.as_str()),
            _ => None,
        })
}

fn get_channel_opt<'a>(opts: &'a [crate::bot::CommandOption], name: &str) -> Option<&'a str> {
    opts.iter()
        .find(|o| o.name == name)
        .and_then(|o| match &o.value {
            crate::bot::CommandOptionValue::Channel(v) => Some(v.as_str()),
            _ => None,
        })
}
