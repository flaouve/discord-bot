package setup

import (
	"context"
	"fmt"
	"log/slog"
	"strings"

	"github.com/bwmarrin/discordgo"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/store"
)

const (
	settingsUIPrefix    = "settings_ui:"
	settingsModalPrefix = "settings_modal:"
)

// HandleSettings opens the interactive /settings dashboard at the requested section (default: overview).
func (s *Service) HandleSettings(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
	if i == nil || i.Interaction == nil || i.GuildID == "" {
		return
	}
	if !bot.HasPermission(i.Member, discordgo.PermissionManageGuild) {
		bot.ReplyEphemeral(client, i.Interaction, "You do not have permission to manage server settings.")
		return
	}
	data, ok := commandData(i)
	if !ok {
		return
	}

	section := "overview"
	if sec, ok := stringOption(optionMap(data.Options), "section"); ok && strings.TrimSpace(sec) != "" {
		section = strings.ToLower(strings.TrimSpace(sec))
	}

	if section == "logging" {
		s.openLogPanel(ctx, client, i, discordgo.InteractionResponseChannelMessageWithSource)
		return
	}
	if !isValidSettingsSection(section) {
		bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Unknown settings section %q.", section))
		return
	}

	s.respondSettingsSection(ctx, client, i, section, discordgo.InteractionResponseChannelMessageWithSource)
}

// HandleSettingsComponent handles interactive component callbacks prefixed with "settings_ui:".
func (s *Service) HandleSettingsComponent(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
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

	trimmed := strings.TrimPrefix(data.CustomID, settingsUIPrefix)
	parts := strings.Split(trimmed, ":")
	action := partAt(parts, 0)

	switch action {
	case "nav":
		section := partAt(parts, 1)
		if section == "logging" {
			s.openLogPanel(ctx, client, i, discordgo.InteractionResponseUpdateMessage)
			return
		}
		if !isValidSettingsSection(section) {
			bot.ReplyEphemeral(client, i.Interaction, "Unknown settings section.")
			return
		}
		s.respondSettingsSection(ctx, client, i, section, discordgo.InteractionResponseUpdateMessage)

	case "mod_ch":
		if len(data.Values) > 0 && strings.TrimSpace(data.Values[0]) != "" {
			if !s.mutateGuildSettings(ctx, client, i, func(cfg *store.GuildSettings) {
				cfg.ModlogChannelID = strings.TrimSpace(data.Values[0])
			}) {
				return
			}
		}
		s.respondSettingsSection(ctx, client, i, "moderation", discordgo.InteractionResponseUpdateMessage)

	case "mod_clear":
		if !s.mutateGuildSettings(ctx, client, i, func(cfg *store.GuildSettings) {
			cfg.ModlogChannelID = ""
		}) {
			return
		}
		s.respondSettingsSection(ctx, client, i, "moderation", discordgo.InteractionResponseUpdateMessage)

	case "onb_ch":
		if len(data.Values) > 0 && strings.TrimSpace(data.Values[0]) != "" {
			if !s.mutateGuildSettings(ctx, client, i, func(cfg *store.GuildSettings) {
				cfg.WelcomeChannelID = strings.TrimSpace(data.Values[0])
			}) {
				return
			}
		}
		s.respondSettingsSection(ctx, client, i, "onboarding", discordgo.InteractionResponseUpdateMessage)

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
		s.respondSettingsSection(ctx, client, i, "onboarding", discordgo.InteractionResponseUpdateMessage)

	case "onb_clear_ch":
		if !s.mutateGuildSettings(ctx, client, i, func(cfg *store.GuildSettings) {
			cfg.WelcomeChannelID = ""
		}) {
			return
		}
		s.respondSettingsSection(ctx, client, i, "onboarding", discordgo.InteractionResponseUpdateMessage)

	case "onb_clear_msg":
		if !s.mutateGuildSettings(ctx, client, i, func(cfg *store.GuildSettings) {
			cfg.WelcomeMessage = ""
		}) {
			return
		}
		s.respondSettingsSection(ctx, client, i, "onboarding", discordgo.InteractionResponseUpdateMessage)

	case "onb_clear_role":
		if !s.mutateGuildSettings(ctx, client, i, func(cfg *store.GuildSettings) {
			cfg.AutoroleID = ""
		}) {
			return
		}
		s.respondSettingsSection(ctx, client, i, "onboarding", discordgo.InteractionResponseUpdateMessage)

	case "onb_msg_modal":
		s.openWelcomeMsgModal(ctx, client, i, settingsModalPrefix+"welcome_msg")

	case "app_modal":
		s.openAppearanceModal(ctx, client, i, settingsModalPrefix+"appearance")

	case "app_reset":
		if !s.mutateGuildSettings(ctx, client, i, func(cfg *store.GuildSettings) {
			cfg.EmbedColor = ""
			cfg.EmbedFooter = ""
			cfg.WelcomeTitle = ""
			cfg.RulesTitle = ""
			cfg.ModlogTitle = ""
		}) {
			return
		}
		s.respondSettingsSection(ctx, client, i, "appearance", discordgo.InteractionResponseUpdateMessage)

	case "prof_modal":
		s.openProfileModal(ctx, client, i, settingsModalPrefix+"profile")

	case "prof_reset":
		if err := client.GuildMemberNickname(i.GuildID, "@me", ""); err != nil {
			bot.ReplyEphemeral(client, i.Interaction, "Failed to reset bot server nickname: "+err.Error())
			return
		}
		if !s.mutateGuildSettings(ctx, client, i, func(cfg *store.GuildSettings) {
			cfg.BotNickname = ""
		}) {
			return
		}
		s.respondSettingsSection(ctx, client, i, "profile", discordgo.InteractionResponseUpdateMessage)

	default:
		bot.ReplyEphemeral(client, i.Interaction, "Unknown settings action.")
	}
}

// HandleSettingsModal handles modal submissions prefixed with "settings_modal:".
func (s *Service) HandleSettingsModal(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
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
	modalName := strings.TrimPrefix(data.CustomID, settingsModalPrefix)

	switch modalName {
	case "welcome_msg":
		if !s.applyWelcomeMsgModal(ctx, client, i, fields) {
			return
		}
		s.respondSettingsSection(ctx, client, i, "onboarding", discordgo.InteractionResponseUpdateMessage)

	case "appearance":
		if !s.applyAppearanceModal(ctx, client, i, fields) {
			return
		}
		s.respondSettingsSection(ctx, client, i, "appearance", discordgo.InteractionResponseUpdateMessage)

	case "profile":
		if !s.applyProfileModal(ctx, client, i, fields) {
			return
		}
		s.respondSettingsSection(ctx, client, i, "profile", discordgo.InteractionResponseUpdateMessage)

	default:
		bot.ReplyEphemeral(client, i.Interaction, "Unknown settings modal.")
	}
}

func (s *Service) openWelcomeMsgModal(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate, customID string) {
	cfg, err := s.guilds.Get(ctx, i.GuildID)
	if err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to load server settings.")
		return
	}
	s.respondModal(client, i, customID, "Edit Welcome Message", []discordgo.MessageComponent{
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.TextInput{
					CustomID:    "welcome_message",
					Label:       "Welcome Message ({user}, {server})",
					Style:       discordgo.TextInputParagraph,
					Placeholder: "Welcome {user} to {server}!",
					Value:       cfg.WelcomeMessage,
					Required:    false,
					MaxLength:   1000,
				},
			},
		},
	})
}

func (s *Service) openAppearanceModal(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate, customID string) {
	cfg, err := s.guilds.Get(ctx, i.GuildID)
	if err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to load server settings.")
		return
	}
	s.respondModal(client, i, customID, "Edit Theme & Titles", []discordgo.MessageComponent{
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.TextInput{
					CustomID:    "color",
					Label:       "Embed Color (Hex, e.g. #FF5733)",
					Style:       discordgo.TextInputShort,
					Placeholder: "#5865F2",
					Value:       cfg.EmbedColor,
					Required:    false,
					MaxLength:   16,
				},
			},
		},
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.TextInput{
					CustomID:    "footer",
					Label:       "Embed Footer Text",
					Style:       discordgo.TextInputShort,
					Placeholder: "Leave empty to clear",
					Value:       cfg.EmbedFooter,
					Required:    false,
					MaxLength:   256,
				},
			},
		},
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.TextInput{
					CustomID:    "welcome_title",
					Label:       "Welcome Embed Title",
					Style:       discordgo.TextInputShort,
					Placeholder: "Welcome!",
					Value:       cfg.WelcomeTitle,
					Required:    false,
					MaxLength:   128,
				},
			},
		},
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.TextInput{
					CustomID:    "rules_title",
					Label:       "Rules Embed Title",
					Style:       discordgo.TextInputShort,
					Placeholder: "Server Rules",
					Value:       cfg.RulesTitle,
					Required:    false,
					MaxLength:   128,
				},
			},
		},
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.TextInput{
					CustomID:    "modlog_title",
					Label:       "Modlog Title ({action})",
					Style:       discordgo.TextInputShort,
					Placeholder: "Moderation: {action}",
					Value:       cfg.ModlogTitle,
					Required:    false,
					MaxLength:   128,
				},
			},
		},
	})
}

func (s *Service) openProfileModal(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate, customID string) {
	cfg, err := s.guilds.Get(ctx, i.GuildID)
	if err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to load server settings.")
		return
	}
	s.respondModal(client, i, customID, "Edit Bot Nickname", []discordgo.MessageComponent{
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.TextInput{
					CustomID:    "nickname",
					Label:       "Bot Nickname (leave empty to reset)",
					Style:       discordgo.TextInputShort,
					Placeholder: s.botName,
					Value:       cfg.BotNickname,
					Required:    false,
					MaxLength:   32,
				},
			},
		},
	})
}

func (s *Service) applyWelcomeMsgModal(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate, fields map[string]string) bool {
	msg := strings.TrimSpace(fields["welcome_message"])
	return s.mutateGuildSettings(ctx, client, i, func(cfg *store.GuildSettings) {
		cfg.WelcomeMessage = msg
	})
}

func (s *Service) applyAppearanceModal(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate, fields map[string]string) bool {
	color := strings.TrimSpace(fields["color"])
	if color != "" {
		if _, err := bot.ParseHexColor(color, bot.DefaultEmbedColor); err != nil {
			bot.ReplyEphemeral(client, i.Interaction, err.Error())
			return false
		}
		if !strings.HasPrefix(color, "#") {
			color = "#" + color
		}
		color = strings.ToUpper(color)
	}
	return s.mutateGuildSettings(ctx, client, i, func(cfg *store.GuildSettings) {
		cfg.EmbedColor = color
		cfg.EmbedFooter = strings.TrimSpace(fields["footer"])
		cfg.WelcomeTitle = strings.TrimSpace(fields["welcome_title"])
		cfg.RulesTitle = strings.TrimSpace(fields["rules_title"])
		cfg.ModlogTitle = strings.TrimSpace(fields["modlog_title"])
	})
}

func (s *Service) applyProfileModal(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate, fields map[string]string) bool {
	nick := strings.TrimSpace(fields["nickname"])
	if err := client.GuildMemberNickname(i.GuildID, "@me", nick); err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to update bot server profile: "+err.Error())
		return false
	}
	return s.mutateGuildSettings(ctx, client, i, func(cfg *store.GuildSettings) {
		cfg.BotNickname = nick
	})
}

func (s *Service) mutateGuildSettings(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate, fn func(*store.GuildSettings)) bool {
	cfg, err := s.guilds.Get(ctx, i.GuildID)
	if err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to load server settings.")
		return false
	}
	fn(&cfg)
	if err := s.guilds.Upsert(ctx, cfg); err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to save server settings.")
		return false
	}
	return true
}

func (s *Service) respondModal(client bot.DiscordClient, i *discordgo.InteractionCreate, customID, title string, components []discordgo.MessageComponent) {
	if client == nil || i == nil || i.Interaction == nil {
		return
	}
	err := client.InteractionRespond(i.Interaction, &discordgo.InteractionResponse{
		Type: discordgo.InteractionResponseModal,
		Data: &discordgo.InteractionResponseData{
			CustomID:   customID,
			Title:      title,
			Components: components,
		},
	})
	if err != nil {
		slog.Error("failed to send modal response", "guild_id", i.GuildID, "custom_id", customID, "error", err)
	}
}

func (s *Service) respondSettingsSection(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate, section string, respType discordgo.InteractionResponseType) {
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

	switch section {
	case "moderation":
		embed, components = s.buildSettingsModeration(cfg)
	case "onboarding":
		embed, components = s.buildSettingsOnboarding(cfg)
	case "appearance":
		embed, components = s.buildSettingsAppearance(cfg)
	case "profile":
		embed, components = s.buildSettingsProfile(cfg)
	default:
		embed, components = s.buildSettingsOverview(client, i.GuildID, cfg, logCfgPtr)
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
		slog.Error("failed to send settings dashboard response", "guild_id", i.GuildID, "section", section, "error", err)
	}
}

func (s *Service) buildSettingsOverview(client bot.DiscordClient, guildID string, cfg store.GuildSettings, logCfg *store.LogSettings) (*discordgo.MessageEmbed, []discordgo.MessageComponent) {
	guildName := ""
	if client != nil {
		guildName = client.GuildName(guildID)
	}
	desc := fmt.Sprintf("Select a category below to configure **%s** for this server.", s.botName)
	if guildName != "" {
		desc = fmt.Sprintf("**Server:** %s\n%s", guildName, desc)
	}

	modStatus := "⚪ Not set"
	if cfg.ModlogChannelID != "" {
		modStatus = fmt.Sprintf("🟢 <#%s>", cfg.ModlogChannelID)
	}

	welCh := "⚪ Not set"
	if cfg.WelcomeChannelID != "" {
		welCh = fmt.Sprintf("🟢 <#%s>", cfg.WelcomeChannelID)
	}
	welMsg := "⚪ Not set"
	if cfg.WelcomeMessage != "" {
		welMsg = "🟢 Custom message set"
	}
	autoRole := "⚪ Not set"
	if cfg.AutoroleID != "" {
		autoRole = fmt.Sprintf("🟢 <@&%s>", cfg.AutoroleID)
	}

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

	fields := []*discordgo.MessageEmbedField{
		{
			Name:   "Moderation",
			Value:  fmt.Sprintf("Modlog Channel: %s", modStatus),
			Inline: true,
		},
		{
			Name:   "Bot Profile",
			Value:  fmt.Sprintf("Nickname: %s", nickStatus),
			Inline: true,
		},
		{
			Name:   "Appearance & Theme",
			Value:  fmt.Sprintf("Color: %s\nFooter: %s", colorStatus, footerStatus),
			Inline: true,
		},
		{
			Name:   "Onboarding",
			Value:  fmt.Sprintf("Channel: %s\nMessage: %s\nAutorole: %s", welCh, welMsg, autoRole),
			Inline: false,
		},
	}

	if logCfg != nil {
		enabledCats := 0
		for _, cat := range store.AllCategories() {
			if categoryEffectiveEnabled(*logCfg, cat) {
				enabledCats++
			}
		}
		logCh := "⚪ Not set"
		if logCfg.SingleChannelID != "" {
			logCh = fmt.Sprintf("🟢 <#%s>", logCfg.SingleChannelID)
		} else if cfg.ModlogChannelID != "" {
			logCh = fmt.Sprintf("🟢 <#%s> (modlog fallback)", cfg.ModlogChannelID)
		}
		fields = append(fields, &discordgo.MessageEmbedField{
			Name:   "Event Logging",
			Value:  fmt.Sprintf("Routing: `%s` | Categories: **%d/%d** ON\nPrimary Channel: %s", logCfg.RoutingMode, enabledCats, len(store.AllCategories()), logCh),
			Inline: false,
		})
	}

	embed := &discordgo.MessageEmbed{
		Title:       fmt.Sprintf("%s Settings — Overview", s.botName),
		Description: desc,
		Fields:      fields,
	}

	components := []discordgo.MessageComponent{
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.Button{Label: "Moderation", Style: discordgo.PrimaryButton, CustomID: settingsUIPrefix + "nav:moderation"},
				discordgo.Button{Label: "Onboarding", Style: discordgo.PrimaryButton, CustomID: settingsUIPrefix + "nav:onboarding"},
				discordgo.Button{Label: "Appearance", Style: discordgo.PrimaryButton, CustomID: settingsUIPrefix + "nav:appearance"},
				discordgo.Button{Label: "Bot Profile", Style: discordgo.PrimaryButton, CustomID: settingsUIPrefix + "nav:profile"},
				discordgo.Button{Label: "Event Logging", Style: discordgo.PrimaryButton, CustomID: settingsUIPrefix + "nav:logging"},
			},
		},
	}
	return embed, components
}

func (s *Service) buildSettingsModeration(cfg store.GuildSettings) (*discordgo.MessageEmbed, []discordgo.MessageComponent) {
	chStatus := "⚪ Not set"
	if cfg.ModlogChannelID != "" {
		chStatus = fmt.Sprintf("🟢 <#%s>", cfg.ModlogChannelID)
	}

	embed := &discordgo.MessageEmbed{
		Title:       fmt.Sprintf("%s Settings — Moderation", s.botName),
		Description: "Configure the default moderation audit-log channel. For per-event or per-category log routing, use **Event Logging**.",
		Fields: []*discordgo.MessageEmbedField{
			{
				Name:   "Modlog Channel",
				Value:  chStatus,
				Inline: false,
			},
		},
	}

	components := []discordgo.MessageComponent{
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.SelectMenu{
					MenuType:     discordgo.ChannelSelectMenu,
					CustomID:     settingsUIPrefix + "mod_ch",
					Placeholder:  "Select moderation log channel",
					ChannelTypes: []discordgo.ChannelType{discordgo.ChannelTypeGuildText},
				},
			},
		},
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.Button{Label: "Clear Modlog Channel", Style: discordgo.DangerButton, CustomID: settingsUIPrefix + "mod_clear"},
				discordgo.Button{Label: "Back to Overview", Style: discordgo.SecondaryButton, CustomID: settingsUIPrefix + "nav:overview"},
			},
		},
	}
	return embed, components
}

func (s *Service) buildSettingsOnboarding(cfg store.GuildSettings) (*discordgo.MessageEmbed, []discordgo.MessageComponent) {
	chStatus := "⚪ Not set"
	if cfg.WelcomeChannelID != "" {
		chStatus = fmt.Sprintf("🟢 <#%s>", cfg.WelcomeChannelID)
	}
	msgStatus := "⚪ Not set"
	if cfg.WelcomeMessage != "" {
		msgStatus = fmt.Sprintf("🟢 %s", truncateSummary(cfg.WelcomeMessage, 200))
	}
	roleStatus := "⚪ Not set"
	if cfg.AutoroleID != "" {
		roleStatus = fmt.Sprintf("🟢 <@&%s>", cfg.AutoroleID)
	}

	embed := &discordgo.MessageEmbed{
		Title:       fmt.Sprintf("%s Settings — Onboarding", s.botName),
		Description: "Configure welcome messages and automatic role assignment for new members.",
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
					CustomID:     settingsUIPrefix + "onb_ch",
					Placeholder:  "Select welcome channel",
					ChannelTypes: []discordgo.ChannelType{discordgo.ChannelTypeGuildText},
				},
			},
		},
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.SelectMenu{
					MenuType:    discordgo.RoleSelectMenu,
					CustomID:    settingsUIPrefix + "onb_role",
					Placeholder: "Select autorole for new members",
				},
			},
		},
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.Button{Label: "Edit Welcome Message", Style: discordgo.PrimaryButton, CustomID: settingsUIPrefix + "onb_msg_modal"},
				discordgo.Button{Label: "Clear Channel", Style: discordgo.DangerButton, CustomID: settingsUIPrefix + "onb_clear_ch"},
				discordgo.Button{Label: "Clear Message", Style: discordgo.DangerButton, CustomID: settingsUIPrefix + "onb_clear_msg"},
				discordgo.Button{Label: "Clear Autorole", Style: discordgo.DangerButton, CustomID: settingsUIPrefix + "onb_clear_role"},
				discordgo.Button{Label: "Back to Overview", Style: discordgo.SecondaryButton, CustomID: settingsUIPrefix + "nav:overview"},
			},
		},
	}
	return embed, components
}

func (s *Service) buildSettingsAppearance(cfg store.GuildSettings) (*discordgo.MessageEmbed, []discordgo.MessageComponent) {
	val := func(v, fallback string) string {
		if v == "" {
			return "⚪ " + fallback
		}
		return "🟢 " + v
	}

	embed := &discordgo.MessageEmbed{
		Title:       fmt.Sprintf("%s Settings — Appearance & Theme", s.botName),
		Description: "Customize the embed color, footer, and localized titles used across bot responses.",
		Fields: []*discordgo.MessageEmbedField{
			{Name: "Embed Color", Value: val(cfg.EmbedColor, "#5865F2 (default)"), Inline: true},
			{Name: "Embed Footer", Value: val(cfg.EmbedFooter, "Not set"), Inline: true},
			{Name: "Welcome Title", Value: val(cfg.WelcomeTitle, "Welcome! (default)"), Inline: false},
			{Name: "Rules Title", Value: val(cfg.RulesTitle, "Server Rules (default)"), Inline: true},
			{Name: "Modlog Title", Value: val(cfg.ModlogTitle, "Moderation: {action} (default)"), Inline: true},
		},
	}

	components := []discordgo.MessageComponent{
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.Button{Label: "Edit Theme & Titles", Style: discordgo.PrimaryButton, CustomID: settingsUIPrefix + "app_modal"},
				discordgo.Button{Label: "Reset Theme", Style: discordgo.DangerButton, CustomID: settingsUIPrefix + "app_reset"},
				discordgo.Button{Label: "Back to Overview", Style: discordgo.SecondaryButton, CustomID: settingsUIPrefix + "nav:overview"},
			},
		},
	}
	return embed, components
}

func (s *Service) buildSettingsProfile(cfg store.GuildSettings) (*discordgo.MessageEmbed, []discordgo.MessageComponent) {
	nickStatus := fmt.Sprintf("⚪ Default (%s)", s.botName)
	if cfg.BotNickname != "" {
		nickStatus = fmt.Sprintf("🟢 **%s**", cfg.BotNickname)
	}

	embed := &discordgo.MessageEmbed{
		Title:       fmt.Sprintf("%s Settings — Bot Profile", s.botName),
		Description: fmt.Sprintf("Customize how **%s** appears in this server.", s.botName),
		Fields: []*discordgo.MessageEmbedField{
			{
				Name:   "Server Nickname",
				Value:  nickStatus,
				Inline: false,
			},
		},
	}

	components := []discordgo.MessageComponent{
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.Button{Label: "Edit Bot Nickname", Style: discordgo.PrimaryButton, CustomID: settingsUIPrefix + "prof_modal"},
				discordgo.Button{Label: "Reset Nickname", Style: discordgo.DangerButton, CustomID: settingsUIPrefix + "prof_reset"},
				discordgo.Button{Label: "Back to Overview", Style: discordgo.SecondaryButton, CustomID: settingsUIPrefix + "nav:overview"},
			},
		},
	}
	return embed, components
}

func isValidSettingsSection(section string) bool {
	switch section {
	case "overview", "moderation", "onboarding", "appearance", "profile", "logging":
		return true
	default:
		return false
	}
}

func modalData(i *discordgo.InteractionCreate) (discordgo.ModalSubmitInteractionData, bool) {
	if i == nil || i.Interaction == nil || i.Data == nil {
		return discordgo.ModalSubmitInteractionData{}, false
	}
	switch d := i.Data.(type) {
	case discordgo.ModalSubmitInteractionData:
		return d, true
	case *discordgo.ModalSubmitInteractionData:
		if d == nil {
			return discordgo.ModalSubmitInteractionData{}, false
		}
		return *d, true
	default:
		return discordgo.ModalSubmitInteractionData{}, false
	}
}

func modalFieldValues(rows []discordgo.MessageComponent) map[string]string {
	vals := make(map[string]string)
	for _, r := range rows {
		var comps []discordgo.MessageComponent
		switch row := r.(type) {
		case discordgo.ActionsRow:
			comps = row.Components
		case *discordgo.ActionsRow:
			if row != nil {
				comps = row.Components
			}
		}
		for _, c := range comps {
			switch ti := c.(type) {
			case discordgo.TextInput:
				vals[ti.CustomID] = ti.Value
			case *discordgo.TextInput:
				if ti != nil {
					vals[ti.CustomID] = ti.Value
				}
			}
		}
	}
	return vals
}
