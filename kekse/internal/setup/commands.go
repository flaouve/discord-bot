package setup

import (
	"fmt"

	"github.com/bwmarrin/discordgo"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/store"
)

// Register registers /setup, /settings, and /embed slash commands on the router.
func Register(r *bot.Router, guilds *store.GuildRepo, botName string) {
	RegisterWithLogs(r, guilds, nil, botName)
}

// RegisterWithLogs registers /setup, /settings, /embed, and the settings_ui:, settings_log:,
// settings_modal:, setup_wiz:, and setup_wiz_modal: interactive handlers on the router.
func RegisterWithLogs(r *bot.Router, guilds *store.GuildRepo, logs *store.LogRepo, botName string) *Service {
	svc := NewServiceWithLogs(guilds, logs, botName)
	if r == nil {
		return svc
	}
	manageGuildPerm := int64(discordgo.PermissionManageGuild)

	r.RegisterCommand(&discordgo.ApplicationCommand{
		Name:                     "setup",
		Description:              "Launch the interactive 4-step server setup wizard",
		DefaultMemberPermissions: &manageGuildPerm,
	}, manageGuildPerm, svc.Setup)

	r.RegisterCommand(&discordgo.ApplicationCommand{
		Name:                     "settings",
		Description:              "Open the interactive server settings dashboard",
		DefaultMemberPermissions: &manageGuildPerm,
		Options: []*discordgo.ApplicationCommandOption{
			{
				Type:        discordgo.ApplicationCommandOptionString,
				Name:        "section",
				Description: "Settings section to open directly",
				Required:    false,
				Choices: []*discordgo.ApplicationCommandOptionChoice{
					{Name: "Overview", Value: "overview"},
					{Name: "Moderation", Value: "moderation"},
					{Name: "Onboarding", Value: "onboarding"},
					{Name: "Appearance", Value: "appearance"},
					{Name: "Bot Profile", Value: "profile"},
					{Name: "Event Logging", Value: "logging"},
				},
			},
		},
	}, manageGuildPerm, svc.HandleSettings)

	r.RegisterComponentWithPerm(settingsUIPrefix, manageGuildPerm, true, svc.HandleSettingsComponent)
	r.RegisterComponentWithPerm(settingsLogPrefix, manageGuildPerm, true, svc.HandleLogComponent)
	r.RegisterModalWithPerm(settingsModalPrefix, manageGuildPerm, true, svc.HandleSettingsModal)
	r.RegisterComponentWithPerm(setupWizPrefix, manageGuildPerm, true, svc.HandleWizardComponent)
	r.RegisterModalWithPerm(setupWizModalPrefix, manageGuildPerm, true, svc.HandleWizardModal)

	r.RegisterCommand(&discordgo.ApplicationCommand{
		Name:                     "embed",
		Description:              "Send a custom announcement embed to a channel",
		DefaultMemberPermissions: &manageGuildPerm,
		Options: []*discordgo.ApplicationCommandOption{
			{
				Type:        discordgo.ApplicationCommandOptionString,
				Name:        "title",
				Description: "Embed title",
				Required:    true,
			},
			{
				Type:        discordgo.ApplicationCommandOptionString,
				Name:        "description",
				Description: "Embed body (use \\n for new lines)",
				Required:    true,
			},
			{
				Type:        discordgo.ApplicationCommandOptionChannel,
				Name:        "channel",
				Description: "Target channel (defaults to current channel)",
				ChannelTypes: []discordgo.ChannelType{
					discordgo.ChannelTypeGuildText,
				},
			},
			{
				Type:        discordgo.ApplicationCommandOptionString,
				Name:        "color",
				Description: "Hex color override (e.g. #FF5733; defaults to server embed color)",
			},
			{
				Type:        discordgo.ApplicationCommandOptionString,
				Name:        "footer",
				Description: "Footer override (defaults to server embed footer)",
			},
		},
	}, manageGuildPerm, svc.SendAnnouncementEmbed)

	r.RegisterCommand(&discordgo.ApplicationCommand{
		Name:        "help",
		Description: fmt.Sprintf("Show available %s commands and how to use them", svc.botName),
	}, 0, svc.Help)

	return svc
}
