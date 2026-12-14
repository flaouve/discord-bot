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

// RegisterWithLogs registers /setup, /settings (including logging configuration),
// /embed, and the settings_log: interactive component handler on the router.
func RegisterWithLogs(r *bot.Router, guilds *store.GuildRepo, logs *store.LogRepo, botName string) *Service {
	svc := NewServiceWithLogs(guilds, logs, botName)
	if r == nil {
		return svc
	}
	manageGuildPerm := int64(discordgo.PermissionManageGuild)

	cats := store.AllCategories()
	categoryChoices := make([]*discordgo.ApplicationCommandOptionChoice, 0, len(cats))
	for _, cat := range cats {
		categoryChoices = append(categoryChoices, &discordgo.ApplicationCommandOptionChoice{
			Name:  store.CategoryLabel(cat),
			Value: string(cat),
		})
	}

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
			{
				Type:        discordgo.ApplicationCommandOptionSubCommand,
				Name:        "embed",
				Description: "Customize per-server embed theme and localized titles",
				Options: []*discordgo.ApplicationCommandOption{
					{
						Type:        discordgo.ApplicationCommandOptionString,
						Name:        "color",
						Description: "Hex embed color (e.g. #FF5733)",
					},
					{
						Type:        discordgo.ApplicationCommandOptionString,
						Name:        "footer",
						Description: "Footer text on bot embeds",
					},
					{
						Type:        discordgo.ApplicationCommandOptionString,
						Name:        "welcome_title",
						Description: "Title for welcome embeds (e.g. Hoş Geldin!)",
					},
					{
						Type:        discordgo.ApplicationCommandOptionString,
						Name:        "rules_title",
						Description: "Title for /rules view embeds (e.g. Sunucu Kuralları)",
					},
					{
						Type:        discordgo.ApplicationCommandOptionString,
						Name:        "modlog_title",
						Description: "Title template for modlog embeds (supports {action})",
					},
				},
			},
			{
				Type:        discordgo.ApplicationCommandOptionSubCommand,
				Name:        "logs",
				Description: "Open the interactive event logging configuration dashboard",
				Options: []*discordgo.ApplicationCommandOption{
					{
						Type:        discordgo.ApplicationCommandOptionString,
						Name:        "category",
						Description: "Initial logging category to inspect",
						Choices:     categoryChoices,
					},
				},
			},
			{
				Type:        discordgo.ApplicationCommandOptionSubCommand,
				Name:        "log_toggle",
				Description: "Enable or disable a logging category or event type",
				Options: []*discordgo.ApplicationCommandOption{
					{
						Type:        discordgo.ApplicationCommandOptionBoolean,
						Name:        "enabled",
						Description: "Whether logging should be enabled",
						Required:    true,
					},
					{
						Type:        discordgo.ApplicationCommandOptionString,
						Name:        "category",
						Description: "Logging category to toggle",
						Choices:     categoryChoices,
					},
					{
						Type:         discordgo.ApplicationCommandOptionString,
						Name:         "event",
						Description:  "Specific event key (e.g. mod_ban, message_edit, member_avatar)",
						Autocomplete: true,
					},
				},
			},
			{
				Type:        discordgo.ApplicationCommandOptionSubCommand,
				Name:        "log_channel",
				Description: "Configure single, per-category, or per-event log destination channels",
				Options: []*discordgo.ApplicationCommandOption{
					{
						Type:        discordgo.ApplicationCommandOptionString,
						Name:        "mode",
						Description: "Channel routing mode",
						Choices: []*discordgo.ApplicationCommandOptionChoice{
							{Name: "Single channel (all logs)", Value: string(store.RoutingModeSingle)},
							{Name: "Per-category channels", Value: string(store.RoutingModePerCategory)},
							{Name: "Per-event channels", Value: string(store.RoutingModePerEvent)},
						},
					},
					{
						Type:        discordgo.ApplicationCommandOptionString,
						Name:        "category",
						Description: "Category whose channel to set or clear",
						Choices:     categoryChoices,
					},
					{
						Type:         discordgo.ApplicationCommandOptionString,
						Name:         "event",
						Description:  "Specific event key whose channel to set or clear",
						Autocomplete: true,
					},
					{
						Type:        discordgo.ApplicationCommandOptionChannel,
						Name:        "channel",
						Description: "Destination text channel (omit to clear)",
						ChannelTypes: []discordgo.ChannelType{
							discordgo.ChannelTypeGuildText,
						},
					},
				},
			},
			{
				Type:        discordgo.ApplicationCommandOptionSubCommand,
				Name:        "log_format",
				Description: "Toggle embed vs plain-text log formatting globally, by category, or by event",
				Options: []*discordgo.ApplicationCommandOption{
					{
						Type:        discordgo.ApplicationCommandOptionBoolean,
						Name:        "embed",
						Description: "True for embed format, false for plain text",
						Required:    true,
					},
					{
						Type:        discordgo.ApplicationCommandOptionString,
						Name:        "category",
						Description: "Category to override (omit for global format)",
						Choices:     categoryChoices,
					},
					{
						Type:         discordgo.ApplicationCommandOptionString,
						Name:         "event",
						Description:  "Specific event key to override (e.g. mod_ban, typing_start)",
						Autocomplete: true,
					},
					{
						Type:        discordgo.ApplicationCommandOptionBoolean,
						Name:        "reset",
						Description: "Clear category/event override so it inherits its parent setting",
					},
				},
			},
		},
	}, manageGuildPerm, svc.HandleSettings)

	r.RegisterComponent(settingsLogPrefix, svc.HandleLogComponent)
	r.RegisterAutocomplete("settings", svc.HandleSettingsAutocomplete)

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
