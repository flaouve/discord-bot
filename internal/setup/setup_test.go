package setup_test

import (
	"context"
	"errors"
	"io"
	"log/slog"
	"strings"
	"testing"
	"time"

	"alpha-bot/internal/bot"
	"alpha-bot/internal/setup"
	"alpha-bot/internal/store"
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

func (f *fakeClient) BotUserID() string           { return f.botID }
func (f *fakeClient) GuildName(string) string     { return "Test Server" }
func (f *fakeClient) InteractionRespond(_ *discordgo.Interaction, r *discordgo.InteractionResponse) error {
	f.responses = append(f.responses, r)
	return nil
}
func (f *fakeClient) ChannelMessageSendEmbed(ch string, embed *discordgo.MessageEmbed) (*discordgo.Message, error) {
	f.sentEmbeds = append(f.sentEmbeds, sentEmbed{channelID: ch, embed: embed})
	return &discordgo.Message{}, nil
}
func (f *fakeClient) ChannelMessageSendComplex(string, *discordgo.MessageSend) (*discordgo.Message, error) {
	return &discordgo.Message{}, nil
}
func (f *fakeClient) GuildBanCreateWithReason(string, string, string, int) error  { return nil }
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
	setup.Register(router, guilds, "Alpha")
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
	if len(client.responses) != 1 || !strings.Contains(client.responses[0].Data.Content, "Alpha") {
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
			{Name: "nickname", Type: discordgo.ApplicationCommandOptionString, Value: "Alpha TR"},
		},
	}))

	s, _ := guilds.Get(context.Background(), "guild-1")
	if s.BotNickname != "Alpha TR" {
		t.Fatalf("expected BotNickname 'Alpha TR', got %q", s.BotNickname)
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
			{Name: "nickname", Type: discordgo.ApplicationCommandOptionString, Value: "Alpha TR"},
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
