package moderation_test

import (
	"context"
	"io"
	"log/slog"
	"strings"
	"testing"
	"time"

	"alpha-bot/internal/bot"
	"alpha-bot/internal/moderation"
	"alpha-bot/internal/store"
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
	botUserID string
	responses []recordedResponse
	embeds    []recordedEmbed
	bans      []recordedBan
	kicks     []recordedKick
	timeouts  []recordedTimeout
}

func (f *fakeClient) BotUserID() string {
	return f.botUserID
}

func (f *fakeClient) GuildName(string) string {
	return "Test Guild"
}

func (f *fakeClient) InteractionRespond(i *discordgo.Interaction, resp *discordgo.InteractionResponse) error {
	f.responses = append(f.responses, recordedResponse{interaction: i, resp: resp})
	return nil
}

func (f *fakeClient) ChannelMessageSendEmbed(channelID string, embed *discordgo.MessageEmbed) (*discordgo.Message, error) {
	f.embeds = append(f.embeds, recordedEmbed{channelID: channelID, embed: embed})
	return &discordgo.Message{}, nil
}

func (f *fakeClient) ChannelMessageSendComplex(string, *discordgo.MessageSend) (*discordgo.Message, error) {
	return &discordgo.Message{}, nil
}

func (f *fakeClient) GuildBanCreateWithReason(guildID, userID, reason string, deleteMessageDays int) error {
	f.bans = append(f.bans, recordedBan{
		guildID:           guildID,
		userID:            userID,
		reason:            reason,
		deleteMessageDays: deleteMessageDays,
	})
	return nil
}

func (f *fakeClient) GuildMemberDeleteWithReason(guildID, userID, reason string) error {
	f.kicks = append(f.kicks, recordedKick{
		guildID: guildID,
		userID:  userID,
		reason:  reason,
	})
	return nil
}

func (f *fakeClient) GuildMemberTimeout(guildID, userID string, until *time.Time) error {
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

func TestKickDefaultReasonAndModlogCommand(t *testing.T) {
	router, guilds, _, client := setupTestEnv(t)
	ctx := context.Background()

	// Set modlog channel via /modlog
	modlogSet := newSlashInteraction("guild-1", "admin-1", "modlog", discordgo.PermissionManageGuild,
		&discordgo.ApplicationCommandInteractionDataOption{
			Name:  "channel",
			Type:  discordgo.ApplicationCommandOptionChannel,
			Value: "modlog-ch-2",
		},
	)
	router.HandleInteraction(ctx, client, modlogSet)
	assertEphemeralResponse(t, client, 0, "modlog-ch-2")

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

	// Clear modlog channel via /modlog with no options
	modlogClear := newSlashInteraction("guild-1", "admin-1", "modlog", discordgo.PermissionManageGuild)
	router.HandleInteraction(ctx, client, modlogClear)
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
