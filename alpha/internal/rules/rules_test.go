package rules_test

import (
	"context"
	"io"
	"log/slog"
	"strings"
	"testing"
	"time"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/rules"
	"kekse-bot/internal/store"
	"github.com/bwmarrin/discordgo"
)

type fakeClient struct {
	responses []*discordgo.InteractionResponse
}

func (f *fakeClient) BotUserID() string               { return "bot-1" }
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
func (f *fakeClient) ChannelMessageSendEmbed(string, *discordgo.MessageEmbed) (*discordgo.Message, error) {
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
func (f *fakeClient) GuildMemberNickname(string, string, string) error            { return nil }

func setupTestEnv(t *testing.T) (*bot.Router, *store.RuleRepo, *fakeClient) {
	t.Helper()
	db, err := store.Open(":memory:")
	if err != nil {
		t.Fatalf("store.Open: %v", err)
	}
	t.Cleanup(func() { _ = db.Close() })
	if err := store.Migrate(context.Background(), db); err != nil {
		t.Fatalf("store.Migrate: %v", err)
	}

	repo := store.NewRuleRepo(db)
	guilds := store.NewGuildRepo(db)
	router := bot.NewRouter(slog.New(slog.NewTextHandler(io.Discard, nil)))
	rules.Register(router, repo, guilds)
	return router, repo, &fakeClient{}
}

func rulesInteraction(perms int64, sub string, opts ...*discordgo.ApplicationCommandInteractionDataOption) *discordgo.InteractionCreate {
	return &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			Type:    discordgo.InteractionApplicationCommand,
			GuildID: "guild-1",
			Member: &discordgo.Member{
				User:        &discordgo.User{ID: "user-1"},
				Permissions: perms,
			},
			Data: discordgo.ApplicationCommandInteractionData{
				Name: "rules",
				Options: []*discordgo.ApplicationCommandInteractionDataOption{
					{
						Name:    sub,
						Type:    discordgo.ApplicationCommandOptionSubCommand,
						Options: opts,
					},
				},
			},
		},
	}
}

func TestRulesViewAllowedForEveryone(t *testing.T) {
	router, repo, client := setupTestEnv(t)
	_, _ = repo.Set(context.Background(), "guild-1", 2, "No spam")
	_, _ = repo.Set(context.Background(), "guild-1", 43, "test43")

	router.HandleInteraction(context.Background(), client, rulesInteraction(0, "view"))

	if len(client.responses) != 1 || len(client.responses[0].Data.Embeds) != 1 {
		t.Fatalf("expected 1 embed response, got %+v", client.responses)
	}
	resp := client.responses[0].Data
	if resp.Flags != discordgo.MessageFlagsEphemeral {
		t.Fatalf("expected ephemeral by default, got flags=%d", resp.Flags)
	}
	if resp.Embeds[0].Title != "Server Rules" || !strings.Contains(resp.Embeds[0].Description, "**43.** test43") {
		t.Fatalf("expected rules embed preserving #43, got %+v", resp.Embeds[0])
	}
}

func TestRulesViewSpecificNumberPublicAndMissing(t *testing.T) {
	router, repo, client := setupTestEnv(t)
	_, _ = repo.Set(context.Background(), "guild-1", 43, "test43")

	// Specific existing rule with public=true
	router.HandleInteraction(context.Background(), client, rulesInteraction(0, "view",
		&discordgo.ApplicationCommandInteractionDataOption{Name: "number", Type: discordgo.ApplicationCommandOptionInteger, Value: float64(43)},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "public", Type: discordgo.ApplicationCommandOptionBoolean, Value: true},
	))
	if len(client.responses) != 1 || len(client.responses[0].Data.Embeds) != 1 {
		t.Fatalf("expected 1 embed response, got %+v", client.responses)
	}
	pub := client.responses[0].Data
	if pub.Flags != 0 || pub.Embeds[0].Title != "Rule #43" || pub.Embeds[0].Description != "test43" {
		t.Fatalf("unexpected public rule embed: %+v", pub)
	}

	// Non-existent rule number
	router.HandleInteraction(context.Background(), client, rulesInteraction(0, "view",
		&discordgo.ApplicationCommandInteractionDataOption{Name: "number", Type: discordgo.ApplicationCommandOptionInteger, Value: float64(999)},
	))
	if len(client.responses) != 2 || !strings.Contains(client.responses[1].Data.Content, "Rule #999 does not exist.") {
		t.Fatalf("expected missing rule error, got %+v", client.responses[1])
	}
}

func TestRulesAddAndRemoveRequireManageGuildOrAdmin(t *testing.T) {
	router, repo, client := setupTestEnv(t)

	// Regular user rejected on add and remove
	router.HandleInteraction(context.Background(), client, rulesInteraction(0, "add",
		&discordgo.ApplicationCommandInteractionDataOption{Name: "text", Type: discordgo.ApplicationCommandOptionString, Value: "No spam"},
	))
	router.HandleInteraction(context.Background(), client, rulesInteraction(0, "remove",
		&discordgo.ApplicationCommandInteractionDataOption{Name: "number", Type: discordgo.ApplicationCommandOptionInteger, Value: float64(1)},
	))

	list, _ := repo.List(context.Background(), "guild-1")
	if len(list) != 0 {
		t.Fatalf("expected no rules added by regular user, got %+v", list)
	}
	if len(client.responses) != 2 || !strings.Contains(client.responses[0].Data.Content, "permission") {
		t.Fatalf("expected permission denial, got %+v", client.responses)
	}
}

func TestRulesAddAutoGapAndExplicitOverwrite(t *testing.T) {
	router, repo, client := setupTestEnv(t)
	ctx := context.Background()

	// Add rule 1 and rule 2 automatically
	router.HandleInteraction(ctx, client, rulesInteraction(discordgo.PermissionManageGuild, "add",
		&discordgo.ApplicationCommandInteractionDataOption{Name: "text", Type: discordgo.ApplicationCommandOptionString, Value: "No spam"},
	))
	router.HandleInteraction(ctx, client, rulesInteraction(discordgo.PermissionAdministrator, "add",
		&discordgo.ApplicationCommandInteractionDataOption{Name: "text", Type: discordgo.ApplicationCommandOptionString, Value: "Be respectful"},
	))
	// Remove rule 1 -> gap #1 stays empty
	router.HandleInteraction(ctx, client, rulesInteraction(discordgo.PermissionManageGuild, "remove",
		&discordgo.ApplicationCommandInteractionDataOption{Name: "number", Type: discordgo.ApplicationCommandOptionInteger, Value: float64(1)},
	))
	// Next auto add becomes #3
	router.HandleInteraction(ctx, client, rulesInteraction(discordgo.PermissionManageGuild, "add",
		&discordgo.ApplicationCommandInteractionDataOption{Name: "text", Type: discordgo.ApplicationCommandOptionString, Value: "No NSFW"},
	))
	// Explicit number=2 overwrites #2
	router.HandleInteraction(ctx, client, rulesInteraction(discordgo.PermissionManageGuild, "add",
		&discordgo.ApplicationCommandInteractionDataOption{Name: "text", Type: discordgo.ApplicationCommandOptionString, Value: "Be kind"},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "number", Type: discordgo.ApplicationCommandOptionInteger, Value: float64(2)},
	))

	list, err := repo.List(ctx, "guild-1")
	if err != nil {
		t.Fatalf("List: %v", err)
	}
	if len(list) != 2 || list[0].Number != 2 || list[0].Text != "Be kind" || list[1].Number != 3 || list[1].Text != "No NSFW" {
		t.Fatalf("unexpected rules: %+v", list)
	}
}

func setupTestEnvWithGuilds(t *testing.T) (*bot.Router, *store.RuleRepo, *store.GuildRepo, *fakeClient) {
	t.Helper()
	db, err := store.Open(":memory:")
	if err != nil {
		t.Fatalf("store.Open: %v", err)
	}
	t.Cleanup(func() { _ = db.Close() })
	if err := store.Migrate(context.Background(), db); err != nil {
		t.Fatalf("store.Migrate: %v", err)
	}

	repo := store.NewRuleRepo(db)
	guilds := store.NewGuildRepo(db)
	router := bot.NewRouter(slog.New(slog.NewTextHandler(io.Discard, nil)))
	rules.Register(router, repo, guilds)
	return router, repo, guilds, &fakeClient{}
}

func TestRulesViewEmptyReturnsThemedEmbed(t *testing.T) {
	router, _, guilds, client := setupTestEnvWithGuilds(t)
	ctx := context.Background()

	if err := guilds.Upsert(ctx, store.GuildSettings{
		GuildID:     "guild-1",
		EmbedColor:  "#123456",
		EmbedFooter: "Rules Footer",
		RulesTitle:  "House Rules",
	}); err != nil {
		t.Fatalf("guilds.Upsert: %v", err)
	}

	router.HandleInteraction(ctx, client, rulesInteraction(0, "view"))

	if len(client.responses) != 1 || len(client.responses[0].Data.Embeds) != 1 {
		t.Fatalf("expected 1 themed embed response when empty, got %+v", client.responses)
	}
	resp := client.responses[0].Data
	if resp.Flags != discordgo.MessageFlagsEphemeral {
		t.Fatalf("expected ephemeral flag, got %d", resp.Flags)
	}
	emb := resp.Embeds[0]
	if emb.Title != "House Rules" {
		t.Fatalf("expected custom rules title 'House Rules', got %q", emb.Title)
	}
	if emb.Color != 0x123456 || emb.Footer == nil || emb.Footer.Text != "Rules Footer" {
		t.Fatalf("expected guild theme applied, got color=%x footer=%+v", emb.Color, emb.Footer)
	}
	if !strings.Contains(emb.Description, "/rules add") {
		t.Fatalf("expected /rules add hint in description, got %q", emb.Description)
	}
}

func TestRulesViewIncludesRuleCountAndPreservesCustomFooter(t *testing.T) {
	router, repo, guilds, client := setupTestEnvWithGuilds(t)
	ctx := context.Background()

	_, _ = repo.Set(ctx, "guild-1", 1, "Be kind")
	_, _ = repo.Set(ctx, "guild-1", 2, "No spam")

	// Without custom footer: footer shows rule count.
	router.HandleInteraction(ctx, client, rulesInteraction(0, "view"))
	if len(client.responses) != 1 || len(client.responses[0].Data.Embeds) != 1 {
		t.Fatalf("expected 1 embed response, got %+v", client.responses)
	}
	emb1 := client.responses[0].Data.Embeds[0]
	if emb1.Footer == nil || !strings.Contains(emb1.Footer.Text, "2 rules") {
		t.Fatalf("expected footer with '2 rules', got %+v", emb1.Footer)
	}

	// With custom footer: both rule count and custom footer are preserved.
	if err := guilds.Upsert(ctx, store.GuildSettings{
		GuildID:     "guild-1",
		EmbedColor:  "#112233",
		EmbedFooter: "Custom Footer",
	}); err != nil {
		t.Fatalf("guilds.Upsert: %v", err)
	}
	router.HandleInteraction(ctx, client, rulesInteraction(0, "view"))
	emb2 := client.responses[1].Data.Embeds[0]
	if emb2.Footer == nil || !strings.Contains(emb2.Footer.Text, "2 rules") || !strings.Contains(emb2.Footer.Text, "Custom Footer") {
		t.Fatalf("expected footer preserving both '2 rules' and 'Custom Footer', got %+v", emb2.Footer)
	}
}
