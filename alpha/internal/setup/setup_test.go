package setup_test

import (
	"context"
	"errors"
	"io"
	"log/slog"
	"strings"
	"testing"
	"time"
	"unicode/utf8"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/setup"
	"kekse-bot/internal/store"
	"github.com/bwmarrin/discordgo"
)

type fakeClient struct {
	botID       string
	responses   []*discordgo.InteractionResponse
	nickCalls   []nickCall
	nickErr     error
	sentEmbeds  []sentEmbed
}

type sentEmbed struct {
	channelID string
	embed     *discordgo.MessageEmbed
}

type nickCall struct {
	guildID  string
	userID   string
	nickname string
}

func (f *fakeClient) BotUserID() string               { return f.botID }
func (f *fakeClient) GuildName(string) string         { return "Test Server" }
func (f *fakeClient) ChannelName(string) string       { return "" }
func (f *fakeClient) RoleName(string, string) string  { return "" }
func (f *fakeClient) InteractionRespond(_ *discordgo.Interaction, r *discordgo.InteractionResponse) error {
	f.responses = append(f.responses, r)
	return nil
}
func (f *fakeClient) ChannelMessageSend(string, string) (*discordgo.Message, error) {
	return &discordgo.Message{}, nil
}
func (f *fakeClient) ChannelMessageSendEmbed(ch string, embed *discordgo.MessageEmbed) (*discordgo.Message, error) {
	f.sentEmbeds = append(f.sentEmbeds, sentEmbed{channelID: ch, embed: embed})
	return &discordgo.Message{}, nil
}
func (f *fakeClient) ChannelMessageSendComplex(string, *discordgo.MessageSend) (*discordgo.Message, error) {
	return &discordgo.Message{}, nil
}
func (f *fakeClient) GuildBanCreateWithReason(string, string, string, int) error { return nil }
func (f *fakeClient) GuildBanDelete(string, string) error                        { return nil }
func (f *fakeClient) GuildMemberDeleteWithReason(string, string, string) error    { return nil }
func (f *fakeClient) GuildMemberTimeout(string, string, *time.Time) error         { return nil }
func (f *fakeClient) GuildMemberRoleAdd(string, string, string) error             { return nil }
func (f *fakeClient) GuildMemberRoleRemove(string, string, string) error          { return nil }
func (f *fakeClient) MemberHasRole(string, string, string) (bool, error)          { return false, nil }
func (f *fakeClient) GuildMemberNickname(guildID, userID, nickname string) error {
	f.nickCalls = append(f.nickCalls, nickCall{guildID: guildID, userID: userID, nickname: nickname})
	return f.nickErr
}

func setupTestEnv(t *testing.T) (*bot.Router, *store.GuildRepo, *fakeClient) {
	t.Helper()
	db, err := store.Open(":memory:")
	if err != nil {
		t.Fatalf("store.Open: %v", err)
	}
	t.Cleanup(func() { _ = db.Close() })
	if err := store.Migrate(context.Background(), db); err != nil {
		t.Fatalf("store.Migrate: %v", err)
	}

	guilds := store.NewGuildRepo(db)
	router := bot.NewRouter(slog.New(slog.NewTextHandler(io.Discard, nil)))
	setup.Register(router, guilds, "Kekse")
	return router, guilds, &fakeClient{botID: "bot-1"}
}

func cmdInteraction(name string, opts ...*discordgo.ApplicationCommandInteractionDataOption) *discordgo.InteractionCreate {
	return &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			Type:    discordgo.InteractionApplicationCommand,
			GuildID: "guild-1",
			Member: &discordgo.Member{
				User:        &discordgo.User{ID: "admin-1"},
				Permissions: discordgo.PermissionManageGuild,
			},
			Data: discordgo.ApplicationCommandInteractionData{
				Name:    name,
				Options: opts,
			},
		},
	}
}

func TestSetupConfiguresAllFieldsAndNickname(t *testing.T) {
	router, guilds, client := setupTestEnv(t)

	i := cmdInteraction("setup",
		&discordgo.ApplicationCommandInteractionDataOption{Name: "modlog_channel", Type: discordgo.ApplicationCommandOptionChannel, Value: "ch-mod"},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "welcome_channel", Type: discordgo.ApplicationCommandOptionChannel, Value: "ch-wel"},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "welcome_message", Type: discordgo.ApplicationCommandOptionString, Value: "Hi {user}!"},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "autorole", Type: discordgo.ApplicationCommandOptionRole, Value: "role-1"},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "bot_nickname", Type: discordgo.ApplicationCommandOptionString, Value: "Sunucu Botu"},
	)

	router.HandleInteraction(context.Background(), client, i)

	if len(client.nickCalls) != 1 || client.nickCalls[0].userID != "@me" || client.nickCalls[0].nickname != "Sunucu Botu" {
		t.Fatalf("unexpected nick calls: %+v", client.nickCalls)
	}

	s, err := guilds.Get(context.Background(), "guild-1")
	if err != nil {
		t.Fatalf("guilds.Get: %v", err)
	}
	if s.ModlogChannelID != "ch-mod" || s.WelcomeChannelID != "ch-wel" || s.WelcomeMessage != "Hi {user}!" || s.AutoroleID != "role-1" || s.BotNickname != "Sunucu Botu" {
		t.Fatalf("unexpected saved settings: %+v", s)
	}
	if len(client.responses) != 1 || !strings.Contains(client.responses[0].Data.Content, "Kekse") {
		t.Fatalf("expected summary mentioning bot name, got %+v", client.responses)
	}
}

func TestSettingsSetPreservesOtherFieldsAndViewShowsThem(t *testing.T) {
	router, guilds, client := setupTestEnv(t)
	if err := guilds.Upsert(context.Background(), store.GuildSettings{
		GuildID:         "guild-1",
		ModlogChannelID: "ch-mod",
		AutoroleID:      "role-1",
	}); err != nil {
		t.Fatalf("seed Upsert: %v", err)
	}

	setCmd := cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "set",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "welcome_channel", Type: discordgo.ApplicationCommandOptionChannel, Value: "ch-wel"},
		},
	})
	router.HandleInteraction(context.Background(), client, setCmd)

	s, err := guilds.Get(context.Background(), "guild-1")
	if err != nil {
		t.Fatalf("guilds.Get: %v", err)
	}
	if s.ModlogChannelID != "ch-mod" || s.AutoroleID != "role-1" || s.WelcomeChannelID != "ch-wel" {
		t.Fatalf("expected existing fields preserved, got %+v", s)
	}

	viewCmd := cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "view",
		Type: discordgo.ApplicationCommandOptionSubCommand,
	})
	router.HandleInteraction(context.Background(), client, viewCmd)
	if len(client.responses) != 2 || !strings.Contains(client.responses[1].Data.Content, "<#ch-mod>") {
		t.Fatalf("expected view response with <#ch-mod>, got %+v", client.responses)
	}
}

func TestSettingsProfileUpdatesAndResetsBotNickname(t *testing.T) {
	router, guilds, client := setupTestEnv(t)

	// Set nickname
	router.HandleInteraction(context.Background(), client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "profile",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "nickname", Type: discordgo.ApplicationCommandOptionString, Value: "Kekse TR"},
		},
	}))

	s, _ := guilds.Get(context.Background(), "guild-1")
	if s.BotNickname != "Kekse TR" {
		t.Fatalf("expected BotNickname 'Kekse TR', got %q", s.BotNickname)
	}

	// Reset nickname (omitted nickname option -> "")
	router.HandleInteraction(context.Background(), client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "profile",
		Type: discordgo.ApplicationCommandOptionSubCommand,
	}))

	s, _ = guilds.Get(context.Background(), "guild-1")
	if s.BotNickname != "" {
		t.Fatalf("expected cleared BotNickname, got %q", s.BotNickname)
	}
	if len(client.nickCalls) != 2 || client.nickCalls[1].nickname != "" {
		t.Fatalf("expected second nick call to clear nickname, got %+v", client.nickCalls)
	}
}

func TestSettingsProfileHandlesDiscordErrorGracefully(t *testing.T) {
	router, _, client := setupTestEnv(t)
	client.nickErr = errors.New("missing manage nicknames")

	router.HandleInteraction(context.Background(), client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "profile",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "nickname", Type: discordgo.ApplicationCommandOptionString, Value: "Kekse TR"},
		},
	}))

	if len(client.responses) != 1 || !strings.Contains(client.responses[0].Data.Content, "Failed") {
		t.Fatalf("expected failure reply, got %+v", client.responses)
	}
}

func TestSettingsEmbedAndAnnouncementEmbedCommand(t *testing.T) {
	router, guilds, client := setupTestEnv(t)
	ctx := context.Background()

	// Invalid hex color rejected
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "embed",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "color", Type: discordgo.ApplicationCommandOptionString, Value: "zzzzzz"},
		},
	}))
	if len(client.responses) != 1 || !strings.Contains(client.responses[0].Data.Content, "6-digit hex") {
		t.Fatalf("expected hex color validation error, got %+v", client.responses)
	}

	// Valid embed theme & localized titles
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "embed",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "color", Type: discordgo.ApplicationCommandOptionString, Value: "#FF5733"},
			{Name: "footer", Type: discordgo.ApplicationCommandOptionString, Value: "Sunucu Yönetimi"},
			{Name: "welcome_title", Type: discordgo.ApplicationCommandOptionString, Value: "Hoş Geldin!"},
			{Name: "rules_title", Type: discordgo.ApplicationCommandOptionString, Value: "Sunucu Kuralları"},
			{Name: "modlog_title", Type: discordgo.ApplicationCommandOptionString, Value: "Moderasyon: {action}"},
		},
	}))

	s, _ := guilds.Get(ctx, "guild-1")
	if s.EmbedColor != "#FF5733" || s.EmbedFooter != "Sunucu Yönetimi" || s.WelcomeTitle != "Hoş Geldin!" || s.RulesTitle != "Sunucu Kuralları" || s.ModlogTitle != "Moderasyon: {action}" {
		t.Fatalf("unexpected embed theme saved: %+v", s)
	}

	// /embed uses guild theme by default and converts \n to newline
	ann := cmdInteraction("embed",
		&discordgo.ApplicationCommandInteractionDataOption{Name: "title", Type: discordgo.ApplicationCommandOptionString, Value: "Duyuru"},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "description", Type: discordgo.ApplicationCommandOptionString, Value: `Satır 1\nSatır 2`},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "channel", Type: discordgo.ApplicationCommandOptionChannel, Value: "ch-ann"},
	)
	router.HandleInteraction(ctx, client, ann)

	if len(client.sentEmbeds) != 1 || client.sentEmbeds[0].channelID != "ch-ann" {
		t.Fatalf("expected embed sent to ch-ann, got %+v", client.sentEmbeds)
	}
	got := client.sentEmbeds[0].embed
	if got.Color != 0xFF5733 || got.Footer == nil || got.Footer.Text != "Sunucu Yönetimi" || got.Description != "Satır 1\nSatır 2" {
		t.Fatalf("unexpected announcement embed: %+v", got)
	}
}

func setupTestEnvWithLogs(t *testing.T) (*bot.Router, *store.GuildRepo, *store.LogRepo, *setup.Service, *fakeClient) {
	t.Helper()
	db, err := store.Open(":memory:")
	if err != nil {
		t.Fatalf("store.Open: %v", err)
	}
	t.Cleanup(func() { _ = db.Close() })
	if err := store.Migrate(context.Background(), db); err != nil {
		t.Fatalf("store.Migrate: %v", err)
	}

	guilds := store.NewGuildRepo(db)
	logs := store.NewLogRepo(db)
	router := bot.NewRouter(slog.New(slog.NewTextHandler(io.Discard, nil)))
	svc := setup.RegisterWithLogs(router, guilds, logs, "Kekse")
	return router, guilds, logs, svc, &fakeClient{botID: "bot-1"}
}

func componentInteraction(perm int64, customID string, values ...string) *discordgo.InteractionCreate {
	return &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			Type:    discordgo.InteractionMessageComponent,
			GuildID: "guild-1",
			Member: &discordgo.Member{
				User:        &discordgo.User{ID: "user-1"},
				Permissions: perm,
			},
			Data: discordgo.MessageComponentInteractionData{
				CustomID: customID,
				Values:   values,
			},
		},
	}
}

func cmdInteractionWithPerm(perm int64, name string, opts ...*discordgo.ApplicationCommandInteractionDataOption) *discordgo.InteractionCreate {
	return &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			Type:    discordgo.InteractionApplicationCommand,
			GuildID: "guild-1",
			Member: &discordgo.Member{
				User:        &discordgo.User{ID: "user-1"},
				Permissions: perm,
			},
			Data: discordgo.ApplicationCommandInteractionData{
				Name:    name,
				Options: opts,
			},
		},
	}
}

func TestSettingsCommandIncludesNewLogSubcommands(t *testing.T) {
	router, _, _, _, _ := setupTestEnvWithLogs(t)
	var settingsCmd *discordgo.ApplicationCommand
	for _, cmd := range router.Commands() {
		if cmd.Name == "settings" {
			settingsCmd = cmd
			break
		}
	}
	if settingsCmd == nil {
		t.Fatal("expected /settings command to be registered")
	}
	if settingsCmd.DefaultMemberPermissions == nil || *settingsCmd.DefaultMemberPermissions != discordgo.PermissionManageGuild {
		t.Fatalf("expected /settings DefaultMemberPermissions PermissionManageGuild, got %v", settingsCmd.DefaultMemberPermissions)
	}

	gotSubs := make(map[string]bool, len(settingsCmd.Options))
	for _, opt := range settingsCmd.Options {
		if opt.Type != discordgo.ApplicationCommandOptionSubCommand {
			t.Fatalf("expected flat subcommand, got type %v for %s", opt.Type, opt.Name)
		}
		gotSubs[opt.Name] = true
	}
	for _, want := range []string{"view", "set", "profile", "embed", "logs", "log_toggle", "log_channel", "log_format"} {
		if !gotSubs[want] {
			t.Fatalf("missing /settings subcommand %q (got %+v)", want, gotSubs)
		}
	}
}

func TestSettingsViewIncludesLoggingSummaryAndBoundsLength(t *testing.T) {
	router, guilds, logs, _, client := setupTestEnvWithLogs(t)
	ctx := context.Background()

	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "view",
		Type: discordgo.ApplicationCommandOptionSubCommand,
	}))
	if len(client.responses) != 1 {
		t.Fatalf("expected 1 response, got %d", len(client.responses))
	}
	content := client.responses[0].Data.Content
	for _, want := range []string{"Logging Configuration", "single", "Embed", "Moderation"} {
		if !strings.Contains(content, want) {
			t.Fatalf("expected /settings view to contain %q, got:\n%s", want, content)
		}
	}

	// Seed oversized guild and logging config with multi-byte UTF-8 characters.
	longText := strings.Repeat("Ş", 1800)
	if err := guilds.Upsert(ctx, store.GuildSettings{
		GuildID:        "guild-1",
		WelcomeMessage: longText,
		EmbedFooter:    longText,
		WelcomeTitle:   longText,
	}); err != nil {
		t.Fatalf("guilds.Upsert: %v", err)
	}
	_ = logs.SetRoutingMode(ctx, "guild-1", store.RoutingModePerCategory)
	for _, cat := range store.AllCategories() {
		_ = logs.SetCategoryEnabled(ctx, "guild-1", cat, true)
		_ = logs.SetCategoryChannel(ctx, "guild-1", cat, "ch-"+string(cat)+"-1234567890")
	}

	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "view",
		Type: discordgo.ApplicationCommandOptionSubCommand,
	}))
	bounded := client.responses[1].Data.Content
	if len(bounded) > 2000 {
		t.Fatalf("expected /settings view bounded to <= 2000 bytes, got %d", len(bounded))
	}
	if !utf8.ValidString(bounded) {
		t.Fatal("expected truncated summary to remain valid UTF-8")
	}
	if !strings.HasSuffix(bounded, "...") {
		t.Fatalf("expected truncated summary to end with '...', got tail %q", bounded[len(bounded)-10:])
	}
}

func TestSettingsLogToggleCategoryAndEvent(t *testing.T) {
	router, _, logs, _, client := setupTestEnvWithLogs(t)
	ctx := context.Background()

	// Enable messages category
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "log_toggle",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "enabled", Type: discordgo.ApplicationCommandOptionBoolean, Value: true},
			{Name: "category", Type: discordgo.ApplicationCommandOptionString, Value: "messages"},
		},
	}))

	s, err := logs.Get(ctx, "guild-1")
	if err != nil {
		t.Fatalf("logs.Get: %v", err)
	}
	if !s.IsEventEnabled(store.LogEventMessageEdit) || !s.IsEventEnabled(store.LogEventMessageDelete) {
		t.Fatalf("expected messages events enabled, got %+v", s)
	}

	// Disable single event message_edit
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "log_toggle",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "enabled", Type: discordgo.ApplicationCommandOptionBoolean, Value: false},
			{Name: "event", Type: discordgo.ApplicationCommandOptionString, Value: "message_edit"},
		},
	}))

	s, _ = logs.Get(ctx, "guild-1")
	if s.IsEventEnabled(store.LogEventMessageEdit) {
		t.Fatal("expected message_edit to be disabled")
	}
	if !s.IsEventEnabled(store.LogEventMessageDelete) {
		t.Fatal("expected message_delete to remain enabled")
	}

	// Validation errors: missing category & event, unknown event, mismatched category/event
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "log_toggle",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "enabled", Type: discordgo.ApplicationCommandOptionBoolean, Value: true},
		},
	}))
	if !strings.Contains(client.responses[len(client.responses)-1].Data.Content, "provide a `category` or an `event`") {
		t.Fatalf("expected validation error for missing category/event, got %q", client.responses[len(client.responses)-1].Data.Content)
	}

	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "log_toggle",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "enabled", Type: discordgo.ApplicationCommandOptionBoolean, Value: true},
			{Name: "event", Type: discordgo.ApplicationCommandOptionString, Value: "not_an_event"},
		},
	}))
	if !strings.Contains(client.responses[len(client.responses)-1].Data.Content, "Unknown logging event") {
		t.Fatalf("expected unknown event error, got %q", client.responses[len(client.responses)-1].Data.Content)
	}

	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "log_toggle",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "enabled", Type: discordgo.ApplicationCommandOptionBoolean, Value: true},
			{Name: "category", Type: discordgo.ApplicationCommandOptionString, Value: "messages"},
			{Name: "event", Type: discordgo.ApplicationCommandOptionString, Value: "mod_ban"},
		},
	}))
	if !strings.Contains(client.responses[len(client.responses)-1].Data.Content, "belongs to") {
		t.Fatalf("expected category/event mismatch error, got %q", client.responses[len(client.responses)-1].Data.Content)
	}

	// Nil LogRepo guard
	legacyRouter, _, legacyClient := setupTestEnv(t)
	legacyRouter.HandleInteraction(ctx, legacyClient, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "log_toggle",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "enabled", Type: discordgo.ApplicationCommandOptionBoolean, Value: true},
			{Name: "category", Type: discordgo.ApplicationCommandOptionString, Value: "messages"},
		},
	}))
	if len(legacyClient.responses) != 1 || !strings.Contains(legacyClient.responses[0].Data.Content, "not configured") {
		t.Fatalf("expected graceful reply when LogRepo is nil, got %+v", legacyClient.responses)
	}
}

func TestSettingsLogChannelSinglePerCategoryAndClear(t *testing.T) {
	router, _, logs, _, client := setupTestEnvWithLogs(t)
	ctx := context.Background()

	// Set single channel (omitting mode switches/stays single)
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "log_channel",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "channel", Type: discordgo.ApplicationCommandOptionChannel, Value: "ch-all"},
		},
	}))
	s, _ := logs.Get(ctx, "guild-1")
	if s.RoutingMode != store.RoutingModeSingle || s.SingleChannelID != "ch-all" {
		t.Fatalf("expected single channel ch-all, got %+v", s)
	}

	// Set category channel (omitting mode switches to per_category)
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "log_channel",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "category", Type: discordgo.ApplicationCommandOptionString, Value: "voice"},
			{Name: "channel", Type: discordgo.ApplicationCommandOptionChannel, Value: "ch-voice"},
		},
	}))
	s, _ = logs.Get(ctx, "guild-1")
	if s.RoutingMode != store.RoutingModePerCategory || s.Categories[store.LogCatVoice].ChannelID != "ch-voice" {
		t.Fatalf("expected per_category with voice=ch-voice, got %+v", s)
	}

	// Clear category channel (omit channel)
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "log_channel",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "category", Type: discordgo.ApplicationCommandOptionString, Value: "voice"},
		},
	}))
	s, _ = logs.Get(ctx, "guild-1")
	if s.Categories[store.LogCatVoice].ChannelID != "" {
		t.Fatalf("expected voice channel cleared, got %q", s.Categories[store.LogCatVoice].ChannelID)
	}

	// Switch back to single mode preserving ch-all
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "log_channel",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "mode", Type: discordgo.ApplicationCommandOptionString, Value: "single"},
		},
	}))
	s, _ = logs.Get(ctx, "guild-1")
	if s.RoutingMode != store.RoutingModeSingle || s.SingleChannelID != "ch-all" {
		t.Fatalf("expected single mode preserving ch-all, got %+v", s)
	}

	// Clear single channel (no mode, no category, no channel)
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "log_channel",
		Type: discordgo.ApplicationCommandOptionSubCommand,
	}))
	s, _ = logs.Get(ctx, "guild-1")
	if s.SingleChannelID != "" {
		t.Fatalf("expected single channel cleared, got %q", s.SingleChannelID)
	}
}

func TestSettingsLogFormatGlobalCategoryEventAndReset(t *testing.T) {
	router, _, logs, _, client := setupTestEnvWithLogs(t)
	ctx := context.Background()

	// Global -> plain text (false)
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "log_format",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "embed", Type: discordgo.ApplicationCommandOptionBoolean, Value: false},
		},
	}))
	s, _ := logs.Get(ctx, "guild-1")
	if s.GlobalEmbed || s.UseEmbed(store.LogEventModBan) || s.UseEmbed(store.LogEventMessageEdit) {
		t.Fatalf("expected global plain text, got %+v", s)
	}

	// Category moderation -> embed (true)
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "log_format",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "embed", Type: discordgo.ApplicationCommandOptionBoolean, Value: true},
			{Name: "category", Type: discordgo.ApplicationCommandOptionString, Value: "moderation"},
		},
	}))
	s, _ = logs.Get(ctx, "guild-1")
	if !s.UseEmbed(store.LogEventModBan) || s.UseEmbed(store.LogEventMessageEdit) {
		t.Fatalf("expected moderation embed=true and messages=false, got %+v", s)
	}

	// Event mod_ban -> plain text (false)
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "log_format",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "embed", Type: discordgo.ApplicationCommandOptionBoolean, Value: false},
			{Name: "event", Type: discordgo.ApplicationCommandOptionString, Value: "mod_ban"},
		},
	}))
	s, _ = logs.Get(ctx, "guild-1")
	if s.UseEmbed(store.LogEventModBan) || !s.UseEmbed(store.LogEventModKick) {
		t.Fatalf("expected mod_ban=false and mod_kick=true, got %+v", s)
	}

	// Reset event mod_ban -> inherits category (true)
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "log_format",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "embed", Type: discordgo.ApplicationCommandOptionBoolean, Value: true},
			{Name: "event", Type: discordgo.ApplicationCommandOptionString, Value: "mod_ban"},
			{Name: "reset", Type: discordgo.ApplicationCommandOptionBoolean, Value: true},
		},
	}))
	s, _ = logs.Get(ctx, "guild-1")
	if !s.UseEmbed(store.LogEventModBan) {
		t.Fatal("expected mod_ban to inherit category embed=true after reset")
	}

	// Reset category moderation -> inherits global (false)
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "log_format",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "embed", Type: discordgo.ApplicationCommandOptionBoolean, Value: true},
			{Name: "category", Type: discordgo.ApplicationCommandOptionString, Value: "moderation"},
			{Name: "reset", Type: discordgo.ApplicationCommandOptionBoolean, Value: true},
		},
	}))
	s, _ = logs.Get(ctx, "guild-1")
	if s.UseEmbed(store.LogEventModBan) {
		t.Fatal("expected moderation to inherit global embed=false after category reset")
	}

	// Reset without category/event -> error
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "log_format",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "embed", Type: discordgo.ApplicationCommandOptionBoolean, Value: true},
			{Name: "reset", Type: discordgo.ApplicationCommandOptionBoolean, Value: true},
		},
	}))
	if !strings.Contains(client.responses[len(client.responses)-1].Data.Content, "Specify a `category` or `event`") {
		t.Fatalf("expected error when reset=true without category/event, got %q", client.responses[len(client.responses)-1].Data.Content)
	}
}

func TestSettingsLogsInteractivePanelAndComponentActions(t *testing.T) {
	router, _, logs, _, client := setupTestEnvWithLogs(t)
	ctx := context.Background()

	// 1. Open /settings logs
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "logs",
		Type: discordgo.ApplicationCommandOptionSubCommand,
	}))
	if len(client.responses) != 1 {
		t.Fatalf("expected 1 response, got %d", len(client.responses))
	}
	resp := client.responses[0]
	if resp.Type != discordgo.InteractionResponseChannelMessageWithSource || resp.Data.Flags != discordgo.MessageFlagsEphemeral {
		t.Fatalf("expected ephemeral channel message response, got %+v", resp)
	}
	if len(resp.Data.Embeds) != 1 || len(resp.Data.Components) != 5 {
		t.Fatalf("expected 1 embed and 5 component rows, got %d embeds, %d rows", len(resp.Data.Embeds), len(resp.Data.Components))
	}

	// Verify 5 rows structure
	row1 := resp.Data.Components[0].(discordgo.ActionsRow)
	catMenu := row1.Components[0].(discordgo.SelectMenu)
	if catMenu.CustomID != "settings_log:cat" || len(catMenu.Options) != len(store.AllCategories()) {
		t.Fatalf("unexpected row 1 category menu: %+v", catMenu)
	}
	row2 := resp.Data.Components[1].(discordgo.ActionsRow)
	evMenu := row2.Components[0].(discordgo.SelectMenu)
	if evMenu.CustomID != "settings_log:ev:moderation" || len(evMenu.Options) != 6 {
		t.Fatalf("unexpected row 2 event menu: %+v", evMenu)
	}
	row3 := resp.Data.Components[2].(discordgo.ActionsRow)
	chMenu := row3.Components[0].(discordgo.SelectMenu)
	if chMenu.CustomID != "settings_log:ch:moderation:mod_ban" || chMenu.MenuType != discordgo.ChannelSelectMenu || len(chMenu.ChannelTypes) != 1 || chMenu.ChannelTypes[0] != discordgo.ChannelTypeGuildText {
		t.Fatalf("unexpected row 3 channel menu: %+v", chMenu)
	}
	row4 := resp.Data.Components[3].(discordgo.ActionsRow)
	row5 := resp.Data.Components[4].(discordgo.ActionsRow)
	if len(row4.Components) != 5 || len(row5.Components) != 2 {
		t.Fatalf("expected 5 buttons in row 4 and 2 in row 5, got %d and %d", len(row4.Components), len(row5.Components))
	}

	// 2. Category select -> messages
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_log:cat", "messages"))
	upd := client.responses[len(client.responses)-1]
	if upd.Type != discordgo.InteractionResponseUpdateMessage {
		t.Fatalf("expected InteractionResponseUpdateMessage, got %v", upd.Type)
	}
	evMenu2 := upd.Data.Components[1].(discordgo.ActionsRow).Components[0].(discordgo.SelectMenu)
	if evMenu2.CustomID != "settings_log:ev:messages" || len(evMenu2.Options) != len(store.EventsForCategory(store.LogCatMessages)) {
		t.Fatalf("expected messages event menu, got %+v", evMenu2)
	}

	// 3. Event select -> message_delete
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_log:ev:messages", "message_delete"))
	upd = client.responses[len(client.responses)-1]
	chMenu2 := upd.Data.Components[2].(discordgo.ActionsRow).Components[0].(discordgo.SelectMenu)
	if chMenu2.CustomID != "settings_log:ch:messages:message_delete" {
		t.Fatalf("expected updated channel select custom_id, got %q", chMenu2.CustomID)
	}

	// 4. cat_toggle -> enables messages
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_log:cat_toggle:messages:message_delete"))
	s, _ := logs.Get(ctx, "guild-1")
	if !s.IsEventEnabled(store.LogEventMessageEdit) || !s.IsEventEnabled(store.LogEventMessageDelete) {
		t.Fatal("expected messages category enabled via cat_toggle")
	}

	// 5. ev_toggle -> disables message_delete
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_log:ev_toggle:messages:message_delete"))
	s, _ = logs.Get(ctx, "guild-1")
	if s.IsEventEnabled(store.LogEventMessageDelete) || !s.IsEventEnabled(store.LogEventMessageEdit) {
		t.Fatal("expected message_delete disabled via ev_toggle while message_edit remains enabled")
	}

	// 6. ch select in single mode -> sets SingleChannelID
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_log:ch:messages:message_delete", "ch-single-1"))
	s, _ = logs.Get(ctx, "guild-1")
	if s.SingleChannelID != "ch-single-1" {
		t.Fatalf("expected SingleChannelID ch-single-1, got %q", s.SingleChannelID)
	}

	// 7. mode -> switches to per_category
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_log:mode:messages:message_delete"))
	s, _ = logs.Get(ctx, "guild-1")
	if s.RoutingMode != store.RoutingModePerCategory {
		t.Fatalf("expected per_category mode, got %q", s.RoutingMode)
	}

	// 8. ch select in per_category mode -> sets messages channel
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_log:ch:messages:message_delete", "ch-msg-1"))
	s, _ = logs.Get(ctx, "guild-1")
	if s.Categories[store.LogCatMessages].ChannelID != "ch-msg-1" {
		t.Fatalf("expected messages channel ch-msg-1, got %q", s.Categories[store.LogCatMessages].ChannelID)
	}

	// 9. clear_ch in per_category mode -> clears messages channel
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_log:clear_ch:messages:message_delete"))
	s, _ = logs.Get(ctx, "guild-1")
	if s.Categories[store.LogCatMessages].ChannelID != "" {
		t.Fatalf("expected messages channel cleared, got %q", s.Categories[store.LogCatMessages].ChannelID)
	}

	// 10. cat_fmt: when EmbedOverride == nil and GlobalEmbed == true -> sets false
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_log:cat_fmt:messages:message_delete"))
	s, _ = logs.Get(ctx, "guild-1")
	if c := s.Categories[store.LogCatMessages]; c.EmbedOverride == nil || *c.EmbedOverride {
		t.Fatalf("expected messages EmbedOverride=false, got %+v", c.EmbedOverride)
	}

	// cat_fmt again: when EmbedOverride == false -> flips to true
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_log:cat_fmt:messages:message_delete"))
	s, _ = logs.Get(ctx, "guild-1")
	if c := s.Categories[store.LogCatMessages]; c.EmbedOverride == nil || !*c.EmbedOverride {
		t.Fatalf("expected messages EmbedOverride=true, got %+v", c.EmbedOverride)
	}

	// 11. global_fmt -> flips GlobalEmbed to false
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_log:global_fmt:messages:message_delete"))
	s, _ = logs.Get(ctx, "guild-1")
	if s.GlobalEmbed {
		t.Fatal("expected GlobalEmbed flipped to false")
	}

	// 12. ev_fmt -> flips relative to UseEmbed(message_delete) (currently true via category override -> becomes false)
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_log:ev_fmt:messages:message_delete"))
	s, _ = logs.Get(ctx, "guild-1")
	if s.UseEmbed(store.LogEventMessageDelete) {
		t.Fatal("expected message_delete UseEmbed flipped to false")
	}

	// 13. Empty Values guards on cat, ev, ch must not panic and must update message cleanly
	for _, cid := range []string{"settings_log:cat", "settings_log:ev:messages", "settings_log:ch:messages:message_delete"} {
		before := len(client.responses)
		router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, cid))
		if len(client.responses) != before+1 || client.responses[before].Type != discordgo.InteractionResponseUpdateMessage {
			t.Fatalf("expected safe update on empty Values for %q, got %+v", cid, client.responses[before:])
		}
	}
}

func TestSettingsAndLogComponentsEnforceManageGuildPermission(t *testing.T) {
	router, _, logs, svc, client := setupTestEnvWithLogs(t)
	ctx := context.Background()
	nonAdmin := int64(discordgo.PermissionSendMessages)

	// Router-dispatched non-admin command rejected
	router.HandleInteraction(ctx, client, cmdInteractionWithPerm(nonAdmin, "settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "log_toggle",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "enabled", Type: discordgo.ApplicationCommandOptionBoolean, Value: true},
			{Name: "category", Type: discordgo.ApplicationCommandOptionString, Value: "messages"},
		},
	}))
	if len(client.responses) != 1 || !strings.Contains(client.responses[0].Data.Content, "permission") {
		t.Fatalf("expected permission denial from router, got %+v", client.responses)
	}

	// Direct service call without ManageGuild also rejected
	svc.HandleSettings(ctx, client, cmdInteractionWithPerm(nonAdmin, "settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "logs",
		Type: discordgo.ApplicationCommandOptionSubCommand,
	}))
	if len(client.responses) != 2 || !strings.Contains(client.responses[1].Data.Content, "permission") {
		t.Fatalf("expected permission denial from direct service call, got %+v", client.responses)
	}

	// Component click without ManageGuild rejected ephemerally without mutating DB
	router.HandleInteraction(ctx, client, componentInteraction(nonAdmin, "settings_log:cat_toggle:messages:message_edit"))
	if len(client.responses) != 3 {
		t.Fatalf("expected 3 responses, got %d", len(client.responses))
	}
	last := client.responses[2]
	if last.Type != discordgo.InteractionResponseChannelMessageWithSource || last.Data.Flags != discordgo.MessageFlagsEphemeral || !strings.Contains(last.Data.Content, "permission") {
		t.Fatalf("expected ephemeral permission rejection for component, got %+v", last)
	}

	s, _ := logs.Get(ctx, "guild-1")
	if s.IsEventEnabled(store.LogEventMessageEdit) {
		t.Fatal("expected messages category to remain disabled after unauthorized click")
	}
}

func TestSettingsLogsAndAnnouncementEmbedBoundFooterAndTotalLen(t *testing.T) {
	router, guilds, _, _, client := setupTestEnvWithLogs(t)
	ctx := context.Background()

	longFooter := strings.Repeat("Şğüİöç", 500) // 3000 runes, > 5000 bytes
	if err := guilds.Upsert(ctx, store.GuildSettings{
		GuildID:     "guild-1",
		EmbedFooter: longFooter,
	}); err != nil {
		t.Fatalf("guilds.Upsert: %v", err)
	}

	assertEmbedBounds := func(label string, e *discordgo.MessageEmbed) {
		t.Helper()
		if e == nil || e.Footer == nil {
			t.Fatalf("%s: expected embed with footer", label)
		}
		if len(e.Footer.Text) > 2048 || utf8.RuneCountInString(e.Footer.Text) > 2048 {
			t.Fatalf("%s: footer exceeds 2048 limit: bytes=%d runes=%d", label, len(e.Footer.Text), utf8.RuneCountInString(e.Footer.Text))
		}
		if !utf8.ValidString(e.Footer.Text) || !utf8.ValidString(e.Title) || !utf8.ValidString(e.Description) {
			t.Fatalf("%s: invalid UTF-8 in embed", label)
		}
		total := len(e.Title) + len(e.Description) + len(e.Footer.Text)
		for _, f := range e.Fields {
			total += len(f.Name) + len(f.Value)
		}
		if total > 6000 {
			t.Fatalf("%s: total embed length %d exceeds 6000", label, total)
		}
	}

	// /settings logs initial panel
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "logs",
		Type: discordgo.ApplicationCommandOptionSubCommand,
	}))
	assertEmbedBounds("/settings logs", client.responses[0].Data.Embeds[0])

	// HandleLogComponent update
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_log:cat_toggle:messages:message_edit"))
	assertEmbedBounds("settings_log:cat_toggle", client.responses[1].Data.Embeds[0])

	// /embed with oversized title + description + footer -> total <= 6000
	router.HandleInteraction(ctx, client, cmdInteraction("embed",
		&discordgo.ApplicationCommandInteractionDataOption{Name: "title", Type: discordgo.ApplicationCommandOptionString, Value: strings.Repeat("Başlık ", 60)},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "description", Type: discordgo.ApplicationCommandOptionString, Value: strings.Repeat("Açıklama ", 600)},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "channel", Type: discordgo.ApplicationCommandOptionChannel, Value: "ch-ann"},
	))
	if len(client.sentEmbeds) != 1 {
		t.Fatalf("expected 1 sent embed, got %d", len(client.sentEmbeds))
	}
	assertEmbedBounds("/embed", client.sentEmbeds[0].embed)
}

func autocompleteInteraction(perm int64, commandName, subcommand string, opts ...*discordgo.ApplicationCommandInteractionDataOption) *discordgo.InteractionCreate {
	return &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			Type:    discordgo.InteractionApplicationCommandAutocomplete,
			GuildID: "guild-1",
			Member: &discordgo.Member{
				User:        &discordgo.User{ID: "admin-1"},
				Permissions: perm,
			},
			Data: discordgo.ApplicationCommandInteractionData{
				Name: commandName,
				Options: []*discordgo.ApplicationCommandInteractionDataOption{
					{
						Name:    subcommand,
						Type:    discordgo.ApplicationCommandOptionSubCommand,
						Options: opts,
					},
				},
			},
		},
	}
}

func TestSettingsLogChannelPerEventAndMismatch(t *testing.T) {
	router, _, logs, _, client := setupTestEnvWithLogs(t)
	ctx := context.Background()

	// 1. Set event channel without explicit mode -> auto-switches to per_event
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "log_channel",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "event", Type: discordgo.ApplicationCommandOptionString, Value: "voice_join"},
			{Name: "channel", Type: discordgo.ApplicationCommandOptionChannel, Value: "ch-vj"},
		},
	}))
	s, err := logs.Get(ctx, "guild-1")
	if err != nil {
		t.Fatalf("logs.Get: %v", err)
	}
	if s.RoutingMode != store.RoutingModePerEvent {
		t.Fatalf("expected auto-switch to RoutingModePerEvent, got %q", s.RoutingMode)
	}
	if s.Events[store.LogEventVoiceJoin].ChannelID != "ch-vj" {
		t.Fatalf("expected voice_join channel ch-vj, got %q", s.Events[store.LogEventVoiceJoin].ChannelID)
	}

	// 2. Set another event channel with matching category provided -> sets event channel without mutating category channel
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "log_channel",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "category", Type: discordgo.ApplicationCommandOptionString, Value: "voice"},
			{Name: "event", Type: discordgo.ApplicationCommandOptionString, Value: "voice_stream"},
			{Name: "channel", Type: discordgo.ApplicationCommandOptionChannel, Value: "ch-vs"},
		},
	}))
	s, _ = logs.Get(ctx, "guild-1")
	if s.Events[store.LogEventVoiceStream].ChannelID != "ch-vs" {
		t.Fatalf("expected voice_stream channel ch-vs, got %q", s.Events[store.LogEventVoiceStream].ChannelID)
	}
	if s.Categories[store.LogCatVoice].ChannelID != "" {
		t.Fatalf("expected voice category channel to remain empty, got %q", s.Categories[store.LogCatVoice].ChannelID)
	}

	// 3. Clear event channel by omitting channel
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "log_channel",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "event", Type: discordgo.ApplicationCommandOptionString, Value: "voice_join"},
		},
	}))
	s, _ = logs.Get(ctx, "guild-1")
	if s.Events[store.LogEventVoiceJoin].ChannelID != "" {
		t.Fatalf("expected voice_join channel cleared, got %q", s.Events[store.LogEventVoiceJoin].ChannelID)
	}
	if s.Events[store.LogEventVoiceStream].ChannelID != "ch-vs" {
		t.Fatalf("expected voice_stream channel ch-vs preserved, got %q", s.Events[store.LogEventVoiceStream].ChannelID)
	}

	// 4. Switch to single then explicitly back to per_event
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "log_channel",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "mode", Type: discordgo.ApplicationCommandOptionString, Value: "single"},
		},
	}))
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "log_channel",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "mode", Type: discordgo.ApplicationCommandOptionString, Value: "per_event"},
		},
	}))
	s, _ = logs.Get(ctx, "guild-1")
	if s.RoutingMode != store.RoutingModePerEvent || s.Events[store.LogEventVoiceStream].ChannelID != "ch-vs" {
		t.Fatalf("expected per_event mode preserving ch-vs, got %+v", s)
	}

	// 5. Validation errors must NOT mutate routing mode or event channels
	// Invalid mode
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "log_channel",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "mode", Type: discordgo.ApplicationCommandOptionString, Value: "invalid_mode"},
			{Name: "event", Type: discordgo.ApplicationCommandOptionString, Value: "voice_join"},
			{Name: "channel", Type: discordgo.ApplicationCommandOptionChannel, Value: "ch-bad"},
		},
	}))
	if !strings.Contains(client.responses[len(client.responses)-1].Data.Content, "Invalid routing mode") {
		t.Fatalf("expected invalid routing mode error, got %q", client.responses[len(client.responses)-1].Data.Content)
	}
	s, _ = logs.Get(ctx, "guild-1")
	if s.RoutingMode != store.RoutingModePerEvent || s.Events[store.LogEventVoiceJoin].ChannelID != "" {
		t.Fatalf("expected no mutation on invalid mode, got %+v", s)
	}

	// Invalid event WITH mode: single -> mode MUST NOT change to single!
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "log_channel",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "mode", Type: discordgo.ApplicationCommandOptionString, Value: "single"},
			{Name: "event", Type: discordgo.ApplicationCommandOptionString, Value: "not_an_event"},
			{Name: "channel", Type: discordgo.ApplicationCommandOptionChannel, Value: "ch-bad"},
		},
	}))
	if !strings.Contains(client.responses[len(client.responses)-1].Data.Content, "Unknown logging event") {
		t.Fatalf("expected unknown event error, got %q", client.responses[len(client.responses)-1].Data.Content)
	}
	s, _ = logs.Get(ctx, "guild-1")
	if s.RoutingMode != store.RoutingModePerEvent {
		t.Fatalf("expected mode to remain per_event after invalid event error, got %q", s.RoutingMode)
	}

	// Mismatched category + event WITH mode: single -> mode MUST NOT change to single!
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "log_channel",
		Type: discordgo.ApplicationCommandOptionSubCommand,
		Options: []*discordgo.ApplicationCommandInteractionDataOption{
			{Name: "mode", Type: discordgo.ApplicationCommandOptionString, Value: "single"},
			{Name: "category", Type: discordgo.ApplicationCommandOptionString, Value: "messages"},
			{Name: "event", Type: discordgo.ApplicationCommandOptionString, Value: "voice_join"},
			{Name: "channel", Type: discordgo.ApplicationCommandOptionChannel, Value: "ch-bad"},
		},
	}))
	if !strings.Contains(client.responses[len(client.responses)-1].Data.Content, "belongs to") {
		t.Fatalf("expected category/event mismatch error, got %q", client.responses[len(client.responses)-1].Data.Content)
	}
	s, _ = logs.Get(ctx, "guild-1")
	if s.RoutingMode != store.RoutingModePerEvent || s.Events[store.LogEventVoiceJoin].ChannelID != "" {
		t.Fatalf("expected no mutation on category/event mismatch, got %+v", s)
	}
}

func TestSettingsEventAutocomplete(t *testing.T) {
	router, _, _, _, client := setupTestEnvWithLogs(t)
	ctx := context.Background()

	// Verify command definitions advertise Autocomplete on event options & per_event mode choice
	var settingsCmd *discordgo.ApplicationCommand
	for _, cmd := range router.Commands() {
		if cmd.Name == "settings" {
			settingsCmd = cmd
			break
		}
	}
	if settingsCmd == nil {
		t.Fatal("missing /settings command")
	}
	subMap := make(map[string]*discordgo.ApplicationCommandOption)
	for _, sub := range settingsCmd.Options {
		subMap[sub.Name] = sub
	}
	for _, subName := range []string{"log_toggle", "log_channel", "log_format"} {
		sub := subMap[subName]
		if sub == nil {
			t.Fatalf("missing subcommand %q", subName)
		}
		var evOpt, modeOpt *discordgo.ApplicationCommandOption
		for _, opt := range sub.Options {
			if opt.Name == "event" {
				evOpt = opt
			}
			if opt.Name == "mode" {
				modeOpt = opt
			}
		}
		if evOpt == nil || !evOpt.Autocomplete {
			t.Fatalf("expected %s.event option with Autocomplete=true, got %+v", subName, evOpt)
		}
		if subName == "log_channel" {
			if modeOpt == nil {
				t.Fatal("expected log_channel.mode option")
			}
			hasPerEvent := false
			for _, ch := range modeOpt.Choices {
				if ch.Value == string(store.RoutingModePerEvent) {
					hasPerEvent = true
					break
				}
			}
			if !hasPerEvent {
				t.Fatalf("expected log_channel.mode choices to include %q", store.RoutingModePerEvent)
			}
		}
	}

	// 1. Query "voice" on log_channel without category
	router.HandleInteraction(ctx, client, autocompleteInteraction(discordgo.PermissionManageGuild, "settings", "log_channel",
		&discordgo.ApplicationCommandInteractionDataOption{
			Name:    "event",
			Type:    discordgo.ApplicationCommandOptionString,
			Value:   "voice",
			Focused: true,
		},
	))
	if len(client.responses) != 1 {
		t.Fatalf("expected 1 autocomplete response, got %d", len(client.responses))
	}
	resp := client.responses[0]
	if resp.Type != discordgo.InteractionApplicationCommandAutocompleteResult {
		t.Fatalf("expected InteractionApplicationCommandAutocompleteResult, got %v", resp.Type)
	}
	choices := resp.Data.Choices
	if len(choices) == 0 || len(choices) > 25 {
		t.Fatalf("expected 1..25 choices for 'voice', got %d", len(choices))
	}
	gotVals := make(map[string]bool, len(choices))
	for _, ch := range choices {
		if len(ch.Name) == 0 || len(ch.Name) > 100 {
			t.Fatalf("choice Name out of bounds: %q", ch.Name)
		}
		val, _ := ch.Value.(string)
		if len(val) == 0 || len(val) > 100 {
			t.Fatalf("choice Value out of bounds: %v", ch.Value)
		}
		gotVals[val] = true
	}
	if !gotVals[string(store.LogEventVoiceJoin)] || !gotVals[string(store.LogEventVoiceStream)] {
		t.Fatalf("expected voice_join and voice_stream in choices, got %+v", gotVals)
	}

	// 2. Query "" on log_toggle with category: "voice" -> all 11 voice events only
	router.HandleInteraction(ctx, client, autocompleteInteraction(discordgo.PermissionManageGuild, "settings", "log_toggle",
		&discordgo.ApplicationCommandInteractionDataOption{
			Name:  "category",
			Type:  discordgo.ApplicationCommandOptionString,
			Value: "voice",
		},
		&discordgo.ApplicationCommandInteractionDataOption{
			Name:    "event",
			Type:    discordgo.ApplicationCommandOptionString,
			Value:   "",
			Focused: true,
		},
	))
	voiceChoices := client.responses[1].Data.Choices
	if len(voiceChoices) != len(store.EventsForCategory(store.LogCatVoice)) {
		t.Fatalf("expected %d voice choices, got %d", len(store.EventsForCategory(store.LogCatVoice)), len(voiceChoices))
	}
	for _, ch := range voiceChoices {
		owner, ok := store.CategoryForEvent(store.LogEventType(ch.Value.(string)))
		if !ok || owner != store.LogCatVoice {
			t.Fatalf("expected only voice category events, got %v (owner=%q)", ch.Value, owner)
		}
	}

	// 3. Query "" without category -> capped at 25
	router.HandleInteraction(ctx, client, autocompleteInteraction(discordgo.PermissionManageGuild, "settings", "log_format",
		&discordgo.ApplicationCommandInteractionDataOption{
			Name:    "event",
			Type:    discordgo.ApplicationCommandOptionString,
			Value:   "",
			Focused: true,
		},
	))
	if len(client.responses[2].Data.Choices) != 25 {
		t.Fatalf("expected empty query across all events to cap at 25, got %d", len(client.responses[2].Data.Choices))
	}

	// 4. Unauthorized member gets empty choices
	router.HandleInteraction(ctx, client, autocompleteInteraction(discordgo.PermissionSendMessages, "settings", "log_channel",
		&discordgo.ApplicationCommandInteractionDataOption{
			Name:    "event",
			Type:    discordgo.ApplicationCommandOptionString,
			Value:   "voice",
			Focused: true,
		},
	))
	if len(client.responses[3].Data.Choices) != 0 {
		t.Fatalf("expected empty choices for unauthorized member, got %d", len(client.responses[3].Data.Choices))
	}
}

func TestSettingsViewPerEventSummaryBoundedUTF8(t *testing.T) {
	router, guilds, logs, _, client := setupTestEnvWithLogs(t)
	ctx := context.Background()

	if err := logs.SetRoutingMode(ctx, "guild-1", store.RoutingModePerEvent); err != nil {
		t.Fatalf("SetRoutingMode: %v", err)
	}
	if err := logs.SetCategoryChannel(ctx, "guild-1", store.LogCatMessages, "ch-cat-msg"); err != nil {
		t.Fatalf("SetCategoryChannel: %v", err)
	}
	allEvents := store.AllEvents()
	for idx, ev := range allEvents {
		if idx >= 35 {
			break
		}
		if err := logs.SetEventChannel(ctx, "guild-1", ev, "ch-ev-"+string(ev)); err != nil {
			t.Fatalf("SetEventChannel(%s): %v", ev, err)
		}
	}

	// Normal guild settings + 35 per-event channels
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "view",
		Type: discordgo.ApplicationCommandOptionSubCommand,
	}))
	summary := client.responses[0].Data.Content
	if !strings.Contains(summary, "per_event") {
		t.Fatalf("expected /settings view to mention per_event, got:\n%s", summary)
	}
	if len(summary) > 2000 || !utf8.ValidString(summary) {
		t.Fatalf("expected summary <= 2000 bytes valid UTF-8, got len=%d valid=%v", len(summary), utf8.ValidString(summary))
	}

	// Oversized multi-byte UTF-8 guild settings + 35 per-event channels
	longText := strings.Repeat("Şğüİöç", 300)
	if err := guilds.Upsert(ctx, store.GuildSettings{
		GuildID:         "guild-1",
		ModlogChannelID: "ch-modlog",
		WelcomeMessage:  longText,
		EmbedFooter:     longText,
		WelcomeTitle:    longText,
	}); err != nil {
		t.Fatalf("guilds.Upsert: %v", err)
	}
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name: "view",
		Type: discordgo.ApplicationCommandOptionSubCommand,
	}))
	bounded := client.responses[1].Data.Content
	if len(bounded) > 2000 {
		t.Fatalf("expected bounded summary <= 2000 bytes, got %d", len(bounded))
	}
	if !utf8.ValidString(bounded) {
		t.Fatal("expected bounded summary to be valid UTF-8")
	}
}

func TestSettingsLogsPanelPerEventModeAndBounds(t *testing.T) {
	router, guilds, logs, _, client := setupTestEnvWithLogs(t)
	ctx := context.Background()

	if err := guilds.Upsert(ctx, store.GuildSettings{
		GuildID:         "guild-1",
		ModlogChannelID: "ch-legacy-modlog",
		EmbedFooter:     "Footer",
	}); err != nil {
		t.Fatalf("guilds.Upsert: %v", err)
	}

	// 1. Cycle routing mode: single -> per_category -> per_event -> single
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_log:mode:voice:voice_join"))
	s, _ := logs.Get(ctx, "guild-1")
	if s.RoutingMode != store.RoutingModePerCategory {
		t.Fatalf("expected per_category after 1st click, got %q", s.RoutingMode)
	}

	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_log:mode:voice:voice_join"))
	s, _ = logs.Get(ctx, "guild-1")
	if s.RoutingMode != store.RoutingModePerEvent {
		t.Fatalf("expected per_event after 2nd click, got %q", s.RoutingMode)
	}
	modeResp := client.responses[len(client.responses)-1]
	row4 := modeResp.Data.Components[3].(discordgo.ActionsRow)
	modeBtn := row4.Components[2].(discordgo.Button)
	if modeBtn.Label != "Routing: Per-Event" {
		t.Fatalf("expected button label 'Routing: Per-Event', got %q", modeBtn.Label)
	}

	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_log:mode:voice:voice_join"))
	s, _ = logs.Get(ctx, "guild-1")
	if s.RoutingMode != store.RoutingModeSingle {
		t.Fatalf("expected single after 3rd click, got %q", s.RoutingMode)
	}

	// 2. Switch back to per_event and test ch + clear_ch on voice_join
	_ = logs.SetRoutingMode(ctx, "guild-1", store.RoutingModePerEvent)
	_ = logs.SetCategoryChannel(ctx, "guild-1", store.LogCatVoice, "ch-voice-cat")

	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_log:ch:voice:voice_join", "ch-vj-panel"))
	s, _ = logs.Get(ctx, "guild-1")
	if s.Events[store.LogEventVoiceJoin].ChannelID != "ch-vj-panel" {
		t.Fatalf("expected voice_join channel ch-vj-panel, got %q", s.Events[store.LogEventVoiceJoin].ChannelID)
	}
	chResp := client.responses[len(client.responses)-1]
	destField := chResp.Data.Embeds[0].Fields[1]
	if !strings.Contains(destField.Value, "<#ch-vj-panel>") {
		t.Fatalf("expected destination field to mention <#ch-vj-panel>, got %q", destField.Value)
	}

	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_log:clear_ch:voice:voice_join"))
	s, _ = logs.Get(ctx, "guild-1")
	if s.Events[store.LogEventVoiceJoin].ChannelID != "" {
		t.Fatalf("expected voice_join channel cleared, got %q", s.Events[store.LogEventVoiceJoin].ChannelID)
	}
	clearResp := client.responses[len(client.responses)-1]
	destFieldAfterClear := clearResp.Data.Embeds[0].Fields[1]
	if !strings.Contains(destFieldAfterClear.Value, "<#ch-voice-cat>") || !strings.Contains(destFieldAfterClear.Value, "category fallback") {
		t.Fatalf("expected category fallback indicator after clearing event channel, got %q", destFieldAfterClear.Value)
	}

	// 3. Assign channels across all 12 categories and all events in per_category and per_event modes, verify Discord UI bounds
	for _, cat := range store.AllCategories() {
		_ = logs.SetCategoryEnabled(ctx, "guild-1", cat, true)
		_ = logs.SetCategoryChannel(ctx, "guild-1", cat, "123456789012345678")
	}
	for _, ev := range store.AllEvents() {
		_ = logs.SetEventChannel(ctx, "guild-1", ev, "987654321098765432")
	}

	assertPanelBounds := func(label string, resp *discordgo.InteractionResponse) {
		t.Helper()
		if len(resp.Data.Embeds) != 1 {
			t.Fatalf("%s: expected 1 embed", label)
		}
		e := resp.Data.Embeds[0]
		if len(e.Title) > 256 || len(e.Description) > 4096 {
			t.Fatalf("%s: embed title/desc exceeds bounds", label)
		}
		total := len(e.Title) + len(e.Description)
		if e.Footer != nil {
			if len(e.Footer.Text) > 2048 {
				t.Fatalf("%s: footer exceeds 2048", label)
			}
			total += len(e.Footer.Text)
		}
		for _, f := range e.Fields {
			if len(f.Name) > 256 || len(f.Value) > 1024 {
				t.Fatalf("%s: field %q exceeds bounds (name=%d, val=%d)", label, f.Name, len(f.Name), len(f.Value))
			}
			if !utf8.ValidString(f.Name) || !utf8.ValidString(f.Value) {
				t.Fatalf("%s: field %q invalid UTF-8", label, f.Name)
			}
			total += len(f.Name) + len(f.Value)
		}
		if total > 6000 {
			t.Fatalf("%s: total embed length %d > 6000", label, total)
		}

		for rIdx, comp := range resp.Data.Components {
			row := comp.(discordgo.ActionsRow)
			for _, c := range row.Components {
				switch item := c.(type) {
				case discordgo.SelectMenu:
					if len(item.CustomID) > 100 || len(item.Placeholder) > 100 {
						t.Fatalf("%s row %d: select menu bounds exceeded (cid=%d, ph=%d)", label, rIdx, len(item.CustomID), len(item.Placeholder))
					}
					if len(item.Options) > 25 {
						t.Fatalf("%s row %d: select menu options %d > 25", label, rIdx, len(item.Options))
					}
					for _, opt := range item.Options {
						if len(opt.Label) > 100 || len(opt.Value) > 100 || len(opt.Description) > 100 {
							t.Fatalf("%s row %d: option %q bounds exceeded (label=%d, val=%d, desc=%d)", label, rIdx, opt.Value, len(opt.Label), len(opt.Value), len(opt.Description))
						}
						if !utf8.ValidString(opt.Label) || !utf8.ValidString(opt.Description) {
							t.Fatalf("%s row %d: option %q invalid UTF-8", label, rIdx, opt.Value)
						}
					}
				case discordgo.Button:
					if len(item.CustomID) > 100 || len(item.Label) > 80 {
						t.Fatalf("%s row %d: button bounds exceeded (cid=%d, label=%d)", label, rIdx, len(item.CustomID), len(item.Label))
					}
				}
			}
		}
	}

	for _, mode := range []store.RoutingMode{store.RoutingModePerCategory, store.RoutingModePerEvent} {
		_ = logs.SetRoutingMode(ctx, "guild-1", mode)
		for _, cat := range store.AllCategories() {
			router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_log:cat", string(cat)))
			assertPanelBounds(string(mode)+"/"+string(cat), client.responses[len(client.responses)-1])
		}
	}
}

func TestSetupNilInteractionDataAndOptionGuards(t *testing.T) {
	_, _, _, svc, client := setupTestEnvWithLogs(t)
	ctx := context.Background()

	adminMember := &discordgo.Member{
		User:        &discordgo.User{ID: "admin-1"},
		Permissions: discordgo.PermissionManageGuild,
	}

	nilDataCmd := func(tType discordgo.InteractionType) *discordgo.InteractionCreate {
		return &discordgo.InteractionCreate{
			Interaction: &discordgo.Interaction{
				Type:    tType,
				GuildID: "guild-1",
				Member:  adminMember,
				Data:    nil,
			},
		}
	}

	nilSubOptCmd := func(tType discordgo.InteractionType, name string) *discordgo.InteractionCreate {
		return &discordgo.InteractionCreate{
			Interaction: &discordgo.Interaction{
				Type:    tType,
				GuildID: "guild-1",
				Member:  adminMember,
				Data: discordgo.ApplicationCommandInteractionData{
					Name:    name,
					Options: []*discordgo.ApplicationCommandInteractionDataOption{nil},
				},
			},
		}
	}

	// None of these synthetic malformed interactions may panic.
	svc.Setup(ctx, client, nilDataCmd(discordgo.InteractionApplicationCommand))
	svc.HandleSettings(ctx, client, nilDataCmd(discordgo.InteractionApplicationCommand))
	svc.HandleSettings(ctx, client, nilSubOptCmd(discordgo.InteractionApplicationCommand, "settings"))
	svc.HandleSettingsAutocomplete(ctx, client, nilDataCmd(discordgo.InteractionApplicationCommandAutocomplete))
	svc.HandleSettingsAutocomplete(ctx, client, nilSubOptCmd(discordgo.InteractionApplicationCommandAutocomplete, "settings"))
	svc.SendAnnouncementEmbed(ctx, client, nilDataCmd(discordgo.InteractionApplicationCommand))
	svc.HandleLogComponent(ctx, client, nilDataCmd(discordgo.InteractionMessageComponent))

	// Wrong Data concrete types also must not panic.
	svc.HandleSettings(ctx, client, &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			Type:    discordgo.InteractionApplicationCommand,
			GuildID: "guild-1",
			Member:  adminMember,
			Data:    discordgo.MessageComponentInteractionData{CustomID: "settings_log:cat"},
		},
	})
	svc.HandleLogComponent(ctx, client, &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			Type:    discordgo.InteractionMessageComponent,
			GuildID: "guild-1",
			Member:  adminMember,
			Data:    discordgo.ApplicationCommandInteractionData{Name: "settings"},
		},
	})
}

func TestSetupDefaultsBotNameToKekseWhenEmpty(t *testing.T) {
	db, err := store.Open(":memory:")
	if err != nil {
		t.Fatalf("store.Open: %v", err)
	}
	t.Cleanup(func() { _ = db.Close() })
	if err := store.Migrate(context.Background(), db); err != nil {
		t.Fatalf("store.Migrate: %v", err)
	}

	guilds := store.NewGuildRepo(db)
	router := bot.NewRouter(slog.New(slog.NewTextHandler(io.Discard, nil)))
	setup.Register(router, guilds, "")
	client := &fakeClient{botID: "bot-1"}

	router.HandleInteraction(context.Background(), client, cmdInteraction("setup",
		&discordgo.ApplicationCommandInteractionDataOption{Name: "welcome_channel", Type: discordgo.ApplicationCommandOptionChannel, Value: "ch-wel"},
	))

	if len(client.responses) != 1 || !strings.Contains(client.responses[0].Data.Content, "Kekse") {
		t.Fatalf("expected summary mentioning Kekse, got %+v", client.responses)
	}
}
