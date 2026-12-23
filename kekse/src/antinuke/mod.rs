use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Duration as ChronoDuration, Utc};
use tracing::{error, info, warn};

use crate::bot::{
    check_bot_guild_permissions, check_bot_hierarchy_over_member, is_dangerous_role_permission,
    log_enforcement_error, ActiveOperationGuard, ApiQueue, AuditLogEntryInfo, ChannelDeleteEvent,
    DiscordClient, DiscordError, GuildBanAddEvent, GuildMemberRemoveEvent, GuildMessageEvent,
    GuildRoleDetails, ModAuditEntry, ModAuditLogger, Permissions, RoleDeleteEvent, Router,
    SnapshotRestorer, WebhookUpdateEvent,
};
use crate::config::SecurityConfig;
use crate::store::{BypassScope, SecurityRepo, SnapshotRepo};

pub const AUDIT_ACTION_CHANNEL_DELETE: u8 = 12;
pub const AUDIT_ACTION_MEMBER_KICK: u8 = 20;
pub const AUDIT_ACTION_MEMBER_BAN_ADD: u8 = 22;
pub const AUDIT_ACTION_ROLE_DELETE: u8 = 32;
pub const AUDIT_ACTION_WEBHOOK_CREATE: u8 = 50;

pub const MAX_SEEN_AUDIT_IDS_PER_GUILD: usize = 500;
pub const MAX_AUDIT_ENTRY_AGE_SECS: i64 = 30;
const MAX_TRACKED_WINDOWS: usize = 2048;
const DEFAULT_WEBHOOK_FETCH_LIMIT: usize = 50;
const DEFAULT_AUDIT_FETCH_LIMIT: usize = 10;

pub type ClockFn = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

#[derive(Debug, Clone)]
struct TrackedWebhookMessage {
    ts: DateTime<Utc>,
    channel_id: String,
    message_id: String,
    mention_hits: usize,
}

#[derive(Default)]
struct SeenAuditIds {
    order: VecDeque<String>,
    set: HashSet<String>,
    last_seen: DateTime<Utc>,
}

impl SeenAuditIds {
    #[cfg(test)]
    fn len(&self) -> usize {
        self.order.len()
    }
}

#[derive(Default)]
struct AntiNukeState {
    seen_audit_ids: HashMap<String, SeenAuditIds>,
    destructive_windows: HashMap<(String, String, u8), VecDeque<DateTime<Utc>>>,
    webhook_messages: HashMap<(String, String), VecDeque<TrackedWebhookMessage>>,
}

struct WebhookDrainResult {
    msg_count: usize,
    total_mentions: usize,
    tracked: Vec<(String, String)>,
}

struct WebhookRecordParams<'a> {
    event: &'a GuildMessageEvent,
    webhook_id: &'a str,
    mention_hits: usize,
    now: DateTime<Utc>,
    window_secs: i64,
    max_tracked_windows: usize,
    mention_limit: usize,
    msg_limit: usize,
}

impl AntiNukeState {
    #[allow(clippy::too_many_arguments)]
    fn try_mark_seen(
        &mut self,
        guild_id: &str,
        entry: &AuditLogEntryInfo,
        now: DateTime<Utc>,
        max_seen_audit_ids: usize,
        max_audit_age: ChronoDuration,
        max_tracked_guilds: usize,
    ) -> bool {
        if guild_id.is_empty() || entry.id.is_empty() {
            return false;
        }
        if now.signed_duration_since(entry.created_at) > max_audit_age {
            return false;
        }
        let max_guilds = max_tracked_guilds.max(1);
        if self.seen_audit_ids.len() >= max_guilds && !self.seen_audit_ids.contains_key(guild_id) {
            let stale_cutoff = now - ChronoDuration::minutes(10);
            self.seen_audit_ids
                .retain(|_, s| s.last_seen >= stale_cutoff);
            while self.seen_audit_ids.len() >= max_guilds {
                let oldest = self
                    .seen_audit_ids
                    .iter()
                    .min_by_key(|(_, s)| s.last_seen)
                    .map(|(k, _)| k.clone());
                let Some(key) = oldest else {
                    break;
                };
                self.seen_audit_ids.remove(&key);
            }
        }
        let seen = self.seen_audit_ids.entry(guild_id.to_string()).or_default();
        if !seen.set.insert(entry.id.clone()) {
            return false;
        }
        seen.order.push_back(entry.id.clone());
        seen.last_seen = now;
        let max_ids = max_seen_audit_ids.max(1);
        while seen.order.len() > max_ids {
            if let Some(evicted) = seen.order.pop_front() {
                seen.set.remove(&evicted);
            }
        }
        true
    }

    #[allow(clippy::too_many_arguments)]
    fn record_destructive_event(
        &mut self,
        guild_id: &str,
        actor_id: &str,
        action_type: u8,
        now: DateTime<Utc>,
        window_secs: i64,
        limit: i64,
        max_tracked_windows: usize,
    ) -> Option<usize> {
        let cap = max_tracked_windows.max(1);
        if self.destructive_windows.len() > cap {
            let cutoff = now - ChronoDuration::minutes(5);
            self.destructive_windows
                .retain(|_, q| q.back().is_some_and(|&ts| ts >= cutoff));
        }
        let window = ChronoDuration::seconds(window_secs.max(1));
        let cutoff = now - window;
        let key = (guild_id.to_string(), actor_id.to_string(), action_type);
        let q = self.destructive_windows.entry(key.clone()).or_default();
        while q.front().is_some_and(|&ts| ts < cutoff) {
            q.pop_front();
        }
        q.push_back(now);
        let count = q.len();
        let effective_limit = usize::try_from(limit.max(1)).unwrap_or(1);
        if count >= effective_limit {
            self.destructive_windows.remove(&key);
            Some(count)
        } else {
            None
        }
    }

    fn record_webhook_and_drain_if_triggered(
        &mut self,
        params: WebhookRecordParams<'_>,
    ) -> Option<WebhookDrainResult> {
        let cap = params.max_tracked_windows.max(1);
        if self.webhook_messages.len() > cap {
            let cutoff = params.now - ChronoDuration::minutes(5);
            self.webhook_messages
                .retain(|_, q| q.back().is_some_and(|m| m.ts >= cutoff));
        }
        let window = ChronoDuration::seconds(params.window_secs.max(1));
        let cutoff = params.now - window;
        let key = (params.event.guild_id.clone(), params.webhook_id.to_string());
        let q = self.webhook_messages.entry(key.clone()).or_default();
        while q.front().is_some_and(|m| m.ts < cutoff) {
            q.pop_front();
        }
        q.push_back(TrackedWebhookMessage {
            ts: params.now,
            channel_id: params.event.channel_id.clone(),
            message_id: params.event.id.clone(),
            mention_hits: params.mention_hits,
        });
        let msg_count = q.len();
        let total_mentions: usize = q.iter().map(|m| m.mention_hits).sum();
        if total_mentions < params.mention_limit && msg_count < params.msg_limit {
            return None;
        }
        let tracked = self
            .webhook_messages
            .remove(&key)
            .map(|q| {
                q.into_iter()
                    .map(|m| (m.channel_id, m.message_id))
                    .collect()
            })
            .unwrap_or_default();
        Some(WebhookDrainResult {
            msg_count,
            total_mentions,
            tracked,
        })
    }
}

pub struct AntiNukeService {
    security: Arc<SecurityRepo>,
    snapshots: Option<Arc<SnapshotRepo>>,
    restorer: Option<Arc<dyn SnapshotRestorer>>,
    suppression: Arc<ActiveOperationGuard>,
    api_queue: Arc<ApiQueue>,
    audit: Option<Arc<dyn ModAuditLogger>>,
    clock: ClockFn,
    max_seen_audit_ids: usize,
    max_audit_age: ChronoDuration,
    max_tracked_windows: usize,
    webhook_fetch_limit: usize,
    audit_fetch_limit: usize,
    state: Mutex<AntiNukeState>,
}

impl AntiNukeService {
    pub fn new(
        security: Arc<SecurityRepo>,
        snapshots: Option<Arc<SnapshotRepo>>,
        restorer: Option<Arc<dyn SnapshotRestorer>>,
        suppression: Arc<ActiveOperationGuard>,
        api_queue: Arc<ApiQueue>,
        audit: Option<Arc<dyn ModAuditLogger>>,
    ) -> Self {
        Self::with_clock(
            security,
            snapshots,
            restorer,
            suppression,
            api_queue,
            audit,
            Arc::new(Utc::now),
        )
    }

    pub fn with_clock(
        security: Arc<SecurityRepo>,
        snapshots: Option<Arc<SnapshotRepo>>,
        restorer: Option<Arc<dyn SnapshotRestorer>>,
        suppression: Arc<ActiveOperationGuard>,
        api_queue: Arc<ApiQueue>,
        audit: Option<Arc<dyn ModAuditLogger>>,
        clock: ClockFn,
    ) -> Self {
        Self {
            security,
            snapshots,
            restorer,
            suppression,
            api_queue,
            audit,
            clock,
            max_seen_audit_ids: MAX_SEEN_AUDIT_IDS_PER_GUILD,
            max_audit_age: ChronoDuration::seconds(MAX_AUDIT_ENTRY_AGE_SECS),
            max_tracked_windows: MAX_TRACKED_WINDOWS,
            webhook_fetch_limit: DEFAULT_WEBHOOK_FETCH_LIMIT,
            audit_fetch_limit: DEFAULT_AUDIT_FETCH_LIMIT,
            state: Mutex::new(AntiNukeState::default()),
        }
    }

    pub fn with_security_config(mut self, cfg: &SecurityConfig) -> Self {
        self.max_seen_audit_ids = cfg.antinuke_max_seen_audit_ids.max(1);
        self.max_audit_age = ChronoDuration::from_std(cfg.antinuke_max_audit_age)
            .unwrap_or_else(|_| ChronoDuration::seconds(MAX_AUDIT_ENTRY_AGE_SECS))
            .max(ChronoDuration::seconds(1));
        self.max_tracked_windows = cfg.antinuke_max_tracked_windows.max(1);
        self.webhook_fetch_limit = cfg.antinuke_webhook_fetch_limit.clamp(1, 100);
        self.audit_fetch_limit = cfg.antinuke_audit_fetch_limit.clamp(1, 100);
        self
    }

    pub fn register_gateway_events(self: &Arc<Self>, router: &Router) {
        {
            let svc = Arc::clone(self);
            router.register_audit_log_entry(move |client, entry| {
                let svc = Arc::clone(&svc);
                Box::pin(async move {
                    svc.on_audit_log_entry(client, entry).await;
                })
            });
        }
        {
            let svc = Arc::clone(self);
            router.register_webhook_update(move |client, ev| {
                let svc = Arc::clone(&svc);
                Box::pin(async move {
                    svc.on_webhook_update(client, ev).await;
                })
            });
        }
        {
            let svc = Arc::clone(self);
            router.register_channel_delete(move |client, ev| {
                let svc = Arc::clone(&svc);
                Box::pin(async move {
                    svc.on_channel_delete(client, ev).await;
                })
            });
        }
        {
            let svc = Arc::clone(self);
            router.register_role_delete(move |client, ev| {
                let svc = Arc::clone(&svc);
                Box::pin(async move {
                    svc.on_role_delete(client, ev).await;
                })
            });
        }
        {
            let svc = Arc::clone(self);
            router.register_guild_ban_add(move |client, ev| {
                let svc = Arc::clone(&svc);
                Box::pin(async move {
                    svc.on_guild_ban_add(client, ev).await;
                })
            });
        }
        {
            let svc = Arc::clone(self);
            router.register_member_remove(move |client, ev| {
                let svc = Arc::clone(&svc);
                Box::pin(async move {
                    svc.on_member_remove(client, ev).await;
                })
            });
        }
    }

    pub async fn on_audit_log_entry(
        &self,
        client: Arc<dyn DiscordClient>,
        entry: AuditLogEntryInfo,
    ) {
        if entry.guild_id.is_empty() || self.suppression.is_suppressed(&entry.guild_id) {
            return;
        }
        self.process_audit_entry(client, entry, "").await;
    }

    pub async fn on_webhook_update(
        &self,
        client: Arc<dyn DiscordClient>,
        event: WebhookUpdateEvent,
    ) {
        if event.guild_id.is_empty() || self.suppression.is_suppressed(&event.guild_id) {
            return;
        }
        let settings = match self.security.get_settings(&event.guild_id).await {
            Ok(s) => s,
            Err(err) => {
                error!(guild_id = %event.guild_id, error = %err, "failed to load security settings on webhook_update");
                return;
            }
        };
        if !settings.webhook_protection_enabled {
            return;
        }

        let audit_limit = u8::try_from(self.audit_fetch_limit.clamp(1, 100)).unwrap_or(10);
        let entries = match client
            .guild_audit_logs_list(
                &event.guild_id,
                Some(AUDIT_ACTION_WEBHOOK_CREATE),
                audit_limit,
            )
            .await
        {
            Ok(list) => list,
            Err(err) => {
                warn!(guild_id = %event.guild_id, error = %err, "failed to query audit logs on webhook_update");
                return;
            }
        };
        for entry in entries {
            self.process_audit_entry(Arc::clone(&client), entry, &event.channel_id)
                .await;
        }
    }

    pub async fn on_channel_delete(
        &self,
        client: Arc<dyn DiscordClient>,
        event: ChannelDeleteEvent,
    ) {
        self.poll_audit_fallback(client, &event.guild_id, AUDIT_ACTION_CHANNEL_DELETE)
            .await;
    }

    pub async fn on_role_delete(&self, client: Arc<dyn DiscordClient>, event: RoleDeleteEvent) {
        self.poll_audit_fallback(client, &event.guild_id, AUDIT_ACTION_ROLE_DELETE)
            .await;
    }

    pub async fn on_guild_ban_add(&self, client: Arc<dyn DiscordClient>, event: GuildBanAddEvent) {
        self.poll_audit_fallback(client, &event.guild_id, AUDIT_ACTION_MEMBER_BAN_ADD)
            .await;
    }

    pub async fn on_member_remove(
        &self,
        client: Arc<dyn DiscordClient>,
        event: GuildMemberRemoveEvent,
    ) {
        self.poll_audit_fallback(client, &event.guild_id, AUDIT_ACTION_MEMBER_KICK)
            .await;
    }

    async fn poll_audit_fallback(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        action_type: u8,
    ) {
        if guild_id.is_empty() || self.suppression.is_suppressed(guild_id) {
            return;
        }
        let settings = match self.security.get_settings(guild_id).await {
            Ok(s) => s,
            Err(err) => {
                error!(guild_id, error = %err, "failed to load security settings for antinuke fallback");
                return;
            }
        };
        if !settings.anti_nuke_enabled {
            return;
        }
        let audit_limit = u8::try_from(self.audit_fetch_limit.clamp(1, 100)).unwrap_or(10);
        let entries = match client
            .guild_audit_logs_list(guild_id, Some(action_type), audit_limit)
            .await
        {
            Ok(list) => list,
            Err(err) => {
                warn!(guild_id, action_type, error = %err, "failed to fetch audit logs for antinuke fallback");
                return;
            }
        };
        for entry in entries {
            self.process_audit_entry(Arc::clone(&client), entry, "")
                .await;
        }
    }

    /// Inspects a guild message for webhook spam or `@everyone`/`@here` abuse.
    /// Returns `true` if the webhook was terminated and messages purged.
    pub async fn inspect_message(
        &self,
        client: Arc<dyn DiscordClient>,
        event: &GuildMessageEvent,
    ) -> bool {
        if event.guild_id.is_empty() || self.suppression.is_suppressed(&event.guild_id) {
            return false;
        }
        let Some(ref webhook_id) = event.webhook_id else {
            return false;
        };
        if webhook_id.is_empty() {
            return false;
        }

        let settings = match self.security.get_settings(&event.guild_id).await {
            Ok(s) => s,
            Err(err) => {
                error!(guild_id = %event.guild_id, error = %err, "failed to load security settings for webhook message check");
                return false;
            }
        };
        if !settings.webhook_protection_enabled {
            return false;
        }

        if self
            .is_actor_bypassed(
                &event.guild_id,
                &event.channel_id,
                &event.author_id,
                &event.member_roles,
                BypassScope::Webhook,
            )
            .await
        {
            return false;
        }

        let mention_hits =
            count_everyone_here(&event.content).max(if event.mention_everyone { 1 } else { 0 });
        let now = (self.clock)();

        let mention_limit =
            usize::try_from(settings.webhook_spam_mention_limit.max(1)).unwrap_or(1);
        let msg_limit = usize::try_from(settings.webhook_spam_msg_limit.max(1)).unwrap_or(1);

        let Some(WebhookDrainResult {
            msg_count,
            total_mentions,
            tracked,
        }) = ({
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.record_webhook_and_drain_if_triggered(WebhookRecordParams {
                event,
                webhook_id,
                mention_hits,
                now,
                window_secs: settings.webhook_spam_window_secs,
                max_tracked_windows: self.max_tracked_windows,
                mention_limit,
                msg_limit,
            })
        })
        else {
            return false;
        };

        let mut by_channel: HashMap<String, Vec<String>> = HashMap::new();
        for (ch_id, msg_id) in tracked {
            if !ch_id.is_empty() && !msg_id.is_empty() {
                by_channel.entry(ch_id).or_default().push(msg_id);
            }
        }
        if !event.channel_id.is_empty() && !event.id.is_empty() {
            let list = by_channel.entry(event.channel_id.clone()).or_default();
            if !list.contains(&event.id) {
                list.push(event.id.clone());
            }
            let fetch_limit = u16::try_from(self.webhook_fetch_limit.clamp(1, 100)).unwrap_or(50);
            if let Ok(recent) = client
                .channel_messages_list(&event.channel_id, fetch_limit)
                .await
            {
                for m in recent {
                    if m.author_id == *webhook_id && !list.contains(&m.id) {
                        list.push(m.id);
                    }
                }
            }
        }

        let mut purged_count = 0usize;
        for (ch_id, ids) in by_channel {
            if ids.is_empty() {
                continue;
            }
            let count = ids.len();
            let c = Arc::clone(&client);
            let ch_c = ch_id.clone();
            let ids_c = ids.clone();
            match self
                .api_queue
                .run(&event.guild_id, move || {
                    let c = Arc::clone(&c);
                    let ch_c = ch_c.clone();
                    let ids_c = ids_c.clone();
                    async move { c.messages_bulk_delete(&ch_c, &ids_c).await }
                })
                .await
            {
                Ok(()) => {
                    purged_count += count;
                }
                Err(err) => {
                    warn!(guild_id = %event.guild_id, channel_id = %ch_id, error = %err, "failed to bulk delete webhook spam messages");
                }
            }
        }

        let reason = format!(
            "Webhook spam / mass mention abuse (mentions={total_mentions}, msgs={msg_count}, purged={purged_count})"
        );
        self.delete_webhook_and_log(
            Arc::clone(&client),
            &event.guild_id,
            webhook_id,
            webhook_id,
            &reason,
        )
        .await;
        true
    }

    async fn process_audit_entry(
        &self,
        client: Arc<dyn DiscordClient>,
        entry: AuditLogEntryInfo,
        channel_hint: &str,
    ) {
        if entry.guild_id.is_empty() || self.suppression.is_suppressed(&entry.guild_id) {
            return;
        }
        let supported = matches!(
            entry.action_type,
            AUDIT_ACTION_CHANNEL_DELETE
                | AUDIT_ACTION_MEMBER_KICK
                | AUDIT_ACTION_MEMBER_BAN_ADD
                | AUDIT_ACTION_ROLE_DELETE
                | AUDIT_ACTION_WEBHOOK_CREATE
        );
        if !supported {
            return;
        }

        let settings = match self.security.get_settings(&entry.guild_id).await {
            Ok(s) => s,
            Err(err) => {
                error!(guild_id = %entry.guild_id, error = %err, "failed to load security settings for audit entry");
                return;
            }
        };

        if entry.action_type == AUDIT_ACTION_WEBHOOK_CREATE {
            if !settings.webhook_protection_enabled {
                return;
            }
        } else if !settings.anti_nuke_enabled {
            return;
        }

        let now = (self.clock)();
        let is_new = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.try_mark_seen(
                &entry.guild_id,
                &entry,
                now,
                self.max_seen_audit_ids,
                self.max_audit_age,
                self.max_tracked_windows,
            )
        };
        if !is_new {
            return;
        }

        if entry.action_type == AUDIT_ACTION_WEBHOOK_CREATE {
            self.handle_webhook_create(client, &entry, channel_hint)
                .await;
            return;
        }

        let (limit, window_secs, action_label) = match entry.action_type {
            AUDIT_ACTION_CHANNEL_DELETE => (
                settings.channel_delete_limit,
                settings.channel_delete_window_secs,
                "Channel Delete",
            ),
            AUDIT_ACTION_ROLE_DELETE => (
                settings.role_delete_limit,
                settings.role_delete_window_secs,
                "Role Delete",
            ),
            AUDIT_ACTION_MEMBER_BAN_ADD => {
                (settings.ban_limit, settings.ban_window_secs, "Mass Ban")
            }
            AUDIT_ACTION_MEMBER_KICK => {
                (settings.kick_limit, settings.kick_window_secs, "Mass Kick")
            }
            _ => return,
        };

        let actor_id = entry.user_id.trim();
        if actor_id.is_empty() {
            return;
        }
        let bot_id = client.bot_user_id();
        if !bot_id.is_empty() && actor_id == bot_id {
            return;
        }
        match client.guild_owner_id(&entry.guild_id).await {
            Ok(owner_id) => {
                if !owner_id.is_empty() && actor_id == owner_id {
                    return;
                }
            }
            Err(DiscordError::NilSession) => {}
            Err(err) => {
                warn!(
                    guild_id = %entry.guild_id,
                    actor_id,
                    error = %err,
                    "failed to verify guild owner in antinuke; aborting containment"
                );
                return;
            }
        }

        let actor_roles = client
            .guild_member_roles_list(&entry.guild_id, actor_id)
            .await
            .unwrap_or_default();
        if self
            .is_actor_bypassed(
                &entry.guild_id,
                "",
                actor_id,
                &actor_roles,
                BypassScope::AntiNuke,
            )
            .await
        {
            return;
        }

        let breached = {
            let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
            guard.record_destructive_event(
                &entry.guild_id,
                actor_id,
                entry.action_type,
                now,
                window_secs,
                limit,
                self.max_tracked_windows,
            )
        };

        let Some(observed_count) = breached else {
            return;
        };

        self.respond_to_threshold_breach(
            client,
            &entry.guild_id,
            actor_id,
            &actor_roles,
            action_label,
            observed_count,
            limit,
            window_secs,
            settings.anti_nuke_auto_restore,
        )
        .await;
    }

    async fn handle_webhook_create(
        &self,
        client: Arc<dyn DiscordClient>,
        entry: &AuditLogEntryInfo,
        channel_hint: &str,
    ) {
        let actor_id = entry.user_id.trim();
        let bot_id = client.bot_user_id();
        if !bot_id.is_empty() && actor_id == bot_id {
            return;
        }
        match client.guild_owner_id(&entry.guild_id).await {
            Ok(owner_id) => {
                if !owner_id.is_empty() && actor_id == owner_id {
                    return;
                }
            }
            Err(DiscordError::NilSession) => {}
            Err(err) => {
                warn!(
                    guild_id = %entry.guild_id,
                    actor_id,
                    error = %err,
                    "failed to verify guild owner in webhook_create; aborting"
                );
                return;
            }
        }

        let actor_roles = if actor_id.is_empty() {
            Vec::new()
        } else {
            client
                .guild_member_roles_list(&entry.guild_id, actor_id)
                .await
                .unwrap_or_default()
        };

        if self
            .is_actor_bypassed(
                &entry.guild_id,
                channel_hint,
                actor_id,
                &actor_roles,
                BypassScope::Webhook,
            )
            .await
            || self
                .is_actor_bypassed(
                    &entry.guild_id,
                    channel_hint,
                    actor_id,
                    &actor_roles,
                    BypassScope::AntiNuke,
                )
                .await
        {
            return;
        }

        let mut target_webhook_id = entry.target_id.clone();
        if target_webhook_id.is_empty() && !channel_hint.is_empty() {
            if let Ok(hooks) = client.channel_webhooks_list(channel_hint).await {
                if let Some(found) = hooks
                    .into_iter()
                    .find(|w| w.user_id.as_deref() == Some(actor_id))
                {
                    target_webhook_id = found.id;
                }
            }
        }

        if target_webhook_id.is_empty() {
            return;
        }

        let reason = if actor_id.is_empty() {
            "Unauthorized webhook creation detected".to_string()
        } else {
            format!("Unauthorized webhook creation by <@{actor_id}>")
        };
        self.delete_webhook_and_log(
            client,
            &entry.guild_id,
            &target_webhook_id,
            actor_id,
            &reason,
        )
        .await;
    }

    async fn delete_webhook_and_log(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        webhook_id: &str,
        actor_id: &str,
        reason: &str,
    ) {
        if let Err(perm_err) =
            check_bot_guild_permissions(client.as_ref(), guild_id, Permissions::MANAGE_WEBHOOKS)
                .await
        {
            log_enforcement_error(
                self.audit.as_ref(),
                Arc::clone(&client),
                guild_id,
                "bot_permission_error",
                "Webhook Delete Failed",
                webhook_id,
                &perm_err,
            )
            .await;
            return;
        }

        let c = Arc::clone(&client);
        let wid = webhook_id.to_string();
        let res = self
            .api_queue
            .run(guild_id, move || {
                let c = Arc::clone(&c);
                let wid = wid.clone();
                async move { c.webhook_delete(&wid).await }
            })
            .await;

        match res {
            Ok(()) => {
                self.emit_bot_log(
                    client,
                    ModAuditEntry {
                        guild_id: guild_id.to_string(),
                        event_type: "bot_webhook_delete".to_string(),
                        action: "Webhook Deleted".to_string(),
                        target_id: webhook_id.to_string(),
                        moderator_id: if actor_id.is_empty() {
                            "system".to_string()
                        } else {
                            actor_id.to_string()
                        },
                        reason: reason.to_string(),
                        details: format!("Webhook ID: {webhook_id}"),
                    },
                )
                .await;
            }
            Err(err) => {
                log_enforcement_error(
                    self.audit.as_ref(),
                    client,
                    guild_id,
                    "bot_permission_error",
                    "Webhook Delete Failed",
                    webhook_id,
                    &format!("Failed to delete webhook {webhook_id}: {err}"),
                )
                .await;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn respond_to_threshold_breach(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        actor_id: &str,
        actor_roles: &[String],
        action_label: &str,
        observed_count: usize,
        limit: i64,
        window_secs: i64,
        auto_restore: bool,
    ) {
        let mut action_notes: Vec<String> = Vec::new();
        let trigger_reason = format!(
            "Anti-Nuke: {action_label} threshold breached ({observed_count}/{limit} in {window_secs}s) by {actor_id}"
        );

        let hierarchy_res =
            check_bot_hierarchy_over_member(client.as_ref(), guild_id, actor_id).await;
        if let Err(ref h_err) = hierarchy_res {
            log_enforcement_error(
                self.audit.as_ref(),
                Arc::clone(&client),
                guild_id,
                "bot_hierarchy_error",
                "Anti-Nuke Containment",
                actor_id,
                h_err,
            )
            .await;
            action_notes.push(format!("Hierarchy insufficient: {h_err}"));
        } else {
            let guild_roles = client.guild_roles_list(guild_id).await.unwrap_or_default();
            let role_map: HashMap<&str, &GuildRoleDetails> =
                guild_roles.iter().map(|r| (r.id.as_str(), r)).collect();

            let bot_id = client.bot_user_id();
            let owner_id = client.guild_owner_id(guild_id).await.unwrap_or_default();
            let bot_is_owner = !bot_id.is_empty() && bot_id == owner_id;
            let bot_top_pos = if bot_is_owner || bot_id.is_empty() {
                i64::MAX
            } else {
                client
                    .member_highest_role_position(guild_id, &bot_id)
                    .await
                    .map(|(pos, _)| pos)
                    .unwrap_or(0)
            };

            let mut removed_roles = Vec::new();
            let mut blocked_roles = Vec::new();
            let mut has_managed_dangerous = false;

            for rid in actor_roles {
                if rid == guild_id {
                    continue;
                }
                let Some(role) = role_map.get(rid.as_str()) else {
                    continue;
                };
                if !is_dangerous_role_permission(role.permissions) {
                    continue;
                }
                if role.managed {
                    has_managed_dangerous = true;
                    continue;
                }
                if !bot_is_owner && role.position >= bot_top_pos {
                    blocked_roles.push(rid.clone());
                    continue;
                }

                let c = Arc::clone(&client);
                let gid = guild_id.to_string();
                let uid = actor_id.to_string();
                let role_id = rid.clone();
                match self
                    .api_queue
                    .run(guild_id, move || {
                        let c = Arc::clone(&c);
                        let gid = gid.clone();
                        let uid = uid.clone();
                        let role_id = role_id.clone();
                        async move { c.guild_member_role_remove(&gid, &uid, &role_id).await }
                    })
                    .await
                {
                    Ok(()) => removed_roles.push(rid.clone()),
                    Err(err) => {
                        blocked_roles.push(format!("{rid} ({err})"));
                    }
                }
            }

            if !removed_roles.is_empty() {
                action_notes.push(format!(
                    "Removed dangerous roles: {}",
                    removed_roles.join(", ")
                ));
            }
            if !blocked_roles.is_empty() {
                let msg = format!(
                    "Could not remove higher/protected dangerous roles: {}",
                    blocked_roles.join(", ")
                );
                log_enforcement_error(
                    self.audit.as_ref(),
                    Arc::clone(&client),
                    guild_id,
                    "bot_hierarchy_error",
                    "Anti-Nuke Role Demotion",
                    actor_id,
                    &msg,
                )
                .await;
                action_notes.push(msg);
            }

            if has_managed_dangerous {
                let kick_res = client
                    .guild_member_delete_with_reason(guild_id, actor_id, &trigger_reason)
                    .await;
                match kick_res {
                    Ok(()) => {
                        action_notes.push("Kicked rogue bot/managed-role attacker".to_string());
                    }
                    Err(kick_err) => {
                        if let Some(audit) = &self.audit {
                            audit.mark_mod_action(guild_id, actor_id, "ban");
                        }
                        match client
                            .guild_ban_create_with_reason(guild_id, actor_id, &trigger_reason, 0)
                            .await
                        {
                            Ok(()) => {
                                action_notes.push(
                                    "Banned rogue bot/managed-role attacker (kick fallback)"
                                        .to_string(),
                                );
                            }
                            Err(ban_err) => {
                                if let Some(audit) = &self.audit {
                                    audit.clear_mod_action(guild_id, actor_id, "ban");
                                }
                                let msg = format!(
                                    "Failed to kick/ban managed-role attacker: kick={kick_err}; ban={ban_err}"
                                );
                                log_enforcement_error(
                                    self.audit.as_ref(),
                                    Arc::clone(&client),
                                    guild_id,
                                    "bot_permission_error",
                                    "Anti-Nuke Rogue Bot Containment",
                                    actor_id,
                                    &msg,
                                )
                                .await;
                                action_notes.push(msg);
                            }
                        }
                    }
                }
            } else if removed_roles.is_empty() && blocked_roles.is_empty() {
                action_notes.push("No removable dangerous roles found on actor".to_string());
            }
        }

        if auto_restore {
            let has_snapshot = match &self.snapshots {
                Some(repo) => match repo.latest(guild_id).await {
                    Ok(opt) => opt.is_some(),
                    Err(err) => {
                        warn!(guild_id, error = %err, "failed to check latest snapshot for auto-restore");
                        false
                    }
                },
                None => self.restorer.is_some(),
            };

            if !has_snapshot {
                action_notes
                    .push("Auto-restore skipped: no snapshot existed for this server".to_string());
            } else if let Some(restorer) = &self.restorer {
                match restorer
                    .restore_latest_auto(Arc::clone(&client), guild_id, &trigger_reason)
                    .await
                {
                    Ok(summary) => {
                        info!(guild_id, summary = %summary, "anti-nuke auto-restore completed");
                        action_notes.push(format!("Auto-restore: {summary}"));
                    }
                    Err(err) => {
                        warn!(guild_id, error = %err, "anti-nuke auto-restore failed");
                        action_notes.push(format!("Auto-restore error: {err}"));
                    }
                }
            } else {
                action_notes.push("Auto-restore skipped: snapshot restorer not wired".to_string());
            }
        }

        self.emit_bot_log(
            client,
            ModAuditEntry {
                guild_id: guild_id.to_string(),
                event_type: "bot_antinuke".to_string(),
                action: format!("Anti-Nuke Triggered ({action_label})"),
                target_id: actor_id.to_string(),
                moderator_id: "system".to_string(),
                reason: trigger_reason,
                details: action_notes.join(" | "),
            },
        )
        .await;
    }

    async fn is_actor_bypassed(
        &self,
        guild_id: &str,
        channel_id: &str,
        user_id: &str,
        member_roles: &[String],
        scope: BypassScope,
    ) -> bool {
        self.security
            .is_bypassed(guild_id, channel_id, user_id, member_roles, scope.as_str())
            .await
            .unwrap_or(false)
    }

    async fn emit_bot_log(&self, client: Arc<dyn DiscordClient>, entry: ModAuditEntry) {
        if let Some(audit) = &self.audit {
            audit.log_bot_action(client, entry).await;
        }
    }
}

fn count_everyone_here(content: &str) -> usize {
    content.matches("@everyone").count() + content.matches("@here").count()
}

pub fn register(
    router: &Router,
    security: Arc<SecurityRepo>,
    snapshots: Option<Arc<SnapshotRepo>>,
    restorer: Option<Arc<dyn SnapshotRestorer>>,
    suppression: Arc<ActiveOperationGuard>,
    api_queue: Arc<ApiQueue>,
    audit: Option<Arc<dyn ModAuditLogger>>,
) -> Arc<AntiNukeService> {
    register_with_config(
        router,
        security,
        snapshots,
        restorer,
        suppression,
        api_queue,
        audit,
        &SecurityConfig::default(),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn register_with_config(
    router: &Router,
    security: Arc<SecurityRepo>,
    snapshots: Option<Arc<SnapshotRepo>>,
    restorer: Option<Arc<dyn SnapshotRestorer>>,
    suppression: Arc<ActiveOperationGuard>,
    api_queue: Arc<ApiQueue>,
    audit: Option<Arc<dyn ModAuditLogger>>,
    cfg: &SecurityConfig,
) -> Arc<AntiNukeService> {
    let svc = Arc::new(
        AntiNukeService::new(security, snapshots, restorer, suppression, api_queue, audit)
            .with_security_config(cfg),
    );
    svc.register_gateway_events(router);
    let msg_svc = Arc::clone(&svc);
    router.register_message_create(move |client, ev| {
        let msg_svc = Arc::clone(&msg_svc);
        Box::pin(async move {
            let _ = msg_svc.inspect_message(client, &ev).await;
        })
    });
    svc
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::SqliteDb;

    #[test]
    fn entry_id_dedup_and_age_filter_and_cap_500() {
        let mut state = AntiNukeState::default();
        let now = Utc::now();

        let fresh = AuditLogEntryInfo {
            id: "e-1".to_string(),
            guild_id: "g1".to_string(),
            action_type: AUDIT_ACTION_CHANNEL_DELETE,
            user_id: "u1".to_string(),
            target_id: "c1".to_string(),
            reason: String::new(),
            created_at: now - ChronoDuration::seconds(5),
        };
        assert!(state.try_mark_seen(
            "g1",
            &fresh,
            now,
            MAX_SEEN_AUDIT_IDS_PER_GUILD,
            ChronoDuration::seconds(MAX_AUDIT_ENTRY_AGE_SECS),
            MAX_TRACKED_WINDOWS,
        ));
        assert!(!state.try_mark_seen(
            "g1",
            &fresh,
            now,
            MAX_SEEN_AUDIT_IDS_PER_GUILD,
            ChronoDuration::seconds(MAX_AUDIT_ENTRY_AGE_SECS),
            MAX_TRACKED_WINDOWS,
        ));

        let stale = AuditLogEntryInfo {
            id: "e-stale".to_string(),
            created_at: now - ChronoDuration::seconds(31),
            ..fresh.clone()
        };
        assert!(!state.try_mark_seen(
            "g1",
            &stale,
            now,
            MAX_SEEN_AUDIT_IDS_PER_GUILD,
            ChronoDuration::seconds(MAX_AUDIT_ENTRY_AGE_SECS),
            MAX_TRACKED_WINDOWS,
        ));

        for i in 0..550 {
            let entry = AuditLogEntryInfo {
                id: format!("cap-{i}"),
                created_at: now,
                ..fresh.clone()
            };
            assert!(state.try_mark_seen(
                "g1",
                &entry,
                now,
                MAX_SEEN_AUDIT_IDS_PER_GUILD,
                ChronoDuration::seconds(MAX_AUDIT_ENTRY_AGE_SECS),
                MAX_TRACKED_WINDOWS,
            ));
        }
        assert_eq!(
            state.seen_audit_ids.get("g1").unwrap().len(),
            MAX_SEEN_AUDIT_IDS_PER_GUILD
        );
    }

    #[test]
    fn destructive_window_triggers_on_limit() {
        let mut state = AntiNukeState::default();
        let now = Utc::now();
        assert!(state
            .record_destructive_event(
                "g1",
                "u1",
                AUDIT_ACTION_CHANNEL_DELETE,
                now,
                10,
                3,
                MAX_TRACKED_WINDOWS
            )
            .is_none());
        assert!(state
            .record_destructive_event(
                "g1",
                "u1",
                AUDIT_ACTION_CHANNEL_DELETE,
                now + ChronoDuration::seconds(2),
                10,
                3,
                MAX_TRACKED_WINDOWS
            )
            .is_none());
        assert_eq!(
            state.record_destructive_event(
                "g1",
                "u1",
                AUDIT_ACTION_CHANNEL_DELETE,
                now + ChronoDuration::seconds(5),
                10,
                3,
                MAX_TRACKED_WINDOWS
            ),
            Some(3)
        );
    }

    #[tokio::test]
    async fn suppression_guard_blocks_processing() {
        let db = SqliteDb::open(":memory:").unwrap();
        db.migrate().unwrap();
        let security = Arc::new(SecurityRepo::new(db));
        let suppression = Arc::new(ActiveOperationGuard::new());
        let _token = suppression.try_acquire_restore("g1").unwrap();
        assert!(suppression.is_suppressed("g1"));
        let svc = AntiNukeService::new(
            security,
            None,
            None,
            suppression,
            Arc::new(ApiQueue::for_tests()),
            None,
        );
        assert!(svc.suppression.is_suppressed("g1"));
    }

    #[test]
    fn seen_audit_ids_caps_tracked_guilds_and_config_wires_limits() {
        let mut state = AntiNukeState::default();
        let now = Utc::now();
        for g in 0..5 {
            let entry = AuditLogEntryInfo {
                id: format!("e-{g}"),
                guild_id: format!("g-{g}"),
                action_type: AUDIT_ACTION_CHANNEL_DELETE,
                user_id: "u1".to_string(),
                target_id: "c1".to_string(),
                reason: String::new(),
                created_at: now + ChronoDuration::seconds(g),
            };
            assert!(state.try_mark_seen(
                &entry.guild_id,
                &entry,
                now + ChronoDuration::seconds(g),
                10,
                ChronoDuration::seconds(30),
                3,
            ));
        }
        assert_eq!(state.seen_audit_ids.len(), 3);
        assert!(!state.seen_audit_ids.contains_key("g-0"));
        assert!(state.seen_audit_ids.contains_key("g-4"));

        let db = SqliteDb::open(":memory:").unwrap();
        db.migrate().unwrap();
        let cfg = SecurityConfig {
            antinuke_max_seen_audit_ids: 42,
            antinuke_max_audit_age: std::time::Duration::from_secs(9),
            antinuke_max_tracked_windows: 128,
            antinuke_webhook_fetch_limit: 25,
            antinuke_audit_fetch_limit: 15,
            ..Default::default()
        };
        let svc = AntiNukeService::new(
            Arc::new(SecurityRepo::new(db)),
            None,
            None,
            Arc::new(ActiveOperationGuard::new()),
            Arc::new(ApiQueue::for_tests()),
            None,
        )
        .with_security_config(&cfg);
        assert_eq!(svc.max_seen_audit_ids, 42);
        assert_eq!(svc.max_audit_age, ChronoDuration::seconds(9));
        assert_eq!(svc.max_tracked_windows, 128);
        assert_eq!(svc.webhook_fetch_limit, 25);
        assert_eq!(svc.audit_fetch_limit, 15);
    }
}
