package logging_test

import (
	"context"
	"encoding/json"
	"fmt"
	"reflect"
	"strings"
	"sync"
	"testing"
	"time"
	"unsafe"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/logging"
	"kekse-bot/internal/store"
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

func (f *fakeClient) ChannelMessageSendComplex(channelID string, data *discordgo.MessageSend) (*discordgo.Message, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	if data != nil {
		if data.Content != "" {
			f.messages = append(f.messages, sentMessage{channelID: channelID, content: data.Content})
		}
		for _, emb := range data.Embeds {
			f.embeds = append(f.embeds, sentEmbed{channelID: channelID, embed: emb})
		}
	}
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

func (f *fakeClient) InteractionResponseEdit(*discordgo.Interaction, *discordgo.WebhookEdit) (*discordgo.Message, error) {
	return &discordgo.Message{}, nil
}

func (f *fakeClient) FollowupMessageCreate(*discordgo.Interaction, bool, *discordgo.WebhookParams) (*discordgo.Message, error) {
	return &discordgo.Message{}, nil
}

func (f *fakeClient) GuildOwnerID(string) (string, error) { return "owner-1", nil }
func (f *fakeClient) MemberHighestRolePosition(string, string) (int, bool, error) {
	return 10, false, nil
}
func (f *fakeClient) GuildMemberPermissions(string, string) (int64, error) {
	return discordgo.PermissionAll, nil
}
func (f *fakeClient) RoleInfo(guildID, roleID string) (*discordgo.Role, error) {
	return &discordgo.Role{ID: roleID, Name: "role", Position: 1}, nil
}
func (f *fakeClient) ChannelGuildID(string) (string, error) { return "guild-1", nil }
func (f *fakeClient) UserChannelPermissions(string, string) (int64, error) {
	return discordgo.PermissionAll, nil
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
			Name: "Kekse",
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
		EmbedFooter:     "Kekse Mod",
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
	if err := env.logs.SetEventEnabled(env.ctx, "g1", store.LogEventMessageCreate, false); err != nil {
		t.Fatalf("SetEventEnabled(message_create=false) failed: %v", err)
	}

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
		Guild: &discordgo.Guild{ID: "g1", Name: "Kekse"},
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
	if err := env.logs.SetEventEnabled(env.ctx, "g1", store.LogEventMessageCreate, false); err != nil {
		t.Fatalf("SetEventEnabled(message_create=false) failed: %v", err)
	}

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

func TestPerEventChannelRoutingDispatch(t *testing.T) {
	env := setupEnv(t, false)
	if err := env.guilds.Upsert(env.ctx, store.GuildSettings{
		GuildID:         "g1",
		ModlogChannelID: "legacy-mod-ch",
	}); err != nil {
		t.Fatalf("guilds.Upsert failed: %v", err)
	}
	if err := env.logs.SetRoutingMode(env.ctx, "g1", store.RoutingModePerEvent); err != nil {
		t.Fatalf("SetRoutingMode failed: %v", err)
	}
	if err := env.logs.SetCategoryChannel(env.ctx, "g1", store.LogCatVoice, "voice-cat-ch"); err != nil {
		t.Fatalf("SetCategoryChannel failed: %v", err)
	}
	if err := env.logs.SetEventChannel(env.ctx, "g1", store.LogEventVoiceJoin, "voice-join-ch"); err != nil {
		t.Fatalf("SetEventChannel failed: %v", err)
	}
	if err := env.logs.SetCategoryEnabled(env.ctx, "g1", store.LogCatVoice, true); err != nil {
		t.Fatalf("SetCategoryEnabled(voice) failed: %v", err)
	}
	if err := env.logs.SetCategoryEnabled(env.ctx, "g1", store.LogCatReactions, true); err != nil {
		t.Fatalf("SetCategoryEnabled(reactions) failed: %v", err)
	}

	// 1. voice_join routes to its dedicated per-event channel.
	env.svc.OnVoiceStateUpdate(env.ctx, env.client, &discordgo.VoiceStateUpdate{
		VoiceState: &discordgo.VoiceState{GuildID: "g1", UserID: "u1", ChannelID: "vc-1"},
	})
	// 2. voice_leave falls back to voice category channel.
	env.svc.OnVoiceStateUpdate(env.ctx, env.client, &discordgo.VoiceStateUpdate{
		VoiceState: &discordgo.VoiceState{GuildID: "g1", UserID: "u1", ChannelID: ""},
	})
	// 3. message_reaction_add has neither event nor category channel -> 0 sends.
	env.svc.OnMessageReactionAdd(env.ctx, env.client, &discordgo.MessageReactionAdd{
		MessageReaction: &discordgo.MessageReaction{
			GuildID:   "g1",
			ChannelID: "ch-1",
			MessageID: "m1",
			UserID:    "u1",
			Emoji:     discordgo.Emoji{Name: "👍"},
		},
	})
	// 4. mod_warn falls back to legacy ModlogChannelID.
	env.svc.LogModeration(env.ctx, env.client, bot.ModAuditEntry{
		GuildID:     "g1",
		EventType:   string(store.LogEventModWarn),
		Action:      "Warn",
		TargetID:    "u1",
		ModeratorID: "mod1",
		Reason:      "rule check",
	})

	embeds := env.client.snapshotEmbeds()
	if len(embeds) != 3 {
		t.Fatalf("expected 3 routed embeds, got %d: %+v", len(embeds), embeds)
	}
	if embeds[0].channelID != "voice-join-ch" || embeds[0].embed.Title != "Voice Channel Joined" {
		t.Fatalf("unexpected voice_join routing: %+v", embeds[0])
	}
	if embeds[1].channelID != "voice-cat-ch" || embeds[1].embed.Title != "Voice Channel Left" {
		t.Fatalf("unexpected voice_leave routing: %+v", embeds[1])
	}
	if embeds[2].channelID != "legacy-mod-ch" || embeds[2].embed.Title != "Moderation: Warn" {
		t.Fatalf("unexpected mod_warn routing: %+v", embeds[2])
	}
}

func TestNewMessageReactionPollPinAndInteractionEvents(t *testing.T) {
	env := setupEnv(t, false)
	if err := env.logs.SetSingleChannel(env.ctx, "g1", "msg-ch"); err != nil {
		t.Fatalf("SetSingleChannel failed: %v", err)
	}

	// 1. OnMessageCreate ALWAYS caches guild messages even when message_create is disabled.
	env.svc.OnMessageCreate(env.ctx, env.client, &discordgo.MessageCreate{
		Message: &discordgo.Message{
			ID:        "cached-disabled-1",
			GuildID:   "g1",
			ChannelID: "ch-1",
			Author:    &discordgo.User{ID: "u1", Username: "alice", Discriminator: "0"},
			Content:   "cached while disabled",
		},
	})
	if len(env.client.snapshotEmbeds()) != 0 {
		t.Fatal("expected 0 message_create logs while disabled")
	}
	if cached, ok := env.svc.Cache().GetMessage("g1", "cached-disabled-1"); !ok || cached.Content != "cached while disabled" {
		t.Fatalf("expected message to be cached while message_create disabled, got (%+v, ok=%v)", cached, ok)
	}

	// Enable all categories now and verify message_create logs non-bot messages and ignores bot-self.
	enableAllCategories(t, env, "g1", "msg-ch")

	env.svc.OnMessageCreate(env.ctx, env.client, &discordgo.MessageCreate{
		Message: &discordgo.Message{
			ID:        "bot-send-1",
			GuildID:   "g1",
			ChannelID: "ch-1",
			Author:    &discordgo.User{ID: "bot-1", Username: "bot"},
			Content:   "bot says hi",
		},
	})
	env.svc.OnMessageCreate(env.ctx, env.client, &discordgo.MessageCreate{
		Message: &discordgo.Message{
			ID:        "user-send-1",
			GuildID:   "g1",
			ChannelID: "ch-1",
			Author:    &discordgo.User{ID: "u1", Username: "alice", Discriminator: "0"},
			Content:   "user says hi",
		},
	})
	if embeds := env.client.snapshotEmbeds(); len(embeds) != 1 || embeds[0].embed.Title != "Message Sent" {
		t.Fatalf("expected 1 Message Sent embed (bot ignored), got %+v", embeds)
	}
	env.client.reset()

	// 2. Reactions: add, remove (both ignoring bot self), remove all, remove emoji (raw JSON).
	env.svc.OnMessageReactionAdd(env.ctx, env.client, &discordgo.MessageReactionAdd{
		MessageReaction: &discordgo.MessageReaction{GuildID: "g1", ChannelID: "ch-1", MessageID: "m1", UserID: "bot-1", Emoji: discordgo.Emoji{Name: "🔥"}},
	})
	env.svc.OnMessageReactionAdd(env.ctx, env.client, &discordgo.MessageReactionAdd{
		MessageReaction: &discordgo.MessageReaction{GuildID: "g1", ChannelID: "ch-1", MessageID: "m1", UserID: "u1", Emoji: discordgo.Emoji{ID: "99", Name: "pog"}},
	})
	env.svc.OnMessageReactionRemove(env.ctx, env.client, &discordgo.MessageReactionRemove{
		MessageReaction: &discordgo.MessageReaction{GuildID: "g1", ChannelID: "ch-1", MessageID: "m1", UserID: "bot-1", Emoji: discordgo.Emoji{Name: "🔥"}},
	})
	env.svc.OnMessageReactionRemove(env.ctx, env.client, &discordgo.MessageReactionRemove{
		MessageReaction: &discordgo.MessageReaction{GuildID: "g1", ChannelID: "ch-1", MessageID: "m1", UserID: "u1", Emoji: discordgo.Emoji{Name: "👍"}},
	})
	env.svc.OnMessageReactionRemoveAll(env.ctx, env.client, &discordgo.MessageReactionRemoveAll{
		MessageReaction: &discordgo.MessageReaction{GuildID: "g1", ChannelID: "ch-1", MessageID: "m1"},
	})
	remEmojiEv, ok := logging.ExtractReactionRemoveEmoji(json.RawMessage(`{
		"guild_id":"g1","channel_id":"ch-1","message_id":"m1",
		"emoji":{"id":"55","name":"kek","animated":true}
	}`))
	if !ok || remEmojiEv.Emoji.Name != "kek" || remEmojiEv.Emoji.ID != "55" {
		t.Fatalf("ExtractReactionRemoveEmoji failed: (%+v, ok=%v)", remEmojiEv, ok)
	}
	env.svc.OnMessageReactionRemoveEmoji(env.ctx, env.client, remEmojiEv)

	// 3. Poll votes (ignoring bot self) + ChannelPinsUpdate.
	env.svc.OnMessagePollVoteAdd(env.ctx, env.client, &discordgo.MessagePollVoteAdd{
		GuildID: "g1", ChannelID: "ch-1", MessageID: "poll-1", UserID: "bot-1", AnswerID: 1,
	})
	env.svc.OnMessagePollVoteAdd(env.ctx, env.client, &discordgo.MessagePollVoteAdd{
		GuildID: "g1", ChannelID: "ch-1", MessageID: "poll-1", UserID: "u1", AnswerID: 2,
	})
	env.svc.OnMessagePollVoteRemove(env.ctx, env.client, &discordgo.MessagePollVoteRemove{
		GuildID: "g1", ChannelID: "ch-1", MessageID: "poll-1", UserID: "bot-1", AnswerID: 1,
	})
	env.svc.OnMessagePollVoteRemove(env.ctx, env.client, &discordgo.MessagePollVoteRemove{
		GuildID: "g1", ChannelID: "ch-1", MessageID: "poll-1", UserID: "u1", AnswerID: 2,
	})
	env.svc.OnChannelPinsUpdate(env.ctx, env.client, &discordgo.ChannelPinsUpdate{
		GuildID: "g1", ChannelID: "ch-1", LastPinTimestamp: "2026-12-14T16:00:00Z",
	})

	// 4. InteractionCreate: component/autocomplete/modal/DM/bot-self ignored without panic; slash command logged.
	env.svc.OnInteractionCreate(env.ctx, env.client, &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			ID:      "int-comp",
			GuildID: "g1",
			Type:    discordgo.InteractionMessageComponent,
			Data:    discordgo.MessageComponentInteractionData{CustomID: "btn:1"},
			Member:  &discordgo.Member{User: &discordgo.User{ID: "u1", Username: "alice"}},
		},
	})
	env.svc.OnInteractionCreate(env.ctx, env.client, &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			ID:      "int-modal",
			GuildID: "g1",
			Type:    discordgo.InteractionModalSubmit,
			Data:    discordgo.ModalSubmitInteractionData{CustomID: "modal:1"},
			Member:  &discordgo.Member{User: &discordgo.User{ID: "u1", Username: "alice"}},
		},
	})
	env.svc.OnInteractionCreate(env.ctx, env.client, &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			ID:      "int-auto",
			GuildID: "g1",
			Type:    discordgo.InteractionApplicationCommandAutocomplete,
			Data:    discordgo.ApplicationCommandInteractionData{Name: "settings"},
			Member:  &discordgo.Member{User: &discordgo.User{ID: "u1", Username: "alice"}},
		},
	})
	env.svc.OnInteractionCreate(env.ctx, env.client, &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			ID:      "int-dm",
			GuildID: "",
			Type:    discordgo.InteractionApplicationCommand,
			Data:    discordgo.ApplicationCommandInteractionData{Name: "ping"},
			User:    &discordgo.User{ID: "u1", Username: "alice"},
		},
	})
	env.svc.OnInteractionCreate(env.ctx, env.client, &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			ID:      "int-bot",
			GuildID: "g1",
			Type:    discordgo.InteractionApplicationCommand,
			Data:    discordgo.ApplicationCommandInteractionData{Name: "ping"},
			Member:  &discordgo.Member{User: &discordgo.User{ID: "bot-1", Username: "bot"}},
		},
	})
	env.svc.OnInteractionCreate(env.ctx, env.client, &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			ID:        "int-cmd",
			GuildID:   "g1",
			ChannelID: "ch-1",
			Type:      discordgo.InteractionApplicationCommand,
			Data:      discordgo.ApplicationCommandInteractionData{Name: "warn"},
			Member:    &discordgo.Member{User: &discordgo.User{ID: "u1", Username: "alice", Discriminator: "0"}},
		},
	})

	embeds := env.client.snapshotEmbeds()
	wantTitles := []string{
		"Reaction Added",
		"Reaction Removed",
		"Reactions Cleared",
		"Reaction Emoji Cleared",
		"Poll Vote Added",
		"Poll Vote Removed",
		"Channel Pins Updated",
		"Slash Command Used",
	}
	if len(embeds) != len(wantTitles) {
		t.Fatalf("expected %d embeds, got %d: %+v", len(wantTitles), len(embeds), embeds)
	}
	for i, want := range wantTitles {
		if embeds[i].embed.Title != want {
			t.Fatalf("embed[%d] title = %q, want %q", i, embeds[i].embed.Title, want)
		}
	}
}

func TestNewMemberPresenceVoiceAndStageEvents(t *testing.T) {
	env := setupEnv(t, false)
	enableAllCategories(t, env, "g1", "mem-ch")

	past := time.Now().UTC().Add(-10 * time.Minute)
	future := time.Now().UTC().Add(30 * time.Minute)
	boostTime := time.Now().UTC().Add(-time.Hour)

	// Seed guild with member (pending=true, past expired timeout) + stage instance.
	env.svc.OnGuildCreate(env.ctx, env.client, &discordgo.GuildCreate{
		Guild: &discordgo.Guild{
			ID: "g1",
			Members: []*discordgo.Member{
				{
					GuildID:                    "g1",
					User:                       &discordgo.User{ID: "u1", Username: "alice", Discriminator: "0"},
					Pending:                    true,
					CommunicationDisabledUntil: &past,
				},
			},
			StageInstances: []*discordgo.StageInstance{
				{ID: "st-seed", GuildID: "g1", ChannelID: "st-ch", Topic: "Seeded Stage", PrivacyLevel: discordgo.StageInstancePrivacyLevelGuildOnly},
			},
		},
	}, nil)

	// 1. Expired TimeoutUntil cleared on unrelated Nick update -> member_nickname ONLY (0 member_timeout logs).
	env.svc.OnGuildMemberUpdate(env.ctx, env.client, &discordgo.GuildMemberUpdate{
		Member: &discordgo.Member{
			GuildID:                    "g1",
			User:                       &discordgo.User{ID: "u1", Username: "alice", Discriminator: "0"},
			Nick:                       "Ali",
			Pending:                    true,
			CommunicationDisabledUntil: nil,
		},
	}, nil)
	if embeds := env.client.snapshotEmbeds(); len(embeds) != 1 || embeds[0].embed.Title != "Nickname Changed" {
		t.Fatalf("expected ONLY Nickname Changed when expired timeout cleared, got %+v", embeds)
	}
	env.client.reset()

	// 2. member_boost + member_pending (true -> false) + external active member_timeout.
	env.svc.OnGuildMemberUpdate(env.ctx, env.client, &discordgo.GuildMemberUpdate{
		Member: &discordgo.Member{
			GuildID:                    "g1",
			User:                       &discordgo.User{ID: "u1", Username: "alice", Discriminator: "0"},
			Nick:                       "Ali",
			Pending:                    false,
			PremiumSince:               &boostTime,
			CommunicationDisabledUntil: &future,
		},
	}, nil)
	embeds := env.client.snapshotEmbeds()
	if len(embeds) != 3 {
		t.Fatalf("expected 3 embeds (boost, timeout, pending), got %d: %+v", len(embeds), embeds)
	}
	env.client.reset()

	// 3. Bot-initiated timeout and untimeout suppress duplicate member_timeout gateway events.
	future2 := time.Now().UTC().Add(45 * time.Minute)
	env.svc.MarkModAction("g1", "u1", "timeout")
	env.svc.OnGuildMemberUpdate(env.ctx, env.client, &discordgo.GuildMemberUpdate{
		Member: &discordgo.Member{
			GuildID:                    "g1",
			User:                       &discordgo.User{ID: "u1", Username: "alice", Discriminator: "0"},
			Nick:                       "Ali",
			Pending:                    false,
			PremiumSince:               &boostTime,
			CommunicationDisabledUntil: &future2,
		},
	}, nil)
	env.svc.MarkModAction("g1", "u1", "untimeout")
	env.svc.OnGuildMemberUpdate(env.ctx, env.client, &discordgo.GuildMemberUpdate{
		Member: &discordgo.Member{
			GuildID:                    "g1",
			User:                       &discordgo.User{ID: "u1", Username: "alice", Discriminator: "0"},
			Nick:                       "Ali",
			Pending:                    false,
			PremiumSince:               &boostTime,
			CommunicationDisabledUntil: nil,
		},
	}, nil)
	if embeds := env.client.snapshotEmbeds(); len(embeds) != 0 {
		t.Fatalf("expected bot timeout/untimeout dedup to emit 0 member_timeout embeds, got %+v", embeds)
	}

	// 4. Presence: uncached StatusOffline + empty ClientStatus{} -> 0 logs.
	env.svc.OnPresenceUpdate(env.ctx, env.client, &discordgo.PresenceUpdate{
		GuildID: "g1",
		Presence: discordgo.Presence{
			User:   &discordgo.User{ID: "u-off-2", Username: "off"},
			Status: discordgo.StatusOffline,
		},
	})
	if len(env.client.snapshotEmbeds()) != 0 {
		t.Fatal("expected 0 logs for uncached offline presence with empty ClientStatus")
	}

	// Client status + custom status change on online presence.
	env.svc.OnPresenceUpdate(env.ctx, env.client, &discordgo.PresenceUpdate{
		GuildID: "g1",
		Presence: discordgo.Presence{
			User:         &discordgo.User{ID: "u1", Username: "alice", Discriminator: "0"},
			Status:       discordgo.StatusOnline,
			ClientStatus: discordgo.ClientStatus{Desktop: discordgo.StatusOnline},
			Activities: []*discordgo.Activity{
				{Type: discordgo.ActivityTypeCustom, State: "Coding Go", Emoji: discordgo.Emoji{Name: "🚀"}},
			},
		},
	})
	embeds = env.client.snapshotEmbeds()
	// Expect status, custom_status, client_status = 3 embeds.
	if len(embeds) != 3 {
		t.Fatalf("expected 3 presence embeds (status, custom, client), got %d: %+v", len(embeds), embeds)
	}
	env.client.reset()

	// Partial PresenceUpdate (Status == "" and ClientStatus == {}) must preserve ClientStatus without emitting -> offline.
	env.svc.OnPresenceUpdate(env.ctx, env.client, &discordgo.PresenceUpdate{
		GuildID: "g1",
		Presence: discordgo.Presence{
			User: &discordgo.User{ID: "u1", Username: "alice", Discriminator: "0"},
			Activities: []*discordgo.Activity{
				{Type: discordgo.ActivityTypeCustom, State: "Testing", Emoji: discordgo.Emoji{Name: "🚀"}},
			},
		},
	})
	embeds = env.client.snapshotEmbeds()
	if len(embeds) != 1 || embeds[0].embed.Title != "Custom Status Updated" {
		t.Fatalf("expected ONLY Custom Status Updated on partial presence update, got %+v", embeds)
	}
	env.client.reset()

	// 5. Voice: stream, video, suppress.
	env.svc.OnVoiceStateUpdate(env.ctx, env.client, &discordgo.VoiceStateUpdate{
		VoiceState: &discordgo.VoiceState{GuildID: "g1", UserID: "u1", ChannelID: "vc-1"},
	})
	env.svc.OnVoiceStateUpdate(env.ctx, env.client, &discordgo.VoiceStateUpdate{
		VoiceState: &discordgo.VoiceState{GuildID: "g1", UserID: "u1", ChannelID: "vc-1", SelfStream: true, SelfVideo: true, Suppress: true},
	})
	embeds = env.client.snapshotEmbeds()
	// join + stream + video + suppress = 4 embeds.
	if len(embeds) != 4 {
		t.Fatalf("expected 4 voice embeds (join, stream, video, suppress), got %d: %+v", len(embeds), embeds)
	}
	env.client.reset()

	// 6. Stage: OnStageInstanceUpdate cache-miss silent seed, then create/update/delete.
	env.svc.OnStageInstanceUpdate(env.ctx, env.client, &discordgo.StageInstanceEventUpdate{
		StageInstance: &discordgo.StageInstance{ID: "st-miss", GuildID: "g1", ChannelID: "st-ch", Topic: "Silent Seed"},
	})
	if len(env.client.snapshotEmbeds()) != 0 {
		t.Fatal("expected cache-miss OnStageInstanceUpdate to seed silently")
	}
	env.svc.OnStageInstanceCreate(env.ctx, env.client, &discordgo.StageInstanceEventCreate{
		StageInstance: &discordgo.StageInstance{ID: "st-1", GuildID: "g1", ChannelID: "st-ch", Topic: "Town Hall", PrivacyLevel: discordgo.StageInstancePrivacyLevelGuildOnly},
	})
	env.svc.OnStageInstanceUpdate(env.ctx, env.client, &discordgo.StageInstanceEventUpdate{
		StageInstance: &discordgo.StageInstance{ID: "st-1", GuildID: "g1", ChannelID: "st-ch", Topic: "Q&A Session", PrivacyLevel: discordgo.StageInstancePrivacyLevelGuildOnly},
	})
	env.svc.OnStageInstanceDelete(env.ctx, env.client, &discordgo.StageInstanceEventDelete{
		StageInstance: &discordgo.StageInstance{ID: "st-1", GuildID: "g1", ChannelID: "st-ch", Topic: "Q&A Session"},
	})
	// Seeded st-seed also updates without silent miss.
	env.svc.OnStageInstanceUpdate(env.ctx, env.client, &discordgo.StageInstanceEventUpdate{
		StageInstance: &discordgo.StageInstance{ID: "st-seed", GuildID: "g1", ChannelID: "st-ch", Topic: "Updated Seeded Stage", PrivacyLevel: discordgo.StageInstancePrivacyLevelGuildOnly},
	})
	embeds = env.client.snapshotEmbeds()
	if len(embeds) != 4 {
		t.Fatalf("expected 4 stage embeds, got %d: %+v", len(embeds), embeds)
	}
}

func TestThreadsStickersScheduledEventsAutoModIntegrationsAndAuditLog(t *testing.T) {
	env := setupEnv(t, false)
	enableAllCategories(t, env, "g1", "srv-ch")

	// Seed guild stickers via OnGuildCreate (0 logs) and thread via OnThreadListSync (0 logs).
	env.svc.OnGuildCreate(env.ctx, env.client, &discordgo.GuildCreate{
		Guild: &discordgo.Guild{
			ID:       "g1",
			Stickers: []*discordgo.Sticker{{ID: "stk-1", Name: "wave"}},
		},
	}, nil)
	env.svc.OnThreadListSync(env.ctx, env.client, &discordgo.ThreadListSync{
		GuildID: "g1",
		Threads: []*discordgo.Channel{{ID: "th-sync", GuildID: "g1", Name: "synced-thread", ParentID: "ch-1", Type: discordgo.ChannelTypeGuildPublicThread}},
	})
	if len(env.client.snapshotEmbeds()) != 0 {
		t.Fatal("expected guild create sticker seed and OnThreadListSync to emit 0 logs")
	}

	// Cache-miss silent seeding on update handlers.
	env.svc.OnThreadUpdate(env.ctx, env.client, &discordgo.ThreadUpdate{
		Channel: &discordgo.Channel{ID: "th-miss", GuildID: "g1", Name: "miss", Type: discordgo.ChannelTypeGuildPublicThread},
	})
	env.svc.OnGuildStickersUpdate(env.ctx, env.client, &discordgo.GuildStickersUpdate{
		GuildID:  "g2",
		Stickers: []*discordgo.Sticker{{ID: "stk-g2", Name: "g2-sticker"}},
	})
	env.svc.OnGuildScheduledEventUpdate(env.ctx, env.client, &discordgo.GuildScheduledEventUpdate{
		GuildScheduledEvent: &discordgo.GuildScheduledEvent{ID: "se-miss", GuildID: "g1", Name: "miss"},
	})
	env.svc.OnAutoModRuleUpdate(env.ctx, env.client, &discordgo.AutoModerationRuleUpdate{
		AutoModerationRule: &discordgo.AutoModerationRule{ID: "am-miss", GuildID: "g1", Name: "miss"},
	})
	if len(env.client.snapshotEmbeds()) != 0 {
		t.Fatal("expected cache-miss updates on thread, sticker, scheduled event, automod rule to seed silently")
	}

	// 1. Threads.
	env.svc.OnThreadCreate(env.ctx, env.client, &discordgo.ThreadCreate{
		Channel: &discordgo.Channel{ID: "th-1", GuildID: "g1", ParentID: "ch-1", Name: "bug-report", Type: discordgo.ChannelTypeGuildPublicThread},
	})
	env.svc.OnThreadUpdate(env.ctx, env.client, &discordgo.ThreadUpdate{
		Channel: &discordgo.Channel{
			ID: "th-1", GuildID: "g1", ParentID: "ch-1", Name: "bug-report-v2", Type: discordgo.ChannelTypeGuildPublicThread,
			ThreadMetadata: &discordgo.ThreadMetadata{Archived: true, Locked: true},
		},
	})
	env.svc.OnThreadMembersUpdate(env.ctx, env.client, &discordgo.ThreadMembersUpdate{
		ID:             "th-1",
		GuildID:        "g1",
		MemberCount:    2,
		AddedMembers:   []discordgo.AddedThreadMember{{ThreadMember: &discordgo.ThreadMember{UserID: "u1"}}},
		RemovedMembers: []string{"u2"},
	})
	env.svc.OnThreadMemberUpdate(env.ctx, env.client, &discordgo.ThreadMemberUpdate{
		GuildID:      "g1",
		ThreadMember: &discordgo.ThreadMember{ID: "th-1", UserID: "u1", Flags: 1},
	})
	env.svc.OnThreadDelete(env.ctx, env.client, &discordgo.ThreadDelete{
		Channel: &discordgo.Channel{ID: "th-1", GuildID: "g1", ParentID: "ch-1"},
	})

	// 2. Stickers (add/rename/remove against g1 seeded baseline).
	env.svc.OnGuildStickersUpdate(env.ctx, env.client, &discordgo.GuildStickersUpdate{
		GuildID: "g1",
		Stickers: []*discordgo.Sticker{
			{ID: "stk-1", Name: "wave-v2"},
			{ID: "stk-2", Name: "hype"},
		},
	})

	// 3. Scheduled Events.
	start := time.Now().UTC().Add(time.Hour)
	env.svc.OnGuildScheduledEventCreate(env.ctx, env.client, &discordgo.GuildScheduledEventCreate{
		GuildScheduledEvent: &discordgo.GuildScheduledEvent{
			ID: "se-1", GuildID: "g1", ChannelID: "vc-1", Name: "Game Night",
			ScheduledStartTime: start, Status: discordgo.GuildScheduledEventStatusScheduled,
			EntityType: discordgo.GuildScheduledEventEntityTypeVoice,
		},
	})
	env.svc.OnGuildScheduledEventUpdate(env.ctx, env.client, &discordgo.GuildScheduledEventUpdate{
		GuildScheduledEvent: &discordgo.GuildScheduledEvent{
			ID: "se-1", GuildID: "g1", ChannelID: "vc-1", Name: "Game Night LIVE",
			ScheduledStartTime: start, Status: discordgo.GuildScheduledEventStatusActive,
			EntityType: discordgo.GuildScheduledEventEntityTypeVoice,
		},
	})
	env.svc.OnGuildScheduledEventUserAdd(env.ctx, env.client, &discordgo.GuildScheduledEventUserAdd{
		GuildID: "g1", GuildScheduledEventID: "se-1", UserID: "u1",
	})
	env.svc.OnGuildScheduledEventUserRemove(env.ctx, env.client, &discordgo.GuildScheduledEventUserRemove{
		GuildID: "g1", GuildScheduledEventID: "se-1", UserID: "u1",
	})
	env.svc.OnGuildScheduledEventDelete(env.ctx, env.client, &discordgo.GuildScheduledEventDelete{
		GuildScheduledEvent: &discordgo.GuildScheduledEvent{ID: "se-1", GuildID: "g1", Name: "Game Night LIVE"},
	})

	// 4. AutoMod.
	enabledTrue := true
	enabledFalse := false
	env.svc.OnAutoModRuleCreate(env.ctx, env.client, &discordgo.AutoModerationRuleCreate{
		AutoModerationRule: &discordgo.AutoModerationRule{
			ID: "am-1", GuildID: "g1", Name: "Block Bad Words", Enabled: &enabledTrue,
			TriggerType: discordgo.AutoModerationEventTriggerKeyword,
		},
	})
	env.svc.OnAutoModRuleUpdate(env.ctx, env.client, &discordgo.AutoModerationRuleUpdate{
		AutoModerationRule: &discordgo.AutoModerationRule{
			ID: "am-1", GuildID: "g1", Name: "Block Bad Words Strict", Enabled: &enabledFalse,
			TriggerType: discordgo.AutoModerationEventTriggerKeyword,
		},
	})
	env.svc.OnAutoModActionExecution(env.ctx, env.client, &discordgo.AutoModerationActionExecution{
		GuildID:        "g1",
		RuleID:         "am-1",
		UserID:         "u1",
		ChannelID:      "ch-1",
		MatchedKeyword: "badword",
		Content:        "badword message",
		Action:         discordgo.AutoModerationAction{Type: discordgo.AutoModerationRuleActionBlockMessage},
	})
	env.svc.OnAutoModRuleDelete(env.ctx, env.client, &discordgo.AutoModerationRuleDelete{
		AutoModerationRule: &discordgo.AutoModerationRule{ID: "am-1", GuildID: "g1", Name: "Block Bad Words Strict"},
	})

	// 5. Webhooks, Integrations, AuditLog, CommandPermissions.
	env.svc.OnWebhooksUpdate(env.ctx, env.client, &discordgo.WebhooksUpdate{GuildID: "g1", ChannelID: "ch-1"})
	env.svc.OnGuildIntegrationsUpdate(env.ctx, env.client, &discordgo.GuildIntegrationsUpdate{GuildID: "g1"})
	env.svc.OnIntegrationCreate(env.ctx, env.client, &discordgo.IntegrationCreate{
		GuildID:     "g1",
		Integration: &discordgo.Integration{ID: "int-1", Name: "Twitch", Type: "twitch", Enabled: true},
	})
	env.svc.OnIntegrationUpdate(env.ctx, env.client, &discordgo.IntegrationUpdate{
		GuildID:     "g1",
		Integration: &discordgo.Integration{ID: "int-1", Name: "Twitch", Type: "twitch", Enabled: false},
	})
	env.svc.OnIntegrationDelete(env.ctx, env.client, &discordgo.IntegrationDelete{
		GuildID: "g1", ID: "int-1", ApplicationID: "app-1",
	})
	action := discordgo.AuditLogActionMemberKick
	env.svc.OnGuildAuditLogEntryCreate(env.ctx, env.client, &discordgo.GuildAuditLogEntryCreate{
		GuildID: "g1",
		AuditLogEntry: &discordgo.AuditLogEntry{
			ID: "al-1", UserID: "mod-1", TargetID: "u2", ActionType: &action, Reason: "spam",
		},
	})
	env.svc.OnApplicationCommandPermissionsUpdate(env.ctx, env.client, &discordgo.ApplicationCommandPermissionsUpdate{
		GuildApplicationCommandPermissions: &discordgo.GuildApplicationCommandPermissions{
			ID: "cmd-1", ApplicationID: "app-1", GuildID: "g1",
			Permissions: []*discordgo.ApplicationCommandPermissions{{ID: "r1", Permission: true}},
		},
	})

	embeds := env.client.snapshotEmbeds()
	// 5 thread + 1 sticker + 5 scheduled + 4 automod + 7 integrations/audit = 22 embeds.
	if len(embeds) != 22 {
		t.Fatalf("expected 22 embeds, got %d: %+v", len(embeds), embeds)
	}
	// Verify cached name fallback on OnThreadDelete when t.Name == "".
	if !strings.Contains(embeds[4].embed.Fields[0].Value, "bug-report-v2") {
		t.Fatalf("expected ThreadDelete to use cached thread name 'bug-report-v2', got %+v", embeds[4].embed.Fields)
	}
}

func dispatchSessionEvent(t *testing.T, s *discordgo.Session, eventType string, ev interface{}) {
	t.Helper()
	sv := reflect.ValueOf(s).Elem()
	handlersField := sv.FieldByName("handlers")
	handlersMap := reflect.NewAt(handlersField.Type(), unsafe.Pointer(handlersField.UnsafeAddr())).Elem()
	list := handlersMap.MapIndex(reflect.ValueOf(eventType))
	if !list.IsValid() || list.Len() == 0 {
		t.Fatalf("no session handler registered for %q", eventType)
	}
	for i := 0; i < list.Len(); i++ {
		ehi := list.Index(i).Elem()
		ehField := ehi.FieldByName("eventHandler")
		eh := reflect.NewAt(ehField.Type(), unsafe.Pointer(ehField.UnsafeAddr())).Elem().Interface().(discordgo.EventHandler)
		eh.Handle(s, ev)
	}
}

func TestBindSessionDispatchesRawReactionRemoveEmojiAndStageEvents(t *testing.T) {
	env := setupEnv(t, false)
	enableAllCategories(t, env, "g1", "bind-ch")

	session := &discordgo.Session{StateEnabled: false, SyncEvents: true}
	logging.BindSession(context.Background(), session, env.client, env.svc)

	// 1. MESSAGE_REACTION_REMOVE_EMOJI via raw *discordgo.Event.
	dispatchSessionEvent(t, session, "__EVENT__", &discordgo.Event{
		Type: "MESSAGE_REACTION_REMOVE_EMOJI",
		RawData: json.RawMessage(`{
			"guild_id": "g1",
			"channel_id": "ch-1",
			"message_id": "m-raw-1",
			"emoji": {"id": "77", "name": "party"}
		}`),
	})

	// 2. STAGE_INSTANCE_CREATE with Struct == nil and RawData populated (discordgo v0.29.0 quirk).
	dispatchSessionEvent(t, session, "__EVENT__", &discordgo.Event{
		Type:   "STAGE_INSTANCE_CREATE",
		Struct: nil,
		RawData: json.RawMessage(`{
			"id": "st-raw-1",
			"guild_id": "g1",
			"channel_id": "st-ch",
			"topic": "Live Stage",
			"privacy_level": 2
		}`),
	})

	embeds := env.client.snapshotEmbeds()
	if len(embeds) != 2 {
		t.Fatalf("expected 2 embeds from raw BindSession dispatch, got %d: %+v", len(embeds), embeds)
	}
	if embeds[0].embed.Title != "Reaction Emoji Cleared" || embeds[0].channelID != "bind-ch" {
		t.Fatalf("unexpected reaction remove emoji embed: %+v", embeds[0])
	}
	if embeds[1].embed.Title != "Stage Started" || embeds[1].channelID != "bind-ch" {
		t.Fatalf("unexpected stage create embed: %+v", embeds[1])
	}
}

func TestOnInteractionCreateNilDataAndNilOptionGuards(t *testing.T) {
	env := setupEnv(t, false)
	enableAllCategories(t, env, "g1", "int-ch")

	// 1. InteractionApplicationCommand with Data == nil must not panic.
	env.svc.OnInteractionCreate(env.ctx, env.client, &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			ID:        "int-nil-data",
			GuildID:   "g1",
			ChannelID: "ch-1",
			Type:      discordgo.InteractionApplicationCommand,
			Data:      nil,
			Member:    &discordgo.Member{User: &discordgo.User{ID: "u1", Username: "alice", Discriminator: "0"}},
		},
	})
	if embeds := env.client.snapshotEmbeds(); len(embeds) != 0 {
		t.Fatalf("expected 0 embeds when interaction Data is nil, got %+v", embeds)
	}

	// 2. InteractionApplicationCommand with nil element in Options must not panic.
	env.svc.OnInteractionCreate(env.ctx, env.client, &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			ID:        "int-nil-opt",
			GuildID:   "g1",
			ChannelID: "ch-1",
			Type:      discordgo.InteractionApplicationCommand,
			Data: discordgo.ApplicationCommandInteractionData{
				Name:    "settings",
				Options: []*discordgo.ApplicationCommandInteractionDataOption{nil},
			},
			Member: &discordgo.Member{User: &discordgo.User{ID: "u1", Username: "alice", Discriminator: "0"}},
		},
	})
	embeds := env.client.snapshotEmbeds()
	if len(embeds) != 1 || embeds[0].embed.Title != "Slash Command Used" {
		t.Fatalf("expected 1 Slash Command Used embed when Options contains nil, got %+v", embeds)
	}
}

func emitAll77Events(t *testing.T, env *testEnv, guildID string) {
	t.Helper()

	// Seed baselines silently via OnGuildCreate (guild, channel, role, emoji, sticker, member).
	env.svc.OnGuildCreate(env.ctx, env.client, &discordgo.GuildCreate{
		Guild: &discordgo.Guild{
			ID:       guildID,
			Name:     "Kekse",
			Roles:    []*discordgo.Role{{ID: "r-seed", Name: "Member"}},
			Channels: []*discordgo.Channel{{ID: "ch-seed", GuildID: guildID, Name: "general"}},
			Emojis:   []*discordgo.Emoji{{ID: "e-seed", Name: "wave"}},
			Stickers: []*discordgo.Sticker{{ID: "stk-seed", Name: "wave"}},
			Members: []*discordgo.Member{
				{GuildID: guildID, User: &discordgo.User{ID: "u-seed", Username: "alice", Avatar: "av1", Discriminator: "0"}, Pending: true},
			},
		},
	}, nil)

	// 1-6: Moderation (6)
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
			GuildID:     guildID,
			EventType:   string(tc.ev),
			Action:      tc.action,
			TargetID:    "u-seed",
			ModeratorID: "mod-1",
			Reason:      "test",
		})
	}

	// 7-13: Messages (7)
	editedAt := time.Now().UTC()
	env.svc.OnMessageCreate(env.ctx, env.client, &discordgo.MessageCreate{
		Message: &discordgo.Message{ID: "m-1", GuildID: guildID, ChannelID: "ch-seed", Author: &discordgo.User{ID: "u-seed", Username: "alice", Discriminator: "0"}, Content: "hi"},
	})
	env.svc.OnMessageUpdate(env.ctx, env.client, &discordgo.MessageUpdate{
		Message: &discordgo.Message{ID: "m-1", GuildID: guildID, ChannelID: "ch-seed", Author: &discordgo.User{ID: "u-seed", Username: "alice", Discriminator: "0"}, Content: "hi edited", EditedTimestamp: &editedAt},
	})
	env.svc.OnMessageDelete(env.ctx, env.client, &discordgo.MessageDelete{
		Message: &discordgo.Message{ID: "m-1", GuildID: guildID, ChannelID: "ch-seed"},
	})
	env.svc.OnMessageDeleteBulk(env.ctx, env.client, &discordgo.MessageDeleteBulk{
		GuildID: guildID, ChannelID: "ch-seed", Messages: []string{"m-2", "m-3"},
	})
	env.svc.OnChannelPinsUpdate(env.ctx, env.client, &discordgo.ChannelPinsUpdate{
		GuildID: guildID, ChannelID: "ch-seed", LastPinTimestamp: "2026-12-14T16:00:00Z",
	})
	env.svc.OnMessagePollVoteAdd(env.ctx, env.client, &discordgo.MessagePollVoteAdd{
		GuildID: guildID, ChannelID: "ch-seed", MessageID: "m-poll", UserID: "u-seed", AnswerID: 1,
	})
	env.svc.OnMessagePollVoteRemove(env.ctx, env.client, &discordgo.MessagePollVoteRemove{
		GuildID: guildID, ChannelID: "ch-seed", MessageID: "m-poll", UserID: "u-seed", AnswerID: 1,
	})

	// 14-17: Reactions (4)
	env.svc.OnMessageReactionAdd(env.ctx, env.client, &discordgo.MessageReactionAdd{
		MessageReaction: &discordgo.MessageReaction{GuildID: guildID, ChannelID: "ch-seed", MessageID: "m-r", UserID: "u-seed", Emoji: discordgo.Emoji{Name: "👍"}},
	})
	env.svc.OnMessageReactionRemove(env.ctx, env.client, &discordgo.MessageReactionRemove{
		MessageReaction: &discordgo.MessageReaction{GuildID: guildID, ChannelID: "ch-seed", MessageID: "m-r", UserID: "u-seed", Emoji: discordgo.Emoji{Name: "👍"}},
	})
	env.svc.OnMessageReactionRemoveAll(env.ctx, env.client, &discordgo.MessageReactionRemoveAll{
		MessageReaction: &discordgo.MessageReaction{GuildID: guildID, ChannelID: "ch-seed", MessageID: "m-r"},
	})
	env.svc.OnMessageReactionRemoveEmoji(env.ctx, env.client, logging.ReactionRemoveEmojiEvent{
		GuildID: guildID, ChannelID: "ch-seed", MessageID: "m-r", Emoji: discordgo.Emoji{Name: "🔥"},
	})

	// 18-22: Threads (5)
	env.svc.OnThreadCreate(env.ctx, env.client, &discordgo.ThreadCreate{
		Channel: &discordgo.Channel{ID: "th-1", GuildID: guildID, ParentID: "ch-seed", Name: "thread-1", Type: discordgo.ChannelTypeGuildPublicThread},
	})
	env.svc.OnThreadUpdate(env.ctx, env.client, &discordgo.ThreadUpdate{
		Channel: &discordgo.Channel{ID: "th-1", GuildID: guildID, ParentID: "ch-seed", Name: "thread-1-upd", Type: discordgo.ChannelTypeGuildPublicThread},
	})
	env.svc.OnThreadMembersUpdate(env.ctx, env.client, &discordgo.ThreadMembersUpdate{
		ID: "th-1", GuildID: guildID, MemberCount: 1, AddedMembers: []discordgo.AddedThreadMember{{ThreadMember: &discordgo.ThreadMember{UserID: "u-seed"}}},
	})
	env.svc.OnThreadMemberUpdate(env.ctx, env.client, &discordgo.ThreadMemberUpdate{
		GuildID: guildID, ThreadMember: &discordgo.ThreadMember{ID: "th-1", UserID: "u-seed", Flags: 1},
	})
	env.svc.OnThreadDelete(env.ctx, env.client, &discordgo.ThreadDelete{
		Channel: &discordgo.Channel{ID: "th-1", GuildID: guildID, ParentID: "ch-seed"},
	})

	// 23-32: Member & Profile (10)
	env.svc.OnGuildMemberAdd(env.ctx, env.client, &discordgo.GuildMemberAdd{
		Member: &discordgo.Member{GuildID: guildID, User: &discordgo.User{ID: "u-new", Username: "bob", Discriminator: "0"}},
	}, nil)
	boostTime := time.Now().UTC()
	timeoutUntil := time.Now().UTC().Add(time.Hour)
	newTag := logging.ServerTag{IdentityGuildID: "sg1", IdentityEnabled: true, Tag: "TAG"}
	env.svc.OnGuildMemberUpdate(env.ctx, env.client, &discordgo.GuildMemberUpdate{
		Member: &discordgo.Member{
			GuildID:                    guildID,
			Nick:                       "AliceNick",
			Avatar:                     "gav-new",
			Roles:                      []string{"r-seed"},
			Pending:                    false,
			PremiumSince:               &boostTime,
			CommunicationDisabledUntil: &timeoutUntil,
			User:                       &discordgo.User{ID: "u-seed", Username: "alice2", GlobalName: "Alice Two", Avatar: "av1", Discriminator: "0"},
		},
	}, &newTag)
	env.svc.OnGuildMemberRemove(env.ctx, env.client, &discordgo.GuildMemberRemove{
		Member: &discordgo.Member{GuildID: guildID, User: &discordgo.User{ID: "u-new", Username: "bob", Discriminator: "0"}},
	})

	// 33-37: Presence & Activity (5)
	env.svc.OnPresenceUpdate(env.ctx, env.client, &discordgo.PresenceUpdate{
		GuildID: guildID,
		Presence: discordgo.Presence{
			User:         &discordgo.User{ID: "u-seed", Username: "alice2", Discriminator: "0"},
			Status:       discordgo.StatusOnline,
			ClientStatus: discordgo.ClientStatus{Desktop: discordgo.StatusOnline},
			Activities: []*discordgo.Activity{
				{Type: discordgo.ActivityTypeGame, Name: "Chess"},
				{Type: discordgo.ActivityTypeListening, Name: "Spotify", Details: "Track", State: "Artist"},
				{Type: discordgo.ActivityTypeCustom, State: "Busy", Emoji: discordgo.Emoji{Name: "💻"}},
			},
		},
	})

	// 38: Typing (1)
	env.svc.OnTypingStart(env.ctx, env.client, &discordgo.TypingStart{GuildID: guildID, ChannelID: "ch-seed", UserID: "u-seed"})

	// 39-49: Voice & Stage (11)
	env.svc.OnVoiceStateUpdate(env.ctx, env.client, &discordgo.VoiceStateUpdate{
		VoiceState: &discordgo.VoiceState{GuildID: guildID, UserID: "u-seed", ChannelID: "vc-1"},
	})
	env.svc.OnVoiceStateUpdate(env.ctx, env.client, &discordgo.VoiceStateUpdate{
		VoiceState: &discordgo.VoiceState{GuildID: guildID, UserID: "u-seed", ChannelID: "vc-2"},
	})
	env.svc.OnVoiceStateUpdate(env.ctx, env.client, &discordgo.VoiceStateUpdate{
		VoiceState: &discordgo.VoiceState{GuildID: guildID, UserID: "u-seed", ChannelID: "vc-2", SelfMute: true, SelfDeaf: true, SelfStream: true, SelfVideo: true, Suppress: true},
	})
	env.svc.OnVoiceStateUpdate(env.ctx, env.client, &discordgo.VoiceStateUpdate{
		VoiceState: &discordgo.VoiceState{GuildID: guildID, UserID: "u-seed", ChannelID: "", SelfMute: true, SelfDeaf: true, SelfStream: true, SelfVideo: true, Suppress: true},
	})
	env.svc.OnStageInstanceCreate(env.ctx, env.client, &discordgo.StageInstanceEventCreate{
		StageInstance: &discordgo.StageInstance{ID: "st-1", GuildID: guildID, ChannelID: "vc-1", Topic: "Topic 1"},
	})
	env.svc.OnStageInstanceUpdate(env.ctx, env.client, &discordgo.StageInstanceEventUpdate{
		StageInstance: &discordgo.StageInstance{ID: "st-1", GuildID: guildID, ChannelID: "vc-1", Topic: "Topic 2"},
	})
	env.svc.OnStageInstanceDelete(env.ctx, env.client, &discordgo.StageInstanceEventDelete{
		StageInstance: &discordgo.StageInstance{ID: "st-1", GuildID: guildID, ChannelID: "vc-1", Topic: "Topic 2"},
	})

	// 50-60: Server & Expressions (11)
	env.svc.OnGuildUpdate(env.ctx, env.client, &discordgo.GuildUpdate{
		Guild: &discordgo.Guild{ID: guildID, Name: "Beta"},
	})
	env.svc.OnChannelCreate(env.ctx, env.client, &discordgo.ChannelCreate{
		Channel: &discordgo.Channel{ID: "ch-2", GuildID: guildID, Name: "news", Type: discordgo.ChannelTypeGuildText},
	})
	env.svc.OnChannelUpdate(env.ctx, env.client, &discordgo.ChannelUpdate{
		Channel: &discordgo.Channel{ID: "ch-2", GuildID: guildID, Name: "news-upd", Type: discordgo.ChannelTypeGuildText},
	})
	env.svc.OnChannelDelete(env.ctx, env.client, &discordgo.ChannelDelete{
		Channel: &discordgo.Channel{ID: "ch-2", GuildID: guildID, Name: "news-upd", Type: discordgo.ChannelTypeGuildText},
	})
	env.svc.OnGuildRoleCreate(env.ctx, env.client, &discordgo.GuildRoleCreate{
		GuildRole: &discordgo.GuildRole{GuildID: guildID, Role: &discordgo.Role{ID: "r-new", Name: "Mod"}},
	})
	env.svc.OnGuildRoleUpdate(env.ctx, env.client, &discordgo.GuildRoleUpdate{
		GuildRole: &discordgo.GuildRole{GuildID: guildID, Role: &discordgo.Role{ID: "r-new", Name: "Moderator"}},
	})
	env.svc.OnGuildRoleDelete(env.ctx, env.client, &discordgo.GuildRoleDelete{GuildID: guildID, RoleID: "r-new"})
	env.svc.OnInviteCreate(env.ctx, env.client, &discordgo.InviteCreate{
		GuildID: guildID, ChannelID: "ch-seed", Invite: &discordgo.Invite{Code: "inv-1"},
	})
	env.svc.OnInviteDelete(env.ctx, env.client, &discordgo.InviteDelete{
		GuildID: guildID, ChannelID: "ch-seed", Code: "inv-1",
	})
	env.svc.OnGuildEmojisUpdate(env.ctx, env.client, &discordgo.GuildEmojisUpdate{
		GuildID: guildID, Emojis: []*discordgo.Emoji{{ID: "e-seed", Name: "wave2"}},
	})
	env.svc.OnGuildStickersUpdate(env.ctx, env.client, &discordgo.GuildStickersUpdate{
		GuildID: guildID, Stickers: []*discordgo.Sticker{{ID: "stk-seed", Name: "wave2"}},
	})

	// 61-65: Scheduled Events (5)
	env.svc.OnGuildScheduledEventCreate(env.ctx, env.client, &discordgo.GuildScheduledEventCreate{
		GuildScheduledEvent: &discordgo.GuildScheduledEvent{ID: "se-1", GuildID: guildID, Name: "Party", ScheduledStartTime: editedAt},
	})
	env.svc.OnGuildScheduledEventUpdate(env.ctx, env.client, &discordgo.GuildScheduledEventUpdate{
		GuildScheduledEvent: &discordgo.GuildScheduledEvent{ID: "se-1", GuildID: guildID, Name: "Party v2", ScheduledStartTime: editedAt},
	})
	env.svc.OnGuildScheduledEventUserAdd(env.ctx, env.client, &discordgo.GuildScheduledEventUserAdd{
		GuildID: guildID, GuildScheduledEventID: "se-1", UserID: "u-seed",
	})
	env.svc.OnGuildScheduledEventUserRemove(env.ctx, env.client, &discordgo.GuildScheduledEventUserRemove{
		GuildID: guildID, GuildScheduledEventID: "se-1", UserID: "u-seed",
	})
	env.svc.OnGuildScheduledEventDelete(env.ctx, env.client, &discordgo.GuildScheduledEventDelete{
		GuildScheduledEvent: &discordgo.GuildScheduledEvent{ID: "se-1", GuildID: guildID, Name: "Party v2"},
	})

	// 66-69: AutoMod (4)
	en := true
	env.svc.OnAutoModRuleCreate(env.ctx, env.client, &discordgo.AutoModerationRuleCreate{
		AutoModerationRule: &discordgo.AutoModerationRule{ID: "am-1", GuildID: guildID, Name: "Rule1", Enabled: &en},
	})
	env.svc.OnAutoModRuleUpdate(env.ctx, env.client, &discordgo.AutoModerationRuleUpdate{
		AutoModerationRule: &discordgo.AutoModerationRule{ID: "am-1", GuildID: guildID, Name: "Rule2", Enabled: &en},
	})
	env.svc.OnAutoModActionExecution(env.ctx, env.client, &discordgo.AutoModerationActionExecution{
		GuildID: guildID, RuleID: "am-1", UserID: "u-seed", ChannelID: "ch-seed",
	})
	env.svc.OnAutoModRuleDelete(env.ctx, env.client, &discordgo.AutoModerationRuleDelete{
		AutoModerationRule: &discordgo.AutoModerationRule{ID: "am-1", GuildID: guildID, Name: "Rule2"},
	})

	// 70-77: Webhooks & Integrations (8)
	env.svc.OnWebhooksUpdate(env.ctx, env.client, &discordgo.WebhooksUpdate{GuildID: guildID, ChannelID: "ch-seed"})
	env.svc.OnGuildIntegrationsUpdate(env.ctx, env.client, &discordgo.GuildIntegrationsUpdate{GuildID: guildID})
	env.svc.OnIntegrationCreate(env.ctx, env.client, &discordgo.IntegrationCreate{
		GuildID: guildID, Integration: &discordgo.Integration{ID: "i-1", Name: "Int", Type: "twitch"},
	})
	env.svc.OnIntegrationUpdate(env.ctx, env.client, &discordgo.IntegrationUpdate{
		GuildID: guildID, Integration: &discordgo.Integration{ID: "i-1", Name: "Int", Type: "twitch", Enabled: true},
	})
	env.svc.OnIntegrationDelete(env.ctx, env.client, &discordgo.IntegrationDelete{
		GuildID: guildID, ID: "i-1",
	})
	act := discordgo.AuditLogActionMemberKick
	env.svc.OnGuildAuditLogEntryCreate(env.ctx, env.client, &discordgo.GuildAuditLogEntryCreate{
		GuildID: guildID, AuditLogEntry: &discordgo.AuditLogEntry{ID: "al-1", UserID: "mod-1", ActionType: &act},
	})
	env.svc.OnApplicationCommandPermissionsUpdate(env.ctx, env.client, &discordgo.ApplicationCommandPermissionsUpdate{
		GuildApplicationCommandPermissions: &discordgo.GuildApplicationCommandPermissions{ID: "cmd-1", ApplicationID: "app-1", GuildID: guildID},
	})
	env.svc.OnInteractionCreate(env.ctx, env.client, &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			ID:        "int-1",
			GuildID:   guildID,
			ChannelID: "ch-seed",
			Type:      discordgo.InteractionApplicationCommand,
			Data:      discordgo.ApplicationCommandInteractionData{Name: "ping"},
			Member:    &discordgo.Member{User: &discordgo.User{ID: "u-seed", Username: "alice2", Discriminator: "0"}},
		},
	})
}

func TestAll77Events77ChannelsPerEventRoutingAndModeSwitch(t *testing.T) {
	allEvents := store.AllEvents()
	if len(allEvents) != 77 {
		t.Fatalf("expected 77 canonical events, got %d", len(allEvents))
	}
	allCats := store.AllCategories()
	if len(allCats) != 12 {
		t.Fatalf("expected 12 canonical categories, got %d", len(allCats))
	}

	// 1. per_event mode: 77 distinct channels (ch-00 .. ch-76), 1 per event type.
	env := setupEnv(t, false)
	if err := env.logs.SetRoutingMode(env.ctx, "g1", store.RoutingModePerEvent); err != nil {
		t.Fatalf("SetRoutingMode(per_event) failed: %v", err)
	}
	if err := env.logs.SetSingleChannel(env.ctx, "g1", "single-ch"); err != nil {
		t.Fatalf("SetSingleChannel failed: %v", err)
	}
	for i, cat := range allCats {
		if err := env.logs.SetCategoryEnabled(env.ctx, "g1", cat, true); err != nil {
			t.Fatalf("SetCategoryEnabled(%s) failed: %v", cat, err)
		}
		if err := env.logs.SetCategoryChannel(env.ctx, "g1", cat, fmt.Sprintf("cat-%02d", i)); err != nil {
			t.Fatalf("SetCategoryChannel(%s) failed: %v", cat, err)
		}
	}
	for i, ev := range allEvents {
		if err := env.logs.SetEventEnabled(env.ctx, "g1", ev, true); err != nil {
			t.Fatalf("SetEventEnabled(%s) failed: %v", ev, err)
		}
		if err := env.logs.SetEventChannel(env.ctx, "g1", ev, fmt.Sprintf("ch-%02d", i)); err != nil {
			t.Fatalf("SetEventChannel(%s) failed: %v", ev, err)
		}
	}

	emitAll77Events(t, env, "g1")
	embeds := env.client.snapshotEmbeds()
	if len(embeds) != 77 {
		t.Fatalf("per_event: expected 77 embeds across all 77 event types, got %d", len(embeds))
	}
	uniqueChannels := make(map[string]int, 77)
	for _, e := range embeds {
		uniqueChannels[e.channelID]++
	}
	if len(uniqueChannels) != 77 {
		t.Fatalf("per_event: expected 77 unique destination channels, got %d (%v)", len(uniqueChannels), uniqueChannels)
	}

	// 2. Switch the same guild g1 to per_category mode: all 77 events route to the 12 category channels.
	if err := env.logs.SetRoutingMode(env.ctx, "g1", store.RoutingModePerCategory); err != nil {
		t.Fatalf("SetRoutingMode(per_category) failed: %v", err)
	}
	env.client.reset()
	env.svc = logging.NewService(env.logs, env.guilds, nil)
	emitAll77Events(t, env, "g1")
	embeds2 := env.client.snapshotEmbeds()
	if len(embeds2) != 77 {
		t.Fatalf("per_category: expected 77 embeds, got %d", len(embeds2))
	}
	uniqueCats := make(map[string]int, 12)
	for _, e := range embeds2 {
		if !strings.HasPrefix(e.channelID, "cat-") {
			t.Fatalf("per_category: expected cat-* channel, got %q", e.channelID)
		}
		uniqueCats[e.channelID]++
	}
	if len(uniqueCats) != 12 {
		t.Fatalf("per_category: expected 12 unique category channels, got %d (%v)", len(uniqueCats), uniqueCats)
	}

	// 3. Switch the same guild g1 to single mode: all 77 events route to 1 shared channel.
	if err := env.logs.SetRoutingMode(env.ctx, "g1", store.RoutingModeSingle); err != nil {
		t.Fatalf("SetRoutingMode(single) failed: %v", err)
	}
	env.client.reset()
	env.svc = logging.NewService(env.logs, env.guilds, nil)
	emitAll77Events(t, env, "g1")
	embeds3 := env.client.snapshotEmbeds()
	if len(embeds3) != 77 {
		t.Fatalf("single: expected 77 embeds, got %d", len(embeds3))
	}
	for _, e := range embeds3 {
		if e.channelID != "single-ch" {
			t.Fatalf("single: expected all 77 events to route to single-ch, got %q", e.channelID)
		}
	}
}

func TestPlainTextSanitizesMassMentionsAndCacheClearGuild(t *testing.T) {
	rendered := logging.RenderPlainText(logging.LogEntry{
		EventType: store.LogEventMessageEdit,
		Title:     "Message Edited",
		Fields: []logging.LogField{
			{Name: "After", Value: "hello @everyone and @here"},
		},
	})
	if strings.Contains(rendered, "@everyone") || strings.Contains(rendered, "@here") {
		t.Fatalf("expected @everyone and @here to be escaped, got %q", rendered)
	}

	cache := logging.NewStateCache()
	cache.SetGuild("g-clear", logging.GuildSnapshot{Name: "Temp"})
	cache.SetPresence("g-clear", "u-1", logging.PresenceSnapshot{Status: "online"})
	cache.ClearGuild("g-clear")
	if _, ok := cache.GetGuild("g-clear"); ok {
		t.Fatal("expected guild to be cleared from StateCache")
	}
	if _, ok := cache.GetPresence("g-clear", "u-1"); ok {
		t.Fatal("expected presence to be cleared from StateCache")
	}
}

