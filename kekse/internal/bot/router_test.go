package bot_test

import (
	"context"
	"io"
	"log/slog"
	"strings"
	"testing"
	"time"

	"github.com/bwmarrin/discordgo"
	"kekse-bot/internal/bot"
)

type recordedResponse struct {
	interaction *discordgo.Interaction
	resp        *discordgo.InteractionResponse
}

type recordedMessage struct {
	channelID string
	content   string
}

type recordedUnban struct {
	guildID string
	userID  string
}

type fakeClient struct {
	botUserID    string
	channelNames map[string]string
	roleNames    map[string]string
	responses    []recordedResponse
	messages     []recordedMessage
	unbans       []recordedUnban
}

func (f *fakeClient) BotUserID() string {
	return f.botUserID
}

func (f *fakeClient) GuildName(string) string {
	return ""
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

func (f *fakeClient) InteractionRespond(i *discordgo.Interaction, resp *discordgo.InteractionResponse) error {
	f.responses = append(f.responses, recordedResponse{interaction: i, resp: resp})
	return nil
}

func (f *fakeClient) ChannelMessageSend(channelID, content string) (*discordgo.Message, error) {
	f.messages = append(f.messages, recordedMessage{channelID: channelID, content: content})
	return &discordgo.Message{}, nil
}

func (f *fakeClient) ChannelMessageSendEmbed(string, *discordgo.MessageEmbed) (*discordgo.Message, error) {
	return &discordgo.Message{}, nil
}

func (f *fakeClient) ChannelMessageSendComplex(string, *discordgo.MessageSend) (*discordgo.Message, error) {
	return &discordgo.Message{}, nil
}

func (f *fakeClient) GuildBanCreateWithReason(string, string, string, int) error {
	return nil
}

func (f *fakeClient) GuildBanDelete(guildID, userID string) error {
	f.unbans = append(f.unbans, recordedUnban{guildID: guildID, userID: userID})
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

func newTestLogger() *slog.Logger {
	return slog.New(slog.NewTextHandler(io.Discard, nil))
}

func newCommandInteraction(name string, perms int64) *discordgo.InteractionCreate {
	return &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			ID:      "int-1",
			Type:    discordgo.InteractionApplicationCommand,
			GuildID: "guild-1",
			Member: &discordgo.Member{
				Permissions: perms,
				User:        &discordgo.User{ID: "user-1"},
			},
			Data: discordgo.ApplicationCommandInteractionData{
				ID:   "cmd-1",
				Name: name,
			},
		},
	}
}

func TestRouterDispatchesCommandAndChecksPermissions(t *testing.T) {
	router := bot.NewRouter(newTestLogger())
	client := &fakeClient{botUserID: "bot-1"}

	called := 0
	router.RegisterCommand(
		&discordgo.ApplicationCommand{Name: "ban", Description: "Ban a user"},
		discordgo.PermissionBanMembers,
		func(ctx context.Context, c bot.DiscordClient, i *discordgo.InteractionCreate) {
			called++
		},
	)

	// Member without permission should be rejected ephemerally and handler not called.
	router.HandleInteraction(context.Background(), client, newCommandInteraction("ban", discordgo.PermissionSendMessages))

	if called != 0 {
		t.Fatalf("expected handler not to be called, got %d calls", called)
	}
	if len(client.responses) != 1 {
		t.Fatalf("expected 1 ephemeral response, got %d", len(client.responses))
	}
	resp := client.responses[0].resp
	if resp.Type != discordgo.InteractionResponseChannelMessageWithSource {
		t.Fatalf("expected InteractionResponseChannelMessageWithSource, got %v", resp.Type)
	}
	if resp.Data == nil || resp.Data.Flags != discordgo.MessageFlagsEphemeral {
		t.Fatalf("expected ephemeral message flag, got %+v", resp.Data)
	}
	if resp.Data.Content != "You do not have permission to use this command." {
		t.Fatalf("unexpected denial content: %q", resp.Data.Content)
	}

	// Member with exact required permission should invoke the handler.
	router.HandleInteraction(context.Background(), client, newCommandInteraction("ban", discordgo.PermissionBanMembers))
	if called != 1 {
		t.Fatalf("expected handler to be called once, got %d", called)
	}

	// Administrator should also satisfy the permission check.
	router.HandleInteraction(context.Background(), client, newCommandInteraction("ban", discordgo.PermissionAdministrator))
	if called != 2 {
		t.Fatalf("expected administrator to invoke handler (2 calls), got %d", called)
	}
}

func TestRouterDispatchesComponentByPrefix(t *testing.T) {
	router := bot.NewRouter(newTestLogger())
	client := &fakeClient{botUserID: "bot-1"}

	var gotCustomID string
	router.RegisterComponent("role_toggle:", func(ctx context.Context, c bot.DiscordClient, i *discordgo.InteractionCreate) {
		gotCustomID = i.MessageComponentData().CustomID
	})

	interaction := &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			ID:      "int-2",
			Type:    discordgo.InteractionMessageComponent,
			GuildID: "guild-1",
			Member: &discordgo.Member{
				User: &discordgo.User{ID: "user-2"},
			},
			Data: discordgo.MessageComponentInteractionData{
				CustomID: "role_toggle:123",
			},
		},
	}

	router.HandleInteraction(context.Background(), client, interaction)

	if gotCustomID != "role_toggle:123" {
		t.Fatalf("expected component handler to receive custom_id %q, got %q", "role_toggle:123", gotCustomID)
	}
}

func TestRouterCommandsAndMemberAdd(t *testing.T) {
	router := bot.NewRouter(nil)
	client := &fakeClient{botUserID: "bot-1"}

	cmd1 := &discordgo.ApplicationCommand{Name: "ban", Description: "Ban"}
	cmd2 := &discordgo.ApplicationCommand{Name: "kick", Description: "Kick"}
	router.RegisterCommand(cmd1, discordgo.PermissionBanMembers, func(context.Context, bot.DiscordClient, *discordgo.InteractionCreate) {})
	router.RegisterCommand(cmd2, discordgo.PermissionKickMembers, func(context.Context, bot.DiscordClient, *discordgo.InteractionCreate) {})

	cmds := router.Commands()
	if len(cmds) != 2 || cmds[0].Name != "ban" || cmds[1].Name != "kick" {
		t.Fatalf("unexpected commands list: %+v", cmds)
	}

	joinedUserID := ""
	router.RegisterMemberAdd(func(ctx context.Context, c bot.DiscordClient, m *discordgo.GuildMemberAdd) {
		joinedUserID = m.User.ID
	})

	router.HandleMemberAdd(context.Background(), client, &discordgo.GuildMemberAdd{
		Member: &discordgo.Member{
			GuildID: "guild-1",
			User:    &discordgo.User{ID: "new-user"},
		},
	})

	if joinedUserID != "new-user" {
		t.Fatalf("expected member add handler to receive user %q, got %q", "new-user", joinedUserID)
	}

	// Nil events and unknown commands/components should not panic.
	router.HandleInteraction(context.Background(), client, nil)
	router.HandleMemberAdd(context.Background(), client, nil)
	router.HandleInteraction(context.Background(), client, newCommandInteraction("does_not_exist", 0))
}

func TestHasPermission(t *testing.T) {
	if bot.HasPermission(nil, discordgo.PermissionBanMembers) {
		t.Fatal("expected nil member to return false")
	}
	if bot.HasPermission(&discordgo.Member{Permissions: discordgo.PermissionKickMembers}, discordgo.PermissionBanMembers) {
		t.Fatal("expected member without required perm to return false")
	}
	if !bot.HasPermission(&discordgo.Member{Permissions: discordgo.PermissionBanMembers}, discordgo.PermissionBanMembers) {
		t.Fatal("expected member with required perm to return true")
	}
	if !bot.HasPermission(&discordgo.Member{Permissions: discordgo.PermissionAdministrator}, discordgo.PermissionBanMembers) {
		t.Fatal("expected administrator to return true")
	}
}

func TestSessionAdapterStateAndNilGuards(t *testing.T) {
	var nilAdapter *bot.SessionAdapter
	if got := nilAdapter.BotUserID(); got != "" {
		t.Fatalf("expected empty BotUserID on nil adapter, got %q", got)
	}
	if got := nilAdapter.GuildName("g-1"); got != "" {
		t.Fatalf("expected empty GuildName on nil adapter, got %q", got)
	}
	if got := nilAdapter.ChannelName("ch-1"); got != "" {
		t.Fatalf("expected empty ChannelName on nil adapter, got %q", got)
	}
	if got := nilAdapter.RoleName("g-1", "r-1"); got != "" {
		t.Fatalf("expected empty RoleName on nil adapter, got %q", got)
	}
	if err := nilAdapter.InteractionRespond(&discordgo.Interaction{}, &discordgo.InteractionResponse{}); err == nil {
		t.Fatal("expected error from InteractionRespond on nil adapter")
	}
	if _, err := nilAdapter.ChannelMessageSend("ch-1", "hello"); err == nil {
		t.Fatal("expected error from ChannelMessageSend on nil adapter")
	}
	if err := nilAdapter.GuildBanDelete("g-1", "u-1"); err == nil {
		t.Fatal("expected error from GuildBanDelete on nil adapter")
	}
	if _, err := nilAdapter.MemberHasRole("g-1", "u-1", "r-1"); err == nil {
		t.Fatal("expected error from MemberHasRole on nil adapter")
	}

	nilSessionAdapter := bot.NewSessionAdapter(nil)
	if got := nilSessionAdapter.ChannelName("ch-1"); got != "" {
		t.Fatalf("expected empty ChannelName on nil session, got %q", got)
	}
	if got := nilSessionAdapter.RoleName("g-1", "r-1"); got != "" {
		t.Fatalf("expected empty RoleName on nil session, got %q", got)
	}
	if _, err := nilSessionAdapter.ChannelMessageSend("ch-1", "hello"); err == nil {
		t.Fatal("expected error from ChannelMessageSend on nil session")
	}
	if err := nilSessionAdapter.GuildBanDelete("g-1", "u-1"); err == nil {
		t.Fatal("expected error from GuildBanDelete on nil session")
	}

	emptyStateAdapter := bot.NewSessionAdapter(&discordgo.Session{})
	if got := emptyStateAdapter.ChannelName("ch-1"); got != "" {
		t.Fatalf("expected empty ChannelName on nil state, got %q", got)
	}
	if got := emptyStateAdapter.RoleName("g-1", "r-1"); got != "" {
		t.Fatalf("expected empty RoleName on nil state, got %q", got)
	}

	state := discordgo.NewState()
	state.User = &discordgo.User{ID: "bot-99"}
	if err := state.GuildAdd(&discordgo.Guild{
		ID:   "guild-42",
		Name: "Kekse Server",
		Channels: []*discordgo.Channel{
			{ID: "ch-42", GuildID: "guild-42", Name: "mod-log"},
		},
		Roles: []*discordgo.Role{
			{ID: "role-42", Name: "Moderator"},
		},
	}); err != nil {
		t.Fatalf("GuildAdd failed: %v", err)
	}

	adapter := bot.NewSessionAdapter(&discordgo.Session{State: state})
	if got := adapter.BotUserID(); got != "bot-99" {
		t.Fatalf("expected BotUserID %q, got %q", "bot-99", got)
	}
	if got := adapter.GuildName("guild-42"); got != "Kekse Server" {
		t.Fatalf("expected GuildName %q, got %q", "Kekse Server", got)
	}
	if got := adapter.GuildName("missing"); got != "" {
		t.Fatalf("expected empty GuildName for missing guild, got %q", got)
	}
	if got := adapter.ChannelName("ch-42"); got != "mod-log" {
		t.Fatalf("expected ChannelName %q, got %q", "mod-log", got)
	}
	if got := adapter.ChannelName("missing"); got != "" {
		t.Fatalf("expected empty ChannelName for missing channel, got %q", got)
	}
	if got := adapter.ChannelName(""); got != "" {
		t.Fatalf("expected empty ChannelName for empty id, got %q", got)
	}
	if got := adapter.RoleName("guild-42", "role-42"); got != "Moderator" {
		t.Fatalf("expected RoleName %q, got %q", "Moderator", got)
	}
	if got := adapter.RoleName("guild-42", "missing"); got != "" {
		t.Fatalf("expected empty RoleName for missing role, got %q", got)
	}
	if got := adapter.RoleName("", "role-42"); got != "" {
		t.Fatalf("expected empty RoleName for empty guild id, got %q", got)
	}
}

func TestRouterDispatchesAutocomplete(t *testing.T) {
	router := bot.NewRouter(newTestLogger())
	client := &fakeClient{botUserID: "bot-1"}

	var gotName string
	calls := 0
	router.RegisterAutocomplete("settings", func(ctx context.Context, c bot.DiscordClient, i *discordgo.InteractionCreate) {
		calls++
		gotName = i.ApplicationCommandData().Name
	})

	// Nil/empty registrations should be safe no-ops.
	var nilRouter *bot.Router
	nilRouter.RegisterAutocomplete("settings", func(context.Context, bot.DiscordClient, *discordgo.InteractionCreate) {})
	router.RegisterAutocomplete("", func(context.Context, bot.DiscordClient, *discordgo.InteractionCreate) {})
	router.RegisterAutocomplete("settings-nil", nil)

	newAutocompleteInteraction := func(name string) *discordgo.InteractionCreate {
		return &discordgo.InteractionCreate{
			Interaction: &discordgo.Interaction{
				ID:      "int-ac-1",
				Type:    discordgo.InteractionApplicationCommandAutocomplete,
				GuildID: "guild-1",
				Member: &discordgo.Member{
					User: &discordgo.User{ID: "user-1"},
				},
				Data: discordgo.ApplicationCommandInteractionData{
					ID:   "cmd-ac-1",
					Name: name,
				},
			},
		}
	}

	// Registered command invokes handler.
	router.HandleInteraction(context.Background(), client, newAutocompleteInteraction("settings"))
	if calls != 1 || gotName != "settings" {
		t.Fatalf("expected autocomplete handler called once for settings, got calls=%d name=%q", calls, gotName)
	}

	// Unregistered command is a safe no-op (no panic, no response).
	router.HandleInteraction(context.Background(), client, newAutocompleteInteraction("unknown"))
	if calls != 1 {
		t.Fatalf("expected unknown autocomplete not to invoke settings handler, got calls=%d", calls)
	}
	if len(client.responses) != 0 {
		t.Fatalf("expected no interaction responses for unknown autocomplete, got %d", len(client.responses))
	}

	// Zero-value Router with nil map should not panic on autocomplete dispatch.
	(&bot.Router{}).HandleInteraction(context.Background(), client, newAutocompleteInteraction("settings"))
}

func TestRouterNilInteractionDataGuards(t *testing.T) {
	router := bot.NewRouter(newTestLogger())
	client := &fakeClient{botUserID: "bot-1"}

	types := []discordgo.InteractionType{
		discordgo.InteractionApplicationCommand,
		discordgo.InteractionMessageComponent,
		discordgo.InteractionApplicationCommandAutocomplete,
		discordgo.InteractionModalSubmit,
	}

	for _, typ := range types {
		router.HandleInteraction(context.Background(), client, &discordgo.InteractionCreate{
			Interaction: &discordgo.Interaction{
				ID:   "int-nil-data",
				Type: typ,
				Data: nil,
			},
		})
	}
}

func newModalSubmitInteraction(customID string) *discordgo.InteractionCreate {
	return &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			ID:      "int-modal-1",
			Type:    discordgo.InteractionModalSubmit,
			GuildID: "guild-1",
			Member: &discordgo.Member{
				User: &discordgo.User{ID: "user-1"},
			},
			Data: discordgo.ModalSubmitInteractionData{
				CustomID: customID,
			},
		},
	}
}

func TestRouterDispatchesModalSubmitByPrefix(t *testing.T) {
	router := bot.NewRouter(newTestLogger())
	client := &fakeClient{botUserID: "bot-1"}

	var gotCustomID string
	calls := 0
	router.RegisterModal("settings_modal:", func(ctx context.Context, c bot.DiscordClient, i *discordgo.InteractionCreate) {
		calls++
		gotCustomID = i.ModalSubmitData().CustomID
	})

	// Nil/empty registrations should be safe no-ops.
	var nilRouter *bot.Router
	nilRouter.RegisterModal("settings_modal:", func(context.Context, bot.DiscordClient, *discordgo.InteractionCreate) {})
	router.RegisterModal("", func(context.Context, bot.DiscordClient, *discordgo.InteractionCreate) {})
	router.RegisterModal("settings_modal_nil:", nil)

	router.HandleInteraction(context.Background(), client, newModalSubmitInteraction("settings_modal:theme"))

	if calls != 1 {
		t.Fatalf("expected modal handler to be called once, got %d", calls)
	}
	if gotCustomID != "settings_modal:theme" {
		t.Fatalf("expected modal handler to receive custom_id %q, got %q", "settings_modal:theme", gotCustomID)
	}

	// Re-registering the same prefix replaces the previous handler.
	replacedCalls := 0
	router.RegisterModal("settings_modal:", func(ctx context.Context, c bot.DiscordClient, i *discordgo.InteractionCreate) {
		replacedCalls++
	})
	router.HandleInteraction(context.Background(), client, newModalSubmitInteraction("settings_modal:theme"))
	if calls != 1 || replacedCalls != 1 {
		t.Fatalf("expected replaced handler to run (calls=%d, replacedCalls=%d)", calls, replacedCalls)
	}
}

func TestRouterIgnoresUnknownModalSubmit(t *testing.T) {
	router := bot.NewRouter(newTestLogger())
	client := &fakeClient{botUserID: "bot-1"}

	calls := 0
	router.RegisterModal("settings_modal:", func(ctx context.Context, c bot.DiscordClient, i *discordgo.InteractionCreate) {
		calls++
	})

	router.HandleInteraction(context.Background(), client, newModalSubmitInteraction("unknown_modal:foo"))

	if calls != 0 {
		t.Fatalf("expected unknown modal not to invoke registered handler, got %d calls", calls)
	}
	if len(client.responses) != 1 {
		t.Fatalf("expected 1 ephemeral error response for unknown modal, got %d", len(client.responses))
	}
	resp := client.responses[0].resp
	if resp.Type != discordgo.InteractionResponseChannelMessageWithSource {
		t.Fatalf("expected InteractionResponseChannelMessageWithSource, got %v", resp.Type)
	}
	if resp.Data == nil || resp.Data.Flags != discordgo.MessageFlagsEphemeral {
		t.Fatalf("expected ephemeral message flag, got %+v", resp.Data)
	}

	// Zero-value Router should not panic on unknown modal submit.
	(&bot.Router{}).HandleInteraction(context.Background(), client, newModalSubmitInteraction("unknown_modal:bar"))
}

func TestRouterEnforcesGuildOnlyAndPanicRecoveryAndEmbedHelpers(t *testing.T) {
	router := bot.NewRouter(newTestLogger())
	client := &fakeClient{}

	var banCalls int
	router.RegisterCommand(&discordgo.ApplicationCommand{Name: "ban"}, discordgo.PermissionBanMembers, func(context.Context, bot.DiscordClient, *discordgo.InteractionCreate) {
		banCalls++
	})
	router.RegisterCommand(&discordgo.ApplicationCommand{Name: "help"}, 0, func(context.Context, bot.DiscordClient, *discordgo.InteractionCreate) {})
	router.RegisterCommand(&discordgo.ApplicationCommand{Name: "panic"}, 0, func(context.Context, bot.DiscordClient, *discordgo.InteractionCreate) {
		panic("boom")
	})

	cmds := router.Commands()
	for _, cmd := range cmds {
		if cmd.Name == "ban" && (cmd.DMPermission == nil || *cmd.DMPermission) {
			t.Fatalf("expected /ban DMPermission to be false, got %+v", cmd.DMPermission)
		}
		if cmd.Name == "help" && cmd.DMPermission != nil && !*cmd.DMPermission {
			t.Fatalf("expected /help not to force DMPermission=false")
		}
	}

	// DM invocation of guild-only command must be rejected.
	dmInt := &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			Type: discordgo.InteractionApplicationCommand,
			User: &discordgo.User{ID: "u-1"},
			Data: discordgo.ApplicationCommandInteractionData{Name: "ban"},
		},
	}
	router.HandleInteraction(context.Background(), client, dmInt)
	if banCalls != 0 {
		t.Fatalf("expected DM /ban not to run handler, got %d calls", banCalls)
	}
	if len(client.responses) != 1 || !strings.Contains(client.responses[0].resp.Data.Content, "inside a server") {
		t.Fatalf("expected DM rejection response, got %+v", client.responses)
	}

	// Panic recovery must prevent crash.
	panicInt := newCommandInteraction("panic", 0)
	router.HandleInteraction(context.Background(), client, panicInt)

	// Strict hex check and UTF-8 rune-safe truncation.
	if _, err := bot.ParseHexColor("+12345", bot.DefaultEmbedColor); err == nil {
		t.Fatal("expected ParseHexColor to reject signed +12345")
	}
	if got := bot.TruncateRunes("şğıöçü", 5); got != "şğ..." {
		t.Fatalf("expected rune-safe truncation 'şğ...', got %q", got)
	}
}
