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
func (f *fakeClient) ChannelMessageSendComplex(ch string, data *discordgo.MessageSend) (*discordgo.Message, error) {
	if data != nil {
		for _, emb := range data.Embeds {
			f.sentEmbeds = append(f.sentEmbeds, sentEmbed{channelID: ch, embed: emb})
		}
	}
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

func TestSetupLaunchesWizardStepOne(t *testing.T) {
	router, _, client := setupTestEnv(t)

	router.HandleInteraction(context.Background(), client, cmdInteraction("setup"))

	if len(client.responses) != 1 {
		t.Fatalf("expected 1 response, got %d", len(client.responses))
	}
	resp := client.responses[0]
	if resp.Data.Flags != discordgo.MessageFlagsEphemeral || len(resp.Data.Embeds) != 1 {
		t.Fatalf("expected ephemeral embed response, got %+v", resp)
	}
	if !strings.Contains(resp.Data.Embeds[0].Title, "Kekse") || !strings.Contains(resp.Data.Embeds[0].Title, "[1/4]") {
		t.Fatalf("expected Kekse Step [1/4] embed title, got %q", resp.Data.Embeds[0].Title)
	}
}

func modalInteraction(perm int64, customID string, fields map[string]string) *discordgo.InteractionCreate {
	rows := make([]discordgo.MessageComponent, 0, len(fields))
	for id, val := range fields {
		rows = append(rows, discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.TextInput{
					CustomID: id,
					Value:    val,
				},
			},
		})
	}
	return &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			Type:    discordgo.InteractionModalSubmit,
			GuildID: "guild-1",
			Member: &discordgo.Member{
				User:        &discordgo.User{ID: "admin-1"},
				Permissions: perm,
			},
			Data: discordgo.ModalSubmitInteractionData{
				CustomID:   customID,
				Components: rows,
			},
		},
	}
}

func findButtonByCustomID(rows []discordgo.MessageComponent, customID string) (discordgo.Button, bool) {
	for _, r := range rows {
		ar, ok := r.(discordgo.ActionsRow)
		if !ok {
			continue
		}
		for _, c := range ar.Components {
			if btn, ok := c.(discordgo.Button); ok && btn.CustomID == customID {
				return btn, true
			}
		}
	}
	return discordgo.Button{}, false
}

func findSelectByCustomID(rows []discordgo.MessageComponent, customID string) (discordgo.SelectMenu, bool) {
	for _, r := range rows {
		ar, ok := r.(discordgo.ActionsRow)
		if !ok {
			continue
		}
		for _, c := range ar.Components {
			if sel, ok := c.(discordgo.SelectMenu); ok && sel.CustomID == customID {
				return sel, true
			}
		}
	}
	return discordgo.SelectMenu{}, false
}

func TestSettingsCommandUnifiedSectionOption(t *testing.T) {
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
	if len(settingsCmd.Options) != 1 || settingsCmd.Options[0].Name != "section" || settingsCmd.Options[0].Type != discordgo.ApplicationCommandOptionString || settingsCmd.Options[0].Required {
		t.Fatalf("expected single optional string 'section' option, got %+v", settingsCmd.Options)
	}
	gotChoices := make(map[string]bool)
	for _, ch := range settingsCmd.Options[0].Choices {
		if v, ok := ch.Value.(string); ok {
			gotChoices[v] = true
		}
	}
	for _, want := range []string{"overview", "moderation", "onboarding", "appearance", "profile", "logging"} {
		if !gotChoices[want] {
			t.Fatalf("missing /settings section choice %q (got %+v)", want, gotChoices)
		}
	}
}

func TestSettingsOverviewAndSectionNavigation(t *testing.T) {
	router, guilds, _, _, client := setupTestEnvWithLogs(t)
	ctx := context.Background()

	if err := guilds.Upsert(ctx, store.GuildSettings{
		GuildID:         "guild-1",
		ModlogChannelID: "ch-mod",
		AutoroleID:      "role-1",
		EmbedColor:      "#FF5733",
		EmbedFooter:     "Kekse Footer",
	}); err != nil {
		t.Fatalf("guilds.Upsert: %v", err)
	}

	// 1. /settings (no options) -> Overview embed with status fields and section nav buttons
	router.HandleInteraction(ctx, client, cmdInteraction("settings"))
	if len(client.responses) != 1 {
		t.Fatalf("expected 1 response, got %d", len(client.responses))
	}
	resp := client.responses[0]
	if resp.Type != discordgo.InteractionResponseChannelMessageWithSource || resp.Data.Flags != discordgo.MessageFlagsEphemeral {
		t.Fatalf("expected ephemeral channel message response, got %+v", resp)
	}
	if len(resp.Data.Embeds) != 1 {
		t.Fatalf("expected 1 embed, got %d", len(resp.Data.Embeds))
	}
	emb := resp.Data.Embeds[0]
	if emb.Title != "Kekse Settings — Overview" {
		t.Fatalf("expected title 'Kekse Settings — Overview', got %q", emb.Title)
	}
	if emb.Color != 0xFF5733 || emb.Footer == nil || emb.Footer.Text != "Kekse Footer" {
		t.Fatalf("expected guild theme applied to overview embed, got color=%#x footer=%+v", emb.Color, emb.Footer)
	}
	if len(emb.Fields) == 0 {
		t.Fatal("expected overview embed to have status fields")
	}
	for _, navID := range []string{
		"settings_ui:nav:moderation",
		"settings_ui:nav:onboarding",
		"settings_ui:nav:appearance",
		"settings_ui:nav:profile",
		"settings_ui:nav:logging",
	} {
		if _, ok := findButtonByCustomID(resp.Data.Components, navID); !ok {
			t.Fatalf("expected navigation button %q on overview", navID)
		}
	}

	// 2. /settings section:appearance -> opens Appearance & Theme directly
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name:  "section",
		Type:  discordgo.ApplicationCommandOptionString,
		Value: "appearance",
	}))
	appResp := client.responses[1]
	if appResp.Type != discordgo.InteractionResponseChannelMessageWithSource || appResp.Data.Flags != discordgo.MessageFlagsEphemeral {
		t.Fatalf("expected ephemeral appearance response, got %+v", appResp)
	}
	if appResp.Data.Embeds[0].Title != "Kekse Settings — Appearance & Theme" {
		t.Fatalf("expected Appearance & Theme title, got %q", appResp.Data.Embeds[0].Title)
	}
	if _, ok := findButtonByCustomID(appResp.Data.Components, "settings_ui:app_modal"); !ok {
		t.Fatal("expected Edit Theme & Titles button (settings_ui:app_modal)")
	}
	if _, ok := findButtonByCustomID(appResp.Data.Components, "settings_ui:app_reset"); !ok {
		t.Fatal("expected Reset Theme button (settings_ui:app_reset)")
	}
}

func TestSettingsModerationAndOnboardingSelectsAndClears(t *testing.T) {
	router, guilds, _, _, client := setupTestEnvWithLogs(t)
	ctx := context.Background()

	// 1. settings_ui:mod_ch updates ModlogChannelID and refreshes Moderation view
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_ui:mod_ch", "ch-mod-99"))
	s, err := guilds.Get(ctx, "guild-1")
	if err != nil {
		t.Fatalf("guilds.Get: %v", err)
	}
	if s.ModlogChannelID != "ch-mod-99" {
		t.Fatalf("expected ModlogChannelID ch-mod-99, got %q", s.ModlogChannelID)
	}
	modUpd := client.responses[0]
	if modUpd.Type != discordgo.InteractionResponseUpdateMessage {
		t.Fatalf("expected InteractionResponseUpdateMessage, got %v", modUpd.Type)
	}
	if modUpd.Data.Embeds[0].Title != "Kekse Settings — Moderation" {
		t.Fatalf("expected Moderation title, got %q", modUpd.Data.Embeds[0].Title)
	}
	if _, ok := findSelectByCustomID(modUpd.Data.Components, "settings_ui:mod_ch"); !ok {
		t.Fatal("expected settings_ui:mod_ch ChannelSelectMenu")
	}

	// settings_ui:mod_clear clears ModlogChannelID
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_ui:mod_clear"))
	s, _ = guilds.Get(ctx, "guild-1")
	if s.ModlogChannelID != "" {
		t.Fatalf("expected cleared ModlogChannelID, got %q", s.ModlogChannelID)
	}

	// 2. settings_ui:onb_ch updates WelcomeChannelID and refreshes Onboarding view
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_ui:onb_ch", "ch-wel-42"))
	s, _ = guilds.Get(ctx, "guild-1")
	if s.WelcomeChannelID != "ch-wel-42" {
		t.Fatalf("expected WelcomeChannelID ch-wel-42, got %q", s.WelcomeChannelID)
	}

	// 3. settings_ui:onb_role updates AutoroleID and refreshes Onboarding view
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_ui:onb_role", "100007"))
	s, _ = guilds.Get(ctx, "guild-1")
	if s.AutoroleID != "100007" {
		t.Fatalf("expected AutoroleID 100007, got %q", s.AutoroleID)
	}
	onbUpd := client.responses[len(client.responses)-1]
	if onbUpd.Type != discordgo.InteractionResponseUpdateMessage {
		t.Fatalf("expected InteractionResponseUpdateMessage, got %v", onbUpd.Type)
	}
	if onbUpd.Data.Embeds[0].Title != "Kekse Settings — Onboarding" {
		t.Fatalf("expected Onboarding title, got %q", onbUpd.Data.Embeds[0].Title)
	}
	if _, ok := findSelectByCustomID(onbUpd.Data.Components, "settings_ui:onb_role"); !ok {
		t.Fatal("expected settings_ui:onb_role RoleSelectMenu")
	}

	// 4. settings_ui:onb_msg_modal -> modal; settings_modal:welcome_msg -> persists WelcomeMessage
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_ui:onb_msg_modal"))
	modalResp := client.responses[len(client.responses)-1]
	if modalResp.Type != discordgo.InteractionResponseModal || modalResp.Data.CustomID != "settings_modal:welcome_msg" {
		t.Fatalf("expected welcome_msg modal, got %+v", modalResp)
	}
	router.HandleInteraction(ctx, client, modalInteraction(discordgo.PermissionManageGuild, "settings_modal:welcome_msg", map[string]string{
		"welcome_message": "Welcome {user} to {server}!",
	}))
	s, _ = guilds.Get(ctx, "guild-1")
	if s.WelcomeMessage != "Welcome {user} to {server}!" {
		t.Fatalf("expected WelcomeMessage persisted, got %q", s.WelcomeMessage)
	}

	// 5. Clear onboarding fields preserves others
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_ui:onb_clear_role"))
	s, _ = guilds.Get(ctx, "guild-1")
	if s.AutoroleID != "" || s.WelcomeChannelID != "ch-wel-42" || s.WelcomeMessage == "" {
		t.Fatalf("expected only AutoroleID cleared, got %+v", s)
	}
}

func TestSettingsAppearanceModalAndResetAndEmbedCommand(t *testing.T) {
	router, guilds, _, _, client := setupTestEnvWithLogs(t)
	ctx := context.Background()

	// 1. settings_ui:app_modal returns InteractionResponseModal with 5 text inputs (labels <= 45 chars)
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_ui:app_modal"))
	if len(client.responses) != 1 {
		t.Fatalf("expected 1 response, got %d", len(client.responses))
	}
	m := client.responses[0]
	if m.Type != discordgo.InteractionResponseModal || m.Data.CustomID != "settings_modal:appearance" {
		t.Fatalf("expected appearance modal, got %+v", m)
	}
	if len(m.Data.Components) != 5 {
		t.Fatalf("expected 5 modal rows, got %d", len(m.Data.Components))
	}
	wantInputs := map[string]bool{
		"color":         false,
		"footer":        false,
		"welcome_title": false,
		"rules_title":   false,
		"modlog_title":  false,
	}
	for _, row := range m.Data.Components {
		ar := row.(discordgo.ActionsRow)
		ti := ar.Components[0].(discordgo.TextInput)
		if len(ti.Label) > 45 {
			t.Fatalf("modal label %q exceeds 45 chars (%d)", ti.Label, len(ti.Label))
		}
		if _, exists := wantInputs[ti.CustomID]; !exists {
			t.Fatalf("unexpected modal input custom_id %q", ti.CustomID)
		}
		wantInputs[ti.CustomID] = true
	}
	for id, seen := range wantInputs {
		if !seen {
			t.Fatalf("missing modal input %q", id)
		}
	}

	// 2. Invalid hex color rejected ephemerally
	router.HandleInteraction(ctx, client, modalInteraction(discordgo.PermissionManageGuild, "settings_modal:appearance", map[string]string{
		"color": "zzzzzz",
	}))
	errResp := client.responses[len(client.responses)-1]
	if errResp.Type != discordgo.InteractionResponseChannelMessageWithSource || !strings.Contains(errResp.Data.Content, "6-digit hex") {
		t.Fatalf("expected hex color validation error, got %+v", errResp)
	}

	// 3. Valid appearance modal submit persists values and updates embed
	router.HandleInteraction(ctx, client, modalInteraction(discordgo.PermissionManageGuild, "settings_modal:appearance", map[string]string{
		"color":         "#FF5733",
		"footer":        "Server Management",
		"welcome_title": "Welcome Home!",
		"rules_title":   "Server Rules",
		"modlog_title":  "Moderation: {action}",
	}))
	upd := client.responses[len(client.responses)-1]
	if upd.Type != discordgo.InteractionResponseUpdateMessage || len(upd.Data.Embeds) != 1 {
		t.Fatalf("expected InteractionResponseUpdateMessage with embed, got %+v", upd)
	}
	if upd.Data.Embeds[0].Color != 0xFF5733 || upd.Data.Embeds[0].Footer == nil || upd.Data.Embeds[0].Footer.Text != "Server Management" {
		t.Fatalf("expected updated embed theme, got %+v", upd.Data.Embeds[0])
	}

	s, _ := guilds.Get(ctx, "guild-1")
	if s.EmbedColor != "#FF5733" || s.EmbedFooter != "Server Management" || s.WelcomeTitle != "Welcome Home!" || s.RulesTitle != "Server Rules" || s.ModlogTitle != "Moderation: {action}" {
		t.Fatalf("unexpected embed theme saved: %+v", s)
	}

	// 4. /embed uses guild theme by default and converts \n to newline
	ann := cmdInteraction("embed",
		&discordgo.ApplicationCommandInteractionDataOption{Name: "title", Type: discordgo.ApplicationCommandOptionString, Value: "Announcement"},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "description", Type: discordgo.ApplicationCommandOptionString, Value: `Line 1\nLine 2`},
		&discordgo.ApplicationCommandInteractionDataOption{Name: "channel", Type: discordgo.ApplicationCommandOptionChannel, Value: "ch-ann"},
	)
	router.HandleInteraction(ctx, client, ann)

	if len(client.sentEmbeds) != 1 || client.sentEmbeds[0].channelID != "ch-ann" {
		t.Fatalf("expected embed sent to ch-ann, got %+v", client.sentEmbeds)
	}
	got := client.sentEmbeds[0].embed
	if got.Color != 0xFF5733 || got.Footer == nil || got.Footer.Text != "Server Management" || got.Description != "Line 1\nLine 2" {
		t.Fatalf("unexpected announcement embed: %+v", got)
	}

	// 5. settings_ui:app_reset clears theme fields
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_ui:app_reset"))
	s, _ = guilds.Get(ctx, "guild-1")
	if s.EmbedColor != "" || s.EmbedFooter != "" || s.WelcomeTitle != "" || s.RulesTitle != "" || s.ModlogTitle != "" {
		t.Fatalf("expected theme fields reset, got %+v", s)
	}
}

func TestSettingsProfileModalAndReset(t *testing.T) {
	router, guilds, _, _, client := setupTestEnvWithLogs(t)
	ctx := context.Background()

	// 1. Open profile modal
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_ui:prof_modal"))
	m := client.responses[0]
	if m.Type != discordgo.InteractionResponseModal || m.Data.CustomID != "settings_modal:profile" {
		t.Fatalf("expected profile modal, got %+v", m)
	}

	// 2. Submit profile modal -> updates BotNickname and calls GuildMemberNickname
	router.HandleInteraction(ctx, client, modalInteraction(discordgo.PermissionManageGuild, "settings_modal:profile", map[string]string{
		"nickname": "Kekse Helper",
	}))
	s, _ := guilds.Get(ctx, "guild-1")
	if s.BotNickname != "Kekse Helper" {
		t.Fatalf("expected BotNickname 'Kekse Helper', got %q", s.BotNickname)
	}
	if len(client.nickCalls) != 1 || client.nickCalls[0].userID != "@me" || client.nickCalls[0].nickname != "Kekse Helper" {
		t.Fatalf("unexpected nick calls: %+v", client.nickCalls)
	}

	// 3. Reset nickname via settings_ui:prof_reset
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_ui:prof_reset"))
	s, _ = guilds.Get(ctx, "guild-1")
	if s.BotNickname != "" {
		t.Fatalf("expected cleared BotNickname, got %q", s.BotNickname)
	}
	if len(client.nickCalls) != 2 || client.nickCalls[1].nickname != "" {
		t.Fatalf("expected second nick call to clear nickname, got %+v", client.nickCalls)
	}

	// 4. Discord error handled gracefully
	client.nickErr = errors.New("missing manage nicknames")
	router.HandleInteraction(ctx, client, modalInteraction(discordgo.PermissionManageGuild, "settings_modal:profile", map[string]string{
		"nickname": "Kekse X",
	}))
	last := client.responses[len(client.responses)-1]
	if !strings.Contains(last.Data.Content, "Failed") {
		t.Fatalf("expected failure reply, got %+v", last)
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

func TestSettingsLogsInteractivePanelAndComponentActions(t *testing.T) {
	router, _, logs, _, client := setupTestEnvWithLogs(t)
	ctx := context.Background()

	// 1. Open /settings section:logging
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name:  "section",
		Type:  discordgo.ApplicationCommandOptionString,
		Value: "logging",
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
	if len(row4.Components) != 5 || len(row5.Components) != 3 {
		t.Fatalf("expected 5 buttons in row 4 and 3 in row 5, got %d and %d", len(row4.Components), len(row5.Components))
	}
	if _, ok := findButtonByCustomID(resp.Data.Components, "settings_ui:nav:overview"); !ok {
		t.Fatal("expected Back to Settings button (settings_ui:nav:overview) on logging panel")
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

	// 14. Back to Settings button (settings_ui:nav:overview) navigates back to Overview
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_ui:nav:overview"))
	backResp := client.responses[len(client.responses)-1]
	if backResp.Type != discordgo.InteractionResponseUpdateMessage || backResp.Data.Embeds[0].Title != "Kekse Settings — Overview" {
		t.Fatalf("expected Overview after clicking Back to Settings, got %+v", backResp)
	}
}

func TestSettingsAndLogComponentsEnforceManageGuildPermission(t *testing.T) {
	router, _, logs, svc, client := setupTestEnvWithLogs(t)
	ctx := context.Background()
	nonAdmin := int64(discordgo.PermissionSendMessages)

	// Router-dispatched non-admin command rejected
	router.HandleInteraction(ctx, client, cmdInteractionWithPerm(nonAdmin, "settings"))
	if len(client.responses) != 1 || !strings.Contains(client.responses[0].Data.Content, "permission") {
		t.Fatalf("expected permission denial from router, got %+v", client.responses)
	}

	// Direct service call without ManageGuild also rejected
	svc.HandleSettings(ctx, client, cmdInteractionWithPerm(nonAdmin, "settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name:  "section",
		Type:  discordgo.ApplicationCommandOptionString,
		Value: "logging",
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

	// settings_ui: and settings_modal: without ManageGuild also rejected
	router.HandleInteraction(ctx, client, componentInteraction(nonAdmin, "settings_ui:mod_clear"))
	if len(client.responses) != 4 || !strings.Contains(client.responses[3].Data.Content, "permission") {
		t.Fatalf("expected permission denial for settings_ui:, got %+v", client.responses)
	}
	router.HandleInteraction(ctx, client, modalInteraction(nonAdmin, "settings_modal:profile", map[string]string{"nickname": "Hack"}))
	if len(client.responses) != 5 || !strings.Contains(client.responses[4].Data.Content, "permission") {
		t.Fatalf("expected permission denial for settings_modal:, got %+v", client.responses)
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

	// /settings section:logging initial panel
	router.HandleInteraction(ctx, client, cmdInteraction("settings", &discordgo.ApplicationCommandInteractionDataOption{
		Name:  "section",
		Type:  discordgo.ApplicationCommandOptionString,
		Value: "logging",
	}))
	assertEmbedBounds("/settings section:logging", client.responses[0].Data.Embeds[0])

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
	svc.SendAnnouncementEmbed(ctx, client, nilDataCmd(discordgo.InteractionApplicationCommand))
	svc.HandleLogComponent(ctx, client, nilDataCmd(discordgo.InteractionMessageComponent))
	svc.HandleSettingsComponent(ctx, client, nilDataCmd(discordgo.InteractionMessageComponent))
	svc.HandleSettingsModal(ctx, client, nilDataCmd(discordgo.InteractionModalSubmit))
	svc.HandleWizardComponent(ctx, client, nilDataCmd(discordgo.InteractionMessageComponent))
	svc.HandleWizardModal(ctx, client, nilDataCmd(discordgo.InteractionModalSubmit))
	svc.HandleSettingsComponent(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "settings_ui:unknown_action"))
	svc.HandleSettingsModal(ctx, client, modalInteraction(discordgo.PermissionManageGuild, "settings_modal:unknown_modal", nil))
	svc.HandleWizardComponent(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "setup_wiz:unknown_action"))
	svc.HandleWizardModal(ctx, client, modalInteraction(discordgo.PermissionManageGuild, "setup_wiz_modal:unknown_modal", nil))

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

	router.HandleInteraction(context.Background(), client, cmdInteraction("setup"))

	if len(client.responses) != 1 || len(client.responses[0].Data.Embeds) != 1 || !strings.Contains(client.responses[0].Data.Embeds[0].Title, "Kekse") {
		t.Fatalf("expected wizard embed title mentioning Kekse, got %+v", client.responses)
	}
}

func TestSetupWizardFlowAndFinish(t *testing.T) {
	router, guilds, logs, _, client := setupTestEnvWithLogs(t)
	ctx := context.Background()

	// Verify /setup command registration has no cluttered options.
	var setupCmd *discordgo.ApplicationCommand
	for _, cmd := range router.Commands() {
		if cmd.Name == "setup" {
			setupCmd = cmd
			break
		}
	}
	if setupCmd == nil {
		t.Fatal("expected /setup command to be registered")
	}
	if len(setupCmd.Options) != 0 {
		t.Fatalf("expected /setup to have 0 options, got %d", len(setupCmd.Options))
	}

	// 1. /setup opens Step 1/4 (Moderation & Modlog) ephemerally.
	router.HandleInteraction(ctx, client, cmdInteraction("setup"))
	if len(client.responses) != 1 {
		t.Fatalf("expected 1 response, got %d", len(client.responses))
	}
	r1 := client.responses[0]
	if r1.Type != discordgo.InteractionResponseChannelMessageWithSource || r1.Data.Flags != discordgo.MessageFlagsEphemeral {
		t.Fatalf("expected ephemeral channel message, got %+v", r1)
	}
	if len(r1.Data.Embeds) != 1 || !strings.Contains(r1.Data.Embeds[0].Title, "[1/4]") {
		t.Fatalf("expected Step 1/4 embed title with [1/4], got %+v", r1.Data.Embeds)
	}
	if _, ok := findSelectByCustomID(r1.Data.Components, "setup_wiz:mod_ch"); !ok {
		t.Fatal("expected modlog channel select menu in Step 1/4")
	}
	if _, ok := findButtonByCustomID(r1.Data.Components, "setup_wiz:step:2"); !ok {
		t.Fatal("expected Next button (setup_wiz:step:2) in Step 1/4")
	}

	// Select modlog channel in Step 1/4.
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "setup_wiz:mod_ch", "ch-mod-wiz"))
	cfg, err := guilds.Get(ctx, "guild-1")
	if err != nil || cfg.ModlogChannelID != "ch-mod-wiz" {
		t.Fatalf("expected ModlogChannelID 'ch-mod-wiz', got %+v (err=%v)", cfg, err)
	}

	// 2. Click Next -> Step 2/4 (Onboarding).
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "setup_wiz:step:2"))
	r2 := client.responses[len(client.responses)-1]
	if r2.Type != discordgo.InteractionResponseUpdateMessage {
		t.Fatalf("expected UpdateMessage on step transition, got %v", r2.Type)
	}
	if len(r2.Data.Embeds) != 1 || !strings.Contains(r2.Data.Embeds[0].Title, "[2/4]") {
		t.Fatalf("expected Step 2/4 embed title with [2/4], got %+v", r2.Data.Embeds)
	}
	if _, ok := findSelectByCustomID(r2.Data.Components, "setup_wiz:onb_ch"); !ok {
		t.Fatal("expected welcome channel select in Step 2/4")
	}
	if _, ok := findSelectByCustomID(r2.Data.Components, "setup_wiz:onb_role"); !ok {
		t.Fatal("expected autorole select in Step 2/4")
	}
	if _, ok := findButtonByCustomID(r2.Data.Components, "setup_wiz:welcome_modal"); !ok {
		t.Fatal("expected Edit Welcome Message button in Step 2/4")
	}

	// 3. Click Next -> Step 3/4 (Appearance & Bot Profile).
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "setup_wiz:step:3"))
	r3 := client.responses[len(client.responses)-1]
	if len(r3.Data.Embeds) != 1 || !strings.Contains(r3.Data.Embeds[0].Title, "[3/4]") {
		t.Fatalf("expected Step 3/4 embed title with [3/4], got %+v", r3.Data.Embeds)
	}
	if _, ok := findButtonByCustomID(r3.Data.Components, "setup_wiz:app_modal"); !ok {
		t.Fatal("expected Edit Theme & Titles button in Step 3/4")
	}
	if _, ok := findButtonByCustomID(r3.Data.Components, "setup_wiz:prof_modal"); !ok {
		t.Fatal("expected Edit Bot Nickname button in Step 3/4")
	}

	// 4. Click Next -> Step 4/4 (Event Logging).
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "setup_wiz:step:4"))
	r4 := client.responses[len(client.responses)-1]
	if len(r4.Data.Embeds) != 1 || !strings.Contains(r4.Data.Embeds[0].Title, "[4/4]") {
		t.Fatalf("expected Step 4/4 embed title with [4/4], got %+v", r4.Data.Embeds)
	}
	if _, ok := findSelectByCustomID(r4.Data.Components, "setup_wiz:log_ch"); !ok {
		t.Fatal("expected event logging channel select in Step 4/4")
	}
	if _, ok := findButtonByCustomID(r4.Data.Components, "setup_wiz:finish"); !ok {
		t.Fatal("expected Finish button in Step 4/4")
	}

	// Select primary logging channel in Step 4/4.
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "setup_wiz:log_ch", "ch-log-wiz"))
	logCfg, err := logs.Get(ctx, "guild-1")
	if err != nil || logCfg.SingleChannelID != "ch-log-wiz" {
		t.Fatalf("expected SingleChannelID 'ch-log-wiz', got %+v (err=%v)", logCfg, err)
	}

	// 5. Click Finish -> Final summary embed with Open /settings button.
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "setup_wiz:finish"))
	rFin := client.responses[len(client.responses)-1]
	if len(rFin.Data.Embeds) != 1 || !strings.Contains(rFin.Data.Embeds[0].Title, "Setup Complete") {
		t.Fatalf("expected final summary embed, got %+v", rFin.Data.Embeds)
	}
	if _, ok := findButtonByCustomID(rFin.Data.Components, "settings_ui:nav:overview"); !ok {
		t.Fatal("expected Open /settings button (settings_ui:nav:overview) in final summary")
	}
}

func TestSetupWizardModalsAndBackSkip(t *testing.T) {
	router, guilds, _, _, client := setupTestEnvWithLogs(t)
	ctx := context.Background()

	// Welcome message modal open & submit
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "setup_wiz:welcome_modal"))
	m1 := client.responses[len(client.responses)-1]
	if m1.Type != discordgo.InteractionResponseModal || m1.Data.CustomID != "setup_wiz_modal:welcome_msg" {
		t.Fatalf("expected welcome_msg modal, got %+v", m1)
	}
	router.HandleInteraction(ctx, client, modalInteraction(discordgo.PermissionManageGuild, "setup_wiz_modal:welcome_msg", map[string]string{
		"welcome_message": "Welcome {user} to {server}!",
	}))
	rWel := client.responses[len(client.responses)-1]
	if len(rWel.Data.Embeds) != 1 || !strings.Contains(rWel.Data.Embeds[0].Title, "[2/4]") {
		t.Fatalf("expected Step 2/4 after welcome modal submit, got %+v", rWel.Data.Embeds)
	}

	// Appearance modal open & submit
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "setup_wiz:app_modal"))
	m2 := client.responses[len(client.responses)-1]
	if m2.Type != discordgo.InteractionResponseModal || m2.Data.CustomID != "setup_wiz_modal:appearance" {
		t.Fatalf("expected appearance modal, got %+v", m2)
	}
	router.HandleInteraction(ctx, client, modalInteraction(discordgo.PermissionManageGuild, "setup_wiz_modal:appearance", map[string]string{
		"color":         "#12AB34",
		"footer":        "Wizard Footer",
		"welcome_title": "Hi!",
		"rules_title":   "Rules",
		"modlog_title":  "Mod {action}",
	}))
	rApp := client.responses[len(client.responses)-1]
	if len(rApp.Data.Embeds) != 1 || !strings.Contains(rApp.Data.Embeds[0].Title, "[3/4]") {
		t.Fatalf("expected Step 3/4 after appearance modal submit, got %+v", rApp.Data.Embeds)
	}
	if rApp.Data.Embeds[0].Color != 0x12AB34 || rApp.Data.Embeds[0].Footer == nil || rApp.Data.Embeds[0].Footer.Text != "Wizard Footer" {
		t.Fatalf("expected guild theme applied to wizard embed, got color=%x footer=%+v", rApp.Data.Embeds[0].Color, rApp.Data.Embeds[0].Footer)
	}

	// Profile modal open & submit
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "setup_wiz:prof_modal"))
	m3 := client.responses[len(client.responses)-1]
	if m3.Type != discordgo.InteractionResponseModal || m3.Data.CustomID != "setup_wiz_modal:profile" {
		t.Fatalf("expected profile modal, got %+v", m3)
	}
	router.HandleInteraction(ctx, client, modalInteraction(discordgo.PermissionManageGuild, "setup_wiz_modal:profile", map[string]string{
		"nickname": "Kekse Wiz",
	}))
	if len(client.nickCalls) != 1 || client.nickCalls[0].nickname != "Kekse Wiz" {
		t.Fatalf("expected GuildMemberNickname call, got %+v", client.nickCalls)
	}

	cfg, err := guilds.Get(ctx, "guild-1")
	if err != nil {
		t.Fatalf("guilds.Get: %v", err)
	}
	if cfg.WelcomeMessage != "Welcome {user} to {server}!" || cfg.EmbedColor != "#12AB34" || cfg.BotNickname != "Kekse Wiz" {
		t.Fatalf("unexpected saved guild settings: %+v", cfg)
	}

	// Skip from Step 1 -> Step 2, Back from Step 2 -> Step 1
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "setup_wiz:skip:2"))
	if !strings.Contains(client.responses[len(client.responses)-1].Data.Embeds[0].Title, "[2/4]") {
		t.Fatal("expected skip:2 to navigate to Step 2/4")
	}
	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionManageGuild, "setup_wiz:step:1"))
	if !strings.Contains(client.responses[len(client.responses)-1].Data.Embeds[0].Title, "[1/4]") {
		t.Fatal("expected step:1 to navigate back to Step 1/4")
	}
}

func TestSetupWizardPermissions(t *testing.T) {
	router, _, _, _, client := setupTestEnvWithLogs(t)
	ctx := context.Background()

	noPermCmd := &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			Type:    discordgo.InteractionApplicationCommand,
			GuildID: "guild-1",
			Member: &discordgo.Member{
				User:        &discordgo.User{ID: "user-1"},
				Permissions: discordgo.PermissionSendMessages,
			},
			Data: discordgo.ApplicationCommandInteractionData{Name: "setup"},
		},
	}
	router.HandleInteraction(ctx, client, noPermCmd)
	if len(client.responses) != 1 || !strings.Contains(client.responses[0].Data.Content, "permission") {
		t.Fatalf("expected permission error for /setup, got %+v", client.responses)
	}

	router.HandleInteraction(ctx, client, componentInteraction(discordgo.PermissionSendMessages, "setup_wiz:step:2"))
	if len(client.responses) != 2 || !strings.Contains(client.responses[1].Data.Content, "permission") {
		t.Fatalf("expected permission error for setup_wiz component, got %+v", client.responses)
	}

	router.HandleInteraction(ctx, client, modalInteraction(discordgo.PermissionSendMessages, "setup_wiz_modal:profile", map[string]string{"nickname": "Hack"}))
	if len(client.responses) != 3 || !strings.Contains(client.responses[2].Data.Content, "permission") {
		t.Fatalf("expected permission error for setup_wiz_modal, got %+v", client.responses)
	}
}

func TestHelpCommandAccessibleToAllMembersAndThemed(t *testing.T) {
	router, guilds, _, _, client := setupTestEnvWithLogs(t)
	ctx := context.Background()

	var helpCmd *discordgo.ApplicationCommand
	for _, cmd := range router.Commands() {
		if cmd.Name == "help" {
			helpCmd = cmd
			break
		}
	}
	if helpCmd == nil {
		t.Fatal("expected /help command to be registered")
	}
	if helpCmd.DefaultMemberPermissions != nil {
		t.Fatalf("expected /help DefaultMemberPermissions to be nil (available to all), got %v", *helpCmd.DefaultMemberPermissions)
	}

	if err := guilds.Upsert(ctx, store.GuildSettings{
		GuildID:     "guild-1",
		EmbedColor:  "#336699",
		EmbedFooter: "Kekse Footer",
	}); err != nil {
		t.Fatalf("guilds.Upsert: %v", err)
	}

	// Regular member with zero permissions should be able to run /help.
	router.HandleInteraction(ctx, client, &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			Type:    discordgo.InteractionApplicationCommand,
			GuildID: "guild-1",
			Member: &discordgo.Member{
				User:        &discordgo.User{ID: "member-1"},
				Permissions: 0,
			},
			Data: discordgo.ApplicationCommandInteractionData{Name: "help"},
		},
	})

	if len(client.responses) != 1 || len(client.responses[0].Data.Embeds) != 1 {
		t.Fatalf("expected 1 embed response from /help, got %+v", client.responses)
	}
	resp := client.responses[0].Data
	if resp.Flags != discordgo.MessageFlagsEphemeral {
		t.Fatalf("expected ephemeral /help response, got flags=%d", resp.Flags)
	}
	emb := resp.Embeds[0]
	if emb.Color != 0x336699 || emb.Footer == nil || emb.Footer.Text != "Kekse Footer" {
		t.Fatalf("expected guild theme applied to /help, got color=%x footer=%+v", emb.Color, emb.Footer)
	}
	if !strings.Contains(emb.Title, "Kekse") {
		t.Fatalf("expected /help title to mention Kekse, got %q", emb.Title)
	}

	joined := make(map[string]string, len(emb.Fields))
	for _, f := range emb.Fields {
		joined[f.Name] = f.Value
	}
	for _, want := range []struct {
		cat string
		cmd string
	}{
		{"Moderation", "/ban"},
		{"Rules", "/rules-manage"},
		{"Onboarding & Roles", "/rolemenu"},
		{"Settings & Setup", "/settings"},
		{"Utility", "/help"},
	} {
		val, ok := joined[want.cat]
		if !ok {
			t.Fatalf("expected /help field %q, got fields=%+v", want.cat, emb.Fields)
		}
		if !strings.Contains(val, want.cmd) {
			t.Fatalf("expected /help field %q to contain %q, got %q", want.cat, want.cmd, val)
		}
	}
}

func TestSettingsAndHelpUseConfiguredBotName(t *testing.T) {
	ctx := context.Background()
	db, err := store.Open(":memory:")
	if err != nil {
		t.Fatalf("store.Open: %v", err)
	}
	defer db.Close()
	if err := store.Migrate(ctx, db); err != nil {
		t.Fatalf("store.Migrate: %v", err)
	}

	guilds := store.NewGuildRepo(db)
	logs := store.NewLogRepo(db)
	router := bot.NewRouter(slog.New(slog.NewTextHandler(io.Discard, nil)))
	setup.RegisterWithLogs(router, guilds, logs, "Atlas")

	for _, cmd := range router.Commands() {
		if cmd.Name == "help" && !strings.Contains(cmd.Description, "Atlas") {
			t.Fatalf("expected /help command description to use configured botName 'Atlas', got %q", cmd.Description)
		}
	}

	client := &fakeClient{botID: "bot-1"}
	admin := &discordgo.Member{User: &discordgo.User{ID: "admin-1"}, Permissions: discordgo.PermissionManageGuild}

	router.HandleInteraction(ctx, client, &discordgo.InteractionCreate{
		Interaction: &discordgo.Interaction{
			Type:    discordgo.InteractionApplicationCommand,
			GuildID: "guild-1",
			Member:  admin,
			Data:    discordgo.ApplicationCommandInteractionData{Name: "settings"},
		},
	})
	if len(client.responses) != 1 || len(client.responses[0].Data.Embeds) != 1 {
		t.Fatalf("expected 1 embed from /settings, got %+v", client.responses)
	}
	overview := client.responses[0].Data.Embeds[0]
	if overview.Title != "Atlas Settings — Overview" || !strings.Contains(overview.Description, "Atlas") {
		t.Fatalf("expected overview to use 'Atlas', got title=%q desc=%q", overview.Title, overview.Description)
	}

	sections := []struct {
		nav   string
		title string
	}{
		{"moderation", "Atlas Settings — Moderation"},
		{"onboarding", "Atlas Settings — Onboarding"},
		{"appearance", "Atlas Settings — Appearance & Theme"},
		{"profile", "Atlas Settings — Bot Profile"},
	}
	for _, sec := range sections {
		client.responses = nil
		router.HandleInteraction(ctx, client, &discordgo.InteractionCreate{
			Interaction: &discordgo.Interaction{
				Type:    discordgo.InteractionMessageComponent,
				GuildID: "guild-1",
				Member:  admin,
				Data:    discordgo.MessageComponentInteractionData{CustomID: "settings_ui:nav:" + sec.nav},
			},
		})
		if len(client.responses) != 1 || len(client.responses[0].Data.Embeds) != 1 {
			t.Fatalf("expected 1 embed for nav:%s, got %+v", sec.nav, client.responses)
		}
		emb := client.responses[0].Data.Embeds[0]
		if emb.Title != sec.title {
			t.Fatalf("nav:%s expected title %q, got %q", sec.nav, sec.title, emb.Title)
		}
		if sec.nav == "profile" && !strings.Contains(emb.Description, "Atlas") {
			t.Fatalf("nav:profile expected description to mention 'Atlas', got %q", emb.Description)
		}
	}
}
