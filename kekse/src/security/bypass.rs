use std::sync::Arc;

use chrono::Utc;

use crate::bot::embed::sanitize_embed_bounds;
use crate::bot::{
    apply_guild_theme, check_invoker_admin_or_owner, has_permission, invoker_id,
    is_valid_snowflake, reply_ephemeral, truncate_runes, ActionRow, ButtonStyle, ChannelType,
    Component, DiscordClient, DiscordError, Embed, EmbedField, Interaction, InteractionResponse,
    InteractionResponseData, InteractionResponseType, ModAuditEntry, ModAuditLogger, Permissions,
    SelectMenuKind, SelectOption, DEFAULT_EMBED_COLOR, EPHEMERAL_FLAG,
};
use crate::store::{
    BypassScope, BypassTargetKind, GuildRepo, SecurityRepo, StoreError, WhitelistEntry,
};

pub const BYPASS_UI_PREFIX: &str = "bypass_ui:";
const BACK_TO_SETTINGS_ID: &str = "settings_ui:nav:overview";

const ALL_BYPASS_SCOPES: &[(BypassScope, &str, &str)] = &[
    (
        BypassScope::All,
        "all",
        "Admin/Owner: bypass all protections",
    ),
    (
        BypassScope::FileFilter,
        "file_filter",
        "File extension allowlist filter",
    ),
    (
        BypassScope::LinkFilter,
        "link_filter",
        "Phishing & masked link filter",
    ),
    (BypassScope::Honeypot, "honeypot", "Honeypot trap channel"),
    (BypassScope::AntiRaid, "anti_raid", "Anti-raid join checks"),
    (
        BypassScope::AntiNuke,
        "anti_nuke",
        "Admin/Owner: anti-nuke protection",
    ),
    (
        BypassScope::Webhook,
        "webhook",
        "Admin/Owner: webhook spam guard",
    ),
];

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
                    "You need Manage Server permission to manage bypass entries.",
                )
                .await;
                return;
            }
            self.open_bypass_panel(client.as_ref(), &interaction, None, false, "")
                .await;
            return;
        };

        match sub_name {
            "panel" => {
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
                        "You need Manage Server permission to manage bypass entries.",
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
                self.open_bypass_panel(client.as_ref(), &interaction, scope_filter, false, "")
                    .await;
            }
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
                            .build_list_embed(&interaction.guild_id, &entries, scope_filter, "")
                            .await;
                        let active_scope = scope_filter.unwrap_or(BypassScope::LinkFilter);
                        let components =
                            build_bypass_components(active_scope, scope_filter.is_some());
                        let resp = InteractionResponse {
                            kind: InteractionResponseType::ChannelMessageWithSource,
                            data: Some(InteractionResponseData {
                                embeds: vec![embed],
                                components,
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

    pub async fn open_bypass_panel(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        scope: Option<BypassScope>,
        update: bool,
        notice: &str,
    ) {
        let active_scope = scope.unwrap_or(BypassScope::LinkFilter);
        let filter_scoped = scope.is_some();
        let entries = match self.list_entries(&interaction.guild_id, scope).await {
            Ok(e) => e,
            Err(err) => {
                reply_ephemeral(client, interaction, &err).await;
                return;
            }
        };
        let embed = self
            .build_list_embed(&interaction.guild_id, &entries, scope, notice)
            .await;
        let components = build_bypass_components(active_scope, filter_scoped);
        let resp = InteractionResponse {
            kind: if update {
                InteractionResponseType::UpdateMessage
            } else {
                InteractionResponseType::ChannelMessageWithSource
            },
            data: Some(InteractionResponseData {
                embeds: vec![embed],
                components,
                flags: if update { 0 } else { EPHEMERAL_FLAG },
                ..Default::default()
            }),
        };
        let _ = client.interaction_respond(interaction, resp).await;
    }

    pub async fn handle_bypass_component(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        if interaction.guild_id.is_empty() {
            return;
        }
        let actor_id = invoker_id(&interaction);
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
                "You need Manage Server permission to manage bypass entries.",
            )
            .await;
            return;
        }

        let Some(data) = interaction.message_component_data() else {
            return;
        };
        let action = data
            .custom_id
            .strip_prefix(BYPASS_UI_PREFIX)
            .unwrap_or(&data.custom_id);

        if action == "scope" {
            let scope = data
                .values
                .first()
                .and_then(|v| BypassScope::from_str_opt(v))
                .unwrap_or(BypassScope::LinkFilter);
            self.open_bypass_panel(client.as_ref(), &interaction, Some(scope), true, "")
                .await;
            return;
        }

        if let Some(rest) = action.strip_prefix("filter:") {
            let mut parts = rest.splitn(2, ':');
            let scope = parts
                .next()
                .and_then(BypassScope::from_str_opt)
                .unwrap_or(BypassScope::LinkFilter);
            let mode = parts.next().unwrap_or("all");
            let scope_filter = if mode == "scoped" { Some(scope) } else { None };
            self.open_bypass_panel(client.as_ref(), &interaction, scope_filter, true, "")
                .await;
            return;
        }

        if let Some(scope_raw) = action.strip_prefix("refresh:") {
            let scope = BypassScope::from_str_opt(scope_raw).unwrap_or(BypassScope::LinkFilter);
            self.open_bypass_panel(client.as_ref(), &interaction, Some(scope), true, "")
                .await;
            return;
        }

        let (kind, scope_raw) = if let Some(s) = action.strip_prefix("toggle_role:") {
            (BypassTargetKind::Role, s)
        } else if let Some(s) = action.strip_prefix("toggle_ch:") {
            (BypassTargetKind::Channel, s)
        } else if let Some(s) = action.strip_prefix("toggle_user:") {
            (BypassTargetKind::User, s)
        } else {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "Unknown bypass panel action.",
            )
            .await;
            return;
        };

        let Some(scope) = BypassScope::from_str_opt(scope_raw) else {
            reply_ephemeral(client.as_ref(), &interaction, "Invalid bypass scope.").await;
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

        let Some(target_id) = data.values.first() else {
            reply_ephemeral(client.as_ref(), &interaction, "Please select a target.").await;
            return;
        };
        let clean_id = match parse_target_id(target_id) {
            Ok(id) => id,
            Err(err) => {
                reply_ephemeral(client.as_ref(), &interaction, &err).await;
                return;
            }
        };
        if kind == BypassTargetKind::Role && clean_id == interaction.guild_id {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "Cannot add @everyone role to bypass list.",
            )
            .await;
            return;
        }

        let existing = self
            .list_entries(&interaction.guild_id, Some(scope))
            .await
            .unwrap_or_default();
        let already = existing
            .iter()
            .any(|e| e.target_kind == kind.as_str() && e.target_id == clean_id);

        let notice = if already {
            match self
                .remove_entry(&interaction.guild_id, kind, &clean_id, scope)
                .await
            {
                Ok(_) => {
                    let target_disp = format_target_ref(kind.as_str(), &clean_id);
                    if let Some(audit) = &self.audit {
                        audit
                            .log_bot_action(
                                client.clone(),
                                ModAuditEntry {
                                    guild_id: interaction.guild_id.clone(),
                                    event_type: "bot_bypass".to_string(),
                                    action: "Bypass Removed".to_string(),
                                    target_id: clean_id.clone(),
                                    moderator_id: actor_id,
                                    reason: format!(
                                        "{} bypass removed for scope `{}`",
                                        kind.as_str(),
                                        scope.as_str()
                                    ),
                                    details: target_disp.clone(),
                                },
                            )
                            .await;
                    }
                    format!(
                        "Removed {} bypass for {} on scope `{}`.",
                        kind.as_str(),
                        target_disp,
                        scope.as_str()
                    )
                }
                Err(err) => {
                    reply_ephemeral(client.as_ref(), &interaction, &err).await;
                    return;
                }
            }
        } else {
            match self
                .add_entry(&interaction.guild_id, kind, &clean_id, scope, &actor_id)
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
                    format!(
                        "Added {} bypass for {} on scope `{}`.",
                        entry.target_kind, target_disp, entry.scope
                    )
                }
                Err(err) => {
                    reply_ephemeral(client.as_ref(), &interaction, &err).await;
                    return;
                }
            }
        };

        self.open_bypass_panel(client.as_ref(), &interaction, Some(scope), true, &notice)
            .await;
    }

    async fn build_list_embed(
        &self,
        guild_id: &str,
        entries: &[WhitelistEntry],
        scope_filter: Option<BypassScope>,
        notice: &str,
    ) -> Embed {
        let title = match scope_filter {
            Some(s) => format!("Security Bypass List ({})", s.as_str()),
            None => "Security Bypass List".to_string(),
        };

        let body = if entries.is_empty() {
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
            lines.join("\n")
        };

        let description = if notice.is_empty() {
            truncate_runes(&body, 4096)
        } else {
            truncate_runes(&format!("> {notice}\n\n{body}"), 4096)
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
                sanitize_embed_bounds(&mut embed);
                return embed;
            }
        }
        embed.color = Some(self.default_embed_color);
        sanitize_embed_bounds(&mut embed);
        embed
    }
}

pub fn build_bypass_components(active_scope: BypassScope, filter_scoped: bool) -> Vec<ActionRow> {
    let scope_str = active_scope.as_str();
    let row1 = ActionRow {
        components: vec![Component::SelectMenu {
            kind: SelectMenuKind::String,
            custom_id: format!("{BYPASS_UI_PREFIX}scope"),
            placeholder: "Choose active bypass scope...".to_string(),
            min_values: Some(1),
            max_values: Some(1),
            options: ALL_BYPASS_SCOPES
                .iter()
                .map(|(s, label, desc)| SelectOption {
                    label: (*label).to_string(),
                    value: s.as_str().to_string(),
                    description: (*desc).to_string(),
                    default: *s == active_scope,
                })
                .collect(),
            channel_types: Vec::new(),
            disabled: false,
        }],
    };
    let row2 = ActionRow {
        components: vec![Component::SelectMenu {
            kind: SelectMenuKind::Role,
            custom_id: format!("{BYPASS_UI_PREFIX}toggle_role:{scope_str}"),
            placeholder: format!("Toggle role bypass for {scope_str}..."),
            min_values: Some(1),
            max_values: Some(1),
            options: Vec::new(),
            channel_types: Vec::new(),
            disabled: false,
        }],
    };
    let row3 = ActionRow {
        components: vec![Component::SelectMenu {
            kind: SelectMenuKind::Channel,
            custom_id: format!("{BYPASS_UI_PREFIX}toggle_ch:{scope_str}"),
            placeholder: format!("Toggle channel bypass for {scope_str}..."),
            min_values: Some(1),
            max_values: Some(1),
            options: Vec::new(),
            channel_types: vec![ChannelType::GuildText],
            disabled: false,
        }],
    };
    let row4 = ActionRow {
        components: vec![Component::SelectMenu {
            kind: SelectMenuKind::User,
            custom_id: format!("{BYPASS_UI_PREFIX}toggle_user:{scope_str}"),
            placeholder: format!("Toggle user/bot bypass for {scope_str}..."),
            min_values: Some(1),
            max_values: Some(1),
            options: Vec::new(),
            channel_types: Vec::new(),
            disabled: false,
        }],
    };
    let (filter_label, filter_target) = if filter_scoped {
        ("Show All Scopes", "all")
    } else {
        ("Filter Scope", "scoped")
    };
    let row5 = ActionRow {
        components: vec![
            Component::Button {
                custom_id: format!("{BYPASS_UI_PREFIX}filter:{scope_str}:{filter_target}"),
                label: filter_label.to_string(),
                style: ButtonStyle::Primary,
                disabled: false,
                url: None,
            },
            Component::Button {
                custom_id: format!("{BYPASS_UI_PREFIX}refresh:{scope_str}"),
                label: "Refresh".to_string(),
                style: ButtonStyle::Primary,
                disabled: false,
                url: None,
            },
            Component::Button {
                custom_id: BACK_TO_SETTINGS_ID.to_string(),
                label: "Back to Settings".to_string(),
                style: ButtonStyle::Secondary,
                disabled: false,
                url: None,
            },
        ],
    };
    vec![row1, row2, row3, row4, row5]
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
