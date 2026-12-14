package store

// RoutingMode controls whether event logs go to one shared channel or per-category channels.
type RoutingMode string

const (
	RoutingModeSingle      RoutingMode = "single"
	RoutingModePerCategory RoutingMode = "per_category"
)

// LogCategory represents a top-level configurable logging category.
type LogCategory string

const (
	LogCatModeration LogCategory = "moderation"
	LogCatMessages   LogCategory = "messages"
	LogCatMember     LogCategory = "member"
	LogCatPresence   LogCategory = "presence"
	LogCatTyping     LogCategory = "typing"
	LogCatVoice      LogCategory = "voice"
	LogCatServer     LogCategory = "server"
)

// LogEventType represents an individual loggable event within a LogCategory.
type LogEventType string

const (
	// Moderation events
	LogEventModBan       LogEventType = "mod_ban"
	LogEventModUnban     LogEventType = "mod_unban"
	LogEventModKick      LogEventType = "mod_kick"
	LogEventModTimeout   LogEventType = "mod_timeout"
	LogEventModUntimeout LogEventType = "mod_untimeout"
	LogEventModWarn      LogEventType = "mod_warn"

	// Message events
	LogEventMessageEdit       LogEventType = "message_edit"
	LogEventMessageDelete     LogEventType = "message_delete"
	LogEventMessageBulkDelete LogEventType = "message_bulk_delete"

	// Member & Profile events
	LogEventMemberJoin      LogEventType = "member_join"
	LogEventMemberLeave     LogEventType = "member_leave"
	LogEventMemberNickname  LogEventType = "member_nickname"
	LogEventMemberAvatar    LogEventType = "member_avatar"
	LogEventMemberUsername  LogEventType = "member_username"
	LogEventMemberServerTag LogEventType = "member_server_tag"
	LogEventMemberRoles     LogEventType = "member_roles"

	// Presence & Activity events
	LogEventPresenceGame   LogEventType = "presence_game"
	LogEventPresenceMusic  LogEventType = "presence_music"
	LogEventPresenceStatus LogEventType = "presence_status"

	// Typing events
	LogEventTypingStart LogEventType = "typing_start"

	// Voice events
	LogEventVoiceJoin   LogEventType = "voice_join"
	LogEventVoiceLeave  LogEventType = "voice_leave"
	LogEventVoiceMove   LogEventType = "voice_move"
	LogEventVoiceMute   LogEventType = "voice_mute"
	LogEventVoiceDeafen LogEventType = "voice_deafen"

	// Server, Channel, Role, Invite & Emoji events
	LogEventServerUpdate  LogEventType = "server_update"
	LogEventChannelCreate LogEventType = "channel_create"
	LogEventChannelUpdate LogEventType = "channel_update"
	LogEventChannelDelete LogEventType = "channel_delete"
	LogEventRoleCreate    LogEventType = "role_create"
	LogEventRoleUpdate    LogEventType = "role_update"
	LogEventRoleDelete    LogEventType = "role_delete"
	LogEventInviteCreate  LogEventType = "invite_create"
	LogEventInviteDelete  LogEventType = "invite_delete"
	LogEventEmojiUpdate   LogEventType = "emoji_update"
)

type categorySpec struct {
	label          string
	defaultEnabled bool
	events         []LogEventType
}

type eventSpec struct {
	category LogCategory
	label    string
}

var categoryOrder = []LogCategory{
	LogCatModeration,
	LogCatMessages,
	LogCatMember,
	LogCatPresence,
	LogCatTyping,
	LogCatVoice,
	LogCatServer,
}

var categoryRegistry = map[LogCategory]categorySpec{
	LogCatModeration: {
		label:          "Moderation",
		defaultEnabled: true,
		events: []LogEventType{
			LogEventModBan,
			LogEventModUnban,
			LogEventModKick,
			LogEventModTimeout,
			LogEventModUntimeout,
			LogEventModWarn,
		},
	},
	LogCatMessages: {
		label:          "Messages",
		defaultEnabled: false,
		events: []LogEventType{
			LogEventMessageEdit,
			LogEventMessageDelete,
			LogEventMessageBulkDelete,
		},
	},
	LogCatMember: {
		label:          "Member & Profile",
		defaultEnabled: false,
		events: []LogEventType{
			LogEventMemberJoin,
			LogEventMemberLeave,
			LogEventMemberNickname,
			LogEventMemberAvatar,
			LogEventMemberUsername,
			LogEventMemberServerTag,
			LogEventMemberRoles,
		},
	},
	LogCatPresence: {
		label:          "Presence & Activity",
		defaultEnabled: false,
		events: []LogEventType{
			LogEventPresenceGame,
			LogEventPresenceMusic,
			LogEventPresenceStatus,
		},
	},
	LogCatTyping: {
		label:          "Typing",
		defaultEnabled: false,
		events: []LogEventType{
			LogEventTypingStart,
		},
	},
	LogCatVoice: {
		label:          "Voice",
		defaultEnabled: false,
		events: []LogEventType{
			LogEventVoiceJoin,
			LogEventVoiceLeave,
			LogEventVoiceMove,
			LogEventVoiceMute,
			LogEventVoiceDeafen,
		},
	},
	LogCatServer: {
		label:          "Server, Roles, Channels, Invites & Emojis",
		defaultEnabled: false,
		events: []LogEventType{
			LogEventServerUpdate,
			LogEventChannelCreate,
			LogEventChannelUpdate,
			LogEventChannelDelete,
			LogEventRoleCreate,
			LogEventRoleUpdate,
			LogEventRoleDelete,
			LogEventInviteCreate,
			LogEventInviteDelete,
			LogEventEmojiUpdate,
		},
	},
}

var eventRegistry = map[LogEventType]eventSpec{
	LogEventModBan:       {category: LogCatModeration, label: "Ban"},
	LogEventModUnban:     {category: LogCatModeration, label: "Unban"},
	LogEventModKick:      {category: LogCatModeration, label: "Kick"},
	LogEventModTimeout:   {category: LogCatModeration, label: "Timeout"},
	LogEventModUntimeout: {category: LogCatModeration, label: "Untimeout"},
	LogEventModWarn:      {category: LogCatModeration, label: "Warn"},

	LogEventMessageEdit:       {category: LogCatMessages, label: "Message Edit"},
	LogEventMessageDelete:     {category: LogCatMessages, label: "Message Delete"},
	LogEventMessageBulkDelete: {category: LogCatMessages, label: "Message Bulk Delete"},

	LogEventMemberJoin:      {category: LogCatMember, label: "Member Join"},
	LogEventMemberLeave:     {category: LogCatMember, label: "Member Leave"},
	LogEventMemberNickname:  {category: LogCatMember, label: "Nickname Change"},
	LogEventMemberAvatar:    {category: LogCatMember, label: "Avatar Change"},
	LogEventMemberUsername:  {category: LogCatMember, label: "Username / Display Name Change"},
	LogEventMemberServerTag: {category: LogCatMember, label: "Server / Clan Tag Change"},
	LogEventMemberRoles:     {category: LogCatMember, label: "Role Changes"},

	LogEventPresenceGame:   {category: LogCatPresence, label: "Game / Activity"},
	LogEventPresenceMusic:  {category: LogCatPresence, label: "Music / Listening"},
	LogEventPresenceStatus: {category: LogCatPresence, label: "Status Update"},

	LogEventTypingStart: {category: LogCatTyping, label: "Typing Start"},

	LogEventVoiceJoin:   {category: LogCatVoice, label: "Voice Join"},
	LogEventVoiceLeave:  {category: LogCatVoice, label: "Voice Leave"},
	LogEventVoiceMove:   {category: LogCatVoice, label: "Voice Move"},
	LogEventVoiceMute:   {category: LogCatVoice, label: "Voice Mute"},
	LogEventVoiceDeafen: {category: LogCatVoice, label: "Voice Deafen"},

	LogEventServerUpdate:  {category: LogCatServer, label: "Server Update"},
	LogEventChannelCreate: {category: LogCatServer, label: "Channel Create"},
	LogEventChannelUpdate: {category: LogCatServer, label: "Channel Update"},
	LogEventChannelDelete: {category: LogCatServer, label: "Channel Delete"},
	LogEventRoleCreate:    {category: LogCatServer, label: "Role Create"},
	LogEventRoleUpdate:    {category: LogCatServer, label: "Role Update"},
	LogEventRoleDelete:    {category: LogCatServer, label: "Role Delete"},
	LogEventInviteCreate:  {category: LogCatServer, label: "Invite Create"},
	LogEventInviteDelete:  {category: LogCatServer, label: "Invite Delete"},
	LogEventEmojiUpdate:   {category: LogCatServer, label: "Emoji Update"},
}

// AllCategories returns all canonical log categories in display order.
func AllCategories() []LogCategory {
	out := make([]LogCategory, len(categoryOrder))
	copy(out, categoryOrder)
	return out
}

// EventsForCategory returns the canonical event types belonging to cat.
func EventsForCategory(cat LogCategory) []LogEventType {
	spec, ok := categoryRegistry[cat]
	if !ok {
		return nil
	}
	out := make([]LogEventType, len(spec.events))
	copy(out, spec.events)
	return out
}

// CategoryForEvent returns the owning LogCategory for ev and whether ev is known.
func CategoryForEvent(ev LogEventType) (LogCategory, bool) {
	spec, ok := eventRegistry[ev]
	if !ok {
		return "", false
	}
	return spec.category, true
}

// IsValidCategory reports whether cat is a recognized LogCategory.
func IsValidCategory(cat LogCategory) bool {
	_, ok := categoryRegistry[cat]
	return ok
}

// IsValidEventType reports whether ev is a recognized LogEventType.
func IsValidEventType(ev LogEventType) bool {
	_, ok := eventRegistry[ev]
	return ok
}

// DefaultCategoryEnabled returns true only for LogCatModeration and false for all other categories.
func DefaultCategoryEnabled(cat LogCategory) bool {
	spec, ok := categoryRegistry[cat]
	if !ok {
		return false
	}
	return spec.defaultEnabled
}

// CategoryLabel returns the human-readable display label for cat.
func CategoryLabel(cat LogCategory) string {
	if spec, ok := categoryRegistry[cat]; ok {
		return spec.label
	}
	return string(cat)
}

// EventLabel returns the human-readable display label for ev.
func EventLabel(ev LogEventType) string {
	if spec, ok := eventRegistry[ev]; ok {
		return spec.label
	}
	return string(ev)
}
