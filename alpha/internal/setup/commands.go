package setup

import (
	"github.com/bwmarrin/discordgo"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/store"
)

// Register registers /setup, /settings, and /embed slash commands on the router.
func Register(r *bot.Router, guilds *store.GuildRepo, botName string) {
	RegisterWithLogs(r, guilds, nil, botName)
}

// RegisterWithLogs registers /setup, /settings, /embed, and the settings_ui:, settings_log:,
// and settings_modal: interactive handlers on the router.
func RegisterWithLogs(r *bot.Router, guilds *store.GuildRepo, logs *store.LogRepo, botName string) *Service {
	svc := NewServiceWithLogs(guilds, logs, botName)
	if r == nil {
		return svc
	}
	manageGuildPerm := int64(discordgo.PermissionManageGuild)

	settingsOptions := []*discordgo.ApplicationCommandOption{
		{
			Type:        discordgo.ApplicationCommandOptionChannel,
			Name:        "modlog_channel",
			Description: "Channel for moderation audit logs",
			ChannelTypes: []discordgo.ChannelType{
				discordgo.ChannelTypeGuildText,
			},
		},
		{
			Type:        discordgo.ApplicationCommandOptionChannel,
			Name:        "welcome_channel",
			Description: "Channel for welcome messages",
			ChannelTypes: []discordgo.ChannelType{
				discordgo.ChannelTypeGuildText,
			},
		},
		{
			Type:        discordgo.ApplicationCommandOptionString,
			Name:        "welcome_message",
			Description: "Welcome template (supports {user} and {server})",
		},
		{
			Type:        discordgo.ApplicationCommandOptionRole,
			Name:        "autorole",
			Description: "Role automatically assigned to new members",
		},
		{
			Type:        discordgo.ApplicationCommandOptionString,
			Name:        "bot_nickname",
			Description: "Bot nickname on this server (leave empty to reset)",
		},
	}

	r.RegisterCommand(&discordgo.ApplicationCommand{
		Name:                     "setup",
		Description:              "Configure server settings for the bot in one command",
		DefaultMemberPermissions: &manageGuildPerm,
		Options:                  settingsOptions,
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

	r.RegisterComponent(settingsUIPrefix, svc.HandleSettingsComponent)
	r.RegisterComponent(settingsLogPrefix, svc.HandleLogComponent)
	r.RegisterModal(settingsModalPrefix, svc.HandleSettingsModal)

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

	return svc
}
