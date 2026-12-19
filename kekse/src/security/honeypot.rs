use std::sync::Arc;

use tracing::warn;

use crate::bot::{
    check_bot_hierarchy_over_member, is_valid_snowflake, log_enforcement_error, truncate_runes,
    ChannelType, CreateChannelSpec, DiscordClient, DiscordError, ModAuditEntry, ModAuditLogger,
    QuarantineEnforcer,
};
use crate::config::SecurityConfig;
use crate::moderation::resolve_rule_reason_with_repo;
use crate::store::{BypassScope, RuleRepo, SecurityRepo, StoreError};

#[derive(Clone)]
pub struct HoneypotService {
    security: Arc<SecurityRepo>,
    rules: Arc<RuleRepo>,
    quarantine: Option<Arc<dyn QuarantineEnforcer>>,
    audit: Option<Arc<dyn ModAuditLogger>>,
    honeypot_channel_name: String,
    honeypot_ban_delete_days: u8,
}

impl HoneypotService {
    pub fn new(
        security: Arc<SecurityRepo>,
        rules: Arc<RuleRepo>,
        quarantine: Option<Arc<dyn QuarantineEnforcer>>,
        audit: Option<Arc<dyn ModAuditLogger>>,
    ) -> Self {
        Self {
            security,
            rules,
            quarantine,
            audit,
            honeypot_channel_name: "honeypot".to_string(),
            honeypot_ban_delete_days: 1,
        }
    }

    pub fn with_security_config(mut self, cfg: &SecurityConfig) -> Self {
        let name = cfg.honeypot_channel_name.trim();
        if !name.is_empty() {
            self.honeypot_channel_name = name.to_string();
        }
        self.honeypot_ban_delete_days = cfg.honeypot_ban_delete_days.min(7);
        self
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn enable(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        actor_id: &str,
        channel_id: Option<String>,
        action: &str,
        rule_number: Option<i64>,
        delete_days: Option<i64>,
    ) -> Result<(String, String), String> {
        if guild_id.is_empty() {
            return Err("Guild ID is required.".to_string());
        }

        let norm_action = action.trim().to_ascii_lowercase();
        if !matches!(norm_action.as_str(), "kick" | "rule_ban" | "quarantine") {
            return Err(format!(
                "Invalid honeypot action `{action}`. Use `quarantine`, `kick`, or `rule_ban`."
            ));
        }

        if norm_action == "rule_ban" {
            let Some(rn) = rule_number else {
                return Err(
                    "A valid `rule_number` (>= 1) is required when honeypot action is `rule_ban`."
                        .to_string(),
                );
            };
            if rn < 1 {
                return Err("`rule_number` must be >= 1.".to_string());
            }
            match self.rules.get(guild_id, rn).await {
                Ok(_) => {}
                Err(StoreError::RuleNotFound) => {
                    return Err(format!(
                        "Rule #{rn} does not exist. Create it with `/rules-manage` before binding honeypot `rule_ban`."
                    ));
                }
                Err(err) => {
                    return Err(format!("Failed to validate rule #{rn}: {err}"));
                }
            }
        }

        let days = delete_days.unwrap_or(i64::from(self.honeypot_ban_delete_days));
        if !(0..=7).contains(&days) {
            return Err("`delete_days` must be between 0 and 7.".to_string());
        }

        let mut settings = self
            .security
            .get_settings(guild_id)
            .await
            .map_err(|e| format!("Failed to load security settings: {e}"))?;

        let channels = client
            .guild_channels_list(guild_id)
            .await
            .unwrap_or_default();

        let resolved_channel_id = if let Some(cid_raw) = channel_id.filter(|s| !s.trim().is_empty())
        {
            let cid = cid_raw.trim();
            if !is_valid_snowflake(cid) {
                return Err("Selected honeypot channel ID is invalid.".to_string());
            }
            match client.channel_guild_id(cid).await {
                Ok(ch_guild) => {
                    if !ch_guild.is_empty() && ch_guild != guild_id {
                        return Err(
                            "Selected honeypot channel does not belong to this server.".to_string()
                        );
                    }
                }
                Err(DiscordError::NilSession) => {}
                Err(err) => {
                    return Err(format!("Failed to verify honeypot channel: {err}"));
                }
            }
            cid.to_string()
        } else if !settings.honeypot_channel_id.is_empty()
            && channels
                .iter()
                .any(|c| c.id == settings.honeypot_channel_id)
        {
            settings.honeypot_channel_id.clone()
        } else if let Some(existing) = channels.iter().find(|c| {
            c.kind == ChannelType::GuildText
                && c.name.eq_ignore_ascii_case(&self.honeypot_channel_name)
        }) {
            existing.id.clone()
        } else {
            let ch_name = self.honeypot_channel_name.clone();
            let created = client
                .guild_channel_create(
                    guild_id,
                    CreateChannelSpec {
                        name: ch_name.clone(),
                        kind: ChannelType::GuildText,
                        topic: Some(
                            "Automated honeypot trap. Any message sent here triggers security enforcement."
                                .to_string(),
                        ),
                        ..Default::default()
                    },
                )
                .await
                .map_err(|e| format!("Failed to auto-create #{ch_name} channel: {e}"))?;
            created.id
        };

        settings.honeypot_enabled = true;
        settings.honeypot_channel_id = resolved_channel_id.clone();
        settings.honeypot_action = norm_action.clone();
        settings.honeypot_rule_number = if norm_action == "rule_ban" {
            rule_number
        } else {
            None
        };
        settings.honeypot_delete_days = days;

        self.security
            .upsert_settings(settings)
            .await
            .map_err(|e| format!("Failed to save honeypot settings: {e}"))?;

        if let Some(audit) = &self.audit {
            audit
                .log_bot_action(
                    client,
                    ModAuditEntry {
                        guild_id: guild_id.to_string(),
                        event_type: "bot_honeypot".to_string(),
                        action: "Honeypot Enabled".to_string(),
                        target_id: resolved_channel_id.clone(),
                        moderator_id: actor_id.to_string(),
                        reason: format!("Honeypot enabled with action `{norm_action}`"),
                        details: format!("Channel: <#{resolved_channel_id}>"),
                    },
                )
                .await;
        }

        Ok((resolved_channel_id, norm_action))
    }

    pub async fn disable(&self, guild_id: &str) -> Result<(), String> {
        if guild_id.is_empty() {
            return Err("Guild ID is required.".to_string());
        }
        let mut settings = self
            .security
            .get_settings(guild_id)
            .await
            .map_err(|e| format!("Failed to load security settings: {e}"))?;
        settings.honeypot_enabled = false;
        self.security
            .upsert_settings(settings)
            .await
            .map_err(|e| format!("Failed to save honeypot settings: {e}"))
    }

    /// Returns `true` if the message hit the honeypot and was deleted (short-circuits pipeline).
    #[allow(clippy::too_many_arguments)]
    pub async fn inspect_message(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        channel_id: &str,
        message_id: &str,
        author_id: &str,
        webhook_id: Option<&str>,
        member_roles: &[String],
    ) -> bool {
        if guild_id.is_empty() || channel_id.is_empty() || message_id.is_empty() {
            return false;
        }

        let settings = match self.security.get_settings(guild_id).await {
            Ok(s) => s,
            Err(err) => {
                warn!(guild_id, error = %err, "failed to load security settings for honeypot");
                return false;
            }
        };

        if !settings.honeypot_enabled
            || settings.honeypot_channel_id.is_empty()
            || channel_id != settings.honeypot_channel_id
        {
            return false;
        }

        if webhook_id.is_some() || author_id.is_empty() {
            return false;
        }

        let bot_id = client.bot_user_id();
        if !bot_id.is_empty() && author_id == bot_id {
            return false;
        }

        if let Ok(owner_id) = client.guild_owner_id(guild_id).await {
            if !owner_id.is_empty() && author_id == owner_id {
                return false;
            }
        }

        if self
            .security
            .is_bypassed(
                guild_id,
                channel_id,
                author_id,
                member_roles,
                BypassScope::Honeypot.as_str(),
            )
            .await
            .unwrap_or(false)
        {
            return false;
        }

        // Immediately delete the trap message.
        if let Err(err) = client.message_delete(channel_id, message_id).await {
            warn!(
                guild_id,
                channel_id,
                message_id,
                error = %err,
                "failed to delete honeypot message"
            );
        }

        // Enforce bot role hierarchy before punishing.
        if let Err(err) =
            check_bot_hierarchy_over_member(client.as_ref(), guild_id, author_id).await
        {
            log_enforcement_error(
                self.audit.as_ref(),
                client,
                guild_id,
                "bot_hierarchy_error",
                "Honeypot",
                author_id,
                &err,
            )
            .await;
            return true;
        }

        let actor_id = if bot_id.is_empty() {
            "system".to_string()
        } else {
            bot_id
        };

        let outcome_detail = match settings.honeypot_action.as_str() {
            "kick" => {
                let reason = "Triggered honeypot channel";
                match client
                    .guild_member_delete_with_reason(guild_id, author_id, reason)
                    .await
                {
                    Ok(()) => "Action: Kick".to_string(),
                    Err(err) => {
                        let msg = format!("Honeypot kick failed: {err}");
                        log_enforcement_error(
                            self.audit.as_ref(),
                            client,
                            guild_id,
                            "bot_permission_error",
                            "Honeypot Kick",
                            author_id,
                            &msg,
                        )
                        .await;
                        return true;
                    }
                }
            }
            "rule_ban" => {
                let rule_num = settings.honeypot_rule_number.unwrap_or(0);
                let resolved_reason = if rule_num >= 1 {
                    resolve_rule_reason_with_repo(
                        Some(self.rules.as_ref()),
                        guild_id,
                        rule_num,
                        "Triggered honeypot channel",
                    )
                    .await
                    .unwrap_or_else(|_| format!("Rule #{rule_num}: Triggered honeypot channel"))
                } else {
                    "Triggered honeypot channel".to_string()
                };

                let delete_days = u8::try_from(settings.honeypot_delete_days.clamp(0, 7))
                    .unwrap_or(self.honeypot_ban_delete_days);
                if let Some(audit) = &self.audit {
                    audit.mark_mod_action(guild_id, author_id, "ban");
                }
                match client
                    .guild_ban_create_with_reason(
                        guild_id,
                        author_id,
                        &truncate_runes(&resolved_reason, 512),
                        delete_days,
                    )
                    .await
                {
                    Ok(()) => format!(
                        "Action: RuleBan (Rule #{rule_num}, delete_days={delete_days}) | {resolved_reason}"
                    ),
                    Err(err) => {
                        if let Some(audit) = &self.audit {
                            audit.clear_mod_action(guild_id, author_id, "ban");
                        }
                        let msg = format!("Honeypot rule_ban failed: {err}");
                        log_enforcement_error(
                            self.audit.as_ref(),
                            client,
                            guild_id,
                            "bot_permission_error",
                            "Honeypot RuleBan",
                            author_id,
                            &msg,
                        )
                        .await;
                        return true;
                    }
                }
            }
            _ => {
                // Default: "quarantine"
                if let Some(q) = &self.quarantine {
                    match q
                        .apply_quarantine(
                            client.clone(),
                            guild_id,
                            author_id,
                            &actor_id,
                            "Triggered honeypot channel",
                        )
                        .await
                    {
                        Ok(msg) => format!("Action: Quarantine | {msg}"),
                        Err(err) => {
                            let ev_tag = if err.to_ascii_lowercase().contains("administrator")
                                || err.to_ascii_lowercase().contains("hierarchy")
                                || err.to_ascii_lowercase().contains("owner")
                            {
                                "bot_hierarchy_error"
                            } else {
                                "bot_permission_error"
                            };
                            log_enforcement_error(
                                self.audit.as_ref(),
                                client,
                                guild_id,
                                ev_tag,
                                "Honeypot Quarantine",
                                author_id,
                                &err,
                            )
                            .await;
                            return true;
                        }
                    }
                } else {
                    log_enforcement_error(
                        self.audit.as_ref(),
                        client,
                        guild_id,
                        "bot_permission_error",
                        "Honeypot Quarantine",
                        author_id,
                        "Quarantine service is not configured",
                    )
                    .await;
                    return true;
                }
            }
        };

        if let Some(audit) = &self.audit {
            audit
                .log_bot_action(
                    client,
                    ModAuditEntry {
                        guild_id: guild_id.to_string(),
                        event_type: "bot_honeypot".to_string(),
                        action: format!("Honeypot ({})", settings.honeypot_action),
                        target_id: author_id.to_string(),
                        moderator_id: actor_id,
                        reason: format!("Posted message in honeypot channel <#{channel_id}>"),
                        details: truncate_runes(&outcome_detail, 1024),
                    },
                )
                .await;
        }

        true
    }
}
