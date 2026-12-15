package moderation_test

import (
	"context"
	"errors"
	"io"
	"log/slog"
	"net/http"
	"strings"
	"sync"
	"testing"
	"time"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/moderation"
	"kekse-bot/internal/store"
	"github.com/bwmarrin/discordgo"
)

type recordedResponse struct {
	interaction *discordgo.Interaction
	resp        *discordgo.InteractionResponse
}

type recordedEmbed struct {
	channelID string
	embed     *discordgo.MessageEmbed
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

type recordedKick struct {
	guildID string
	userID  string
	reason  string
}

type recordedTimeout struct {
	guildID string
	userID  string
	until   *time.Time
}

type fakeClient struct {
	mu             sync.Mutex
	botUserID      string
	responses      []recordedResponse
	embeds         []recordedEmbed
	bans           []recordedBan
	unbans         []recordedUnban
	kicks          []recordedKick
	timeouts       []recordedTimeout
	banErr         error
	unbanErr       error
	unbanErrByUser map[string]error
	timeoutErr     error
}

func (f *fakeClient) BotUserID() string {
	return f.botUserID
}

func (f *fakeClient) GuildName(string) string {
	return "Test Guild"
}

func (f *fakeClient) ChannelName(string) string {
	return ""
}

func (f *fakeClient) RoleName(string, string) string {
	return ""
}

func (f *fakeClient) InteractionRespond(i *discordgo.Interaction, resp *discordgo.InteractionResponse) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.responses = append(f.responses, recordedResponse{interaction: i, resp: resp})
	return nil
}

func (f *fakeClient) ChannelMessageSend(string, string) (*discordgo.Message, error) {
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
	if f.banErr != nil {
		return f.banErr
	}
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
	if f.unbanErrByUser != nil {
		if err, ok := f.unbanErrByUser[userID]; ok && err != nil {
			return err
		}
	}
	if f.unbanErr != nil {
		return f.unbanErr
	}
	f.unbans = append(f.unbans, recordedUnban{
		guildID: guildID,
		userID:  userID,
	})
	return nil
}

func (f *fakeClient) GuildMemberDeleteWithReason(guildID, userID, reason string) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	f.kicks = append(f.kicks, recordedKick{
		guildID: guildID,
		userID:  userID,
		reason:  reason,
	})
	return nil
}

func (f *fakeClient) GuildMemberTimeout(guildID, userID string, until *time.Time) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.timeoutErr != nil {
		return f.timeoutErr
	}
	f.timeouts = append(f.timeouts, recordedTimeout{
		guildID: guildID,
		userID:  userID,
		until:   until,
	})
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

func (f *fakeClient) InteractionResponseEdit(_ *discordgo.Interaction, newresp *discordgo.WebhookEdit) (*discordgo.Message, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	if len(f.responses) > 0 && newresp != nil && newresp.Content != nil {
		last := f.responses[len(f.responses)-1]
		if last.resp != nil && last.resp.Data != nil {
			last.resp.Data.Content = *newresp.Content
		}
	}
	return &discordgo.Message{}, nil
}

func (f *fakeClient) FollowupMessageCreate(*discordgo.Interaction, bool, *discordgo.WebhookParams) (*discordgo.Message, error) {
	return &discordgo.Message{}, nil
}

func (f *fakeClient) GuildOwnerID(string) (string, error) { return "owner-1", nil }
func (f *fakeClient) MemberHighestRolePosition(_ string, userID string) (int, bool, error) {
	if userID == "bot-1" {
		return 100, true, nil
	}
	if strings.HasPrefix(userID, "target") || strings.HasPrefix(userID, "non-member") {
		return 1, false, nil
	}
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

func (f *fakeClient) unbanCount() int {
	f.mu.Lock()
	defer f.mu.Unlock()
	return len(f.unbans)
}

type fakeAuditLogger struct {
	mu      sync.Mutex
	entries []bot.ModAuditEntry
	marked  []string
	cleared []string
}

func (a *fakeAuditLogger) LogModeration(_ context.Context, _ bot.DiscordClient, entry bot.ModAuditEntry) {
	a.mu.Lock()
	defer a.mu.Unlock()
	a.entries = append(a.entries, entry)
}

func (a *fakeAuditLogger) MarkModAction(guildID, userID, action string) {
	a.mu.Lock()
	defer a.mu.Unlock()
	a.marked = append(a.marked, guildID+":"+userID+":"+action)
}

func (a *fakeAuditLogger) ClearModAction(guildID, userID, action string) {
	a.mu.Lock()
	defer a.mu.Unlock()
	a.cleared = append(a.cleared, guildID+":"+userID+":"+action)
}

func (a *fakeAuditLogger) snapshotEntries() []bot.ModAuditEntry {
	a.mu.Lock()
	defer a.mu.Unlock()
	out := make([]bot.ModAuditEntry, len(a.entries))
	copy(out, a.entries)
	return out
}

func setupTestEnv(t *testing.T) (*bot.Router, *store.GuildRepo, *store.WarningRepo, *fakeClient) {
	t.Helper()
	db, err := store.Open(":memory:")
	if err != nil {
		t.Fatalf("store.Open failed: %v", err)
	}
	t.Cleanup(func() {
		_ = db.Close()
	})
	if err := store.Migrate(context.Background(), db); err != nil {
		t.Fatalf("store.Migrate failed: %v", err)
	}

	guilds := store.NewGuildRepo(db)
	warnings := store.NewWarningRepo(db)
	rules := store.NewRuleRepo(db)
	if _, err := rules.Set(context.Background(), "guild-1", 1, "No spam"); err != nil {
		t.Fatalf("seed rule failed: %v", err)
	}
	logger := slog.New(slog.NewTextHandler(io.Discard, nil))
	router := bot.NewRouter(logger)
	moderation.Register(router, guilds, warnings, rules)

	return router, guilds, warnings, &fakeClient{botUserID: "bot-1"}
}

func setupTestEnvWithDeps(t *testing.T) (*bot.Router, *store.GuildRepo, *store.WarningRepo, *store.TimedBanRepo, *fakeAuditLogger, *moderation.Service, *fakeClient) {
	t.Helper()
	db, err := store.Open(":memory:")
	if err != nil {
		t.Fatalf("store.Open failed: %v", err)
	}
	t.Cleanup(func() {
		_ = db.Close()
	})
	if err := store.Migrate(context.Background(), db); err != nil {
		t.Fatalf("store.Migrate failed: %v", err)
	}

	guilds := store.NewGuildRepo(db)
	warnings := store.NewWarningRepo(db)
	rules := store.NewRuleRepo(db)
	timedBans := store.NewTimedBanRepo(db)
	if _, err := rules.Set(context.Background(), "guild-1", 1, "No spam"); err != nil {
		t.Fatalf("seed rule failed: %v", err)
	}
	logger := slog.New(slog.NewTextHandler(io.Discard, nil))
	router := bot.NewRouter(logger)
	audit := &fakeAuditLogger{}
	svc := moderation.RegisterWithDeps(router, guilds, warnings, rules, timedBans, audit, logger)

	return router, guilds, warnings, timedBans, audit, svc, &fakeClient{botUserID: "bot-1"}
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

func assertEphemeralResponse(t *testing.T, client *fakeClient, idx int, substr string) {
	t.Helper()
	if len(client.responses) <= idx {
		t.Fatalf("expected at least %d responses, got %d", idx+1, len(client.responses))
	}
	resp := client.responses[idx].resp
	if resp == nil || resp.Data == nil {
		t.Fatalf("expected non-nil response data at index %d", idx)
	}
	if resp.Data.Flags&discordgo.MessageFlagsEphemeral == 0 {
		t.Fatalf("expected ephemeral response flag at index %d, got %d", idx, resp.Data.Flags)
	}
	if substr != "" && !strings.Contains(strings.ToLower(resp.Data.Content), strings.ToLower(substr)) {
		t.Fatalf("expected response %q to contain %q", resp.Data.Content, substr)
	}
}

func TestBanRejectsSelfAndBot(t *testing.T) {
	router, _, _, client := setupTestEnv(t)
	ctx := context.Background()

	// Self-targeting
	selfInt := newSlashInteraction("guild-1", "mod-1", "ban", discordgo.PermissionBanMembers,
		&discordgo.ApplicationCommandInteractionDataOption{
			Name:  "user",
			Type:  discordgo.ApplicationCommandOptionUser,
			Value: "mod-1",
		},
	)
	router.HandleInteraction(ctx, client, selfInt)
	assertEphemeralResponse(t, client, 0, "")
	if len(client.bans) != 0 {
		t.Fatalf("expected 0 bans on self-target, got %d", len(client.bans))
	}

	// Bot-targeting
	botInt := newSlashInteraction("guild-1", "mod-1", "ban", discordgo.PermissionBanMembers,
		&discordgo.ApplicationCommandInteractionDataOption{
			Name:  "user",
			Type:  discordgo.ApplicationCommandOptionUser,
			Value: client.BotUserID(),
		},
	)
	router.HandleInteraction(ctx, client, botInt)
	assertEphemeralResponse(t, client, 1, "")
	if len(client.bans) != 0 {
		t.Fatalf("expected 0 bans on bot-target, got %d", len(client.bans))
	}
}

func TestBanLogsToModlogChannel(t *testing.T) {
	router, guilds, _, client := setupTestEnv(t)
	ctx := context.Background()

	if err := guilds.Upsert(ctx, store.GuildSettings{
		GuildID:         "guild-1",
		ModlogChannelID: "modlog-ch-1",
	}); err != nil {
		t.Fatalf("guilds.Upsert failed: %v", err)
	}

	banInt := newSlashInteraction("guild-1", "mod-1", "ban", discordgo.PermissionBanMembers,
		&discordgo.ApplicationCommandInteractionDataOption{
			Name:  "user",
			Type:  discordgo.ApplicationCommandOptionUser,
			Value: "target-1",
		},
		&discordgo.ApplicationCommandInteractionDataOption{
			Name:  "rule_number",
			Type:  discordgo.ApplicationCommandOptionInteger,
			Value: float64(1),
		},
		&discordgo.ApplicationCommandInteractionDataOption{
			Name:  "reason",
			Type:  discordgo.ApplicationCommandOptionString,
			Value: "spam",
		},
	)
	router.HandleInteraction(ctx, client, banInt)

	if len(client.bans) != 1 {
		t.Fatalf("expected 1 ban call, got %d", len(client.bans))
	}
	if client.bans[0].userID != "target-1" || client.bans[0].reason != "Rule #1 (No spam): spam" {
		t.Fatalf("unexpected ban args: %+v", client.bans[0])
	}
	if len(client.embeds) != 1 {
		t.Fatalf("expected 1 modlog embed, got %d", len(client.embeds))
	}
	if client.embeds[0].channelID != "modlog-ch-1" {
		t.Fatalf("expected embed in modlog-ch-1, got %s", client.embeds[0].channelID)
	}
	assertEphemeralResponse(t, client, 0, "banned")
}

func TestTimeoutRejectsInvalidOrOutOfBoundsDuration(t *testing.T) {
	router, guilds, _, client := setupTestEnv(t)
	ctx := context.Background()

	if err := guilds.Upsert(ctx, store.GuildSettings{
		GuildID:         "guild-1",
		ModlogChannelID: "modlog-ch-1",
	}); err != nil {
		t.Fatalf("guilds.Upsert failed: %v", err)
	}

	invalidDurations := []string{"0s", "-5m", "700h", "abc"}
	for idx, dur := range invalidDurations {
		timeoutInt := newSlashInteraction("guild-1", "mod-1", "timeout", discordgo.PermissionModerateMembers,
			&discordgo.ApplicationCommandInteractionDataOption{
				Name:  "user",
				Type:  discordgo.ApplicationCommandOptionUser,
				Value: "target-1",
			},
			&discordgo.ApplicationCommandInteractionDataOption{
				Name:  "duration",
				Type:  discordgo.ApplicationCommandOptionString,
				Value: dur,
			},
		)
		router.HandleInteraction(ctx, client, timeoutInt)
		assertEphemeralResponse(t, client, idx, "")
	}

	if len(client.timeouts) != 0 {
		t.Fatalf("expected 0 GuildMemberTimeout calls, got %d", len(client.timeouts))
	}
	if len(client.embeds) != 0 {
		t.Fatalf("expected 0 modlog embeds for invalid durations, got %d", len(client.embeds))
	}
}

func TestTimeoutValidDuration(t *testing.T) {
	router, _, _, client := setupTestEnv(t)
	ctx := context.Background()

	before := time.Now()
	timeoutInt := newSlashInteraction("guild-1", "mod-1", "timeout", discordgo.PermissionModerateMembers,
		&discordgo.ApplicationCommandInteractionDataOption{
			Name:  "user",
			Type:  discordgo.ApplicationCommandOptionUser,
			Value: "target-1",
		},
		&discordgo.ApplicationCommandInteractionDataOption{
			Name:  "duration",
			Type:  discordgo.ApplicationCommandOptionString,
			Value: "10m",
		},
		&discordgo.ApplicationCommandInteractionDataOption{
			Name:  "rule_number",
			Type:  discordgo.ApplicationCommandOptionInteger,
			Value: float64(1),
		},
	)
	router.HandleInteraction(ctx, client, timeoutInt)

	if len(client.timeouts) != 1 {
		t.Fatalf("expected 1 timeout call, got %d", len(client.timeouts))
	}
	got := client.timeouts[0]
	if got.until == nil {
		t.Fatal("expected non-nil timeout until timestamp")
	}
	diff := got.until.Sub(before)
	if diff < 9*time.Minute+50*time.Second || diff > 10*time.Minute+10*time.Second {
		t.Fatalf("expected timeout ~10m in future, got %v", diff)
	}
	assertEphemeralResponse(t, client, 0, "timed out")
}

func TestWarnPersistsAndWarningsLists(t *testing.T) {
	router, guilds, warnings, client := setupTestEnv(t)
	ctx := context.Background()

	if err := guilds.Upsert(ctx, store.GuildSettings{
		GuildID:         "guild-1",
		ModlogChannelID: "modlog-ch-1",
	}); err != nil {
		t.Fatalf("guilds.Upsert failed: %v", err)
	}

	warnInt := newSlashInteraction("guild-1", "mod-1", "warn", discordgo.PermissionModerateMembers,
		&discordgo.ApplicationCommandInteractionDataOption{
			Name:  "user",
			Type:  discordgo.ApplicationCommandOptionUser,
			Value: "target-1",
		},
		&discordgo.ApplicationCommandInteractionDataOption{
			Name:  "rule_number",
			Type:  discordgo.ApplicationCommandOptionInteger,
			Value: float64(1),
		},
		&discordgo.ApplicationCommandInteractionDataOption{
			Name:  "reason",
			Type:  discordgo.ApplicationCommandOptionString,
			Value: "rude behavior",
		},
	)
	router.HandleInteraction(ctx, client, warnInt)

	if len(client.embeds) != 1 {
		t.Fatalf("expected 1 modlog embed on warn, got %d", len(client.embeds))
	}
	assertEphemeralResponse(t, client, 0, "warned")

	saved, err := warnings.ListRecent(ctx, "guild-1", "target-1", 10)
	if err != nil {
		t.Fatalf("warnings.ListRecent failed: %v", err)
	}
	if len(saved) != 1 || saved[0].Reason != "Rule #1 (No spam): rude behavior" {
		t.Fatalf("unexpected saved warnings: %+v", saved)
	}

	listInt := newSlashInteraction("guild-1", "mod-1", "warnings", discordgo.PermissionModerateMembers,
		&discordgo.ApplicationCommandInteractionDataOption{
			Name:  "user",
			Type:  discordgo.ApplicationCommandOptionUser,
			Value: "target-1",
		},
	)
	router.HandleInteraction(ctx, client, listInt)
	assertEphemeralResponse(t, client, 1, "rude behavior")
}

func TestKickDefaultReasonAndSetModlog(t *testing.T) {
	router, guilds, warnings, client := setupTestEnv(t)
	ctx := context.Background()
	svc := moderation.NewService(guilds, warnings, nil, slog.New(slog.NewTextHandler(io.Discard, nil)))

	// Set modlog channel via service (slash command /modlog removed in favor of /settings)
	msg, err := svc.SetModlog(ctx, "guild-1", "modlog-ch-2")
	if err != nil || !strings.Contains(msg, "modlog-ch-2") {
		t.Fatalf("svc.SetModlog failed: msg=%q err=%v", msg, err)
	}

	settings, err := guilds.Get(ctx, "guild-1")
	if err != nil {
		t.Fatalf("guilds.Get failed: %v", err)
	}
	if settings.ModlogChannelID != "modlog-ch-2" {
		t.Fatalf("expected ModlogChannelID modlog-ch-2, got %q", settings.ModlogChannelID)
	}

	// Kick without custom reason -> uses rule text
	kickInt := newSlashInteraction("guild-1", "mod-1", "kick", discordgo.PermissionKickMembers,
		&discordgo.ApplicationCommandInteractionDataOption{
			Name:  "user",
			Type:  discordgo.ApplicationCommandOptionUser,
			Value: "target-2",
		},
		&discordgo.ApplicationCommandInteractionDataOption{
			Name:  "rule_number",
			Type:  discordgo.ApplicationCommandOptionInteger,
			Value: float64(1),
		},
	)
	router.HandleInteraction(ctx, client, kickInt)
	if len(client.kicks) != 1 {
		t.Fatalf("expected 1 kick call, got %d", len(client.kicks))
	}
	if client.kicks[0].reason != "Rule #1: No spam" {
		t.Fatalf("expected rule reason %q, got %q", "Rule #1: No spam", client.kicks[0].reason)
	}
	if len(client.embeds) != 1 || client.embeds[0].channelID != "modlog-ch-2" {
		t.Fatalf("expected modlog embed in modlog-ch-2, got %+v", client.embeds)
	}

	// Clear modlog channel via service
	if _, err := svc.SetModlog(ctx, "guild-1", ""); err != nil {
		t.Fatalf("svc.SetModlog clear failed: %v", err)
	}
	settings, err = guilds.Get(ctx, "guild-1")
	if err != nil {
		t.Fatalf("guilds.Get after clear failed: %v", err)
	}
	if settings.ModlogChannelID != "" {
		t.Fatalf("expected empty ModlogChannelID after clear, got %q", settings.ModlogChannelID)
	}
}

func TestModerationRejectsMissingOrUnknownRule(t *testing.T) {
	router, _, warnings, client := setupTestEnv(t)
	ctx := context.Background()

	// Unknown rule_number=99 on ban
	router.HandleInteraction(ctx, client, newSlashInteraction("guild-1", "mod-1", "ban", discordgo.PermissionBanMembers,
		&discordgo.ApplicationCommandInteractionDataOption{Name: "user", Type: discordgo.ApplicationCommandOptionUser, Value: "target-1"},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "rule_number", Type: discordgo.ApplicationCommandOptionInteger, Value: float64(99)},
	))
	assertEphemeralResponse(t, client, 0, "rule #99 does not exist")
	if len(client.bans) != 0 {
		t.Fatalf("expected 0 bans for unknown rule, got %d", len(client.bans))
	}

	// Missing rule_number on warn
	router.HandleInteraction(ctx, client, newSlashInteraction("guild-1", "mod-1", "warn", discordgo.PermissionModerateMembers,
		&discordgo.ApplicationCommandInteractionDataOption{Name: "user", Type: discordgo.ApplicationCommandOptionUser, Value: "target-1"},
	))
	assertEphemeralResponse(t, client, 1, "rule_number is required")
	saved, _ := warnings.ListRecent(ctx, "guild-1", "target-1", 10)
	if len(saved) != 0 {
		t.Fatalf("expected 0 warnings when rule_number is missing, got %d", len(saved))
	}
}


func TestParseAndFormatDuration(t *testing.T) {
	valid := []struct {
		raw  string
		want time.Duration
		fmt  string
	}{
		{"4d", 4 * 24 * time.Hour, "4d"},
		{"5h", 5 * time.Hour, "5h"},
		{"30m", 30 * time.Minute, "30m"},
		{"45s", 45 * time.Second, "45s"},
		{"1w2d", 9 * 24 * time.Hour, "1w2d"},
		{"2h15m", 2*time.Hour + 15*time.Minute, "2h15m"},
		{" 1W2D3H4M5S ", 9*24*time.Hour + 3*time.Hour + 4*time.Minute + 5*time.Second, "1w2d3h4m5s"},
	}

	for _, tc := range valid {
		got, err := moderation.ParseDuration(tc.raw)
		if err != nil {
			t.Fatalf("ParseDuration(%q) returned unexpected error: %v", tc.raw, err)
		}
		if got != tc.want {
			t.Fatalf("ParseDuration(%q) = %v, want %v", tc.raw, got, tc.want)
		}
		if formatted := moderation.FormatDuration(got); formatted != tc.fmt {
			t.Fatalf("FormatDuration(%v) = %q, want %q", got, formatted, tc.fmt)
		}
	}

	if got := moderation.FormatDuration(0); got != "0s" {
		t.Fatalf("FormatDuration(0) = %q, want %q", got, "0s")
	}

	invalid := []string{
		"",
		"   ",
		"0s",
		"0w0d",
		"-5m",
		"+5m",
		"10x",
		"abc",
		"1d-2h",
		"1d 2h",
		"1.5h",
		"5",
		"d",
		"99999999w",
		"10000000000000000000s",
	}
	for _, raw := range invalid {
		if got, err := moderation.ParseDuration(raw); err == nil {
			t.Fatalf("ParseDuration(%q) unexpectedly succeeded with %v", raw, got)
		}
	}
}

func TestTimeoutSupportsDaysAndWeeksUpTo28Days(t *testing.T) {
	router, _, _, client := setupTestEnv(t)
	ctx := context.Background()

	router.HandleInteraction(ctx, client, newSlashInteraction("guild-1", "mod-1", "timeout", discordgo.PermissionModerateMembers,
		&discordgo.ApplicationCommandInteractionDataOption{Name: "user", Type: discordgo.ApplicationCommandOptionUser, Value: "target-1"},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "duration", Type: discordgo.ApplicationCommandOptionString, Value: "4d"},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "rule_number", Type: discordgo.ApplicationCommandOptionInteger, Value: float64(1)},
	))
	assertEphemeralResponse(t, client, 0, "4d")

	router.HandleInteraction(ctx, client, newSlashInteraction("guild-1", "mod-1", "timeout", discordgo.PermissionModerateMembers,
		&discordgo.ApplicationCommandInteractionDataOption{Name: "user", Type: discordgo.ApplicationCommandOptionUser, Value: "target-1"},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "duration", Type: discordgo.ApplicationCommandOptionString, Value: "4w"},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "rule_number", Type: discordgo.ApplicationCommandOptionInteger, Value: float64(1)},
	))
	assertEphemeralResponse(t, client, 1, "4w")

	// Exceeding 28 days must be rejected before calling Discord.
	router.HandleInteraction(ctx, client, newSlashInteraction("guild-1", "mod-1", "timeout", discordgo.PermissionModerateMembers,
		&discordgo.ApplicationCommandInteractionDataOption{Name: "user", Type: discordgo.ApplicationCommandOptionUser, Value: "target-1"},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "duration", Type: discordgo.ApplicationCommandOptionString, Value: "29d"},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "rule_number", Type: discordgo.ApplicationCommandOptionInteger, Value: float64(1)},
	))
	assertEphemeralResponse(t, client, 2, "28 days")

	if len(client.timeouts) != 2 {
		t.Fatalf("expected 2 valid timeouts, got %d", len(client.timeouts))
	}
}

func TestTimedBanPersistsAndAutoExpires(t *testing.T) {
	router, _, _, timedBans, audit, svc, client := setupTestEnvWithDeps(t)
	ctx := context.Background()

	before := time.Now().UTC()
	router.HandleInteraction(ctx, client, newSlashInteraction("guild-1", "mod-1", "ban", discordgo.PermissionBanMembers,
		&discordgo.ApplicationCommandInteractionDataOption{Name: "user", Type: discordgo.ApplicationCommandOptionUser, Value: "target-1"},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "rule_number", Type: discordgo.ApplicationCommandOptionInteger, Value: float64(1)},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "reason", Type: discordgo.ApplicationCommandOptionString, Value: "cooldown"},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "duration", Type: discordgo.ApplicationCommandOptionString, Value: "4d"},
	))
	assertEphemeralResponse(t, client, 0, "4d")

	if len(client.bans) != 1 {
		t.Fatalf("expected 1 ban call, got %d", len(client.bans))
	}
	if len(audit.marked) != 1 || audit.marked[0] != "guild-1:target-1:ban" {
		t.Fatalf("expected MarkModAction for ban, got %+v", audit.marked)
	}
	entries := audit.snapshotEntries()
	if len(entries) != 1 || entries[0].EventType != string(store.LogEventModBan) || !strings.Contains(entries[0].Details, "4d") {
		t.Fatalf("unexpected audit entries after timed ban: %+v", entries)
	}

	tb, found, err := timedBans.Get(ctx, "guild-1", "target-1")
	if err != nil {
		t.Fatalf("timedBans.Get failed: %v", err)
	}
	if !found {
		t.Fatal("expected timed ban row to be persisted")
	}
	if diff := tb.ExpiresAt.Sub(before); diff < 4*24*time.Hour-5*time.Second || diff > 4*24*time.Hour+5*time.Second {
		t.Fatalf("expected ExpiresAt ~4d from now, got %v", diff)
	}

	// Not expired after 3 days.
	n, err := svc.ProcessExpiredBans(ctx, client, before.Add(3*24*time.Hour))
	if err != nil || n != 0 {
		t.Fatalf("expected 0 expired bans after 3d, got n=%d err=%v", n, err)
	}
	if client.unbanCount() != 0 {
		t.Fatalf("expected 0 unbans before expiry, got %d", client.unbanCount())
	}

	// Expired after 4 days + 1 minute.
	n, err = svc.ProcessExpiredBans(ctx, client, before.Add(4*24*time.Hour+time.Minute))
	if err != nil || n != 1 {
		t.Fatalf("expected 1 expired ban processed, got n=%d err=%v", n, err)
	}
	if client.unbanCount() != 1 {
		t.Fatalf("expected 1 unban call, got %d", client.unbanCount())
	}
	if len(audit.marked) != 2 || audit.marked[1] != "guild-1:target-1:unban" {
		t.Fatalf("expected MarkModAction for unban on expiry, got %+v", audit.marked)
	}

	_, found, err = timedBans.Get(ctx, "guild-1", "target-1")
	if err != nil || found {
		t.Fatalf("expected timed ban row deleted after expiry, found=%v err=%v", found, err)
	}

	entries = audit.snapshotEntries()
	if len(entries) != 2 {
		t.Fatalf("expected 2 audit entries (ban + unban), got %d", len(entries))
	}
	unbanEntry := entries[1]
	if unbanEntry.EventType != string(store.LogEventModUnban) || unbanEntry.ModeratorID != "bot-1" || !strings.Contains(unbanEntry.Reason, "Timed ban expired") {
		t.Fatalf("unexpected expiry unban audit entry: %+v", unbanEntry)
	}
}

func TestPermanentBanClearsStaleTimedBan(t *testing.T) {
	router, _, _, timedBans, _, _, client := setupTestEnvWithDeps(t)
	ctx := context.Background()

	router.HandleInteraction(ctx, client, newSlashInteraction("guild-1", "mod-1", "ban", discordgo.PermissionBanMembers,
		&discordgo.ApplicationCommandInteractionDataOption{Name: "user", Type: discordgo.ApplicationCommandOptionUser, Value: "target-1"},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "rule_number", Type: discordgo.ApplicationCommandOptionInteger, Value: float64(1)},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "duration", Type: discordgo.ApplicationCommandOptionString, Value: "5h"},
	))
	if _, found, _ := timedBans.Get(ctx, "guild-1", "target-1"); !found {
		t.Fatal("expected timed ban row before permanent ban")
	}

	// Permanent ban (no duration) must clear the stale timed ban record.
	router.HandleInteraction(ctx, client, newSlashInteraction("guild-1", "mod-1", "ban", discordgo.PermissionBanMembers,
		&discordgo.ApplicationCommandInteractionDataOption{Name: "user", Type: discordgo.ApplicationCommandOptionUser, Value: "target-1"},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "rule_number", Type: discordgo.ApplicationCommandOptionInteger, Value: float64(1)},
	))
	assertEphemeralResponse(t, client, 1, "banned")

	if _, found, err := timedBans.Get(ctx, "guild-1", "target-1"); err != nil || found {
		t.Fatalf("expected stale timed ban cleared after permanent ban, found=%v err=%v", found, err)
	}
}

func TestBanFailureClearsModActionAndRequiresTimedBanRepo(t *testing.T) {
	// REST failure clears MarkModAction and does not persist TimedBan.
	router, _, _, timedBans, audit, _, client := setupTestEnvWithDeps(t)
	ctx := context.Background()
	client.banErr = errors.New("discord unavailable")

	router.HandleInteraction(ctx, client, newSlashInteraction("guild-1", "mod-1", "ban", discordgo.PermissionBanMembers,
		&discordgo.ApplicationCommandInteractionDataOption{Name: "user", Type: discordgo.ApplicationCommandOptionUser, Value: "target-1"},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "rule_number", Type: discordgo.ApplicationCommandOptionInteger, Value: float64(1)},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "duration", Type: discordgo.ApplicationCommandOptionString, Value: "4d"},
	))
	assertEphemeralResponse(t, client, 0, "failed to ban user")

	if len(audit.marked) != 1 || len(audit.cleared) != 1 || audit.cleared[0] != "guild-1:target-1:ban" {
		t.Fatalf("expected MarkModAction + ClearModAction on ban REST error, marked=%+v cleared=%+v", audit.marked, audit.cleared)
	}
	if _, found, _ := timedBans.Get(ctx, "guild-1", "target-1"); found {
		t.Fatal("expected no timed ban row when REST ban fails")
	}
	if len(audit.snapshotEntries()) != 0 {
		t.Fatalf("expected 0 audit entries on failed ban, got %d", len(audit.snapshotEntries()))
	}

	// Legacy Register (timedBans == nil) rejects timed ban BEFORE calling Discord REST API.
	legacyRouter, _, _, legacyClient := setupTestEnv(t)
	legacyRouter.HandleInteraction(ctx, legacyClient, newSlashInteraction("guild-1", "mod-1", "ban", discordgo.PermissionBanMembers,
		&discordgo.ApplicationCommandInteractionDataOption{Name: "user", Type: discordgo.ApplicationCommandOptionUser, Value: "target-1"},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "rule_number", Type: discordgo.ApplicationCommandOptionInteger, Value: float64(1)},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "duration", Type: discordgo.ApplicationCommandOptionString, Value: "4d"},
	))
	assertEphemeralResponse(t, legacyClient, 0, "timed bans repository")
	if len(legacyClient.bans) != 0 {
		t.Fatalf("expected 0 ban REST calls when timedBans is nil, got %d", len(legacyClient.bans))
	}
}

func TestUnbanCommandSuccessAndPermissionAndUnknownBan(t *testing.T) {
	router, _, _, timedBans, audit, _, client := setupTestEnvWithDeps(t)
	ctx := context.Background()

	// Seed a timed ban for a user who is NOT in the guild.
	if err := timedBans.Upsert(ctx, store.TimedBan{
		GuildID:     "guild-1",
		UserID:      "non-member-1",
		ModeratorID: "mod-1",
		Reason:      "Rule #1: No spam",
		ExpiresAt:   time.Now().UTC().Add(4 * 24 * time.Hour),
	}); err != nil {
		t.Fatalf("timedBans.Upsert failed: %v", err)
	}

	// Permission denied without BanMembers.
	router.HandleInteraction(ctx, client, newSlashInteraction("guild-1", "user-1", "unban", 0,
		&discordgo.ApplicationCommandInteractionDataOption{Name: "user", Type: discordgo.ApplicationCommandOptionUser, Value: "non-member-1"},
	))
	assertEphemeralResponse(t, client, 0, "permission")
	if client.unbanCount() != 0 {
		t.Fatalf("expected 0 unbans on unauthorized invoker, got %d", client.unbanCount())
	}

	// Authorized /unban succeeds and clears timed ban + logs mod_unban.
	router.HandleInteraction(ctx, client, newSlashInteraction("guild-1", "mod-1", "unban", discordgo.PermissionBanMembers,
		&discordgo.ApplicationCommandInteractionDataOption{Name: "user", Type: discordgo.ApplicationCommandOptionUser, Value: "non-member-1"},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "reason", Type: discordgo.ApplicationCommandOptionString, Value: "appealed"},
	))
	assertEphemeralResponse(t, client, 1, "unbanned <@non-member-1>")

	if client.unbanCount() != 1 || client.unbans[0].userID != "non-member-1" {
		t.Fatalf("unexpected unban calls: %+v", client.unbans)
	}
	if _, found, err := timedBans.Get(ctx, "guild-1", "non-member-1"); err != nil || found {
		t.Fatalf("expected timed ban row deleted on unban, found=%v err=%v", found, err)
	}
	if len(audit.marked) != 1 || audit.marked[0] != "guild-1:non-member-1:unban" {
		t.Fatalf("expected MarkModAction for unban, got %+v", audit.marked)
	}
	entries := audit.snapshotEntries()
	if len(entries) != 1 || entries[0].EventType != string(store.LogEventModUnban) || entries[0].Reason != "appealed" {
		t.Fatalf("unexpected audit entries after unban: %+v", entries)
	}

	// 404 / ErrCodeUnknownBan clears MarkModAction, deletes stale timed_bans, replies cleanly, and does NOT log mod_unban.
	if err := timedBans.Upsert(ctx, store.TimedBan{
		GuildID:     "guild-1",
		UserID:      "target-404",
		ModeratorID: "mod-1",
		Reason:      "stale",
		ExpiresAt:   time.Now().UTC().Add(time.Hour),
	}); err != nil {
		t.Fatalf("timedBans.Upsert failed: %v", err)
	}
	client.unbanErr = &discordgo.RESTError{
		Response: &http.Response{StatusCode: http.StatusNotFound},
		Message:  &discordgo.APIErrorMessage{Code: discordgo.ErrCodeUnknownBan, Message: "Unknown Ban"},
	}

	router.HandleInteraction(ctx, client, newSlashInteraction("guild-1", "mod-1", "unban", discordgo.PermissionBanMembers,
		&discordgo.ApplicationCommandInteractionDataOption{Name: "user", Type: discordgo.ApplicationCommandOptionUser, Value: "target-404"},
	))
	assertEphemeralResponse(t, client, 2, "not currently banned")

	if len(audit.cleared) != 1 || audit.cleared[0] != "guild-1:target-404:unban" {
		t.Fatalf("expected ClearModAction on unknown ban, got %+v", audit.cleared)
	}
	if _, found, err := timedBans.Get(ctx, "guild-1", "target-404"); err != nil || found {
		t.Fatalf("expected stale timed ban cleared on 404, found=%v err=%v", found, err)
	}
	if len(audit.snapshotEntries()) != 1 {
		t.Fatalf("expected no additional mod_unban audit entry on 404, got %d", len(audit.snapshotEntries()))
	}
}

func TestProcessExpiredBansHandlesUnknownBanAndTransientError(t *testing.T) {
	_, _, _, timedBans, audit, svc, client := setupTestEnvWithDeps(t)
	ctx := context.Background()

	now := time.Now().UTC()
	for _, uid := range []string{"u-gone", "u-err"} {
		if err := timedBans.Upsert(ctx, store.TimedBan{
			GuildID:     "guild-1",
			UserID:      uid,
			ModeratorID: "mod-1",
			Reason:      "test",
			ExpiresAt:   now.Add(-time.Minute),
			CreatedAt:   now.Add(-time.Hour),
		}); err != nil {
			t.Fatalf("Upsert(%s) failed: %v", uid, err)
		}
	}

	client.unbanErrByUser = map[string]error{
		"u-gone": &discordgo.RESTError{
			Response: &http.Response{StatusCode: http.StatusNotFound},
			Message:  &discordgo.APIErrorMessage{Code: discordgo.ErrCodeUnknownBan, Message: "Unknown Ban"},
		},
		"u-err": errors.New("temporary 503"),
	}

	n, err := svc.ProcessExpiredBans(ctx, client, now)
	if err != nil {
		t.Fatalf("ProcessExpiredBans failed: %v", err)
	}
	if n != 0 {
		t.Fatalf("expected 0 unbans logged, got %d", n)
	}

	if _, found, _ := timedBans.Get(ctx, "guild-1", "u-gone"); found {
		t.Fatal("expected u-gone timed ban row deleted on 404")
	}
	if _, found, _ := timedBans.Get(ctx, "guild-1", "u-err"); !found {
		t.Fatal("expected u-err timed ban row retained for retry on transient error")
	}
	if len(audit.cleared) != 2 {
		t.Fatalf("expected ClearModAction for both u-gone and u-err, got %+v", audit.cleared)
	}
	if len(audit.snapshotEntries()) != 0 {
		t.Fatalf("expected 0 mod_unban logs for 404 and transient error, got %d", len(audit.snapshotEntries()))
	}
}

func TestUntimeoutCommand(t *testing.T) {
	router, _, _, _, audit, _, client := setupTestEnvWithDeps(t)
	ctx := context.Background()

	// Permission denied without ModerateMembers.
	router.HandleInteraction(ctx, client, newSlashInteraction("guild-1", "user-1", "untimeout", 0,
		&discordgo.ApplicationCommandInteractionDataOption{Name: "user", Type: discordgo.ApplicationCommandOptionUser, Value: "target-1"},
	))
	assertEphemeralResponse(t, client, 0, "permission")
	if len(client.timeouts) != 0 {
		t.Fatalf("expected 0 timeout calls on unauthorized invoker, got %d", len(client.timeouts))
	}

	// Authorized /untimeout sets until=nil and logs mod_untimeout.
	router.HandleInteraction(ctx, client, newSlashInteraction("guild-1", "mod-1", "untimeout", discordgo.PermissionModerateMembers,
		&discordgo.ApplicationCommandInteractionDataOption{Name: "user", Type: discordgo.ApplicationCommandOptionUser, Value: "target-1"},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "reason", Type: discordgo.ApplicationCommandOptionString, Value: "mistake"},
	))
	assertEphemeralResponse(t, client, 1, "removed timeout")

	if len(client.timeouts) != 1 || client.timeouts[0].userID != "target-1" || client.timeouts[0].until != nil {
		t.Fatalf("expected GuildMemberTimeout with nil until, got %+v", client.timeouts)
	}
	entries := audit.snapshotEntries()
	if len(entries) != 1 || entries[0].EventType != string(store.LogEventModUntimeout) || entries[0].Reason != "mistake" {
		t.Fatalf("unexpected audit entries after untimeout: %+v", entries)
	}
}

func TestBanExpiryWorkerStopsCleanly(t *testing.T) {
	_, _, _, timedBans, _, svc, client := setupTestEnvWithDeps(t)

	now := time.Now().UTC()
	if err := timedBans.Upsert(context.Background(), store.TimedBan{
		GuildID:     "guild-1",
		UserID:      "worker-target",
		ModeratorID: "mod-1",
		Reason:      "expired",
		ExpiresAt:   now.Add(-time.Second),
		CreatedAt:   now.Add(-time.Hour),
	}); err != nil {
		t.Fatalf("Upsert failed: %v", err)
	}

	workerCtx, cancel := context.WithCancel(context.Background())
	done := svc.StartBanExpiryWorker(workerCtx, client, 20*time.Millisecond)

	deadline := time.Now().Add(2 * time.Second)
	for time.Now().Before(deadline) {
		if client.unbanCount() == 1 {
			break
		}
		time.Sleep(10 * time.Millisecond)
	}
	if client.unbanCount() != 1 {
		cancel()
		<-done
		t.Fatalf("expected worker immediate sweep to unban expired ban, got %d unbans", client.unbanCount())
	}

	cancel()
	select {
	case <-done:
	case <-time.After(2 * time.Second):
		t.Fatal("StartBanExpiryWorker did not close done channel after context cancellation")
	}
}

func TestNoMuteCommandRegistered(t *testing.T) {
	checkRouter := func(name string, router *bot.Router) {
		t.Helper()
		seen := make(map[string]bool)
		for _, cmd := range router.Commands() {
			seen[cmd.Name] = true
		}
		if seen["mute"] {
			t.Fatalf("%s: /mute command MUST NOT be registered", name)
		}
		if seen["modlog"] {
			t.Fatalf("%s: /modlog command MUST NOT be registered", name)
		}
		for _, required := range []string{"ban", "unban", "kick", "timeout", "untimeout", "warn", "warnings"} {
			if !seen[required] {
				t.Fatalf("%s: expected /%s command to be registered", name, required)
			}
		}
	}

	legacyRouter, _, _, _ := setupTestEnv(t)
	checkRouter("Register", legacyRouter)

	depsRouter, _, _, _, _, _, _ := setupTestEnvWithDeps(t)
	checkRouter("RegisterWithDeps", depsRouter)
}

func TestTimeoutAndUntimeoutMarkAndClearModAction(t *testing.T) {
	_, _, _, _, audit, svc, client := setupTestEnvWithDeps(t)
	ctx := context.Background()

	if _, err := svc.Timeout(ctx, client, "guild-1", "mod-1", "target-1", "10m", 1, "cooling off"); err != nil {
		t.Fatalf("svc.Timeout failed: %v", err)
	}
	if _, err := svc.Untimeout(ctx, client, "guild-1", "mod-1", "target-1", "appealed"); err != nil {
		t.Fatalf("svc.Untimeout failed: %v", err)
	}

	if len(audit.marked) != 2 || audit.marked[0] != "guild-1:target-1:timeout" || audit.marked[1] != "guild-1:target-1:untimeout" {
		t.Fatalf("expected audit.marked to contain timeout and untimeout, got %+v", audit.marked)
	}
	if len(audit.cleared) != 0 {
		t.Fatalf("expected no cleared actions on success, got %+v", audit.cleared)
	}

	client.timeoutErr = errors.New("api error")
	if _, err := svc.Timeout(ctx, client, "guild-1", "mod-1", "target-1", "10m", 1, "cooling off"); err == nil {
		t.Fatal("expected svc.Timeout to fail when timeoutErr is set")
	}
	if _, err := svc.Untimeout(ctx, client, "guild-1", "mod-1", "target-1", "appealed"); err == nil {
		t.Fatal("expected svc.Untimeout to fail when timeoutErr is set")
	}

	if len(audit.cleared) != 2 || audit.cleared[0] != "guild-1:target-1:timeout" || audit.cleared[1] != "guild-1:target-1:untimeout" {
		t.Fatalf("expected audit.cleared to contain timeout and untimeout on error, got %+v", audit.cleared)
	}
}

func TestModerationHierarchyOwnerAndDeleteDaysValidation(t *testing.T) {
	_, _, _, client := setupTestEnv(t)
	db, err := store.Open(":memory:")
	if err != nil {
		t.Fatalf("store.Open: %v", err)
	}
	t.Cleanup(func() { _ = db.Close() })
	if err := store.Migrate(context.Background(), db); err != nil {
		t.Fatalf("store.Migrate: %v", err)
	}
	guilds := store.NewGuildRepo(db)
	warnings := store.NewWarningRepo(db)
	rules := store.NewRuleRepo(db)
	timedBans := store.NewTimedBanRepo(db)
	ctx := context.Background()
	if _, err := rules.Set(ctx, "guild-1", 1, "No spam"); err != nil {
		t.Fatalf("rules.Set: %v", err)
	}

	svc := moderation.NewServiceWithDeps(guilds, warnings, rules, timedBans, nil, nil)

	// Cannot warn or ban server owner ("owner-1").
	if _, err := svc.Warn(ctx, client, "guild-1", "mod-1", "owner-1", 1, "test"); err == nil || !strings.Contains(err.Error(), "owner") {
		t.Fatalf("expected owner protection error on warn, got %v", err)
	}
	if _, err := svc.Ban(ctx, client, "guild-1", "mod-1", "owner-1", 1, "test", 0, ""); err == nil || !strings.Contains(err.Error(), "owner") {
		t.Fatalf("expected owner protection error on ban, got %v", err)
	}

	// Cannot moderate equal-or-higher role ("mod-2" has pos 10 == "mod-1" pos 10).
	if _, err := svc.Kick(ctx, client, "guild-1", "mod-1", "mod-2", 1, "test"); err == nil || !strings.Contains(err.Error(), "higher role") {
		t.Fatalf("expected hierarchy error on kick, got %v", err)
	}

	// Invalid delete_days must return explicit error instead of silently zeroing.
	if _, err := svc.Ban(ctx, client, "guild-1", "mod-1", "target-1", 1, "test", 8, ""); err == nil || !strings.Contains(err.Error(), "delete_days") {
		t.Fatalf("expected delete_days validation error, got %v", err)
	}
}
