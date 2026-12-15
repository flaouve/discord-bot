package logging

import (
	"slices"
	"strings"
	"sync"
	"time"

	"github.com/bwmarrin/discordgo"
)

const (
	// MaxCachedMessagesPerGuild bounds the per-guild FIFO message cache.
	MaxCachedMessagesPerGuild = 500
	// ModActionDedupTTL is the window during which bot-initiated mod actions
	// suppress duplicate gateway ban/unban audit events.
	ModActionDedupTTL = 15 * time.Second
)

// CachedMessage stores message content and attachments for edit/delete diffs.
type CachedMessage struct {
	ID             string
	GuildID        string
	ChannelID      string
	AuthorID       string
	AuthorTag      string
	Content        string
	AttachmentURLs []string
}

type guildMessageCache struct {
	order    []string
	messages map[string]CachedMessage
}

// MemberSnapshot captures cached member + user profile state for diffing.
type MemberSnapshot struct {
	UserID       string
	GuildID      string
	Nick         string
	GuildAvatar  string
	UserAvatar   string
	Username     string
	GlobalName   string
	Roles        []string
	ServerTag    ServerTag
	BoostSince   time.Time
	TimeoutUntil time.Time
	Pending      bool
}

// PresenceSnapshot captures cached presence status and active activities.
type PresenceSnapshot struct {
	Status              string
	GameKey             string
	GameDisplay         string
	MusicKey            string
	MusicDisplay        string
	CustomStatusKey     string
	CustomStatusDisplay string
	ClientStatusKey     string
	ClientStatusDisplay string
}

// VoiceSnapshot captures cached voice channel and mute/deafen/stream/video/suppress state.
type VoiceSnapshot struct {
	ChannelID  string
	Mute       bool
	SelfMute   bool
	Deaf       bool
	SelfDeaf   bool
	SelfStream bool
	SelfVideo  bool
	Suppress   bool
}

// GuildSnapshot captures cached guild configuration fields for server_update diffs.
type GuildSnapshot struct {
	Name                  string
	Icon                  string
	Banner                string
	OwnerID               string
	AfkChannelID          string
	AfkTimeout            int
	SystemChannelID       string
	RulesChannelID        string
	VerificationLevel     discordgo.VerificationLevel
	ExplicitContentFilter discordgo.ExplicitContentFilterLevel
	VanityURLCode         string
	Description           string
	NSFWLevel             discordgo.GuildNSFWLevel
}

// OverwriteSnapshot captures a single channel permission overwrite for diffs.
type OverwriteSnapshot struct {
	ID    string
	Type  discordgo.PermissionOverwriteType
	Allow int64
	Deny  int64
}

// ChannelSnapshot captures cached channel and thread fields for channel_update/thread_update diffs.
type ChannelSnapshot struct {
	ID                   string
	GuildID              string
	Name                 string
	Topic                string
	Type                 discordgo.ChannelType
	NSFW                 bool
	RateLimitPerUser     int
	Bitrate              int
	UserLimit            int
	ParentID             string
	PermissionOverwrites []OverwriteSnapshot
	Archived             bool
	Locked               bool
	AutoArchiveDuration  int
	Invitable            bool
	AppliedTags          []string
}

// RoleSnapshot captures cached role fields for role_update diffs.
type RoleSnapshot struct {
	ID          string
	Name        string
	Color       int
	Hoist       bool
	Mentionable bool
	Permissions int64
	Position    int
}

// EmojiSnapshot captures cached guild emoji metadata for emoji_update diffs.
type EmojiSnapshot struct {
	ID       string
	Name     string
	Animated bool
}

// StickerSnapshot captures cached guild sticker metadata for sticker_update diffs.
type StickerSnapshot struct {
	ID          string
	Name        string
	Description string
	Tags        string
	FormatType  discordgo.StickerFormat
	Available   bool
}

// StageSnapshot captures cached stage instance metadata for stage_update/stage_delete diffs.
type StageSnapshot struct {
	ID                    string
	GuildID               string
	ChannelID             string
	Topic                 string
	PrivacyLevel          discordgo.StageInstancePrivacyLevel
	DiscoverableDisabled  bool
	GuildScheduledEventID string
}

// ScheduledEventSnapshot captures cached scheduled event metadata for diffs.
type ScheduledEventSnapshot struct {
	ID                 string
	GuildID            string
	ChannelID          string
	Name               string
	Description        string
	ScheduledStartTime time.Time
	ScheduledEndTime   time.Time
	PrivacyLevel       discordgo.GuildScheduledEventPrivacyLevel
	Status             discordgo.GuildScheduledEventStatus
	EntityType         discordgo.GuildScheduledEventEntityType
	Location           string
}

// AutoModRuleSnapshot captures cached AutoMod rule metadata for diffs.
type AutoModRuleSnapshot struct {
	ID             string
	GuildID        string
	Name           string
	EventType      discordgo.AutoModerationRuleEventType
	TriggerType    discordgo.AutoModerationRuleTriggerType
	Enabled        bool
	ExemptRoles    []string
	ExemptChannels []string
	ActionCount    int
}

type modActionKey struct {
	guildID string
	userID  string
	action  string
}

// StateCache maintains thread-safe bounded snapshots of Discord gateway state
// and short-TTL moderation dedup markers.
type StateCache struct {
	mu sync.RWMutex

	messages   map[string]*guildMessageCache              // guildID -> bounded FIFO cache
	members    map[string]map[string]MemberSnapshot       // guildID -> userID -> snapshot
	userGuilds map[string]map[string]struct{}             // userID -> set[guildID]
	presences  map[string]map[string]PresenceSnapshot     // guildID -> userID -> snapshot
	voice      map[string]map[string]VoiceSnapshot        // guildID -> userID -> snapshot
	guilds          map[string]GuildSnapshot                   // guildID -> snapshot
	channels        map[string]ChannelSnapshot                 // channelID -> snapshot
	roles           map[string]map[string]RoleSnapshot         // guildID -> roleID -> snapshot
	emojis          map[string]map[string]EmojiSnapshot        // guildID -> emojiID -> snapshot
	stickers        map[string]map[string]StickerSnapshot      // guildID -> stickerID -> snapshot
	stages          map[string]StageSnapshot                   // stageID -> snapshot
	scheduledEvents map[string]ScheduledEventSnapshot          // eventID -> snapshot
	autoModRules    map[string]AutoModRuleSnapshot             // ruleID -> snapshot
	modActions      map[modActionKey]time.Time                 // (guild, user, action) -> expiresAt
	nowFn           func() time.Time
}

// NewStateCache constructs an initialized StateCache.
func NewStateCache() *StateCache {
	return &StateCache{
		messages:        make(map[string]*guildMessageCache),
		members:         make(map[string]map[string]MemberSnapshot),
		userGuilds:      make(map[string]map[string]struct{}),
		presences:       make(map[string]map[string]PresenceSnapshot),
		voice:           make(map[string]map[string]VoiceSnapshot),
		guilds:          make(map[string]GuildSnapshot),
		channels:        make(map[string]ChannelSnapshot),
		roles:           make(map[string]map[string]RoleSnapshot),
		emojis:          make(map[string]map[string]EmojiSnapshot),
		stickers:        make(map[string]map[string]StickerSnapshot),
		stages:          make(map[string]StageSnapshot),
		scheduledEvents: make(map[string]ScheduledEventSnapshot),
		autoModRules:    make(map[string]AutoModRuleSnapshot),
		modActions:      make(map[modActionKey]time.Time),
		nowFn:           time.Now,
	}
}

func (c *StateCache) now() time.Time {
	if c.nowFn != nil {
		return c.nowFn()
	}
	return time.Now()
}

// ClearGuild removes all cached state associated with guildID (used on GUILD_DELETE and reconnect re-seed).
func (c *StateCache) ClearGuild(guildID string) {
	if c == nil || guildID == "" {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()

	delete(c.messages, guildID)
	if users, ok := c.members[guildID]; ok {
		for uid := range users {
			if gs, exists := c.userGuilds[uid]; exists {
				delete(gs, guildID)
				if len(gs) == 0 {
					delete(c.userGuilds, uid)
				}
			}
		}
		delete(c.members, guildID)
	}
	delete(c.presences, guildID)
	delete(c.voice, guildID)
	delete(c.guilds, guildID)
	delete(c.roles, guildID)
	delete(c.emojis, guildID)
	delete(c.stickers, guildID)

	for id, ch := range c.channels {
		if ch.GuildID == guildID {
			delete(c.channels, id)
		}
	}
	for id, st := range c.stages {
		if st.GuildID == guildID {
			delete(c.stages, id)
		}
	}
	for id, ev := range c.scheduledEvents {
		if ev.GuildID == guildID {
			delete(c.scheduledEvents, id)
		}
	}
	for id, rule := range c.autoModRules {
		if rule.GuildID == guildID {
			delete(c.autoModRules, id)
		}
	}
	for k := range c.modActions {
		if k.guildID == guildID {
			delete(c.modActions, k)
		}
	}
}

// DeletePresence removes a member's cached presence snapshot for guildID.
func (c *StateCache) DeletePresence(guildID, userID string) {
	if c == nil || guildID == "" || userID == "" {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	if gm, ok := c.presences[guildID]; ok {
		delete(gm, userID)
		if len(gm) == 0 {
			delete(c.presences, guildID)
		}
	}
}

// --- Message cache (max 500 per guild, FIFO eviction) ---

func cloneCachedMessage(m CachedMessage) CachedMessage {
	if len(m.AttachmentURLs) > 0 {
		m.AttachmentURLs = slices.Clone(m.AttachmentURLs)
	} else {
		m.AttachmentURLs = nil
	}
	return m
}

// SetMessage stores or updates a message in the bounded per-guild cache.
func (c *StateCache) SetMessage(msg CachedMessage) {
	if c == nil || msg.GuildID == "" || msg.ID == "" {
		return
	}
	msg = cloneCachedMessage(msg)

	c.mu.Lock()
	defer c.mu.Unlock()

	gc, ok := c.messages[msg.GuildID]
	if !ok {
		gc = &guildMessageCache{
			messages: make(map[string]CachedMessage),
		}
		c.messages[msg.GuildID] = gc
	}

	if _, exists := gc.messages[msg.ID]; exists {
		gc.messages[msg.ID] = msg
		return
	}

	for len(gc.order) >= MaxCachedMessagesPerGuild {
		oldestID := gc.order[0]
		gc.order = gc.order[1:]
		delete(gc.messages, oldestID)
	}
	gc.order = append(gc.order, msg.ID)
	gc.messages[msg.ID] = msg
}

// GetMessage returns a copy of a cached message without removing it.
func (c *StateCache) GetMessage(guildID, messageID string) (CachedMessage, bool) {
	if c == nil || guildID == "" || messageID == "" {
		return CachedMessage{}, false
	}

	c.mu.RLock()
	defer c.mu.RUnlock()

	gc, ok := c.messages[guildID]
	if !ok {
		return CachedMessage{}, false
	}
	msg, found := gc.messages[messageID]
	if !found {
		return CachedMessage{}, false
	}
	return cloneCachedMessage(msg), true
}

// PopMessage removes and returns a cached message if present.
func (c *StateCache) PopMessage(guildID, messageID string) (CachedMessage, bool) {
	if c == nil || guildID == "" || messageID == "" {
		return CachedMessage{}, false
	}

	c.mu.Lock()
	defer c.mu.Unlock()

	gc, ok := c.messages[guildID]
	if !ok {
		return CachedMessage{}, false
	}
	msg, found := gc.messages[messageID]
	if !found {
		return CachedMessage{}, false
	}
	delete(gc.messages, messageID)
	for i, id := range gc.order {
		if id == messageID {
			gc.order = append(gc.order[:i], gc.order[i+1:]...)
			break
		}
	}
	return cloneCachedMessage(msg), true
}

// PopMessages removes and returns any cached messages matching messageIDs in order.
func (c *StateCache) PopMessages(guildID string, messageIDs []string) []CachedMessage {
	if c == nil || guildID == "" || len(messageIDs) == 0 {
		return nil
	}

	c.mu.Lock()
	defer c.mu.Unlock()

	gc, ok := c.messages[guildID]
	if !ok {
		return nil
	}

	var out []CachedMessage
	removed := make(map[string]struct{}, len(messageIDs))
	for _, id := range messageIDs {
		if msg, found := gc.messages[id]; found {
			out = append(out, cloneCachedMessage(msg))
			delete(gc.messages, id)
			removed[id] = struct{}{}
		}
	}
	if len(removed) > 0 {
		filtered := gc.order[:0]
		for _, id := range gc.order {
			if _, drop := removed[id]; !drop {
				filtered = append(filtered, id)
			}
		}
		gc.order = filtered
	}
	return out
}

// --- Member snapshots & reverse user -> guilds index ---

func cloneMemberSnapshot(m MemberSnapshot) MemberSnapshot {
	if len(m.Roles) > 0 {
		m.Roles = slices.Clone(m.Roles)
	} else {
		m.Roles = nil
	}
	return m
}

// SetMember stores a member snapshot and updates the userID -> guildIDs reverse index.
func (c *StateCache) SetMember(guildID string, snap MemberSnapshot) {
	if c == nil || guildID == "" || snap.UserID == "" {
		return
	}
	snap.GuildID = guildID
	snap = cloneMemberSnapshot(snap)

	c.mu.Lock()
	defer c.mu.Unlock()

	gm, ok := c.members[guildID]
	if !ok {
		gm = make(map[string]MemberSnapshot)
		c.members[guildID] = gm
	}
	gm[snap.UserID] = snap

	ug, ok := c.userGuilds[snap.UserID]
	if !ok {
		ug = make(map[string]struct{})
		c.userGuilds[snap.UserID] = ug
	}
	ug[guildID] = struct{}{}
}

// GetMember retrieves a cached member snapshot.
func (c *StateCache) GetMember(guildID, userID string) (MemberSnapshot, bool) {
	if c == nil || guildID == "" || userID == "" {
		return MemberSnapshot{}, false
	}

	c.mu.RLock()
	defer c.mu.RUnlock()

	gm, ok := c.members[guildID]
	if !ok {
		return MemberSnapshot{}, false
	}
	snap, found := gm[userID]
	if !found {
		return MemberSnapshot{}, false
	}
	return cloneMemberSnapshot(snap), true
}

// PopMember removes a member snapshot and cleans up the userID -> guildIDs reverse index.
func (c *StateCache) PopMember(guildID, userID string) (MemberSnapshot, bool) {
	if c == nil || guildID == "" || userID == "" {
		return MemberSnapshot{}, false
	}

	c.mu.Lock()
	defer c.mu.Unlock()

	gm, ok := c.members[guildID]
	if !ok {
		return MemberSnapshot{}, false
	}
	snap, found := gm[userID]
	if !found {
		return MemberSnapshot{}, false
	}
	delete(gm, userID)

	if ug, ok := c.userGuilds[userID]; ok {
		delete(ug, guildID)
		if len(ug) == 0 {
			delete(c.userGuilds, userID)
		}
	}
	return cloneMemberSnapshot(snap), true
}

// GuildsForUser returns a sorted slice of guild IDs where userID has a cached member snapshot.
func (c *StateCache) GuildsForUser(userID string) []string {
	if c == nil || userID == "" {
		return nil
	}

	c.mu.RLock()
	defer c.mu.RUnlock()

	ug, ok := c.userGuilds[userID]
	if !ok || len(ug) == 0 {
		return nil
	}
	out := make([]string, 0, len(ug))
	for guildID := range ug {
		out = append(out, guildID)
	}
	slices.Sort(out)
	return out
}

// --- Presence snapshots ---

// SetPresence stores a presence snapshot for (guildID, userID).
func (c *StateCache) SetPresence(guildID, userID string, snap PresenceSnapshot) {
	if c == nil || guildID == "" || userID == "" {
		return
	}

	c.mu.Lock()
	defer c.mu.Unlock()

	gp, ok := c.presences[guildID]
	if !ok {
		gp = make(map[string]PresenceSnapshot)
		c.presences[guildID] = gp
	}
	gp[userID] = snap
}

// GetPresence retrieves a cached presence snapshot for (guildID, userID).
func (c *StateCache) GetPresence(guildID, userID string) (PresenceSnapshot, bool) {
	if c == nil || guildID == "" || userID == "" {
		return PresenceSnapshot{}, false
	}

	c.mu.RLock()
	defer c.mu.RUnlock()

	gp, ok := c.presences[guildID]
	if !ok {
		return PresenceSnapshot{}, false
	}
	snap, found := gp[userID]
	return snap, found
}

// --- Voice snapshots ---

// SetVoiceState stores a voice snapshot for (guildID, userID).
func (c *StateCache) SetVoiceState(guildID, userID string, snap VoiceSnapshot) {
	if c == nil || guildID == "" || userID == "" {
		return
	}

	c.mu.Lock()
	defer c.mu.Unlock()

	gv, ok := c.voice[guildID]
	if !ok {
		gv = make(map[string]VoiceSnapshot)
		c.voice[guildID] = gv
	}
	gv[userID] = snap
}

// GetVoiceState retrieves a cached voice snapshot for (guildID, userID).
func (c *StateCache) GetVoiceState(guildID, userID string) (VoiceSnapshot, bool) {
	if c == nil || guildID == "" || userID == "" {
		return VoiceSnapshot{}, false
	}

	c.mu.RLock()
	defer c.mu.RUnlock()

	gv, ok := c.voice[guildID]
	if !ok {
		return VoiceSnapshot{}, false
	}
	snap, found := gv[userID]
	return snap, found
}

// DeleteVoiceState removes a cached voice snapshot for (guildID, userID).
func (c *StateCache) DeleteVoiceState(guildID, userID string) {
	if c == nil || guildID == "" || userID == "" {
		return
	}

	c.mu.Lock()
	defer c.mu.Unlock()

	if gv, ok := c.voice[guildID]; ok {
		delete(gv, userID)
	}
}

// --- Guild snapshots ---

// SetGuild stores a guild snapshot.
func (c *StateCache) SetGuild(guildID string, snap GuildSnapshot) {
	if c == nil || guildID == "" {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	c.guilds[guildID] = snap
}

// GetGuild retrieves a cached guild snapshot.
func (c *StateCache) GetGuild(guildID string) (GuildSnapshot, bool) {
	if c == nil || guildID == "" {
		return GuildSnapshot{}, false
	}
	c.mu.RLock()
	defer c.mu.RUnlock()
	snap, ok := c.guilds[guildID]
	return snap, ok
}

// --- Channel snapshots ---

func cloneChannelSnapshot(ch ChannelSnapshot) ChannelSnapshot {
	if len(ch.PermissionOverwrites) > 0 {
		ch.PermissionOverwrites = slices.Clone(ch.PermissionOverwrites)
	} else {
		ch.PermissionOverwrites = nil
	}
	if len(ch.AppliedTags) > 0 {
		ch.AppliedTags = slices.Clone(ch.AppliedTags)
	} else {
		ch.AppliedTags = nil
	}
	return ch
}

// SetChannel stores a channel snapshot.
func (c *StateCache) SetChannel(snap ChannelSnapshot) {
	if c == nil || snap.ID == "" {
		return
	}
	snap = cloneChannelSnapshot(snap)
	c.mu.Lock()
	defer c.mu.Unlock()
	c.channels[snap.ID] = snap
}

// GetChannel retrieves a cached channel snapshot.
func (c *StateCache) GetChannel(channelID string) (ChannelSnapshot, bool) {
	if c == nil || channelID == "" {
		return ChannelSnapshot{}, false
	}
	c.mu.RLock()
	defer c.mu.RUnlock()
	snap, ok := c.channels[channelID]
	if !ok {
		return ChannelSnapshot{}, false
	}
	return cloneChannelSnapshot(snap), true
}

// PopChannel removes and returns a cached channel snapshot.
func (c *StateCache) PopChannel(channelID string) (ChannelSnapshot, bool) {
	if c == nil || channelID == "" {
		return ChannelSnapshot{}, false
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	snap, ok := c.channels[channelID]
	if !ok {
		return ChannelSnapshot{}, false
	}
	delete(c.channels, channelID)
	return cloneChannelSnapshot(snap), true
}

// --- Role snapshots ---

// SetRole stores a role snapshot for (guildID, snap.ID).
func (c *StateCache) SetRole(guildID string, snap RoleSnapshot) {
	if c == nil || guildID == "" || snap.ID == "" {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()

	gr, ok := c.roles[guildID]
	if !ok {
		gr = make(map[string]RoleSnapshot)
		c.roles[guildID] = gr
	}
	gr[snap.ID] = snap
}

// GetRole retrieves a cached role snapshot.
func (c *StateCache) GetRole(guildID, roleID string) (RoleSnapshot, bool) {
	if c == nil || guildID == "" || roleID == "" {
		return RoleSnapshot{}, false
	}
	c.mu.RLock()
	defer c.mu.RUnlock()

	gr, ok := c.roles[guildID]
	if !ok {
		return RoleSnapshot{}, false
	}
	snap, found := gr[roleID]
	return snap, found
}

// PopRole removes and returns a cached role snapshot.
func (c *StateCache) PopRole(guildID, roleID string) (RoleSnapshot, bool) {
	if c == nil || guildID == "" || roleID == "" {
		return RoleSnapshot{}, false
	}
	c.mu.Lock()
	defer c.mu.Unlock()

	gr, ok := c.roles[guildID]
	if !ok {
		return RoleSnapshot{}, false
	}
	snap, found := gr[roleID]
	if !found {
		return RoleSnapshot{}, false
	}
	delete(gr, roleID)
	return snap, true
}

// --- Emoji snapshots ---

// SetEmojis replaces the cached emoji baseline map for guildID.
func (c *StateCache) SetEmojis(guildID string, emojis map[string]EmojiSnapshot) {
	if c == nil || guildID == "" {
		return
	}
	cp := make(map[string]EmojiSnapshot, len(emojis))
	for k, v := range emojis {
		cp[k] = v
	}

	c.mu.Lock()
	defer c.mu.Unlock()
	c.emojis[guildID] = cp
}

// GetEmojis retrieves a copy of the cached emoji map for guildID, returning false
// if no baseline has been seeded for that guild yet.
func (c *StateCache) GetEmojis(guildID string) (map[string]EmojiSnapshot, bool) {
	if c == nil || guildID == "" {
		return nil, false
	}
	c.mu.RLock()
	defer c.mu.RUnlock()

	ge, ok := c.emojis[guildID]
	if !ok {
		return nil, false
	}
	cp := make(map[string]EmojiSnapshot, len(ge))
	for k, v := range ge {
		cp[k] = v
	}
	return cp, true
}

// --- Sticker snapshots ---

// SetStickers replaces the cached sticker baseline map for guildID.
func (c *StateCache) SetStickers(guildID string, stickers map[string]StickerSnapshot) {
	if c == nil || guildID == "" {
		return
	}
	cp := make(map[string]StickerSnapshot, len(stickers))
	for k, v := range stickers {
		cp[k] = v
	}

	c.mu.Lock()
	defer c.mu.Unlock()
	c.stickers[guildID] = cp
}

// GetStickers retrieves a copy of the cached sticker map for guildID, returning false
// if no baseline has been seeded for that guild yet.
func (c *StateCache) GetStickers(guildID string) (map[string]StickerSnapshot, bool) {
	if c == nil || guildID == "" {
		return nil, false
	}
	c.mu.RLock()
	defer c.mu.RUnlock()

	gs, ok := c.stickers[guildID]
	if !ok {
		return nil, false
	}
	cp := make(map[string]StickerSnapshot, len(gs))
	for k, v := range gs {
		cp[k] = v
	}
	return cp, true
}

// --- Stage instance snapshots ---

// SetStage stores a stage instance snapshot.
func (c *StateCache) SetStage(snap StageSnapshot) {
	if c == nil || snap.ID == "" {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	c.stages[snap.ID] = snap
}

// GetStage retrieves a cached stage instance snapshot.
func (c *StateCache) GetStage(stageID string) (StageSnapshot, bool) {
	if c == nil || stageID == "" {
		return StageSnapshot{}, false
	}
	c.mu.RLock()
	defer c.mu.RUnlock()
	snap, ok := c.stages[stageID]
	return snap, ok
}

// PopStage removes and returns a cached stage instance snapshot.
func (c *StateCache) PopStage(stageID string) (StageSnapshot, bool) {
	if c == nil || stageID == "" {
		return StageSnapshot{}, false
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	snap, ok := c.stages[stageID]
	if !ok {
		return StageSnapshot{}, false
	}
	delete(c.stages, stageID)
	return snap, true
}

// --- Scheduled event snapshots ---

// SetScheduledEvent stores a scheduled event snapshot.
func (c *StateCache) SetScheduledEvent(snap ScheduledEventSnapshot) {
	if c == nil || snap.ID == "" {
		return
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	c.scheduledEvents[snap.ID] = snap
}

// GetScheduledEvent retrieves a cached scheduled event snapshot.
func (c *StateCache) GetScheduledEvent(eventID string) (ScheduledEventSnapshot, bool) {
	if c == nil || eventID == "" {
		return ScheduledEventSnapshot{}, false
	}
	c.mu.RLock()
	defer c.mu.RUnlock()
	snap, ok := c.scheduledEvents[eventID]
	return snap, ok
}

// PopScheduledEvent removes and returns a cached scheduled event snapshot.
func (c *StateCache) PopScheduledEvent(eventID string) (ScheduledEventSnapshot, bool) {
	if c == nil || eventID == "" {
		return ScheduledEventSnapshot{}, false
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	snap, ok := c.scheduledEvents[eventID]
	if !ok {
		return ScheduledEventSnapshot{}, false
	}
	delete(c.scheduledEvents, eventID)
	return snap, true
}

// --- AutoMod rule snapshots ---

func cloneAutoModRuleSnapshot(r AutoModRuleSnapshot) AutoModRuleSnapshot {
	if len(r.ExemptRoles) > 0 {
		r.ExemptRoles = slices.Clone(r.ExemptRoles)
	} else {
		r.ExemptRoles = nil
	}
	if len(r.ExemptChannels) > 0 {
		r.ExemptChannels = slices.Clone(r.ExemptChannels)
	} else {
		r.ExemptChannels = nil
	}
	return r
}

// SetAutoModRule stores an AutoMod rule snapshot.
func (c *StateCache) SetAutoModRule(snap AutoModRuleSnapshot) {
	if c == nil || snap.ID == "" {
		return
	}
	snap = cloneAutoModRuleSnapshot(snap)
	c.mu.Lock()
	defer c.mu.Unlock()
	c.autoModRules[snap.ID] = snap
}

// GetAutoModRule retrieves a cached AutoMod rule snapshot.
func (c *StateCache) GetAutoModRule(ruleID string) (AutoModRuleSnapshot, bool) {
	if c == nil || ruleID == "" {
		return AutoModRuleSnapshot{}, false
	}
	c.mu.RLock()
	defer c.mu.RUnlock()
	snap, ok := c.autoModRules[ruleID]
	if !ok {
		return AutoModRuleSnapshot{}, false
	}
	return cloneAutoModRuleSnapshot(snap), true
}

// PopAutoModRule removes and returns a cached AutoMod rule snapshot.
func (c *StateCache) PopAutoModRule(ruleID string) (AutoModRuleSnapshot, bool) {
	if c == nil || ruleID == "" {
		return AutoModRuleSnapshot{}, false
	}
	c.mu.Lock()
	defer c.mu.Unlock()
	snap, ok := c.autoModRules[ruleID]
	if !ok {
		return AutoModRuleSnapshot{}, false
	}
	delete(c.autoModRules, ruleID)
	return cloneAutoModRuleSnapshot(snap), true
}

// --- Bot moderation action dedup (15s TTL) ---

func normalizeModAction(action string) string {
	return strings.ToLower(strings.TrimSpace(action))
}

func (c *StateCache) pruneExpiredModActionsLocked(now time.Time) {
	for k, exp := range c.modActions {
		if !now.Before(exp) {
			delete(c.modActions, k)
		}
	}
}

// MarkModAction records a bot-initiated moderation action with a 15s TTL.
func (c *StateCache) MarkModAction(guildID, userID, action string) {
	if c == nil || guildID == "" || userID == "" {
		return
	}
	norm := normalizeModAction(action)
	if norm == "" {
		return
	}

	now := c.now()
	c.mu.Lock()
	defer c.mu.Unlock()
	c.pruneExpiredModActionsLocked(now)
	c.modActions[modActionKey{guildID: guildID, userID: userID, action: norm}] = now.Add(ModActionDedupTTL)
}

// ClearModAction removes a pending dedup marker (e.g. if the REST call failed).
func (c *StateCache) ClearModAction(guildID, userID, action string) {
	if c == nil || guildID == "" || userID == "" {
		return
	}
	norm := normalizeModAction(action)
	if norm == "" {
		return
	}

	c.mu.Lock()
	defer c.mu.Unlock()
	delete(c.modActions, modActionKey{guildID: guildID, userID: userID, action: norm})
}

// ConsumeModAction returns true (and consumes the entry) if an unexpired dedup marker exists.
func (c *StateCache) ConsumeModAction(guildID, userID, action string) bool {
	if c == nil || guildID == "" || userID == "" {
		return false
	}
	norm := normalizeModAction(action)
	if norm == "" {
		return false
	}

	now := c.now()
	key := modActionKey{guildID: guildID, userID: userID, action: norm}

	c.mu.Lock()
	defer c.mu.Unlock()
	c.pruneExpiredModActionsLocked(now)
	exp, ok := c.modActions[key]
	if !ok {
		return false
	}
	delete(c.modActions, key)
	return now.Before(exp)
}
