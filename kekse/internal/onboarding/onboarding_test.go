package onboarding_test

import (
	"context"
	"errors"
	"io"
	"log/slog"
	"strings"
	"testing"
	"time"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/onboarding"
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

type recordedMessage struct {
	channelID string
	content   string
}

type recordedComplex struct {
	channelID string
	data      *discordgo.MessageSend
}

type recordedRoleOp struct {
	guildID string
	userID  string
	roleID  string
}

type fakeClient struct {
	botUserID   string
	guildNames  map[string]string
	memberRoles map[string]bool

	addRoleErr    error
	removeRoleErr error
	hasRoleErr    error
	sendComplexErr error

	responses []recordedResponse
	messages  []recordedMessage
	embeds    []recordedEmbed
	complexes []recordedComplex
	added     []recordedRoleOp
	removed   []recordedRoleOp
}

func (f *fakeClient) BotUserID() string {
	return f.botUserID
}

func (f *fakeClient) GuildName(guildID string) string {
	if f.guildNames == nil {
		return ""
	}
	return f.guildNames[guildID]
}

func (f *fakeClient) ChannelName(string) string {
	return ""
}

func (f *fakeClient) RoleName(string, string) string {
	return ""
}

func (f *fakeClient) InteractionRespond(i *discordgo.Interaction, resp *discordgo.InteractionResponse) error {
	f.responses = append(f.responses, recordedResponse{interaction: i, resp: resp})
	return nil
}

func (f *fakeClient) ChannelMessageSend(channelID, content string) (*discordgo.Message, error) {
	f.messages = append(f.messages, recordedMessage{channelID: channelID, content: content})
	return &discordgo.Message{}, nil
}

func (f *fakeClient) ChannelMessageSendEmbed(channelID string, embed *discordgo.MessageEmbed) (*discordgo.Message, error) {
	f.embeds = append(f.embeds, recordedEmbed{channelID: channelID, embed: embed})
	return &discordgo.Message{}, nil
}

func (f *fakeClient) ChannelMessageSendComplex(channelID string, data *discordgo.MessageSend) (*discordgo.Message, error) {
	if f.sendComplexErr != nil {
		return nil, f.sendComplexErr
	}
	f.complexes = append(f.complexes, recordedComplex{channelID: channelID, data: data})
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

func (f *fakeClient) GuildMemberRoleAdd(guildID, userID, roleID string) error {
	if f.addRoleErr != nil {
		return f.addRoleErr
	}
	f.added = append(f.added, recordedRoleOp{guildID: guildID, userID: userID, roleID: roleID})
	if f.memberRoles == nil {
		f.memberRoles = make(map[string]bool)
	}
	f.memberRoles[guildID+":"+userID+":"+roleID] = true
	return nil
}

func (f *fakeClient) GuildMemberRoleRemove(guildID, userID, roleID string) error {
	if f.removeRoleErr != nil {
		return f.removeRoleErr
	}
	f.removed = append(f.removed, recordedRoleOp{guildID: guildID, userID: userID, roleID: roleID})
	if f.memberRoles != nil {
		delete(f.memberRoles, guildID+":"+userID+":"+roleID)
	}
	return nil
}

func (f *fakeClient) MemberHasRole(guildID, userID, roleID string) (bool, error) {
	if f.hasRoleErr != nil {
		return false, f.hasRoleErr
	}
	if f.memberRoles == nil {
		return false, nil
	}
	return f.memberRoles[guildID+":"+userID+":"+roleID], nil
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
func (f *fakeClient) MemberHighestRolePosition(_ string, userID string) (int, bool, error) {
	if userID == "bot-1" {
		return 100, true, nil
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
	onboarding.Register(router, guilds)

	client := &fakeClient{
		botUserID:  "bot-1",
		guildNames: map[string]string{"guild-1": "Kekse Server"},
	}
	return router, guilds, client
}

func TestMemberAddSendsWelcomeAndAssignsAutorole(t *testing.T) {
	router, guilds, client := setupTestEnv(t)
	ctx := context.Background()

	err := guilds.Upsert(ctx, store.GuildSettings{
		GuildID:          "guild-1",
		WelcomeChannelID: "welcome-ch",
		WelcomeMessage:   "Welcome {user} to {server}!",
		AutoroleID:       "role-member",
	})
	if err != nil {
		t.Fatalf("guilds.Upsert: %v", err)
	}

	router.HandleMemberAdd(ctx, client, &discordgo.GuildMemberAdd{
		Member: &discordgo.Member{
			GuildID: "guild-1",
			User:    &discordgo.User{ID: "user-42", Username: "alice"},
		},
	})

	if len(client.embeds) != 1 {
		t.Fatalf("expected 1 welcome embed, got %d", len(client.embeds))
	}
	embed := client.embeds[0]
	if embed.channelID != "welcome-ch" {
		t.Fatalf("expected welcome channel welcome-ch, got %q", embed.channelID)
	}
	if !strings.Contains(embed.embed.Description, "<@user-42>") {
		t.Fatalf("expected embed description %q to contain <@user-42>", embed.embed.Description)
	}
	if !strings.Contains(embed.embed.Description, "Kekse Server") {
		t.Fatalf("expected embed description %q to contain guild name Kekse Server", embed.embed.Description)
	}

	if len(client.added) != 1 {
		t.Fatalf("expected 1 autorole call, got %d", len(client.added))
	}
	if client.added[0] != (recordedRoleOp{guildID: "guild-1", userID: "user-42", roleID: "role-member"}) {
		t.Fatalf("unexpected autorole op: %+v", client.added[0])
	}
}

func TestMemberAddUnconfiguredIsNoopAndFallsBackToGuildID(t *testing.T) {
	router, guilds, client := setupTestEnv(t)
	ctx := context.Background()

	// Unconfigured guild must be a safe no-op.
	router.HandleMemberAdd(ctx, client, &discordgo.GuildMemberAdd{
		Member: &discordgo.Member{
			GuildID: "unconfigured-guild",
			User:    &discordgo.User{ID: "user-1"},
		},
	})

	if len(client.embeds) != 0 || len(client.added) != 0 {
		t.Fatalf("expected no-op for unconfigured guild, got embeds=%d added=%d", len(client.embeds), len(client.added))
	}

	// Configured welcome with unavailable guild name falls back to guildID.
	err := guilds.Upsert(ctx, store.GuildSettings{
		GuildID:          "guild-no-name",
		WelcomeChannelID: "welcome-ch",
		WelcomeMessage:   "Hello {user} at {server}",
	})
	if err != nil {
		t.Fatalf("guilds.Upsert: %v", err)
	}

	router.HandleMemberAdd(ctx, client, &discordgo.GuildMemberAdd{
		Member: &discordgo.Member{
			GuildID: "guild-no-name",
			User:    &discordgo.User{ID: "user-2"},
		},
	})

	if len(client.embeds) != 1 {
		t.Fatalf("expected 1 welcome embed, got %d", len(client.embeds))
	}
	if !strings.Contains(client.embeds[0].embed.Description, "guild-no-name") {
		t.Fatalf("expected fallback to guild ID in description %q", client.embeds[0].embed.Description)
	}
	if len(client.added) != 0 {
		t.Fatalf("expected no autorole when unconfigured, got %d", len(client.added))
	}
}

func TestRoleToggleAddsAndRemovesRole(t *testing.T) {
	router, _, client := setupTestEnv(t)
	ctx := context.Background()

	interaction := &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			Type:    discordgo.InteractionMessageComponent,
			GuildID: "guild-1",
			Member: &discordgo.Member{
				User: &discordgo.User{ID: "user-99"},
			},
			Data: discordgo.MessageComponentInteractionData{
				CustomID:      "role_toggle:1001",
				ComponentType: discordgo.ButtonComponent,
			},
		},
	}

	// First click: member lacks role -> add role.
	router.HandleInteraction(ctx, client, interaction)

	if len(client.added) != 1 || client.added[0].roleID != "1001" || client.added[0].userID != "user-99" {
		t.Fatalf("expected GuildMemberRoleAdd for 1001, got %+v", client.added)
	}
	if len(client.responses) != 1 || client.responses[0].resp.Data.Flags != discordgo.MessageFlagsEphemeral {
		t.Fatalf("expected 1 ephemeral response after add, got %+v", client.responses)
	}

	// Second click: member has role -> remove role.
	router.HandleInteraction(ctx, client, interaction)

	if len(client.removed) != 1 || client.removed[0].roleID != "1001" || client.removed[0].userID != "user-99" {
		t.Fatalf("expected GuildMemberRoleRemove for 1001, got %+v", client.removed)
	}
	if len(client.responses) != 2 || client.responses[1].resp.Data.Flags != discordgo.MessageFlagsEphemeral {
		t.Fatalf("expected 2nd ephemeral response after remove, got %+v", client.responses)
	}
}

func TestRoleToggleHandlesDiscordErrorGracefully(t *testing.T) {
	router, _, client := setupTestEnv(t)
	ctx := context.Background()
	client.addRoleErr = errors.New("missing permissions")

	interaction := &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			Type:    discordgo.InteractionMessageComponent,
			GuildID: "guild-1",
			Member: &discordgo.Member{
				User: &discordgo.User{ID: "user-99"},
			},
			Data: discordgo.MessageComponentInteractionData{
				CustomID:      "role_toggle:1001",
				ComponentType: discordgo.ButtonComponent,
			},
		},
	}

	router.HandleInteraction(ctx, client, interaction)

	if len(client.responses) != 1 {
		t.Fatalf("expected 1 ephemeral error response, got %d", len(client.responses))
	}
	resp := client.responses[0].resp
	if resp.Data.Flags != discordgo.MessageFlagsEphemeral {
		t.Fatalf("expected ephemeral flag, got %v", resp.Data.Flags)
	}
	if !strings.Contains(strings.ToLower(resp.Data.Content), "failed") && !strings.Contains(strings.ToLower(resp.Data.Content), "error") {
		t.Fatalf("expected error message in response, got %q", resp.Data.Content)
	}
}

func TestWelcomeAndAutoroleServicePreserveExistingSettingsAndNotRegisteredAsCommands(t *testing.T) {
	router, guilds, _ := setupTestEnv(t)
	ctx := context.Background()

	seen := make(map[string]bool)
	for _, cmd := range router.Commands() {
		seen[cmd.Name] = true
	}
	if seen["welcome"] || seen["autorole"] {
		t.Fatalf("expected /welcome and /autorole NOT to be registered, got %+v", seen)
	}
	if !seen["rolemenu"] {
		t.Fatalf("expected /rolemenu to be registered, got %+v", seen)
	}

	if err := guilds.Upsert(ctx, store.GuildSettings{
		GuildID:         "guild-1",
		ModlogChannelID: "modlog-ch",
	}); err != nil {
		t.Fatalf("guilds.Upsert: %v", err)
	}

	svc := onboarding.NewService(guilds, slog.New(slog.NewTextHandler(io.Discard, nil)))
	if _, err := svc.SetWelcome(ctx, "guild-1", "welcome-ch", "Hi {user}!"); err != nil {
		t.Fatalf("svc.SetWelcome: %v", err)
	}
	if _, err := svc.SetAutorole(ctx, "guild-1", "role-auto"); err != nil {
		t.Fatalf("svc.SetAutorole: %v", err)
	}

	got, err := guilds.Get(ctx, "guild-1")
	if err != nil {
		t.Fatalf("guilds.Get: %v", err)
	}
	if got.ModlogChannelID != "modlog-ch" || got.WelcomeChannelID != "welcome-ch" || got.WelcomeMessage != "Hi {user}!" || got.AutoroleID != "role-auto" {
		t.Fatalf("unexpected guild settings: %+v", got)
	}
}

func TestRoleMenuCommandSplitsRowsAndParsesMentions(t *testing.T) {
	router, _, client := setupTestEnv(t)
	ctx := context.Background()

	router.HandleInteraction(ctx, client, &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			Type:      discordgo.InteractionApplicationCommand,
			GuildID:   "guild-1",
			ChannelID: "roles-ch",
			Member: &discordgo.Member{
				Permissions: discordgo.PermissionManageRoles,
				User:        &discordgo.User{ID: "admin-1"},
			},
			Data: discordgo.ApplicationCommandInteractionData{
				Name: "rolemenu",
				Options: []*discordgo.ApplicationCommandInteractionDataOption{
					{Name: "title", Type: discordgo.ApplicationCommandOptionString, Value: "Pick Roles"},
					{Name: "roles", Type: discordgo.ApplicationCommandOptionString, Value: "<@&1001>, 1002, 1003, 1004, 1005, <@&1006>, 1002"},
				},
			},
		},
	})

	if len(client.complexes) != 1 {
		t.Fatalf("expected 1 role menu message, got %d", len(client.complexes))
	}
	sent := client.complexes[0]
	if sent.channelID != "roles-ch" {
		t.Fatalf("expected channel roles-ch, got %q", sent.channelID)
	}
	if len(sent.data.Components) != 2 {
		t.Fatalf("expected 2 action rows for 6 unique roles, got %d", len(sent.data.Components))
	}
	row1 := sent.data.Components[0].(discordgo.ActionsRow)
	row2 := sent.data.Components[1].(discordgo.ActionsRow)
	if len(row1.Components) != 5 || len(row2.Components) != 1 {
		t.Fatalf("unexpected row button counts: %d, %d", len(row1.Components), len(row2.Components))
	}
	btn6 := row2.Components[0].(discordgo.Button)
	if btn6.CustomID != "role_toggle:1006" {
		t.Fatalf("expected custom_id role_toggle:1006, got %q", btn6.CustomID)
	}
}

func TestRoleMenuAppliesGuildThemeAndListsRoleMentions(t *testing.T) {
	router, guilds, client := setupTestEnv(t)
	ctx := context.Background()

	if err := guilds.Upsert(ctx, store.GuildSettings{
		GuildID:     "guild-1",
		EmbedColor:  "#ABCDEF",
		EmbedFooter: "Role Footer",
	}); err != nil {
		t.Fatalf("guilds.Upsert: %v", err)
	}

	router.HandleInteraction(ctx, client, &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			Type:      discordgo.InteractionApplicationCommand,
			GuildID:   "guild-1",
			ChannelID: "roles-ch",
			Member: &discordgo.Member{
				Permissions: discordgo.PermissionManageRoles,
				User:        &discordgo.User{ID: "admin-1"},
			},
			Data: discordgo.ApplicationCommandInteractionData{
				Name: "rolemenu",
				Options: []*discordgo.ApplicationCommandInteractionDataOption{
					{Name: "title", Type: discordgo.ApplicationCommandOptionString, Value: "Pick Your Roles"},
					{Name: "roles", Type: discordgo.ApplicationCommandOptionString, Value: "<@&1001>, 1002"},
				},
			},
		},
	})

	if len(client.complexes) != 1 || len(client.complexes[0].data.Embeds) != 1 {
		t.Fatalf("expected 1 role menu embed, got %+v", client.complexes)
	}
	emb := client.complexes[0].data.Embeds[0]
	if emb.Color != 0xABCDEF {
		t.Fatalf("expected guild theme color 0xABCDEF, got 0x%X", emb.Color)
	}
	if emb.Footer == nil || emb.Footer.Text != "Role Footer" {
		t.Fatalf("expected guild theme footer 'Role Footer', got %+v", emb.Footer)
	}
	if !strings.Contains(emb.Description, "<@&1001>") || !strings.Contains(emb.Description, "<@&1002>") {
		t.Fatalf("expected role mentions <@&1001> and <@&1002> in description, got %q", emb.Description)
	}
}

func TestRoleMenuAndToggleRejectUnsafeRolesAndForgedButtons(t *testing.T) {
	router, _, client := setupTestEnv(t)
	ctx := context.Background()

	// @everyone role (same as guildID) or invalid snowflake must be rejected.
	router.HandleInteraction(ctx, client, &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			Type:      discordgo.InteractionApplicationCommand,
			GuildID:   "guild-1",
			ChannelID: "roles-ch",
			Member: &discordgo.Member{
				Permissions: discordgo.PermissionManageRoles,
				User:        &discordgo.User{ID: "admin-1"},
			},
			Data: discordgo.ApplicationCommandInteractionData{
				Name: "rolemenu",
				Options: []*discordgo.ApplicationCommandInteractionDataOption{
					{Name: "roles", Type: discordgo.ApplicationCommandOptionString, Value: "not-a-snowflake"},
				},
			},
		},
	})
	if len(client.complexes) != 0 {
		t.Fatalf("expected invalid role ID to be rejected, got %d messages", len(client.complexes))
	}

	// Forged role_toggle button not present on message must be rejected.
	router.HandleInteraction(ctx, client, &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			Type:    discordgo.InteractionMessageComponent,
			GuildID: "guild-1",
			Member:  &discordgo.Member{User: &discordgo.User{ID: "user-99"}},
			Message: &discordgo.Message{
				Components: []discordgo.MessageComponent{
					discordgo.ActionsRow{Components: []discordgo.MessageComponent{
						discordgo.Button{CustomID: "role_toggle:1001"},
					}},
				},
			},
			Data: discordgo.MessageComponentInteractionData{
				CustomID:      "role_toggle:9999",
				ComponentType: discordgo.ButtonComponent,
			},
		},
	})
	if len(client.added) != 0 {
		t.Fatalf("expected forged button custom_id not to assign role, got %+v", client.added)
	}
}
