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

func rulesComponentInteraction(perms int64, customID string, values ...string) *discordgo.InteractionCreate {
	return &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			Type:    discordgo.InteractionMessageComponent,
			GuildID: "guild-1",
			Member: &discordgo.Member{
				User:        &discordgo.User{ID: "user-1"},
				Permissions: perms,
			},
			Data: discordgo.MessageComponentInteractionData{
				CustomID: customID,
				Values:   values,
			},
		},
	}
}

func rulesModalInteraction(perms int64, customID string, fields map[string]string) *discordgo.InteractionCreate {
	rows := make([]discordgo.MessageComponent, 0, len(fields))
	for k, v := range fields {
		rows = append(rows, discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.TextInput{
					CustomID: k,
					Value:    v,
				},
			},
		})
	}
	return &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			Type:    discordgo.InteractionModalSubmit,
			GuildID: "guild-1",
			Member: &discordgo.Member{
				User:        &discordgo.User{ID: "user-1"},
				Permissions: perms,
			},
			Data: discordgo.ModalSubmitInteractionData{
				CustomID:   customID,
				Components: rows,
			},
		},
	}
}

func rulesManageInteraction(perms int64) *discordgo.InteractionCreate {
	return &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			Type:    discordgo.InteractionApplicationCommand,
			GuildID: "guild-1",
			Member: &discordgo.Member{
				User:        &discordgo.User{ID: "user-1"},
				Permissions: perms,
			},
			Data: discordgo.ApplicationCommandInteractionData{
				Name: "rules-manage",
			},
		},
	}
}

func TestRulesAndRulesManagePermissions(t *testing.T) {
	router, _, _ := setupTestEnv(t)
	var rulesCmd, manageCmd *discordgo.ApplicationCommand
	for _, cmd := range router.Commands() {
		switch cmd.Name {
		case "rules":
			rulesCmd = cmd
		case "rules-manage":
			manageCmd = cmd
		}
	}
	if rulesCmd == nil {
		t.Fatal("expected /rules command to be registered")
	}
	if rulesCmd.DefaultMemberPermissions != nil {
		t.Fatalf("expected /rules DefaultMemberPermissions to be nil, got %v", *rulesCmd.DefaultMemberPermissions)
	}
	if len(rulesCmd.Options) != 1 || rulesCmd.Options[0].Name != "view" {
		t.Fatalf("expected /rules subcommands [view], got %+v", rulesCmd.Options)
	}
	if manageCmd == nil {
		t.Fatal("expected /rules-manage command to be registered")
	}
	if manageCmd.DefaultMemberPermissions == nil || *manageCmd.DefaultMemberPermissions != discordgo.PermissionManageGuild {
		t.Fatalf("expected /rules-manage DefaultMemberPermissions=PermissionManageGuild, got %v", manageCmd.DefaultMemberPermissions)
	}
}

func TestRulesManageRequiresManageGuildOrAdmin(t *testing.T) {
	router, repo, client := setupTestEnv(t)
	ctx := context.Background()

	// Regular user rejected on /rules-manage, component, and modal
	router.HandleInteraction(ctx, client, rulesManageInteraction(0))
	router.HandleInteraction(ctx, client, rulesComponentInteraction(0, "rules_ui:add_modal"))
	router.HandleInteraction(ctx, client, rulesModalInteraction(0, "rules_modal:add", map[string]string{"text": "No spam"}))

	list, _ := repo.List(ctx, "guild-1")
	if len(list) != 0 {
		t.Fatalf("expected no rules added by regular user, got %+v", list)
	}
	if len(client.responses) != 3 {
		t.Fatalf("expected 3 responses, got %d", len(client.responses))
	}
	for idx, r := range client.responses {
		if !strings.Contains(strings.ToLower(r.Data.Content), "permission") {
			t.Fatalf("response %d expected permission denial, got %+v", idx, r.Data)
		}
	}
}

func TestRulesManageInteractiveAddEditAndRemove(t *testing.T) {
	router, repo, guilds, client := setupTestEnvWithGuilds(t)
	ctx := context.Background()

	if err := guilds.Upsert(ctx, store.GuildSettings{
		GuildID:     "guild-1",
		EmbedColor:  "#224466",
		EmbedFooter: "Manage Footer",
		RulesTitle:  "Server Guidelines",
	}); err != nil {
		t.Fatalf("guilds.Upsert: %v", err)
	}

	// 1. Open /rules-manage
	router.HandleInteraction(ctx, client, rulesManageInteraction(discordgo.PermissionManageGuild))
	if len(client.responses) != 1 || len(client.responses[0].Data.Embeds) != 1 {
		t.Fatalf("expected 1 embed response from /rules manage, got %+v", client.responses)
	}
	resp0 := client.responses[0].Data
	if resp0.Flags != discordgo.MessageFlagsEphemeral || resp0.Embeds[0].Color != 0x224466 {
		t.Fatalf("expected ephemeral themed manage embed, got %+v", resp0)
	}
	if len(resp0.Components) == 0 {
		t.Fatalf("expected action components in /rules manage")
	}

	// 2. Click Add / Edit Rule -> opens modal
	router.HandleInteraction(ctx, client, rulesComponentInteraction(discordgo.PermissionManageGuild, "rules_ui:add_modal"))
	if len(client.responses) != 2 || client.responses[1].Type != discordgo.InteractionResponseModal {
		t.Fatalf("expected modal response for rules_ui:add_modal, got %+v", client.responses[1])
	}
	if client.responses[1].Data.CustomID != "rules_modal:add" {
		t.Fatalf("expected modal CustomID 'rules_modal:add', got %q", client.responses[1].Data.CustomID)
	}

	// 3. Submit modal: auto-add #1 and #2, then remove #1 via select, then auto-add #3, then overwrite #2
	router.HandleInteraction(ctx, client, rulesModalInteraction(discordgo.PermissionManageGuild, "rules_modal:add", map[string]string{
		"text": "No spam",
	}))
	router.HandleInteraction(ctx, client, rulesModalInteraction(discordgo.PermissionAdministrator, "rules_modal:add", map[string]string{
		"text": "Be respectful",
	}))
	router.HandleInteraction(ctx, client, rulesComponentInteraction(discordgo.PermissionManageGuild, "rules_ui:remove_select", "1"))
	router.HandleInteraction(ctx, client, rulesModalInteraction(discordgo.PermissionManageGuild, "rules_modal:add", map[string]string{
		"text": "No NSFW",
	}))
	router.HandleInteraction(ctx, client, rulesModalInteraction(discordgo.PermissionManageGuild, "rules_modal:add", map[string]string{
		"number": "2",
		"text":   "Be kind",
	}))

	list, err := repo.List(ctx, "guild-1")
	if err != nil {
		t.Fatalf("List: %v", err)
	}
	if len(list) != 2 || list[0].Number != 2 || list[0].Text != "Be kind" || list[1].Number != 3 || list[1].Text != "No NSFW" {
		t.Fatalf("unexpected rules after interactive flow: %+v", list)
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
	if !strings.Contains(emb.Description, "/rules-manage") {
		t.Fatalf("expected /rules-manage hint in description, got %q", emb.Description)
	}
}

func TestRulesViewIncludesRuleCountAndPreservesCustomFooter(t *testing.T) {
	router, repo, guilds, client := setupTestEnvWithGuilds(t)
	ctx := context.Background()

	if _, err := repo.Set(ctx, "guild-1", 1, "Be kind"); err != nil {
		t.Fatalf("repo.Set 1: %v", err)
	}
	// Singular rule count ("1 rule")
	router.HandleInteraction(ctx, client, rulesInteraction(0, "view"))
	if len(client.responses) != 1 || client.responses[0].Data.Embeds[0].Footer == nil || client.responses[0].Data.Embeds[0].Footer.Text != "1 rule" {
		t.Fatalf("expected singular '1 rule' footer, got %+v", client.responses)
	}

	if _, err := repo.Set(ctx, "guild-1", 2, "No spam"); err != nil {
		t.Fatalf("repo.Set 2: %v", err)
	}

	// Without custom footer: footer shows rule count.
	router.HandleInteraction(ctx, client, rulesInteraction(0, "view"))
	if len(client.responses) != 2 || len(client.responses[1].Data.Embeds) != 1 {
		t.Fatalf("expected 1 embed response, got %+v", client.responses)
	}
	emb1 := client.responses[1].Data.Embeds[0]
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
	emb2 := client.responses[2].Data.Embeds[0]
	if emb2.Footer == nil || !strings.Contains(emb2.Footer.Text, "2 rules") || !strings.Contains(emb2.Footer.Text, "Custom Footer") {
		t.Fatalf("expected footer preserving both '2 rules' and 'Custom Footer', got %+v", emb2.Footer)
	}
}
