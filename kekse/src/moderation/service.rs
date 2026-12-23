use std::sync::Arc;
use std::time::Duration as StdDuration;

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use thiserror::Error;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{error, warn};

use crate::bot::{
    apply_guild_theme, truncate_runes, DiscordClient, DiscordError, Embed, EmbedField,
    ModAuditEntry, ModAuditLogger, Permissions, DEFAULT_EMBED_COLOR,
};
use crate::config::ModerationConfig;
use crate::store::{
    GuildRepo, LogEventType, RuleRepo, StoreError, TimedBan, TimedBanRepo, WarningRepo,
};

use super::duration::{format_duration, parse_duration};

const DEFAULT_REASON: &str = "No reason provided";
const DEFAULT_BAN_EXPIRY_INTERVAL: StdDuration = StdDuration::from_secs(15);
pub const DEFAULT_CLEAR_COUNT: i64 = 10;
pub const MAX_CLEAR_COUNT: i64 = 100;

const ERR_INVALID_DURATION: &str =
    "duration must be positive and at most 28 days (e.g. 10m, 2h, 4d)";
const ERR_SELF_OR_BOT_TARGET: &str = "you cannot target yourself or the bot";
const ERR_MISSING_TARGET: &str = "target user is required";

#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("{0}")]
pub struct ModerationError(pub String);

#[derive(Clone)]
pub struct ModerationService {
    guilds: Option<Arc<GuildRepo>>,
    warnings: Option<Arc<WarningRepo>>,
    rules: Option<Arc<RuleRepo>>,
    timed_bans: Option<Arc<TimedBanRepo>>,
    audit: Option<Arc<dyn ModAuditLogger>>,
    recent_warnings_limit: usize,
    default_embed_color: u32,
}

impl ModerationService {
    pub fn new(
        guilds: Option<Arc<GuildRepo>>,
        warnings: Option<Arc<WarningRepo>>,
        rules: Option<Arc<RuleRepo>>,
    ) -> Self {
        Self::with_deps(guilds, warnings, rules, None, None)
    }

    pub fn with_deps(
        guilds: Option<Arc<GuildRepo>>,
        warnings: Option<Arc<WarningRepo>>,
        rules: Option<Arc<RuleRepo>>,
        timed_bans: Option<Arc<TimedBanRepo>>,
        audit: Option<Arc<dyn ModAuditLogger>>,
    ) -> Self {
        Self::with_config(
            guilds,
            warnings,
            rules,
            timed_bans,
            audit,
            &ModerationConfig::default(),
            DEFAULT_EMBED_COLOR,
        )
    }

    pub fn with_config(
        guilds: Option<Arc<GuildRepo>>,
        warnings: Option<Arc<WarningRepo>>,
        rules: Option<Arc<RuleRepo>>,
        timed_bans: Option<Arc<TimedBanRepo>>,
        audit: Option<Arc<dyn ModAuditLogger>>,
        cfg: &ModerationConfig,
        default_embed_color: u32,
    ) -> Self {
        Self {
            guilds,
            warnings,
            rules,
            timed_bans,
            audit,
            recent_warnings_limit: cfg.recent_warnings_limit.max(1),
            default_embed_color,
        }
    }

    pub fn with_runtime_config(mut self, cfg: &ModerationConfig, default_embed_color: u32) -> Self {
        self.recent_warnings_limit = cfg.recent_warnings_limit.max(1);
        self.default_embed_color = default_embed_color;
        self
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn ban(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        mod_id: &str,
        target_id: &str,
        rule_number: i64,
        reason: &str,
        delete_days: i64,
        duration_str: &str,
    ) -> Result<String, ModerationError> {
        validate_moderation_target_with_options(
            client.as_ref(),
            guild_id,
            mod_id,
            target_id,
            Permissions::BAN_MEMBERS,
            false,
            true,
        )
        .await?;

        let trimmed_duration = duration_str.trim();
        let ban_duration = if trimmed_duration.is_empty() {
            None
        } else {
            let parsed =
                parse_duration(trimmed_duration).map_err(|e| ModerationError(e.to_string()))?;
            if self.timed_bans.is_none() {
                return Err(ModerationError(
                    "timed bans repository is not configured".to_string(),
                ));
            }
            Some(parsed)
        };

        let full_reason = self
            .resolve_rule_reason(guild_id, rule_number, reason)
            .await?;
        if !(0..=7).contains(&delete_days) {
            return Err(ModerationError(
                "delete_days must be between 0 and 7".to_string(),
            ));
        }
        let delete_days_u8 = delete_days as u8;

        if let Some(audit) = &self.audit {
            audit.mark_mod_action(guild_id, target_id, "ban");
        }
        if let Err(err) = client
            .guild_ban_create_with_reason(
                guild_id,
                target_id,
                &truncate_runes(&full_reason, 512),
                delete_days_u8,
            )
            .await
        {
            if let Some(audit) = &self.audit {
                audit.clear_mod_action(guild_id, target_id, "ban");
            }
            return Err(ModerationError(format!("failed to ban user: {err}")));
        }

        let Some(ban_duration) = ban_duration else {
            if let Some(timed_bans) = &self.timed_bans {
                if let Err(err) = timed_bans.delete(guild_id, target_id).await {
                    warn!(
                        guild_id,
                        user_id = target_id,
                        error = %err,
                        "failed to clear stale timed ban after permanent ban"
                    );
                }
            }
            self.emit_audit(
                &client,
                ModAuditEntry {
                    guild_id: guild_id.to_string(),
                    event_type: LogEventType::ModBan.as_str().to_string(),
                    action: "Ban".to_string(),
                    target_id: target_id.to_string(),
                    moderator_id: mod_id.to_string(),
                    reason: full_reason.clone(),
                    details: String::new(),
                },
            )
            .await;
            return Ok(format!("Banned <@{target_id}>. Reason: {full_reason}"));
        };

        let now = Utc::now();
        let expires_at = now + ban_duration;
        let formatted_duration = format_duration(ban_duration);
        let details = format!(
            "Duration: {formatted_duration} (expires {})",
            expires_at.to_rfc3339_opts(SecondsFormat::Secs, true)
        );

        let timed_bans = self
            .timed_bans
            .as_ref()
            .expect("timed_bans checked before ban");
        if let Err(err) = timed_bans
            .upsert(TimedBan {
                guild_id: guild_id.to_string(),
                user_id: target_id.to_string(),
                moderator_id: mod_id.to_string(),
                reason: full_reason.clone(),
                expires_at: Some(expires_at),
                created_at: Some(now),
            })
            .await
        {
            error!(
                guild_id,
                user_id = target_id,
                error = %err,
                "failed to persist timed ban"
            );
            if let Some(audit) = &self.audit {
                audit.mark_mod_action(guild_id, target_id, "unban");
            }
            match client.guild_ban_delete(guild_id, target_id).await {
                Ok(()) => {
                    if let Some(audit) = &self.audit {
                        audit.clear_mod_action(guild_id, target_id, "ban");
                    }
                    return Err(ModerationError(format!(
                        "failed to save timed ban expiry; ban was rolled back: {err}"
                    )));
                }
                Err(rb_err) => {
                    if let Some(audit) = &self.audit {
                        audit.clear_mod_action(guild_id, target_id, "unban");
                    }
                    error!(
                        guild_id,
                        user_id = target_id,
                        upsert_error = %err,
                        rollback_error = %rb_err,
                        "failed to roll back ban after timed ban upsert failure"
                    );
                }
            }
            self.emit_audit(
                &client,
                ModAuditEntry {
                    guild_id: guild_id.to_string(),
                    event_type: LogEventType::ModBan.as_str().to_string(),
                    action: "Ban".to_string(),
                    target_id: target_id.to_string(),
                    moderator_id: mod_id.to_string(),
                    reason: full_reason,
                    details: format!("{details} (timed ban save & rollback failed)"),
                },
            )
            .await;
            return Err(ModerationError(format!(
                "banned <@{target_id}>, but failed to save timed ban expiry: {err}"
            )));
        }

        self.emit_audit(
            &client,
            ModAuditEntry {
                guild_id: guild_id.to_string(),
                event_type: LogEventType::ModBan.as_str().to_string(),
                action: "Ban".to_string(),
                target_id: target_id.to_string(),
                moderator_id: mod_id.to_string(),
                reason: full_reason.clone(),
                details,
            },
        )
        .await;

        Ok(format!(
            "Banned <@{target_id}> for {formatted_duration} (expires <t:{}:R>). Reason: {full_reason}",
            expires_at.timestamp()
        ))
    }

    pub async fn unban(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        mod_id: &str,
        target_id: &str,
        reason: &str,
    ) -> Result<String, ModerationError> {
        validate_moderation_target_with_options(
            client.as_ref(),
            guild_id,
            mod_id,
            target_id,
            Permissions::BAN_MEMBERS,
            false,
            true,
        )
        .await?;
        let full_reason = normalize_reason(reason);

        if let Some(audit) = &self.audit {
            audit.mark_mod_action(guild_id, target_id, "unban");
        }
        if let Err(err) = client.guild_ban_delete(guild_id, target_id).await {
            if let Some(audit) = &self.audit {
                audit.clear_mod_action(guild_id, target_id, "unban");
            }
            if err.is_unknown_ban() {
                if let Some(timed_bans) = &self.timed_bans {
                    if let Err(del_err) = timed_bans.delete(guild_id, target_id).await {
                        warn!(
                            guild_id,
                            user_id = target_id,
                            error = %del_err,
                            "failed to clear stale timed ban on unknown ban"
                        );
                    }
                }
                return Err(ModerationError(format!(
                    "User <@{target_id}> is not currently banned."
                )));
            }
            return Err(ModerationError(format!("failed to unban user: {err}")));
        }

        if let Some(timed_bans) = &self.timed_bans {
            if let Err(err) = timed_bans.delete(guild_id, target_id).await {
                warn!(
                    guild_id,
                    user_id = target_id,
                    error = %err,
                    "failed to delete timed ban record after unban"
                );
            }
        }

        self.emit_audit(
            &client,
            ModAuditEntry {
                guild_id: guild_id.to_string(),
                event_type: LogEventType::ModUnban.as_str().to_string(),
                action: "Unban".to_string(),
                target_id: target_id.to_string(),
                moderator_id: mod_id.to_string(),
                reason: full_reason.clone(),
                details: String::new(),
            },
        )
        .await;

        Ok(format!("Unbanned <@{target_id}>. Reason: {full_reason}"))
    }

    pub async fn kick(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        mod_id: &str,
        target_id: &str,
        rule_number: i64,
        reason: &str,
    ) -> Result<String, ModerationError> {
        validate_moderation_target_with_options(
            client.as_ref(),
            guild_id,
            mod_id,
            target_id,
            Permissions::KICK_MEMBERS,
            false,
            false,
        )
        .await?;
        let full_reason = self
            .resolve_rule_reason(guild_id, rule_number, reason)
            .await?;

        client
            .guild_member_delete_with_reason(
                guild_id,
                target_id,
                &truncate_runes(&full_reason, 512),
            )
            .await
            .map_err(|err| ModerationError(format!("failed to kick user: {err}")))?;

        self.emit_audit(
            &client,
            ModAuditEntry {
                guild_id: guild_id.to_string(),
                event_type: LogEventType::ModKick.as_str().to_string(),
                action: "Kick".to_string(),
                target_id: target_id.to_string(),
                moderator_id: mod_id.to_string(),
                reason: full_reason.clone(),
                details: String::new(),
            },
        )
        .await;

        Ok(format!("Kicked <@{target_id}>. Reason: {full_reason}"))
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn timeout(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        mod_id: &str,
        target_id: &str,
        duration_str: &str,
        rule_number: i64,
        reason: &str,
    ) -> Result<String, ModerationError> {
        validate_moderation_target_with_options(
            client.as_ref(),
            guild_id,
            mod_id,
            target_id,
            Permissions::MODERATE_MEMBERS,
            true,
            false,
        )
        .await?;
        let d = parse_timeout_duration(duration_str)?;
        let full_reason = self
            .resolve_rule_reason(guild_id, rule_number, reason)
            .await?;

        let until = Utc::now() + d;
        if let Some(audit) = &self.audit {
            audit.mark_mod_action(guild_id, target_id, "timeout");
        }
        if let Err(err) = client
            .guild_member_timeout(guild_id, target_id, Some(until))
            .await
        {
            if let Some(audit) = &self.audit {
                audit.clear_mod_action(guild_id, target_id, "timeout");
            }
            return Err(ModerationError(format!("failed to timeout user: {err}")));
        }

        let formatted = format_duration(d);
        self.emit_audit(
            &client,
            ModAuditEntry {
                guild_id: guild_id.to_string(),
                event_type: LogEventType::ModTimeout.as_str().to_string(),
                action: "Timeout".to_string(),
                target_id: target_id.to_string(),
                moderator_id: mod_id.to_string(),
                reason: full_reason.clone(),
                details: formatted.clone(),
            },
        )
        .await;

        Ok(format!(
            "Timed out <@{target_id}> for {formatted}. Reason: {full_reason}"
        ))
    }

    pub async fn untimeout(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        mod_id: &str,
        target_id: &str,
        reason: &str,
    ) -> Result<String, ModerationError> {
        validate_moderation_target_with_options(
            client.as_ref(),
            guild_id,
            mod_id,
            target_id,
            Permissions::MODERATE_MEMBERS,
            true,
            false,
        )
        .await?;
        let full_reason = normalize_reason(reason);

        if let Some(audit) = &self.audit {
            audit.mark_mod_action(guild_id, target_id, "untimeout");
        }
        if let Err(err) = client.guild_member_timeout(guild_id, target_id, None).await {
            if let Some(audit) = &self.audit {
                audit.clear_mod_action(guild_id, target_id, "untimeout");
            }
            return Err(ModerationError(format!("failed to remove timeout: {err}")));
        }

        self.emit_audit(
            &client,
            ModAuditEntry {
                guild_id: guild_id.to_string(),
                event_type: LogEventType::ModUntimeout.as_str().to_string(),
                action: "Untimeout".to_string(),
                target_id: target_id.to_string(),
                moderator_id: mod_id.to_string(),
                reason: full_reason.clone(),
                details: String::new(),
            },
        )
        .await;

        Ok(format!(
            "Removed timeout for <@{target_id}>. Reason: {full_reason}"
        ))
    }

    pub async fn warn(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        mod_id: &str,
        target_id: &str,
        rule_number: i64,
        reason: &str,
    ) -> Result<String, ModerationError> {
        validate_moderation_target_with_options(
            client.as_ref(),
            guild_id,
            mod_id,
            target_id,
            0,
            true,
            false,
        )
        .await?;
        let full_reason = self
            .resolve_rule_reason(guild_id, rule_number, reason)
            .await?;

        let warnings = self
            .warnings
            .as_ref()
            .ok_or_else(|| ModerationError("warnings repository is not configured".to_string()))?;
        let id = warnings
            .add(guild_id, target_id, mod_id, &full_reason)
            .await
            .map_err(|err| ModerationError(format!("failed to record warning: {err}")))?;

        self.emit_audit(
            &client,
            ModAuditEntry {
                guild_id: guild_id.to_string(),
                event_type: LogEventType::ModWarn.as_str().to_string(),
                action: "Warn".to_string(),
                target_id: target_id.to_string(),
                moderator_id: mod_id.to_string(),
                reason: full_reason.clone(),
                details: format!("#{id}"),
            },
        )
        .await;

        Ok(format!(
            "Warned <@{target_id}> (Warning #{id}). Reason: {full_reason}"
        ))
    }

    pub async fn process_expired_bans(
        &self,
        client: Arc<dyn DiscordClient>,
        now: DateTime<Utc>,
    ) -> Result<usize, ModerationError> {
        let cancel = CancellationToken::new();
        self.process_expired_bans_with_cancel(client, now, &cancel)
            .await
    }

    pub async fn process_expired_bans_with_cancel(
        &self,
        client: Arc<dyn DiscordClient>,
        now: DateTime<Utc>,
        cancel: &CancellationToken,
    ) -> Result<usize, ModerationError> {
        let timed_bans = self.timed_bans.as_ref().ok_or_else(|| {
            ModerationError("timed bans repository is not configured".to_string())
        })?;

        let expired = timed_bans
            .list_expired(now)
            .await
            .map_err(|err| ModerationError(err.to_string()))?;

        let mut processed = 0usize;
        for ban in expired {
            if cancel.is_cancelled() {
                break;
            }
            if let Some(audit) = &self.audit {
                audit.mark_mod_action(&ban.guild_id, &ban.user_id, "unban");
            }

            match client.guild_ban_delete(&ban.guild_id, &ban.user_id).await {
                Ok(()) => {
                    if let Err(del_err) = timed_bans.delete(&ban.guild_id, &ban.user_id).await {
                        error!(
                            guild_id = %ban.guild_id,
                            user_id = %ban.user_id,
                            error = %del_err,
                            "failed to delete expired timed ban"
                        );
                    }
                    let mut mod_id = client.bot_user_id();
                    if mod_id.is_empty() {
                        mod_id = "system".to_string();
                    }
                    let reason = format!("Timed ban expired (original reason: {})", ban.reason);
                    self.emit_audit(
                        &client,
                        ModAuditEntry {
                            guild_id: ban.guild_id,
                            event_type: LogEventType::ModUnban.as_str().to_string(),
                            action: "Unban".to_string(),
                            target_id: ban.user_id,
                            moderator_id: mod_id,
                            reason,
                            details: "Automatic timed ban expiry".to_string(),
                        },
                    )
                    .await;
                    processed += 1;
                }
                Err(err) if err.is_unknown_ban() => {
                    if let Err(del_err) = timed_bans.delete(&ban.guild_id, &ban.user_id).await {
                        error!(
                            guild_id = %ban.guild_id,
                            user_id = %ban.user_id,
                            error = %del_err,
                            "failed to delete expired timed ban"
                        );
                    }
                    if let Some(audit) = &self.audit {
                        audit.clear_mod_action(&ban.guild_id, &ban.user_id, "unban");
                    }
                }
                Err(err) => {
                    if let Some(audit) = &self.audit {
                        audit.clear_mod_action(&ban.guild_id, &ban.user_id, "unban");
                    }
                    warn!(
                        guild_id = %ban.guild_id,
                        user_id = %ban.user_id,
                        error = %err,
                        "failed to unban expired timed ban, will retry"
                    );
                }
            }
        }

        Ok(processed)
    }

    pub fn start_ban_expiry_worker(
        &self,
        cancel: CancellationToken,
        client: Arc<dyn DiscordClient>,
        interval: StdDuration,
    ) -> JoinHandle<()> {
        let effective_interval = if interval.is_zero() {
            DEFAULT_BAN_EXPIRY_INTERVAL
        } else {
            interval
        };
        let svc = self.clone();

        tokio::spawn(async move {
            if cancel.is_cancelled() {
                return;
            }

            if let Err(err) = svc
                .process_expired_bans_with_cancel(client.clone(), Utc::now(), &cancel)
                .await
            {
                if !cancel.is_cancelled() {
                    warn!(error = %err, "timed ban expiry sweep failed");
                }
            }

            let mut ticker = tokio::time::interval(effective_interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            // Consume the immediate first tick so subsequent ticks fire every `effective_interval`.
            ticker.tick().await;

            loop {
                tokio::select! {
                        biased;
                        _ = cancel.cancelled() => return,
                        _ = ticker.tick() => {
                            if cancel.is_cancelled() {
                                return;
                            }
                            if let Err(err) = svc
                    .process_expired_bans_with_cancel(client.clone(), Utc::now(), &cancel)
                    .await
                {
                                if !cancel.is_cancelled() {
                                    warn!(error = %err, "timed ban expiry sweep failed");
                                }
                            }
                        }
                    }
            }
        })
    }

    pub async fn list_warnings(
        &self,
        guild_id: &str,
        target_id: &str,
    ) -> Result<String, ModerationError> {
        if target_id.is_empty() {
            return Err(ModerationError(ERR_MISSING_TARGET.to_string()));
        }
        let warnings = self
            .warnings
            .as_ref()
            .ok_or_else(|| ModerationError("warnings repository is not configured".to_string()))?;
        let items = warnings
            .list_recent(
                guild_id,
                target_id,
                i64::try_from(self.recent_warnings_limit).unwrap_or(i64::MAX),
            )
            .await
            .map_err(|err| ModerationError(format!("failed to fetch warnings: {err}")))?;

        if items.is_empty() {
            return Ok(format!("No warnings found for <@{target_id}>."));
        }

        let mut out = format!("Recent warnings for <@{target_id}>:\n");
        for w in items {
            let ts = w
                .created_at
                .with_timezone(&Utc)
                .format("%Y-%m-%d %H:%M UTC");
            let mod_display = if w.moderator_id.trim().is_empty() || w.moderator_id == "system" {
                "System".to_string()
            } else {
                format!("<@{}>", w.moderator_id)
            };
            out.push_str(&format!(
                "- #{} by {mod_display} ({ts}): {}\n",
                w.id, w.reason
            ));
        }
        Ok(truncate_runes(out.trim(), 2000))
    }

    pub async fn clear_messages(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        channel_id: &str,
        mod_id: &str,
        count: Option<i64>,
    ) -> Result<Embed, ModerationError> {
        if guild_id.trim().is_empty() {
            return Err(ModerationError("server context is required".to_string()));
        }
        if channel_id.trim().is_empty() {
            return Err(ModerationError("channel context is required".to_string()));
        }
        let mod_id = mod_id.trim();

        let amount = count.unwrap_or(DEFAULT_CLEAR_COUNT);
        if !(1..=MAX_CLEAR_COUNT).contains(&amount) {
            return Err(ModerationError(format!(
                "number must be between 1 and {MAX_CLEAR_COUNT}"
            )));
        }

        let bot_id = client.bot_user_id();
        if !bot_id.is_empty() {
            match client.user_channel_permissions(&bot_id, channel_id).await {
                Ok(bot_perms) => {
                    if (bot_perms & Permissions::MANAGE_MESSAGES) != Permissions::MANAGE_MESSAGES
                        && (bot_perms & Permissions::ADMINISTRATOR) != Permissions::ADMINISTRATOR
                    {
                        return Err(ModerationError(
                            "bot lacks the Manage Messages permission in this channel".to_string(),
                        ));
                    }
                }
                Err(DiscordError::NilSession) => {}
                Err(err) => {
                    return Err(ModerationError(format!(
                        "failed to verify bot permissions: {err}"
                    )));
                }
            }
        }

        let (embed_color, embed_footer) = if let Some(guilds) = &self.guilds {
            match guilds.get(guild_id).await {
                Ok(s) => (s.embed_color, s.embed_footer),
                Err(err) => {
                    warn!(guild_id, error = %err, "failed to load guild theme for /clear embed");
                    (String::new(), String::new())
                }
            }
        } else {
            (String::new(), String::new())
        };

        let fetch_limit = u16::try_from(amount).unwrap_or(DEFAULT_CLEAR_COUNT as u16);
        let messages = client
            .channel_messages_list(channel_id, fetch_limit)
            .await
            .map_err(|err| ModerationError(format!("failed to fetch messages: {err}")))?;

        let ids: Vec<String> = messages.into_iter().map(|m| m.id).collect();
        if ids.is_empty() {
            let mut embed = Embed {
                title: "Messages Cleared".to_string(),
                description: format!("No messages were found to delete in <#{channel_id}>."),
                timestamp: Some(Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)),
                ..Default::default()
            };
            apply_guild_theme(
                &mut embed,
                &embed_color,
                &embed_footer,
                self.default_embed_color,
            );
            enforce_modlog_embed_bounds(&mut embed);
            return Ok(embed);
        }

        let deleted = ids.len();
        client
            .messages_bulk_delete(channel_id, &ids)
            .await
            .map_err(|err| ModerationError(format!("failed to delete messages: {err}")))?;

        let mut fields = vec![
            EmbedField {
                name: "Channel".to_string(),
                value: format!("<#{channel_id}>"),
                inline: true,
            },
            EmbedField {
                name: "Deleted".to_string(),
                value: deleted.to_string(),
                inline: true,
            },
        ];
        if !mod_id.trim().is_empty() {
            fields.push(EmbedField {
                name: "Moderator".to_string(),
                value: format!("<@{mod_id}>"),
                inline: true,
            });
        }

        let mut embed = Embed {
            title: "Messages Cleared".to_string(),
            description: format!("Deleted **{deleted}** message(s) in <#{channel_id}>."),
            fields,
            timestamp: Some(Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)),
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &embed_color,
            &embed_footer,
            self.default_embed_color,
        );
        enforce_modlog_embed_bounds(&mut embed);

        self.emit_audit(
            &client,
            ModAuditEntry {
                guild_id: guild_id.to_string(),
                event_type: LogEventType::MessageBulkDelete.as_str().to_string(),
                action: "Clear".to_string(),
                target_id: String::new(),
                moderator_id: mod_id.to_string(),
                reason: format!("Cleared {deleted} message(s) in <#{channel_id}>"),
                details: format!("{deleted} messages"),
            },
        )
        .await;

        Ok(embed)
    }

    pub async fn set_modlog(
        &self,
        guild_id: &str,
        channel_id: &str,
    ) -> Result<String, ModerationError> {
        let guilds = self
            .guilds
            .as_ref()
            .ok_or_else(|| ModerationError("guilds repository is not configured".to_string()))?;
        let mut settings = guilds
            .get(guild_id)
            .await
            .map_err(|err| ModerationError(format!("failed to load guild settings: {err}")))?;
        settings.modlog_channel_id = channel_id.to_string();
        guilds
            .upsert(settings)
            .await
            .map_err(|err| ModerationError(format!("failed to save modlog channel: {err}")))?;

        if channel_id.is_empty() {
            Ok("Modlog channel cleared.".to_string())
        } else {
            Ok(format!("Modlog channel set to <#{channel_id}>."))
        }
    }

    pub async fn resolve_rule_reason(
        &self,
        guild_id: &str,
        rule_number: i64,
        custom_reason: &str,
    ) -> Result<String, ModerationError> {
        resolve_rule_reason_with_repo(self.rules.as_deref(), guild_id, rule_number, custom_reason)
            .await
    }

    async fn emit_audit(&self, client: &Arc<dyn DiscordClient>, entry: ModAuditEntry) {
        if let Some(audit) = &self.audit {
            audit.log_moderation(client.clone(), entry).await;
            return;
        }
        self.log_mod_action(client.as_ref(), &entry).await;
    }

    async fn log_mod_action(&self, client: &dyn DiscordClient, entry: &ModAuditEntry) {
        let Some(guilds) = &self.guilds else {
            return;
        };
        let settings = match guilds.get(&entry.guild_id).await {
            Ok(s) => s,
            Err(err) => {
                error!(
                    guild_id = %entry.guild_id,
                    error = %err,
                    "failed to load guild settings for modlog"
                );
                return;
            }
        };
        if settings.modlog_channel_id.is_empty() {
            return;
        }

        let mod_val = if entry.moderator_id.trim().is_empty() || entry.moderator_id == "system" {
            "System".to_string()
        } else if entry.moderator_id == "Unknown (Discord UI)" {
            entry.moderator_id.clone()
        } else {
            format!("<@{}> ({})", entry.moderator_id, entry.moderator_id)
        };
        let target_val = if entry.target_id.trim().is_empty() {
            "-".to_string()
        } else {
            format!("<@{}> ({})", entry.target_id, entry.target_id)
        };

        let mut fields = vec![
            EmbedField {
                name: "Action".to_string(),
                value: truncate_runes(&entry.action, 1024),
                inline: true,
            },
            EmbedField {
                name: "Target".to_string(),
                value: truncate_runes(&target_val, 1024),
                inline: true,
            },
            EmbedField {
                name: "Moderator".to_string(),
                value: truncate_runes(&mod_val, 1024),
                inline: true,
            },
            EmbedField {
                name: "Reason".to_string(),
                value: truncate_runes(&entry.reason, 1024),
                inline: false,
            },
        ];
        if !entry.details.is_empty() {
            fields.push(EmbedField {
                name: "Details".to_string(),
                value: truncate_runes(&entry.details, 1024),
                inline: true,
            });
        }

        let mut title_tmpl = settings.modlog_title.trim();
        if title_tmpl.is_empty() {
            title_tmpl = "Moderation: {action}";
        }
        let mut title = title_tmpl.replace("{action}", &entry.action);
        if !title_tmpl.contains("{action}") {
            title = format!("{title_tmpl}: {}", entry.action);
        }

        let mut embed = Embed {
            title: truncate_runes(&title, 256),
            fields,
            timestamp: Some(Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)),
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &settings.embed_color,
            &settings.embed_footer,
            self.default_embed_color,
        );
        enforce_modlog_embed_bounds(&mut embed);

        if let Err(err) = client
            .channel_message_send_embed(&settings.modlog_channel_id, embed)
            .await
        {
            error!(
                guild_id = %entry.guild_id,
                channel_id = %settings.modlog_channel_id,
                error = %err,
                "failed to send modlog embed"
            );
        }
    }
}

pub async fn validate_moderation_target(
    client: &dyn DiscordClient,
    guild_id: &str,
    invoker_id: &str,
    target_id: &str,
    required_bot_perm: u64,
    block_admin: bool,
) -> Result<(), ModerationError> {
    validate_moderation_target_with_options(
        client,
        guild_id,
        invoker_id,
        target_id,
        required_bot_perm,
        block_admin,
        true,
    )
    .await
}

pub async fn validate_moderation_target_with_options(
    client: &dyn DiscordClient,
    guild_id: &str,
    invoker_id: &str,
    target_id: &str,
    required_bot_perm: u64,
    block_admin: bool,
    allow_non_member: bool,
) -> Result<(), ModerationError> {
    if target_id.is_empty() {
        return Err(ModerationError(ERR_MISSING_TARGET.to_string()));
    }
    let bot_id = client.bot_user_id();
    if target_id == invoker_id || (!bot_id.is_empty() && target_id == bot_id) {
        return Err(ModerationError(ERR_SELF_OR_BOT_TARGET.to_string()));
    }
    if guild_id.is_empty() {
        return Ok(());
    }

    let owner_id_opt = match client.guild_owner_id(guild_id).await {
        Ok(owner_id) => {
            if !owner_id.is_empty() && target_id == owner_id {
                return Err(ModerationError(
                    "you cannot moderate the server owner".to_string(),
                ));
            }
            if owner_id.is_empty() {
                None
            } else {
                Some(owner_id)
            }
        }
        Err(DiscordError::NilSession) => None,
        Err(err) => {
            return Err(ModerationError(format!(
                "failed to verify server owner: {err}"
            )));
        }
    };

    if !bot_id.is_empty() && required_bot_perm != 0 {
        match client.guild_member_permissions(guild_id, &bot_id).await {
            Ok(bot_perms) => {
                if (bot_perms & required_bot_perm) != required_bot_perm
                    && (bot_perms & Permissions::ADMINISTRATOR) != Permissions::ADMINISTRATOR
                {
                    return Err(ModerationError(
                        "bot lacks the required permission for this action".to_string(),
                    ));
                }
            }
            Err(DiscordError::NilSession) => {}
            Err(err) => {
                return Err(ModerationError(format!(
                    "failed to verify bot permissions: {err}"
                )));
            }
        }
    }

    let (target_pos, target_admin) = match client
        .member_highest_role_position(guild_id, target_id)
        .await
    {
        Ok(pair) => pair,
        Err(err) if is_non_member_error(&err) => {
            if allow_non_member {
                return Ok(());
            }
            return Err(ModerationError(
                "target user is not a member of this server".to_string(),
            ));
        }
        Err(DiscordError::NilSession) => {
            return Ok(());
        }
        Err(err) => {
            return Err(ModerationError(format!(
                "failed to verify target member: {err}"
            )));
        }
    };

    if block_admin && target_admin {
        return Err(ModerationError(
            "you cannot timeout or warn an administrator".to_string(),
        ));
    }

    let is_system_invoker = invoker_id.is_empty() || invoker_id == "system";
    if !is_system_invoker && owner_id_opt.as_deref() != Some(invoker_id) {
        match client
            .member_highest_role_position(guild_id, invoker_id)
            .await
        {
            Ok((invoker_pos, _)) => {
                if invoker_pos <= target_pos {
                    return Err(ModerationError(
                        "you cannot moderate a member with an equal or higher role".to_string(),
                    ));
                }
            }
            Err(DiscordError::NilSession) => {}
            Err(err) => {
                return Err(ModerationError(format!(
                    "failed to verify your role hierarchy: {err}"
                )));
            }
        }
    }

    if !bot_id.is_empty() && owner_id_opt.as_deref() != Some(bot_id.as_str()) {
        match client.member_highest_role_position(guild_id, &bot_id).await {
            Ok((bot_pos, _)) => {
                if bot_pos <= target_pos {
                    return Err(ModerationError(
                        "bot cannot moderate a member with an equal or higher role".to_string(),
                    ));
                }
            }
            Err(DiscordError::NilSession) => {}
            Err(err) => {
                return Err(ModerationError(format!(
                    "failed to verify bot role hierarchy: {err}"
                )));
            }
        }
    }

    Ok(())
}

fn is_non_member_error(err: &DiscordError) -> bool {
    if err.is_not_found() {
        return true;
    }
    if let DiscordError::Api(msg) = err {
        let lower = msg.to_ascii_lowercase();
        return lower.contains("not found")
            || lower.contains("10007")
            || lower.contains("unknown member");
    }
    false
}

pub async fn resolve_rule_reason_with_repo(
    rules: Option<&RuleRepo>,
    guild_id: &str,
    rule_number: i64,
    custom_reason: &str,
) -> Result<String, ModerationError> {
    if rule_number < 1 {
        return Err(ModerationError(
            "rule_number is required and must be >= 1".to_string(),
        ));
    }
    let Some(rules) = rules else {
        return Err(ModerationError(
            "rules repository is not configured".to_string(),
        ));
    };

    let rule = match rules.get(guild_id, rule_number).await {
        Ok(r) => r,
        Err(StoreError::RuleNotFound) => {
            return Err(ModerationError(format!(
                "rule #{rule_number} does not exist; use /rules view to see available rules or /rules-manage to create one"
            )));
        }
        Err(err) => {
            return Err(ModerationError(format!(
                "failed to verify rule #{rule_number}: {err}"
            )));
        }
    };

    let custom = custom_reason.trim();
    if custom.is_empty() {
        Ok(format!("Rule #{}: {}", rule.number, rule.text))
    } else {
        Ok(format!("Rule #{} ({}): {custom}", rule.number, rule.text))
    }
}

fn normalize_reason(reason: &str) -> String {
    let trimmed = reason.trim();
    if trimmed.is_empty() {
        DEFAULT_REASON.to_string()
    } else {
        trimmed.to_string()
    }
}

fn parse_timeout_duration(raw: &str) -> Result<Duration, ModerationError> {
    let max_timeout = Duration::days(28);
    match parse_duration(raw) {
        Ok(d) if d > Duration::zero() && d <= max_timeout => Ok(d),
        _ => Err(ModerationError(ERR_INVALID_DURATION.to_string())),
    }
}

fn enforce_modlog_embed_bounds(embed: &mut Embed) {
    crate::bot::embed::sanitize_embed_bounds(embed);
}
