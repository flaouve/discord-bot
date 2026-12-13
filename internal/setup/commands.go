package setup

import (
	"github.com/bwmarrin/discordgo"

	"alpha-bot/internal/bot"
	"alpha-bot/internal/store"
)

// Register registers /setup and /settings slash commands on the router.
func Register(r *bot.Router, guilds *store.GuildRepo, botName string) {
	svc := NewService(guilds, botName)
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
		Description:              "View or update server settings and bot server profile",
		DefaultMemberPermissions: &manageGuildPerm,
		Options: []*discordgo.ApplicationCommandOption{
			{
				Type:        discordgo.ApplicationCommandOptionSubCommand,
				Name:        "view",
				Description: "View current server settings",
			},
			{
				Type:        discordgo.ApplicationCommandOptionSubCommand,
				Name:        "set",
				Description: "Update individual server settings",
				Options:     settingsOptions,
			},
			{
				Type:        discordgo.ApplicationCommandOptionSubCommand,
				Name:        "profile",
				Description: "Update the bot's per-server profile (nickname)",
				Options: []*discordgo.ApplicationCommandOption{
					{
						Type:        discordgo.ApplicationCommandOptionString,
						Name:        "nickname",
						Description: "Bot nickname on this server (omit to reset to default)",
					},
				},
			},
		},
	}, manageGuildPerm, svc.HandleSettings)
}
