use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RoutingMode {
    #[default]
    Single,
    PerCategory,
    PerEvent,
}

impl RoutingMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Single => "single",
            Self::PerCategory => "per_category",
            Self::PerEvent => "per_event",
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s {
            "single" => Some(Self::Single),
            "per_category" => Some(Self::PerCategory),
            "per_event" => Some(Self::PerEvent),
            _ => None,
        }
    }
}

impl fmt::Display for RoutingMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

pub fn is_valid_routing_mode(mode: &str) -> bool {
    RoutingMode::from_str_opt(mode).is_some()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LogCategory {
    Moderation,
    Messages,
    Reactions,
    Threads,
    Member,
    Presence,
    Typing,
    Voice,
    Server,
    Events,
    AutoMod,
    Integrations,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LogEventType {
    // Moderation (6)
    ModBan,
    ModUnban,
    ModKick,
    ModTimeout,
    ModUntimeout,
    ModWarn,

    // Messages (7)
    MessageCreate,
    MessageEdit,
    MessageDelete,
    MessageBulkDelete,
    ChannelPinsUpdate,
    MessagePollVoteAdd,
    MessagePollVoteRemove,

    // Reactions (4)
    MessageReactionAdd,
    MessageReactionRemove,
    MessageReactionRemoveAll,
    MessageReactionRemoveEmoji,

    // Threads (5)
    ThreadCreate,
    ThreadUpdate,
    ThreadDelete,
    ThreadMembersUpdate,
    ThreadMemberUpdate,

    // Member & Profile (10)
    MemberJoin,
    MemberLeave,
    MemberNickname,
    MemberAvatar,
    MemberUsername,
    MemberServerTag,
    MemberRoles,
    MemberBoost,
    MemberTimeout,
    MemberPending,

    // Presence & Activity (5)
    PresenceGame,
    PresenceMusic,
    PresenceStatus,
    PresenceCustomStatus,
    PresenceClientStatus,

    // Typing (1)
    TypingStart,

    // Voice & Stage (11)
    VoiceJoin,
    VoiceLeave,
    VoiceMove,
    VoiceMute,
    VoiceDeafen,
    VoiceStream,
    VoiceVideo,
    VoiceSuppress,
    StageCreate,
    StageUpdate,
    StageDelete,

    // Server & Expressions (11)
    ServerUpdate,
    ChannelCreate,
    ChannelUpdate,
    ChannelDelete,
    RoleCreate,
    RoleUpdate,
    RoleDelete,
    InviteCreate,
    InviteDelete,
    EmojiUpdate,
    StickerUpdate,

    // Scheduled Events (5)
    ScheduledEventCreate,
    ScheduledEventUpdate,
    ScheduledEventDelete,
    ScheduledEventUserAdd,
    ScheduledEventUserRemove,

    // AutoMod (4)
    AutoModRuleCreate,
    AutoModRuleUpdate,
    AutoModRuleDelete,
    AutoModAction,

    // Webhooks & Integrations (8)
    WebhookUpdate,
    GuildIntegrationsUpdate,
    IntegrationCreate,
    IntegrationUpdate,
    IntegrationDelete,
    AuditLogEntry,
    CommandPermissionsUpdate,
    InteractionCommand,
}

const ALL_CATEGORIES: [LogCategory; 12] = [
    LogCategory::Moderation,
    LogCategory::Messages,
    LogCategory::Reactions,
    LogCategory::Threads,
    LogCategory::Member,
    LogCategory::Presence,
    LogCategory::Typing,
    LogCategory::Voice,
    LogCategory::Server,
    LogCategory::Events,
    LogCategory::AutoMod,
    LogCategory::Integrations,
];

const MODERATION_EVENTS: &[LogEventType] = &[
    LogEventType::ModBan,
    LogEventType::ModUnban,
    LogEventType::ModKick,
    LogEventType::ModTimeout,
    LogEventType::ModUntimeout,
    LogEventType::ModWarn,
];

const MESSAGES_EVENTS: &[LogEventType] = &[
    LogEventType::MessageCreate,
    LogEventType::MessageEdit,
    LogEventType::MessageDelete,
    LogEventType::MessageBulkDelete,
    LogEventType::ChannelPinsUpdate,
    LogEventType::MessagePollVoteAdd,
    LogEventType::MessagePollVoteRemove,
];

const REACTIONS_EVENTS: &[LogEventType] = &[
    LogEventType::MessageReactionAdd,
    LogEventType::MessageReactionRemove,
    LogEventType::MessageReactionRemoveAll,
    LogEventType::MessageReactionRemoveEmoji,
];

const THREADS_EVENTS: &[LogEventType] = &[
    LogEventType::ThreadCreate,
    LogEventType::ThreadUpdate,
    LogEventType::ThreadDelete,
    LogEventType::ThreadMembersUpdate,
    LogEventType::ThreadMemberUpdate,
];

const MEMBER_EVENTS: &[LogEventType] = &[
    LogEventType::MemberJoin,
    LogEventType::MemberLeave,
    LogEventType::MemberNickname,
    LogEventType::MemberAvatar,
    LogEventType::MemberUsername,
    LogEventType::MemberServerTag,
    LogEventType::MemberRoles,
    LogEventType::MemberBoost,
    LogEventType::MemberTimeout,
    LogEventType::MemberPending,
];

const PRESENCE_EVENTS: &[LogEventType] = &[
    LogEventType::PresenceGame,
    LogEventType::PresenceMusic,
    LogEventType::PresenceStatus,
    LogEventType::PresenceCustomStatus,
    LogEventType::PresenceClientStatus,
];

const TYPING_EVENTS: &[LogEventType] = &[LogEventType::TypingStart];

const VOICE_EVENTS: &[LogEventType] = &[
    LogEventType::VoiceJoin,
    LogEventType::VoiceLeave,
    LogEventType::VoiceMove,
    LogEventType::VoiceMute,
    LogEventType::VoiceDeafen,
    LogEventType::VoiceStream,
    LogEventType::VoiceVideo,
    LogEventType::VoiceSuppress,
    LogEventType::StageCreate,
    LogEventType::StageUpdate,
    LogEventType::StageDelete,
];

const SERVER_EVENTS: &[LogEventType] = &[
    LogEventType::ServerUpdate,
    LogEventType::ChannelCreate,
    LogEventType::ChannelUpdate,
    LogEventType::ChannelDelete,
    LogEventType::RoleCreate,
    LogEventType::RoleUpdate,
    LogEventType::RoleDelete,
    LogEventType::InviteCreate,
    LogEventType::InviteDelete,
    LogEventType::EmojiUpdate,
    LogEventType::StickerUpdate,
];

const SCHEDULED_EVENTS: &[LogEventType] = &[
    LogEventType::ScheduledEventCreate,
    LogEventType::ScheduledEventUpdate,
    LogEventType::ScheduledEventDelete,
    LogEventType::ScheduledEventUserAdd,
    LogEventType::ScheduledEventUserRemove,
];

const AUTOMOD_EVENTS: &[LogEventType] = &[
    LogEventType::AutoModRuleCreate,
    LogEventType::AutoModRuleUpdate,
    LogEventType::AutoModRuleDelete,
    LogEventType::AutoModAction,
];

const INTEGRATIONS_EVENTS: &[LogEventType] = &[
    LogEventType::WebhookUpdate,
    LogEventType::GuildIntegrationsUpdate,
    LogEventType::IntegrationCreate,
    LogEventType::IntegrationUpdate,
    LogEventType::IntegrationDelete,
    LogEventType::AuditLogEntry,
    LogEventType::CommandPermissionsUpdate,
    LogEventType::InteractionCommand,
];

const ALL_EVENTS: [LogEventType; 77] = [
    LogEventType::ModBan,
    LogEventType::ModUnban,
    LogEventType::ModKick,
    LogEventType::ModTimeout,
    LogEventType::ModUntimeout,
    LogEventType::ModWarn,
    LogEventType::MessageCreate,
    LogEventType::MessageEdit,
    LogEventType::MessageDelete,
    LogEventType::MessageBulkDelete,
    LogEventType::ChannelPinsUpdate,
    LogEventType::MessagePollVoteAdd,
    LogEventType::MessagePollVoteRemove,
    LogEventType::MessageReactionAdd,
    LogEventType::MessageReactionRemove,
    LogEventType::MessageReactionRemoveAll,
    LogEventType::MessageReactionRemoveEmoji,
    LogEventType::ThreadCreate,
    LogEventType::ThreadUpdate,
    LogEventType::ThreadDelete,
    LogEventType::ThreadMembersUpdate,
    LogEventType::ThreadMemberUpdate,
    LogEventType::MemberJoin,
    LogEventType::MemberLeave,
    LogEventType::MemberNickname,
    LogEventType::MemberAvatar,
    LogEventType::MemberUsername,
    LogEventType::MemberServerTag,
    LogEventType::MemberRoles,
    LogEventType::MemberBoost,
    LogEventType::MemberTimeout,
    LogEventType::MemberPending,
    LogEventType::PresenceGame,
    LogEventType::PresenceMusic,
    LogEventType::PresenceStatus,
    LogEventType::PresenceCustomStatus,
    LogEventType::PresenceClientStatus,
    LogEventType::TypingStart,
    LogEventType::VoiceJoin,
    LogEventType::VoiceLeave,
    LogEventType::VoiceMove,
    LogEventType::VoiceMute,
    LogEventType::VoiceDeafen,
    LogEventType::VoiceStream,
    LogEventType::VoiceVideo,
    LogEventType::VoiceSuppress,
    LogEventType::StageCreate,
    LogEventType::StageUpdate,
    LogEventType::StageDelete,
    LogEventType::ServerUpdate,
    LogEventType::ChannelCreate,
    LogEventType::ChannelUpdate,
    LogEventType::ChannelDelete,
    LogEventType::RoleCreate,
    LogEventType::RoleUpdate,
    LogEventType::RoleDelete,
    LogEventType::InviteCreate,
    LogEventType::InviteDelete,
    LogEventType::EmojiUpdate,
    LogEventType::StickerUpdate,
    LogEventType::ScheduledEventCreate,
    LogEventType::ScheduledEventUpdate,
    LogEventType::ScheduledEventDelete,
    LogEventType::ScheduledEventUserAdd,
    LogEventType::ScheduledEventUserRemove,
    LogEventType::AutoModRuleCreate,
    LogEventType::AutoModRuleUpdate,
    LogEventType::AutoModRuleDelete,
    LogEventType::AutoModAction,
    LogEventType::WebhookUpdate,
    LogEventType::GuildIntegrationsUpdate,
    LogEventType::IntegrationCreate,
    LogEventType::IntegrationUpdate,
    LogEventType::IntegrationDelete,
    LogEventType::AuditLogEntry,
    LogEventType::CommandPermissionsUpdate,
    LogEventType::InteractionCommand,
];

impl LogCategory {
    pub const fn all() -> &'static [LogCategory] {
        &ALL_CATEGORIES
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Moderation => "moderation",
            Self::Messages => "messages",
            Self::Reactions => "reactions",
            Self::Threads => "threads",
            Self::Member => "member",
            Self::Presence => "presence",
            Self::Typing => "typing",
            Self::Voice => "voice",
            Self::Server => "server",
            Self::Events => "events",
            Self::AutoMod => "automod",
            Self::Integrations => "integrations",
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s {
            "moderation" => Some(Self::Moderation),
            "messages" => Some(Self::Messages),
            "reactions" => Some(Self::Reactions),
            "threads" => Some(Self::Threads),
            "member" => Some(Self::Member),
            "presence" => Some(Self::Presence),
            "typing" => Some(Self::Typing),
            "voice" => Some(Self::Voice),
            "server" => Some(Self::Server),
            "events" => Some(Self::Events),
            "automod" => Some(Self::AutoMod),
            "integrations" => Some(Self::Integrations),
            _ => None,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Moderation => "Moderation",
            Self::Messages => "Messages",
            Self::Reactions => "Reactions",
            Self::Threads => "Threads",
            Self::Member => "Member & Profile",
            Self::Presence => "Presence & Activity",
            Self::Typing => "Typing",
            Self::Voice => "Voice & Stage",
            Self::Server => "Server & Expressions",
            Self::Events => "Scheduled Events",
            Self::AutoMod => "AutoMod",
            Self::Integrations => "Webhooks & Integrations",
        }
    }

    pub const fn default_enabled(self) -> bool {
        matches!(self, Self::Moderation)
    }

    pub const fn events(self) -> &'static [LogEventType] {
        match self {
            Self::Moderation => MODERATION_EVENTS,
            Self::Messages => MESSAGES_EVENTS,
            Self::Reactions => REACTIONS_EVENTS,
            Self::Threads => THREADS_EVENTS,
            Self::Member => MEMBER_EVENTS,
            Self::Presence => PRESENCE_EVENTS,
            Self::Typing => TYPING_EVENTS,
            Self::Voice => VOICE_EVENTS,
            Self::Server => SERVER_EVENTS,
            Self::Events => SCHEDULED_EVENTS,
            Self::AutoMod => AUTOMOD_EVENTS,
            Self::Integrations => INTEGRATIONS_EVENTS,
        }
    }
}

impl fmt::Display for LogCategory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl LogEventType {
    pub const fn all() -> &'static [LogEventType] {
        &ALL_EVENTS
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ModBan => "mod_ban",
            Self::ModUnban => "mod_unban",
            Self::ModKick => "mod_kick",
            Self::ModTimeout => "mod_timeout",
            Self::ModUntimeout => "mod_untimeout",
            Self::ModWarn => "mod_warn",
            Self::MessageCreate => "message_create",
            Self::MessageEdit => "message_edit",
            Self::MessageDelete => "message_delete",
            Self::MessageBulkDelete => "message_bulk_delete",
            Self::ChannelPinsUpdate => "channel_pins_update",
            Self::MessagePollVoteAdd => "message_poll_vote_add",
            Self::MessagePollVoteRemove => "message_poll_vote_remove",
            Self::MessageReactionAdd => "message_reaction_add",
            Self::MessageReactionRemove => "message_reaction_remove",
            Self::MessageReactionRemoveAll => "message_reaction_remove_all",
            Self::MessageReactionRemoveEmoji => "message_reaction_remove_emoji",
            Self::ThreadCreate => "thread_create",
            Self::ThreadUpdate => "thread_update",
            Self::ThreadDelete => "thread_delete",
            Self::ThreadMembersUpdate => "thread_members_update",
            Self::ThreadMemberUpdate => "thread_member_update",
            Self::MemberJoin => "member_join",
            Self::MemberLeave => "member_leave",
            Self::MemberNickname => "member_nickname",
            Self::MemberAvatar => "member_avatar",
            Self::MemberUsername => "member_username",
            Self::MemberServerTag => "member_server_tag",
            Self::MemberRoles => "member_roles",
            Self::MemberBoost => "member_boost",
            Self::MemberTimeout => "member_timeout",
            Self::MemberPending => "member_pending",
            Self::PresenceGame => "presence_game",
            Self::PresenceMusic => "presence_music",
            Self::PresenceStatus => "presence_status",
            Self::PresenceCustomStatus => "presence_custom_status",
            Self::PresenceClientStatus => "presence_client_status",
            Self::TypingStart => "typing_start",
            Self::VoiceJoin => "voice_join",
            Self::VoiceLeave => "voice_leave",
            Self::VoiceMove => "voice_move",
            Self::VoiceMute => "voice_mute",
            Self::VoiceDeafen => "voice_deafen",
            Self::VoiceStream => "voice_stream",
            Self::VoiceVideo => "voice_video",
            Self::VoiceSuppress => "voice_suppress",
            Self::StageCreate => "stage_create",
            Self::StageUpdate => "stage_update",
            Self::StageDelete => "stage_delete",
            Self::ServerUpdate => "server_update",
            Self::ChannelCreate => "channel_create",
            Self::ChannelUpdate => "channel_update",
            Self::ChannelDelete => "channel_delete",
            Self::RoleCreate => "role_create",
            Self::RoleUpdate => "role_update",
            Self::RoleDelete => "role_delete",
            Self::InviteCreate => "invite_create",
            Self::InviteDelete => "invite_delete",
            Self::EmojiUpdate => "emoji_update",
            Self::StickerUpdate => "sticker_update",
            Self::ScheduledEventCreate => "scheduled_event_create",
            Self::ScheduledEventUpdate => "scheduled_event_update",
            Self::ScheduledEventDelete => "scheduled_event_delete",
            Self::ScheduledEventUserAdd => "scheduled_event_user_add",
            Self::ScheduledEventUserRemove => "scheduled_event_user_remove",
            Self::AutoModRuleCreate => "automod_rule_create",
            Self::AutoModRuleUpdate => "automod_rule_update",
            Self::AutoModRuleDelete => "automod_rule_delete",
            Self::AutoModAction => "automod_action",
            Self::WebhookUpdate => "webhook_update",
            Self::GuildIntegrationsUpdate => "guild_integrations_update",
            Self::IntegrationCreate => "integration_create",
            Self::IntegrationUpdate => "integration_update",
            Self::IntegrationDelete => "integration_delete",
            Self::AuditLogEntry => "audit_log_entry",
            Self::CommandPermissionsUpdate => "command_permissions_update",
            Self::InteractionCommand => "interaction_command",
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s {
            "mod_ban" => Some(Self::ModBan),
            "mod_unban" => Some(Self::ModUnban),
            "mod_kick" => Some(Self::ModKick),
            "mod_timeout" => Some(Self::ModTimeout),
            "mod_untimeout" => Some(Self::ModUntimeout),
            "mod_warn" => Some(Self::ModWarn),
            "message_create" => Some(Self::MessageCreate),
            "message_edit" => Some(Self::MessageEdit),
            "message_delete" => Some(Self::MessageDelete),
            "message_bulk_delete" => Some(Self::MessageBulkDelete),
            "channel_pins_update" => Some(Self::ChannelPinsUpdate),
            "message_poll_vote_add" => Some(Self::MessagePollVoteAdd),
            "message_poll_vote_remove" => Some(Self::MessagePollVoteRemove),
            "message_reaction_add" => Some(Self::MessageReactionAdd),
            "message_reaction_remove" => Some(Self::MessageReactionRemove),
            "message_reaction_remove_all" => Some(Self::MessageReactionRemoveAll),
            "message_reaction_remove_emoji" => Some(Self::MessageReactionRemoveEmoji),
            "thread_create" => Some(Self::ThreadCreate),
            "thread_update" => Some(Self::ThreadUpdate),
            "thread_delete" => Some(Self::ThreadDelete),
            "thread_members_update" => Some(Self::ThreadMembersUpdate),
            "thread_member_update" => Some(Self::ThreadMemberUpdate),
            "member_join" => Some(Self::MemberJoin),
            "member_leave" => Some(Self::MemberLeave),
            "member_nickname" => Some(Self::MemberNickname),
            "member_avatar" => Some(Self::MemberAvatar),
            "member_username" => Some(Self::MemberUsername),
            "member_server_tag" => Some(Self::MemberServerTag),
            "member_roles" => Some(Self::MemberRoles),
            "member_boost" => Some(Self::MemberBoost),
            "member_timeout" => Some(Self::MemberTimeout),
            "member_pending" => Some(Self::MemberPending),
            "presence_game" => Some(Self::PresenceGame),
            "presence_music" => Some(Self::PresenceMusic),
            "presence_status" => Some(Self::PresenceStatus),
            "presence_custom_status" => Some(Self::PresenceCustomStatus),
            "presence_client_status" => Some(Self::PresenceClientStatus),
            "typing_start" => Some(Self::TypingStart),
            "voice_join" => Some(Self::VoiceJoin),
            "voice_leave" => Some(Self::VoiceLeave),
            "voice_move" => Some(Self::VoiceMove),
            "voice_mute" => Some(Self::VoiceMute),
            "voice_deafen" => Some(Self::VoiceDeafen),
            "voice_stream" => Some(Self::VoiceStream),
            "voice_video" => Some(Self::VoiceVideo),
            "voice_suppress" => Some(Self::VoiceSuppress),
            "stage_create" => Some(Self::StageCreate),
            "stage_update" => Some(Self::StageUpdate),
            "stage_delete" => Some(Self::StageDelete),
            "server_update" => Some(Self::ServerUpdate),
            "channel_create" => Some(Self::ChannelCreate),
            "channel_update" => Some(Self::ChannelUpdate),
            "channel_delete" => Some(Self::ChannelDelete),
            "role_create" => Some(Self::RoleCreate),
            "role_update" => Some(Self::RoleUpdate),
            "role_delete" => Some(Self::RoleDelete),
            "invite_create" => Some(Self::InviteCreate),
            "invite_delete" => Some(Self::InviteDelete),
            "emoji_update" => Some(Self::EmojiUpdate),
            "sticker_update" => Some(Self::StickerUpdate),
            "scheduled_event_create" => Some(Self::ScheduledEventCreate),
            "scheduled_event_update" => Some(Self::ScheduledEventUpdate),
            "scheduled_event_delete" => Some(Self::ScheduledEventDelete),
            "scheduled_event_user_add" => Some(Self::ScheduledEventUserAdd),
            "scheduled_event_user_remove" => Some(Self::ScheduledEventUserRemove),
            "automod_rule_create" => Some(Self::AutoModRuleCreate),
            "automod_rule_update" => Some(Self::AutoModRuleUpdate),
            "automod_rule_delete" => Some(Self::AutoModRuleDelete),
            "automod_action" => Some(Self::AutoModAction),
            "webhook_update" => Some(Self::WebhookUpdate),
            "guild_integrations_update" => Some(Self::GuildIntegrationsUpdate),
            "integration_create" => Some(Self::IntegrationCreate),
            "integration_update" => Some(Self::IntegrationUpdate),
            "integration_delete" => Some(Self::IntegrationDelete),
            "audit_log_entry" => Some(Self::AuditLogEntry),
            "command_permissions_update" => Some(Self::CommandPermissionsUpdate),
            "interaction_command" => Some(Self::InteractionCommand),
            _ => None,
        }
    }

    pub const fn category(self) -> LogCategory {
        match self {
            Self::ModBan
            | Self::ModUnban
            | Self::ModKick
            | Self::ModTimeout
            | Self::ModUntimeout
            | Self::ModWarn => LogCategory::Moderation,

            Self::MessageCreate
            | Self::MessageEdit
            | Self::MessageDelete
            | Self::MessageBulkDelete
            | Self::ChannelPinsUpdate
            | Self::MessagePollVoteAdd
            | Self::MessagePollVoteRemove => LogCategory::Messages,

            Self::MessageReactionAdd
            | Self::MessageReactionRemove
            | Self::MessageReactionRemoveAll
            | Self::MessageReactionRemoveEmoji => LogCategory::Reactions,

            Self::ThreadCreate
            | Self::ThreadUpdate
            | Self::ThreadDelete
            | Self::ThreadMembersUpdate
            | Self::ThreadMemberUpdate => LogCategory::Threads,

            Self::MemberJoin
            | Self::MemberLeave
            | Self::MemberNickname
            | Self::MemberAvatar
            | Self::MemberUsername
            | Self::MemberServerTag
            | Self::MemberRoles
            | Self::MemberBoost
            | Self::MemberTimeout
            | Self::MemberPending => LogCategory::Member,

            Self::PresenceGame
            | Self::PresenceMusic
            | Self::PresenceStatus
            | Self::PresenceCustomStatus
            | Self::PresenceClientStatus => LogCategory::Presence,

            Self::TypingStart => LogCategory::Typing,

            Self::VoiceJoin
            | Self::VoiceLeave
            | Self::VoiceMove
            | Self::VoiceMute
            | Self::VoiceDeafen
            | Self::VoiceStream
            | Self::VoiceVideo
            | Self::VoiceSuppress
            | Self::StageCreate
            | Self::StageUpdate
            | Self::StageDelete => LogCategory::Voice,

            Self::ServerUpdate
            | Self::ChannelCreate
            | Self::ChannelUpdate
            | Self::ChannelDelete
            | Self::RoleCreate
            | Self::RoleUpdate
            | Self::RoleDelete
            | Self::InviteCreate
            | Self::InviteDelete
            | Self::EmojiUpdate
            | Self::StickerUpdate => LogCategory::Server,

            Self::ScheduledEventCreate
            | Self::ScheduledEventUpdate
            | Self::ScheduledEventDelete
            | Self::ScheduledEventUserAdd
            | Self::ScheduledEventUserRemove => LogCategory::Events,

            Self::AutoModRuleCreate
            | Self::AutoModRuleUpdate
            | Self::AutoModRuleDelete
            | Self::AutoModAction => LogCategory::AutoMod,

            Self::WebhookUpdate
            | Self::GuildIntegrationsUpdate
            | Self::IntegrationCreate
            | Self::IntegrationUpdate
            | Self::IntegrationDelete
            | Self::AuditLogEntry
            | Self::CommandPermissionsUpdate
            | Self::InteractionCommand => LogCategory::Integrations,
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::ModBan => "Ban",
            Self::ModUnban => "Unban",
            Self::ModKick => "Kick",
            Self::ModTimeout => "Timeout",
            Self::ModUntimeout => "Untimeout",
            Self::ModWarn => "Warn",
            Self::MessageCreate => "Message Send",
            Self::MessageEdit => "Message Edit",
            Self::MessageDelete => "Message Delete",
            Self::MessageBulkDelete => "Message Bulk Delete",
            Self::ChannelPinsUpdate => "Channel Pins Update",
            Self::MessagePollVoteAdd => "Poll Vote Add",
            Self::MessagePollVoteRemove => "Poll Vote Remove",
            Self::MessageReactionAdd => "Reaction Add",
            Self::MessageReactionRemove => "Reaction Remove",
            Self::MessageReactionRemoveAll => "Reactions Clear All",
            Self::MessageReactionRemoveEmoji => "Reaction Emoji Clear",
            Self::ThreadCreate => "Thread Create",
            Self::ThreadUpdate => "Thread Update",
            Self::ThreadDelete => "Thread Delete",
            Self::ThreadMembersUpdate => "Thread Members Update",
            Self::ThreadMemberUpdate => "Thread Member Update",
            Self::MemberJoin => "Member Join",
            Self::MemberLeave => "Member Leave",
            Self::MemberNickname => "Nickname Change",
            Self::MemberAvatar => "Avatar Change",
            Self::MemberUsername => "Username / Display Name Change",
            Self::MemberServerTag => "Server / Clan Tag Change",
            Self::MemberRoles => "Role Changes",
            Self::MemberBoost => "Server Boost Change",
            Self::MemberTimeout => "Member Timeout Change",
            Self::MemberPending => "Membership Screening",
            Self::PresenceGame => "Game / Activity",
            Self::PresenceMusic => "Music / Listening",
            Self::PresenceStatus => "Status Update",
            Self::PresenceCustomStatus => "Custom Status",
            Self::PresenceClientStatus => "Client Platform Status",
            Self::TypingStart => "Typing Start",
            Self::VoiceJoin => "Voice Join",
            Self::VoiceLeave => "Voice Leave",
            Self::VoiceMove => "Voice Move",
            Self::VoiceMute => "Voice Mute",
            Self::VoiceDeafen => "Voice Deafen",
            Self::VoiceStream => "Voice Stream (Go Live)",
            Self::VoiceVideo => "Voice Video (Camera)",
            Self::VoiceSuppress => "Stage Speaker Suppress",
            Self::StageCreate => "Stage Start",
            Self::StageUpdate => "Stage Update",
            Self::StageDelete => "Stage End",
            Self::ServerUpdate => "Server Update",
            Self::ChannelCreate => "Channel Create",
            Self::ChannelUpdate => "Channel Update",
            Self::ChannelDelete => "Channel Delete",
            Self::RoleCreate => "Role Create",
            Self::RoleUpdate => "Role Update",
            Self::RoleDelete => "Role Delete",
            Self::InviteCreate => "Invite Create",
            Self::InviteDelete => "Invite Delete",
            Self::EmojiUpdate => "Emoji Update",
            Self::StickerUpdate => "Sticker Update",
            Self::ScheduledEventCreate => "Scheduled Event Create",
            Self::ScheduledEventUpdate => "Scheduled Event Update",
            Self::ScheduledEventDelete => "Scheduled Event Delete",
            Self::ScheduledEventUserAdd => "Scheduled Event RSVP Add",
            Self::ScheduledEventUserRemove => "Scheduled Event RSVP Remove",
            Self::AutoModRuleCreate => "AutoMod Rule Create",
            Self::AutoModRuleUpdate => "AutoMod Rule Update",
            Self::AutoModRuleDelete => "AutoMod Rule Delete",
            Self::AutoModAction => "AutoMod Action Triggered",
            Self::WebhookUpdate => "Webhook Update",
            Self::GuildIntegrationsUpdate => "Integrations Sync",
            Self::IntegrationCreate => "Integration Create",
            Self::IntegrationUpdate => "Integration Update",
            Self::IntegrationDelete => "Integration Delete",
            Self::AuditLogEntry => "Audit Log Entry",
            Self::CommandPermissionsUpdate => "Command Permissions Update",
            Self::InteractionCommand => "Slash Command Used",
        }
    }
}

impl fmt::Display for LogEventType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

pub fn all_categories() -> &'static [LogCategory] {
    LogCategory::all()
}

pub fn all_events() -> &'static [LogEventType] {
    LogEventType::all()
}

pub fn events_for_category(cat: LogCategory) -> &'static [LogEventType] {
    cat.events()
}

pub fn category_for_event(ev: LogEventType) -> LogCategory {
    ev.category()
}

pub fn is_valid_category(cat: &str) -> bool {
    LogCategory::from_str_opt(cat).is_some()
}

pub fn is_valid_event_type(ev: &str) -> bool {
    LogEventType::from_str_opt(ev).is_some()
}

pub fn default_category_enabled(cat: LogCategory) -> bool {
    cat.default_enabled()
}

pub fn category_label(cat: LogCategory) -> &'static str {
    cat.label()
}

pub fn event_label(ev: LogEventType) -> &'static str {
    ev.label()
}
