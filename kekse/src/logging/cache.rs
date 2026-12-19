use std::collections::{BTreeSet, HashMap, VecDeque};
use std::sync::{Arc, RwLock};

use chrono::{DateTime, Duration as ChronoDuration, Utc};

use crate::config::LoggingRuntimeConfig;

use super::types::{
    LogAutoModTriggerType, LogScheduledEventEntityType, LogScheduledEventStatus, ServerTag,
};

pub const MAX_CACHED_MESSAGES_PER_GUILD: usize = 500;
pub const MOD_ACTION_DEDUP_TTL: ChronoDuration = ChronoDuration::seconds(15);

pub type ClockFn = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CachedMessage {
    pub id: String,
    pub guild_id: String,
    pub channel_id: String,
    pub author_id: String,
    pub author_tag: String,
    pub content: String,
    pub attachment_urls: Vec<String>,
}

#[derive(Debug, Default)]
struct GuildMessageCache {
    order: VecDeque<String>,
    messages: HashMap<String, CachedMessage>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MemberSnapshot {
    pub user_id: String,
    pub guild_id: String,
    pub nick: String,
    pub guild_avatar: String,
    pub user_avatar: String,
    pub username: String,
    pub global_name: String,
    pub roles: Vec<String>,
    pub server_tag: ServerTag,
    pub boost_since: Option<DateTime<Utc>>,
    pub timeout_until: Option<DateTime<Utc>>,
    pub pending: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PresenceSnapshot {
    pub status: String,
    pub game_key: String,
    pub game_display: String,
    pub music_key: String,
    pub music_display: String,
    pub custom_status_key: String,
    pub custom_status_display: String,
    pub client_status_key: String,
    pub client_status_display: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VoiceSnapshot {
    pub channel_id: String,
    pub mute: bool,
    pub self_mute: bool,
    pub deaf: bool,
    pub self_deaf: bool,
    pub self_stream: bool,
    pub self_video: bool,
    pub suppress: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuildSnapshot {
    pub name: String,
    pub icon: String,
    pub banner: String,
    pub owner_id: String,
    pub afk_channel_id: String,
    pub afk_timeout: i32,
    pub system_channel_id: String,
    pub rules_channel_id: String,
    pub verification_level: u8,
    pub explicit_content_filter: u8,
    pub vanity_url_code: String,
    pub description: String,
    pub nsfw_level: u8,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OverwriteSnapshot {
    pub id: String,
    pub kind: u8,
    pub allow: u64,
    pub deny: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChannelSnapshot {
    pub id: String,
    pub guild_id: String,
    pub name: String,
    pub topic: String,
    pub channel_type: u8,
    pub nsfw: bool,
    pub rate_limit_per_user: i32,
    pub bitrate: i32,
    pub user_limit: i32,
    pub parent_id: String,
    pub permission_overwrites: Vec<OverwriteSnapshot>,
    pub archived: bool,
    pub locked: bool,
    pub auto_archive_duration: i32,
    pub invitable: bool,
    pub applied_tags: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoleSnapshot {
    pub id: String,
    pub name: String,
    pub color: u32,
    pub hoist: bool,
    pub mentionable: bool,
    pub permissions: u64,
    pub position: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EmojiSnapshot {
    pub id: String,
    pub name: String,
    pub animated: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StickerSnapshot {
    pub id: String,
    pub name: String,
    pub description: String,
    pub tags: String,
    pub format_type: u8,
    pub available: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StageSnapshot {
    pub id: String,
    pub guild_id: String,
    pub channel_id: String,
    pub topic: String,
    pub privacy_level: u8,
    pub discoverable_disabled: bool,
    pub guild_scheduled_event_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScheduledEventSnapshot {
    pub id: String,
    pub guild_id: String,
    pub channel_id: String,
    pub name: String,
    pub description: String,
    pub scheduled_start_time: Option<DateTime<Utc>>,
    pub scheduled_end_time: Option<DateTime<Utc>>,
    pub privacy_level: u8,
    pub status: LogScheduledEventStatus,
    pub entity_type: LogScheduledEventEntityType,
    pub location: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutoModRuleSnapshot {
    pub id: String,
    pub guild_id: String,
    pub name: String,
    pub event_type: u8,
    pub trigger_type: LogAutoModTriggerType,
    pub enabled: bool,
    pub exempt_roles: Vec<String>,
    pub exempt_channels: Vec<String>,
    pub action_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ModActionKey {
    guild_id: String,
    user_id: String,
    action: String,
}

#[derive(Debug, Default)]
struct CacheInner {
    messages: HashMap<String, GuildMessageCache>,
    members: HashMap<String, HashMap<String, MemberSnapshot>>,
    user_guilds: HashMap<String, BTreeSet<String>>,
    presences: HashMap<String, HashMap<String, PresenceSnapshot>>,
    voice: HashMap<String, HashMap<String, VoiceSnapshot>>,
    guilds: HashMap<String, GuildSnapshot>,
    channels: HashMap<String, ChannelSnapshot>,
    roles: HashMap<String, HashMap<String, RoleSnapshot>>,
    emojis: HashMap<String, HashMap<String, EmojiSnapshot>>,
    stickers: HashMap<String, HashMap<String, StickerSnapshot>>,
    stages: HashMap<String, StageSnapshot>,
    scheduled_events: HashMap<String, ScheduledEventSnapshot>,
    auto_mod_rules: HashMap<String, AutoModRuleSnapshot>,
    mod_actions: HashMap<ModActionKey, DateTime<Utc>>,
}

pub struct StateCache {
    inner: RwLock<CacheInner>,
    clock: ClockFn,
    max_cached_messages_per_guild: usize,
    mod_action_dedup_ttl: ChronoDuration,
}

impl std::fmt::Debug for StateCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StateCache").finish_non_exhaustive()
    }
}

impl Default for StateCache {
    fn default() -> Self {
        Self::new()
    }
}

impl StateCache {
    pub fn new() -> Self {
        Self::with_clock(Arc::new(Utc::now))
    }

    pub fn with_runtime_config(cfg: &LoggingRuntimeConfig) -> Self {
        Self::with_config(Arc::new(Utc::now), cfg)
    }

    pub fn with_clock(clock: ClockFn) -> Self {
        Self::with_config(clock, &LoggingRuntimeConfig::default())
    }

    pub fn with_config(clock: ClockFn, cfg: &LoggingRuntimeConfig) -> Self {
        let dedup_ttl = ChronoDuration::from_std(cfg.mod_action_dedup_ttl)
            .ok()
            .filter(|d| *d > ChronoDuration::zero())
            .unwrap_or(MOD_ACTION_DEDUP_TTL);
        Self {
            inner: RwLock::new(CacheInner::default()),
            clock,
            max_cached_messages_per_guild: cfg.max_cached_messages_per_guild.max(1),
            mod_action_dedup_ttl: dedup_ttl,
        }
    }

    pub fn now(&self) -> DateTime<Utc> {
        (self.clock)()
    }

    pub fn clear_guild(&self, guild_id: &str) {
        if guild_id.is_empty() {
            return;
        }
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        guard.messages.remove(guild_id);
        if let Some(users) = guard.members.remove(guild_id) {
            for uid in users.keys() {
                let remove_user = if let Some(gs) = guard.user_guilds.get_mut(uid) {
                    gs.remove(guild_id);
                    gs.is_empty()
                } else {
                    false
                };
                if remove_user {
                    guard.user_guilds.remove(uid);
                }
            }
        }
        guard.presences.remove(guild_id);
        guard.voice.remove(guild_id);
        guard.guilds.remove(guild_id);
        guard.roles.remove(guild_id);
        guard.emojis.remove(guild_id);
        guard.stickers.remove(guild_id);

        guard.channels.retain(|_, ch| ch.guild_id != guild_id);
        guard.stages.retain(|_, st| st.guild_id != guild_id);
        guard
            .scheduled_events
            .retain(|_, ev| ev.guild_id != guild_id);
        guard.auto_mod_rules.retain(|_, r| r.guild_id != guild_id);
        guard.mod_actions.retain(|k, _| k.guild_id != guild_id);
    }

    pub fn delete_presence(&self, guild_id: &str, user_id: &str) {
        if guild_id.is_empty() || user_id.is_empty() {
            return;
        }
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let remove_guild = if let Some(gm) = guard.presences.get_mut(guild_id) {
            gm.remove(user_id);
            gm.is_empty()
        } else {
            false
        };
        if remove_guild {
            guard.presences.remove(guild_id);
        }
    }

    // --- Message cache (configurable max per guild, FIFO eviction) ---

    pub fn set_message(&self, msg: CachedMessage) {
        if msg.guild_id.is_empty() || msg.id.is_empty() {
            return;
        }
        let max_msgs = self.max_cached_messages_per_guild.max(1);
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let gc = guard.messages.entry(msg.guild_id.clone()).or_default();
        if gc.messages.contains_key(&msg.id) {
            gc.messages.insert(msg.id.clone(), msg);
            return;
        }
        while gc.order.len() >= max_msgs {
            if let Some(oldest_id) = gc.order.pop_front() {
                gc.messages.remove(&oldest_id);
            }
        }
        gc.order.push_back(msg.id.clone());
        gc.messages.insert(msg.id.clone(), msg);
    }

    pub fn get_message(&self, guild_id: &str, message_id: &str) -> Option<CachedMessage> {
        if guild_id.is_empty() || message_id.is_empty() {
            return None;
        }
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        guard
            .messages
            .get(guild_id)
            .and_then(|gc| gc.messages.get(message_id))
            .cloned()
    }

    pub fn pop_message(&self, guild_id: &str, message_id: &str) -> Option<CachedMessage> {
        if guild_id.is_empty() || message_id.is_empty() {
            return None;
        }
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let (msg, remove_guild) = {
            let gc = guard.messages.get_mut(guild_id)?;
            let msg = gc.messages.remove(message_id)?;
            if let Some(pos) = gc.order.iter().position(|id| id == message_id) {
                gc.order.remove(pos);
            }
            (msg, gc.messages.is_empty())
        };
        if remove_guild {
            guard.messages.remove(guild_id);
        }
        Some(msg)
    }

    pub fn pop_messages(&self, guild_id: &str, message_ids: &[String]) -> Vec<CachedMessage> {
        if guild_id.is_empty() || message_ids.is_empty() {
            return Vec::new();
        }
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let (out, remove_guild) = {
            let Some(gc) = guard.messages.get_mut(guild_id) else {
                return Vec::new();
            };
            let mut out = Vec::new();
            let mut removed = HashMap::with_capacity(message_ids.len());
            for id in message_ids {
                if let Some(msg) = gc.messages.remove(id) {
                    out.push(msg);
                    removed.insert(id.clone(), ());
                }
            }
            if !removed.is_empty() {
                gc.order.retain(|id| !removed.contains_key(id));
            }
            (out, gc.messages.is_empty())
        };
        if remove_guild {
            guard.messages.remove(guild_id);
        }
        out
    }

    // --- Member snapshots & reverse user -> guilds index ---

    pub fn set_member(&self, guild_id: &str, mut snap: MemberSnapshot) {
        if guild_id.is_empty() || snap.user_id.is_empty() {
            return;
        }
        snap.guild_id = guild_id.to_string();
        let user_id = snap.user_id.clone();

        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        guard
            .members
            .entry(guild_id.to_string())
            .or_default()
            .insert(user_id.clone(), snap);
        guard
            .user_guilds
            .entry(user_id)
            .or_default()
            .insert(guild_id.to_string());
    }

    pub fn get_member(&self, guild_id: &str, user_id: &str) -> Option<MemberSnapshot> {
        if guild_id.is_empty() || user_id.is_empty() {
            return None;
        }
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        guard
            .members
            .get(guild_id)
            .and_then(|gm| gm.get(user_id))
            .cloned()
    }

    pub fn pop_member(&self, guild_id: &str, user_id: &str) -> Option<MemberSnapshot> {
        if guild_id.is_empty() || user_id.is_empty() {
            return None;
        }
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let (snap, remove_guild) = {
            let gm = guard.members.get_mut(guild_id)?;
            let snap = gm.remove(user_id)?;
            (snap, gm.is_empty())
        };
        if remove_guild {
            guard.members.remove(guild_id);
        }
        let remove_user = if let Some(ug) = guard.user_guilds.get_mut(user_id) {
            ug.remove(guild_id);
            ug.is_empty()
        } else {
            false
        };
        if remove_user {
            guard.user_guilds.remove(user_id);
        }
        Some(snap)
    }

    pub fn guilds_for_user(&self, user_id: &str) -> Vec<String> {
        if user_id.is_empty() {
            return Vec::new();
        }
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        guard
            .user_guilds
            .get(user_id)
            .map(|set| set.iter().cloned().collect())
            .unwrap_or_default()
    }

    // --- Presence snapshots ---

    pub fn set_presence(&self, guild_id: &str, user_id: &str, snap: PresenceSnapshot) {
        if guild_id.is_empty() || user_id.is_empty() {
            return;
        }
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        guard
            .presences
            .entry(guild_id.to_string())
            .or_default()
            .insert(user_id.to_string(), snap);
    }

    pub fn get_presence(&self, guild_id: &str, user_id: &str) -> Option<PresenceSnapshot> {
        if guild_id.is_empty() || user_id.is_empty() {
            return None;
        }
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        guard
            .presences
            .get(guild_id)
            .and_then(|gp| gp.get(user_id))
            .cloned()
    }

    // --- Voice snapshots ---

    pub fn set_voice_state(&self, guild_id: &str, user_id: &str, snap: VoiceSnapshot) {
        if guild_id.is_empty() || user_id.is_empty() {
            return;
        }
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        guard
            .voice
            .entry(guild_id.to_string())
            .or_default()
            .insert(user_id.to_string(), snap);
    }

    pub fn get_voice_state(&self, guild_id: &str, user_id: &str) -> Option<VoiceSnapshot> {
        if guild_id.is_empty() || user_id.is_empty() {
            return None;
        }
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        guard
            .voice
            .get(guild_id)
            .and_then(|gv| gv.get(user_id))
            .cloned()
    }

    pub fn delete_voice_state(&self, guild_id: &str, user_id: &str) {
        if guild_id.is_empty() || user_id.is_empty() {
            return;
        }
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let remove_guild = if let Some(gv) = guard.voice.get_mut(guild_id) {
            gv.remove(user_id);
            gv.is_empty()
        } else {
            false
        };
        if remove_guild {
            guard.voice.remove(guild_id);
        }
    }

    // --- Guild snapshots ---

    pub fn set_guild(&self, guild_id: &str, snap: GuildSnapshot) {
        if guild_id.is_empty() {
            return;
        }
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        guard.guilds.insert(guild_id.to_string(), snap);
    }

    pub fn get_guild(&self, guild_id: &str) -> Option<GuildSnapshot> {
        if guild_id.is_empty() {
            return None;
        }
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        guard.guilds.get(guild_id).cloned()
    }

    // --- Channel snapshots ---

    pub fn set_channel(&self, snap: ChannelSnapshot) {
        if snap.id.is_empty() {
            return;
        }
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        guard.channels.insert(snap.id.clone(), snap);
    }

    pub fn get_channel(&self, channel_id: &str) -> Option<ChannelSnapshot> {
        if channel_id.is_empty() {
            return None;
        }
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        guard.channels.get(channel_id).cloned()
    }

    pub fn pop_channel(&self, channel_id: &str) -> Option<ChannelSnapshot> {
        if channel_id.is_empty() {
            return None;
        }
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        guard.channels.remove(channel_id)
    }

    // --- Role snapshots ---

    pub fn set_role(&self, guild_id: &str, snap: RoleSnapshot) {
        if guild_id.is_empty() || snap.id.is_empty() {
            return;
        }
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        guard
            .roles
            .entry(guild_id.to_string())
            .or_default()
            .insert(snap.id.clone(), snap);
    }

    pub fn get_role(&self, guild_id: &str, role_id: &str) -> Option<RoleSnapshot> {
        if guild_id.is_empty() || role_id.is_empty() {
            return None;
        }
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        guard
            .roles
            .get(guild_id)
            .and_then(|gr| gr.get(role_id))
            .cloned()
    }

    pub fn pop_role(&self, guild_id: &str, role_id: &str) -> Option<RoleSnapshot> {
        if guild_id.is_empty() || role_id.is_empty() {
            return None;
        }
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let (snap, remove_guild) = {
            let gr = guard.roles.get_mut(guild_id)?;
            let snap = gr.remove(role_id)?;
            (snap, gr.is_empty())
        };
        if remove_guild {
            guard.roles.remove(guild_id);
        }
        Some(snap)
    }

    // --- Emoji snapshots ---

    pub fn set_emojis(&self, guild_id: &str, emojis: HashMap<String, EmojiSnapshot>) {
        if guild_id.is_empty() {
            return;
        }
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        guard.emojis.insert(guild_id.to_string(), emojis);
    }

    pub fn get_emojis(&self, guild_id: &str) -> Option<HashMap<String, EmojiSnapshot>> {
        if guild_id.is_empty() {
            return None;
        }
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        guard.emojis.get(guild_id).cloned()
    }

    // --- Sticker snapshots ---

    pub fn set_stickers(&self, guild_id: &str, stickers: HashMap<String, StickerSnapshot>) {
        if guild_id.is_empty() {
            return;
        }
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        guard.stickers.insert(guild_id.to_string(), stickers);
    }

    pub fn get_stickers(&self, guild_id: &str) -> Option<HashMap<String, StickerSnapshot>> {
        if guild_id.is_empty() {
            return None;
        }
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        guard.stickers.get(guild_id).cloned()
    }

    // --- Stage instance snapshots ---

    pub fn set_stage(&self, snap: StageSnapshot) {
        if snap.id.is_empty() {
            return;
        }
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        guard.stages.insert(snap.id.clone(), snap);
    }

    pub fn get_stage(&self, stage_id: &str) -> Option<StageSnapshot> {
        if stage_id.is_empty() {
            return None;
        }
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        guard.stages.get(stage_id).cloned()
    }

    pub fn pop_stage(&self, stage_id: &str) -> Option<StageSnapshot> {
        if stage_id.is_empty() {
            return None;
        }
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        guard.stages.remove(stage_id)
    }

    // --- Scheduled event snapshots ---

    pub fn set_scheduled_event(&self, snap: ScheduledEventSnapshot) {
        if snap.id.is_empty() {
            return;
        }
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        guard.scheduled_events.insert(snap.id.clone(), snap);
    }

    pub fn get_scheduled_event(&self, event_id: &str) -> Option<ScheduledEventSnapshot> {
        if event_id.is_empty() {
            return None;
        }
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        guard.scheduled_events.get(event_id).cloned()
    }

    pub fn pop_scheduled_event(&self, event_id: &str) -> Option<ScheduledEventSnapshot> {
        if event_id.is_empty() {
            return None;
        }
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        guard.scheduled_events.remove(event_id)
    }

    // --- AutoMod rule snapshots ---

    pub fn set_auto_mod_rule(&self, snap: AutoModRuleSnapshot) {
        if snap.id.is_empty() {
            return;
        }
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        guard.auto_mod_rules.insert(snap.id.clone(), snap);
    }

    pub fn get_auto_mod_rule(&self, rule_id: &str) -> Option<AutoModRuleSnapshot> {
        if rule_id.is_empty() {
            return None;
        }
        let guard = self.inner.read().unwrap_or_else(|e| e.into_inner());
        guard.auto_mod_rules.get(rule_id).cloned()
    }

    pub fn pop_auto_mod_rule(&self, rule_id: &str) -> Option<AutoModRuleSnapshot> {
        if rule_id.is_empty() {
            return None;
        }
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        guard.auto_mod_rules.remove(rule_id)
    }

    // --- Bot moderation action dedup (configurable TTL) ---

    fn normalize_mod_action(action: &str) -> String {
        action.trim().to_ascii_lowercase()
    }

    pub fn mark_mod_action(&self, guild_id: &str, user_id: &str, action: &str) {
        if guild_id.is_empty() || user_id.is_empty() {
            return;
        }
        let norm = Self::normalize_mod_action(action);
        if norm.is_empty() {
            return;
        }
        let now = (self.clock)();
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        guard.mod_actions.retain(|_, exp| now < *exp);
        guard.mod_actions.insert(
            ModActionKey {
                guild_id: guild_id.to_string(),
                user_id: user_id.to_string(),
                action: norm,
            },
            now + self.mod_action_dedup_ttl,
        );
    }

    pub fn clear_mod_action(&self, guild_id: &str, user_id: &str, action: &str) {
        if guild_id.is_empty() || user_id.is_empty() {
            return;
        }
        let norm = Self::normalize_mod_action(action);
        if norm.is_empty() {
            return;
        }
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        guard.mod_actions.remove(&ModActionKey {
            guild_id: guild_id.to_string(),
            user_id: user_id.to_string(),
            action: norm,
        });
    }

    pub fn consume_mod_action(&self, guild_id: &str, user_id: &str, action: &str) -> bool {
        if guild_id.is_empty() || user_id.is_empty() {
            return false;
        }
        let norm = Self::normalize_mod_action(action);
        if norm.is_empty() {
            return false;
        }
        let now = (self.clock)();
        let key = ModActionKey {
            guild_id: guild_id.to_string(),
            user_id: user_id.to_string(),
            action: norm,
        };
        let mut guard = self.inner.write().unwrap_or_else(|e| e.into_inner());
        guard.mod_actions.retain(|_, exp| now < *exp);
        match guard.mod_actions.remove(&key) {
            Some(exp) => now < exp,
            None => false,
        }
    }
}
