use std::sync::Arc;
use std::time::Duration as StdDuration;

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use thiserror::Error;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{error, warn};

use crate::bot::{
    apply_guild_theme, truncate_runes, DiscordClient, Embed, EmbedField, ModAuditEntry,
    ModAuditLogger, Permissions, DEFAULT_EMBED_COLOR,
};
use crate::store::{
    GuildRepo, LogEventType, RuleRepo, StoreError, TimedBan, TimedBanRepo, WarningRepo,
};

use super::duration::{format_duration, parse_duration};

const DEFAULT_REASON: &str = "No reason provided";
const RECENT_WARNINGS_LIMIT: i64 = 10;
const DEFAULT_BAN_EXPIRY_INTERVAL: StdDuration = StdDuration::from_secs(15);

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
        Self {
            guilds,
            warnings,
            rules,
            timed_bans,
            audit,
        }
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
        validate_moderation_target(
            client.as_ref(),
            guild_id,
            mod_id,
            target_id,
            Permissions::BAN_MEMBERS,
            false,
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
        validate_moderation_target(
            client.as_ref(),
            guild_id,
            mod_id,
            target_id,
            Permissions::BAN_MEMBERS,
            false,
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
        validate_moderation_target(
            client.as_ref(),
            guild_id,
            mod_id,
            target_id,
            Permissions::KICK_MEMBERS,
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
        validate_moderation_target(
            client.as_ref(),
            guild_id,
            mod_id,
            target_id,
            Permissions::MODERATE_MEMBERS,
            true,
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
        validate_moderation_target(
            client.as_ref(),
            guild_id,
            mod_id,
            target_id,
            Permissions::MODERATE_MEMBERS,
            true,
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
        validate_moderation_target(client.as_ref(), guild_id, mod_id, target_id, 0, true).await?;
        let full_reason = self
            .resolve_rule_reason(guild_id, rule_number, reason)
            .await?;

        let warnings = self.warnings.as_ref().ok_or_else(|| {
            ModerationError("warnings repository is not configured".to_string())
        })?;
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
        let timed_bans = self.timed_bans.as_ref().ok_or_else(|| {
            ModerationError("timed bans repository is not configured".to_string())
        })?;

        let expired = timed_bans
            .list_expired(now)
            .await
            .map_err(|err| ModerationError(err.to_string()))?;

        let mut processed = 0usize;
        for ban in expired {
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

            if let Err(err) = svc.process_expired_bans(client.clone(), Utc::now()).await {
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
                        if let Err(err) = svc.process_expired_bans(client.clone(), Utc::now()).await {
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
        let warnings = self.warnings.as_ref().ok_or_else(|| {
            ModerationError("warnings repository is not configured".to_string())
        })?;
        let items = warnings
            .list_recent(guild_id, target_id, RECENT_WARNINGS_LIMIT)
            .await
            .map_err(|err| ModerationError(format!("failed to fetch warnings: {err}")))?;

        if items.is_empty() {
            return Ok(format!("No warnings found for <@{target_id}>."));
        }

        let mut out = format!("Recent warnings for <@{target_id}>:\n");
        for w in items {
            let ts = w.created_at.with_timezone(&Utc).format("%Y-%m-%d %H:%M UTC");
            out.push_str(&format!(
                "- #{} by <@{}> ({ts}): {}\n",
                w.id, w.moderator_id, w.reason
            ));
        }
        Ok(truncate_runes(out.trim(), 2000))
    }

    pub async fn set_modlog(
        &self,
        guild_id: &str,
        channel_id: &str,
    ) -> Result<String, ModerationError> {
        let guilds = self.guilds.as_ref().ok_or_else(|| {
            ModerationError("guilds repository is not configured".to_string())
        })?;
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

        let mut fields = vec![
            EmbedField {
                name: "Action".to_string(),
                value: entry.action.clone(),
                inline: true,
            },
            EmbedField {
                name: "Target".to_string(),
                value: format!("<@{}> ({})", entry.target_id, entry.target_id),
                inline: true,
            },
            EmbedField {
                name: "Moderator".to_string(),
                value: format!("<@{}> ({})", entry.moderator_id, entry.moderator_id),
                inline: true,
            },
            EmbedField {
                name: "Reason".to_string(),
                value: entry.reason.clone(),
                inline: false,
            },
        ];
        if !entry.details.is_empty() {
            fields.push(EmbedField {
                name: "Details".to_string(),
                value: entry.details.clone(),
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
            title,
            fields,
            timestamp: Some(Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true)),
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &settings.embed_color,
            &settings.embed_footer,
            DEFAULT_EMBED_COLOR,
        );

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

    let owner_res = client.guild_owner_id(guild_id).await;
    if let Ok(ref owner_id) = owner_res {
        if !owner_id.is_empty() && target_id == owner_id {
            return Err(ModerationError(
                "you cannot moderate the server owner".to_string(),
            ));
        }
    }

    if !bot_id.is_empty() && required_bot_perm != 0 {
        if let Ok(bot_perms) = client.guild_member_permissions(guild_id, &bot_id).await {
            if (bot_perms & required_bot_perm) != required_bot_perm
                && (bot_perms & Permissions::ADMINISTRATOR) != Permissions::ADMINISTRATOR
            {
                return Err(ModerationError(
                    "bot lacks the required permission for this action".to_string(),
                ));
            }
        }
    }

    // Target may not be a current guild member (e.g. /ban or /unban by user ID).
    let Ok((target_pos, target_admin)) =
        client.member_highest_role_position(guild_id, target_id).await
    else {
        return Ok(());
    };
    if block_admin && target_admin {
        return Err(ModerationError(
            "you cannot timeout or warn an administrator".to_string(),
        ));
    }

    let owner_id_opt = owner_res.as_ref().ok().map(String::as_str);
    if !invoker_id.is_empty() && owner_id_opt != Some(invoker_id) {
        let (invoker_pos, _) = client
            .member_highest_role_position(guild_id, invoker_id)
            .await
            .map_err(|err| {
                ModerationError(format!("failed to verify your role hierarchy: {err}"))
            })?;
        if invoker_pos <= target_pos {
            return Err(ModerationError(
                "you cannot moderate a member with an equal or higher role".to_string(),
            ));
        }
    }

    if !bot_id.is_empty() && owner_id_opt != Some(bot_id.as_str()) {
        if let Ok((bot_pos, _)) = client.member_highest_role_position(guild_id, &bot_id).await {
            if bot_pos <= target_pos {
                return Err(ModerationError(
                    "bot cannot moderate a member with an equal or higher role".to_string(),
                ));
            }
        }
    }

    Ok(())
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
