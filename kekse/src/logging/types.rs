use std::collections::HashMap;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::store::LogEventType;

/// Represents a Discord user's primary guild / clan tag metadata
/// extracted from raw gateway JSON ("primary_guild" or legacy "clan") or Serenity's `PrimaryGuild`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServerTag {
    #[serde(default)]
    pub identity_guild_id: String,
    #[serde(default)]
    pub identity_enabled: bool,
    #[serde(default)]
    pub tag: String,
    #[serde(default)]
    pub badge: String,
}

impl ServerTag {
    /// Reports whether the ServerTag has no active tag.
    pub fn is_zero(&self) -> bool {
        !self.identity_enabled || self.tag.trim().is_empty()
    }

    /// Returns a human-readable representation of the server tag.
    pub fn display(&self) -> String {
        if self.is_zero() {
            return "(none)".to_string();
        }
        if !self.identity_guild_id.is_empty() {
            return format!("{} (guild: {})", self.tag, self.identity_guild_id);
        }
        self.tag.clone()
    }
}

/// Records which user profile fields were explicitly present in a partial PRESENCE_UPDATE payload's user object.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PresenceProfilePatch {
    pub has_username: bool,
    pub has_global_name: bool,
    pub has_avatar: bool,
    pub has_server_tag: bool,
    pub server_tag: ServerTag,
}

/// A single key-value entry in a rendered log event.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogField {
    pub name: String,
    pub value: String,
    pub inline: bool,
}

/// The structured representation of an auditable event prior to formatting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogEntry {
    pub guild_id: String,
    pub event_type: LogEventType,
    pub title: String,
    pub description: String,
    pub fields: Vec<LogField>,
    pub thumbnail_url: String,
    pub timestamp: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogEmoji {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub animated: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReactionRemoveEmojiEvent {
    #[serde(default)]
    pub channel_id: String,
    #[serde(default)]
    pub message_id: String,
    #[serde(default)]
    pub guild_id: String,
    #[serde(default)]
    pub emoji: LogEmoji,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StageInstanceEvent {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub guild_id: String,
    #[serde(default)]
    pub channel_id: String,
    #[serde(default)]
    pub topic: String,
    #[serde(default)]
    pub privacy_level: u8,
    #[serde(default)]
    pub discoverable_disabled: bool,
    #[serde(default)]
    pub guild_scheduled_event_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum LogStagePrivacyLevel {
    Public = 1,
    #[default]
    GuildOnly = 2,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogUser {
    pub id: String,
    pub username: String,
    pub discriminator: String,
    pub global_name: String,
    pub avatar: String,
}

impl LogUser {
    pub fn display_tag(&self) -> String {
        if !self.username.is_empty() && !self.discriminator.is_empty() && self.discriminator != "0"
        {
            format!("{}#{}", self.username, self.discriminator)
        } else {
            self.username.clone()
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogMember {
    pub guild_id: String,
    pub user: LogUser,
    pub nick: String,
    pub avatar: String,
    pub roles: Vec<String>,
    pub premium_since: Option<DateTime<Utc>>,
    pub communication_disabled_until: Option<DateTime<Utc>>,
    pub pending: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuildMemberAddEvent {
    pub member: LogMember,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuildMemberRemoveEvent {
    pub guild_id: String,
    pub user: LogUser,
    pub roles: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuildMemberUpdateEvent {
    pub member: LogMember,
    pub before_update: Option<LogMember>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UserUpdateEvent {
    pub user: LogUser,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum LogActivityType {
    #[default]
    Game = 0,
    Streaming = 1,
    Listening = 2,
    Watching = 3,
    Custom = 4,
    Competing = 5,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogActivity {
    pub kind: LogActivityType,
    pub name: String,
    pub details: String,
    pub state: String,
    pub large_text: String,
    pub emoji: LogEmoji,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogClientStatus {
    pub desktop: String,
    pub mobile: String,
    pub web: String,
}

impl LogClientStatus {
    pub fn is_empty(&self) -> bool {
        self.desktop.is_empty() && self.mobile.is_empty() && self.web.is_empty()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogPresence {
    pub user: LogUser,
    pub status: String,
    pub client_status: LogClientStatus,
    pub activities: Vec<LogActivity>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PresenceUpdateEvent {
    pub guild_id: String,
    pub presence: LogPresence,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TypingStartEvent {
    pub guild_id: String,
    pub channel_id: String,
    pub user_id: String,
    pub timestamp: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VoiceStateSnapshotInput {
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
pub struct VoiceStateUpdateEvent {
    pub guild_id: String,
    pub user_id: String,
    pub channel_id: String,
    pub mute: bool,
    pub self_mute: bool,
    pub deaf: bool,
    pub self_deaf: bool,
    pub self_stream: bool,
    pub self_video: bool,
    pub suppress: bool,
    pub before_update: Option<VoiceStateSnapshotInput>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuildBanEvent {
    pub guild_id: String,
    pub user: LogUser,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogAttachment {
    pub url: String,
    pub proxy_url: String,
    pub filename: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogMessage {
    pub id: String,
    pub guild_id: String,
    pub channel_id: String,
    pub author: Option<LogUser>,
    pub content: String,
    pub attachments: Vec<LogAttachment>,
    pub edited_timestamp: Option<DateTime<Utc>>,
    pub pinned: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessageCreateEvent {
    pub message: LogMessage,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessageUpdateEvent {
    pub message: LogMessage,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessageDeleteEvent {
    pub id: String,
    pub guild_id: String,
    pub channel_id: String,
    pub before_delete: Option<LogMessage>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessageDeleteBulkEvent {
    pub guild_id: String,
    pub channel_id: String,
    pub messages: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessageReactionAddEvent {
    pub guild_id: String,
    pub channel_id: String,
    pub message_id: String,
    pub user_id: String,
    pub emoji: LogEmoji,
    pub member_user: Option<LogUser>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessageReactionRemoveEvent {
    pub guild_id: String,
    pub channel_id: String,
    pub message_id: String,
    pub user_id: String,
    pub emoji: LogEmoji,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessageReactionRemoveAllEvent {
    pub guild_id: String,
    pub channel_id: String,
    pub message_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessagePollVoteEvent {
    pub guild_id: String,
    pub channel_id: String,
    pub message_id: String,
    pub user_id: String,
    pub answer_id: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChannelPinsUpdateEvent {
    pub guild_id: String,
    pub channel_id: String,
    pub last_pin_timestamp: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogOverwrite {
    pub id: String,
    pub kind: u8,
    pub allow: u64,
    pub deny: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChannelEvent {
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
    pub permission_overwrites: Vec<LogOverwrite>,
    pub archived: bool,
    pub locked: bool,
    pub auto_archive_duration: i32,
    pub invitable: bool,
    pub applied_tags: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChannelUpdateEvent {
    pub channel: ChannelEvent,
    pub before_update: Option<ChannelEvent>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThreadUpdateEvent {
    pub channel: ChannelEvent,
    pub before_update: Option<ChannelEvent>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThreadListSyncEvent {
    pub guild_id: String,
    pub threads: Vec<ChannelEvent>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThreadMembersUpdateEvent {
    pub id: String,
    pub guild_id: String,
    pub member_count: i32,
    pub added_members: Vec<String>,
    pub removed_members: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThreadMemberUpdateEvent {
    pub id: String,
    pub guild_id: String,
    pub user_id: String,
    pub flags: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogRole {
    pub id: String,
    pub name: String,
    pub color: u32,
    pub hoist: bool,
    pub mentionable: bool,
    pub permissions: u64,
    pub position: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuildRoleEvent {
    pub guild_id: String,
    pub role: LogRole,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuildRoleDeleteEvent {
    pub guild_id: String,
    pub role_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InviteCreateEvent {
    pub guild_id: String,
    pub channel_id: String,
    pub code: String,
    pub inviter: Option<LogUser>,
    pub max_uses: i32,
    pub max_age: i32,
    pub temporary: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InviteDeleteEvent {
    pub guild_id: String,
    pub channel_id: String,
    pub code: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuildEmojisUpdateEvent {
    pub guild_id: String,
    pub emojis: Vec<LogEmoji>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogSticker {
    pub id: String,
    pub name: String,
    pub description: String,
    pub tags: String,
    pub format_type: u8,
    pub available: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuildStickersUpdateEvent {
    pub guild_id: String,
    pub stickers: Vec<LogSticker>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LogScheduledEventStatus {
    #[default]
    Scheduled,
    Active,
    Completed,
    Canceled,
    Unknown(u8),
}

impl LogScheduledEventStatus {
    pub fn label(self) -> String {
        match self {
            Self::Scheduled => "Scheduled".to_string(),
            Self::Active => "Active".to_string(),
            Self::Completed => "Completed".to_string(),
            Self::Canceled => "Canceled".to_string(),
            Self::Unknown(v) => format!("Status({v})"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LogScheduledEventEntityType {
    StageInstance,
    #[default]
    Voice,
    External,
    Unknown(u8),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuildScheduledEvent {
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
pub struct GuildScheduledEventUserEvent {
    pub guild_id: String,
    pub guild_scheduled_event_id: String,
    pub user_id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LogAutoModTriggerType {
    #[default]
    Keyword,
    HarmfulLink,
    Spam,
    KeywordPreset,
    MentionSpam,
    Unknown(u8),
}

impl LogAutoModTriggerType {
    pub fn label(self) -> String {
        match self {
            Self::Keyword => "Keyword".to_string(),
            Self::HarmfulLink => "Harmful Link".to_string(),
            Self::Spam => "Spam".to_string(),
            Self::KeywordPreset => "Keyword Preset".to_string(),
            Self::MentionSpam => "Mention Spam".to_string(),
            Self::Unknown(v) => format!("Trigger({v})"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LogAutoModActionType {
    #[default]
    BlockMessage,
    SendAlertMessage,
    Timeout,
    Unknown(u8),
}

impl LogAutoModActionType {
    pub fn label(self) -> String {
        match self {
            Self::BlockMessage => "Block Message".to_string(),
            Self::SendAlertMessage => "Send Alert".to_string(),
            Self::Timeout => "Timeout".to_string(),
            Self::Unknown(v) => format!("Action({v})"),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutoModRuleEvent {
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

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutoModActionExecutionEvent {
    pub guild_id: String,
    pub rule_id: String,
    pub user_id: String,
    pub channel_id: String,
    pub matched_keyword: String,
    pub content: String,
    pub action_type: LogAutoModActionType,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WebhooksUpdateEvent {
    pub guild_id: String,
    pub channel_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuildIntegrationsUpdateEvent {
    pub guild_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IntegrationEvent {
    pub guild_id: String,
    pub id: String,
    pub name: String,
    pub kind: String,
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IntegrationDeleteEvent {
    pub guild_id: String,
    pub id: String,
    pub application_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuildAuditLogEntryEvent {
    pub guild_id: String,
    pub id: String,
    pub user_id: String,
    pub target_id: String,
    pub action_type: Option<u8>,
    pub reason: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandPermissionsUpdateEvent {
    pub guild_id: String,
    pub id: String,
    pub application_id: String,
    pub permission_count: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LogGuild {
    pub id: String,
    pub unavailable: bool,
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
    pub roles: Vec<LogRole>,
    pub channels: Vec<ChannelEvent>,
    pub threads: Vec<ChannelEvent>,
    pub emojis: Vec<LogEmoji>,
    pub stickers: Vec<LogSticker>,
    pub stage_instances: Vec<StageInstanceEvent>,
    pub voice_states: Vec<VoiceStateUpdateEvent>,
    pub members: Vec<LogMember>,
    pub presences: Vec<LogPresence>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuildCreateEvent {
    pub guild: LogGuild,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuildUpdateEvent {
    pub guild: LogGuild,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuildMembersChunkEvent {
    pub guild_id: String,
    pub members: Vec<LogMember>,
    pub presences: Vec<LogPresence>,
}

// --- JSON Shape Extractors ---

#[derive(Deserialize)]
struct RawServerTag {
    #[serde(default)]
    identity_guild_id: Option<String>,
    #[serde(default)]
    identity_enabled: Option<bool>,
    #[serde(default)]
    tag: Option<String>,
    #[serde(default)]
    badge: Option<String>,
}

fn normalize_server_tag(mut t: ServerTag) -> ServerTag {
    t.tag = t.tag.trim().to_string();
    if !t.identity_enabled || t.tag.is_empty() {
        return ServerTag::default();
    }
    t
}

fn parse_server_tag_from_value(user_val: &Value) -> Option<ServerTag> {
    let obj = user_val.as_object()?;
    for key in ["primary_guild", "clan"] {
        let Some(raw_val) = obj.get(key) else {
            continue;
        };
        if raw_val.is_null() {
            return Some(ServerTag::default());
        }
        let Ok(raw_tag) = serde_json::from_value::<RawServerTag>(raw_val.clone()) else {
            return None;
        };
        let tag = ServerTag {
            identity_guild_id: raw_tag.identity_guild_id.unwrap_or_default(),
            identity_enabled: raw_tag.identity_enabled.unwrap_or(false),
            tag: raw_tag.tag.unwrap_or_default(),
            badge: raw_tag.badge.unwrap_or_default(),
        };
        return Some(normalize_server_tag(tag));
    }
    None
}

/// Inspects a raw JSON user object for "primary_guild" (preferred) or legacy "clan".
/// Returns `Some(normalized)` if either key was present (even if null or disabled).
pub fn parse_server_tag_from_user_json(user_raw: &str) -> Option<ServerTag> {
    let trimmed = user_raw.trim();
    if trimmed.is_empty() || trimmed == "null" {
        return None;
    }
    let val: Value = serde_json::from_str(trimmed).ok()?;
    parse_server_tag_from_value(&val)
}

/// Shape 1: Extracts ServerTag from a USER_UPDATE raw gateway payload (root `d` is user object).
pub fn extract_user_update_server_tag(raw_data: &str) -> Option<ServerTag> {
    parse_server_tag_from_user_json(raw_data)
}

/// Shape 2: Extracts ServerTag from a GUILD_MEMBER_ADD or GUILD_MEMBER_UPDATE raw gateway payload (`d.user`).
pub fn extract_member_event_server_tag(raw_data: &str) -> Option<ServerTag> {
    let trimmed = raw_data.trim();
    if trimmed.is_empty() || trimmed == "null" {
        return None;
    }
    let val: Value = serde_json::from_str(trimmed).ok()?;
    let user_val = val.get("user")?;
    if user_val.is_null() {
        return None;
    }
    parse_server_tag_from_value(user_val)
}

/// Shape 2 (partial): Extracts field-presence flags and ServerTag from a PRESENCE_UPDATE raw gateway payload (`d.user`).
pub fn extract_presence_profile_patch(raw_data: &str) -> Option<PresenceProfilePatch> {
    let trimmed = raw_data.trim();
    if trimmed.is_empty() || trimmed == "null" {
        return None;
    }
    let val: Value = serde_json::from_str(trimmed).ok()?;
    let user_val = val.get("user")?;
    if user_val.is_null() {
        return None;
    }
    let user_obj = user_val.as_object()?;
    let mut patch = PresenceProfilePatch {
        has_username: user_obj.contains_key("username"),
        has_global_name: user_obj.contains_key("global_name"),
        has_avatar: user_obj.contains_key("avatar"),
        ..Default::default()
    };
    if let Some(tag) = parse_server_tag_from_value(user_val) {
        patch.has_server_tag = true;
        patch.server_tag = tag;
    }
    Some(patch)
}

/// Shape 3: Extracts userID -> ServerTag from a GUILD_CREATE raw gateway payload (`d.members[].user`, `d.presences[].user`).
pub fn extract_guild_create_server_tags(raw_data: &str) -> HashMap<String, ServerTag> {
    extract_members_and_presences_tags(raw_data)
}

/// Shape 3: Extracts userID -> ServerTag from a GUILD_MEMBERS_CHUNK raw gateway payload (`d.members[].user`, `d.presences[].user`).
pub fn extract_guild_members_chunk_server_tags(raw_data: &str) -> HashMap<String, ServerTag> {
    extract_members_and_presences_tags(raw_data)
}

fn extract_members_and_presences_tags(raw_data: &str) -> HashMap<String, ServerTag> {
    let mut tags = HashMap::new();
    let trimmed = raw_data.trim();
    if trimmed.is_empty() || trimmed == "null" {
        return tags;
    }
    let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
        return tags;
    };

    let mut extract_one = |user_val: &Value| {
        if user_val.is_null() {
            return;
        }
        let Some(uid) = user_val.get("id").and_then(|v| v.as_str()) else {
            return;
        };
        if uid.is_empty() {
            return;
        }
        if let Some(tag) = parse_server_tag_from_value(user_val) {
            tags.insert(uid.to_string(), tag);
        }
    };

    if let Some(members) = val.get("members").and_then(|m| m.as_array()) {
        for m in members {
            if let Some(u) = m.get("user") {
                extract_one(u);
            }
        }
    }
    if let Some(presences) = val.get("presences").and_then(|p| p.as_array()) {
        for p in presences {
            if let Some(u) = p.get("user") {
                extract_one(u);
            }
        }
    }

    tags
}

/// Decodes a raw MESSAGE_REACTION_REMOVE_EMOJI gateway payload.
pub fn extract_reaction_remove_emoji(raw_data: &str) -> Option<ReactionRemoveEmojiEvent> {
    let trimmed = raw_data.trim();
    if trimmed.is_empty() || trimmed == "null" {
        return None;
    }
    let ev: ReactionRemoveEmojiEvent = serde_json::from_str(trimmed).ok()?;
    if ev.channel_id.is_empty()
        || ev.message_id.is_empty()
        || (ev.emoji.id.is_empty() && ev.emoji.name.is_empty())
    {
        return None;
    }
    Some(ev)
}

/// Decodes a raw STAGE_INSTANCE_* gateway payload.
pub fn extract_stage_instance_json(raw_data: &str) -> Option<StageInstanceEvent> {
    let trimmed = raw_data.trim();
    if trimmed.is_empty() || trimmed == "null" {
        return None;
    }
    let ev: StageInstanceEvent = serde_json::from_str(trimmed).ok()?;
    if ev.id.is_empty() {
        return None;
    }
    Some(ev)
}
