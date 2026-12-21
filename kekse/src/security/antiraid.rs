use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Duration, Utc};
use tracing::warn;

use crate::bot::{
    check_bot_guild_permissions, check_bot_hierarchy_over_member, log_enforcement_error,
    truncate_runes, ApiQueue, ChannelType, DiscordClient, GuildMemberAdd, ModAuditEntry,
    ModAuditLogger, PermissionOverwriteData, Permissions, QuarantineEnforcer,
};
use crate::config::SecurityConfig;
use crate::store::{BypassScope, LockdownChannelState, SecurityRepo};

pub type ClockFn = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

const MAX_TRACKED_GUILDS: usize = 1024;

#[derive(Clone)]
pub struct AntiRaidService {
    security: Arc<SecurityRepo>,
    api_queue: Arc<ApiQueue>,
    quarantine: Option<Arc<dyn QuarantineEnforcer>>,
    audit: Option<Arc<dyn ModAuditLogger>>,
    clock: ClockFn,
    max_tracked_guilds: usize,
    join_windows: Arc<Mutex<HashMap<String, VecDeque<DateTime<Utc>>>>>,
    lockdown_locks: Arc<Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
}

impl AntiRaidService {
    pub fn new(
        security: Arc<SecurityRepo>,
        api_queue: Arc<ApiQueue>,
        quarantine: Option<Arc<dyn QuarantineEnforcer>>,
        audit: Option<Arc<dyn ModAuditLogger>>,
    ) -> Self {
        Self::with_clock(security, api_queue, quarantine, audit, Arc::new(Utc::now))
    }

    pub fn with_clock(
        security: Arc<SecurityRepo>,
        api_queue: Arc<ApiQueue>,
        quarantine: Option<Arc<dyn QuarantineEnforcer>>,
        audit: Option<Arc<dyn ModAuditLogger>>,
        clock: ClockFn,
    ) -> Self {
        Self {
            security,
            api_queue,
            quarantine,
            audit,
            clock,
            max_tracked_guilds: MAX_TRACKED_GUILDS,
            join_windows: Arc::new(Mutex::new(HashMap::new())),
            lockdown_locks: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn lockdown_guild_lock(&self, guild_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut guard = self
            .lockdown_locks
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if guard.len() > self.max_tracked_guilds {
            guard.retain(|_, l| Arc::strong_count(l) > 1);
        }
        Arc::clone(
            guard
                .entry(guild_id.to_string())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
        )
    }

    pub fn with_security_config(mut self, cfg: &SecurityConfig) -> Self {
        self.max_tracked_guilds = cfg.antiraid_max_tracked_guilds.max(1);
        self
    }

    pub async fn on_member_add(&self, client: Arc<dyn DiscordClient>, event: GuildMemberAdd) {
        if event.guild_id.is_empty() {
            return;
        }
        let Some(user) = event.member.user.as_ref() else {
            return;
        };
        let user_id = user.id.clone();
        if user_id.is_empty() {
            return;
        }

        let bot_id = client.bot_user_id();
        if !bot_id.is_empty() && user_id == bot_id {
            return;
        }

        let settings = match self.security.get_settings(&event.guild_id).await {
            Ok(s) => s,
            Err(err) => {
                warn!(guild_id = %event.guild_id, error = %err, "failed to load security settings for anti-raid");
                return;
            }
        };

        if !settings.anti_raid_enabled {
            return;
        }

        if let Ok(owner_id) = client.guild_owner_id(&event.guild_id).await {
            if !owner_id.is_empty() && user_id == owner_id {
                return;
            }
        }

        if self
            .security
            .is_bypassed(
                &event.guild_id,
                "",
                &user_id,
                &event.member.roles,
                BypassScope::AntiRaid.as_str(),
            )
            .await
            .unwrap_or(false)
        {
            return;
        }

        let now = (self.clock)();
        let mut triggers: Vec<String> = Vec::new();

        if settings.min_account_age_days > 0 {
            if let Some(created_at) = client.user_created_at(&user_id) {
                let age = now.signed_duration_since(created_at);
                let min_age = Duration::days(settings.min_account_age_days);
                if age < min_age {
                    let age_days = age.num_days().max(0);
                    triggers.push(format!(
                        "Account age {age_days}d is below minimum {}d",
                        settings.min_account_age_days
                    ));
                }
            }
        }

        if settings.join_rate_limit > 0 {
            let window_secs = settings.join_rate_window_secs.max(1);
            let window = Duration::seconds(window_secs);
            let count = self.record_join_and_count(&event.guild_id, now, window);
            let rate_limit = usize::try_from(settings.join_rate_limit.max(1)).unwrap_or(1);
            if count >= rate_limit {
                triggers.push(format!(
                    "Join rate {count} joins within {window_secs}s reached limit {}",
                    settings.join_rate_limit
                ));
            }
        }

        if triggers.is_empty() {
            return;
        }

        let reason = format!("Anti-Raid triggered: {}", triggers.join("; "));
        let actor_id = if bot_id.is_empty() {
            "system".to_string()
        } else {
            bot_id
        };

        match settings.anti_raid_action.as_str() {
            "lockdown" => {
                match self
                    .engage_lockdown(client.clone(), &event.guild_id, &actor_id, &reason)
                    .await
                {
                    Ok(msg) => {
                        self.emit_antiraid_log(
                            client,
                            &event.guild_id,
                            &user_id,
                            &actor_id,
                            "Anti-Raid Lockdown",
                            &reason,
                            &msg,
                        )
                        .await;
                    }
                    Err(err) => {
                        log_enforcement_error(
                            self.audit.as_ref(),
                            client,
                            &event.guild_id,
                            "bot_permission_error",
                            "Anti-Raid Lockdown",
                            &user_id,
                            &err,
                        )
                        .await;
                    }
                }
            }
            "kick" => {
                if let Err(err) =
                    check_bot_hierarchy_over_member(client.as_ref(), &event.guild_id, &user_id)
                        .await
                {
                    log_enforcement_error(
                        self.audit.as_ref(),
                        client,
                        &event.guild_id,
                        "bot_hierarchy_error",
                        "Anti-Raid Kick",
                        &user_id,
                        &err,
                    )
                    .await;
                    return;
                }
                match client
                    .guild_member_delete_with_reason(
                        &event.guild_id,
                        &user_id,
                        &truncate_runes(&reason, 512),
                    )
                    .await
                {
                    Ok(()) => {
                        self.emit_antiraid_log(
                            client,
                            &event.guild_id,
                            &user_id,
                            &actor_id,
                            "Anti-Raid Kick",
                            &reason,
                            "Action: Kick",
                        )
                        .await;
                    }
                    Err(err) => {
                        log_enforcement_error(
                            self.audit.as_ref(),
                            client,
                            &event.guild_id,
                            "bot_permission_error",
                            "Anti-Raid Kick",
                            &user_id,
                            &format!("Failed to kick raiding member: {err}"),
                        )
                        .await;
                    }
                }
            }
            "timeout" => {
                if let Err(err) =
                    check_bot_hierarchy_over_member(client.as_ref(), &event.guild_id, &user_id)
                        .await
                {
                    log_enforcement_error(
                        self.audit.as_ref(),
                        client,
                        &event.guild_id,
                        "bot_hierarchy_error",
                        "Anti-Raid Timeout",
                        &user_id,
                        &err,
                    )
                    .await;
                    return;
                }
                let secs = settings.anti_raid_timeout_secs.clamp(60, 28 * 86_400);
                let until = now + Duration::seconds(secs);
                if let Some(audit) = &self.audit {
                    audit.mark_mod_action(&event.guild_id, &user_id, "timeout");
                }
                match client
                    .guild_member_timeout(&event.guild_id, &user_id, Some(until))
                    .await
                {
                    Ok(()) => {
                        self.emit_antiraid_log(
                            client,
                            &event.guild_id,
                            &user_id,
                            &actor_id,
                            "Anti-Raid Timeout",
                            &reason,
                            &format!("Action: Timeout ({secs}s)"),
                        )
                        .await;
                    }
                    Err(err) => {
                        if let Some(audit) = &self.audit {
                            audit.clear_mod_action(&event.guild_id, &user_id, "timeout");
                        }
                        log_enforcement_error(
                            self.audit.as_ref(),
                            client,
                            &event.guild_id,
                            "bot_permission_error",
                            "Anti-Raid Timeout",
                            &user_id,
                            &format!("Failed to timeout raiding member: {err}"),
                        )
                        .await;
                    }
                }
            }
            _ => {
                // Default: "quarantine"
                if let Some(q) = &self.quarantine {
                    match q
                        .apply_quarantine(
                            client.clone(),
                            &event.guild_id,
                            &user_id,
                            &actor_id,
                            &reason,
                        )
                        .await
                    {
                        Ok(msg) => {
                            self.emit_antiraid_log(
                                client,
                                &event.guild_id,
                                &user_id,
                                &actor_id,
                                "Anti-Raid Quarantine",
                                &reason,
                                &msg,
                            )
                            .await;
                        }
                        Err(err) => {
                            let tag = if err.to_ascii_lowercase().contains("administrator")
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
                                &event.guild_id,
                                tag,
                                "Anti-Raid Quarantine",
                                &user_id,
                                &err,
                            )
                            .await;
                        }
                    }
                } else {
                    log_enforcement_error(
                        self.audit.as_ref(),
                        client,
                        &event.guild_id,
                        "bot_permission_error",
                        "Anti-Raid Quarantine",
                        &user_id,
                        "Quarantine service is not configured",
                    )
                    .await;
                }
            }
        }
    }

    pub(crate) fn record_join_and_count(
        &self,
        guild_id: &str,
        now: DateTime<Utc>,
        window: Duration,
    ) -> usize {
        let mut guard = self.join_windows.lock().unwrap_or_else(|e| e.into_inner());
        let cutoff = now - window;
        let max_guilds = self.max_tracked_guilds.max(1);
        if guard.len() >= max_guilds && !guard.contains_key(guild_id) {
            guard.retain(|_, q| q.back().is_some_and(|ts| *ts >= cutoff));
            while guard.len() >= max_guilds {
                let oldest_key = guard
                    .iter()
                    .min_by_key(|(_, q)| q.back().copied())
                    .map(|(k, _)| k.clone());
                let Some(key) = oldest_key else {
                    break;
                };
                guard.remove(&key);
            }
        }
        let q = guard.entry(guild_id.to_string()).or_default();
        while let Some(&front) = q.front() {
            if front < cutoff {
                q.pop_front();
            } else {
                break;
            }
        }
        q.push_back(now);
        q.len()
    }

    pub async fn engage_lockdown(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        actor_id: &str,
        reason: &str,
    ) -> Result<String, String> {
        let lock = self.lockdown_guild_lock(guild_id);
        let _lock_guard = lock.lock().await;

        check_bot_guild_permissions(client.as_ref(), guild_id, Permissions::MANAGE_CHANNELS)
            .await?;

        let mut settings = self
            .security
            .get_settings(guild_id)
            .await
            .map_err(|e| format!("Failed to load security settings: {e}"))?;

        if settings.lockdown_active {
            return Ok(format!(
                "Server lockdown is already active ({} channels locked).",
                settings.lockdown_channel_states.len()
            ));
        }

        let channels = client
            .guild_channels_list(guild_id)
            .await
            .map_err(|e| format!("Failed to list guild channels for lockdown: {e}"))?;

        let mut states_to_save = Vec::new();
        let mut target_overwrites = Vec::new();

        for ch in channels {
            if !is_lockdown_channel_type(ch.kind) {
                continue;
            }

            let existing = ch
                .permission_overwrites
                .iter()
                .find(|ow| ow.id == guild_id && ow.kind == 0);

            if let Some(ow) = existing {
                // Preserve private (VIEW_CHANNEL denied) and read-only (SEND_MESSAGES denied) channels.
                if (ow.deny & Permissions::VIEW_CHANNEL) != 0
                    || (ow.deny & Permissions::SEND_MESSAGES) != 0
                {
                    continue;
                }
                states_to_save.push(LockdownChannelState {
                    channel_id: ch.id.clone(),
                    had_overwrite: true,
                    allow: ow.allow,
                    deny: ow.deny,
                });
                target_overwrites.push((
                    ch.id,
                    PermissionOverwriteData {
                        id: guild_id.to_string(),
                        kind: 0,
                        allow: ow.allow & !Permissions::SEND_MESSAGES,
                        deny: ow.deny | Permissions::SEND_MESSAGES,
                    },
                ));
            } else {
                states_to_save.push(LockdownChannelState {
                    channel_id: ch.id.clone(),
                    had_overwrite: false,
                    allow: 0,
                    deny: 0,
                });
                target_overwrites.push((
                    ch.id,
                    PermissionOverwriteData {
                        id: guild_id.to_string(),
                        kind: 0,
                        allow: 0,
                        deny: Permissions::SEND_MESSAGES,
                    },
                ));
            }
        }

        let mut rollback_settings = settings.clone();
        settings.lockdown_active = true;
        settings.lockdown_channel_states = states_to_save;
        self.security
            .upsert_settings(settings)
            .await
            .map_err(|e| format!("Failed to persist lockdown channel states: {e}"))?;

        let mut locked_count = 0usize;
        let mut failed_count = 0usize;
        for (channel_id, ow) in target_overwrites {
            let client_c = Arc::clone(&client);
            let ow_c = ow.clone();
            let ch_c = channel_id.clone();
            match self
                .api_queue
                .run(guild_id, || {
                    let c = Arc::clone(&client_c);
                    let ch = ch_c.clone();
                    let perm = ow_c.clone();
                    async move { c.channel_permission_overwrite_set(&ch, perm).await }
                })
                .await
            {
                Ok(()) => locked_count += 1,
                Err(err) => {
                    failed_count += 1;
                    warn!(guild_id, channel_id, error = %err, "failed to apply lockdown overwrite");
                }
            }
        }

        if locked_count == 0 && failed_count > 0 {
            rollback_settings.lockdown_active = false;
            rollback_settings.lockdown_channel_states.clear();
            if let Err(rb_err) = self.security.upsert_settings(rollback_settings).await {
                warn!(guild_id, error = %rb_err, "failed to roll back lockdown state after all overwrites failed");
            }
            return Err(format!(
                "Failed to lock down any channels ({failed_count} channel overwrite(s) failed)."
            ));
        }

        let summary = if failed_count == 0 {
            format!("Locked down {locked_count} channel(s). Reason: {reason}")
        } else {
            format!(
                "Locked down {locked_count} channel(s) ({failed_count} failed). Reason: {reason}"
            )
        };

        if let Some(audit) = &self.audit {
            audit
                .log_bot_action(
                    client,
                    ModAuditEntry {
                        guild_id: guild_id.to_string(),
                        event_type: "bot_antiraid".to_string(),
                        action: "Lockdown Enabled".to_string(),
                        target_id: String::new(),
                        moderator_id: actor_id.to_string(),
                        reason: truncate_runes(reason, 512),
                        details: summary.clone(),
                    },
                )
                .await;
        }

        Ok(summary)
    }

    pub async fn unlock_lockdown(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        actor_id: &str,
    ) -> Result<String, String> {
        let lock = self.lockdown_guild_lock(guild_id);
        let _lock_guard = lock.lock().await;

        let mut settings = self
            .security
            .get_settings(guild_id)
            .await
            .map_err(|e| format!("Failed to load security settings: {e}"))?;

        if !settings.lockdown_active && settings.lockdown_channel_states.is_empty() {
            return Ok("Server is not currently in lockdown.".to_string());
        }

        let saved_states = std::mem::take(&mut settings.lockdown_channel_states);
        let total = saved_states.len();
        let mut restored_count = 0usize;
        let mut failed_count = 0usize;

        for st in saved_states {
            let client_c = Arc::clone(&client);
            let ch_c = st.channel_id.clone();
            let gid_c = guild_id.to_string();
            let res = if st.had_overwrite {
                let ow = PermissionOverwriteData {
                    id: guild_id.to_string(),
                    kind: 0,
                    allow: st.allow,
                    deny: st.deny,
                };
                self.api_queue
                    .run(guild_id, || {
                        let c = Arc::clone(&client_c);
                        let ch = ch_c.clone();
                        let perm = ow.clone();
                        async move { c.channel_permission_overwrite_set(&ch, perm).await }
                    })
                    .await
            } else {
                self.api_queue
                    .run(guild_id, || {
                        let c = Arc::clone(&client_c);
                        let ch = ch_c.clone();
                        let g = gid_c.clone();
                        async move { c.channel_permission_overwrite_delete(&ch, &g, 0).await }
                    })
                    .await
            };

            match res {
                Ok(()) => restored_count += 1,
                Err(err) => {
                    failed_count += 1;
                    warn!(
                        guild_id,
                        channel_id = %st.channel_id,
                        error = %err,
                        "failed to restore channel overwrite during lockdown unlock"
                    );
                }
            }
        }

        settings.lockdown_active = false;
        self.security
            .upsert_settings(settings)
            .await
            .map_err(|e| format!("Failed to save lockdown unlock state: {e}"))?;

        let summary = if failed_count == 0 {
            format!("Lockdown lifted: restored {restored_count}/{total} channel(s).")
        } else {
            format!(
                "Lockdown lifted: restored {restored_count}/{total} channel(s) ({failed_count} failed)."
            )
        };

        if let Some(audit) = &self.audit {
            audit
                .log_bot_action(
                    client,
                    ModAuditEntry {
                        guild_id: guild_id.to_string(),
                        event_type: "bot_antiraid".to_string(),
                        action: "Lockdown Lifted".to_string(),
                        target_id: String::new(),
                        moderator_id: actor_id.to_string(),
                        reason: "Manual lockdown unlock".to_string(),
                        details: summary.clone(),
                    },
                )
                .await;
        }

        Ok(summary)
    }

    #[allow(clippy::too_many_arguments)]
    async fn emit_antiraid_log(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        target_id: &str,
        actor_id: &str,
        action: &str,
        reason: &str,
        details: &str,
    ) {
        let Some(audit) = &self.audit else {
            return;
        };
        audit
            .log_bot_action(
                client,
                ModAuditEntry {
                    guild_id: guild_id.to_string(),
                    event_type: "bot_antiraid".to_string(),
                    action: action.to_string(),
                    target_id: target_id.to_string(),
                    moderator_id: actor_id.to_string(),
                    reason: truncate_runes(reason, 512),
                    details: truncate_runes(details, 1024),
                },
            )
            .await;
    }
}

fn is_lockdown_channel_type(kind: ChannelType) -> bool {
    matches!(
        kind,
        ChannelType::GuildText
            | ChannelType::GuildNews
            | ChannelType::GuildForum
            | ChannelType::GuildMedia
    )
}
