package logging

import (
	"encoding/json"
	"strings"
	"time"

	"kekse-bot/internal/store"
	"github.com/bwmarrin/discordgo"
)

// ServerTag represents a Discord user's primary guild / clan tag metadata
// extracted from raw gateway JSON ("primary_guild" or legacy "clan").
type ServerTag struct {
	IdentityGuildID string `json:"identity_guild_id"`
	IdentityEnabled bool   `json:"identity_enabled"`
	Tag             string `json:"tag"`
	Badge           string `json:"badge"`
}

// IsZero reports whether the ServerTag has no active tag.
func (t ServerTag) IsZero() bool {
	return !t.IdentityEnabled || strings.TrimSpace(t.Tag) == ""
}

// Display returns a human-readable representation of the server tag.
func (t ServerTag) Display() string {
	if t.IsZero() {
		return "(none)"
	}
	if t.IdentityGuildID != "" {
		return t.Tag + " (guild: " + t.IdentityGuildID + ")"
	}
	return t.Tag
}

// PresenceProfilePatch records which user profile fields were explicitly present
// in a partial PRESENCE_UPDATE payload's user object.
type PresenceProfilePatch struct {
	HasUsername   bool
	HasGlobalName bool
	HasAvatar     bool
	HasServerTag  bool
	ServerTag     ServerTag
}

// LogField is a single key-value entry in a rendered log event.
type LogField struct {
	Name   string
	Value  string
	Inline bool
}

// LogEntry is the structured representation of an auditable event prior to formatting.
type LogEntry struct {
	GuildID      string
	EventType    store.LogEventType
	Title        string
	Description  string
	Fields       []LogField
	ThumbnailURL string
	Timestamp    time.Time
}

func normalizeServerTag(t ServerTag) ServerTag {
	t.Tag = strings.TrimSpace(t.Tag)
	if !t.IdentityEnabled || t.Tag == "" {
		return ServerTag{}
	}
	return t
}

func isJSONNullOrEmpty(raw json.RawMessage) bool {
	trimmed := strings.TrimSpace(string(raw))
	return trimmed == "" || trimmed == "null"
}

// ParseServerTagFromUserJSON inspects a raw JSON user object for "primary_guild"
// (preferred) or legacy "clan". It returns the normalized ServerTag and true if
// either key was present in the JSON object (even if null or disabled).
func ParseServerTagFromUserJSON(userRaw json.RawMessage) (ServerTag, bool) {
	if isJSONNullOrEmpty(userRaw) {
		return ServerTag{}, false
	}

	var fields map[string]json.RawMessage
	if err := json.Unmarshal(userRaw, &fields); err != nil {
		return ServerTag{}, false
	}

	for _, key := range []string{"primary_guild", "clan"} {
		rawVal, ok := fields[key]
		if !ok {
			continue
		}
		if isJSONNullOrEmpty(rawVal) {
			return ServerTag{}, true
		}
		var tag ServerTag
		if err := json.Unmarshal(rawVal, &tag); err != nil {
			return ServerTag{}, false
		}
		return normalizeServerTag(tag), true
	}

	return ServerTag{}, false
}

// ExtractUserUpdateServerTag extracts ServerTag from a USER_UPDATE raw gateway payload
// (Shape 1: root d is the user object).
func ExtractUserUpdateServerTag(rawData json.RawMessage) (ServerTag, bool) {
	return ParseServerTagFromUserJSON(rawData)
}

// ExtractMemberEventServerTag extracts ServerTag from a GUILD_MEMBER_ADD or
// GUILD_MEMBER_UPDATE raw gateway payload (Shape 2: d.user is the user object).
func ExtractMemberEventServerTag(rawData json.RawMessage) (ServerTag, bool) {
	if isJSONNullOrEmpty(rawData) {
		return ServerTag{}, false
	}
	var payload struct {
		User json.RawMessage `json:"user"`
	}
	if err := json.Unmarshal(rawData, &payload); err != nil {
		return ServerTag{}, false
	}
	return ParseServerTagFromUserJSON(payload.User)
}

// ExtractPresenceProfilePatch extracts field-presence flags and ServerTag from a
// PRESENCE_UPDATE raw gateway payload (Shape 2: d.user is a partial user object).
func ExtractPresenceProfilePatch(rawData json.RawMessage) (PresenceProfilePatch, bool) {
	if isJSONNullOrEmpty(rawData) {
		return PresenceProfilePatch{}, false
	}
	var payload struct {
		User json.RawMessage `json:"user"`
	}
	if err := json.Unmarshal(rawData, &payload); err != nil || isJSONNullOrEmpty(payload.User) {
		return PresenceProfilePatch{}, false
	}

	var userMap map[string]json.RawMessage
	if err := json.Unmarshal(payload.User, &userMap); err != nil {
		return PresenceProfilePatch{}, false
	}

	var patch PresenceProfilePatch
	if _, ok := userMap["username"]; ok {
		patch.HasUsername = true
	}
	if _, ok := userMap["global_name"]; ok {
		patch.HasGlobalName = true
	}
	if _, ok := userMap["avatar"]; ok {
		patch.HasAvatar = true
	}
	if tag, ok := ParseServerTagFromUserJSON(payload.User); ok {
		patch.HasServerTag = true
		patch.ServerTag = tag
	}

	return patch, true
}

// ExtractGuildCreateServerTags extracts userID -> ServerTag from a GUILD_CREATE
// raw gateway payload (Shape 3: d.members[].user and d.presences[].user).
func ExtractGuildCreateServerTags(rawData json.RawMessage) map[string]ServerTag {
	return extractMembersAndPresencesTags(rawData)
}

// ExtractGuildMembersChunkServerTags extracts userID -> ServerTag from a
// GUILD_MEMBERS_CHUNK raw gateway payload (Shape 3: d.members[].user and d.presences[].user).
func ExtractGuildMembersChunkServerTags(rawData json.RawMessage) map[string]ServerTag {
	return extractMembersAndPresencesTags(rawData)
}

func extractMembersAndPresencesTags(rawData json.RawMessage) map[string]ServerTag {
	if isJSONNullOrEmpty(rawData) {
		return nil
	}
	var payload struct {
		Members []struct {
			User json.RawMessage `json:"user"`
		} `json:"members"`
		Presences []struct {
			User json.RawMessage `json:"user"`
		} `json:"presences"`
	}
	if err := json.Unmarshal(rawData, &payload); err != nil {
		return nil
	}

	tags := make(map[string]ServerTag)
	extractOne := func(userRaw json.RawMessage) {
		if isJSONNullOrEmpty(userRaw) {
			return
		}
		var u struct {
			ID string `json:"id"`
		}
		if err := json.Unmarshal(userRaw, &u); err != nil || u.ID == "" {
			return
		}
		if tag, ok := ParseServerTagFromUserJSON(userRaw); ok {
			tags[u.ID] = tag
		}
	}

	for _, m := range payload.Members {
		extractOne(m.User)
	}
	for _, p := range payload.Presences {
		extractOne(p.User)
	}

	if len(tags) == 0 {
		return nil
	}
	return tags
}

// ReactionRemoveEmojiEvent represents a raw MESSAGE_REACTION_REMOVE_EMOJI gateway payload
// (which has no typed struct in discordgo v0.29.0).
type ReactionRemoveEmojiEvent struct {
	ChannelID string          `json:"channel_id"`
	MessageID string          `json:"message_id"`
	GuildID   string          `json:"guild_id"`
	Emoji     discordgo.Emoji `json:"emoji"`
}

// ExtractReactionRemoveEmoji decodes a raw MESSAGE_REACTION_REMOVE_EMOJI gateway payload.
func ExtractReactionRemoveEmoji(rawData json.RawMessage) (ReactionRemoveEmojiEvent, bool) {
	if isJSONNullOrEmpty(rawData) {
		return ReactionRemoveEmojiEvent{}, false
	}
	var ev ReactionRemoveEmojiEvent
	if err := json.Unmarshal(rawData, &ev); err != nil {
		return ReactionRemoveEmojiEvent{}, false
	}
	if ev.ChannelID == "" || ev.MessageID == "" || (ev.Emoji.ID == "" && ev.Emoji.Name == "") {
		return ReactionRemoveEmojiEvent{}, false
	}
	return ev, true
}
