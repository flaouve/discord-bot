package logging

import (
	"context"
	"fmt"
	"log/slog"
	"slices"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"

	"alpha-bot/internal/bot"
	"alpha-bot/internal/store"
	"github.com/bwmarrin/discordgo"
)

const dispatcherQueueSize = 256

type dispatchJob struct {
	client        bot.DiscordClient
	channelID     string
	useEmbed      bool
	guildSettings store.GuildSettings
	entry         LogEntry
}

// Service implements event logging, state caching, formatting, and moderation audit logging.
type Service struct {
	logs      *store.LogRepo
	guilds    *store.GuildRepo
	timedBans *store.TimedBanRepo
	cache     *StateCache
	logger    *slog.Logger

	dispMu       sync.RWMutex
	dispStarted  bool
	dispStopping bool
	dispQueue    chan dispatchJob
	dispDone     chan struct{}
}

var _ bot.ModAuditLogger = (*Service)(nil)

// NewService creates a logging Service backed by the given repositories.
// timedBans may be nil when timed-ban cleanup on GuildBanRemove is not needed.
func NewService(logs *store.LogRepo, guilds *store.GuildRepo, timedBans *store.TimedBanRepo) *Service {
	return &Service{
		logs:      logs,
		guilds:    guilds,
		timedBans: timedBans,
		cache:     NewStateCache(),
		logger:    slog.Default(),
	}
}

// Cache exposes the service's StateCache for diagnostics or testing.
func (s *Service) Cache() *StateCache {
	if s == nil {
		return nil
	}
	return s.cache
}

// StartDispatcher starts a bounded background worker for Discord log delivery.
// When ctx is canceled, queued log entries are drained before the returned channel closes.
func (s *Service) StartDispatcher(ctx context.Context) <-chan struct{} {
	out := make(chan struct{})
	if s == nil {
		close(out)
		return out
	}

	s.dispMu.Lock()
	if s.dispStarted {
		existing := s.dispDone
		s.dispMu.Unlock()
		return existing
	}
	queue := make(chan dispatchJob, dispatcherQueueSize)
	s.dispStarted = true
	s.dispStopping = false
	s.dispQueue = queue
	s.dispDone = out
	s.dispMu.Unlock()

	workerDone := make(chan struct{})
	go func() {
		defer close(workerDone)
		for job := range queue {
			s.deliver(job)
		}
	}()

	go func() {
		defer close(out)
		<-ctx.Done()

		s.dispMu.Lock()
		s.dispStopping = true
		close(queue)
		s.dispMu.Unlock()

		<-workerDone
	}()

	return out
}

// MarkModAction marks a bot-initiated moderation action to deduplicate against gateway ban events.
func (s *Service) MarkModAction(guildID, userID, action string) {
	if s == nil || s.cache == nil {
		return
	}
	s.cache.MarkModAction(guildID, userID, action)
}

// ClearModAction clears a previously marked bot-initiated moderation action.
func (s *Service) ClearModAction(guildID, userID, action string) {
	if s == nil || s.cache == nil {
		return
	}
	s.cache.ClearModAction(guildID, userID, action)
}

// LogModeration records a moderation action through the configurable logging pipeline.
func (s *Service) LogModeration(ctx context.Context, client bot.DiscordClient, entry bot.ModAuditEntry) {
	if s == nil || entry.GuildID == "" {
		return
	}

	ev := store.LogEventType(entry.EventType)
	if !store.IsValidEventType(ev) {
		switch strings.ToLower(strings.TrimSpace(entry.Action)) {
		case "ban":
			ev = store.LogEventModBan
		case "unban":
			ev = store.LogEventModUnban
		case "kick":
			ev = store.LogEventModKick
		case "timeout":
			ev = store.LogEventModTimeout
		case "untimeout":
			ev = store.LogEventModUntimeout
		case "warn":
			ev = store.LogEventModWarn
		default:
			return
		}
	}

	action := strings.TrimSpace(entry.Action)
	if action == "" {
		action = store.EventLabel(ev)
	}

	modVal := entry.ModeratorID
	if modVal == "" {
		modVal = "Unknown"
	} else if modVal != "Unknown (Discord UI)" && modVal != "system" {
		modVal = fmt.Sprintf("<@%s> (%s)", modVal, modVal)
	}

	targetVal := "-"
	if entry.TargetID != "" {
		targetVal = fmt.Sprintf("<@%s> (%s)", entry.TargetID, entry.TargetID)
	}

	fields := []LogField{
		{Name: "Action", Value: action, Inline: true},
		{Name: "Target", Value: targetVal, Inline: true},
		{Name: "Moderator", Value: modVal, Inline: true},
		{Name: "Reason", Value: entry.Reason, Inline: false},
	}
	if strings.TrimSpace(entry.Details) != "" {
		fields = append(fields, LogField{Name: "Details", Value: entry.Details, Inline: true})
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   entry.GuildID,
		EventType: ev,
		Title:     "Moderation: " + action,
		Fields:    fields,
		Timestamp: time.Now().UTC(),
	})
}

func (s *Service) dispatch(ctx context.Context, client bot.DiscordClient, entry LogEntry) {
	if s == nil || client == nil || s.logs == nil || s.guilds == nil || entry.GuildID == "" {
		return
	}
	if ctx == nil {
		ctx = context.Background()
	}

	cat, ok := store.CategoryForEvent(entry.EventType)
	if !ok {
		return
	}

	logSettings, err := s.logs.Get(ctx, entry.GuildID)
	if err != nil {
		s.logger.Error("failed to load log settings", "guild_id", entry.GuildID, "event", entry.EventType, "error", err)
		return
	}
	if !logSettings.IsEventEnabled(entry.EventType) {
		return
	}

	guildSettings, err := s.guilds.Get(ctx, entry.GuildID)
	if err != nil {
		s.logger.Error("failed to load guild settings", "guild_id", entry.GuildID, "event", entry.EventType, "error", err)
		return
	}

	chID := logSettings.ResolveChannel(cat, guildSettings.ModlogChannelID)
	if chID == "" {
		return
	}

	// Preserve legacy ModlogTitle customization for moderation embeds.
	if cat == store.LogCatModeration && strings.TrimSpace(guildSettings.ModlogTitle) != "" {
		action := strings.TrimPrefix(entry.Title, "Moderation: ")
		titleTmpl := strings.TrimSpace(guildSettings.ModlogTitle)
		if strings.Contains(titleTmpl, "{action}") {
			entry.Title = strings.ReplaceAll(titleTmpl, "{action}", action)
		} else {
			entry.Title = fmt.Sprintf("%s: %s", titleTmpl, action)
		}
	}

	job := dispatchJob{
		client:        client,
		channelID:     chID,
		useEmbed:      logSettings.UseEmbed(entry.EventType),
		guildSettings: guildSettings,
		entry:         entry,
	}

	s.dispMu.RLock()
	started := s.dispStarted
	stopping := s.dispStopping
	queue := s.dispQueue
	if started && !stopping && queue != nil {
		select {
		case queue <- job:
		default:
			s.logger.Warn("logging dispatcher queue full; dropping event", "guild_id", entry.GuildID, "event", entry.EventType)
		}
		s.dispMu.RUnlock()
		return
	}
	s.dispMu.RUnlock()

	s.deliver(job)
}

func (s *Service) deliver(job dispatchJob) {
	if job.client == nil || job.channelID == "" {
		return
	}

	if job.useEmbed {
		embed := RenderEmbed(job.entry, job.guildSettings)
		if _, err := job.client.ChannelMessageSendEmbed(job.channelID, embed); err != nil {
			s.logger.Error("failed to send log embed", "guild_id", job.entry.GuildID, "channel_id", job.channelID, "event", job.entry.EventType, "error", err)
		}
		return
	}

	text := RenderPlainText(job.entry)
	if _, err := job.client.ChannelMessageSend(job.channelID, text); err != nil {
		s.logger.Error("failed to send plain-text log", "guild_id", job.entry.GuildID, "channel_id", job.channelID, "event", job.entry.EventType, "error", err)
	}
}

// BindSession registers all gateway handlers for logging and state caching on session.
func BindSession(ctx context.Context, session *discordgo.Session, client bot.DiscordClient, svc *Service) {
	if session == nil || svc == nil {
		return
	}

	// Raw gateway + typed struct handler for events needing primary_guild/clan or partial user field presence.
	session.AddHandler(func(_ *discordgo.Session, e *discordgo.Event) {
		if e == nil {
			return
		}
		switch e.Type {
		case "GUILD_CREATE":
			if gc, ok := e.Struct.(*discordgo.GuildCreate); ok && gc != nil {
				svc.OnGuildCreate(ctx, client, gc, ExtractGuildCreateServerTags(e.RawData))
			}
		case "GUILD_MEMBERS_CHUNK":
			if mc, ok := e.Struct.(*discordgo.GuildMembersChunk); ok && mc != nil {
				svc.OnGuildMembersChunk(ctx, client, mc, ExtractGuildMembersChunkServerTags(e.RawData))
			}
		case "GUILD_MEMBER_ADD":
			if ma, ok := e.Struct.(*discordgo.GuildMemberAdd); ok && ma != nil {
				var tagPtr *ServerTag
				if tag, has := ExtractMemberEventServerTag(e.RawData); has {
					tagPtr = &tag
				}
				svc.OnGuildMemberAdd(ctx, client, ma, tagPtr)
			}
		case "GUILD_MEMBER_UPDATE":
			if mu, ok := e.Struct.(*discordgo.GuildMemberUpdate); ok && mu != nil {
				var tagPtr *ServerTag
				if tag, has := ExtractMemberEventServerTag(e.RawData); has {
					tagPtr = &tag
				}
				svc.OnGuildMemberUpdate(ctx, client, mu, tagPtr)
			}
		case "PRESENCE_UPDATE":
			if pu, ok := e.Struct.(*discordgo.PresenceUpdate); ok && pu != nil {
				var patchPtr *PresenceProfilePatch
				if patch, has := ExtractPresenceProfilePatch(e.RawData); has {
					patchPtr = &patch
				}
				svc.OnPresenceUpdateWithProfile(ctx, client, pu, patchPtr)
			}
		case "USER_UPDATE":
			if uu, ok := e.Struct.(*discordgo.UserUpdate); ok && uu != nil {
				var tagPtr *ServerTag
				if tag, has := ExtractUserUpdateServerTag(e.RawData); has {
					tagPtr = &tag
				}
				svc.OnUserUpdate(ctx, client, uu, tagPtr)
			}
		}
	})

	session.AddHandler(func(_ *discordgo.Session, g *discordgo.GuildUpdate) {
		svc.OnGuildUpdate(ctx, client, g)
	})
	session.AddHandler(func(_ *discordgo.Session, m *discordgo.MessageCreate) {
		svc.OnMessageCreate(ctx, client, m)
	})
	session.AddHandler(func(_ *discordgo.Session, m *discordgo.MessageUpdate) {
		svc.OnMessageUpdate(ctx, client, m)
	})
	session.AddHandler(func(_ *discordgo.Session, m *discordgo.MessageDelete) {
		svc.OnMessageDelete(ctx, client, m)
	})
	session.AddHandler(func(_ *discordgo.Session, m *discordgo.MessageDeleteBulk) {
		svc.OnMessageDeleteBulk(ctx, client, m)
	})
	session.AddHandler(func(_ *discordgo.Session, m *discordgo.GuildMemberRemove) {
		svc.OnGuildMemberRemove(ctx, client, m)
	})
	session.AddHandler(func(_ *discordgo.Session, t *discordgo.TypingStart) {
		svc.OnTypingStart(ctx, client, t)
	})
	session.AddHandler(func(_ *discordgo.Session, v *discordgo.VoiceStateUpdate) {
		svc.OnVoiceStateUpdate(ctx, client, v)
	})
	session.AddHandler(func(_ *discordgo.Session, c *discordgo.ChannelCreate) {
		svc.OnChannelCreate(ctx, client, c)
	})
	session.AddHandler(func(_ *discordgo.Session, c *discordgo.ChannelUpdate) {
		svc.OnChannelUpdate(ctx, client, c)
	})
	session.AddHandler(func(_ *discordgo.Session, c *discordgo.ChannelDelete) {
		svc.OnChannelDelete(ctx, client, c)
	})
	session.AddHandler(func(_ *discordgo.Session, r *discordgo.GuildRoleCreate) {
		svc.OnGuildRoleCreate(ctx, client, r)
	})
	session.AddHandler(func(_ *discordgo.Session, r *discordgo.GuildRoleUpdate) {
		svc.OnGuildRoleUpdate(ctx, client, r)
	})
	session.AddHandler(func(_ *discordgo.Session, r *discordgo.GuildRoleDelete) {
		svc.OnGuildRoleDelete(ctx, client, r)
	})
	session.AddHandler(func(_ *discordgo.Session, inv *discordgo.InviteCreate) {
		svc.OnInviteCreate(ctx, client, inv)
	})
	session.AddHandler(func(_ *discordgo.Session, inv *discordgo.InviteDelete) {
		svc.OnInviteDelete(ctx, client, inv)
	})
	session.AddHandler(func(_ *discordgo.Session, e *discordgo.GuildEmojisUpdate) {
		svc.OnGuildEmojisUpdate(ctx, client, e)
	})
	session.AddHandler(func(_ *discordgo.Session, b *discordgo.GuildBanAdd) {
		svc.OnGuildBanAdd(ctx, client, b)
	})
	session.AddHandler(func(_ *discordgo.Session, b *discordgo.GuildBanRemove) {
		svc.OnGuildBanRemove(ctx, client, b)
	})
}

// --- Guild Seeding Handlers ---

// OnGuildCreate silently seeds guild, channel, role, emoji, voice, member, and presence caches.
func (s *Service) OnGuildCreate(_ context.Context, _ bot.DiscordClient, g *discordgo.GuildCreate, rawTags map[string]ServerTag) {
	if s == nil || s.cache == nil || g == nil || g.Guild == nil || g.ID == "" {
		return
	}

	s.cache.SetGuild(g.ID, snapshotFromGuild(g.Guild))

	for _, ch := range g.Channels {
		if ch == nil || ch.ID == "" {
			continue
		}
		if ch.GuildID == "" {
			ch.GuildID = g.ID
		}
		s.cache.SetChannel(snapshotFromChannel(ch))
	}
	for _, th := range g.Threads {
		if th == nil || th.ID == "" {
			continue
		}
		if th.GuildID == "" {
			th.GuildID = g.ID
		}
		s.cache.SetChannel(snapshotFromChannel(th))
	}

	for _, role := range g.Roles {
		if role == nil || role.ID == "" {
			continue
		}
		s.cache.SetRole(g.ID, snapshotFromRole(role))
	}

	s.cache.SetEmojis(g.ID, snapshotMapFromEmojis(g.Emojis))

	for _, vs := range g.VoiceStates {
		if vs == nil || vs.UserID == "" || vs.ChannelID == "" {
			continue
		}
		s.cache.SetVoiceState(g.ID, vs.UserID, snapshotFromVoiceState(vs))
	}

	for _, m := range g.Members {
		if m == nil || m.User == nil || m.User.ID == "" {
			continue
		}
		var tagPtr *ServerTag
		if rawTags != nil {
			if tag, ok := rawTags[m.User.ID]; ok {
				tagPtr = &tag
			}
		}
		s.cache.SetMember(g.ID, snapshotFromMember(g.ID, m, tagPtr))
	}

	for _, p := range g.Presences {
		if p == nil || p.User == nil || p.User.ID == "" {
			continue
		}
		s.cache.SetPresence(g.ID, p.User.ID, snapshotFromPresence(p, PresenceSnapshot{}))
		if rawTags != nil {
			if tag, ok := rawTags[p.User.ID]; ok {
				if snap, exists := s.cache.GetMember(g.ID, p.User.ID); exists {
					snap.ServerTag = tag
					s.cache.SetMember(g.ID, snap)
				}
			}
		}
	}
}

// OnGuildMembersChunk silently seeds member snapshots and presences from chunked member responses.
func (s *Service) OnGuildMembersChunk(_ context.Context, _ bot.DiscordClient, c *discordgo.GuildMembersChunk, rawTags map[string]ServerTag) {
	if s == nil || s.cache == nil || c == nil || c.GuildID == "" {
		return
	}

	for _, m := range c.Members {
		if m == nil || m.User == nil || m.User.ID == "" {
			continue
		}
		var tagPtr *ServerTag
		if rawTags != nil {
			if tag, ok := rawTags[m.User.ID]; ok {
				tagPtr = &tag
			}
		}
		s.cache.SetMember(c.GuildID, snapshotFromMember(c.GuildID, m, tagPtr))
	}

	for _, p := range c.Presences {
		if p == nil || p.User == nil || p.User.ID == "" {
			continue
		}
		s.cache.SetPresence(c.GuildID, p.User.ID, snapshotFromPresence(p, PresenceSnapshot{}))
		if rawTags != nil {
			if tag, ok := rawTags[p.User.ID]; ok {
				if snap, exists := s.cache.GetMember(c.GuildID, p.User.ID); exists {
					snap.ServerTag = tag
					s.cache.SetMember(c.GuildID, snap)
				}
			}
		}
	}
}

// --- Moderation Gateway Handlers ---

// OnGuildBanAdd logs external bans unless recently marked by a bot /ban command.
func (s *Service) OnGuildBanAdd(ctx context.Context, client bot.DiscordClient, b *discordgo.GuildBanAdd) {
	if s == nil || b == nil || b.GuildID == "" || b.User == nil || b.User.ID == "" {
		return
	}
	if s.cache != nil && s.cache.ConsumeModAction(b.GuildID, b.User.ID, "ban") {
		return
	}
	s.LogModeration(ctx, client, bot.ModAuditEntry{
		GuildID:     b.GuildID,
		EventType:   string(store.LogEventModBan),
		Action:      "Ban",
		TargetID:    b.User.ID,
		ModeratorID: "Unknown (Discord UI)",
		Reason:      "Banned outside bot command",
	})
}

// OnGuildBanRemove cleans up any pending timed ban row and logs external unbans unless deduplicated.
func (s *Service) OnGuildBanRemove(ctx context.Context, client bot.DiscordClient, b *discordgo.GuildBanRemove) {
	if s == nil || b == nil || b.GuildID == "" || b.User == nil || b.User.ID == "" {
		return
	}
	if s.timedBans != nil {
		if err := s.timedBans.Delete(ctx, b.GuildID, b.User.ID); err != nil {
			s.logger.Warn("failed to delete timed ban on GuildBanRemove", "guild_id", b.GuildID, "user_id", b.User.ID, "error", err)
		}
	}
	if s.cache != nil && s.cache.ConsumeModAction(b.GuildID, b.User.ID, "unban") {
		return
	}
	s.LogModeration(ctx, client, bot.ModAuditEntry{
		GuildID:     b.GuildID,
		EventType:   string(store.LogEventModUnban),
		Action:      "Unban",
		TargetID:    b.User.ID,
		ModeratorID: "Unknown (Discord UI)",
		Reason:      "Unbanned outside bot command",
	})
}

// --- Message Event Handlers ---

// OnMessageCreate caches guild messages with content or attachments without emitting logs.
func (s *Service) OnMessageCreate(_ context.Context, _ bot.DiscordClient, m *discordgo.MessageCreate) {
	if s == nil || s.cache == nil || m == nil || m.Message == nil || m.GuildID == "" || m.ID == "" {
		return
	}
	if m.Content == "" && len(m.Attachments) == 0 {
		return
	}
	s.cache.SetMessage(cachedMessageFromDiscord(m.Message))
}

// OnMessageUpdate diffs edits against cached messages and guards against uncached link-preview unfurls.
func (s *Service) OnMessageUpdate(ctx context.Context, client bot.DiscordClient, m *discordgo.MessageUpdate) {
	if s == nil || s.cache == nil || m == nil || m.Message == nil || m.GuildID == "" || m.ID == "" {
		return
	}
	botID := ""
	if client != nil {
		botID = client.BotUserID()
	}
	if botID != "" && m.Author != nil && m.Author.ID == botID {
		return
	}

	oldMsg, cached := s.cache.GetMessage(m.GuildID, m.ID)
	newAttachments := attachmentURLs(m.Attachments)

	if !cached {
		// Uncached message update without EditedTimestamp is a link-preview unfurl or pin update, not a user edit.
		if m.EditedTimestamp == nil {
			return
		}
		if m.Content != "" || len(newAttachments) > 0 {
			s.cache.SetMessage(cachedMessageFromDiscord(m.Message))
		}

		authorVal := "Unknown"
		if m.Author != nil && m.Author.ID != "" {
			authorVal = formatUserRef(m.Author)
		}
		s.dispatch(ctx, client, LogEntry{
			GuildID:   m.GuildID,
			EventType: store.LogEventMessageEdit,
			Title:     "Message Edited",
			Fields: []LogField{
				{Name: "Channel", Value: formatChannelRef(client, m.ChannelID), Inline: true},
				{Name: "Author", Value: authorVal, Inline: true},
				{Name: "Message ID", Value: m.ID, Inline: true},
				{Name: "Before", Value: "(not cached)", Inline: false},
				{Name: "After", Value: formatMessageContent(m.Content, newAttachments), Inline: false},
			},
			Timestamp: time.Now().UTC(),
		})
		return
	}

	if botID != "" && oldMsg.AuthorID == botID {
		return
	}

	if m.EditedTimestamp == nil && m.Author == nil && m.Content == "" && len(newAttachments) == 0 {
		return
	}
	if m.EditedTimestamp == nil && oldMsg.Content == m.Content && slices.Equal(oldMsg.AttachmentURLs, newAttachments) {
		return
	}

	updated := oldMsg
	updated.Content = m.Content
	updated.AttachmentURLs = newAttachments
	if m.ChannelID != "" {
		updated.ChannelID = m.ChannelID
	}
	if m.Author != nil && m.Author.ID != "" {
		updated.AuthorID = m.Author.ID
		updated.AuthorTag = m.Author.String()
	}
	s.cache.SetMessage(updated)

	authorVal := formatCachedAuthor(updated.AuthorID, updated.AuthorTag)
	s.dispatch(ctx, client, LogEntry{
		GuildID:   m.GuildID,
		EventType: store.LogEventMessageEdit,
		Title:     "Message Edited",
		Fields: []LogField{
			{Name: "Channel", Value: formatChannelRef(client, m.ChannelID), Inline: true},
			{Name: "Author", Value: authorVal, Inline: true},
			{Name: "Message ID", Value: m.ID, Inline: true},
			{Name: "Before", Value: formatMessageContent(oldMsg.Content, oldMsg.AttachmentURLs), Inline: false},
			{Name: "After", Value: formatMessageContent(m.Content, newAttachments), Inline: false},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnMessageDelete logs deleted guild messages using cached content or BeforeDelete fallback.
func (s *Service) OnMessageDelete(ctx context.Context, client bot.DiscordClient, m *discordgo.MessageDelete) {
	if s == nil || s.cache == nil || m == nil || m.Message == nil || m.GuildID == "" || m.ID == "" {
		return
	}

	botID := ""
	if client != nil {
		botID = client.BotUserID()
	}

	oldMsg, cached := s.cache.PopMessage(m.GuildID, m.ID)
	if !cached && m.BeforeDelete != nil {
		oldMsg = cachedMessageFromDiscord(m.BeforeDelete)
		cached = true
	}

	if cached && botID != "" && oldMsg.AuthorID == botID {
		return
	}

	authorVal := "(unknown)"
	contentVal := "(not cached)"
	if cached {
		authorVal = formatCachedAuthor(oldMsg.AuthorID, oldMsg.AuthorTag)
		contentVal = formatMessageContent(oldMsg.Content, oldMsg.AttachmentURLs)
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   m.GuildID,
		EventType: store.LogEventMessageDelete,
		Title:     "Message Deleted",
		Fields: []LogField{
			{Name: "Channel", Value: formatChannelRef(client, m.ChannelID), Inline: true},
			{Name: "Author", Value: authorVal, Inline: true},
			{Name: "Message ID", Value: m.ID, Inline: true},
			{Name: "Content", Value: contentVal, Inline: false},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnMessageDeleteBulk logs bulk message deletions with up to 10 bounded cached snippets.
func (s *Service) OnMessageDeleteBulk(ctx context.Context, client bot.DiscordClient, m *discordgo.MessageDeleteBulk) {
	if s == nil || s.cache == nil || m == nil || m.GuildID == "" {
		return
	}
	popped := s.cache.PopMessages(m.GuildID, m.Messages)
	total := len(m.Messages)
	s.dispatch(ctx, client, LogEntry{
		GuildID:   m.GuildID,
		EventType: store.LogEventMessageBulkDelete,
		Title:     "Bulk Message Delete",
		Fields: []LogField{
			{Name: "Channel", Value: formatChannelRef(client, m.ChannelID), Inline: true},
			{Name: "Deleted Count", Value: strconv.Itoa(total), Inline: true},
			{Name: "Preview", Value: FormatBulkDeleteSnippets(popped, total), Inline: false},
		},
		Timestamp: time.Now().UTC(),
	})
}

// --- Member & Profile Event Handlers ---

// OnGuildMemberAdd caches the new member snapshot and logs member_join.
func (s *Service) OnGuildMemberAdd(ctx context.Context, client bot.DiscordClient, m *discordgo.GuildMemberAdd, tag *ServerTag) {
	if s == nil || s.cache == nil || m == nil || m.Member == nil || m.GuildID == "" || m.User == nil || m.User.ID == "" {
		return
	}

	snap := snapshotFromMember(m.GuildID, m.Member, tag)
	s.cache.SetMember(m.GuildID, snap)

	createdAt := "Unknown"
	if ts, err := discordgo.SnowflakeTimestamp(m.User.ID); err == nil {
		createdAt = ts.UTC().Format("2006-01-02 15:04 UTC")
	}

	fields := []LogField{
		{Name: "Member", Value: formatUserRef(m.User), Inline: true},
		{Name: "User ID", Value: m.User.ID, Inline: true},
		{Name: "Account Created", Value: createdAt, Inline: true},
	}
	if !snap.ServerTag.IsZero() {
		fields = append(fields, LogField{Name: "Server Tag", Value: snap.ServerTag.Display(), Inline: true})
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:      m.GuildID,
		EventType:    store.LogEventMemberJoin,
		Title:        "Member Joined",
		Fields:       fields,
		ThumbnailURL: m.Member.AvatarURL("256"),
		Timestamp:    time.Now().UTC(),
	})
}

// OnGuildMemberRemove pops the cached member snapshot and logs member_leave.
func (s *Service) OnGuildMemberRemove(ctx context.Context, client bot.DiscordClient, m *discordgo.GuildMemberRemove) {
	if s == nil || s.cache == nil || m == nil || m.Member == nil || m.GuildID == "" || m.User == nil || m.User.ID == "" {
		return
	}

	cached, hadCached := s.cache.PopMember(m.GuildID, m.User.ID)

	roles := m.Roles
	if len(roles) == 0 && hadCached {
		roles = cached.Roles
	}

	roleStr := "(none)"
	if len(roles) > 0 {
		mentions := make([]string, 0, len(roles))
		for _, rid := range roles {
			mentions = append(mentions, formatRoleRef(client, m.GuildID, rid))
		}
		roleStr = strings.Join(mentions, ", ")
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   m.GuildID,
		EventType: store.LogEventMemberLeave,
		Title:     "Member Left",
		Fields: []LogField{
			{Name: "Member", Value: formatUserRef(m.User), Inline: true},
			{Name: "User ID", Value: m.User.ID, Inline: true},
			{Name: "Roles", Value: roleStr, Inline: false},
		},
		ThumbnailURL: m.User.AvatarURL("256"),
		Timestamp:    time.Now().UTC(),
	})
}

// OnGuildMemberUpdate diffs nickname, avatars, username/display name, server tag, and roles.
// When both StateCache and m.BeforeUpdate are missing, it silently seeds the baseline without logging.
func (s *Service) OnGuildMemberUpdate(ctx context.Context, client bot.DiscordClient, m *discordgo.GuildMemberUpdate, tag *ServerTag) {
	if s == nil || s.cache == nil || m == nil || m.Member == nil || m.GuildID == "" || m.User == nil || m.User.ID == "" {
		return
	}

	oldSnap, ok := s.cache.GetMember(m.GuildID, m.User.ID)
	if !ok {
		if m.BeforeUpdate != nil && m.BeforeUpdate.User != nil {
			oldSnap = snapshotFromMember(m.GuildID, m.BeforeUpdate, nil)
			ok = true
		}
	}

	if !ok {
		s.cache.SetMember(m.GuildID, snapshotFromMember(m.GuildID, m.Member, tag))
		return
	}

	// Preserve existing cached ServerTag when raw tag payload was not supplied.
	effTag := oldSnap.ServerTag
	if tag != nil {
		effTag = *tag
	}
	newSnap := snapshotFromMember(m.GuildID, m.Member, &effTag)
	s.cache.SetMember(m.GuildID, newSnap)

	userRef := formatUserRef(m.User)

	if oldSnap.Nick != newSnap.Nick {
		s.dispatch(ctx, client, LogEntry{
			GuildID:   m.GuildID,
			EventType: store.LogEventMemberNickname,
			Title:     "Nickname Changed",
			Fields: []LogField{
				{Name: "Member", Value: userRef, Inline: true},
				{Name: "Before", Value: valueOrNone(oldSnap.Nick), Inline: true},
				{Name: "After", Value: valueOrNone(newSnap.Nick), Inline: true},
			},
			Timestamp: time.Now().UTC(),
		})
	}

	if oldSnap.GuildAvatar != newSnap.GuildAvatar || oldSnap.UserAvatar != newSnap.UserAvatar {
		oldURL := memberEffectiveAvatarURL(m.GuildID, m.User.ID, oldSnap.GuildAvatar, oldSnap.UserAvatar)
		newURL := memberEffectiveAvatarURL(m.GuildID, m.User.ID, newSnap.GuildAvatar, newSnap.UserAvatar)
		s.dispatch(ctx, client, LogEntry{
			GuildID:   m.GuildID,
			EventType: store.LogEventMemberAvatar,
			Title:     "Avatar Changed",
			Fields: []LogField{
				{Name: "Member", Value: userRef, Inline: true},
				{Name: "Before", Value: oldURL, Inline: false},
				{Name: "After", Value: newURL, Inline: false},
			},
			ThumbnailURL: newURL,
			Timestamp:    time.Now().UTC(),
		})
	}

	if oldSnap.Username != newSnap.Username || oldSnap.GlobalName != newSnap.GlobalName {
		s.dispatch(ctx, client, LogEntry{
			GuildID:   m.GuildID,
			EventType: store.LogEventMemberUsername,
			Title:     "Username / Display Name Changed",
			Fields: []LogField{
				{Name: "Member", Value: userRef, Inline: true},
				{Name: "Before", Value: formatUserNames(oldSnap.Username, oldSnap.GlobalName), Inline: true},
				{Name: "After", Value: formatUserNames(newSnap.Username, newSnap.GlobalName), Inline: true},
			},
			Timestamp: time.Now().UTC(),
		})
	}

	if tag != nil && oldSnap.ServerTag != newSnap.ServerTag {
		s.dispatch(ctx, client, LogEntry{
			GuildID:   m.GuildID,
			EventType: store.LogEventMemberServerTag,
			Title:     "Server Tag Changed",
			Fields: []LogField{
				{Name: "Member", Value: userRef, Inline: true},
				{Name: "Before", Value: oldSnap.ServerTag.Display(), Inline: true},
				{Name: "After", Value: newSnap.ServerTag.Display(), Inline: true},
			},
			Timestamp: time.Now().UTC(),
		})
	}

	added, removed := diffStringSets(oldSnap.Roles, newSnap.Roles)
	if len(added) > 0 || len(removed) > 0 {
		fields := []LogField{
			{Name: "Member", Value: userRef, Inline: true},
		}
		if len(added) > 0 {
			fields = append(fields, LogField{Name: "Added Roles", Value: formatRoleList(client, m.GuildID, added), Inline: false})
		}
		if len(removed) > 0 {
			fields = append(fields, LogField{Name: "Removed Roles", Value: formatRoleList(client, m.GuildID, removed), Inline: false})
		}
		s.dispatch(ctx, client, LogEntry{
			GuildID:   m.GuildID,
			EventType: store.LogEventMemberRoles,
			Title:     "Member Roles Updated",
			Fields:    fields,
			Timestamp: time.Now().UTC(),
		})
	}
}

// OnUserUpdate diffs username, global name, global avatar, and server tag across all cached guilds for u.ID.
func (s *Service) OnUserUpdate(ctx context.Context, client bot.DiscordClient, u *discordgo.UserUpdate, tag *ServerTag) {
	if s == nil || s.cache == nil || u == nil || u.User == nil || u.ID == "" {
		return
	}

	guildIDs := s.cache.GuildsForUser(u.ID)
	for _, guildID := range guildIDs {
		oldSnap, ok := s.cache.GetMember(guildID, u.ID)
		if !ok {
			continue
		}

		newSnap := oldSnap
		newSnap.Username = u.Username
		newSnap.GlobalName = u.GlobalName
		newSnap.UserAvatar = u.Avatar
		if tag != nil {
			newSnap.ServerTag = *tag
		}
		s.cache.SetMember(guildID, newSnap)

		userRef := formatUserRef(u.User)

		if oldSnap.Username != newSnap.Username || oldSnap.GlobalName != newSnap.GlobalName {
			s.dispatch(ctx, client, LogEntry{
				GuildID:   guildID,
				EventType: store.LogEventMemberUsername,
				Title:     "Username / Display Name Changed",
				Fields: []LogField{
					{Name: "Member", Value: userRef, Inline: true},
					{Name: "Before", Value: formatUserNames(oldSnap.Username, oldSnap.GlobalName), Inline: true},
					{Name: "After", Value: formatUserNames(newSnap.Username, newSnap.GlobalName), Inline: true},
				},
				Timestamp: time.Now().UTC(),
			})
		}

		if oldSnap.UserAvatar != newSnap.UserAvatar {
			oldURL := userAvatarURL(u.ID, oldSnap.UserAvatar)
			newURL := userAvatarURL(u.ID, newSnap.UserAvatar)
			s.dispatch(ctx, client, LogEntry{
				GuildID:   guildID,
				EventType: store.LogEventMemberAvatar,
				Title:     "Avatar Changed",
				Fields: []LogField{
					{Name: "Member", Value: userRef, Inline: true},
					{Name: "Before", Value: oldURL, Inline: false},
					{Name: "After", Value: newURL, Inline: false},
				},
				ThumbnailURL: newURL,
				Timestamp:    time.Now().UTC(),
			})
		}

		if tag != nil && oldSnap.ServerTag != newSnap.ServerTag {
			s.dispatch(ctx, client, LogEntry{
				GuildID:   guildID,
				EventType: store.LogEventMemberServerTag,
				Title:     "Server Tag Changed",
				Fields: []LogField{
					{Name: "Member", Value: userRef, Inline: true},
					{Name: "Before", Value: oldSnap.ServerTag.Display(), Inline: true},
					{Name: "After", Value: newSnap.ServerTag.Display(), Inline: true},
				},
				Timestamp: time.Now().UTC(),
			})
		}
	}
}

// --- Presence & Activity Event Handlers ---

// OnPresenceUpdate handles presence updates without extra partial-user JSON metadata.
func (s *Service) OnPresenceUpdate(ctx context.Context, client bot.DiscordClient, p *discordgo.PresenceUpdate) {
	s.OnPresenceUpdateWithProfile(ctx, client, p, nil)
}

// OnPresenceUpdateWithProfile handles status, game, music, and optional partial user profile changes.
func (s *Service) OnPresenceUpdateWithProfile(ctx context.Context, client bot.DiscordClient, p *discordgo.PresenceUpdate, patch *PresenceProfilePatch) {
	if s == nil || s.cache == nil || p == nil || p.GuildID == "" || p.User == nil || p.User.ID == "" {
		return
	}

	userRef := formatUserRef(p.User)

	// 1. Optional partial profile diff against cached member snapshot.
	if patch != nil && (patch.HasUsername || patch.HasGlobalName || patch.HasAvatar || patch.HasServerTag) {
		if oldMember, ok := s.cache.GetMember(p.GuildID, p.User.ID); ok {
			newMember := oldMember
			if patch.HasUsername {
				newMember.Username = p.User.Username
			}
			if patch.HasGlobalName {
				newMember.GlobalName = p.User.GlobalName
			}
			if patch.HasAvatar {
				newMember.UserAvatar = p.User.Avatar
			}
			if patch.HasServerTag {
				newMember.ServerTag = patch.ServerTag
			}
			s.cache.SetMember(p.GuildID, newMember)

			if oldMember.Username != newMember.Username || oldMember.GlobalName != newMember.GlobalName {
				s.dispatch(ctx, client, LogEntry{
					GuildID:   p.GuildID,
					EventType: store.LogEventMemberUsername,
					Title:     "Username / Display Name Changed",
					Fields: []LogField{
						{Name: "Member", Value: userRef, Inline: true},
						{Name: "Before", Value: formatUserNames(oldMember.Username, oldMember.GlobalName), Inline: true},
						{Name: "After", Value: formatUserNames(newMember.Username, newMember.GlobalName), Inline: true},
					},
					Timestamp: time.Now().UTC(),
				})
			}

			if patch.HasAvatar && oldMember.UserAvatar != newMember.UserAvatar {
				oldURL := userAvatarURL(p.User.ID, oldMember.UserAvatar)
				newURL := userAvatarURL(p.User.ID, newMember.UserAvatar)
				s.dispatch(ctx, client, LogEntry{
					GuildID:   p.GuildID,
					EventType: store.LogEventMemberAvatar,
					Title:     "Avatar Changed",
					Fields: []LogField{
						{Name: "Member", Value: userRef, Inline: true},
						{Name: "Before", Value: oldURL, Inline: false},
						{Name: "After", Value: newURL, Inline: false},
					},
					ThumbnailURL: newURL,
					Timestamp:    time.Now().UTC(),
				})
			}

			if patch.HasServerTag && oldMember.ServerTag != newMember.ServerTag {
				s.dispatch(ctx, client, LogEntry{
					GuildID:   p.GuildID,
					EventType: store.LogEventMemberServerTag,
					Title:     "Server Tag Changed",
					Fields: []LogField{
						{Name: "Member", Value: userRef, Inline: true},
						{Name: "Before", Value: oldMember.ServerTag.Display(), Inline: true},
						{Name: "After", Value: newMember.ServerTag.Display(), Inline: true},
					},
					Timestamp: time.Now().UTC(),
				})
			}
		}
	}

	// 2. Presence status, game activity, and music listening diffs.
	oldSnap, _ := s.cache.GetPresence(p.GuildID, p.User.ID)
	newSnap := snapshotFromPresence(&p.Presence, oldSnap)
	s.cache.SetPresence(p.GuildID, p.User.ID, newSnap)

	oldStatus := oldSnap.Status
	if oldStatus == "" {
		oldStatus = string(discordgo.StatusOffline)
	}
	if p.Status != "" && oldStatus != string(p.Status) {
		s.dispatch(ctx, client, LogEntry{
			GuildID:   p.GuildID,
			EventType: store.LogEventPresenceStatus,
			Title:     "Status Updated",
			Fields: []LogField{
				{Name: "Member", Value: userRef, Inline: true},
				{Name: "Before", Value: oldStatus, Inline: true},
				{Name: "After", Value: string(p.Status), Inline: true},
			},
			Timestamp: time.Now().UTC(),
		})
	}

	if oldSnap.GameKey != newSnap.GameKey {
		s.dispatch(ctx, client, LogEntry{
			GuildID:   p.GuildID,
			EventType: store.LogEventPresenceGame,
			Title:     "Activity Updated",
			Fields: []LogField{
				{Name: "Member", Value: userRef, Inline: true},
				{Name: "Before", Value: valueOrNone(oldSnap.GameDisplay), Inline: true},
				{Name: "After", Value: valueOrNone(newSnap.GameDisplay), Inline: true},
			},
			Timestamp: time.Now().UTC(),
		})
	}

	if oldSnap.MusicKey != newSnap.MusicKey {
		s.dispatch(ctx, client, LogEntry{
			GuildID:   p.GuildID,
			EventType: store.LogEventPresenceMusic,
			Title:     "Music Listening Updated",
			Fields: []LogField{
				{Name: "Member", Value: userRef, Inline: true},
				{Name: "Before", Value: valueOrNone(oldSnap.MusicDisplay), Inline: true},
				{Name: "After", Value: valueOrNone(newSnap.MusicDisplay), Inline: true},
			},
			Timestamp: time.Now().UTC(),
		})
	}
}

// --- Typing Event Handler ---

// OnTypingStart logs typing_start events in guilds, ignoring DMs and the bot itself.
func (s *Service) OnTypingStart(ctx context.Context, client bot.DiscordClient, t *discordgo.TypingStart) {
	if s == nil || t == nil || t.GuildID == "" || t.UserID == "" {
		return
	}
	if client != nil && client.BotUserID() != "" && t.UserID == client.BotUserID() {
		return
	}

	ts := time.Now().UTC()
	if t.Timestamp > 0 {
		ts = time.Unix(int64(t.Timestamp), 0).UTC()
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   t.GuildID,
		EventType: store.LogEventTypingStart,
		Title:     "Typing Started",
		Fields: []LogField{
			{Name: "Member", Value: "<@" + t.UserID + ">", Inline: true},
			{Name: "Channel", Value: formatChannelRef(client, t.ChannelID), Inline: true},
			{Name: "At", Value: ts.Format(time.RFC3339), Inline: true},
		},
		Timestamp: ts,
	})
}

// --- Voice Event Handler ---

// OnVoiceStateUpdate logs voice_join, voice_leave, voice_move, voice_mute, and voice_deafen.
func (s *Service) OnVoiceStateUpdate(ctx context.Context, client bot.DiscordClient, v *discordgo.VoiceStateUpdate) {
	if s == nil || s.cache == nil || v == nil || v.VoiceState == nil || v.GuildID == "" || v.UserID == "" {
		return
	}

	oldSnap, hasOld := s.cache.GetVoiceState(v.GuildID, v.UserID)
	if !hasOld && v.BeforeUpdate != nil {
		oldSnap = snapshotFromVoiceState(v.BeforeUpdate)
		hasOld = true
	}

	if v.ChannelID == "" {
		s.cache.DeleteVoiceState(v.GuildID, v.UserID)
	} else {
		s.cache.SetVoiceState(v.GuildID, v.UserID, snapshotFromVoiceState(v.VoiceState))
	}

	memberRef := "<@" + v.UserID + ">"

	if (!hasOld || oldSnap.ChannelID == "") && v.ChannelID != "" {
		s.dispatch(ctx, client, LogEntry{
			GuildID:   v.GuildID,
			EventType: store.LogEventVoiceJoin,
			Title:     "Voice Channel Joined",
			Fields: []LogField{
				{Name: "Member", Value: memberRef, Inline: true},
				{Name: "Channel", Value: formatChannelRef(client, v.ChannelID), Inline: true},
			},
			Timestamp: time.Now().UTC(),
		})
	} else if hasOld && oldSnap.ChannelID != "" && v.ChannelID == "" {
		s.dispatch(ctx, client, LogEntry{
			GuildID:   v.GuildID,
			EventType: store.LogEventVoiceLeave,
			Title:     "Voice Channel Left",
			Fields: []LogField{
				{Name: "Member", Value: memberRef, Inline: true},
				{Name: "Channel", Value: formatChannelRef(client, oldSnap.ChannelID), Inline: true},
			},
			Timestamp: time.Now().UTC(),
		})
	} else if hasOld && oldSnap.ChannelID != "" && v.ChannelID != "" && oldSnap.ChannelID != v.ChannelID {
		s.dispatch(ctx, client, LogEntry{
			GuildID:   v.GuildID,
			EventType: store.LogEventVoiceMove,
			Title:     "Voice Channel Moved",
			Fields: []LogField{
				{Name: "Member", Value: memberRef, Inline: true},
				{Name: "From", Value: formatChannelRef(client, oldSnap.ChannelID), Inline: true},
				{Name: "To", Value: formatChannelRef(client, v.ChannelID), Inline: true},
			},
			Timestamp: time.Now().UTC(),
		})
	}

	if hasOld && (oldSnap.SelfMute != v.SelfMute || oldSnap.Mute != v.Mute) {
		var details []string
		if oldSnap.SelfMute != v.SelfMute {
			details = append(details, fmt.Sprintf("Self Mute: %t -> %t", oldSnap.SelfMute, v.SelfMute))
		}
		if oldSnap.Mute != v.Mute {
			details = append(details, fmt.Sprintf("Server Mute: %t -> %t", oldSnap.Mute, v.Mute))
		}
		s.dispatch(ctx, client, LogEntry{
			GuildID:   v.GuildID,
			EventType: store.LogEventVoiceMute,
			Title:     "Voice Mute Updated",
			Fields: []LogField{
				{Name: "Member", Value: memberRef, Inline: true},
				{Name: "Channel", Value: formatChannelRef(client, firstNonEmpty(v.ChannelID, oldSnap.ChannelID)), Inline: true},
				{Name: "State", Value: strings.Join(details, "\n"), Inline: false},
			},
			Timestamp: time.Now().UTC(),
		})
	}

	if hasOld && (oldSnap.SelfDeaf != v.SelfDeaf || oldSnap.Deaf != v.Deaf) {
		var details []string
		if oldSnap.SelfDeaf != v.SelfDeaf {
			details = append(details, fmt.Sprintf("Self Deafen: %t -> %t", oldSnap.SelfDeaf, v.SelfDeaf))
		}
		if oldSnap.Deaf != v.Deaf {
			details = append(details, fmt.Sprintf("Server Deafen: %t -> %t", oldSnap.Deaf, v.Deaf))
		}
		s.dispatch(ctx, client, LogEntry{
			GuildID:   v.GuildID,
			EventType: store.LogEventVoiceDeafen,
			Title:     "Voice Deafen Updated",
			Fields: []LogField{
				{Name: "Member", Value: memberRef, Inline: true},
				{Name: "Channel", Value: formatChannelRef(client, firstNonEmpty(v.ChannelID, oldSnap.ChannelID)), Inline: true},
				{Name: "State", Value: strings.Join(details, "\n"), Inline: false},
			},
			Timestamp: time.Now().UTC(),
		})
	}
}

// --- Server, Channel, Role, Invite & Emoji Event Handlers ---

// OnGuildUpdate diffs server settings against StateCache (silently seeding on cache miss).
func (s *Service) OnGuildUpdate(ctx context.Context, client bot.DiscordClient, g *discordgo.GuildUpdate) {
	if s == nil || s.cache == nil || g == nil || g.Guild == nil || g.ID == "" {
		return
	}

	newSnap := snapshotFromGuild(g.Guild)
	oldSnap, ok := s.cache.GetGuild(g.ID)
	s.cache.SetGuild(g.ID, newSnap)
	if !ok {
		return
	}

	var changes []string
	if oldSnap.Name != newSnap.Name {
		changes = append(changes, fmt.Sprintf("Name: %q -> %q", oldSnap.Name, newSnap.Name))
	}
	if oldSnap.Icon != newSnap.Icon {
		changes = append(changes, fmt.Sprintf("Icon: %s -> %s", valueOrNone(oldSnap.Icon), valueOrNone(newSnap.Icon)))
	}
	if oldSnap.Banner != newSnap.Banner {
		changes = append(changes, fmt.Sprintf("Banner: %s -> %s", valueOrNone(oldSnap.Banner), valueOrNone(newSnap.Banner)))
	}
	if oldSnap.OwnerID != newSnap.OwnerID {
		changes = append(changes, fmt.Sprintf("Owner: <@%s> -> <@%s>", oldSnap.OwnerID, newSnap.OwnerID))
	}
	if oldSnap.AfkChannelID != newSnap.AfkChannelID {
		changes = append(changes, fmt.Sprintf("AFK Channel: %s -> %s", formatOptionalChannel(oldSnap.AfkChannelID), formatOptionalChannel(newSnap.AfkChannelID)))
	}
	if oldSnap.AfkTimeout != newSnap.AfkTimeout {
		changes = append(changes, fmt.Sprintf("AFK Timeout: %ds -> %ds", oldSnap.AfkTimeout, newSnap.AfkTimeout))
	}
	if oldSnap.SystemChannelID != newSnap.SystemChannelID {
		changes = append(changes, fmt.Sprintf("System Channel: %s -> %s", formatOptionalChannel(oldSnap.SystemChannelID), formatOptionalChannel(newSnap.SystemChannelID)))
	}
	if oldSnap.RulesChannelID != newSnap.RulesChannelID {
		changes = append(changes, fmt.Sprintf("Rules Channel: %s -> %s", formatOptionalChannel(oldSnap.RulesChannelID), formatOptionalChannel(newSnap.RulesChannelID)))
	}
	if oldSnap.VerificationLevel != newSnap.VerificationLevel {
		changes = append(changes, fmt.Sprintf("Verification Level: %d -> %d", oldSnap.VerificationLevel, newSnap.VerificationLevel))
	}
	if oldSnap.ExplicitContentFilter != newSnap.ExplicitContentFilter {
		changes = append(changes, fmt.Sprintf("Explicit Content Filter: %d -> %d", oldSnap.ExplicitContentFilter, newSnap.ExplicitContentFilter))
	}
	if oldSnap.VanityURLCode != newSnap.VanityURLCode {
		changes = append(changes, fmt.Sprintf("Vanity URL: %s -> %s", valueOrNone(oldSnap.VanityURLCode), valueOrNone(newSnap.VanityURLCode)))
	}
	if oldSnap.Description != newSnap.Description {
		changes = append(changes, fmt.Sprintf("Description: %s -> %s", valueOrNone(oldSnap.Description), valueOrNone(newSnap.Description)))
	}
	if oldSnap.NSFWLevel != newSnap.NSFWLevel {
		changes = append(changes, fmt.Sprintf("NSFW Level: %d -> %d", oldSnap.NSFWLevel, newSnap.NSFWLevel))
	}

	if len(changes) == 0 {
		return
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   g.ID,
		EventType: store.LogEventServerUpdate,
		Title:     "Server Updated",
		Fields: []LogField{
			{Name: "Server", Value: newSnap.Name, Inline: true},
			{Name: "Changes", Value: strings.Join(changes, "\n"), Inline: false},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnChannelCreate caches the created channel and logs channel_create (ignoring DMs).
func (s *Service) OnChannelCreate(ctx context.Context, client bot.DiscordClient, c *discordgo.ChannelCreate) {
	if s == nil || s.cache == nil || c == nil || c.Channel == nil || c.GuildID == "" || c.ID == "" {
		return
	}
	s.cache.SetChannel(snapshotFromChannel(c.Channel))
	s.dispatch(ctx, client, LogEntry{
		GuildID:   c.GuildID,
		EventType: store.LogEventChannelCreate,
		Title:     "Channel Created",
		Fields: []LogField{
			{Name: "Channel", Value: fmt.Sprintf("<#%s> (#%s)", c.ID, c.Name), Inline: true},
			{Name: "Type", Value: channelTypeLabel(c.Type), Inline: true},
			{Name: "Channel ID", Value: c.ID, Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnChannelUpdate diffs channel changes against StateCache / BeforeUpdate (seeding on miss).
func (s *Service) OnChannelUpdate(ctx context.Context, client bot.DiscordClient, c *discordgo.ChannelUpdate) {
	if s == nil || s.cache == nil || c == nil || c.Channel == nil || c.GuildID == "" || c.ID == "" {
		return
	}

	newSnap := snapshotFromChannel(c.Channel)
	oldSnap, ok := s.cache.GetChannel(c.ID)
	if !ok && c.BeforeUpdate != nil {
		oldSnap = snapshotFromChannel(c.BeforeUpdate)
		ok = true
	}
	s.cache.SetChannel(newSnap)
	if !ok {
		return
	}

	var changes []string
	if oldSnap.Name != newSnap.Name {
		changes = append(changes, fmt.Sprintf("Name: #%s -> #%s", oldSnap.Name, newSnap.Name))
	}
	if oldSnap.Topic != newSnap.Topic {
		changes = append(changes, fmt.Sprintf("Topic: %s -> %s", valueOrNone(oldSnap.Topic), valueOrNone(newSnap.Topic)))
	}
	if oldSnap.NSFW != newSnap.NSFW {
		changes = append(changes, fmt.Sprintf("NSFW: %t -> %t", oldSnap.NSFW, newSnap.NSFW))
	}
	if oldSnap.RateLimitPerUser != newSnap.RateLimitPerUser {
		changes = append(changes, fmt.Sprintf("Slowmode: %ds -> %ds", oldSnap.RateLimitPerUser, newSnap.RateLimitPerUser))
	}
	if oldSnap.Bitrate != newSnap.Bitrate {
		changes = append(changes, fmt.Sprintf("Bitrate: %d -> %d", oldSnap.Bitrate, newSnap.Bitrate))
	}
	if oldSnap.UserLimit != newSnap.UserLimit {
		changes = append(changes, fmt.Sprintf("User Limit: %d -> %d", oldSnap.UserLimit, newSnap.UserLimit))
	}
	if oldSnap.ParentID != newSnap.ParentID {
		changes = append(changes, fmt.Sprintf("Category: %s -> %s", formatOptionalChannel(oldSnap.ParentID), formatOptionalChannel(newSnap.ParentID)))
	}
	if !slices.Equal(oldSnap.PermissionOverwrites, newSnap.PermissionOverwrites) {
		changes = append(changes, fmt.Sprintf("Permission Overwrites: %d -> %d", len(oldSnap.PermissionOverwrites), len(newSnap.PermissionOverwrites)))
	}

	if len(changes) == 0 {
		return
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   c.GuildID,
		EventType: store.LogEventChannelUpdate,
		Title:     "Channel Updated",
		Fields: []LogField{
			{Name: "Channel", Value: fmt.Sprintf("<#%s> (#%s)", c.ID, c.Name), Inline: true},
			{Name: "Changes", Value: strings.Join(changes, "\n"), Inline: false},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnChannelDelete removes the channel from cache and logs channel_delete (ignoring DMs).
func (s *Service) OnChannelDelete(ctx context.Context, client bot.DiscordClient, c *discordgo.ChannelDelete) {
	if s == nil || s.cache == nil || c == nil || c.Channel == nil || c.GuildID == "" || c.ID == "" {
		return
	}
	s.cache.PopChannel(c.ID)
	s.dispatch(ctx, client, LogEntry{
		GuildID:   c.GuildID,
		EventType: store.LogEventChannelDelete,
		Title:     "Channel Deleted",
		Fields: []LogField{
			{Name: "Channel", Value: "#" + c.Name, Inline: true},
			{Name: "Type", Value: channelTypeLabel(c.Type), Inline: true},
			{Name: "Channel ID", Value: c.ID, Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnGuildRoleCreate caches the created role and logs role_create.
func (s *Service) OnGuildRoleCreate(ctx context.Context, client bot.DiscordClient, r *discordgo.GuildRoleCreate) {
	if s == nil || s.cache == nil || r == nil || r.GuildRole == nil || r.GuildID == "" || r.Role == nil || r.Role.ID == "" {
		return
	}
	s.cache.SetRole(r.GuildID, snapshotFromRole(r.Role))
	s.dispatch(ctx, client, LogEntry{
		GuildID:   r.GuildID,
		EventType: store.LogEventRoleCreate,
		Title:     "Role Created",
		Fields: []LogField{
			{Name: "Role", Value: fmt.Sprintf("<@&%s> (%s)", r.Role.ID, r.Role.Name), Inline: true},
			{Name: "Role ID", Value: r.Role.ID, Inline: true},
			{Name: "Color", Value: fmt.Sprintf("#%06X", r.Role.Color), Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnGuildRoleUpdate diffs role changes against StateCache (seeding silently on miss).
func (s *Service) OnGuildRoleUpdate(ctx context.Context, client bot.DiscordClient, r *discordgo.GuildRoleUpdate) {
	if s == nil || s.cache == nil || r == nil || r.GuildRole == nil || r.GuildID == "" || r.Role == nil || r.Role.ID == "" {
		return
	}

	newSnap := snapshotFromRole(r.Role)
	oldSnap, ok := s.cache.GetRole(r.GuildID, r.Role.ID)
	s.cache.SetRole(r.GuildID, newSnap)
	if !ok {
		return
	}

	var changes []string
	if oldSnap.Name != newSnap.Name {
		changes = append(changes, fmt.Sprintf("Name: %q -> %q", oldSnap.Name, newSnap.Name))
	}
	if oldSnap.Color != newSnap.Color {
		changes = append(changes, fmt.Sprintf("Color: #%06X -> #%06X", oldSnap.Color, newSnap.Color))
	}
	if oldSnap.Hoist != newSnap.Hoist {
		changes = append(changes, fmt.Sprintf("Hoist: %t -> %t", oldSnap.Hoist, newSnap.Hoist))
	}
	if oldSnap.Mentionable != newSnap.Mentionable {
		changes = append(changes, fmt.Sprintf("Mentionable: %t -> %t", oldSnap.Mentionable, newSnap.Mentionable))
	}
	if oldSnap.Permissions != newSnap.Permissions {
		changes = append(changes, fmt.Sprintf("Permissions: %d -> %d", oldSnap.Permissions, newSnap.Permissions))
	}
	if oldSnap.Position != newSnap.Position {
		changes = append(changes, fmt.Sprintf("Position: %d -> %d", oldSnap.Position, newSnap.Position))
	}

	if len(changes) == 0 {
		return
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   r.GuildID,
		EventType: store.LogEventRoleUpdate,
		Title:     "Role Updated",
		Fields: []LogField{
			{Name: "Role", Value: fmt.Sprintf("<@&%s> (%s)", r.Role.ID, r.Role.Name), Inline: true},
			{Name: "Changes", Value: strings.Join(changes, "\n"), Inline: false},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnGuildRoleDelete pops the cached role name and logs role_delete.
func (s *Service) OnGuildRoleDelete(ctx context.Context, client bot.DiscordClient, r *discordgo.GuildRoleDelete) {
	if s == nil || s.cache == nil || r == nil || r.GuildID == "" || r.RoleID == "" {
		return
	}

	roleName := "(unknown)"
	if old, ok := s.cache.PopRole(r.GuildID, r.RoleID); ok && old.Name != "" {
		roleName = old.Name
	} else if client != nil {
		if n := client.RoleName(r.GuildID, r.RoleID); n != "" {
			roleName = n
		}
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   r.GuildID,
		EventType: store.LogEventRoleDelete,
		Title:     "Role Deleted",
		Fields: []LogField{
			{Name: "Role", Value: roleName, Inline: true},
			{Name: "Role ID", Value: r.RoleID, Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnInviteCreate logs invite_create events.
func (s *Service) OnInviteCreate(ctx context.Context, client bot.DiscordClient, inv *discordgo.InviteCreate) {
	if s == nil || inv == nil || inv.GuildID == "" || inv.Invite == nil {
		return
	}

	inviterVal := "Unknown"
	if inv.Inviter != nil && inv.Inviter.ID != "" {
		inviterVal = formatUserRef(inv.Inviter)
	}

	maxUses := "Unlimited"
	if inv.MaxUses > 0 {
		maxUses = strconv.Itoa(inv.MaxUses)
	}
	maxAge := "Never"
	if inv.MaxAge > 0 {
		maxAge = fmt.Sprintf("%ds", inv.MaxAge)
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   inv.GuildID,
		EventType: store.LogEventInviteCreate,
		Title:     "Invite Created",
		Fields: []LogField{
			{Name: "Code", Value: inv.Code, Inline: true},
			{Name: "Channel", Value: formatChannelRef(client, inv.ChannelID), Inline: true},
			{Name: "Inviter", Value: inviterVal, Inline: true},
			{Name: "Max Uses", Value: maxUses, Inline: true},
			{Name: "Max Age", Value: maxAge, Inline: true},
			{Name: "Temporary", Value: strconv.FormatBool(inv.Temporary), Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnInviteDelete logs invite_delete events.
func (s *Service) OnInviteDelete(ctx context.Context, client bot.DiscordClient, inv *discordgo.InviteDelete) {
	if s == nil || inv == nil || inv.GuildID == "" {
		return
	}
	s.dispatch(ctx, client, LogEntry{
		GuildID:   inv.GuildID,
		EventType: store.LogEventInviteDelete,
		Title:     "Invite Deleted",
		Fields: []LogField{
			{Name: "Code", Value: inv.Code, Inline: true},
			{Name: "Channel", Value: formatChannelRef(client, inv.ChannelID), Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnGuildEmojisUpdate diffs emojis by ID against StateCache (seeding silently on miss).
func (s *Service) OnGuildEmojisUpdate(ctx context.Context, client bot.DiscordClient, e *discordgo.GuildEmojisUpdate) {
	if s == nil || s.cache == nil || e == nil || e.GuildID == "" {
		return
	}

	newMap := snapshotMapFromEmojis(e.Emojis)
	oldMap, ok := s.cache.GetEmojis(e.GuildID)
	s.cache.SetEmojis(e.GuildID, newMap)
	if !ok {
		return
	}

	var added, removed, renamed []string
	for id, ne := range newMap {
		oe, exists := oldMap[id]
		if !exists {
			added = append(added, fmt.Sprintf(":%s: (`%s`)", ne.Name, id))
		} else if oe.Name != ne.Name {
			renamed = append(renamed, fmt.Sprintf(":%s: -> :%s: (`%s`)", oe.Name, ne.Name, id))
		}
	}
	for id, oe := range oldMap {
		if _, exists := newMap[id]; !exists {
			removed = append(removed, fmt.Sprintf(":%s: (`%s`)", oe.Name, id))
		}
	}

	if len(added) == 0 && len(removed) == 0 && len(renamed) == 0 {
		return
	}

	sort.Strings(added)
	sort.Strings(removed)
	sort.Strings(renamed)

	var fields []LogField
	if len(added) > 0 {
		fields = append(fields, LogField{Name: "Added", Value: strings.Join(added, ", "), Inline: false})
	}
	if len(removed) > 0 {
		fields = append(fields, LogField{Name: "Removed", Value: strings.Join(removed, ", "), Inline: false})
	}
	if len(renamed) > 0 {
		fields = append(fields, LogField{Name: "Renamed", Value: strings.Join(renamed, ", "), Inline: false})
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   e.GuildID,
		EventType: store.LogEventEmojiUpdate,
		Title:     "Server Emojis Updated",
		Fields:    fields,
		Timestamp: time.Now().UTC(),
	})
}

// --- Snapshot & Formatting Helpers ---

func snapshotFromMember(guildID string, m *discordgo.Member, tag *ServerTag) MemberSnapshot {
	snap := MemberSnapshot{
		UserID:      m.User.ID,
		GuildID:     guildID,
		Nick:        m.Nick,
		GuildAvatar: m.Avatar,
		UserAvatar:  m.User.Avatar,
		Username:    m.User.Username,
		GlobalName:  m.User.GlobalName,
		Roles:       slices.Clone(m.Roles),
	}
	if tag != nil {
		snap.ServerTag = *tag
	}
	return snap
}

func snapshotFromPresence(p *discordgo.Presence, prev PresenceSnapshot) PresenceSnapshot {
	snap := PresenceSnapshot{
		Status: string(p.Status),
	}
	if snap.Status == "" {
		snap.Status = prev.Status
	}

	for _, act := range p.Activities {
		if act == nil {
			continue
		}
		switch act.Type {
		case discordgo.ActivityTypeListening:
			if snap.MusicKey == "" {
				snap.MusicKey = fmt.Sprintf("%s|%s|%s|%s", act.Name, act.Details, act.State, act.Assets.LargeText)
				snap.MusicDisplay = formatMusicActivity(act)
			}
		case discordgo.ActivityTypeGame, discordgo.ActivityTypeStreaming, discordgo.ActivityTypeWatching, discordgo.ActivityTypeCompeting:
			if snap.GameKey == "" {
				snap.GameKey = fmt.Sprintf("%d|%s|%s|%s", act.Type, act.Name, act.Details, act.State)
				snap.GameDisplay = formatGameActivity(act)
			}
		}
	}
	return snap
}

func formatGameActivity(act *discordgo.Activity) string {
	verb := "Playing"
	switch act.Type {
	case discordgo.ActivityTypeStreaming:
		verb = "Streaming"
	case discordgo.ActivityTypeWatching:
		verb = "Watching"
	case discordgo.ActivityTypeCompeting:
		verb = "Competing in"
	}
	base := strings.TrimSpace(verb + " " + act.Name)
	var extra []string
	if strings.TrimSpace(act.Details) != "" {
		extra = append(extra, act.Details)
	}
	if strings.TrimSpace(act.State) != "" {
		extra = append(extra, act.State)
	}
	if len(extra) > 0 {
		return fmt.Sprintf("%s (%s)", base, strings.Join(extra, " — "))
	}
	return base
}

func formatMusicActivity(act *discordgo.Activity) string {
	service := strings.TrimSpace(act.Name)
	if service == "" {
		service = "Listening"
	}
	track := strings.TrimSpace(act.Details)
	artist := strings.TrimSpace(act.State)
	album := strings.TrimSpace(act.Assets.LargeText)

	var detail string
	switch {
	case track != "" && artist != "":
		detail = track + " - " + artist
	case track != "":
		detail = track
	case artist != "":
		detail = artist
	}
	if album != "" && detail != "" {
		detail = fmt.Sprintf("%s (%s)", detail, album)
	}
	if detail != "" {
		return fmt.Sprintf("%s: %s", service, detail)
	}
	return service
}

func snapshotFromVoiceState(vs *discordgo.VoiceState) VoiceSnapshot {
	return VoiceSnapshot{
		ChannelID: vs.ChannelID,
		Mute:      vs.Mute,
		SelfMute:  vs.SelfMute,
		Deaf:      vs.Deaf,
		SelfDeaf:  vs.SelfDeaf,
	}
}

func snapshotFromGuild(g *discordgo.Guild) GuildSnapshot {
	return GuildSnapshot{
		Name:                  g.Name,
		Icon:                  g.Icon,
		Banner:                g.Banner,
		OwnerID:               g.OwnerID,
		AfkChannelID:          g.AfkChannelID,
		AfkTimeout:            g.AfkTimeout,
		SystemChannelID:       g.SystemChannelID,
		RulesChannelID:        g.RulesChannelID,
		VerificationLevel:     g.VerificationLevel,
		ExplicitContentFilter: g.ExplicitContentFilter,
		VanityURLCode:         g.VanityURLCode,
		Description:           g.Description,
		NSFWLevel:             g.NSFWLevel,
	}
}

func snapshotFromChannel(c *discordgo.Channel) ChannelSnapshot {
	overwrites := make([]OverwriteSnapshot, 0, len(c.PermissionOverwrites))
	for _, ow := range c.PermissionOverwrites {
		if ow == nil {
			continue
		}
		overwrites = append(overwrites, OverwriteSnapshot{
			ID:    ow.ID,
			Type:  ow.Type,
			Allow: ow.Allow,
			Deny:  ow.Deny,
		})
	}
	sort.Slice(overwrites, func(i, j int) bool {
		if overwrites[i].Type != overwrites[j].Type {
			return overwrites[i].Type < overwrites[j].Type
		}
		return overwrites[i].ID < overwrites[j].ID
	})
	return ChannelSnapshot{
		ID:                   c.ID,
		GuildID:              c.GuildID,
		Name:                 c.Name,
		Topic:                c.Topic,
		Type:                 c.Type,
		NSFW:                 c.NSFW,
		RateLimitPerUser:     c.RateLimitPerUser,
		Bitrate:              c.Bitrate,
		UserLimit:            c.UserLimit,
		ParentID:             c.ParentID,
		PermissionOverwrites: overwrites,
	}
}

func snapshotFromRole(r *discordgo.Role) RoleSnapshot {
	return RoleSnapshot{
		ID:          r.ID,
		Name:        r.Name,
		Color:       r.Color,
		Hoist:       r.Hoist,
		Mentionable: r.Mentionable,
		Permissions: r.Permissions,
		Position:    r.Position,
	}
}

func snapshotMapFromEmojis(emojis []*discordgo.Emoji) map[string]EmojiSnapshot {
	out := make(map[string]EmojiSnapshot, len(emojis))
	for _, em := range emojis {
		if em == nil || em.ID == "" {
			continue
		}
		out[em.ID] = EmojiSnapshot{
			ID:       em.ID,
			Name:     em.Name,
			Animated: em.Animated,
		}
	}
	return out
}

func cachedMessageFromDiscord(m *discordgo.Message) CachedMessage {
	var authorID, authorTag string
	if m.Author != nil {
		authorID = m.Author.ID
		authorTag = m.Author.String()
	}
	return CachedMessage{
		ID:             m.ID,
		GuildID:        m.GuildID,
		ChannelID:      m.ChannelID,
		AuthorID:       authorID,
		AuthorTag:      authorTag,
		Content:        m.Content,
		AttachmentURLs: attachmentURLs(m.Attachments),
	}
}

func attachmentURLs(attachments []*discordgo.MessageAttachment) []string {
	if len(attachments) == 0 {
		return nil
	}
	urls := make([]string, 0, len(attachments))
	for _, att := range attachments {
		if att == nil {
			continue
		}
		if att.URL != "" {
			urls = append(urls, att.URL)
		} else if att.ProxyURL != "" {
			urls = append(urls, att.ProxyURL)
		} else if att.Filename != "" {
			urls = append(urls, att.Filename)
		}
	}
	return urls
}

func formatMessageContent(content string, attachments []string) string {
	trimmed := strings.TrimSpace(content)
	if len(attachments) == 0 {
		if trimmed == "" {
			return "-"
		}
		return content
	}
	attLine := "Attachments: " + strings.Join(attachments, ", ")
	if trimmed == "" {
		return attLine
	}
	return content + "\n" + attLine
}

func formatUserRef(u *discordgo.User) string {
	if u == nil {
		return "Unknown"
	}
	tag := u.String()
	if tag != "" && tag != "#" {
		return fmt.Sprintf("<@%s> (%s)", u.ID, tag)
	}
	return "<@" + u.ID + ">"
}

func formatCachedAuthor(authorID, authorTag string) string {
	switch {
	case authorID != "" && authorTag != "":
		return fmt.Sprintf("<@%s> (%s)", authorID, authorTag)
	case authorID != "":
		return "<@" + authorID + ">"
	case authorTag != "":
		return authorTag
	default:
		return "(unknown)"
	}
}

func formatChannelRef(client bot.DiscordClient, channelID string) string {
	if channelID == "" {
		return "-"
	}
	if client != nil {
		if name := client.ChannelName(channelID); name != "" {
			return fmt.Sprintf("<#%s> (#%s)", channelID, name)
		}
	}
	return "<#" + channelID + ">"
}

func formatOptionalChannel(channelID string) string {
	if channelID == "" {
		return "(none)"
	}
	return "<#" + channelID + ">"
}

func formatRoleRef(client bot.DiscordClient, guildID, roleID string) string {
	if roleID == "" {
		return "-"
	}
	if client != nil {
		if name := client.RoleName(guildID, roleID); name != "" {
			return fmt.Sprintf("<@&%s> (%s)", roleID, name)
		}
	}
	return "<@&" + roleID + ">"
}

func formatRoleList(client bot.DiscordClient, guildID string, roleIDs []string) string {
	parts := make([]string, 0, len(roleIDs))
	for _, id := range roleIDs {
		parts = append(parts, formatRoleRef(client, guildID, id))
	}
	return strings.Join(parts, ", ")
}

func formatUserNames(username, globalName string) string {
	if globalName != "" && globalName != username {
		return fmt.Sprintf("%s (%s)", username, globalName)
	}
	return valueOrNone(username)
}

func valueOrNone(v string) string {
	if strings.TrimSpace(v) == "" {
		return "(none)"
	}
	return v
}

func firstNonEmpty(a, b string) string {
	if a != "" {
		return a
	}
	return b
}

func userAvatarURL(userID, avatarHash string) string {
	if userID == "" {
		return "(none)"
	}
	u := &discordgo.User{ID: userID, Avatar: avatarHash, Discriminator: "0"}
	return u.AvatarURL("256")
}

func memberEffectiveAvatarURL(guildID, userID, guildAvatar, userAvatar string) string {
	if guildAvatar != "" {
		m := &discordgo.Member{
			GuildID: guildID,
			Avatar:  guildAvatar,
			User:    &discordgo.User{ID: userID, Avatar: userAvatar, Discriminator: "0"},
		}
		return m.AvatarURL("256")
	}
	return userAvatarURL(userID, userAvatar)
}

func diffStringSets(oldItems, newItems []string) (added, removed []string) {
	oldSet := make(map[string]struct{}, len(oldItems))
	for _, item := range oldItems {
		oldSet[item] = struct{}{}
	}
	newSet := make(map[string]struct{}, len(newItems))
	for _, item := range newItems {
		newSet[item] = struct{}{}
	}

	for item := range newSet {
		if _, ok := oldSet[item]; !ok {
			added = append(added, item)
		}
	}
	for item := range oldSet {
		if _, ok := newSet[item]; !ok {
			removed = append(removed, item)
		}
	}
	sort.Strings(added)
	sort.Strings(removed)
	return added, removed
}

func channelTypeLabel(t discordgo.ChannelType) string {
	switch t {
	case discordgo.ChannelTypeGuildText:
		return "Text"
	case discordgo.ChannelTypeGuildVoice:
		return "Voice"
	case discordgo.ChannelTypeGuildCategory:
		return "Category"
	case discordgo.ChannelTypeGuildNews:
		return "Announcement"
	case discordgo.ChannelTypeGuildStageVoice:
		return "Stage"
	case discordgo.ChannelTypeGuildForum:
		return "Forum"
	case discordgo.ChannelTypeGuildMedia:
		return "Media"
	case discordgo.ChannelTypeGuildPublicThread, discordgo.ChannelTypeGuildPrivateThread, discordgo.ChannelTypeGuildNewsThread:
		return "Thread"
	default:
		return fmt.Sprintf("Type(%d)", t)
	}
}
