use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, RwLock};

use async_trait::async_trait;
use chrono::{DateTime, Duration as ChronoDuration, TimeZone, Utc};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::{error, warn};

use crate::bot::{DiscordClient, MessageSend, ModAuditEntry, ModAuditLogger, DEFAULT_EMBED_COLOR};
use crate::config::LoggingRuntimeConfig;
use crate::store::{
    GuildRepo, GuildSettings, LogCategory, LogEventType, LogRepo, SecurityRepo, TimedBanRepo,
};

use super::cache::{
    AutoModRuleSnapshot, CachedMessage, ChannelSnapshot, ClockFn, EmojiSnapshot, GuildSnapshot,
    MemberSnapshot, OverwriteSnapshot, PresenceSnapshot, RoleSnapshot, ScheduledEventSnapshot,
    StageSnapshot, StateCache, StickerSnapshot, VoiceSnapshot,
};
use super::formatter::{render_embed_with_color, render_plain_text};
use super::types::{
    AutoModRuleEvent, ChannelEvent, GuildBanEvent, GuildScheduledEvent, LogActivity,
    LogActivityType, LogAttachment, LogClientStatus, LogEmoji, LogEntry, LogField, LogGuild,
    LogMember, LogMessage, LogPresence, LogRole, LogSticker, LogUser, ServerTag,
    StageInstanceEvent, VoiceStateSnapshotInput,
};

const DISPATCHER_QUEUE_SIZE: usize = 256;
const MOD_DISPATCHER_QUEUE_SIZE: usize = 128;
const CHANNEL_BACKOFF_THRESHOLD: u32 = 3;
const CHANNEL_BACKOFF_DURATION_SECS: i64 = 30;
const BACKOFF_PRUNE_THRESHOLD: usize = 64;
const BACKOFF_STALE_TTL_SECS: i64 = 3600;
const BACKOFF_HARD_CAP: usize = 1024;
const BACKOFF_HARD_TTL_SECS: i64 = 300;

#[derive(Debug, Clone, Default)]
struct ChannelFailure {
    count: u32,
    retry_after: Option<DateTime<Utc>>,
    last_failure: Option<DateTime<Utc>>,
}

struct DispatchJob {
    client: Arc<dyn DiscordClient>,
    channel_id: String,
    use_embed: bool,
    guild_settings: GuildSettings,
    entry: LogEntry,
}

#[derive(Default)]
struct DispatcherState {
    started: bool,
    stopping: bool,
    disp_tx: Option<mpsc::Sender<DispatchJob>>,
    mod_tx: Option<mpsc::Sender<DispatchJob>>,
}

struct DispatcherResetGuard {
    svc: Arc<LoggingService>,
}

impl Drop for DispatcherResetGuard {
    fn drop(&mut self) {
        let mut guard = self.svc.disp.lock().unwrap_or_else(|e| e.into_inner());
        guard.started = false;
        guard.stopping = false;
        guard.mod_tx = None;
        guard.disp_tx = None;
    }
}

pub struct LoggingService {
    pub(crate) logs: Arc<LogRepo>,
    pub(crate) guilds: Arc<GuildRepo>,
    pub(crate) timed_bans: Option<Arc<TimedBanRepo>>,
    pub(crate) security: RwLock<Option<Arc<SecurityRepo>>>,
    pub(crate) cache: StateCache,
    pub(crate) clock: ClockFn,
    pub(crate) max_bulk_delete_snippets: usize,
    pub(crate) max_bulk_delete_snippet_chars: usize,
    dispatcher_queue_size: usize,
    mod_dispatcher_queue_size: usize,
    channel_backoff_threshold: u32,
    channel_backoff_duration: ChronoDuration,
    default_embed_color: u32,
    backoff: Mutex<HashMap<String, ChannelFailure>>,
    disp: Mutex<DispatcherState>,
}

impl std::fmt::Debug for LoggingService {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LoggingService").finish_non_exhaustive()
    }
}

impl LoggingService {
    pub fn new(
        logs: Arc<LogRepo>,
        guilds: Arc<GuildRepo>,
        timed_bans: Option<Arc<TimedBanRepo>>,
    ) -> Self {
        Self::with_clock(logs, guilds, timed_bans, Arc::new(Utc::now))
    }

    pub fn with_clock(
        logs: Arc<LogRepo>,
        guilds: Arc<GuildRepo>,
        timed_bans: Option<Arc<TimedBanRepo>>,
        clock: ClockFn,
    ) -> Self {
        Self::with_config(
            logs,
            guilds,
            timed_bans,
            clock,
            &LoggingRuntimeConfig::default(),
            DEFAULT_EMBED_COLOR,
        )
    }

    pub fn with_runtime_config(
        logs: Arc<LogRepo>,
        guilds: Arc<GuildRepo>,
        timed_bans: Option<Arc<TimedBanRepo>>,
        cfg: &LoggingRuntimeConfig,
        default_embed_color: u32,
    ) -> Self {
        Self::with_config(
            logs,
            guilds,
            timed_bans,
            Arc::new(Utc::now),
            cfg,
            default_embed_color,
        )
    }

    pub fn with_config(
        logs: Arc<LogRepo>,
        guilds: Arc<GuildRepo>,
        timed_bans: Option<Arc<TimedBanRepo>>,
        clock: ClockFn,
        cfg: &LoggingRuntimeConfig,
        default_embed_color: u32,
    ) -> Self {
        let backoff_duration = ChronoDuration::from_std(cfg.channel_backoff_duration)
            .ok()
            .filter(|d| *d > ChronoDuration::zero())
            .unwrap_or_else(|| ChronoDuration::seconds(CHANNEL_BACKOFF_DURATION_SECS));
        let dispatcher_queue_size = if cfg.dispatcher_queue_size == 0 {
            DISPATCHER_QUEUE_SIZE
        } else {
            cfg.dispatcher_queue_size
        };
        let mod_dispatcher_queue_size = if cfg.mod_dispatcher_queue_size == 0 {
            MOD_DISPATCHER_QUEUE_SIZE
        } else {
            cfg.mod_dispatcher_queue_size
        };
        let channel_backoff_threshold = if cfg.channel_backoff_threshold == 0 {
            CHANNEL_BACKOFF_THRESHOLD
        } else {
            cfg.channel_backoff_threshold
        };
        Self {
            logs,
            guilds,
            timed_bans,
            security: RwLock::new(None),
            cache: StateCache::with_config(clock.clone(), cfg),
            clock,
            max_bulk_delete_snippets: cfg.max_bulk_delete_snippets.max(1),
            max_bulk_delete_snippet_chars: cfg.max_bulk_delete_snippet_chars.max(1),
            dispatcher_queue_size,
            mod_dispatcher_queue_size,
            channel_backoff_threshold,
            channel_backoff_duration: backoff_duration,
            default_embed_color,
            backoff: Mutex::new(HashMap::new()),
            disp: Mutex::new(DispatcherState::default()),
        }
    }

    pub fn with_security_repo(self, security: Arc<SecurityRepo>) -> Self {
        self.set_security_repo(security);
        self
    }

    pub fn set_security_repo(&self, security: Arc<SecurityRepo>) {
        let mut guard = self.security.write().unwrap_or_else(|e| e.into_inner());
        *guard = Some(security);
    }

    pub fn cache(&self) -> &StateCache {
        &self.cache
    }

    /// Starts a bounded background worker for Discord log delivery.
    /// When `cancel` is cancelled, all queued log entries are drained (moderation queue prioritized)
    /// before the returned `JoinHandle` completes.
    pub fn start_dispatcher(self: &Arc<Self>, cancel: CancellationToken) -> JoinHandle<()> {
        let (mod_tx, mut mod_rx) =
            mpsc::channel::<DispatchJob>(self.mod_dispatcher_queue_size.max(1));
        let (disp_tx, mut disp_rx) =
            mpsc::channel::<DispatchJob>(self.dispatcher_queue_size.max(1));

        {
            let mut guard = self.disp.lock().unwrap_or_else(|e| e.into_inner());
            if guard.started {
                return tokio::spawn(async {});
            }
            guard.started = true;
            guard.stopping = false;
            guard.mod_tx = Some(mod_tx);
            guard.disp_tx = Some(disp_tx);
        }

        let svc = Arc::clone(self);
        tokio::spawn(async move {
            let _reset_guard = DispatcherResetGuard {
                svc: Arc::clone(&svc),
            };
            let mut cancelled = false;
            loop {
                if !cancelled {
                    tokio::select! {
                        biased;
                        maybe_job = mod_rx.recv() => {
                            match maybe_job {
                                Some(job) => svc.deliver(job).await,
                                None => break,
                            }
                        }
                        maybe_job = disp_rx.recv() => {
                            match maybe_job {
                                Some(job) => svc.deliver(job).await,
                                None => break,
                            }
                        }
                        _ = cancel.cancelled() => {
                            cancelled = true;
                            let mut guard = svc.disp.lock().unwrap_or_else(|e| e.into_inner());
                            guard.stopping = true;
                            guard.mod_tx = None;
                            guard.disp_tx = None;
                        }
                    }
                } else {
                    if let Ok(job) = mod_rx.try_recv() {
                        svc.deliver(job).await;
                        continue;
                    }
                    if let Ok(job) = disp_rx.try_recv() {
                        svc.deliver(job).await;
                        continue;
                    }
                    if let Some(job) = mod_rx.recv().await {
                        svc.deliver(job).await;
                        continue;
                    }
                    if let Some(job) = disp_rx.recv().await {
                        svc.deliver(job).await;
                        continue;
                    }
                    break;
                }
            }
        })
    }

    pub(crate) async fn dispatch(&self, client: &Arc<dyn DiscordClient>, mut entry: LogEntry) {
        if entry.guild_id.is_empty() {
            return;
        }
        let cat = entry.event_type.category();

        let log_settings = match self.logs.get(&entry.guild_id).await {
            Ok(s) => s,
            Err(err) => {
                error!(guild_id = %entry.guild_id, event = %entry.event_type, error = %err, "failed to load log settings");
                return;
            }
        };
        if !log_settings.is_event_enabled(entry.event_type) {
            return;
        }

        let guild_settings = match self.guilds.get(&entry.guild_id).await {
            Ok(s) => s,
            Err(err) => {
                error!(guild_id = %entry.guild_id, event = %entry.event_type, error = %err, "failed to load guild settings");
                return;
            }
        };

        let ch_id = log_settings
            .resolve_channel_for_event(entry.event_type, &guild_settings.modlog_channel_id);
        if ch_id.is_empty() {
            return;
        }

        // Preserve legacy ModlogTitle customization for moderation embeds.
        if cat == LogCategory::Moderation && !guild_settings.modlog_title.trim().is_empty() {
            let action = entry
                .title
                .strip_prefix("Moderation: ")
                .unwrap_or(&entry.title)
                .to_string();
            let title_tmpl = guild_settings.modlog_title.trim();
            if title_tmpl.contains("{action}") {
                entry.title = title_tmpl.replace("{action}", &action);
            } else {
                entry.title = format!("{title_tmpl}: {action}");
            }
        }

        let job = DispatchJob {
            client: Arc::clone(client),
            channel_id: ch_id,
            use_embed: log_settings.use_embed(entry.event_type),
            guild_settings,
            entry,
        };

        let fallback_job = {
            let guard = self.disp.lock().unwrap_or_else(|e| e.into_inner());
            if guard.started {
                if guard.stopping {
                    return;
                }
                let target_tx = if cat == LogCategory::Moderation {
                    guard.mod_tx.as_ref().or(guard.disp_tx.as_ref())
                } else {
                    guard.disp_tx.as_ref()
                };
                if let Some(tx) = target_tx {
                    if let Err(err) = tx.try_send(job) {
                        warn!(
                            guild_id = %err.into_inner().entry.guild_id,
                            "logging dispatcher queue full; dropping event"
                        );
                    }
                }
                None
            } else {
                Some(job)
            }
        };

        if let Some(job) = fallback_job {
            self.deliver(job).await;
        }
    }

    async fn deliver(&self, job: DispatchJob) {
        if job.channel_id.is_empty() {
            return;
        }
        if self.is_channel_backed_off(&job.channel_id) {
            return;
        }

        let msg = if job.use_embed {
            let embed =
                render_embed_with_color(&job.entry, &job.guild_settings, self.default_embed_color);
            MessageSend {
                embeds: vec![embed],
                suppress_mentions: true,
                ..Default::default()
            }
        } else {
            let text = render_plain_text(&job.entry);
            MessageSend {
                content: text,
                suppress_mentions: true,
                ..Default::default()
            }
        };

        match job
            .client
            .channel_message_send_complex(&job.channel_id, msg)
            .await
        {
            Ok(()) => {
                self.reset_channel_failure(&job.channel_id);
            }
            Err(err) => {
                self.record_channel_failure(&job.channel_id);
                error!(
                    guild_id = %job.entry.guild_id,
                    channel_id = %job.channel_id,
                    event = %job.entry.event_type,
                    error = %err,
                    "failed to send log message"
                );
            }
        }
    }

    fn is_channel_backed_off(&self, channel_id: &str) -> bool {
        let now = (self.clock)();
        let guard = self.backoff.lock().unwrap_or_else(|e| e.into_inner());
        let Some(f) = guard.get(channel_id) else {
            return false;
        };
        f.count >= self.channel_backoff_threshold && f.retry_after.is_some_and(|retry| now < retry)
    }

    fn record_channel_failure(&self, channel_id: &str) {
        let now = (self.clock)();
        let mut guard = self.backoff.lock().unwrap_or_else(|e| e.into_inner());
        if guard.len() >= BACKOFF_PRUNE_THRESHOLD {
            let stale_cutoff = now - ChronoDuration::seconds(BACKOFF_STALE_TTL_SECS);
            guard.retain(|_, f| {
                f.retry_after.is_some_and(|retry| retry > now)
                    || f.last_failure.is_some_and(|t| t > stale_cutoff)
            });
            if guard.len() > BACKOFF_HARD_CAP {
                let hard_cutoff = now - ChronoDuration::seconds(BACKOFF_HARD_TTL_SECS);
                guard.retain(|_, f| {
                    f.retry_after.is_some_and(|retry| retry > now)
                        || f.last_failure.is_some_and(|t| t > hard_cutoff)
                });
            }
        }
        let f = guard.entry(channel_id.to_string()).or_default();
        f.count = f.count.saturating_add(1);
        f.last_failure = Some(now);
        if f.count >= self.channel_backoff_threshold {
            f.retry_after = Some(now + self.channel_backoff_duration);
        }
    }

    fn reset_channel_failure(&self, channel_id: &str) {
        let mut guard = self.backoff.lock().unwrap_or_else(|e| e.into_inner());
        guard.remove(channel_id);
    }

    // --- Moderation Gateway Handlers ---

    pub async fn on_guild_ban_add(&self, client: &Arc<dyn DiscordClient>, b: &GuildBanEvent) {
        if b.guild_id.is_empty() || b.user.id.is_empty() {
            return;
        }
        if self
            .cache
            .consume_mod_action(&b.guild_id, &b.user.id, "ban")
        {
            return;
        }
        self.log_moderation(
            Arc::clone(client),
            ModAuditEntry {
                guild_id: b.guild_id.clone(),
                event_type: LogEventType::ModBan.as_str().to_string(),
                action: "Ban".to_string(),
                target_id: b.user.id.clone(),
                moderator_id: "Unknown (Discord UI)".to_string(),
                reason: "Banned outside bot command".to_string(),
                details: String::new(),
            },
        )
        .await;
    }

    pub async fn on_guild_ban_remove(&self, client: &Arc<dyn DiscordClient>, b: &GuildBanEvent) {
        if b.guild_id.is_empty() || b.user.id.is_empty() {
            return;
        }
        if let Some(timed_bans) = &self.timed_bans {
            if let Err(err) = timed_bans.delete(&b.guild_id, &b.user.id).await {
                warn!(
                    guild_id = %b.guild_id,
                    user_id = %b.user.id,
                    error = %err,
                    "failed to delete timed ban on GuildBanRemove"
                );
            }
        }
        if self
            .cache
            .consume_mod_action(&b.guild_id, &b.user.id, "unban")
        {
            return;
        }
        self.log_moderation(
            Arc::clone(client),
            ModAuditEntry {
                guild_id: b.guild_id.clone(),
                event_type: LogEventType::ModUnban.as_str().to_string(),
                action: "Unban".to_string(),
                target_id: b.user.id.clone(),
                moderator_id: "Unknown (Discord UI)".to_string(),
                reason: "Unbanned outside bot command".to_string(),
                details: String::new(),
            },
        )
        .await;
    }

    // --- Guild Seeding & Delete Handlers ---

    pub async fn on_guild_create(
        &self,
        ev: &super::types::GuildCreateEvent,
        raw_tags: Option<&HashMap<String, ServerTag>>,
    ) {
        let g = &ev.guild;
        if g.id.is_empty() || g.unavailable {
            return;
        }

        self.cache.clear_guild(&g.id);
        self.cache.set_guild(&g.id, snapshot_from_guild(g));

        for ch in &g.channels {
            if ch.id.is_empty() {
                continue;
            }
            let mut snap = snapshot_from_channel(ch);
            if snap.guild_id.is_empty() {
                snap.guild_id = g.id.clone();
            }
            self.cache.set_channel(snap);
        }
        for th in &g.threads {
            if th.id.is_empty() {
                continue;
            }
            let mut snap = snapshot_from_channel(th);
            if snap.guild_id.is_empty() {
                snap.guild_id = g.id.clone();
            }
            self.cache.set_channel(snap);
        }

        for role in &g.roles {
            if role.id.is_empty() {
                continue;
            }
            self.cache.set_role(&g.id, snapshot_from_role(role));
        }

        self.cache
            .set_emojis(&g.id, snapshot_map_from_emojis(&g.emojis));
        self.cache
            .set_stickers(&g.id, snapshot_map_from_stickers(&g.stickers));

        for st in &g.stage_instances {
            if st.id.is_empty() {
                continue;
            }
            let mut snap = snapshot_from_stage(st);
            if snap.guild_id.is_empty() {
                snap.guild_id = g.id.clone();
            }
            self.cache.set_stage(snap);
        }

        for vs in &g.voice_states {
            if vs.user_id.is_empty() || vs.channel_id.is_empty() {
                continue;
            }
            self.cache.set_voice_state(
                &g.id,
                &vs.user_id,
                VoiceSnapshot {
                    channel_id: vs.channel_id.clone(),
                    mute: vs.mute,
                    self_mute: vs.self_mute,
                    deaf: vs.deaf,
                    self_deaf: vs.self_deaf,
                    self_stream: vs.self_stream,
                    self_video: vs.self_video,
                    suppress: vs.suppress,
                },
            );
        }

        for m in &g.members {
            if m.user.id.is_empty() {
                continue;
            }
            let tag = raw_tags.and_then(|tags| tags.get(&m.user.id));
            self.cache
                .set_member(&g.id, snapshot_from_member(&g.id, m, tag));
        }

        for p in &g.presences {
            if p.user.id.is_empty() {
                continue;
            }
            self.cache
                .set_presence(&g.id, &p.user.id, snapshot_from_presence(p, None));
            if let Some(tag) = raw_tags.and_then(|tags| tags.get(&p.user.id)) {
                if let Some(mut snap) = self.cache.get_member(&g.id, &p.user.id) {
                    snap.server_tag = tag.clone();
                    self.cache.set_member(&g.id, snap);
                }
            }
        }
    }

    pub async fn on_guild_members_chunk(
        &self,
        c: &super::types::GuildMembersChunkEvent,
        raw_tags: Option<&HashMap<String, ServerTag>>,
    ) {
        if c.guild_id.is_empty() {
            return;
        }
        for m in &c.members {
            if m.user.id.is_empty() {
                continue;
            }
            let tag = raw_tags.and_then(|tags| tags.get(&m.user.id));
            self.cache
                .set_member(&c.guild_id, snapshot_from_member(&c.guild_id, m, tag));
        }
        for p in &c.presences {
            if p.user.id.is_empty() {
                continue;
            }
            self.cache
                .set_presence(&c.guild_id, &p.user.id, snapshot_from_presence(p, None));
            if let Some(tag) = raw_tags.and_then(|tags| tags.get(&p.user.id)) {
                if let Some(mut snap) = self.cache.get_member(&c.guild_id, &p.user.id) {
                    snap.server_tag = tag.clone();
                    self.cache.set_member(&c.guild_id, snap);
                }
            }
        }
    }

    pub async fn on_guild_delete(&self, guild_id: &str, unavailable: bool) {
        if !unavailable && !guild_id.is_empty() {
            self.cache.clear_guild(guild_id);
        }
    }

    pub async fn on_thread_list_sync(&self, t: &super::types::ThreadListSyncEvent) {
        if t.guild_id.is_empty() {
            return;
        }
        for th in &t.threads {
            if th.id.is_empty() {
                continue;
            }
            let mut snap = snapshot_from_channel(th);
            if snap.guild_id.is_empty() {
                snap.guild_id = t.guild_id.clone();
            }
            self.cache.set_channel(snap);
        }
    }
}

#[async_trait]
impl ModAuditLogger for LoggingService {
    async fn log_moderation(&self, client: Arc<dyn DiscordClient>, entry: ModAuditEntry) {
        if entry.guild_id.is_empty() {
            return;
        }

        let ev = match LogEventType::from_str_opt(&entry.event_type) {
            Some(ev) => ev,
            None => match entry.action.trim().to_ascii_lowercase().as_str() {
                "ban" => LogEventType::ModBan,
                "unban" => LogEventType::ModUnban,
                "kick" => LogEventType::ModKick,
                "timeout" => LogEventType::ModTimeout,
                "untimeout" => LogEventType::ModUntimeout,
                "warn" => LogEventType::ModWarn,
                _ => return,
            },
        };

        let trimmed_action = entry.action.trim();
        let action = if trimmed_action.is_empty() {
            ev.label().to_string()
        } else {
            trimmed_action.to_string()
        };

        let mod_val = if entry.moderator_id.is_empty() {
            "Unknown".to_string()
        } else if entry.moderator_id == "Unknown (Discord UI)" || entry.moderator_id == "system" {
            entry.moderator_id.clone()
        } else {
            format!("<@{}> ({})", entry.moderator_id, entry.moderator_id)
        };

        let target_val = if entry.target_id.is_empty() {
            "-".to_string()
        } else {
            format!("<@{}> ({})", entry.target_id, entry.target_id)
        };

        let mut fields = vec![
            LogField {
                name: "Action".to_string(),
                value: action.clone(),
                inline: true,
            },
            LogField {
                name: "Target".to_string(),
                value: target_val,
                inline: true,
            },
            LogField {
                name: "Moderator".to_string(),
                value: mod_val,
                inline: true,
            },
            LogField {
                name: "Reason".to_string(),
                value: entry.reason,
                inline: false,
            },
        ];
        if !entry.details.trim().is_empty() {
            fields.push(LogField {
                name: "Details".to_string(),
                value: entry.details,
                inline: true,
            });
        }

        self.dispatch(
            &client,
            LogEntry {
                guild_id: entry.guild_id,
                event_type: ev,
                title: format!("Moderation: {action}"),
                description: String::new(),
                fields,
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    fn mark_mod_action(&self, guild_id: &str, user_id: &str, action: &str) {
        self.cache.mark_mod_action(guild_id, user_id, action);
    }

    fn clear_mod_action(&self, guild_id: &str, user_id: &str, action: &str) {
        self.cache.clear_mod_action(guild_id, user_id, action);
    }

    async fn log_bot_action(&self, client: Arc<dyn DiscordClient>, entry: ModAuditEntry) {
        if entry.guild_id.is_empty() {
            return;
        }

        let sec_repo = self
            .security
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .cloned();

        let mut ch_id = String::new();
        if let Some(repo) = sec_repo {
            if let Ok(sec) = repo.get_settings(&entry.guild_id).await {
                if !sec.security_log_channel_id.is_empty() {
                    ch_id = sec.security_log_channel_id;
                }
            }
        }

        let log_settings = match self.logs.get(&entry.guild_id).await {
            Ok(s) => s,
            Err(err) => {
                error!(guild_id = %entry.guild_id, event = %entry.event_type, error = %err, "failed to load log settings for bot action");
                return;
            }
        };
        let guild_settings = match self.guilds.get(&entry.guild_id).await {
            Ok(s) => s,
            Err(err) => {
                error!(guild_id = %entry.guild_id, event = %entry.event_type, error = %err, "failed to load guild settings for bot action");
                return;
            }
        };

        if ch_id.is_empty() {
            ch_id = log_settings.resolve_channel_for_event(
                LogEventType::ModWarn,
                &guild_settings.modlog_channel_id,
            );
        }
        if ch_id.is_empty() {
            return;
        }

        let action = if entry.action.trim().is_empty() {
            bot_event_label(&entry.event_type).to_string()
        } else {
            entry.action.trim().to_string()
        };

        let actor_val = if entry.moderator_id.is_empty() {
            "system".to_string()
        } else if entry.moderator_id == "Unknown (Discord UI)"
            || entry.moderator_id == "system"
            || entry.moderator_id == "auto"
        {
            entry.moderator_id.clone()
        } else {
            format!("<@{}> ({})", entry.moderator_id, entry.moderator_id)
        };

        let target_val = if entry.target_id.is_empty() {
            "-".to_string()
        } else {
            format!("<@{}> ({})", entry.target_id, entry.target_id)
        };

        let mut fields = vec![
            LogField {
                name: "Action".to_string(),
                value: action.clone(),
                inline: true,
            },
            LogField {
                name: "Event".to_string(),
                value: if entry.event_type.trim().is_empty() {
                    "-".to_string()
                } else {
                    entry.event_type.clone()
                },
                inline: true,
            },
            LogField {
                name: "Target".to_string(),
                value: target_val,
                inline: true,
            },
            LogField {
                name: "Actor".to_string(),
                value: actor_val,
                inline: true,
            },
            LogField {
                name: "Reason".to_string(),
                value: entry.reason,
                inline: false,
            },
        ];
        if !entry.details.trim().is_empty() {
            fields.push(LogField {
                name: "Details".to_string(),
                value: entry.details,
                inline: false,
            });
        }

        let job = DispatchJob {
            client: Arc::clone(&client),
            channel_id: ch_id,
            use_embed: log_settings.use_embed(LogEventType::ModWarn),
            guild_settings,
            entry: LogEntry {
                guild_id: entry.guild_id,
                event_type: LogEventType::ModWarn,
                title: format!("Bot Action: {action}"),
                description: String::new(),
                fields,
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        };

        let fallback_job = {
            let guard = self.disp.lock().unwrap_or_else(|e| e.into_inner());
            if guard.started {
                if guard.stopping {
                    return;
                }
                let target_tx = guard.mod_tx.as_ref().or(guard.disp_tx.as_ref());
                if let Some(tx) = target_tx {
                    if let Err(err) = tx.try_send(job) {
                        warn!(
                            guild_id = %err.into_inner().entry.guild_id,
                            "logging dispatcher queue full; dropping bot action event"
                        );
                    }
                }
                None
            } else {
                Some(job)
            }
        };

        if let Some(job) = fallback_job {
            self.deliver(job).await;
        }
    }
}

fn bot_event_label(event_type: &str) -> &str {
    match event_type {
        "bot_honeypot" => "Honeypot",
        "bot_link_filter" => "Link Filter",
        "bot_file_filter" => "File Filter",
        "bot_antiraid" => "Anti-Raid",
        "bot_antinuke" => "Anti-Nuke",
        "bot_webhook_delete" => "Webhook Protection",
        "bot_quarantine" => "Quarantine",
        "bot_jail" => "Jail",
        "bot_escalation" => "Escalation",
        "bot_snapshot" => "Snapshot",
        "bot_template" => "Template",
        "bot_ticket" => "Ticket",
        "bot_hierarchy_error" => "Hierarchy Error",
        "bot_permission_error" => "Permission Error",
        "" => "Bot Action",
        other => other,
    }
}

// --- Snapshot & Formatting Helpers ---

pub(crate) fn snapshot_from_member(
    guild_id: &str,
    m: &LogMember,
    tag: Option<&ServerTag>,
) -> MemberSnapshot {
    MemberSnapshot {
        user_id: m.user.id.clone(),
        guild_id: guild_id.to_string(),
        nick: m.nick.clone(),
        guild_avatar: m.avatar.clone(),
        user_avatar: m.user.avatar.clone(),
        username: m.user.username.clone(),
        global_name: m.user.global_name.clone(),
        roles: m.roles.clone(),
        server_tag: tag.cloned().unwrap_or_default(),
        boost_since: m.premium_since,
        timeout_until: m.communication_disabled_until,
        pending: m.pending,
    }
}

pub(crate) fn snapshot_from_presence(
    p: &LogPresence,
    prev: Option<&PresenceSnapshot>,
) -> PresenceSnapshot {
    let mut snap = PresenceSnapshot {
        status: if p.status.is_empty() {
            prev.map(|s| s.status.clone()).unwrap_or_default()
        } else {
            p.status.clone()
        },
        ..Default::default()
    };

    if p.status.is_empty() && p.client_status.is_empty() {
        if let Some(prev) = prev.filter(|s| !s.client_status_key.is_empty()) {
            snap.client_status_key = prev.client_status_key.clone();
            snap.client_status_display = prev.client_status_display.clone();
        } else {
            let (k, d) = format_client_status(&LogClientStatus::default());
            snap.client_status_key = k;
            snap.client_status_display = d;
        }
    } else {
        let (k, d) = format_client_status(&p.client_status);
        snap.client_status_key = k;
        snap.client_status_display = d;
    }

    for act in &p.activities {
        match act.kind {
            LogActivityType::Listening => {
                if snap.music_key.is_empty() {
                    snap.music_key = format!(
                        "{}|{}|{}|{}",
                        act.name, act.details, act.state, act.large_text
                    );
                    snap.music_display = format_music_activity(act);
                }
            }
            LogActivityType::Custom => {
                if snap.custom_status_key.is_empty() {
                    let display = format_custom_status(act);
                    if !display.is_empty() {
                        snap.custom_status_key =
                            format!("{}|{}|{}", act.emoji.id, act.emoji.name, act.state);
                        snap.custom_status_display = display;
                    }
                }
            }
            LogActivityType::Game
            | LogActivityType::Streaming
            | LogActivityType::Watching
            | LogActivityType::Competing => {
                if snap.game_key.is_empty() {
                    snap.game_key = format!(
                        "{}|{}|{}|{}",
                        act.kind as u8, act.name, act.details, act.state
                    );
                    snap.game_display = format_game_activity(act);
                }
            }
        }
    }

    snap
}

pub(crate) fn format_client_status(cs: &LogClientStatus) -> (String, String) {
    let d = first_non_empty(&cs.desktop, "offline");
    let m = first_non_empty(&cs.mobile, "offline");
    let w = first_non_empty(&cs.web, "offline");
    let key = format!("desktop:{d}|mobile:{m}|web:{w}");
    let display = format!("Desktop: {d}, Mobile: {m}, Web: {w}");
    (key, display)
}

fn format_custom_status(act: &LogActivity) -> String {
    let mut parts = Vec::new();
    if !act.emoji.id.is_empty() && !act.emoji.name.is_empty() {
        if act.emoji.animated {
            parts.push(format!("<a:{}:{}>", act.emoji.name, act.emoji.id));
        } else {
            parts.push(format!("<:{}:{}>", act.emoji.name, act.emoji.id));
        }
    } else if !act.emoji.name.trim().is_empty() {
        parts.push(act.emoji.name.trim().to_string());
    }
    if !act.state.trim().is_empty() {
        parts.push(act.state.trim().to_string());
    }
    parts.join(" ")
}

fn format_game_activity(act: &LogActivity) -> String {
    let verb = match act.kind {
        LogActivityType::Streaming => "Streaming",
        LogActivityType::Watching => "Watching",
        LogActivityType::Competing => "Competing in",
        _ => "Playing",
    };
    let base = format!("{verb} {}", act.name).trim().to_string();
    let mut extra = Vec::new();
    if !act.details.trim().is_empty() {
        extra.push(act.details.as_str());
    }
    if !act.state.trim().is_empty() {
        extra.push(act.state.as_str());
    }
    if !extra.is_empty() {
        format!("{base} ({})", extra.join(" — "))
    } else {
        base
    }
}

fn format_music_activity(act: &LogActivity) -> String {
    let service = if act.name.trim().is_empty() {
        "Listening"
    } else {
        act.name.trim()
    };
    let track = act.details.trim();
    let artist = act.state.trim();
    let album = act.large_text.trim();

    let mut detail = match (!track.is_empty(), !artist.is_empty()) {
        (true, true) => format!("{track} - {artist}"),
        (true, false) => track.to_string(),
        (false, true) => artist.to_string(),
        (false, false) => String::new(),
    };
    if !album.is_empty() && !detail.is_empty() {
        detail = format!("{detail} ({album})");
    }
    if !detail.is_empty() {
        format!("{service}: {detail}")
    } else {
        service.to_string()
    }
}

pub(crate) fn snapshot_from_voice_input(vs: &VoiceStateSnapshotInput) -> VoiceSnapshot {
    VoiceSnapshot {
        channel_id: vs.channel_id.clone(),
        mute: vs.mute,
        self_mute: vs.self_mute,
        deaf: vs.deaf,
        self_deaf: vs.self_deaf,
        self_stream: vs.self_stream,
        self_video: vs.self_video,
        suppress: vs.suppress,
    }
}

pub(crate) fn snapshot_from_guild(g: &LogGuild) -> GuildSnapshot {
    GuildSnapshot {
        name: g.name.clone(),
        icon: g.icon.clone(),
        banner: g.banner.clone(),
        owner_id: g.owner_id.clone(),
        afk_channel_id: g.afk_channel_id.clone(),
        afk_timeout: g.afk_timeout,
        system_channel_id: g.system_channel_id.clone(),
        rules_channel_id: g.rules_channel_id.clone(),
        verification_level: g.verification_level,
        explicit_content_filter: g.explicit_content_filter,
        vanity_url_code: g.vanity_url_code.clone(),
        description: g.description.clone(),
        nsfw_level: g.nsfw_level,
    }
}

pub(crate) fn snapshot_from_channel(c: &ChannelEvent) -> ChannelSnapshot {
    let mut overwrites: Vec<OverwriteSnapshot> = c
        .permission_overwrites
        .iter()
        .map(|ow| OverwriteSnapshot {
            id: ow.id.clone(),
            kind: ow.kind,
            allow: ow.allow,
            deny: ow.deny,
        })
        .collect();
    overwrites.sort_by(|a, b| a.kind.cmp(&b.kind).then_with(|| a.id.cmp(&b.id)));
    ChannelSnapshot {
        id: c.id.clone(),
        guild_id: c.guild_id.clone(),
        name: c.name.clone(),
        topic: c.topic.clone(),
        channel_type: c.channel_type,
        nsfw: c.nsfw,
        rate_limit_per_user: c.rate_limit_per_user,
        bitrate: c.bitrate,
        user_limit: c.user_limit,
        parent_id: c.parent_id.clone(),
        permission_overwrites: overwrites,
        archived: c.archived,
        locked: c.locked,
        auto_archive_duration: c.auto_archive_duration,
        invitable: c.invitable,
        applied_tags: c.applied_tags.clone(),
    }
}

pub(crate) fn snapshot_from_role(r: &LogRole) -> RoleSnapshot {
    RoleSnapshot {
        id: r.id.clone(),
        name: r.name.clone(),
        color: r.color,
        hoist: r.hoist,
        mentionable: r.mentionable,
        permissions: r.permissions,
        position: r.position,
    }
}

pub(crate) fn snapshot_map_from_emojis(emojis: &[LogEmoji]) -> HashMap<String, EmojiSnapshot> {
    let mut out = HashMap::with_capacity(emojis.len());
    for em in emojis {
        if em.id.is_empty() {
            continue;
        }
        out.insert(
            em.id.clone(),
            EmojiSnapshot {
                id: em.id.clone(),
                name: em.name.clone(),
                animated: em.animated,
            },
        );
    }
    out
}

pub(crate) fn snapshot_map_from_stickers(
    stickers: &[LogSticker],
) -> HashMap<String, StickerSnapshot> {
    let mut out = HashMap::with_capacity(stickers.len());
    for st in stickers {
        if st.id.is_empty() {
            continue;
        }
        out.insert(
            st.id.clone(),
            StickerSnapshot {
                id: st.id.clone(),
                name: st.name.clone(),
                description: st.description.clone(),
                tags: st.tags.clone(),
                format_type: st.format_type,
                available: st.available,
            },
        );
    }
    out
}

pub(crate) fn snapshot_from_stage(st: &StageInstanceEvent) -> StageSnapshot {
    StageSnapshot {
        id: st.id.clone(),
        guild_id: st.guild_id.clone(),
        channel_id: st.channel_id.clone(),
        topic: st.topic.clone(),
        privacy_level: st.privacy_level,
        discoverable_disabled: st.discoverable_disabled,
        guild_scheduled_event_id: st.guild_scheduled_event_id.clone(),
    }
}

pub(crate) fn snapshot_from_scheduled_event(ev: &GuildScheduledEvent) -> ScheduledEventSnapshot {
    ScheduledEventSnapshot {
        id: ev.id.clone(),
        guild_id: ev.guild_id.clone(),
        channel_id: ev.channel_id.clone(),
        name: ev.name.clone(),
        description: ev.description.clone(),
        scheduled_start_time: ev.scheduled_start_time,
        scheduled_end_time: ev.scheduled_end_time,
        privacy_level: ev.privacy_level,
        status: ev.status,
        entity_type: ev.entity_type,
        location: ev.location.clone(),
    }
}

pub(crate) fn snapshot_from_auto_mod_rule(r: &AutoModRuleEvent) -> AutoModRuleSnapshot {
    let mut exempt_roles = r.exempt_roles.clone();
    exempt_roles.sort();
    let mut exempt_channels = r.exempt_channels.clone();
    exempt_channels.sort();
    AutoModRuleSnapshot {
        id: r.id.clone(),
        guild_id: r.guild_id.clone(),
        name: r.name.clone(),
        event_type: r.event_type,
        trigger_type: r.trigger_type,
        enabled: r.enabled,
        exempt_roles,
        exempt_channels,
        action_count: r.action_count,
    }
}

pub(crate) fn cached_message_from_dto(m: &LogMessage) -> CachedMessage {
    let (author_id, author_tag) = match &m.author {
        Some(a) => (a.id.clone(), a.display_tag()),
        None => (String::new(), String::new()),
    };
    CachedMessage {
        id: m.id.clone(),
        guild_id: m.guild_id.clone(),
        channel_id: m.channel_id.clone(),
        author_id,
        author_tag,
        content: m.content.clone(),
        attachment_urls: attachment_urls(&m.attachments),
    }
}

pub(crate) fn attachment_urls(attachments: &[LogAttachment]) -> Vec<String> {
    let mut urls = Vec::with_capacity(attachments.len());
    for att in attachments {
        if !att.url.is_empty() {
            urls.push(att.url.clone());
        } else if !att.proxy_url.is_empty() {
            urls.push(att.proxy_url.clone());
        } else if !att.filename.is_empty() {
            urls.push(att.filename.clone());
        }
    }
    urls
}

pub(crate) fn format_message_content(content: &str, attachments: &[String]) -> String {
    let trimmed = content.trim();
    if attachments.is_empty() {
        if trimmed.is_empty() {
            return "-".to_string();
        }
        return content.to_string();
    }
    let att_line = format!("Attachments: {}", attachments.join(", "));
    if trimmed.is_empty() {
        return att_line;
    }
    format!("{content}\n{att_line}")
}

pub(crate) fn format_user_ref(u: &LogUser) -> String {
    let tag = u.display_tag();
    if !tag.is_empty() && tag != "#" {
        format!("<@{}> ({tag})", u.id)
    } else {
        format!("<@{}>", u.id)
    }
}

pub(crate) fn format_optional_user(user_id: &str) -> String {
    if user_id.is_empty() {
        "(unknown)".to_string()
    } else {
        format!("<@{user_id}>")
    }
}

pub(crate) fn format_cached_author(author_id: &str, author_tag: &str) -> String {
    match (!author_id.is_empty(), !author_tag.is_empty()) {
        (true, true) => format!("<@{author_id}> ({author_tag})"),
        (true, false) => format!("<@{author_id}>"),
        (false, true) => author_tag.to_string(),
        (false, false) => "(unknown)".to_string(),
    }
}

pub(crate) fn format_channel_ref(client: &Arc<dyn DiscordClient>, channel_id: &str) -> String {
    if channel_id.is_empty() {
        return "-".to_string();
    }
    let name = client.channel_name(channel_id);
    if !name.is_empty() {
        format!("<#{channel_id}> (#{name})")
    } else {
        format!("<#{channel_id}>")
    }
}

pub(crate) fn format_optional_channel(channel_id: &str) -> String {
    if channel_id.is_empty() {
        "(none)".to_string()
    } else {
        format!("<#{channel_id}>")
    }
}

pub(crate) fn format_role_ref(
    client: &Arc<dyn DiscordClient>,
    guild_id: &str,
    role_id: &str,
) -> String {
    if role_id.is_empty() {
        return "-".to_string();
    }
    let name = client.role_name(guild_id, role_id);
    if !name.is_empty() {
        format!("<@&{role_id}> ({name})")
    } else {
        format!("<@&{role_id}>")
    }
}

pub(crate) fn format_role_list(
    client: &Arc<dyn DiscordClient>,
    guild_id: &str,
    role_ids: &[String],
) -> String {
    role_ids
        .iter()
        .map(|id| format_role_ref(client, guild_id, id))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(crate) fn format_user_names(username: &str, global_name: &str) -> String {
    if !global_name.is_empty() && global_name != username {
        format!("{username} ({global_name})")
    } else {
        value_or_none(username)
    }
}

pub(crate) fn value_or_none(v: &str) -> String {
    if v.trim().is_empty() {
        "(none)".to_string()
    } else {
        v.to_string()
    }
}

pub(crate) fn first_non_empty<'a>(a: &'a str, b: &'a str) -> &'a str {
    if !a.is_empty() {
        a
    } else {
        b
    }
}

pub(crate) fn user_avatar_url(user_id: &str, avatar_hash: &str) -> String {
    if user_id.is_empty() {
        return "(none)".to_string();
    }
    if avatar_hash.is_empty() {
        let idx = user_id.parse::<u64>().unwrap_or(0);
        return format!(
            "https://cdn.discordapp.com/embed/avatars/{}.png",
            (idx >> 22) % 6
        );
    }
    let ext = if avatar_hash.starts_with("a_") {
        "gif"
    } else {
        "png"
    };
    format!("https://cdn.discordapp.com/avatars/{user_id}/{avatar_hash}.{ext}?size=256")
}

pub(crate) fn member_effective_avatar_url(
    guild_id: &str,
    user_id: &str,
    guild_avatar: &str,
    user_avatar: &str,
) -> String {
    if !guild_avatar.is_empty() && !guild_id.is_empty() && !user_id.is_empty() {
        let ext = if guild_avatar.starts_with("a_") {
            "gif"
        } else {
            "png"
        };
        return format!(
            "https://cdn.discordapp.com/guilds/{guild_id}/users/{user_id}/avatars/{guild_avatar}.{ext}?size=256"
        );
    }
    user_avatar_url(user_id, user_avatar)
}

pub(crate) fn diff_string_sets(
    old_items: &[String],
    new_items: &[String],
) -> (Vec<String>, Vec<String>) {
    let old_set: HashSet<&str> = old_items.iter().map(String::as_str).collect();
    let new_set: HashSet<&str> = new_items.iter().map(String::as_str).collect();

    let mut added: Vec<String> = new_set
        .difference(&old_set)
        .map(|s| (*s).to_string())
        .collect();
    let mut removed: Vec<String> = old_set
        .difference(&new_set)
        .map(|s| (*s).to_string())
        .collect();
    added.sort();
    removed.sort();
    (added, removed)
}

pub(crate) fn channel_type_label(t: u8) -> String {
    match t {
        0 => "Text".to_string(),
        2 => "Voice".to_string(),
        4 => "Category".to_string(),
        5 => "Announcement".to_string(),
        13 => "Stage".to_string(),
        15 => "Forum".to_string(),
        16 => "Media".to_string(),
        10..=12 => "Thread".to_string(),
        _ => format!("Type({t})"),
    }
}

pub(crate) fn snowflake_timestamp(id: &str) -> Option<DateTime<Utc>> {
    let val = id.parse::<u64>().ok()?;
    let ms = ((val >> 22) + 1_420_070_400_000) as i64;
    Utc.timestamp_millis_opt(ms).single()
}
