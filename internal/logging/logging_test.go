package logging_test

import (
	"context"
	"encoding/json"
	"fmt"
	"strings"
	"sync"
	"testing"
	"time"

	"alpha-bot/internal/bot"
	"alpha-bot/internal/logging"
	"alpha-bot/internal/store"
	"github.com/bwmarrin/discordgo"
)

type sentEmbed struct {
	channelID string
	embed     *discordgo.MessageEmbed
}

type sentMessage struct {
	channelID string
	content   string
}

type fakeClient struct {
	mu           sync.Mutex
	botUserID    string
	channelNames map[string]string
	roleNames    map[string]string
	embeds       []sentEmbed
	messages     []sentMessage
}

func (f *fakeClient) BotUserID() string {
	return f.botUserID
}

func (f *fakeClient) GuildName(string) string {
	return "Test Guild"
}

func (f *fakeClient) ChannelName(channelID string) string {
	if f.channelNames == nil {
		return ""
	}
	return f.channelNames[channelID]
}

func (f *fakeClient) RoleName(guildID, roleID string) string {
	if f.roleNames == nil {
		return ""
	}
	return f.roleNames[guildID+":"+roleID]
}

func (f *fakeClient) InteractionRespond(*discordgo.Interaction, *discordgo.InteractionResponse) error {
	return nil
}

func (f *fakeClient) ChannelMessageSend(channelID, content string) (*discordgo.Message, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.messages = append(f.messages, sentMessage{channelID: channelID, content: content})
	return &discordgo.Message{}, nil
}

func (f *fakeClient) ChannelMessageSendEmbed(channelID string, embed *discordgo.MessageEmbed) (*discordgo.Message, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.embeds = append(f.embeds, sentEmbed{channelID: channelID, embed: embed})
	return &discordgo.Message{}, nil
}

func (f *fakeClient) ChannelMessageSendComplex(string, *discordgo.MessageSend) (*discordgo.Message, error) {
	return &discordgo.Message{}, nil
}

func (f *fakeClient) GuildBanCreateWithReason(string, string, string, int) error {
	return nil
}

func (f *fakeClient) GuildBanDelete(string, string) error {
	return nil
}

func (f *fakeClient) GuildMemberDeleteWithReason(string, string, string) error {
	return nil
}

func (f *fakeClient) GuildMemberTimeout(string, string, *time.Time) error {
	return nil
}

func (f *fakeClient) GuildMemberRoleAdd(string, string, string) error {
	return nil
}

func (f *fakeClient) GuildMemberRoleRemove(string, string, string) error {
	return nil
}

func (f *fakeClient) MemberHasRole(string, string, string) (bool, error) {
	return false, nil
}

func (f *fakeClient) GuildMemberNickname(string, string, string) error {
	return nil
}

func (f *fakeClient) snapshotEmbeds() []sentEmbed {
	f.mu.Lock()
	defer f.mu.Unlock()
	out := make([]sentEmbed, len(f.embeds))
	copy(out, f.embeds)
	return out
}

func (f *fakeClient) snapshotMessages() []sentMessage {
	f.mu.Lock()
	defer f.mu.Unlock()
	out := make([]sentMessage, len(f.messages))
	copy(out, f.messages)
	return out
}

func (f *fakeClient) reset() {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.embeds = nil
	f.messages = nil
}

type testEnv struct {
	ctx       context.Context
	logs      *store.LogRepo
	guilds    *store.GuildRepo
	timedBans *store.TimedBanRepo
	svc       *logging.Service
	client    *fakeClient
}

func setupEnv(t *testing.T, withTimedBans bool) *testEnv {
	t.Helper()
	db, err := store.Open(":memory:")
	if err != nil {
		t.Fatalf("store.Open failed: %v", err)
	}
	t.Cleanup(func() { _ = db.Close() })

	ctx := context.Background()
	if err := store.Migrate(ctx, db); err != nil {
		t.Fatalf("store.Migrate failed: %v", err)
	}

	logs := store.NewLogRepo(db)
	guilds := store.NewGuildRepo(db)
	var timedBans *store.TimedBanRepo
	if withTimedBans {
		timedBans = store.NewTimedBanRepo(db)
	}

	svc := logging.NewService(logs, guilds, timedBans)
	client := &fakeClient{
		botUserID: "bot-1",
		channelNames: map[string]string{
			"ch-1": "general",
			"vc-1": "Lounge",
			"vc-2": "Gaming",
		},
		roleNames: map[string]string{
			"g1:r1": "Member",
			"g1:r2": "VIP",
		},
	}

	return &testEnv{
		ctx:       ctx,
		logs:      logs,
		guilds:    guilds,
		timedBans: timedBans,
		svc:       svc,
		client:    client,
	}
}

func enableAllCategories(t *testing.T, env *testEnv, guildID, channelID string) {
	t.Helper()
	if err := env.logs.SetSingleChannel(env.ctx, guildID, channelID); err != nil {
		t.Fatalf("SetSingleChannel failed: %v", err)
	}
	for _, cat := range store.AllCategories() {
		if err := env.logs.SetCategoryEnabled(env.ctx, guildID, cat, true); err != nil {
			t.Fatalf("SetCategoryEnabled(%s) failed: %v", cat, err)
		}
	}
}

func TestDefaultEnabledModerationOnlyAndDisabledCategoriesProduceZeroCalls(t *testing.T) {
	env := setupEnv(t, false)
	// Configure single channel without enabling any non-moderation categories.
	if err := env.logs.SetSingleChannel(env.ctx, "g1", "log-ch"); err != nil {
		t.Fatalf("SetSingleChannel failed: %v", err)
	}

	// Moderation IS enabled by default.
	env.svc.LogModeration(env.ctx, env.client, bot.ModAuditEntry{
		GuildID:     "g1",
		EventType:   string(store.LogEventModWarn),
		Action:      "Warn",
		TargetID:    "u1",
		ModeratorID: "m1",
		Reason:      "Rule #1",
	})
	if embeds := env.client.snapshotEmbeds(); len(embeds) != 1 || embeds[0].channelID != "log-ch" {
		t.Fatalf("expected 1 moderation embed to log-ch, got %+v", embeds)
	}
	env.client.reset()

	// Seed baselines for non-moderation categories.
	env.svc.OnGuildCreate(env.ctx, env.client, &discordgo.GuildCreate{
		Guild: &discordgo.Guild{
			ID:   "g1",
			Name: "Alpha",
			Roles: []*discordgo.Role{
				{ID: "r1", Name: "Member"},
			},
			Channels: []*discordgo.Channel{
				{ID: "ch-1", GuildID: "g1", Name: "general"},
			},
			Emojis: []*discordgo.Emoji{
				{ID: "e1", Name: "wave"},
			},
			Members: []*discordgo.Member{
				{GuildID: "g1", User: &discordgo.User{ID: "u1", Username: "alice", Discriminator: "0"}},
			},
		},
	}, nil)

	// Trigger events across all 6 disabled categories (messages, member, presence, typing, voice, server).
	env.svc.OnMessageCreate(env.ctx, env.client, &discordgo.MessageCreate{
		Message: &discordgo.Message{ID: "msg1", GuildID: "g1", ChannelID: "ch-1", Author: &discordgo.User{ID: "u1"}, Content: "hi"},
	})
	env.svc.OnMessageUpdate(env.ctx, env.client, &discordgo.MessageUpdate{
		Message: &discordgo.Message{ID: "msg1", GuildID: "g1", ChannelID: "ch-1", Author: &discordgo.User{ID: "u1"}, Content: "edited"},
	})
	env.svc.OnMessageDelete(env.ctx, env.client, &discordgo.MessageDelete{
		Message: &discordgo.Message{ID: "msg1", GuildID: "g1", ChannelID: "ch-1"},
	})
	env.svc.OnGuildMemberAdd(env.ctx, env.client, &discordgo.GuildMemberAdd{
		Member: &discordgo.Member{GuildID: "g1", User: &discordgo.User{ID: "u2", Username: "bob"}},
	}, nil)
	env.svc.OnPresenceUpdate(env.ctx, env.client, &discordgo.PresenceUpdate{
		GuildID:  "g1",
		Presence: discordgo.Presence{User: &discordgo.User{ID: "u1"}, Status: discordgo.StatusOnline},
	})
	env.svc.OnTypingStart(env.ctx, env.client, &discordgo.TypingStart{GuildID: "g1", ChannelID: "ch-1", UserID: "u1"})
	env.svc.OnVoiceStateUpdate(env.ctx, env.client, &discordgo.VoiceStateUpdate{
		VoiceState: &discordgo.VoiceState{GuildID: "g1", ChannelID: "vc-1", UserID: "u1"},
	})
	env.svc.OnChannelCreate(env.ctx, env.client, &discordgo.ChannelCreate{
		Channel: &discordgo.Channel{ID: "ch-2", GuildID: "g1", Name: "chat"},
	})
	env.svc.OnInviteCreate(env.ctx, env.client, &discordgo.InviteCreate{
		GuildID:   "g1",
		ChannelID: "ch-1",
		Invite:    &discordgo.Invite{Code: "abc123"},
	})

	if embeds := env.client.snapshotEmbeds(); len(embeds) != 0 {
		t.Fatalf("expected 0 embeds for default-disabled categories, got %d", len(embeds))
	}
	if msgs := env.client.snapshotMessages(); len(msgs) != 0 {
		t.Fatalf("expected 0 messages for default-disabled categories, got %d", len(msgs))
	}
}

func TestModerationEventsAndBanDedupWithTimedBanCleanup(t *testing.T) {
	env := setupEnv(t, true)
	if err := env.guilds.Upsert(env.ctx, store.GuildSettings{
		GuildID:         "g1",
		ModlogChannelID: "legacy-modlog",
		EmbedColor:      "#FF0000",
		EmbedFooter:     "Alpha Mod",
		ModlogTitle:     "Audit ({action})",
	}); err != nil {
		t.Fatalf("guilds.Upsert failed: %v", err)
	}

	// All 6 moderation event types via LogModeration.
	for _, tc := range []struct {
		ev     store.LogEventType
		action string
	}{
		{store.LogEventModBan, "Ban"},
		{store.LogEventModUnban, "Unban"},
		{store.LogEventModKick, "Kick"},
		{store.LogEventModTimeout, "Timeout"},
		{store.LogEventModUntimeout, "Untimeout"},
		{store.LogEventModWarn, "Warn"},
	} {
		env.svc.LogModeration(env.ctx, env.client, bot.ModAuditEntry{
			GuildID:     "g1",
			EventType:   string(tc.ev),
			Action:      tc.action,
			TargetID:    "u1",
			ModeratorID: "mod1",
			Reason:      "test reason",
			Details:     "extra",
		})
	}
	embeds := env.client.snapshotEmbeds()
	if len(embeds) != 6 {
		t.Fatalf("expected 6 moderation embeds, got %d", len(embeds))
	}
	if embeds[0].channelID != "legacy-modlog" || embeds[0].embed.Title != "Audit (Ban)" || embeds[0].embed.Color != 0xFF0000 {
		t.Fatalf("unexpected themed modlog embed: %+v", embeds[0].embed)
	}
	env.client.reset()

	// Bot-initiated ban dedup: MarkModAction suppresses OnGuildBanAdd.
	env.svc.MarkModAction("g1", "u1", "ban")
	env.svc.OnGuildBanAdd(env.ctx, env.client, &discordgo.GuildBanAdd{GuildID: "g1", User: &discordgo.User{ID: "u1"}})
	if len(env.client.snapshotEmbeds()) != 0 {
		t.Fatal("expected MarkModAction('ban') to suppress OnGuildBanAdd")
	}

	// ClearModAction allows subsequent OnGuildBanAdd to log as external Discord UI action.
	env.svc.MarkModAction("g1", "u2", "ban")
	env.svc.ClearModAction("g1", "u2", "ban")
	env.svc.OnGuildBanAdd(env.ctx, env.client, &discordgo.GuildBanAdd{GuildID: "g1", User: &discordgo.User{ID: "u2"}})
	if embeds := env.client.snapshotEmbeds(); len(embeds) != 1 || !strings.Contains(embeds[0].embed.Fields[2].Value, "Unknown (Discord UI)") {
		t.Fatalf("expected external ban log after ClearModAction, got %+v", embeds)
	}
	env.client.reset()

	// Seed a pending timed ban row and verify OnGuildBanRemove cleans it up and deduplicates when marked.
	if err := env.timedBans.Upsert(env.ctx, store.TimedBan{
		GuildID:     "g1",
		UserID:      "u1",
		ModeratorID: "mod1",
		Reason:      "spam",
		ExpiresAt:   time.Now().Add(time.Hour),
	}); err != nil {
		t.Fatalf("timedBans.Upsert failed: %v", err)
	}
	env.svc.MarkModAction("g1", "u1", "unban")
	env.svc.OnGuildBanRemove(env.ctx, env.client, &discordgo.GuildBanRemove{GuildID: "g1", User: &discordgo.User{ID: "u1"}})
	if len(env.client.snapshotEmbeds()) != 0 {
		t.Fatal("expected MarkModAction('unban') to suppress OnGuildBanRemove")
	}
	if _, found, err := env.timedBans.Get(env.ctx, "g1", "u1"); err != nil || found {
		t.Fatalf("expected timed ban row to be deleted on GuildBanRemove, found=%v err=%v", found, err)
	}

	// External unban without MarkModAction emits mod_unban.
	env.svc.OnGuildBanRemove(env.ctx, env.client, &discordgo.GuildBanRemove{GuildID: "g1", User: &discordgo.User{ID: "u3"}})
	if embeds := env.client.snapshotEmbeds(); len(embeds) != 1 || embeds[0].embed.Fields[0].Value != "Unban" {
		t.Fatalf("expected external unban log, got %+v", embeds)
	}
}

func TestMessageEventsGuardsAndFIFOCacheEviction(t *testing.T) {
	env := setupEnv(t, false)
	enableAllCategories(t, env, "g1", "msg-ch")

	// 1. Uncached MessageUpdate with EditedTimestamp == nil (link-preview unfurl) must NOT log.
	env.svc.OnMessageUpdate(env.ctx, env.client, &discordgo.MessageUpdate{
		Message: &discordgo.Message{
			ID:        "uncached-1",
			GuildID:   "g1",
			ChannelID: "ch-1",
			Author:    &discordgo.User{ID: "u1", Username: "alice", Discriminator: "0"},
			Content:   "https://example.com",
		},
	})
	if len(env.client.snapshotEmbeds()) != 0 {
		t.Fatal("expected uncached MessageUpdate with EditedTimestamp==nil to be ignored")
	}

	// 2. Uncached MessageUpdate with EditedTimestamp != nil DOES log with Before="(not cached)".
	editedAt := time.Now().UTC()
	env.svc.OnMessageUpdate(env.ctx, env.client, &discordgo.MessageUpdate{
		Message: &discordgo.Message{
			ID:              "uncached-2",
			GuildID:         "g1",
			ChannelID:       "ch-1",
			Author:          &discordgo.User{ID: "u1", Username: "alice", Discriminator: "0"},
			Content:         "edited uncached",
			EditedTimestamp: &editedAt,
		},
	})
	embeds := env.client.snapshotEmbeds()
	if len(embeds) != 1 || embeds[0].embed.Fields[3].Value != "(not cached)" || embeds[0].embed.Fields[4].Value != "edited uncached" {
		t.Fatalf("unexpected uncached edit log: %+v", embeds)
	}
	env.client.reset()

	// 3. Cached message: unfurl-only update (EditedTimestamp==nil and unchanged content/attachments) ignored; real edit logged.
	env.svc.OnMessageCreate(env.ctx, env.client, &discordgo.MessageCreate{
		Message: &discordgo.Message{
			ID:        "m1",
			GuildID:   "g1",
			ChannelID: "ch-1",
			Author:    &discordgo.User{ID: "u1", Username: "alice", Discriminator: "0"},
			Content:   "hello world",
		},
	})
	env.svc.OnMessageUpdate(env.ctx, env.client, &discordgo.MessageUpdate{
		Message: &discordgo.Message{
			ID:        "m1",
			GuildID:   "g1",
			ChannelID: "ch-1",
			Author:    &discordgo.User{ID: "u1", Username: "alice", Discriminator: "0"},
			Content:   "hello world",
		},
	})
	if len(env.client.snapshotEmbeds()) != 0 {
		t.Fatal("expected cached unchanged unfurl update to be ignored")
	}

	env.svc.OnMessageUpdate(env.ctx, env.client, &discordgo.MessageUpdate{
		Message: &discordgo.Message{
			ID:              "m1",
			GuildID:         "g1",
			ChannelID:       "ch-1",
			Author:          &discordgo.User{ID: "u1", Username: "alice", Discriminator: "0"},
			Content:         "hello edited",
			EditedTimestamp: &editedAt,
		},
	})
	embeds = env.client.snapshotEmbeds()
	if len(embeds) != 1 || embeds[0].embed.Fields[3].Value != "hello world" || embeds[0].embed.Fields[4].Value != "hello edited" {
		t.Fatalf("unexpected cached edit log: %+v", embeds)
	}
	env.client.reset()

	// 4. Bot-self messages are ignored on update and delete.
	env.svc.OnMessageCreate(env.ctx, env.client, &discordgo.MessageCreate{
		Message: &discordgo.Message{
			ID:        "bot-msg",
			GuildID:   "g1",
			ChannelID: "ch-1",
			Author:    &discordgo.User{ID: "bot-1", Username: "bot"},
			Content:   "bot log",
		},
	})
	env.svc.OnMessageUpdate(env.ctx, env.client, &discordgo.MessageUpdate{
		Message: &discordgo.Message{
			ID:              "bot-msg",
			GuildID:         "g1",
			ChannelID:       "ch-1",
			Author:          &discordgo.User{ID: "bot-1"},
			Content:         "bot edited",
			EditedTimestamp: &editedAt,
		},
	})
	env.svc.OnMessageDelete(env.ctx, env.client, &discordgo.MessageDelete{
		Message: &discordgo.Message{ID: "bot-msg", GuildID: "g1", ChannelID: "ch-1"},
	})
	if len(env.client.snapshotEmbeds()) != 0 {
		t.Fatal("expected bot self message update/delete to be ignored")
	}

	// 5. Message delete (cached) + bulk delete (bounded preview).
	env.svc.OnMessageDelete(env.ctx, env.client, &discordgo.MessageDelete{
		Message: &discordgo.Message{ID: "m1", GuildID: "g1", ChannelID: "ch-1"},
	})
	embeds = env.client.snapshotEmbeds()
	if len(embeds) != 1 || embeds[0].embed.Title != "Message Deleted" || embeds[0].embed.Fields[3].Value != "hello edited" {
		t.Fatalf("unexpected message delete log: %+v", embeds)
	}
	env.client.reset()

	// Bulk delete with 15 short messages -> capped at 10 snippets + "...and 5 more".
	shortIDs := make([]string, 0, 15)
	for i := 0; i < 15; i++ {
		id := fmt.Sprintf("short-bulk-%d", i)
		shortIDs = append(shortIDs, id)
		env.svc.OnMessageCreate(env.ctx, env.client, &discordgo.MessageCreate{
			Message: &discordgo.Message{
				ID:        id,
				GuildID:   "g1",
				ChannelID: "ch-1",
				Author:    &discordgo.User{ID: "u1", Username: "alice", Discriminator: "0"},
				Content:   fmt.Sprintf("msg %d", i),
			},
		})
	}
	env.svc.OnMessageDeleteBulk(env.ctx, env.client, &discordgo.MessageDeleteBulk{
		GuildID:   "g1",
		ChannelID: "ch-1",
		Messages:  shortIDs,
	})
	embeds = env.client.snapshotEmbeds()
	if len(embeds) != 1 || embeds[0].embed.Title != "Bulk Message Delete" {
		t.Fatalf("unexpected short bulk delete embed: %+v", embeds)
	}
	shortPreview := embeds[0].embed.Fields[2].Value
	if !strings.Contains(shortPreview, "...and 5 more") {
		t.Fatalf("expected '...and 5 more' suffix in short bulk delete preview, got %q", shortPreview)
	}
	env.client.reset()

	// Bulk delete with 15 long messages (>120 chars each) stays bounded <= 1024 chars total.
	ids := make([]string, 0, 15)
	longBody := strings.Repeat("x", 200)
	for i := 0; i < 15; i++ {
		id := fmt.Sprintf("bulk-%d", i)
		ids = append(ids, id)
		env.svc.OnMessageCreate(env.ctx, env.client, &discordgo.MessageCreate{
			Message: &discordgo.Message{
				ID:        id,
				GuildID:   "g1",
				ChannelID: "ch-1",
				Author:    &discordgo.User{ID: "u1", Username: "alice", Discriminator: "0"},
				Content:   longBody,
			},
		})
	}
	env.svc.OnMessageDeleteBulk(env.ctx, env.client, &discordgo.MessageDeleteBulk{
		GuildID:   "g1",
		ChannelID: "ch-1",
		Messages:  ids,
	})
	embeds = env.client.snapshotEmbeds()
	if len(embeds) != 1 || embeds[0].embed.Title != "Bulk Message Delete" {
		t.Fatalf("unexpected bulk delete embed: %+v", embeds)
	}
	preview := embeds[0].embed.Fields[2].Value
	if len(preview) > 1024 {
		t.Fatalf("bulk delete preview exceeded 1024 chars: %d", len(preview))
	}
	if !strings.Contains(preview, "...and ") {
		t.Fatalf("expected '...and N more' suffix in long bulk delete preview, got %q", preview)
	}

	// 6. FIFO eviction at 500 messages per guild.
	for i := 0; i < logging.MaxCachedMessagesPerGuild+10; i++ {
		env.svc.OnMessageCreate(env.ctx, env.client, &discordgo.MessageCreate{
			Message: &discordgo.Message{
				ID:        fmt.Sprintf("fifo-%d", i),
				GuildID:   "g1",
				ChannelID: "ch-1",
				Author:    &discordgo.User{ID: "u1"},
				Content:   "msg",
			},
		})
	}
	if _, ok := env.svc.Cache().GetMessage("g1", "fifo-0"); ok {
		t.Fatal("expected oldest message fifo-0 to be FIFO evicted")
	}
	if _, ok := env.svc.Cache().GetMessage("g1", fmt.Sprintf("fifo-%d", logging.MaxCachedMessagesPerGuild+9)); !ok {
		t.Fatal("expected newest message to remain in cache")
	}
}

func TestMemberEventsThreeJSONShapesUserUpdateAndCacheMissGuard(t *testing.T) {
	env := setupEnv(t, false)
	enableAllCategories(t, env, "g1", "mem-ch")
	enableAllCategories(t, env, "g2", "mem-ch-2")

	// 1. Cache-miss guard on OnGuildMemberUpdate without cache or BeforeUpdate: must seed silently with 0 logs.
	env.svc.OnGuildMemberUpdate(env.ctx, env.client, &discordgo.GuildMemberUpdate{
		Member: &discordgo.Member{
			GuildID: "g1",
			Nick:    "FirstNick",
			Roles:   []string{"r1"},
			User:    &discordgo.User{ID: "u-miss", Username: "miss", Discriminator: "0"},
		},
	}, nil)
	if len(env.client.snapshotEmbeds()) != 0 {
		t.Fatal("expected cache-miss OnGuildMemberUpdate to seed silently without logging")
	}

	// 2. Shape 3: GUILD_CREATE and GUILD_MEMBERS_CHUNK raw JSON extraction (primary_guild + legacy clan).
	gcRaw := json.RawMessage(`{
		"id": "g1",
		"members": [
			{"user": {"id": "u1", "username": "alice", "primary_guild": {"identity_guild_id": "sg1", "identity_enabled": true, "tag": "ALPH", "badge": "b1"}}}
		],
		"presences": [
			{"user": {"id": "u2", "clan": {"identity_guild_id": "sg2", "identity_enabled": false, "tag": "OFF", "badge": "b2"}}}
		]
	}`)
	gcTags := logging.ExtractGuildCreateServerTags(gcRaw)
	if gcTags["u1"].Tag != "ALPH" || !gcTags["u1"].IdentityEnabled {
		t.Fatalf("expected u1 tag ALPH from GUILD_CREATE, got %+v", gcTags["u1"])
	}
	if !gcTags["u2"].IsZero() {
		t.Fatalf("expected disabled clan tag for u2 to normalize to zero, got %+v", gcTags["u2"])
	}

	chunkRaw := json.RawMessage(`{
		"guild_id": "g2",
		"members": [
			{"user": {"id": "u1", "username": "alice", "primary_guild": {"identity_guild_id": "sg1", "identity_enabled": true, "tag": "ALPH", "badge": "b1"}}}
		]
	}`)
	chunkTags := logging.ExtractGuildMembersChunkServerTags(chunkRaw)
	env.svc.OnGuildCreate(env.ctx, env.client, &discordgo.GuildCreate{
		Guild: &discordgo.Guild{
			ID: "g1",
			Members: []*discordgo.Member{
				{GuildID: "g1", User: &discordgo.User{ID: "u1", Username: "alice", GlobalName: "Alice", Avatar: "av1", Discriminator: "0"}, Roles: []string{"r1"}},
			},
		},
	}, gcTags)
	env.svc.OnGuildMembersChunk(env.ctx, env.client, &discordgo.GuildMembersChunk{
		GuildID: "g2",
		Members: []*discordgo.Member{
			{GuildID: "g2", User: &discordgo.User{ID: "u1", Username: "alice", GlobalName: "Alice", Avatar: "av1", Discriminator: "0"}, Roles: []string{"r1"}},
		},
	}, chunkTags)
	if len(env.client.snapshotEmbeds()) != 0 {
		t.Fatal("expected GUILD_CREATE and GUILD_MEMBERS_CHUNK seeding to produce 0 logs")
	}

	// 3. Shape 2: GUILD_MEMBER_ADD + GUILD_MEMBER_UPDATE (nick, guild avatar, roles, server tag removal).
	addRaw := json.RawMessage(`{"guild_id":"g1","user":{"id":"u3","username":"carol","primary_guild":{"identity_guild_id":"sg3","identity_enabled":true,"tag":"CARL"}}}`)
	addTag, hasAddTag := logging.ExtractMemberEventServerTag(addRaw)
	if !hasAddTag || addTag.Tag != "CARL" {
		t.Fatalf("expected CARL from GUILD_MEMBER_ADD, got (%+v, %v)", addTag, hasAddTag)
	}
	env.svc.OnGuildMemberAdd(env.ctx, env.client, &discordgo.GuildMemberAdd{
		Member: &discordgo.Member{GuildID: "g1", User: &discordgo.User{ID: "u3", Username: "carol", Discriminator: "0"}},
	}, &addTag)
	if embeds := env.client.snapshotEmbeds(); len(embeds) != 1 || embeds[0].embed.Title != "Member Joined" {
		t.Fatalf("expected Member Joined embed, got %+v", embeds)
	}
	env.client.reset()

	updRaw := json.RawMessage(`{"guild_id":"g1","user":{"id":"u3","username":"carol","primary_guild":null}}`)
	updTag, hasUpdTag := logging.ExtractMemberEventServerTag(updRaw)
	if !hasUpdTag || !updTag.IsZero() {
		t.Fatalf("expected explicit null primary_guild to report has=true zero tag, got (%+v, %v)", updTag, hasUpdTag)
	}
	env.svc.OnGuildMemberUpdate(env.ctx, env.client, &discordgo.GuildMemberUpdate{
		Member: &discordgo.Member{
			GuildID: "g1",
			Nick:    "CarolNick",
			Avatar:  "gav1",
			Roles:   []string{"r1", "r2"},
			User:    &discordgo.User{ID: "u3", Username: "carol", Discriminator: "0"},
		},
	}, &updTag)
	embeds := env.client.snapshotEmbeds()
	// Expect nick, avatar, server_tag, roles = 4 embeds.
	if len(embeds) != 4 {
		t.Fatalf("expected 4 member update embeds (nick, avatar, server_tag, roles), got %d: %+v", len(embeds), embeds)
	}
	env.client.reset()

	// 4. Shape 1: USER_UPDATE fans out to both g1 and g2, updating cache so subsequent GUILD_MEMBER_UPDATE does not double-log.
	userUpdRaw := json.RawMessage(`{"id":"u1","username":"alice2","global_name":"Alice Two","avatar":"av2","primary_guild":{"identity_guild_id":"sg9","identity_enabled":true,"tag":"NEW"}}`)
	uTag, hasUTag := logging.ExtractUserUpdateServerTag(userUpdRaw)
	if !hasUTag || uTag.Tag != "NEW" {
		t.Fatalf("expected NEW server tag from USER_UPDATE, got (%+v, %v)", uTag, hasUTag)
	}
	env.svc.OnUserUpdate(env.ctx, env.client, &discordgo.UserUpdate{
		User: &discordgo.User{ID: "u1", Username: "alice2", GlobalName: "Alice Two", Avatar: "av2", Discriminator: "0"},
	}, &uTag)
	embeds = env.client.snapshotEmbeds()
	// 2 guilds x 3 changes (username, avatar, server_tag) = 6 embeds.
	if len(embeds) != 6 {
		t.Fatalf("expected 6 embeds across 2 guilds on USER_UPDATE, got %d", len(embeds))
	}
	env.client.reset()

	// Subsequent GUILD_MEMBER_UPDATE with same user fields must NOT double-log.
	env.svc.OnGuildMemberUpdate(env.ctx, env.client, &discordgo.GuildMemberUpdate{
		Member: &discordgo.Member{
			GuildID: "g1",
			Roles:   []string{"r1"},
			User:    &discordgo.User{ID: "u1", Username: "alice2", GlobalName: "Alice Two", Avatar: "av2", Discriminator: "0"},
		},
	}, &uTag)
	if len(env.client.snapshotEmbeds()) != 0 {
		t.Fatal("expected no duplicate logs on GUILD_MEMBER_UPDATE after USER_UPDATE")
	}

	// 5. Member leave cleans up reverse index and logs cached roles.
	env.svc.OnGuildMemberRemove(env.ctx, env.client, &discordgo.GuildMemberRemove{
		Member: &discordgo.Member{GuildID: "g1", User: &discordgo.User{ID: "u1", Username: "alice2", Discriminator: "0"}},
	})
	embeds = env.client.snapshotEmbeds()
	if len(embeds) != 1 || embeds[0].embed.Title != "Member Left" || !strings.Contains(embeds[0].embed.Fields[2].Value, "Member") {
		t.Fatalf("unexpected member leave embed: %+v", embeds)
	}
	if guilds := env.svc.Cache().GuildsForUser("u1"); len(guilds) != 1 || guilds[0] != "g2" {
		t.Fatalf("expected u1 reverse index to only contain g2 after leaving g1, got %v", guilds)
	}
}

func TestPresenceTypingAndVoiceEvents(t *testing.T) {
	env := setupEnv(t, false)
	enableAllCategories(t, env, "g1", "all-ch")

	// Seed member u1 so partial PRESENCE_UPDATE profile patch can also be tested.
	env.svc.OnGuildCreate(env.ctx, env.client, &discordgo.GuildCreate{
		Guild: &discordgo.Guild{
			ID: "g1",
			Members: []*discordgo.Member{
				{GuildID: "g1", User: &discordgo.User{ID: "u1", Username: "alice", Avatar: "av1", Discriminator: "0"}},
			},
		},
	}, nil)

	// Partial PRESENCE_UPDATE JSON with status, game, Spotify music, AND avatar + server tag change.
	presRaw := json.RawMessage(`{
		"guild_id": "g1",
		"status": "online",
		"user": {
			"id": "u1",
			"avatar": "av2",
			"primary_guild": {"identity_guild_id": "sg1", "identity_enabled": true, "tag": "SPOT"}
		}
	}`)
	patch, ok := logging.ExtractPresenceProfilePatch(presRaw)
	if !ok || !patch.HasAvatar || patch.HasUsername || !patch.HasServerTag || patch.ServerTag.Tag != "SPOT" {
		t.Fatalf("unexpected PresenceProfilePatch: %+v (ok=%v)", patch, ok)
	}

	env.svc.OnPresenceUpdateWithProfile(env.ctx, env.client, &discordgo.PresenceUpdate{
		GuildID: "g1",
		Presence: discordgo.Presence{
			User:   &discordgo.User{ID: "u1", Avatar: "av2", Discriminator: "0"},
			Status: discordgo.StatusOnline,
			Activities: []*discordgo.Activity{
				{Type: discordgo.ActivityTypeGame, Name: "Elden Ring"},
				{
					Type:    discordgo.ActivityTypeListening,
					Name:    "Spotify",
					Details: "Time",
					State:   "Pink Floyd",
					Assets:  discordgo.Assets{LargeText: "DSOTM"},
				},
			},
		},
	}, &patch)
	embeds := env.client.snapshotEmbeds()
	// avatar + server_tag + status + game + music = 5 embeds.
	if len(embeds) != 5 {
		t.Fatalf("expected 5 presence/profile embeds, got %d", len(embeds))
	}
	env.client.reset()

	// TypingStart (bot self and DMs ignored, normal guild typing logged).
	env.svc.OnTypingStart(env.ctx, env.client, &discordgo.TypingStart{GuildID: "", ChannelID: "dm", UserID: "u1"})
	env.svc.OnTypingStart(env.ctx, env.client, &discordgo.TypingStart{GuildID: "g1", ChannelID: "ch-1", UserID: "bot-1"})
	env.svc.OnTypingStart(env.ctx, env.client, &discordgo.TypingStart{GuildID: "g1", ChannelID: "ch-1", UserID: "u1", Timestamp: 1700000000})
	if embeds := env.client.snapshotEmbeds(); len(embeds) != 1 || embeds[0].embed.Title != "Typing Started" {
		t.Fatalf("expected 1 typing_start embed, got %+v", embeds)
	}
	env.client.reset()

	// Voice: join -> move -> mute -> deafen -> leave.
	env.svc.OnVoiceStateUpdate(env.ctx, env.client, &discordgo.VoiceStateUpdate{
		VoiceState: &discordgo.VoiceState{GuildID: "g1", UserID: "u1", ChannelID: "vc-1"},
	})
	env.svc.OnVoiceStateUpdate(env.ctx, env.client, &discordgo.VoiceStateUpdate{
		VoiceState: &discordgo.VoiceState{GuildID: "g1", UserID: "u1", ChannelID: "vc-2"},
	})
	env.svc.OnVoiceStateUpdate(env.ctx, env.client, &discordgo.VoiceStateUpdate{
		VoiceState: &discordgo.VoiceState{GuildID: "g1", UserID: "u1", ChannelID: "vc-2", SelfMute: true},
	})
	env.svc.OnVoiceStateUpdate(env.ctx, env.client, &discordgo.VoiceStateUpdate{
		VoiceState: &discordgo.VoiceState{GuildID: "g1", UserID: "u1", ChannelID: "vc-2", SelfMute: true, Deaf: true},
	})
	env.svc.OnVoiceStateUpdate(env.ctx, env.client, &discordgo.VoiceStateUpdate{
		VoiceState: &discordgo.VoiceState{GuildID: "g1", UserID: "u1", ChannelID: "", SelfMute: true, Deaf: true},
	})
	embeds = env.client.snapshotEmbeds()
	wantTitles := []string{
		"Voice Channel Joined",
		"Voice Channel Moved",
		"Voice Mute Updated",
		"Voice Deafen Updated",
		"Voice Channel Left",
	}
	if len(embeds) != len(wantTitles) {
		t.Fatalf("expected %d voice embeds, got %d", len(wantTitles), len(embeds))
	}
	for i, want := range wantTitles {
		if embeds[i].embed.Title != want {
			t.Fatalf("voice embed[%d] title = %q, want %q", i, embeds[i].embed.Title, want)
		}
	}
}

func TestServerChannelRoleInviteEmojiAndCacheMissGuards(t *testing.T) {
	env := setupEnv(t, false)
	enableAllCategories(t, env, "g1", "srv-ch")

	// Cache-miss guards on GuildUpdate, ChannelUpdate, RoleUpdate, EmojisUpdate when not seeded yet.
	env.svc.OnGuildUpdate(env.ctx, env.client, &discordgo.GuildUpdate{
		Guild: &discordgo.Guild{ID: "g1", Name: "Alpha"},
	})
	env.svc.OnChannelUpdate(env.ctx, env.client, &discordgo.ChannelUpdate{
		Channel: &discordgo.Channel{ID: "ch-1", GuildID: "g1", Name: "general", Topic: "old"},
	})
	env.svc.OnGuildRoleUpdate(env.ctx, env.client, &discordgo.GuildRoleUpdate{
		GuildRole: &discordgo.GuildRole{GuildID: "g1", Role: &discordgo.Role{ID: "r1", Name: "Member"}},
	})
	env.svc.OnGuildEmojisUpdate(env.ctx, env.client, &discordgo.GuildEmojisUpdate{
		GuildID: "g1",
		Emojis:  []*discordgo.Emoji{{ID: "e1", Name: "wave"}},
	})
	if len(env.client.snapshotEmbeds()) != 0 {
		t.Fatal("expected all 4 cache-miss updates to seed silently without logging")
	}

	// Now actual updates fire properly.
	env.svc.OnGuildUpdate(env.ctx, env.client, &discordgo.GuildUpdate{
		Guild: &discordgo.Guild{ID: "g1", Name: "Beta", VerificationLevel: discordgo.VerificationLevelHigh},
	})
	env.svc.OnChannelCreate(env.ctx, env.client, &discordgo.ChannelCreate{
		Channel: &discordgo.Channel{ID: "ch-2", GuildID: "g1", Name: "announcements", Type: discordgo.ChannelTypeGuildNews},
	})
	env.svc.OnChannelUpdate(env.ctx, env.client, &discordgo.ChannelUpdate{
		Channel: &discordgo.Channel{ID: "ch-1", GuildID: "g1", Name: "general-chat", Topic: "new topic", RateLimitPerUser: 5},
	})
	env.svc.OnChannelDelete(env.ctx, env.client, &discordgo.ChannelDelete{
		Channel: &discordgo.Channel{ID: "ch-2", GuildID: "g1", Name: "announcements", Type: discordgo.ChannelTypeGuildNews},
	})
	env.svc.OnGuildRoleCreate(env.ctx, env.client, &discordgo.GuildRoleCreate{
		GuildRole: &discordgo.GuildRole{GuildID: "g1", Role: &discordgo.Role{ID: "r2", Name: "VIP", Color: 0x00FF00}},
	})
	env.svc.OnGuildRoleUpdate(env.ctx, env.client, &discordgo.GuildRoleUpdate{
		GuildRole: &discordgo.GuildRole{GuildID: "g1", Role: &discordgo.Role{ID: "r1", Name: "Citizens", Hoist: true}},
	})
	env.svc.OnGuildRoleDelete(env.ctx, env.client, &discordgo.GuildRoleDelete{GuildID: "g1", RoleID: "r2"})
	env.svc.OnInviteCreate(env.ctx, env.client, &discordgo.InviteCreate{
		GuildID:   "g1",
		ChannelID: "ch-1",
		Invite:    &discordgo.Invite{Code: "inv1", Inviter: &discordgo.User{ID: "u1", Username: "alice", Discriminator: "0"}, MaxUses: 5, MaxAge: 3600},
	})
	env.svc.OnInviteDelete(env.ctx, env.client, &discordgo.InviteDelete{
		GuildID:   "g1",
		ChannelID: "ch-1",
		Code:      "inv1",
	})
	env.svc.OnGuildEmojisUpdate(env.ctx, env.client, &discordgo.GuildEmojisUpdate{
		GuildID: "g1",
		Emojis: []*discordgo.Emoji{
			{ID: "e1", Name: "hello"},
			{ID: "e2", Name: "party"},
		},
	})

	embeds := env.client.snapshotEmbeds()
	want := []string{
		"Server Updated",
		"Channel Created",
		"Channel Updated",
		"Channel Deleted",
		"Role Created",
		"Role Updated",
		"Role Deleted",
		"Invite Created",
		"Invite Deleted",
		"Server Emojis Updated",
	}
	if len(embeds) != len(want) {
		t.Fatalf("expected %d server-category embeds, got %d", len(want), len(embeds))
	}
	for i, title := range want {
		if embeds[i].embed.Title != title {
			t.Fatalf("server embed[%d] title = %q, want %q", i, embeds[i].embed.Title, title)
		}
	}
}

func TestPerCategoryRoutingPlainTextAndFormattingBounds(t *testing.T) {
	env := setupEnv(t, false)
	if err := env.logs.SetRoutingMode(env.ctx, "g1", store.RoutingModePerCategory); err != nil {
		t.Fatalf("SetRoutingMode failed: %v", err)
	}
	if err := env.logs.SetCategoryChannel(env.ctx, "g1", store.LogCatTyping, "typing-ch"); err != nil {
		t.Fatalf("SetCategoryChannel failed: %v", err)
	}
	if err := env.logs.SetCategoryEnabled(env.ctx, "g1", store.LogCatTyping, true); err != nil {
		t.Fatalf("SetCategoryEnabled failed: %v", err)
	}
	if err := env.logs.SetGlobalEmbed(env.ctx, "g1", false); err != nil {
		t.Fatalf("SetGlobalEmbed failed: %v", err)
	}

	env.svc.OnTypingStart(env.ctx, env.client, &discordgo.TypingStart{GuildID: "g1", ChannelID: "ch-1", UserID: "u1"})
	if len(env.client.snapshotEmbeds()) != 0 {
		t.Fatal("expected plain-text message instead of embed when GlobalEmbed=false")
	}
	msgs := env.client.snapshotMessages()
	if len(msgs) != 1 || msgs[0].channelID != "typing-ch" || !strings.Contains(msgs[0].content, "Typing Started") {
		t.Fatalf("unexpected plain-text log: %+v", msgs)
	}

	// Formatting safety bounds: empty field -> "-", field value <= 1024, embed total <= 6000, plain text <= 2000.
	huge := strings.Repeat("a", 1500)
	fields := make([]logging.LogField, 0, 8)
	fields = append(fields, logging.LogField{Name: "Empty", Value: "   "})
	for i := 0; i < 7; i++ {
		fields = append(fields, logging.LogField{Name: fmt.Sprintf("F%d", i), Value: huge})
	}
	entry := logging.LogEntry{
		GuildID:     "g1",
		EventType:   store.LogEventMessageEdit,
		Title:       "Huge Entry",
		Description: strings.Repeat("d", 1500),
		Fields:      fields,
	}

	embed := logging.RenderEmbed(entry, store.GuildSettings{EmbedFooter: "Footer"})
	if embed.Fields[0].Value != "-" {
		t.Fatalf("expected empty/whitespace field to become '-', got %q", embed.Fields[0].Value)
	}
	for i, f := range embed.Fields {
		if len(f.Value) > 1024 {
			t.Fatalf("field[%d] exceeded 1024 chars: %d", i, len(f.Value))
		}
	}
	if total := logging.EmbedTotalChars(embed); total > 6000 {
		t.Fatalf("EmbedTotalChars exceeded 6000: %d", total)
	}

	plain := logging.RenderPlainText(entry)
	if len(plain) > 2000 {
		t.Fatalf("RenderPlainText exceeded 2000 chars: %d", len(plain))
	}
	if !strings.HasSuffix(plain, "...") {
		t.Fatalf("expected truncated plain text to end with '...', got tail %q", plain[len(plain)-10:])
	}
}

func TestStartDispatcherDrainsOnCancelAndBindSessionRawEvents(t *testing.T) {
	env := setupEnv(t, false)
	enableAllCategories(t, env, "g1", "disp-ch")

	dispCtx, cancel := context.WithCancel(context.Background())
	done := env.svc.StartDispatcher(dispCtx)

	for i := 0; i < 10; i++ {
		env.svc.OnTypingStart(env.ctx, env.client, &discordgo.TypingStart{
			GuildID:   "g1",
			ChannelID: "ch-1",
			UserID:    fmt.Sprintf("u-%d", i),
		})
	}

	cancel()
	select {
	case <-done:
	case <-time.After(3 * time.Second):
		t.Fatal("timed out waiting for StartDispatcher to drain and close")
	}
	if embeds := env.client.snapshotEmbeds(); len(embeds) != 10 {
		t.Fatalf("expected all 10 queued logs to drain before exit, got %d", len(embeds))
	}

	// Verify BindSession wires handlers cleanly on a discordgo.Session without panicking.
	session := &discordgo.Session{StateEnabled: false}
	logging.BindSession(context.Background(), session, env.client, env.svc)
}

func TestRegressionUncachedOfflinePresenceAndPartialCachedMessageUpdate(t *testing.T) {
	env := setupEnv(t, false)
	enableAllCategories(t, env, "g1", "reg-ch")

	// Bug 1 regression: uncached user receiving StatusOffline must NOT emit Before="offline" -> After="offline".
	env.svc.OnPresenceUpdate(env.ctx, env.client, &discordgo.PresenceUpdate{
		GuildID: "g1",
		Presence: discordgo.Presence{
			User:   &discordgo.User{ID: "u-off", Username: "offlineuser", Discriminator: "0"},
			Status: discordgo.StatusOffline,
		},
	})
	if embeds := env.client.snapshotEmbeds(); len(embeds) != 0 {
		t.Fatalf("expected 0 logs for uncached StatusOffline presence update, got %d: %+v", len(embeds), embeds)
	}
	snap, ok := env.svc.Cache().GetPresence("g1", "u-off")
	if !ok || snap.Status != string(discordgo.StatusOffline) {
		t.Fatalf("expected cached presence status 'offline', got (%+v, ok=%v)", snap, ok)
	}

	// Transitioning from cached offline -> online should emit a single status log.
	env.svc.OnPresenceUpdate(env.ctx, env.client, &discordgo.PresenceUpdate{
		GuildID: "g1",
		Presence: discordgo.Presence{
			User:   &discordgo.User{ID: "u-off", Username: "offlineuser", Discriminator: "0"},
			Status: discordgo.StatusOnline,
		},
	})
	if embeds := env.client.snapshotEmbeds(); len(embeds) != 1 || embeds[0].embed.Title != "Status Updated" {
		t.Fatalf("expected 1 Status Updated embed on offline->online, got %+v", embeds)
	}
	env.client.reset()

	// Bug 2 regression: cached message receiving partial unedited MESSAGE_UPDATE (e.g. pin/flag update omitting author/content)
	// must NOT emit a bogus Message Edited log or overwrite cached content with "".
	env.svc.OnMessageCreate(env.ctx, env.client, &discordgo.MessageCreate{
		Message: &discordgo.Message{
			ID:        "msg-pin-1",
			GuildID:   "g1",
			ChannelID: "ch-1",
			Author:    &discordgo.User{ID: "u1", Username: "alice", Discriminator: "0"},
			Content:   "important pinned message",
		},
	})
	env.svc.OnMessageUpdate(env.ctx, env.client, &discordgo.MessageUpdate{
		Message: &discordgo.Message{
			ID:        "msg-pin-1",
			GuildID:   "g1",
			ChannelID: "ch-1",
			Pinned:    true,
			// EditedTimestamp == nil, Author == nil, Content == "", Attachments == nil
		},
	})
	if embeds := env.client.snapshotEmbeds(); len(embeds) != 0 {
		t.Fatalf("expected 0 edit logs for partial unedited cached MessageUpdate, got %d: %+v", len(embeds), embeds)
	}
	cachedMsg, ok := env.svc.Cache().GetMessage("g1", "msg-pin-1")
	if !ok || cachedMsg.Content != "important pinned message" {
		t.Fatalf("expected cached message content to remain intact, got (%+v, ok=%v)", cachedMsg, ok)
	}
}

