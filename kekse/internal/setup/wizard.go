package setup

import (
	"context"
	"fmt"
	"log/slog"
	"strconv"
	"strings"

	"github.com/bwmarrin/discordgo"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/store"
)

const (
	setupWizPrefix      = "setup_wiz:"
	setupWizModalPrefix = "setup_wiz_modal:"
	totalWizardSteps    = 4
)

// HandleWizardComponent handles interactive component callbacks prefixed with "setup_wiz:".
func (s *Service) HandleWizardComponent(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
	if i == nil || i.Interaction == nil || i.GuildID == "" {
		return
	}
	if !bot.HasPermission(i.Member, discordgo.PermissionManageGuild) {
		bot.ReplyEphemeral(client, i.Interaction, "You do not have permission to manage server settings.")
		return
	}

	data, ok := componentData(i)
	if !ok {
		return
	}

	trimmed := strings.TrimPrefix(data.CustomID, setupWizPrefix)
	parts := strings.Split(trimmed, ":")
	action := partAt(parts, 0)

	switch action {
	case "step", "skip":
		step := parseWizardStep(partAt(parts, 1))
		s.respondWizardStep(ctx, client, i, step, discordgo.InteractionResponseUpdateMessage)

	case "mod_ch":
		if len(data.Values) > 0 && strings.TrimSpace(data.Values[0]) != "" {
			if !s.mutateGuildSettings(ctx, client, i, func(cfg *store.GuildSettings) {
				cfg.ModlogChannelID = strings.TrimSpace(data.Values[0])
			}) {
				return
			}
		}
		s.respondWizardStep(ctx, client, i, 1, discordgo.InteractionResponseUpdateMessage)

	case "onb_ch":
		if len(data.Values) > 0 && strings.TrimSpace(data.Values[0]) != "" {
			if !s.mutateGuildSettings(ctx, client, i, func(cfg *store.GuildSettings) {
				cfg.WelcomeChannelID = strings.TrimSpace(data.Values[0])
			}) {
				return
			}
		}
		s.respondWizardStep(ctx, client, i, 2, discordgo.InteractionResponseUpdateMessage)

	case "onb_role":
		if len(data.Values) > 0 && strings.TrimSpace(data.Values[0]) != "" {
			roleID := strings.TrimSpace(data.Values[0])
			if err := bot.ValidateAssignableRole(client, i.GuildID, bot.InvokerID(i), roleID); err != nil {
				bot.ReplyEphemeral(client, i.Interaction, err.Error())
				return
			}
			if !s.mutateGuildSettings(ctx, client, i, func(cfg *store.GuildSettings) {
				cfg.AutoroleID = roleID
			}) {
				return
			}
		}
		s.respondWizardStep(ctx, client, i, 2, discordgo.InteractionResponseUpdateMessage)

	case "welcome_modal":
		s.openWelcomeMsgModal(ctx, client, i, setupWizModalPrefix+"welcome_msg")

	case "app_modal":
		s.openAppearanceModal(ctx, client, i, setupWizModalPrefix+"appearance")

	case "prof_modal":
		s.openProfileModal(ctx, client, i, setupWizModalPrefix+"profile")

	case "log_ch":
		if s.logs == nil {
			bot.ReplyEphemeral(client, i.Interaction, "Event logging is not configured.")
			return
		}
		if len(data.Values) > 0 && strings.TrimSpace(data.Values[0]) != "" {
			chID := strings.TrimSpace(data.Values[0])
			if err := s.logs.SetSingleChannel(ctx, i.GuildID, chID); err != nil {
				bot.ReplyEphemeral(client, i.Interaction, "Failed to save logging settings.")
				return
			}
		}
		s.respondWizardStep(ctx, client, i, 4, discordgo.InteractionResponseUpdateMessage)

	case "finish":
		s.respondWizardFinish(ctx, client, i)

	default:
		bot.ReplyEphemeral(client, i.Interaction, "Unknown setup wizard action.")
	}
}

// HandleWizardModal handles modal submissions prefixed with "setup_wiz_modal:".
func (s *Service) HandleWizardModal(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
	if i == nil || i.Interaction == nil || i.GuildID == "" {
		return
	}
	if !bot.HasPermission(i.Member, discordgo.PermissionManageGuild) {
		bot.ReplyEphemeral(client, i.Interaction, "You do not have permission to manage server settings.")
		return
	}

	data, ok := modalData(i)
	if !ok {
		return
	}

	fields := modalFieldValues(data.Components)
	modalName := strings.TrimPrefix(data.CustomID, setupWizModalPrefix)

	switch modalName {
	case "welcome_msg":
		if !s.applyWelcomeMsgModal(ctx, client, i, fields) {
			return
		}
		s.respondWizardStep(ctx, client, i, 2, discordgo.InteractionResponseUpdateMessage)

	case "appearance":
		if !s.applyAppearanceModal(ctx, client, i, fields) {
			return
		}
		s.respondWizardStep(ctx, client, i, 3, discordgo.InteractionResponseUpdateMessage)

	case "profile":
		if !s.applyProfileModal(ctx, client, i, fields) {
			return
		}
		s.respondWizardStep(ctx, client, i, 3, discordgo.InteractionResponseUpdateMessage)

	default:
		bot.ReplyEphemeral(client, i.Interaction, "Unknown setup wizard modal.")
	}
}

func (s *Service) respondWizardStep(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate, step int, respType discordgo.InteractionResponseType) {
	cfg, err := s.guilds.Get(ctx, i.GuildID)
	if err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to load server settings.")
		return
	}

	var logCfgPtr *store.LogSettings
	if s.logs != nil {
		if logCfg, err := s.logs.Get(ctx, i.GuildID); err == nil {
			logCfgPtr = &logCfg
		}
	}

	var embed *discordgo.MessageEmbed
	var components []discordgo.MessageComponent

	switch step {
	case 2:
		embed, components = s.buildWizardStep2(cfg)
	case 3:
		embed, components = s.buildWizardStep3(cfg)
	case 4:
		embed, components = s.buildWizardStep4(cfg, logCfgPtr)
	default:
		embed, components = s.buildWizardStep1(cfg)
	}

	bot.ApplyGuildTheme(embed, cfg.EmbedColor, cfg.EmbedFooter, bot.DefaultEmbedColor)
	sanitizeEmbedBounds(embed)

	err = client.InteractionRespond(i.Interaction, &discordgo.InteractionResponse{
		Type: respType,
		Data: &discordgo.InteractionResponseData{
			Embeds:     []*discordgo.MessageEmbed{embed},
			Components: components,
			Flags:      discordgo.MessageFlagsEphemeral,
		},
	})
	if err != nil {
		slog.Error("failed to send setup wizard response", "guild_id", i.GuildID, "step", step, "error", err)
	}
}

func (s *Service) respondWizardFinish(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
	cfg, err := s.guilds.Get(ctx, i.GuildID)
	if err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to load server settings.")
		return
	}

	var logCfgPtr *store.LogSettings
	if s.logs != nil {
		if logCfg, err := s.logs.Get(ctx, i.GuildID); err == nil {
			logCfgPtr = &logCfg
		}
	}

	embed, components := s.buildWizardSummary(cfg, logCfgPtr)
	bot.ApplyGuildTheme(embed, cfg.EmbedColor, cfg.EmbedFooter, bot.DefaultEmbedColor)
	sanitizeEmbedBounds(embed)

	err = client.InteractionRespond(i.Interaction, &discordgo.InteractionResponse{
		Type: discordgo.InteractionResponseUpdateMessage,
		Data: &discordgo.InteractionResponseData{
			Embeds:     []*discordgo.MessageEmbed{embed},
			Components: components,
			Flags:      discordgo.MessageFlagsEphemeral,
		},
	})
	if err != nil {
		slog.Error("failed to send setup wizard summary", "guild_id", i.GuildID, "error", err)
	}
}

func wizardProgressBar(step int) string {
	if step < 1 {
		step = 1
	}
	if step > totalWizardSteps {
		step = totalWizardSteps
	}
	filled := strings.Repeat("█", step*2)
	empty := strings.Repeat("░", (totalWizardSteps-step)*2)
	return fmt.Sprintf("`[%s%s]` Step %d/%d", filled, empty, step, totalWizardSteps)
}

func (s *Service) buildWizardStep1(cfg store.GuildSettings) (*discordgo.MessageEmbed, []discordgo.MessageComponent) {
	modStatus := "⚪ Not set"
	if cfg.ModlogChannelID != "" {
		modStatus = fmt.Sprintf("🟢 <#%s>", cfg.ModlogChannelID)
	}

	embed := &discordgo.MessageEmbed{
		Title:       fmt.Sprintf("%s Setup Wizard [1/4] — Moderation & Modlog", s.botName),
		Description: wizardProgressBar(1) + "\n\nChoose the default channel where moderation actions (bans, kicks, timeouts, warnings) will be logged.",
		Fields: []*discordgo.MessageEmbedField{
			{Name: "Modlog Channel", Value: modStatus, Inline: false},
		},
	}

	components := []discordgo.MessageComponent{
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.SelectMenu{
					MenuType:     discordgo.ChannelSelectMenu,
					CustomID:     setupWizPrefix + "mod_ch",
					Placeholder:  "Select moderation log channel",
					ChannelTypes: []discordgo.ChannelType{discordgo.ChannelTypeGuildText},
				},
			},
		},
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.Button{Label: "Next", Style: discordgo.PrimaryButton, CustomID: setupWizPrefix + "step:2"},
				discordgo.Button{Label: "Skip", Style: discordgo.SecondaryButton, CustomID: setupWizPrefix + "skip:2"},
			},
		},
	}
	return embed, components
}

func (s *Service) buildWizardStep2(cfg store.GuildSettings) (*discordgo.MessageEmbed, []discordgo.MessageComponent) {
	chStatus := "⚪ Not set"
	if cfg.WelcomeChannelID != "" {
		chStatus = fmt.Sprintf("🟢 <#%s>", cfg.WelcomeChannelID)
	}
	roleStatus := "⚪ Not set"
	if cfg.AutoroleID != "" {
		roleStatus = fmt.Sprintf("🟢 <@&%s>", cfg.AutoroleID)
	}
	msgStatus := "⚪ Not set"
	if cfg.WelcomeMessage != "" {
		msgStatus = fmt.Sprintf("🟢 %s", truncateSummary(cfg.WelcomeMessage, 200))
	}

	embed := &discordgo.MessageEmbed{
		Title:       fmt.Sprintf("%s Setup Wizard [2/4] — Onboarding", s.botName),
		Description: wizardProgressBar(2) + "\n\nConfigure welcome messages and automatic role assignment for new members.",
		Fields: []*discordgo.MessageEmbedField{
			{Name: "Welcome Channel", Value: chStatus, Inline: true},
			{Name: "Autorole", Value: roleStatus, Inline: true},
			{Name: "Welcome Message", Value: msgStatus, Inline: false},
		},
	}

	components := []discordgo.MessageComponent{
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.SelectMenu{
					MenuType:     discordgo.ChannelSelectMenu,
					CustomID:     setupWizPrefix + "onb_ch",
					Placeholder:  "Select welcome channel",
					ChannelTypes: []discordgo.ChannelType{discordgo.ChannelTypeGuildText},
				},
			},
		},
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.SelectMenu{
					MenuType:    discordgo.RoleSelectMenu,
					CustomID:    setupWizPrefix + "onb_role",
					Placeholder: "Select autorole for new members",
				},
			},
		},
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.Button{Label: "Edit Welcome Message", Style: discordgo.PrimaryButton, CustomID: setupWizPrefix + "welcome_modal"},
				discordgo.Button{Label: "Back", Style: discordgo.SecondaryButton, CustomID: setupWizPrefix + "step:1"},
				discordgo.Button{Label: "Next", Style: discordgo.PrimaryButton, CustomID: setupWizPrefix + "step:3"},
				discordgo.Button{Label: "Skip", Style: discordgo.SecondaryButton, CustomID: setupWizPrefix + "skip:3"},
			},
		},
	}
	return embed, components
}

func (s *Service) buildWizardStep3(cfg store.GuildSettings) (*discordgo.MessageEmbed, []discordgo.MessageComponent) {
	colorStatus := "⚪ Default (`#5865F2`)"
	if cfg.EmbedColor != "" {
		colorStatus = fmt.Sprintf("🟢 `%s`", cfg.EmbedColor)
	}
	footerStatus := "⚪ Not set"
	if cfg.EmbedFooter != "" {
		footerStatus = fmt.Sprintf("🟢 %s", truncateSummary(cfg.EmbedFooter, 60))
	}
	nickStatus := fmt.Sprintf("⚪ Default (%s)", s.botName)
	if cfg.BotNickname != "" {
		nickStatus = fmt.Sprintf("🟢 **%s**", cfg.BotNickname)
	}

	embed := &discordgo.MessageEmbed{
		Title:       fmt.Sprintf("%s Setup Wizard [3/4] — Appearance & Bot Profile", s.botName),
		Description: wizardProgressBar(3) + "\n\nCustomize embed theme colors, titles, and the bot's server nickname.",
		Fields: []*discordgo.MessageEmbedField{
			{Name: "Embed Color", Value: colorStatus, Inline: true},
			{Name: "Embed Footer", Value: footerStatus, Inline: true},
			{Name: "Server Nickname", Value: nickStatus, Inline: true},
		},
	}

	components := []discordgo.MessageComponent{
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.Button{Label: "Edit Theme & Titles", Style: discordgo.PrimaryButton, CustomID: setupWizPrefix + "app_modal"},
				discordgo.Button{Label: "Edit Bot Nickname", Style: discordgo.PrimaryButton, CustomID: setupWizPrefix + "prof_modal"},
			},
		},
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.Button{Label: "Back", Style: discordgo.SecondaryButton, CustomID: setupWizPrefix + "step:2"},
				discordgo.Button{Label: "Next", Style: discordgo.PrimaryButton, CustomID: setupWizPrefix + "step:4"},
				discordgo.Button{Label: "Skip", Style: discordgo.SecondaryButton, CustomID: setupWizPrefix + "skip:4"},
			},
		},
	}
	return embed, components
}

func (s *Service) buildWizardStep4(cfg store.GuildSettings, logCfg *store.LogSettings) (*discordgo.MessageEmbed, []discordgo.MessageComponent) {
	logStatus := "⚪ Not configured"
	if logCfg != nil {
		if logCfg.SingleChannelID != "" {
			logStatus = fmt.Sprintf("🟢 <#%s> (`%s`)", logCfg.SingleChannelID, logCfg.RoutingMode)
		} else if cfg.ModlogChannelID != "" {
			logStatus = fmt.Sprintf("🟢 <#%s> (modlog fallback)", cfg.ModlogChannelID)
		} else {
			logStatus = fmt.Sprintf("⚪ No channel set (`%s`)", logCfg.RoutingMode)
		}
	}

	embed := &discordgo.MessageEmbed{
		Title:       fmt.Sprintf("%s Setup Wizard [4/4] — Event Logging", s.botName),
		Description: wizardProgressBar(4) + "\n\nSelect a primary channel for server event logging, or finish now and fine-tune routing later in `/settings`.",
		Fields: []*discordgo.MessageEmbedField{
			{Name: "Event Logging Channel", Value: logStatus, Inline: false},
		},
	}

	var components []discordgo.MessageComponent
	if s.logs != nil {
		components = append(components, discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.SelectMenu{
					MenuType:     discordgo.ChannelSelectMenu,
					CustomID:     setupWizPrefix + "log_ch",
					Placeholder:  "Select primary event logging channel",
					ChannelTypes: []discordgo.ChannelType{discordgo.ChannelTypeGuildText},
				},
			},
		})
	}
	components = append(components, discordgo.ActionsRow{
		Components: []discordgo.MessageComponent{
			discordgo.Button{Label: "Back", Style: discordgo.SecondaryButton, CustomID: setupWizPrefix + "step:3"},
			discordgo.Button{Label: "Finish", Style: discordgo.SuccessButton, CustomID: setupWizPrefix + "finish"},
		},
	})
	return embed, components
}

func (s *Service) buildWizardSummary(cfg store.GuildSettings, logCfg *store.LogSettings) (*discordgo.MessageEmbed, []discordgo.MessageComponent) {
	ch := func(id string) string {
		if id == "" {
			return "⚪ Not set"
		}
		return fmt.Sprintf("🟢 <#%s>", id)
	}
	role := func(id string) string {
		if id == "" {
			return "⚪ Not set"
		}
		return fmt.Sprintf("🟢 <@&%s>", id)
	}
	text := func(v, fallback string) string {
		if v == "" {
			return "⚪ " + fallback
		}
		return "🟢 " + v
	}

	fields := []*discordgo.MessageEmbedField{
		{Name: "Moderation", Value: "Modlog: " + ch(cfg.ModlogChannelID), Inline: true},
		{Name: "Bot Profile", Value: "Nickname: " + text(cfg.BotNickname, s.botName+" (default)"), Inline: true},
		{Name: "Appearance", Value: fmt.Sprintf("Color: %s\nFooter: %s", text(cfg.EmbedColor, "#5865F2 (default)"), text(truncateSummary(cfg.EmbedFooter, 60), "Not set")), Inline: true},
		{Name: "Onboarding", Value: fmt.Sprintf("Channel: %s\nAutorole: %s\nMessage: %s", ch(cfg.WelcomeChannelID), role(cfg.AutoroleID), text(truncateSummary(cfg.WelcomeMessage, 120), "Not set")), Inline: false},
	}

	if logCfg != nil {
		logCh := "⚪ Not set"
		if logCfg.SingleChannelID != "" {
			logCh = fmt.Sprintf("🟢 <#%s>", logCfg.SingleChannelID)
		} else if cfg.ModlogChannelID != "" {
			logCh = fmt.Sprintf("🟢 <#%s> (modlog fallback)", cfg.ModlogChannelID)
		}
		fields = append(fields, &discordgo.MessageEmbedField{
			Name:   "Event Logging",
			Value:  fmt.Sprintf("Routing: `%s`\nPrimary Channel: %s", logCfg.RoutingMode, logCh),
			Inline: false,
		})
	}

	embed := &discordgo.MessageEmbed{
		Title:       fmt.Sprintf("%s Setup Complete", s.botName),
		Description: "Your server configuration has been saved. You can adjust any setting at any time using `/settings`.",
		Fields:      fields,
	}

	components := []discordgo.MessageComponent{
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.Button{Label: "Open /settings", Style: discordgo.PrimaryButton, CustomID: settingsUIPrefix + "nav:overview"},
			},
		},
	}
	return embed, components
}

func parseWizardStep(raw string) int {
	n, err := strconv.Atoi(strings.TrimSpace(raw))
	if err != nil || n < 1 || n > totalWizardSteps {
		return 1
	}
	return n
}
