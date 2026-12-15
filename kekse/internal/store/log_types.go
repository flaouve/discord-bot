package store

// RoutingMode controls whether event logs go to one shared channel, per-category channels,
// or per-event channels.
type RoutingMode string

const (
	RoutingModeSingle      RoutingMode = "single"
	RoutingModePerCategory RoutingMode = "per_category"
	RoutingModePerEvent    RoutingMode = "per_event"
)

// IsValidRoutingMode reports whether mode is a recognized RoutingMode.
func IsValidRoutingMode(mode RoutingMode) bool {
	switch mode {
	case RoutingModeSingle, RoutingModePerCategory, RoutingModePerEvent:
		return true
	default:
		return false
	}
}

// LogCategory represents a top-level configurable logging category.
type LogCategory string

const (
	LogCatModeration   LogCategory = "moderation"
	LogCatMessages     LogCategory = "messages"
	LogCatReactions    LogCategory = "reactions"
	LogCatThreads      LogCategory = "threads"
	LogCatMember       LogCategory = "member"
	LogCatPresence     LogCategory = "presence"
	LogCatTyping       LogCategory = "typing"
	LogCatVoice        LogCategory = "voice"
	LogCatServer       LogCategory = "server"
	LogCatEvents       LogCategory = "events"
	LogCatAutoMod      LogCategory = "automod"
	LogCatIntegrations LogCategory = "integrations"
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
	LogEventMessageCreate         LogEventType = "message_create"
	LogEventMessageEdit           LogEventType = "message_edit"
	LogEventMessageDelete         LogEventType = "message_delete"
	LogEventMessageBulkDelete     LogEventType = "message_bulk_delete"
	LogEventChannelPinsUpdate     LogEventType = "channel_pins_update"
	LogEventMessagePollVoteAdd    LogEventType = "message_poll_vote_add"
	LogEventMessagePollVoteRemove LogEventType = "message_poll_vote_remove"

	// Reaction events
	LogEventMessageReactionAdd         LogEventType = "message_reaction_add"
	LogEventMessageReactionRemove      LogEventType = "message_reaction_remove"
	LogEventMessageReactionRemoveAll   LogEventType = "message_reaction_remove_all"
	LogEventMessageReactionRemoveEmoji LogEventType = "message_reaction_remove_emoji"

	// Thread events
	LogEventThreadCreate        LogEventType = "thread_create"
	LogEventThreadUpdate        LogEventType = "thread_update"
	LogEventThreadDelete        LogEventType = "thread_delete"
	LogEventThreadMembersUpdate LogEventType = "thread_members_update"
	LogEventThreadMemberUpdate  LogEventType = "thread_member_update"

	// Member & Profile events
	LogEventMemberJoin      LogEventType = "member_join"
	LogEventMemberLeave     LogEventType = "member_leave"
	LogEventMemberNickname  LogEventType = "member_nickname"
	LogEventMemberAvatar    LogEventType = "member_avatar"
	LogEventMemberUsername  LogEventType = "member_username"
	LogEventMemberServerTag LogEventType = "member_server_tag"
	LogEventMemberRoles     LogEventType = "member_roles"
	LogEventMemberBoost     LogEventType = "member_boost"
	LogEventMemberTimeout   LogEventType = "member_timeout"
	LogEventMemberPending   LogEventType = "member_pending"

	// Presence & Activity events
	LogEventPresenceGame         LogEventType = "presence_game"
	LogEventPresenceMusic        LogEventType = "presence_music"
	LogEventPresenceStatus       LogEventType = "presence_status"
	LogEventPresenceCustomStatus LogEventType = "presence_custom_status"
	LogEventPresenceClientStatus LogEventType = "presence_client_status"

	// Typing events
	LogEventTypingStart LogEventType = "typing_start"

	// Voice & Stage events
	LogEventVoiceJoin     LogEventType = "voice_join"
	LogEventVoiceLeave    LogEventType = "voice_leave"
	LogEventVoiceMove     LogEventType = "voice_move"
	LogEventVoiceMute     LogEventType = "voice_mute"
	LogEventVoiceDeafen   LogEventType = "voice_deafen"
	LogEventVoiceStream   LogEventType = "voice_stream"
	LogEventVoiceVideo    LogEventType = "voice_video"
	LogEventVoiceSuppress LogEventType = "voice_suppress"
	LogEventStageCreate   LogEventType = "stage_create"
	LogEventStageUpdate   LogEventType = "stage_update"
	LogEventStageDelete   LogEventType = "stage_delete"

	// Server & Expressions events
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
	LogEventStickerUpdate LogEventType = "sticker_update"

	// Scheduled Events
	LogEventScheduledEventCreate     LogEventType = "scheduled_event_create"
	LogEventScheduledEventUpdate     LogEventType = "scheduled_event_update"
	LogEventScheduledEventDelete     LogEventType = "scheduled_event_delete"
	LogEventScheduledEventUserAdd    LogEventType = "scheduled_event_user_add"
	LogEventScheduledEventUserRemove LogEventType = "scheduled_event_user_remove"

	// AutoMod events
	LogEventAutoModRuleCreate LogEventType = "automod_rule_create"
	LogEventAutoModRuleUpdate LogEventType = "automod_rule_update"
	LogEventAutoModRuleDelete LogEventType = "automod_rule_delete"
	LogEventAutoModAction     LogEventType = "automod_action"

	// Webhooks & Integrations events
	LogEventWebhookUpdate            LogEventType = "webhook_update"
	LogEventGuildIntegrationsUpdate  LogEventType = "guild_integrations_update"
	LogEventIntegrationCreate        LogEventType = "integration_create"
	LogEventIntegrationUpdate        LogEventType = "integration_update"
	LogEventIntegrationDelete        LogEventType = "integration_delete"
	LogEventAuditLogEntry            LogEventType = "audit_log_entry"
	LogEventCommandPermissionsUpdate LogEventType = "command_permissions_update"
	LogEventInteractionCommand       LogEventType = "interaction_command"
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
	LogCatReactions,
	LogCatThreads,
	LogCatMember,
	LogCatPresence,
	LogCatTyping,
	LogCatVoice,
	LogCatServer,
	LogCatEvents,
	LogCatAutoMod,
	LogCatIntegrations,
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
			LogEventMessageCreate,
			LogEventMessageEdit,
			LogEventMessageDelete,
			LogEventMessageBulkDelete,
			LogEventChannelPinsUpdate,
			LogEventMessagePollVoteAdd,
			LogEventMessagePollVoteRemove,
		},
	},
	LogCatReactions: {
		label:          "Reactions",
		defaultEnabled: false,
		events: []LogEventType{
			LogEventMessageReactionAdd,
			LogEventMessageReactionRemove,
			LogEventMessageReactionRemoveAll,
			LogEventMessageReactionRemoveEmoji,
		},
	},
	LogCatThreads: {
		label:          "Threads",
		defaultEnabled: false,
		events: []LogEventType{
			LogEventThreadCreate,
			LogEventThreadUpdate,
			LogEventThreadDelete,
			LogEventThreadMembersUpdate,
			LogEventThreadMemberUpdate,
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
			LogEventMemberBoost,
			LogEventMemberTimeout,
			LogEventMemberPending,
		},
	},
	LogCatPresence: {
		label:          "Presence & Activity",
		defaultEnabled: false,
		events: []LogEventType{
			LogEventPresenceGame,
			LogEventPresenceMusic,
			LogEventPresenceStatus,
			LogEventPresenceCustomStatus,
			LogEventPresenceClientStatus,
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
		label:          "Voice & Stage",
		defaultEnabled: false,
		events: []LogEventType{
			LogEventVoiceJoin,
			LogEventVoiceLeave,
			LogEventVoiceMove,
			LogEventVoiceMute,
			LogEventVoiceDeafen,
			LogEventVoiceStream,
			LogEventVoiceVideo,
			LogEventVoiceSuppress,
			LogEventStageCreate,
			LogEventStageUpdate,
			LogEventStageDelete,
		},
	},
	LogCatServer: {
		label:          "Server & Expressions",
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
			LogEventStickerUpdate,
		},
	},
	LogCatEvents: {
		label:          "Scheduled Events",
		defaultEnabled: false,
		events: []LogEventType{
			LogEventScheduledEventCreate,
			LogEventScheduledEventUpdate,
			LogEventScheduledEventDelete,
			LogEventScheduledEventUserAdd,
			LogEventScheduledEventUserRemove,
		},
	},
	LogCatAutoMod: {
		label:          "AutoMod",
		defaultEnabled: false,
		events: []LogEventType{
			LogEventAutoModRuleCreate,
			LogEventAutoModRuleUpdate,
			LogEventAutoModRuleDelete,
			LogEventAutoModAction,
		},
	},
	LogCatIntegrations: {
		label:          "Webhooks & Integrations",
		defaultEnabled: false,
		events: []LogEventType{
			LogEventWebhookUpdate,
			LogEventGuildIntegrationsUpdate,
			LogEventIntegrationCreate,
			LogEventIntegrationUpdate,
			LogEventIntegrationDelete,
			LogEventAuditLogEntry,
			LogEventCommandPermissionsUpdate,
			LogEventInteractionCommand,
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

	LogEventMessageCreate:         {category: LogCatMessages, label: "Message Send"},
	LogEventMessageEdit:           {category: LogCatMessages, label: "Message Edit"},
	LogEventMessageDelete:         {category: LogCatMessages, label: "Message Delete"},
	LogEventMessageBulkDelete:     {category: LogCatMessages, label: "Message Bulk Delete"},
	LogEventChannelPinsUpdate:     {category: LogCatMessages, label: "Channel Pins Update"},
	LogEventMessagePollVoteAdd:    {category: LogCatMessages, label: "Poll Vote Add"},
	LogEventMessagePollVoteRemove: {category: LogCatMessages, label: "Poll Vote Remove"},

	LogEventMessageReactionAdd:         {category: LogCatReactions, label: "Reaction Add"},
	LogEventMessageReactionRemove:      {category: LogCatReactions, label: "Reaction Remove"},
	LogEventMessageReactionRemoveAll:   {category: LogCatReactions, label: "Reactions Clear All"},
	LogEventMessageReactionRemoveEmoji: {category: LogCatReactions, label: "Reaction Emoji Clear"},

	LogEventThreadCreate:        {category: LogCatThreads, label: "Thread Create"},
	LogEventThreadUpdate:        {category: LogCatThreads, label: "Thread Update"},
	LogEventThreadDelete:        {category: LogCatThreads, label: "Thread Delete"},
	LogEventThreadMembersUpdate: {category: LogCatThreads, label: "Thread Members Update"},
	LogEventThreadMemberUpdate:  {category: LogCatThreads, label: "Thread Member Update"},

	LogEventMemberJoin:      {category: LogCatMember, label: "Member Join"},
	LogEventMemberLeave:     {category: LogCatMember, label: "Member Leave"},
	LogEventMemberNickname:  {category: LogCatMember, label: "Nickname Change"},
	LogEventMemberAvatar:    {category: LogCatMember, label: "Avatar Change"},
	LogEventMemberUsername:  {category: LogCatMember, label: "Username / Display Name Change"},
	LogEventMemberServerTag: {category: LogCatMember, label: "Server / Clan Tag Change"},
	LogEventMemberRoles:     {category: LogCatMember, label: "Role Changes"},
	LogEventMemberBoost:     {category: LogCatMember, label: "Server Boost Change"},
	LogEventMemberTimeout:   {category: LogCatMember, label: "Member Timeout Change"},
	LogEventMemberPending:   {category: LogCatMember, label: "Membership Screening"},

	LogEventPresenceGame:         {category: LogCatPresence, label: "Game / Activity"},
	LogEventPresenceMusic:        {category: LogCatPresence, label: "Music / Listening"},
	LogEventPresenceStatus:       {category: LogCatPresence, label: "Status Update"},
	LogEventPresenceCustomStatus: {category: LogCatPresence, label: "Custom Status"},
	LogEventPresenceClientStatus: {category: LogCatPresence, label: "Client Platform Status"},

	LogEventTypingStart: {category: LogCatTyping, label: "Typing Start"},

	LogEventVoiceJoin:     {category: LogCatVoice, label: "Voice Join"},
	LogEventVoiceLeave:    {category: LogCatVoice, label: "Voice Leave"},
	LogEventVoiceMove:     {category: LogCatVoice, label: "Voice Move"},
	LogEventVoiceMute:     {category: LogCatVoice, label: "Voice Mute"},
	LogEventVoiceDeafen:   {category: LogCatVoice, label: "Voice Deafen"},
	LogEventVoiceStream:   {category: LogCatVoice, label: "Voice Stream (Go Live)"},
	LogEventVoiceVideo:    {category: LogCatVoice, label: "Voice Video (Camera)"},
	LogEventVoiceSuppress: {category: LogCatVoice, label: "Stage Speaker Suppress"},
	LogEventStageCreate:   {category: LogCatVoice, label: "Stage Start"},
	LogEventStageUpdate:   {category: LogCatVoice, label: "Stage Update"},
	LogEventStageDelete:   {category: LogCatVoice, label: "Stage End"},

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
	LogEventStickerUpdate: {category: LogCatServer, label: "Sticker Update"},

	LogEventScheduledEventCreate:     {category: LogCatEvents, label: "Scheduled Event Create"},
	LogEventScheduledEventUpdate:     {category: LogCatEvents, label: "Scheduled Event Update"},
	LogEventScheduledEventDelete:     {category: LogCatEvents, label: "Scheduled Event Delete"},
	LogEventScheduledEventUserAdd:    {category: LogCatEvents, label: "Scheduled Event RSVP Add"},
	LogEventScheduledEventUserRemove: {category: LogCatEvents, label: "Scheduled Event RSVP Remove"},

	LogEventAutoModRuleCreate: {category: LogCatAutoMod, label: "AutoMod Rule Create"},
	LogEventAutoModRuleUpdate: {category: LogCatAutoMod, label: "AutoMod Rule Update"},
	LogEventAutoModRuleDelete: {category: LogCatAutoMod, label: "AutoMod Rule Delete"},
	LogEventAutoModAction:     {category: LogCatAutoMod, label: "AutoMod Action Triggered"},

	LogEventWebhookUpdate:            {category: LogCatIntegrations, label: "Webhook Update"},
	LogEventGuildIntegrationsUpdate:  {category: LogCatIntegrations, label: "Integrations Sync"},
	LogEventIntegrationCreate:        {category: LogCatIntegrations, label: "Integration Create"},
	LogEventIntegrationUpdate:        {category: LogCatIntegrations, label: "Integration Update"},
	LogEventIntegrationDelete:        {category: LogCatIntegrations, label: "Integration Delete"},
	LogEventAuditLogEntry:            {category: LogCatIntegrations, label: "Audit Log Entry"},
	LogEventCommandPermissionsUpdate: {category: LogCatIntegrations, label: "Command Permissions Update"},
	LogEventInteractionCommand:       {category: LogCatIntegrations, label: "Slash Command Used"},
}

// AllCategories returns all canonical log categories in display order.
func AllCategories() []LogCategory {
	out := make([]LogCategory, len(categoryOrder))
	copy(out, categoryOrder)
	return out
}

// AllEvents returns all canonical log event types in deterministic category and event order.
func AllEvents() []LogEventType {
	out := make([]LogEventType, 0, len(eventRegistry))
	for _, cat := range categoryOrder {
		out = append(out, categoryRegistry[cat].events...)
	}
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
