package main

import (
	"context"
	"database/sql"
	"io"
	"log/slog"
	"strings"
	"sync"
	"testing"
	"time"

	"alpha-bot/internal/store"
	"github.com/bwmarrin/discordgo"
)

type recordedEmbed struct {
	channelID string
	embed     *discordgo.MessageEmbed
}

type recordedText struct {
	channelID string
	content   string
}

type recordedBan struct {
	guildID           string
	userID            string
	reason            string
	deleteMessageDays int
}

type recordedUnban struct {
	guildID string
	userID  string
}

type fakeClient struct {
	mu        sync.Mutex
	botUserID string
	responses []*discordgo.InteractionResponse
	embeds    []recordedEmbed
	texts     []recordedText
	bans      []recordedBan
	unbans    []recordedUnban
}

func (f *fakeClient) BotUserID() string        { return f.botUserID }
func (f *fakeClient) GuildName(string) string  { return "Test Guild" }
func (f *fakeClient) ChannelName(string) string { return "mod-logs" }
func (f *fakeClient) RoleName(string, string) string {
	return "Member"
}

func (f *fakeClient) InteractionRespond(_ *discordgo.Interaction, resp *discordgo.InteractionResponse) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.responses = append(f.responses, resp)
	return nil
}

func (f *fakeClient) ChannelMessageSend(channelID, content string) (*discordgo.Message, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.texts = append(f.texts, recordedText{channelID: channelID, content: content})
	return &discordgo.Message{}, nil
}

func (f *fakeClient) ChannelMessageSendEmbed(channelID string, embed *discordgo.MessageEmbed) (*discordgo.Message, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.embeds = append(f.embeds, recordedEmbed{channelID: channelID, embed: embed})
	return &discordgo.Message{}, nil
}

func (f *fakeClient) ChannelMessageSendComplex(string, *discordgo.MessageSend) (*discordgo.Message, error) {
	return &discordgo.Message{}, nil
}

func (f *fakeClient) GuildBanCreateWithReason(guildID, userID, reason string, deleteMessageDays int) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.bans = append(f.bans, recordedBan{
		guildID:           guildID,
		userID:            userID,
		reason:            reason,
		deleteMessageDays: deleteMessageDays,
	})
	return nil
}

func (f *fakeClient) GuildBanDelete(guildID, userID string) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.unbans = append(f.unbans, recordedUnban{guildID: guildID, userID: userID})
	return nil
}

func (f *fakeClient) GuildMemberDeleteWithReason(string, string, string) error { return nil }
func (f *fakeClient) GuildMemberTimeout(string, string, *time.Time) error      { return nil }
func (f *fakeClient) GuildMemberRoleAdd(string, string, string) error          { return nil }
func (f *fakeClient) GuildMemberRoleRemove(string, string, string) error       { return nil }
func (f *fakeClient) MemberHasRole(string, string, string) (bool, error)       { return false, nil }
func (f *fakeClient) GuildMemberNickname(string, string, string) error         { return nil }

func (f *fakeClient) snapshotEmbeds() []recordedEmbed {
	f.mu.Lock()
	defer f.mu.Unlock()
	out := make([]recordedEmbed, len(f.embeds))
	copy(out, f.embeds)
	return out
}

func (f *fakeClient) snapshotTexts() []recordedText {
	f.mu.Lock()
	defer f.mu.Unlock()
	out := make([]recordedText, len(f.texts))
	copy(out, f.texts)
	return out
}

func setupTestDB(t *testing.T) *sql.DB {
	t.Helper()
	db, err := store.Open(":memory:")
	if err != nil {
		t.Fatalf("store.Open: %v", err)
	}
	t.Cleanup(func() { _ = db.Close() })
	if err := store.Migrate(context.Background(), db); err != nil {
		t.Fatalf("store.Migrate: %v", err)
	}
	return db
}

func newSlashInteraction(guildID, invokerID, cmdName string, perms int64, opts ...*discordgo.ApplicationCommandInteractionDataOption) *discordgo.InteractionCreate {
	return &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			ID:      "int-1",
			Type:    discordgo.InteractionApplicationCommand,
			GuildID: guildID,
			Member: &discordgo.Member{
				Permissions: perms,
				User:        &discordgo.User{ID: invokerID},
			},
			Data: discordgo.ApplicationCommandInteractionData{
				ID:      "cmd-1",
				Name:    cmdName,
				Options: opts,
			},
		},
	}
}

func TestBuildAppConfiguresSessionIntentsAndSyncEvents(t *testing.T) {
	db := setupTestDB(t)
	session, err := discordgo.New("Bot test-token")
	if err != nil {
		t.Fatalf("discordgo.New: %v", err)
	}
	client := &fakeClient{botUserID: "bot-1"}
	logger := slog.New(slog.NewTextHandler(io.Discard, nil))

	buildApp(context.Background(), db, session, client, "Alpha", logger)

	if !session.SyncEvents {
		t.Fatal("expected session.SyncEvents to be true")
	}
	if session.State == nil || session.State.MaxMessageCount != 100 {
		t.Fatalf("expected session.State.MaxMessageCount == 100, got %+v", session.State)
	}

	required := []discordgo.Intent{
		discordgo.IntentsGuilds,
		discordgo.IntentsGuildMembers,
		discordgo.IntentsGuildBans,
		discordgo.IntentsGuildEmojis,
		discordgo.IntentsGuildInvites,
		discordgo.IntentsGuildVoiceStates,
		discordgo.IntentsGuildPresences,
		discordgo.IntentsGuildMessages,
		discordgo.IntentsGuildMessageTyping,
		discordgo.IntentsMessageContent,
	}
	for _, intent := range required {
		if session.Identify.Intents&intent != intent {
			t.Fatalf("missing required gateway intent %v in %v", intent, session.Identify.Intents)
		}
	}
}

func TestBuildAppRegistersExpectedCommandsAndNoMute(t *testing.T) {
	db := setupTestDB(t)
	session, err := discordgo.New("Bot test-token")
	if err != nil {
		t.Fatalf("discordgo.New: %v", err)
	}
	client := &fakeClient{botUserID: "bot-1"}
	logger := slog.New(slog.NewTextHandler(io.Discard, nil))

	app := buildApp(context.Background(), db, session, client, "Alpha", logger)

	cmds := make(map[string]*discordgo.ApplicationCommand)
	for _, cmd := range app.router.Commands() {
		cmds[cmd.Name] = cmd
	}

	if _, hasMute := cmds["mute"]; hasMute {
		t.Fatal("expected /mute command NOT to be registered")
	}

	for _, requiredCmd := range []string{"settings", "ban", "unban", "untimeout", "kick", "timeout", "warn", "warnings", "modlog", "setup", "embed", "welcome", "autorole", "rolemenu", "rules"} {
		if _, ok := cmds[requiredCmd]; !ok {
			t.Fatalf("expected command %q to be registered", requiredCmd)
		}
	}

	settingsSubs := make(map[string]bool)
	for _, opt := range cmds["settings"].Options {
		settingsSubs[opt.Name] = true
	}
	for _, wantSub := range []string{"view", "set", "profile", "embed", "logs", "log_toggle", "log_channel", "log_format"} {
		if !settingsSubs[wantSub] {
			t.Fatalf("expected /settings subcommand %q, got %+v", wantSub, settingsSubs)
		}
	}

	banOpts := make(map[string]bool)
	for _, opt := range cmds["ban"].Options {
		banOpts[opt.Name] = true
	}
	if !banOpts["duration"] {
		t.Fatalf("expected /ban to include 'duration' option, got %+v", banOpts)
	}
}

func TestEndToEndTimedBanLoggingAndAutoExpiryWiring(t *testing.T) {
	db := setupTestDB(t)
	session, err := discordgo.New("Bot test-token")
	if err != nil {
		t.Fatalf("discordgo.New: %v", err)
	}
	client := &fakeClient{botUserID: "bot-1"}
	logger := slog.New(slog.NewTextHandler(io.Discard, nil))
	ctx := context.Background()

	app := buildApp(ctx, db, session, client, "Alpha", logger)

	if _, err := app.rules.Set(ctx, "guild-1", 1, "No spam"); err != nil {
		t.Fatalf("rules.Set: %v", err)
	}

	// 1. Configure logging destination via /settings log_channel.
	app.router.HandleInteraction(ctx, client, newSlashInteraction(
		"guild-1",
		"admin-1",
		"settings",
		discordgo.PermissionManageGuild,
		&discordgo.ApplicationCommandInteractionDataOption{
			Name: "log_channel",
			Type: discordgo.ApplicationCommandOptionSubCommand,
			Options: []*discordgo.ApplicationCommandInteractionDataOption{
				{Name: "channel", Type: discordgo.ApplicationCommandOptionChannel, Value: "log-ch-1"},
			},
		},
	))

	logCfg, err := app.logs.Get(ctx, "guild-1")
	if err != nil {
		t.Fatalf("logs.Get: %v", err)
	}
	if logCfg.SingleChannelID != "log-ch-1" {
		t.Fatalf("expected SingleChannelID log-ch-1, got %q", logCfg.SingleChannelID)
	}

	// 2. Run /ban with duration=4d -> Discord ban + timed_bans row + mod_ban embed log.
	app.router.HandleInteraction(ctx, client, newSlashInteraction(
		"guild-1",
		"mod-1",
		"ban",
		discordgo.PermissionBanMembers,
		&discordgo.ApplicationCommandInteractionDataOption{Name: "user", Type: discordgo.ApplicationCommandOptionUser, Value: "target-1"},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "rule_number", Type: discordgo.ApplicationCommandOptionInteger, Value: float64(1)},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "reason", Type: discordgo.ApplicationCommandOptionString, Value: "flooding"},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "duration", Type: discordgo.ApplicationCommandOptionString, Value: "4d"},
	))

	if len(client.bans) != 1 || client.bans[0].userID != "target-1" {
		t.Fatalf("expected 1 Discord ban for target-1, got %+v", client.bans)
	}

	tb, found, err := app.timedBans.Get(ctx, "guild-1", "target-1")
	if err != nil || !found {
		t.Fatalf("expected timed_bans row persisted, found=%v err=%v", found, err)
	}

	embeds := client.snapshotEmbeds()
	if len(embeds) != 1 || embeds[0].channelID != "log-ch-1" {
		t.Fatalf("expected 1 moderation embed in log-ch-1, got %+v", embeds)
	}
	if !strings.Contains(embeds[0].embed.Title, "Ban") {
		t.Fatalf("expected Ban embed title, got %q", embeds[0].embed.Title)
	}

	// 3. Advance clock past expiry and run ProcessExpiredBans -> auto unban + mod_unban log.
	n, err := app.modSvc.ProcessExpiredBans(ctx, client, tb.ExpiresAt.Add(time.Minute))
	if err != nil || n != 1 {
		t.Fatalf("expected 1 expired ban processed, got n=%d err=%v", n, err)
	}
	if len(client.unbans) != 1 || client.unbans[0].userID != "target-1" {
		t.Fatalf("expected 1 Discord unban for target-1, got %+v", client.unbans)
	}
	if _, stillFound, err := app.timedBans.Get(ctx, "guild-1", "target-1"); err != nil || stillFound {
		t.Fatalf("expected timed_bans row deleted after expiry, found=%v err=%v", stillFound, err)
	}

	embeds = client.snapshotEmbeds()
	if len(embeds) != 2 || embeds[1].channelID != "log-ch-1" {
		t.Fatalf("expected 2nd embed (mod_unban) in log-ch-1, got %+v", embeds)
	}
	if !strings.Contains(embeds[1].embed.Title, "Unban") {
		t.Fatalf("expected Unban embed title, got %q", embeds[1].embed.Title)
	}

	// 4. Toggle moderation format to plain text via /settings log_format and verify /untimeout logs plain text.
	app.router.HandleInteraction(ctx, client, newSlashInteraction(
		"guild-1",
		"admin-1",
		"settings",
		discordgo.PermissionManageGuild,
		&discordgo.ApplicationCommandInteractionDataOption{
			Name: "log_format",
			Type: discordgo.ApplicationCommandOptionSubCommand,
			Options: []*discordgo.ApplicationCommandInteractionDataOption{
				{Name: "embed", Type: discordgo.ApplicationCommandOptionBoolean, Value: false},
				{Name: "category", Type: discordgo.ApplicationCommandOptionString, Value: "moderation"},
			},
		},
	))
	app.router.HandleInteraction(ctx, client, newSlashInteraction(
		"guild-1",
		"mod-1",
		"untimeout",
		discordgo.PermissionModerateMembers,
		&discordgo.ApplicationCommandInteractionDataOption{Name: "user", Type: discordgo.ApplicationCommandOptionUser, Value: "target-2"},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "reason", Type: discordgo.ApplicationCommandOptionString, Value: "resolved"},
	))

	texts := client.snapshotTexts()
	if len(texts) != 1 || texts[0].channelID != "log-ch-1" {
		t.Fatalf("expected 1 plain-text mod_untimeout log in log-ch-1, got %+v", texts)
	}
	if !strings.Contains(texts[0].content, "Untimeout") {
		t.Fatalf("expected plain-text log to mention Untimeout, got %q", texts[0].content)
	}
}

func TestWorkersDrainAndCloseOnCancel(t *testing.T) {
	db := setupTestDB(t)
	session, err := discordgo.New("Bot test-token")
	if err != nil {
		t.Fatalf("discordgo.New: %v", err)
	}
	client := &fakeClient{botUserID: "bot-1"}
	logger := slog.New(slog.NewTextHandler(io.Discard, nil))

	appCtx, cancel := context.WithCancel(context.Background())
	app := buildApp(appCtx, db, session, client, "Alpha", logger)

	logDone := app.logSvc.StartDispatcher(appCtx)
	expiryDone := app.modSvc.StartBanExpiryWorker(appCtx, client, 10*time.Millisecond)

	cancel()

	select {
	case <-expiryDone:
	case <-time.After(2 * time.Second):
		t.Fatal("timed out waiting for expiry worker to stop")
	}

	select {
	case <-logDone:
	case <-time.After(2 * time.Second):
		t.Fatal("timed out waiting for log dispatcher to stop")
	}
}
