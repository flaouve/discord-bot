use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use async_trait::async_trait;
use chrono::Utc;
use tracing::{error, warn};

use crate::bot::{
    check_bot_guild_permissions, check_bot_hierarchy_over_member, check_bot_hierarchy_over_role,
    defer_ephemeral, has_permission, invoker_id, is_valid_snowflake, log_enforcement_error,
    reply_ephemeral, reply_or_edit, ActiveOperationGuard, ApiQueue, ChannelCreateEvent,
    ChannelInfo, CommandDef, CommandOptionDef, CommandOptionType, DiscordClient, DiscordError,
    GuildMemberAdd, GuildRoleDetails, GuildRoleSpec, Interaction, InteractionContextType,
    ModAuditEntry, ModAuditLogger, PermissionOverwriteData, Permissions, QuarantineEnforcer,
    Router,
};
use crate::config::SecurityConfig;
use crate::i18n::{pick, tr_de_loc, Locale};
use crate::moderation::resolve_rule_reason_with_repo;
use crate::store::{RestrictedKind, RestrictedMember, RuleRepo, SecurityRepo};

const ISOLATION_PERMS: u64 = Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES;
const DEFAULT_QUARANTINE_ROLE_NAME: &str = "Quarantined";
const DEFAULT_JAIL_ROLE_NAME: &str = "Jailed";
const DEFAULT_RESTRICTION_ROLE_COLOR: u32 = 0x992D22;

#[derive(Clone)]
pub struct QuarantineService {
    security: Arc<SecurityRepo>,
    rules: Option<Arc<RuleRepo>>,
    api_queue: Arc<ApiQueue>,
    suppression: Option<Arc<ActiveOperationGuard>>,
    audit: Option<Arc<dyn ModAuditLogger>>,
    quarantine_role_name: String,
    jail_role_name: String,
    restriction_role_color: u32,
}

impl QuarantineService {
    pub fn new(
        security: Arc<SecurityRepo>,
        rules: Option<Arc<RuleRepo>>,
        api_queue: Arc<ApiQueue>,
        suppression: Option<Arc<ActiveOperationGuard>>,
        audit: Option<Arc<dyn ModAuditLogger>>,
    ) -> Self {
        Self {
            security,
            rules,
            api_queue,
            suppression,
            audit,
            quarantine_role_name: DEFAULT_QUARANTINE_ROLE_NAME.to_string(),
            jail_role_name: DEFAULT_JAIL_ROLE_NAME.to_string(),
            restriction_role_color: DEFAULT_RESTRICTION_ROLE_COLOR,
        }
    }

    pub fn with_security_config(mut self, cfg: &SecurityConfig) -> Self {
        let q_name = cfg.quarantine_role_name.trim();
        if !q_name.is_empty() {
            self.quarantine_role_name = q_name.to_string();
        }
        let j_name = cfg.jail_role_name.trim();
        if !j_name.is_empty() {
            self.jail_role_name = j_name.to_string();
        }
        self.restriction_role_color = cfg.restriction_role_color;
        self
    }

    pub async fn sync_role_channel_overwrites(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        role_id: &str,
        allowed_channel_ids: &[String],
    ) -> Result<(), String> {
        let channels = client
            .guild_channels_list(guild_id)
            .await
            .map_err(|e| format!("failed to list guild channels: {e}"))?;
        let allowed_set: HashSet<&str> = allowed_channel_ids.iter().map(String::as_str).collect();

        for ch in &channels {
            if allowed_set.contains(ch.id.as_str()) {
                // Ensure @everyone cannot view allowed quarantine/jail rooms while preserving unrelated bits.
                let existing_everyone = ch
                    .permission_overwrites
                    .iter()
                    .find(|ow| ow.kind == 0 && ow.id == guild_id);
                let mut ev_allow = existing_everyone.map(|o| o.allow).unwrap_or(0);
                let mut ev_deny = existing_everyone.map(|o| o.deny).unwrap_or(0);
                ev_allow &= !Permissions::VIEW_CHANNEL;
                ev_deny |= Permissions::VIEW_CHANNEL;

                let ev_needs_update =
                    existing_everyone.is_none_or(|o| o.allow != ev_allow || o.deny != ev_deny);
                if ev_needs_update {
                    self.set_overwrite_queued(
                        &client,
                        guild_id,
                        &ch.id,
                        PermissionOverwriteData {
                            id: guild_id.to_string(),
                            kind: 0,
                            allow: ev_allow,
                            deny: ev_deny,
                        },
                    )
                    .await?;
                }

                // Allow quarantine/jail role to view & send in allowed channel.
                let existing_role = ch
                    .permission_overwrites
                    .iter()
                    .find(|ow| ow.kind == 0 && ow.id == role_id);
                let mut r_allow = existing_role.map(|o| o.allow).unwrap_or(0);
                let mut r_deny = existing_role.map(|o| o.deny).unwrap_or(0);
                r_allow |= ISOLATION_PERMS;
                r_deny &= !ISOLATION_PERMS;

                if existing_role.is_none_or(|o| o.allow != r_allow || o.deny != r_deny) {
                    self.set_overwrite_queued(
                        &client,
                        guild_id,
                        &ch.id,
                        PermissionOverwriteData {
                            id: role_id.to_string(),
                            kind: 0,
                            allow: r_allow,
                            deny: r_deny,
                        },
                    )
                    .await?;
                }
            } else {
                // Deny VIEW_CHANNEL | SEND_MESSAGES for the restricted role while preserving unrelated bits.
                let existing_role = ch
                    .permission_overwrites
                    .iter()
                    .find(|ow| ow.kind == 0 && ow.id == role_id);
                let mut r_allow = existing_role.map(|o| o.allow).unwrap_or(0);
                let mut r_deny = existing_role.map(|o| o.deny).unwrap_or(0);
                r_allow &= !ISOLATION_PERMS;
                r_deny |= ISOLATION_PERMS;

                if existing_role.is_none_or(|o| o.allow != r_allow || o.deny != r_deny) {
                    self.set_overwrite_queued(
                        &client,
                        guild_id,
                        &ch.id,
                        PermissionOverwriteData {
                            id: role_id.to_string(),
                            kind: 0,
                            allow: r_allow,
                            deny: r_deny,
                        },
                    )
                    .await?;
                }
            }
        }
        Ok(())
    }

    pub async fn handle_quarantine_cmd(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
        kind: RestrictedKind,
    ) {
        if interaction.guild_id.is_empty() {
            return;
        }
        let locale = Locale::from_interaction(&interaction);
        if !has_permission(interaction.member.as_ref(), Permissions::MODERATE_MEMBERS) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "You need Moderate Members permission to use this command.",
                    "Bu komutu kullanmak için Üyeleri Yönet iznine ihtiyacınız var.",
                    "Du benötigst die Berechtigung Mitglieder moderieren, um diesen Befehl zu verwenden.",
                ),
            )
            .await;
            return;
        }
        let deferred = defer_ephemeral(&client, &interaction).await;
        let Some(data) = interaction.application_command_data() else {
            reply_or_edit(
                &client,
                &interaction,
                deferred,
                pick(
                    locale,
                    "Invalid command payload.",
                    "Geçersiz komut verisi.",
                    "Ungültige Befehlsdaten.",
                ),
            )
            .await;
            return;
        };

        let actor_id = invoker_id(&interaction);
        let target_id = data.get_user_id("user").unwrap_or_default().to_string();
        let raw_reason = data.get_string("reason").unwrap_or_default().to_string();
        let rule_number = data.get_int("rule_number");
        let default_reason = pick(
            locale,
            "No reason provided",
            "Sebep belirtilmedi",
            "Kein Grund angegeben",
        );

        let reason = if kind == RestrictedKind::Jail {
            if let Some(rn) = rule_number {
                match resolve_rule_reason_with_repo(
                    self.rules.as_deref(),
                    &interaction.guild_id,
                    rn,
                    &raw_reason,
                )
                .await
                {
                    Ok(r) => r,
                    Err(e) => {
                        reply_or_edit(&client, &interaction, deferred, &e.to_string()).await;
                        return;
                    }
                }
            } else if raw_reason.trim().is_empty() {
                default_reason.to_string()
            } else {
                raw_reason.trim().to_string()
            }
        } else if raw_reason.trim().is_empty() {
            default_reason.to_string()
        } else {
            raw_reason.trim().to_string()
        };

        let res = self
            .apply_restriction(
                Arc::clone(&client),
                &interaction.guild_id,
                &target_id,
                &actor_id,
                &reason,
                kind,
                true,
                locale,
            )
            .await;

        let msg = match res {
            Ok(m) => m,
            Err(e) => e,
        };
        reply_or_edit(&client, &interaction, deferred, &msg).await;
    }

    pub async fn handle_release_cmd(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
        kind: RestrictedKind,
    ) {
        if interaction.guild_id.is_empty() {
            return;
        }
        let locale = Locale::from_interaction(&interaction);
        if !has_permission(interaction.member.as_ref(), Permissions::MODERATE_MEMBERS) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "You need Moderate Members permission to use this command.",
                    "Bu komutu kullanmak için Üyeleri Yönet iznine ihtiyacınız var.",
                    "Du benötigst die Berechtigung Mitglieder moderieren, um diesen Befehl zu verwenden.",
                ),
            )
            .await;
            return;
        }
        let deferred = defer_ephemeral(&client, &interaction).await;
        let Some(data) = interaction.application_command_data() else {
            reply_or_edit(
                &client,
                &interaction,
                deferred,
                pick(
                    locale,
                    "Invalid command payload.",
                    "Geçersiz komut verisi.",
                    "Ungültige Befehlsdaten.",
                ),
            )
            .await;
            return;
        };

        let actor_id = invoker_id(&interaction);
        let target_id = data.get_user_id("user").unwrap_or_default().to_string();
        let default_reason = pick(
            locale,
            "No reason provided",
            "Sebep belirtilmedi",
            "Kein Grund angegeben",
        );
        let reason = data
            .get_string("reason")
            .unwrap_or(default_reason)
            .trim()
            .to_string();
        let reason = if reason.is_empty() {
            default_reason.to_string()
        } else {
            reason
        };

        let res = self
            .release_restriction(
                Arc::clone(&client),
                &interaction.guild_id,
                &target_id,
                &actor_id,
                &reason,
                kind,
                locale,
            )
            .await;

        let msg = match res {
            Ok(m) => m,
            Err(e) => e,
        };
        reply_or_edit(&client, &interaction, deferred, &msg).await;
    }

    #[allow(clippy::too_many_arguments)]
    async fn apply_restriction(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        user_id: &str,
        actor_id: &str,
        reason: &str,
        kind: RestrictedKind,
        is_manual: bool,
        locale: Locale,
    ) -> Result<String, String> {
        if guild_id.is_empty() || user_id.is_empty() {
            return Err(pick(
                locale,
                "Guild and target user are required.",
                "Sunucu ve hedef kullanıcı gereklidir.",
                "Server und Zielbenutzer sind erforderlich.",
            )
            .to_string());
        }
        let bot_id = client.bot_user_id();
        if (!bot_id.is_empty() && user_id == bot_id) || (is_manual && user_id == actor_id) {
            return Err(pick(
                locale,
                "You cannot target yourself or the bot.",
                "Kendinizi veya botu hedef alamazsınız.",
                "Du kannst dich nicht selbst oder den Bot auswählen.",
            )
            .to_string());
        }
        if let Ok(owner_id) = client.guild_owner_id(guild_id).await {
            if !owner_id.is_empty() && user_id == owner_id {
                let err_en = "Cannot restrict the server owner.";
                if !is_manual {
                    log_enforcement_error(
                        self.audit.as_ref(),
                        Arc::clone(&client),
                        guild_id,
                        "bot_hierarchy_error",
                        kind_label(kind),
                        user_id,
                        err_en,
                    )
                    .await;
                }
                return Err(pick(
                    locale,
                    err_en,
                    "Sunucu sahibi kısıtlanamaz.",
                    "Der Serverinhaber kann nicht eingeschränkt werden.",
                )
                .to_string());
            }
        }

        // Check bot permissions.
        if let Err(perm_err) = check_bot_guild_permissions(
            client.as_ref(),
            guild_id,
            Permissions::MANAGE_ROLES | Permissions::MANAGE_CHANNELS,
        )
        .await
        {
            if !is_manual {
                log_enforcement_error(
                    self.audit.as_ref(),
                    Arc::clone(&client),
                    guild_id,
                    "bot_permission_error",
                    kind_label(kind),
                    user_id,
                    &perm_err,
                )
                .await;
            }
            return Err(perm_err);
        }

        // Check target administrator status & role hierarchy.
        let (target_pos, target_is_admin) = client
            .member_highest_role_position(guild_id, user_id)
            .await
            .map_err(|e| format!("Failed to inspect target member hierarchy: {e}"))?;

        if target_is_admin {
            let err_en =
                "Target holds Administrator permission, which bypasses channel overwrites.";
            if !is_manual {
                log_enforcement_error(
                    self.audit.as_ref(),
                    Arc::clone(&client),
                    guild_id,
                    "bot_hierarchy_error",
                    kind_label(kind),
                    user_id,
                    err_en,
                )
                .await;
            }
            return Err(pick(
                locale,
                err_en,
                "Hedef üye, kanal izinlerini aşan Yönetici iznine sahip.",
                "Das Zielmitglied besitzt Administratorrechte, die Kanalüberschreibungen umgehen.",
            )
            .to_string());
        }

        if is_manual && !actor_id.is_empty() {
            let owner_id = client.guild_owner_id(guild_id).await.unwrap_or_default();
            if actor_id != owner_id {
                let (actor_pos, _) = client
                    .member_highest_role_position(guild_id, actor_id)
                    .await
                    .map_err(|e| format!("Failed to verify your role hierarchy: {e}"))?;
                if actor_pos <= target_pos {
                    return Err(pick(
                        locale,
                        "You cannot restrict a member with an equal or higher role.",
                        "Eşit veya daha yüksek role sahip bir üyeyi kısıtlayamazsınız.",
                        "Du kannst kein Mitglied mit einer gleichwertigen oder höheren Rolle einschränken.",
                    )
                    .to_string());
                }
            }
        }

        if let Err(h_err) =
            check_bot_hierarchy_over_member(client.as_ref(), guild_id, user_id).await
        {
            if !is_manual {
                log_enforcement_error(
                    self.audit.as_ref(),
                    Arc::clone(&client),
                    guild_id,
                    "bot_hierarchy_error",
                    kind_label(kind),
                    user_id,
                    &h_err,
                )
                .await;
            }
            return Err(h_err);
        }

        // Ensure role exists & is configured.
        let (role_id, allowed_channel_ids) = self
            .ensure_restriction_role(Arc::clone(&client), guild_id, kind, is_manual)
            .await?;

        if let Err(h_err) = check_bot_hierarchy_over_role(client.as_ref(), guild_id, &role_id).await
        {
            if !is_manual {
                log_enforcement_error(
                    self.audit.as_ref(),
                    Arc::clone(&client),
                    guild_id,
                    "bot_hierarchy_error",
                    kind_label(kind),
                    user_id,
                    &h_err,
                )
                .await;
            }
            return Err(h_err);
        }

        // Sync role overwrites on all channels.
        self.sync_role_channel_overwrites(
            Arc::clone(&client),
            guild_id,
            &role_id,
            &allowed_channel_ids,
        )
        .await?;

        // Snapshot target roles before removing removable ones.
        let initial_roles = match client.guild_member_roles_list(guild_id, user_id).await {
            Ok(roles) => roles,
            Err(DiscordError::NilSession) => Vec::new(),
            Err(err) => return Err(format!("Failed to inspect target member roles: {err}")),
        };

        let guild_roles = match client.guild_roles_list(guild_id).await {
            Ok(roles) => roles,
            Err(DiscordError::NilSession) => Vec::new(),
            Err(err) => return Err(format!("Failed to list server roles: {err}")),
        };
        let role_map: HashMap<&str, &GuildRoleDetails> =
            guild_roles.iter().map(|r| (r.id.as_str(), r)).collect();

        let owner_id = match client.guild_owner_id(guild_id).await {
            Ok(id) => id,
            Err(DiscordError::NilSession) => String::new(),
            Err(err) => return Err(format!("Failed to verify server owner: {err}")),
        };
        let bot_is_owner = !bot_id.is_empty() && bot_id == owner_id;
        let bot_pos = if bot_is_owner || bot_id.is_empty() {
            i64::MAX
        } else {
            match client.member_highest_role_position(guild_id, &bot_id).await {
                Ok((p, _)) => p,
                Err(DiscordError::NilSession) => 0,
                Err(err) => return Err(format!("Failed to verify bot role hierarchy: {err}")),
            }
        };

        let settings = self
            .security
            .get_settings(guild_id)
            .await
            .map_err(|e| format!("Failed to load security settings: {e}"))?;

        let mut removable_roles = Vec::new();
        for rid in &initial_roles {
            if rid == guild_id
                || rid == &role_id
                || rid == &settings.quarantine_role_id
                || rid == &settings.jail_role_id
            {
                continue;
            }
            if let Some(info) = role_map.get(rid.as_str()) {
                if info.managed || (!bot_is_owner && info.position >= bot_pos) {
                    continue;
                }
            }
            removable_roles.push(rid.clone());
        }

        // Persist backup BEFORE removing roles so a mid-flight failure never loses saved roles.
        let existing = self
            .security
            .get_restricted(guild_id, user_id, kind.as_str())
            .await
            .map_err(|e| format!("Failed to load existing restriction state: {e}"))?;
        let mut saved_roles = removable_roles.clone();
        let mut prev_overwritten_channels = Vec::new();
        if let Some(prev) = existing {
            for r in prev.saved_roles {
                if !saved_roles.contains(&r) {
                    saved_roles.push(r);
                }
            }
            prev_overwritten_channels = prev.overwritten_channel_ids;
        }

        let effective_mod_id = if actor_id.is_empty() {
            "system".to_string()
        } else {
            actor_id.to_string()
        };
        let initial_record = RestrictedMember {
            guild_id: guild_id.to_string(),
            user_id: user_id.to_string(),
            kind: kind.as_str().to_string(),
            saved_roles: saved_roles.clone(),
            overwritten_channel_ids: prev_overwritten_channels.clone(),
            moderator_id: effective_mod_id.clone(),
            reason: reason.to_string(),
            created_at_ms: Utc::now().timestamp_millis(),
        };
        self.security
            .upsert_restricted(initial_record.clone())
            .await
            .map_err(|e| format!("Failed to persist restriction backup: {e}"))?;

        for rid in &removable_roles {
            let c = Arc::clone(&client);
            let gid = guild_id.to_string();
            let uid = user_id.to_string();
            let r = rid.clone();
            if let Err(err) = self
                .api_queue
                .run(guild_id, move || {
                    let c = Arc::clone(&c);
                    let gid = gid.clone();
                    let uid = uid.clone();
                    let r = r.clone();
                    async move { c.guild_member_role_remove(&gid, &uid, &r).await }
                })
                .await
            {
                warn!(guild_id, user_id, role_id = %rid, error = %err, "failed to remove role during restriction");
            }
        }

        // Assign Quarantine / Jail role.
        {
            let c = Arc::clone(&client);
            let gid = guild_id.to_string();
            let uid = user_id.to_string();
            let r = role_id.clone();
            self.api_queue
                .run(guild_id, move || {
                    let c = Arc::clone(&c);
                    let gid = gid.clone();
                    let uid = uid.clone();
                    let r = r.clone();
                    async move { c.guild_member_role_add(&gid, &uid, &r).await }
                })
                .await
                .map_err(|e| format!("Failed to assign {} role: {e}", kind.as_str()))?;
        }

        // Handle conflicting role Allow overwrites on non-allowed channels via member-level Deny overwrites.
        let channels = client
            .guild_channels_list(guild_id)
            .await
            .map_err(|e| format!("Failed to list channels for member overwrites: {e}"))?;
        let mut overwritten_channel_ids = self
            .apply_conflicting_member_denies(
                &client,
                guild_id,
                user_id,
                &initial_roles,
                &allowed_channel_ids,
                &channels,
            )
            .await?;

        for ch in prev_overwritten_channels {
            if !overwritten_channel_ids.contains(&ch) {
                overwritten_channel_ids.push(ch);
            }
        }

        if overwritten_channel_ids != initial_record.overwritten_channel_ids {
            let updated_record = RestrictedMember {
                overwritten_channel_ids: overwritten_channel_ids.clone(),
                ..initial_record
            };
            self.security
                .upsert_restricted(updated_record)
                .await
                .map_err(|e| format!("Failed to persist restriction state: {e}"))?;
        }

        self.emit_bot_log(
            client,
            ModAuditEntry {
                guild_id: guild_id.to_string(),
                event_type: kind_event_type(kind).to_string(),
                action: kind_label(kind).to_string(),
                target_id: user_id.to_string(),
                moderator_id: if actor_id.is_empty() {
                    "system".to_string()
                } else {
                    actor_id.to_string()
                },
                reason: reason.to_string(),
                details: format!(
                    "Role: <@&{role_id}> | Member overwrites: {}",
                    overwritten_channel_ids.len()
                ),
            },
        )
        .await;

        Ok(match locale {
            Locale::En => format!(
                "{} applied to <@{user_id}>. Reason: {reason}",
                kind_label(kind)
            ),
            Locale::Tr => format!(
                "<@{user_id}> kullanıcısına {} uygulandı. Sebep: {reason}",
                kind_label_loc(kind, locale)
            ),
            Locale::De => format!(
                "{} wurde auf <@{user_id}> angewendet. Grund: {reason}",
                kind_label_loc(kind, locale)
            ),
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn release_restriction(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        user_id: &str,
        actor_id: &str,
        reason: &str,
        kind: RestrictedKind,
        locale: Locale,
    ) -> Result<String, String> {
        if guild_id.is_empty() || user_id.is_empty() {
            return Err(pick(
                locale,
                "Guild and target user are required.",
                "Sunucu ve hedef kullanıcı gereklidir.",
                "Server und Zielbenutzer sind erforderlich.",
            )
            .to_string());
        }
        check_bot_guild_permissions(
            client.as_ref(),
            guild_id,
            Permissions::MANAGE_ROLES | Permissions::MANAGE_CHANNELS,
        )
        .await?;

        let settings = self
            .security
            .get_settings(guild_id)
            .await
            .map_err(|e| format!("Failed to load security settings: {e}"))?;
        let role_id = match kind {
            RestrictedKind::Quarantine => settings.quarantine_role_id.clone(),
            RestrictedKind::Jail => settings.jail_role_id.clone(),
        };

        let existing = self
            .security
            .get_restricted(guild_id, user_id, kind.as_str())
            .await
            .map_err(|e| format!("Failed to load restriction record: {e}"))?;

        let has_role = if !role_id.is_empty() {
            match client.member_has_role(guild_id, user_id, &role_id).await {
                Ok(v) => v,
                Err(DiscordError::NilSession) => false,
                Err(err) => {
                    return Err(format!(
                        "Failed to verify {} role membership: {err}",
                        kind.as_str()
                    ));
                }
            }
        } else {
            false
        };

        if existing.is_none() && !has_role {
            return Err(match (locale, kind) {
                (Locale::En, _) => format!("<@{user_id}> is not currently in {}.", kind.as_str()),
                (Locale::Tr, RestrictedKind::Quarantine) => {
                    format!("<@{user_id}> şu anda karantinada değil.")
                }
                (Locale::Tr, RestrictedKind::Jail) => {
                    format!("<@{user_id}> şu anda hapiste değil.")
                }
                (Locale::De, RestrictedKind::Quarantine) => {
                    format!("<@{user_id}> befindet sich derzeit nicht in Quarantäne.")
                }
                (Locale::De, RestrictedKind::Jail) => {
                    format!("<@{user_id}> befindet sich derzeit nicht im Gefängnis.")
                }
            });
        }

        if !role_id.is_empty() && has_role {
            let c = Arc::clone(&client);
            let gid = guild_id.to_string();
            let uid = user_id.to_string();
            let r = role_id.clone();
            if let Err(err) = self
                .api_queue
                .run(guild_id, move || {
                    let c = Arc::clone(&c);
                    let gid = gid.clone();
                    let uid = uid.clone();
                    let r = r.clone();
                    async move { c.guild_member_role_remove(&gid, &uid, &r).await }
                })
                .await
            {
                return Err(format!("Failed to remove {} role: {err}", kind.as_str()));
            }
        }

        let other_kind = match kind {
            RestrictedKind::Quarantine => RestrictedKind::Jail,
            RestrictedKind::Jail => RestrictedKind::Quarantine,
        };
        let (other_role_id, other_allowed_ids) = match other_kind {
            RestrictedKind::Quarantine => (
                settings.quarantine_role_id.clone(),
                settings.quarantine_channel_ids.clone(),
            ),
            RestrictedKind::Jail => (
                settings.jail_role_id.clone(),
                settings.jail_channel_ids.clone(),
            ),
        };
        let other_existing = self
            .security
            .get_restricted(guild_id, user_id, other_kind.as_str())
            .await
            .map_err(|e| format!("Failed to check remaining restriction state: {e}"))?;
        let other_has_role = if !other_role_id.is_empty() {
            match client
                .member_has_role(guild_id, user_id, &other_role_id)
                .await
            {
                Ok(v) => v,
                Err(DiscordError::NilSession) => false,
                Err(err) => {
                    return Err(format!(
                        "Failed to verify {} role membership: {err}",
                        other_kind.as_str()
                    ));
                }
            }
        } else {
            false
        };
        let other_active = other_existing.is_some() || other_has_role;

        if let Some(rec) = &existing {
            if other_active {
                let other_allowed_set: HashSet<&str> =
                    other_allowed_ids.iter().map(String::as_str).collect();
                let mut merged_other = other_existing.unwrap_or_else(|| RestrictedMember {
                    guild_id: guild_id.to_string(),
                    user_id: user_id.to_string(),
                    kind: other_kind.as_str().to_string(),
                    saved_roles: Vec::new(),
                    overwritten_channel_ids: Vec::new(),
                    moderator_id: rec.moderator_id.clone(),
                    reason: rec.reason.clone(),
                    created_at_ms: rec.created_at_ms,
                });

                for r in &rec.saved_roles {
                    if r != guild_id
                        && r != &role_id
                        && r != &other_role_id
                        && !merged_other.saved_roles.contains(r)
                    {
                        merged_other.saved_roles.push(r.clone());
                    }
                }

                for ch_id in &rec.overwritten_channel_ids {
                    if other_allowed_set.contains(ch_id.as_str()) {
                        let c = Arc::clone(&client);
                        let ch = ch_id.clone();
                        let uid = user_id.to_string();
                        if let Err(err) =
                            self.api_queue
                                .run(guild_id, move || {
                                    let c = Arc::clone(&c);
                                    let ch = ch.clone();
                                    let uid = uid.clone();
                                    async move {
                                        c.channel_permission_overwrite_delete(&ch, &uid, 1).await
                                    }
                                })
                                .await
                        {
                            warn!(guild_id, user_id, channel_id = %ch_id, error = %err, "failed to remove member overwrite on allowed channel for remaining restriction");
                        }
                    } else {
                        if !merged_other.overwritten_channel_ids.contains(ch_id) {
                            merged_other.overwritten_channel_ids.push(ch_id.clone());
                        }
                        let _ = self
                            .set_overwrite_queued(
                                &client,
                                guild_id,
                                ch_id,
                                PermissionOverwriteData {
                                    id: user_id.to_string(),
                                    kind: 1,
                                    allow: 0,
                                    deny: ISOLATION_PERMS,
                                },
                            )
                            .await;
                    }
                }

                self.security
                    .upsert_restricted(merged_other)
                    .await
                    .map_err(|e| {
                        format!(
                            "Failed to preserve restriction state for {}: {e}",
                            other_kind.as_str()
                        )
                    })?;

                if !other_role_id.is_empty() && !other_has_role {
                    let c = Arc::clone(&client);
                    let gid = guild_id.to_string();
                    let uid = user_id.to_string();
                    let r = other_role_id.clone();
                    if let Err(err) = self
                        .api_queue
                        .run(guild_id, move || {
                            let c = Arc::clone(&c);
                            let gid = gid.clone();
                            let uid = uid.clone();
                            let r = r.clone();
                            async move { c.guild_member_role_add(&gid, &uid, &r).await }
                        })
                        .await
                    {
                        warn!(guild_id, user_id, role_id = %other_role_id, error = %err, "failed to ensure remaining restriction role is assigned");
                    }
                }

                if let Err(err) = self
                    .security
                    .delete_restricted(guild_id, user_id, kind.as_str())
                    .await
                {
                    warn!(
                        guild_id,
                        user_id,
                        kind = kind.as_str(),
                        error = %err,
                        "failed to delete restricted member row after full release"
                    );
                }
            } else {
                let mut failed_channels = Vec::new();
                let mut first_ch_err: Option<String> = None;

                for ch_id in &rec.overwritten_channel_ids {
                    let c = Arc::clone(&client);
                    let ch = ch_id.clone();
                    let uid = user_id.to_string();
                    if let Err(err) = self
                        .api_queue
                        .run(guild_id, move || {
                            let c = Arc::clone(&c);
                            let ch = ch.clone();
                            let uid = uid.clone();
                            async move { c.channel_permission_overwrite_delete(&ch, &uid, 1).await }
                        })
                        .await
                    {
                        warn!(guild_id, user_id, channel_id = %ch_id, error = %err, "failed to remove member overwrite on release");
                        if !err.is_not_found() {
                            failed_channels.push(ch_id.clone());
                            if first_ch_err.is_none() {
                                first_ch_err = Some(err.to_string());
                            }
                        }
                    }
                }

                let guild_roles = match client.guild_roles_list(guild_id).await {
                    Ok(roles) => roles,
                    Err(DiscordError::NilSession) => Vec::new(),
                    Err(err) => {
                        return Err(format!("Failed to list server roles for release: {err}"))
                    }
                };
                let role_map: HashMap<&str, &GuildRoleDetails> =
                    guild_roles.iter().map(|r| (r.id.as_str(), r)).collect();
                let bot_id = client.bot_user_id();
                let owner_id = match client.guild_owner_id(guild_id).await {
                    Ok(id) => id,
                    Err(DiscordError::NilSession) => String::new(),
                    Err(err) => {
                        return Err(format!("Failed to verify server owner on release: {err}"))
                    }
                };
                let bot_is_owner = !bot_id.is_empty() && bot_id == owner_id;
                let bot_pos = if bot_is_owner || bot_id.is_empty() {
                    i64::MAX
                } else {
                    match client.member_highest_role_position(guild_id, &bot_id).await {
                        Ok((p, _)) => p,
                        Err(DiscordError::NilSession) => 0,
                        Err(err) => {
                            return Err(format!(
                                "Failed to verify bot role hierarchy on release: {err}"
                            ))
                        }
                    }
                };

                let mut failed_roles = Vec::new();
                let mut first_restore_err: Option<String> = None;

                for rid in &rec.saved_roles {
                    if let Some(info) = role_map.get(rid.as_str()) {
                        if info.managed || (!bot_is_owner && info.position >= bot_pos) {
                            continue;
                        }
                    } else {
                        continue;
                    }
                    let c = Arc::clone(&client);
                    let gid = guild_id.to_string();
                    let uid = user_id.to_string();
                    let r = rid.clone();
                    if let Err(err) = self
                        .api_queue
                        .run(guild_id, move || {
                            let c = Arc::clone(&c);
                            let gid = gid.clone();
                            let uid = uid.clone();
                            let r = r.clone();
                            async move { c.guild_member_role_add(&gid, &uid, &r).await }
                        })
                        .await
                    {
                        warn!(guild_id, user_id, role_id = %rid, error = %err, "failed to restore saved role on release");
                        if !err.is_not_found() {
                            failed_roles.push(rid.clone());
                            if first_restore_err.is_none() {
                                first_restore_err = Some(err.to_string());
                            }
                        }
                    }
                }

                if !failed_roles.is_empty() || !failed_channels.is_empty() {
                    let remaining_roles_count = failed_roles.len();
                    let remaining_ch_count = failed_channels.len();
                    let mut remaining = rec.clone();
                    remaining.saved_roles = failed_roles;
                    remaining.overwritten_channel_ids = failed_channels;
                    if let Err(err) = self.security.upsert_restricted(remaining).await {
                        warn!(
                            guild_id,
                            user_id,
                            kind = kind.as_str(),
                            error = %err,
                            "failed to persist remaining restricted member state after partial release"
                        );
                    }
                    let detail = match (remaining_roles_count, remaining_ch_count) {
                        (r, c) if r > 0 && c > 0 => format!(
                            "Failed to restore {r} saved role(s) and remove {c} channel overwrite(s) for <@{user_id}>: {}; {}",
                            first_restore_err.unwrap_or_default(),
                            first_ch_err.unwrap_or_default()
                        ),
                        (r, _) if r > 0 => format!(
                            "Failed to restore {r} saved role(s) for <@{user_id}>: {}",
                            first_restore_err.unwrap_or_default()
                        ),
                        (_, c) => format!(
                            "Failed to remove {c} channel overwrite(s) for <@{user_id}>: {}",
                            first_ch_err.unwrap_or_default()
                        ),
                    };
                    return Err(detail);
                }

                if let Err(err) = self
                    .security
                    .delete_restricted(guild_id, user_id, kind.as_str())
                    .await
                {
                    warn!(
                        guild_id,
                        user_id,
                        kind = kind.as_str(),
                        error = %err,
                        "failed to delete restricted member row after full release"
                    );
                }
            }
        }

        let release_action = match kind {
            RestrictedKind::Quarantine => "Unquarantine",
            RestrictedKind::Jail => "Unjail",
        };
        self.emit_bot_log(
            client,
            ModAuditEntry {
                guild_id: guild_id.to_string(),
                event_type: kind_event_type(kind).to_string(),
                action: release_action.to_string(),
                target_id: user_id.to_string(),
                moderator_id: if actor_id.is_empty() {
                    "system".to_string()
                } else {
                    actor_id.to_string()
                },
                reason: reason.to_string(),
                details: String::new(),
            },
        )
        .await;

        Ok(match (locale, kind) {
            (Locale::En, _) => format!(
                "Released <@{user_id}> from {}. Reason: {reason}",
                kind.as_str()
            ),
            (Locale::Tr, RestrictedKind::Quarantine) => {
                format!("<@{user_id}> karantinadan çıkarıldı. Sebep: {reason}")
            }
            (Locale::Tr, RestrictedKind::Jail) => {
                format!("<@{user_id}> hapisten çıkarıldı. Sebep: {reason}")
            }
            (Locale::De, RestrictedKind::Quarantine) => {
                format!("<@{user_id}> wurde aus der Quarantäne entlassen. Grund: {reason}")
            }
            (Locale::De, RestrictedKind::Jail) => {
                format!("<@{user_id}> wurde aus dem Gefängnis entlassen. Grund: {reason}")
            }
        })
    }

    async fn ensure_restriction_role(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        kind: RestrictedKind,
        is_manual: bool,
    ) -> Result<(String, Vec<String>), String> {
        let mut settings = self
            .security
            .get_settings(guild_id)
            .await
            .map_err(|e| format!("Failed to load security settings: {e}"))?;

        let existing_roles = match client.guild_roles_list(guild_id).await {
            Ok(roles) => roles,
            Err(DiscordError::NilSession) => Vec::new(),
            Err(err) => return Err(format!("Failed to list server roles: {err}")),
        };
        let (configured_id, allowed_ids, default_name) = match kind {
            RestrictedKind::Quarantine => (
                settings.quarantine_role_id.clone(),
                settings.quarantine_channel_ids.clone(),
                self.quarantine_role_name.as_str(),
            ),
            RestrictedKind::Jail => (
                settings.jail_role_id.clone(),
                settings.jail_channel_ids.clone(),
                self.jail_role_name.as_str(),
            ),
        };

        let exists = !configured_id.is_empty()
            && is_valid_snowflake(&configured_id)
            && (existing_roles.is_empty() || existing_roles.iter().any(|r| r.id == configured_id));
        if exists {
            return Ok((configured_id, allowed_ids));
        }

        // Reuse existing role with matching name if present, else create a new one.
        if let Some(found) = existing_roles
            .iter()
            .find(|r| !r.managed && r.name.eq_ignore_ascii_case(default_name))
        {
            match kind {
                RestrictedKind::Quarantine => settings.quarantine_role_id = found.id.clone(),
                RestrictedKind::Jail => settings.jail_role_id = found.id.clone(),
            }
            self.security
                .upsert_settings(settings)
                .await
                .map_err(|e| format!("Failed to save {} role ID: {e}", kind.as_str()))?;
            return Ok((found.id.clone(), allowed_ids));
        }

        let c = Arc::clone(&client);
        let gid = guild_id.to_string();
        let role_name = default_name.to_string();
        let role_color = self.restriction_role_color;
        let created = self
            .api_queue
            .run(guild_id, move || {
                let c = Arc::clone(&c);
                let gid = gid.clone();
                let role_name = role_name.clone();
                async move {
                    c.guild_role_create(
                        &gid,
                        GuildRoleSpec {
                            name: role_name,
                            color: role_color,
                            hoist: false,
                            mentionable: false,
                            permissions: 0,
                        },
                    )
                    .await
                }
            })
            .await
            .map_err(|e| format!("Failed to create {default_name} role: {e}"))?;

        if !is_manual && created.id.is_empty() {
            return Err("Created role has empty ID".to_string());
        }

        match kind {
            RestrictedKind::Quarantine => settings.quarantine_role_id = created.id.clone(),
            RestrictedKind::Jail => settings.jail_role_id = created.id.clone(),
        }
        self.security
            .upsert_settings(settings)
            .await
            .map_err(|e| format!("Failed to save {} role ID: {e}", kind.as_str()))?;

        Ok((created.id, allowed_ids))
    }

    async fn apply_conflicting_member_denies(
        &self,
        client: &Arc<dyn DiscordClient>,
        guild_id: &str,
        user_id: &str,
        member_roles: &[String],
        allowed_channel_ids: &[String],
        channels: &[ChannelInfo],
    ) -> Result<Vec<String>, String> {
        let allowed_set: HashSet<&str> = allowed_channel_ids.iter().map(String::as_str).collect();
        let mut role_set: HashSet<&str> = member_roles.iter().map(String::as_str).collect();
        role_set.insert(guild_id);

        let mut overwritten = Vec::new();
        for ch in channels {
            if allowed_set.contains(ch.id.as_str()) {
                continue;
            }
            let has_role_allow = ch.permission_overwrites.iter().any(|ow| {
                ow.kind == 0
                    && role_set.contains(ow.id.as_str())
                    && (ow.allow & ISOLATION_PERMS) != 0
            });
            if !has_role_allow {
                continue;
            }

            let existing_member = ch
                .permission_overwrites
                .iter()
                .find(|ow| ow.kind == 1 && ow.id == user_id);
            let mut allow = existing_member.map(|o| o.allow).unwrap_or(0);
            let mut deny = existing_member.map(|o| o.deny).unwrap_or(0);
            allow &= !ISOLATION_PERMS;
            deny |= ISOLATION_PERMS;

            self.set_overwrite_queued(
                client,
                guild_id,
                &ch.id,
                PermissionOverwriteData {
                    id: user_id.to_string(),
                    kind: 1,
                    allow,
                    deny,
                },
            )
            .await?;
            overwritten.push(ch.id.clone());
        }
        Ok(overwritten)
    }

    async fn set_overwrite_queued(
        &self,
        client: &Arc<dyn DiscordClient>,
        guild_id: &str,
        channel_id: &str,
        ow: PermissionOverwriteData,
    ) -> Result<(), String> {
        let c = Arc::clone(client);
        let ch = channel_id.to_string();
        self.api_queue
            .run(guild_id, move || {
                let c = Arc::clone(&c);
                let ch = ch.clone();
                let ow = ow.clone();
                async move { c.channel_permission_overwrite_set(&ch, ow).await }
            })
            .await
            .map_err(|e| format!("Failed to update channel overwrite on <#{channel_id}>: {e}"))
    }

    pub async fn on_member_add(&self, client: Arc<dyn DiscordClient>, event: GuildMemberAdd) {
        if event.guild_id.is_empty() {
            return;
        }
        let Some(ref user) = event.member.user else {
            return;
        };
        if user.id.is_empty() {
            return;
        }

        let records = match self
            .security
            .list_restricted_for_user(&event.guild_id, &user.id)
            .await
        {
            Ok(list) => list,
            Err(err) => {
                error!(guild_id = %event.guild_id, user_id = %user.id, error = %err, "failed to load restricted records on member_add");
                return;
            }
        };
        if records.is_empty() {
            return;
        }

        let settings = match self.security.get_settings(&event.guild_id).await {
            Ok(s) => s,
            Err(err) => {
                error!(guild_id = %event.guild_id, error = %err, "failed to load security settings on member_add");
                return;
            }
        };

        let channels = client
            .guild_channels_list(&event.guild_id)
            .await
            .unwrap_or_default();

        for rec in records {
            let Some(kind) = RestrictedKind::from_str_opt(&rec.kind) else {
                continue;
            };
            let (role_id, allowed_ids) = match kind {
                RestrictedKind::Quarantine => (
                    &settings.quarantine_role_id,
                    &settings.quarantine_channel_ids,
                ),
                RestrictedKind::Jail => (&settings.jail_role_id, &settings.jail_channel_ids),
            };

            if !role_id.is_empty() {
                let c = Arc::clone(&client);
                let gid = event.guild_id.clone();
                let uid = user.id.clone();
                let rid = role_id.clone();
                if let Err(err) = self
                    .api_queue
                    .run(&event.guild_id, move || {
                        let c = Arc::clone(&c);
                        let gid = gid.clone();
                        let uid = uid.clone();
                        let rid = rid.clone();
                        async move { c.guild_member_role_add(&gid, &uid, &rid).await }
                    })
                    .await
                {
                    log_enforcement_error(
                        self.audit.as_ref(),
                        Arc::clone(&client),
                        &event.guild_id,
                        "bot_permission_error",
                        "Rejoin Restriction Failed",
                        &user.id,
                        &format!("Failed to re-apply {} role on rejoin: {err}", rec.kind),
                    )
                    .await;
                }
            }

            let mut target_channels: HashSet<String> =
                rec.overwritten_channel_ids.iter().cloned().collect();
            let allowed_set: HashSet<&str> = allowed_ids.iter().map(String::as_str).collect();
            let mut roles_check: HashSet<&str> =
                event.member.roles.iter().map(String::as_str).collect();
            roles_check.insert(&event.guild_id);

            for ch in &channels {
                if allowed_set.contains(ch.id.as_str()) {
                    continue;
                }
                if ch.permission_overwrites.iter().any(|ow| {
                    ow.kind == 0
                        && roles_check.contains(ow.id.as_str())
                        && (ow.allow & ISOLATION_PERMS) != 0
                }) {
                    target_channels.insert(ch.id.clone());
                }
            }

            for ch_id in &target_channels {
                let _ = self
                    .set_overwrite_queued(
                        &client,
                        &event.guild_id,
                        ch_id,
                        PermissionOverwriteData {
                            id: user.id.clone(),
                            kind: 1,
                            allow: 0,
                            deny: ISOLATION_PERMS,
                        },
                    )
                    .await;
            }

            self.emit_bot_log(
                Arc::clone(&client),
                ModAuditEntry {
                    guild_id: event.guild_id.clone(),
                    event_type: kind_event_type(kind).to_string(),
                    action: format!("{} Re-applied (Rejoin)", kind_label(kind)),
                    target_id: user.id.clone(),
                    moderator_id: "system".to_string(),
                    reason: format!("Rejoin evasion prevented (original reason: {})", rec.reason),
                    details: String::new(),
                },
            )
            .await;
        }
    }

    pub async fn on_channel_create(
        &self,
        client: Arc<dyn DiscordClient>,
        event: ChannelCreateEvent,
    ) {
        if event.guild_id.is_empty() || event.channel_id.is_empty() {
            return;
        }
        if self
            .suppression
            .as_ref()
            .is_some_and(|g| g.is_suppressed(&event.guild_id))
        {
            return;
        }

        let settings = match self.security.get_settings(&event.guild_id).await {
            Ok(s) => s,
            Err(err) => {
                error!(guild_id = %event.guild_id, error = %err, "failed to load security settings on channel_create");
                return;
            }
        };

        let mut role_ids_to_deny = Vec::new();
        if !settings.quarantine_role_id.is_empty()
            && !settings.quarantine_channel_ids.contains(&event.channel_id)
        {
            role_ids_to_deny.push(settings.quarantine_role_id);
        }
        if !settings.jail_role_id.is_empty()
            && !settings.jail_channel_ids.contains(&event.channel_id)
            && !role_ids_to_deny.contains(&settings.jail_role_id)
        {
            role_ids_to_deny.push(settings.jail_role_id);
        }

        for rid in role_ids_to_deny {
            if let Err(err) = self
                .set_overwrite_queued(
                    &client,
                    &event.guild_id,
                    &event.channel_id,
                    PermissionOverwriteData {
                        id: rid.clone(),
                        kind: 0,
                        allow: 0,
                        deny: ISOLATION_PERMS,
                    },
                )
                .await
            {
                warn!(guild_id = %event.guild_id, channel_id = %event.channel_id, role_id = %rid, error = %err, "failed to sync restriction overwrite on new channel");
            }
        }
    }

    async fn emit_bot_log(&self, client: Arc<dyn DiscordClient>, entry: ModAuditEntry) {
        if let Some(audit) = &self.audit {
            audit.log_bot_action(client, entry).await;
        }
    }
}

#[async_trait]
impl QuarantineEnforcer for QuarantineService {
    async fn apply_quarantine(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        user_id: &str,
        actor_id: &str,
        reason: &str,
    ) -> Result<String, String> {
        self.apply_restriction(
            client,
            guild_id,
            user_id,
            actor_id,
            reason,
            RestrictedKind::Quarantine,
            false,
            Locale::En,
        )
        .await
    }

    async fn apply_jail(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        user_id: &str,
        actor_id: &str,
        reason: &str,
    ) -> Result<String, String> {
        self.apply_restriction(
            client,
            guild_id,
            user_id,
            actor_id,
            reason,
            RestrictedKind::Jail,
            false,
            Locale::En,
        )
        .await
    }
}

fn kind_label(kind: RestrictedKind) -> &'static str {
    match kind {
        RestrictedKind::Quarantine => "Quarantine",
        RestrictedKind::Jail => "Jail",
    }
}

fn kind_label_loc(kind: RestrictedKind, locale: Locale) -> &'static str {
    match kind {
        RestrictedKind::Quarantine => pick(locale, "Quarantine", "Karantina", "Quarantäne"),
        RestrictedKind::Jail => pick(locale, "Jail", "Hapis", "Gefängnis"),
    }
}

fn kind_event_type(kind: RestrictedKind) -> &'static str {
    match kind {
        RestrictedKind::Quarantine => "bot_quarantine",
        RestrictedKind::Jail => "bot_jail",
    }
}

pub fn register(
    router: &Router,
    security: Arc<SecurityRepo>,
    rules: Option<Arc<RuleRepo>>,
    api_queue: Arc<ApiQueue>,
    suppression: Option<Arc<ActiveOperationGuard>>,
    audit: Option<Arc<dyn ModAuditLogger>>,
) -> Arc<QuarantineService> {
    register_with_config(
        router,
        security,
        rules,
        api_queue,
        suppression,
        audit,
        &SecurityConfig::default(),
    )
}

pub fn register_with_config(
    router: &Router,
    security: Arc<SecurityRepo>,
    rules: Option<Arc<RuleRepo>>,
    api_queue: Arc<ApiQueue>,
    suppression: Option<Arc<ActiveOperationGuard>>,
    audit: Option<Arc<dyn ModAuditLogger>>,
    cfg: &SecurityConfig,
) -> Arc<QuarantineService> {
    let svc = Arc::new(
        QuarantineService::new(security, rules, api_queue, suppression, audit)
            .with_security_config(cfg),
    );
    let guild_ctx = Some(vec![InteractionContextType::Guild]);

    // /quarantine
    {
        let s = Arc::clone(&svc);
        router.register_command(
            CommandDef {
                name: "quarantine".to_string(),
                description: "Quarantine a member, isolating them from server channels".to_string(),
                description_localizations: tr_de_loc(
                    "Bir üyeyi karantinaya alarak sunucu kanallarından izole et",
                    "Stelle ein Mitglied unter Quarantäne und isoliere es von Kanälen",
                ),
                default_member_permissions: Some(Permissions::MODERATE_MEMBERS),
                dm_permission: Some(false),
                contexts: guild_ctx.clone(),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::User,
                        name: "user".to_string(),
                        description: "Member to quarantine".to_string(),
                        required: true,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "reason".to_string(),
                        description: "Reason for quarantine".to_string(),
                        required: false,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            Permissions::MODERATE_MEMBERS,
            move |client, interaction| {
                let s = Arc::clone(&s);
                Box::pin(async move {
                    s.handle_quarantine_cmd(client, interaction, RestrictedKind::Quarantine)
                        .await;
                })
            },
        );
    }

    // /unquarantine
    {
        let s = Arc::clone(&svc);
        router.register_command(
            CommandDef {
                name: "unquarantine".to_string(),
                description: "Release a member from quarantine and restore their roles".to_string(),
                description_localizations: tr_de_loc(
                    "Bir üyeyi karantinadan çıkar ve rollerini geri yükle",
                    "Entlasse ein Mitglied aus der Quarantäne und stelle Rollen wieder her",
                ),
                default_member_permissions: Some(Permissions::MODERATE_MEMBERS),
                dm_permission: Some(false),
                contexts: guild_ctx.clone(),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::User,
                        name: "user".to_string(),
                        description: "Member to unquarantine".to_string(),
                        required: true,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "reason".to_string(),
                        description: "Reason for releasing quarantine".to_string(),
                        required: false,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            Permissions::MODERATE_MEMBERS,
            move |client, interaction| {
                let s = Arc::clone(&s);
                Box::pin(async move {
                    s.handle_release_cmd(client, interaction, RestrictedKind::Quarantine)
                        .await;
                })
            },
        );
    }

    // /jail
    {
        let s = Arc::clone(&svc);
        router.register_command(
            CommandDef {
                name: "jail".to_string(),
                description: "Send a member to jail, restricting channel access".to_string(),
                description_localizations: tr_de_loc(
                    "Bir üyeyi hapse göndererek kanal erişimini kısıtla",
                    "Schicke ein Mitglied ins Gefängnis und schränke den Kanalzugriff ein",
                ),
                default_member_permissions: Some(Permissions::MODERATE_MEMBERS),
                dm_permission: Some(false),
                contexts: guild_ctx.clone(),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::User,
                        name: "user".to_string(),
                        description: "Member to jail".to_string(),
                        required: true,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::Integer,
                        name: "rule_number".to_string(),
                        description: "Optional server rule violated (from /rules)".to_string(),
                        required: false,
                        min_value: Some(1),
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "reason".to_string(),
                        description: "Reason for jailing the member".to_string(),
                        required: false,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            Permissions::MODERATE_MEMBERS,
            move |client, interaction| {
                let s = Arc::clone(&s);
                Box::pin(async move {
                    s.handle_quarantine_cmd(client, interaction, RestrictedKind::Jail)
                        .await;
                })
            },
        );
    }

    // /unjail
    {
        let s = Arc::clone(&svc);
        router.register_command(
            CommandDef {
                name: "unjail".to_string(),
                description: "Release a member from jail and restore their roles".to_string(),
                description_localizations: tr_de_loc(
                    "Bir üyeyi hapisten çıkar ve rollerini geri yükle",
                    "Entlasse ein Mitglied aus dem Gefängnis und stelle Rollen wieder her",
                ),
                default_member_permissions: Some(Permissions::MODERATE_MEMBERS),
                dm_permission: Some(false),
                contexts: guild_ctx,
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::User,
                        name: "user".to_string(),
                        description: "Member to unjail".to_string(),
                        required: true,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "reason".to_string(),
                        description: "Reason for releasing from jail".to_string(),
                        required: false,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            Permissions::MODERATE_MEMBERS,
            move |client, interaction| {
                let s = Arc::clone(&s);
                Box::pin(async move {
                    s.handle_release_cmd(client, interaction, RestrictedKind::Jail)
                        .await;
                })
            },
        );
    }

    // Rejoin & new channel hooks
    {
        let s = Arc::clone(&svc);
        router.register_member_add(move |client, ev| {
            let s = Arc::clone(&s);
            Box::pin(async move {
                s.on_member_add(client, ev).await;
            })
        });
    }
    {
        let s = Arc::clone(&svc);
        router.register_channel_create(move |client, ev| {
            let s = Arc::clone(&s);
            Box::pin(async move {
                s.on_channel_create(client, ev).await;
            })
        });
    }

    svc
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::SqliteDb;

    #[test]
    fn isolation_perms_and_labels() {
        assert_eq!(kind_label(RestrictedKind::Quarantine), "Quarantine");
        assert_eq!(kind_label(RestrictedKind::Jail), "Jail");
        assert_eq!(
            kind_event_type(RestrictedKind::Quarantine),
            "bot_quarantine"
        );
        assert_eq!(kind_event_type(RestrictedKind::Jail), "bot_jail");
        assert_ne!(ISOLATION_PERMS & Permissions::VIEW_CHANNEL, 0);
        assert_ne!(ISOLATION_PERMS & Permissions::SEND_MESSAGES, 0);
    }

    #[tokio::test]
    async fn restricted_kind_roundtrip_smoke() {
        assert_eq!(
            RestrictedKind::from_str_opt(RestrictedKind::Quarantine.as_str()),
            Some(RestrictedKind::Quarantine)
        );
        assert_eq!(
            RestrictedKind::from_str_opt(RestrictedKind::Jail.as_str()),
            Some(RestrictedKind::Jail)
        );
        assert_eq!(RestrictedKind::from_str_opt("unknown"), None);

        let db = SqliteDb::open(":memory:").unwrap();
        db.migrate().unwrap();
        let repo = Arc::new(SecurityRepo::new(db));
        let _svc = QuarantineService::new(
            repo.clone(),
            None,
            Arc::new(ApiQueue::for_tests()),
            None,
            None,
        );

        let entry = RestrictedMember {
            guild_id: "g-1".to_string(),
            user_id: "u-1".to_string(),
            kind: RestrictedKind::Quarantine.as_str().to_string(),
            saved_roles: vec!["r-1".to_string(), "r-2".to_string()],
            overwritten_channel_ids: vec!["c-1".to_string()],
            moderator_id: "mod-1".to_string(),
            reason: "raid".to_string(),
            created_at_ms: 1_700_000_000_000,
        };
        repo.upsert_restricted(entry.clone()).await.unwrap();

        let fetched = repo
            .get_restricted("g-1", "u-1", RestrictedKind::Quarantine.as_str())
            .await
            .unwrap()
            .expect("restricted entry should exist after upsert");
        assert_eq!(fetched.saved_roles, vec!["r-1", "r-2"]);
        assert_eq!(fetched.overwritten_channel_ids, vec!["c-1"]);
        assert_eq!(fetched.reason, "raid");

        let list = repo.list_restricted_for_user("g-1", "u-1").await.unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].kind, RestrictedKind::Quarantine.as_str());

        assert!(repo
            .delete_restricted("g-1", "u-1", RestrictedKind::Quarantine.as_str())
            .await
            .unwrap());
        assert!(repo
            .get_restricted("g-1", "u-1", RestrictedKind::Quarantine.as_str())
            .await
            .unwrap()
            .is_none());
    }
}
