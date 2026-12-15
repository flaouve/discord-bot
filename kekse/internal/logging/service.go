package logging

import (
	"context"
	"encoding/json"
	"fmt"
	"log/slog"
	"slices"
	"sort"
	"strings"
	"sync"
	"time"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/store"
	"github.com/bwmarrin/discordgo"
)

const (
	dispatcherQueueSize     = 256
	modDispatcherQueueSize  = 128
	channelBackoffThreshold = 3
	channelBackoffDuration  = 30 * time.Second
)

type channelFailure struct {
	count      int
	retryAfter time.Time
}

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

	backoffMu sync.Mutex
	backoff   map[string]channelFailure

	dispMu       sync.RWMutex
	dispStarted  bool
	dispStopping bool
	dispQueue    chan dispatchJob
	modQueue     chan dispatchJob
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
		backoff:   make(map[string]channelFailure),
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
	modQueue := make(chan dispatchJob, modDispatcherQueueSize)
	s.dispStarted = true
	s.dispStopping = false
	s.dispQueue = queue
	s.modQueue = modQueue
	s.dispDone = out
	s.dispMu.Unlock()

	workerDone := make(chan struct{})
	go func() {
		defer close(workerDone)
		q := queue
		mq := modQueue
		for q != nil || mq != nil {
			if mq != nil {
				select {
				case job, ok := <-mq:
					if !ok {
						mq = nil
					} else {
						s.deliverSafe(job)
					}
					continue
				default:
				}
			}
			select {
			case job, ok := <-mq:
				if !ok {
					mq = nil
					continue
				}
				s.deliverSafe(job)
			case job, ok := <-q:
				if !ok {
					q = nil
					continue
				}
				s.deliverSafe(job)
			}
		}
	}()

	go func() {
		defer close(out)
		<-ctx.Done()

		s.dispMu.Lock()
		s.dispStopping = true
		close(modQueue)
		close(queue)
		s.dispMu.Unlock()

		<-workerDone
	}()

	return out
}

// MarkModAction marks a bot-initiated moderation action to deduplicate against gateway ban/timeout events.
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

	chID := logSettings.ResolveChannelForEvent(entry.EventType, guildSettings.ModlogChannelID)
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
	modQueue := s.modQueue
	if started {
		if stopping {
			s.dispMu.RUnlock()
			return
		}
		targetQueue := queue
		if cat == store.LogCatModeration && modQueue != nil {
			targetQueue = modQueue
		}
		if targetQueue != nil {
			select {
			case targetQueue <- job:
			default:
				s.logger.Warn("logging dispatcher queue full; dropping event", "guild_id", entry.GuildID, "event", entry.EventType)
			}
		}
		s.dispMu.RUnlock()
		return
	}
	s.dispMu.RUnlock()

	s.deliverSafe(job)
}

func (s *Service) deliverSafe(job dispatchJob) {
	defer func() {
		if rec := recover(); rec != nil {
			s.logger.Error("panic recovered in logging dispatcher", "panic", rec, "guild_id", job.entry.GuildID, "event", job.entry.EventType)
		}
	}()
	s.deliver(job)
}

func (s *Service) deliver(job dispatchJob) {
	if job.client == nil || job.channelID == "" {
		return
	}
	if s.isChannelBackedOff(job.channelID) {
		return
	}

	var err error
	if job.useEmbed {
		embed := RenderEmbed(job.entry, job.guildSettings)
		_, err = job.client.ChannelMessageSendComplex(job.channelID, &discordgo.MessageSend{
			Embeds:          []*discordgo.MessageEmbed{embed},
			AllowedMentions: &discordgo.MessageAllowedMentions{},
		})
	} else {
		text := RenderPlainText(job.entry)
		_, err = job.client.ChannelMessageSendComplex(job.channelID, &discordgo.MessageSend{
			Content:         text,
			AllowedMentions: &discordgo.MessageAllowedMentions{},
		})
	}

	if err != nil {
		s.recordChannelFailure(job.channelID)
		s.logger.Error("failed to send log message", "guild_id", job.entry.GuildID, "channel_id", job.channelID, "event", job.entry.EventType, "error", err)
		return
	}
	s.resetChannelFailure(job.channelID)
}

func (s *Service) isChannelBackedOff(channelID string) bool {
	s.backoffMu.Lock()
	defer s.backoffMu.Unlock()
	if s.backoff == nil {
		return false
	}
	f, ok := s.backoff[channelID]
	return ok && f.count >= channelBackoffThreshold && time.Now().Before(f.retryAfter)
}

func (s *Service) recordChannelFailure(channelID string) {
	s.backoffMu.Lock()
	defer s.backoffMu.Unlock()
	if s.backoff == nil {
		s.backoff = make(map[string]channelFailure)
	}
	f := s.backoff[channelID]
	f.count++
	if f.count >= channelBackoffThreshold {
		f.retryAfter = time.Now().Add(channelBackoffDuration)
	}
	s.backoff[channelID] = f
}

func (s *Service) resetChannelFailure(channelID string) {
	s.backoffMu.Lock()
	defer s.backoffMu.Unlock()
	if s.backoff != nil {
		delete(s.backoff, channelID)
	}
}

// BindSession registers all gateway handlers for logging and state caching on session.
func BindSession(ctx context.Context, session *discordgo.Session, client bot.DiscordClient, svc *Service) {
	if session == nil || svc == nil {
		return
	}

	// Raw gateway + typed struct handler for events needing primary_guild/clan,
	// partial user field presence, or discordgo v0.29.0 untyped/mismatched event names.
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
		case "MESSAGE_REACTION_REMOVE_EMOJI":
			if ev, ok := ExtractReactionRemoveEmoji(e.RawData); ok {
				svc.OnMessageReactionRemoveEmoji(ctx, client, ev)
			}
		case "STAGE_INSTANCE_CREATE":
			if st := extractStageInstance(e); st != nil {
				svc.OnStageInstanceCreate(ctx, client, &discordgo.StageInstanceEventCreate{StageInstance: st})
			}
		case "STAGE_INSTANCE_UPDATE":
			if st := extractStageInstance(e); st != nil {
				svc.OnStageInstanceUpdate(ctx, client, &discordgo.StageInstanceEventUpdate{StageInstance: st})
			}
		case "STAGE_INSTANCE_DELETE":
			if st := extractStageInstance(e); st != nil {
				svc.OnStageInstanceDelete(ctx, client, &discordgo.StageInstanceEventDelete{StageInstance: st})
			}
		}
	})

	session.AddHandler(func(_ *discordgo.Session, g *discordgo.GuildDelete) {
		if g != nil && !g.Unavailable && g.ID != "" && svc.Cache() != nil {
			svc.Cache().ClearGuild(g.ID)
		}
	})

	// Moderation
	session.AddHandler(func(_ *discordgo.Session, b *discordgo.GuildBanAdd) {
		svc.OnGuildBanAdd(ctx, client, b)
	})
	session.AddHandler(func(_ *discordgo.Session, b *discordgo.GuildBanRemove) {
		svc.OnGuildBanRemove(ctx, client, b)
	})

	// Messages, Reactions, Polls, Pins & Interactions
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
	session.AddHandler(func(_ *discordgo.Session, p *discordgo.ChannelPinsUpdate) {
		svc.OnChannelPinsUpdate(ctx, client, p)
	})
	session.AddHandler(func(_ *discordgo.Session, v *discordgo.MessagePollVoteAdd) {
		svc.OnMessagePollVoteAdd(ctx, client, v)
	})
	session.AddHandler(func(_ *discordgo.Session, v *discordgo.MessagePollVoteRemove) {
		svc.OnMessagePollVoteRemove(ctx, client, v)
	})
	session.AddHandler(func(_ *discordgo.Session, r *discordgo.MessageReactionAdd) {
		svc.OnMessageReactionAdd(ctx, client, r)
	})
	session.AddHandler(func(_ *discordgo.Session, r *discordgo.MessageReactionRemove) {
		svc.OnMessageReactionRemove(ctx, client, r)
	})
	session.AddHandler(func(_ *discordgo.Session, r *discordgo.MessageReactionRemoveAll) {
		svc.OnMessageReactionRemoveAll(ctx, client, r)
	})
	session.AddHandler(func(_ *discordgo.Session, i *discordgo.InteractionCreate) {
		svc.OnInteractionCreate(ctx, client, i)
	})

	// Members, Typing, Voice & Stage
	session.AddHandler(func(_ *discordgo.Session, m *discordgo.GuildMemberRemove) {
		svc.OnGuildMemberRemove(ctx, client, m)
	})
	session.AddHandler(func(_ *discordgo.Session, t *discordgo.TypingStart) {
		svc.OnTypingStart(ctx, client, t)
	})
	session.AddHandler(func(_ *discordgo.Session, v *discordgo.VoiceStateUpdate) {
		svc.OnVoiceStateUpdate(ctx, client, v)
	})

	// Server, Channels, Threads, Roles, Invites & Expressions
	session.AddHandler(func(_ *discordgo.Session, g *discordgo.GuildUpdate) {
		svc.OnGuildUpdate(ctx, client, g)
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
	session.AddHandler(func(_ *discordgo.Session, t *discordgo.ThreadCreate) {
		svc.OnThreadCreate(ctx, client, t)
	})
	session.AddHandler(func(_ *discordgo.Session, t *discordgo.ThreadUpdate) {
		svc.OnThreadUpdate(ctx, client, t)
	})
	session.AddHandler(func(_ *discordgo.Session, t *discordgo.ThreadDelete) {
		svc.OnThreadDelete(ctx, client, t)
	})
	session.AddHandler(func(_ *discordgo.Session, t *discordgo.ThreadListSync) {
		svc.OnThreadListSync(ctx, client, t)
	})
	session.AddHandler(func(_ *discordgo.Session, t *discordgo.ThreadMembersUpdate) {
		svc.OnThreadMembersUpdate(ctx, client, t)
	})
	session.AddHandler(func(_ *discordgo.Session, t *discordgo.ThreadMemberUpdate) {
		svc.OnThreadMemberUpdate(ctx, client, t)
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
	session.AddHandler(func(_ *discordgo.Session, st *discordgo.GuildStickersUpdate) {
		svc.OnGuildStickersUpdate(ctx, client, st)
	})

	// Scheduled Events
	session.AddHandler(func(_ *discordgo.Session, ev *discordgo.GuildScheduledEventCreate) {
		svc.OnGuildScheduledEventCreate(ctx, client, ev)
	})
	session.AddHandler(func(_ *discordgo.Session, ev *discordgo.GuildScheduledEventUpdate) {
		svc.OnGuildScheduledEventUpdate(ctx, client, ev)
	})
	session.AddHandler(func(_ *discordgo.Session, ev *discordgo.GuildScheduledEventDelete) {
		svc.OnGuildScheduledEventDelete(ctx, client, ev)
	})
	session.AddHandler(func(_ *discordgo.Session, ev *discordgo.GuildScheduledEventUserAdd) {
		svc.OnGuildScheduledEventUserAdd(ctx, client, ev)
	})
	session.AddHandler(func(_ *discordgo.Session, ev *discordgo.GuildScheduledEventUserRemove) {
		svc.OnGuildScheduledEventUserRemove(ctx, client, ev)
	})

	// AutoMod
	session.AddHandler(func(_ *discordgo.Session, r *discordgo.AutoModerationRuleCreate) {
		svc.OnAutoModRuleCreate(ctx, client, r)
	})
	session.AddHandler(func(_ *discordgo.Session, r *discordgo.AutoModerationRuleUpdate) {
		svc.OnAutoModRuleUpdate(ctx, client, r)
	})
	session.AddHandler(func(_ *discordgo.Session, r *discordgo.AutoModerationRuleDelete) {
		svc.OnAutoModRuleDelete(ctx, client, r)
	})
	session.AddHandler(func(_ *discordgo.Session, e *discordgo.AutoModerationActionExecution) {
		svc.OnAutoModActionExecution(ctx, client, e)
	})

	// Webhooks, Integrations, Audit Log & Command Permissions
	session.AddHandler(func(_ *discordgo.Session, w *discordgo.WebhooksUpdate) {
		svc.OnWebhooksUpdate(ctx, client, w)
	})
	session.AddHandler(func(_ *discordgo.Session, i *discordgo.GuildIntegrationsUpdate) {
		svc.OnGuildIntegrationsUpdate(ctx, client, i)
	})
	session.AddHandler(func(_ *discordgo.Session, i *discordgo.IntegrationCreate) {
		svc.OnIntegrationCreate(ctx, client, i)
	})
	session.AddHandler(func(_ *discordgo.Session, i *discordgo.IntegrationUpdate) {
		svc.OnIntegrationUpdate(ctx, client, i)
	})
	session.AddHandler(func(_ *discordgo.Session, i *discordgo.IntegrationDelete) {
		svc.OnIntegrationDelete(ctx, client, i)
	})
	session.AddHandler(func(_ *discordgo.Session, a *discordgo.GuildAuditLogEntryCreate) {
		svc.OnGuildAuditLogEntryCreate(ctx, client, a)
	})
	session.AddHandler(func(_ *discordgo.Session, p *discordgo.ApplicationCommandPermissionsUpdate) {
		svc.OnApplicationCommandPermissionsUpdate(ctx, client, p)
	})
}

func extractStageInstance(e *discordgo.Event) *discordgo.StageInstance {
	if e == nil {
		return nil
	}
	switch v := e.Struct.(type) {
	case *discordgo.StageInstanceEventCreate:
		if v != nil && v.StageInstance != nil {
			return v.StageInstance
		}
	case *discordgo.StageInstanceEventUpdate:
		if v != nil && v.StageInstance != nil {
			return v.StageInstance
		}
	case *discordgo.StageInstanceEventDelete:
		if v != nil && v.StageInstance != nil {
			return v.StageInstance
		}
	case *discordgo.StageInstance:
		if v != nil {
			return v
		}
	}
	if isJSONNullOrEmpty(e.RawData) {
		return nil
	}
	var st discordgo.StageInstance
	if err := json.Unmarshal(e.RawData, &st); err != nil || st.ID == "" {
		return nil
	}
	return &st
}

// --- Guild Seeding Handlers ---

// OnGuildCreate silently seeds guild, channel, thread, role, emoji, sticker, stage, voice, member, and presence caches.
func (s *Service) OnGuildCreate(_ context.Context, _ bot.DiscordClient, g *discordgo.GuildCreate, rawTags map[string]ServerTag) {
	if s == nil || s.cache == nil || g == nil || g.Guild == nil || g.ID == "" || g.Unavailable {
		return
	}

	s.cache.ClearGuild(g.ID)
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
	s.cache.SetStickers(g.ID, snapshotMapFromStickers(g.Stickers))

	for _, st := range g.StageInstances {
		if st == nil || st.ID == "" {
			continue
		}
		if st.GuildID == "" {
			st.GuildID = g.ID
		}
		s.cache.SetStage(snapshotFromStage(st))
	}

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

// OnThreadListSync silently seeds synced thread snapshots without emitting logs.
func (s *Service) OnThreadListSync(_ context.Context, _ bot.DiscordClient, t *discordgo.ThreadListSync) {
	if s == nil || s.cache == nil || t == nil || t.GuildID == "" {
		return
	}
	for _, th := range t.Threads {
		if th == nil || th.ID == "" {
			continue
		}
		if th.GuildID == "" {
			th.GuildID = t.GuildID
		}
		s.cache.SetChannel(snapshotFromChannel(th))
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
		Pending:     m.Pending,
	}
	if m.PremiumSince != nil {
		snap.BoostSince = m.PremiumSince.UTC()
	}
	if m.CommunicationDisabledUntil != nil {
		snap.TimeoutUntil = m.CommunicationDisabledUntil.UTC()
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

	if p.Status == "" && p.ClientStatus == (discordgo.ClientStatus{}) {
		if prev.ClientStatusKey != "" {
			snap.ClientStatusKey = prev.ClientStatusKey
			snap.ClientStatusDisplay = prev.ClientStatusDisplay
		} else {
			snap.ClientStatusKey, snap.ClientStatusDisplay = formatClientStatus(discordgo.ClientStatus{})
		}
	} else {
		snap.ClientStatusKey, snap.ClientStatusDisplay = formatClientStatus(p.ClientStatus)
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
		case discordgo.ActivityTypeCustom:
			if snap.CustomStatusKey == "" {
				display := formatCustomStatus(act)
				if display != "" {
					snap.CustomStatusKey = fmt.Sprintf("%s|%s|%s", act.Emoji.ID, act.Emoji.Name, act.State)
					snap.CustomStatusDisplay = display
				}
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

func formatClientStatus(cs discordgo.ClientStatus) (key, display string) {
	d := firstNonEmpty(string(cs.Desktop), string(discordgo.StatusOffline))
	m := firstNonEmpty(string(cs.Mobile), string(discordgo.StatusOffline))
	w := firstNonEmpty(string(cs.Web), string(discordgo.StatusOffline))
	key = fmt.Sprintf("desktop:%s|mobile:%s|web:%s", d, m, w)
	display = fmt.Sprintf("Desktop: %s, Mobile: %s, Web: %s", d, m, w)
	return key, display
}

func formatCustomStatus(act *discordgo.Activity) string {
	var parts []string
	if act.Emoji.ID != "" && act.Emoji.Name != "" {
		if act.Emoji.Animated {
			parts = append(parts, fmt.Sprintf("<a:%s:%s>", act.Emoji.Name, act.Emoji.ID))
		} else {
			parts = append(parts, fmt.Sprintf("<:%s:%s>", act.Emoji.Name, act.Emoji.ID))
		}
	} else if strings.TrimSpace(act.Emoji.Name) != "" {
		parts = append(parts, strings.TrimSpace(act.Emoji.Name))
	}
	if strings.TrimSpace(act.State) != "" {
		parts = append(parts, strings.TrimSpace(act.State))
	}
	return strings.Join(parts, " ")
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
		ChannelID:  vs.ChannelID,
		Mute:       vs.Mute,
		SelfMute:   vs.SelfMute,
		Deaf:       vs.Deaf,
		SelfDeaf:   vs.SelfDeaf,
		SelfStream: vs.SelfStream,
		SelfVideo:  vs.SelfVideo,
		Suppress:   vs.Suppress,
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
	snap := ChannelSnapshot{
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
		AppliedTags:          slices.Clone(c.AppliedTags),
	}
	if c.ThreadMetadata != nil {
		snap.Archived = c.ThreadMetadata.Archived
		snap.Locked = c.ThreadMetadata.Locked
		snap.AutoArchiveDuration = c.ThreadMetadata.AutoArchiveDuration
		snap.Invitable = c.ThreadMetadata.Invitable
	}
	return snap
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

func snapshotMapFromStickers(stickers []*discordgo.Sticker) map[string]StickerSnapshot {
	out := make(map[string]StickerSnapshot, len(stickers))
	for _, st := range stickers {
		if st == nil || st.ID == "" {
			continue
		}
		out[st.ID] = StickerSnapshot{
			ID:          st.ID,
			Name:        st.Name,
			Description: st.Description,
			Tags:        st.Tags,
			FormatType:  st.FormatType,
			Available:   st.Available,
		}
	}
	return out
}

func snapshotFromStage(st *discordgo.StageInstance) StageSnapshot {
	return StageSnapshot{
		ID:                    st.ID,
		GuildID:               st.GuildID,
		ChannelID:             st.ChannelID,
		Topic:                 st.Topic,
		PrivacyLevel:          st.PrivacyLevel,
		DiscoverableDisabled:  st.DiscoverableDisabled,
		GuildScheduledEventID: st.GuildScheduledEventID,
	}
}

func snapshotFromScheduledEvent(ev *discordgo.GuildScheduledEvent) ScheduledEventSnapshot {
	snap := ScheduledEventSnapshot{
		ID:                 ev.ID,
		GuildID:            ev.GuildID,
		ChannelID:          ev.ChannelID,
		Name:               ev.Name,
		Description:        ev.Description,
		ScheduledStartTime: ev.ScheduledStartTime.UTC(),
		PrivacyLevel:       ev.PrivacyLevel,
		Status:             ev.Status,
		EntityType:         ev.EntityType,
		Location:           ev.EntityMetadata.Location,
	}
	if ev.ScheduledEndTime != nil {
		snap.ScheduledEndTime = ev.ScheduledEndTime.UTC()
	}
	return snap
}

func snapshotFromAutoModRule(r *discordgo.AutoModerationRule) AutoModRuleSnapshot {
	snap := AutoModRuleSnapshot{
		ID:          r.ID,
		GuildID:     r.GuildID,
		Name:        r.Name,
		EventType:   r.EventType,
		TriggerType: r.TriggerType,
		ActionCount: len(r.Actions),
	}
	if r.Enabled != nil {
		snap.Enabled = *r.Enabled
	}
	if r.ExemptRoles != nil {
		snap.ExemptRoles = slices.Clone(*r.ExemptRoles)
		sort.Strings(snap.ExemptRoles)
	}
	if r.ExemptChannels != nil {
		snap.ExemptChannels = slices.Clone(*r.ExemptChannels)
		sort.Strings(snap.ExemptChannels)
	}
	return snap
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

func formatOptionalUser(userID string) string {
	if userID == "" {
		return "(unknown)"
	}
	return "<@" + userID + ">"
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
