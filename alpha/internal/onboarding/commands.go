package onboarding

import (
	"context"
	"log/slog"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/store"
	"github.com/bwmarrin/discordgo"
)

// Register registers onboarding slash commands (/welcome, /autorole, /rolemenu),
// the role_toggle: component handler, and the GuildMemberAdd handler on r.
func Register(r *bot.Router, guilds *store.GuildRepo) {
	if r == nil {
		return
	}

	svc := NewService(guilds, slog.Default())
	manageGuildPerms := int64(discordgo.PermissionManageGuild)
	manageRolesPerms := int64(discordgo.PermissionManageRoles)

	r.RegisterCommand(
		&discordgo.ApplicationCommand{
			Name:                     "welcome",
			Description:              "Configure or disable welcome messages for new members",
			DefaultMemberPermissions: &manageGuildPerms,
			Options: []*discordgo.ApplicationCommandOption{
				{
					Type:         discordgo.ApplicationCommandOptionChannel,
					Name:         "channel",
					Description:  "Channel for welcome messages (omit to disable)",
					Required:     false,
					ChannelTypes: []discordgo.ChannelType{discordgo.ChannelTypeGuildText},
				},
				{
					Type:        discordgo.ApplicationCommandOptionString,
					Name:        "message",
					Description: "Welcome message template (supports {user} and {server})",
					Required:    false,
				},
			},
		},
		discordgo.PermissionManageGuild,
		func(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
			opts := optionMap(i.ApplicationCommandData().Options)
			msg, err := svc.SetWelcome(ctx, i.GuildID, stringOption(opts, "channel"), stringOption(opts, "message"))
			replyResult(client, i.Interaction, msg, err)
		},
	)

	r.RegisterCommand(
		&discordgo.ApplicationCommand{
			Name:                     "autorole",
			Description:              "Configure or clear the role automatically assigned to new members",
			DefaultMemberPermissions: &manageRolesPerms,
			Options: []*discordgo.ApplicationCommandOption{
				{
					Type:        discordgo.ApplicationCommandOptionRole,
					Name:        "role",
					Description: "Role to assign on join (omit to clear)",
					Required:    false,
				},
			},
		},
		discordgo.PermissionManageRoles,
		func(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
			opts := optionMap(i.ApplicationCommandData().Options)
			msg, err := svc.SetAutorole(ctx, i.GuildID, stringOption(opts, "role"))
			replyResult(client, i.Interaction, msg, err)
		},
	)

	r.RegisterCommand(
		&discordgo.ApplicationCommand{
			Name:                     "rolemenu",
			Description:              "Post a button-based self-assignable role menu in the current channel",
			DefaultMemberPermissions: &manageRolesPerms,
			Options: []*discordgo.ApplicationCommandOption{
				{
					Type:        discordgo.ApplicationCommandOptionString,
					Name:        "roles",
					Description: "Comma-separated role IDs or mentions",
					Required:    true,
				},
				{
					Type:        discordgo.ApplicationCommandOptionString,
					Name:        "title",
					Description: "Title for the role menu embed",
					Required:    false,
				},
			},
		},
		discordgo.PermissionManageRoles,
		func(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
			opts := optionMap(i.ApplicationCommandData().Options)
			msg, err := svc.CreateRoleMenu(ctx, client, i.ChannelID, stringOption(opts, "title"), stringOption(opts, "roles"))
			replyResult(client, i.Interaction, msg, err)
		},
	)

	r.RegisterComponent(roleTogglePrefix, svc.HandleRoleToggle)
	r.RegisterMemberAdd(svc.HandleMemberAdd)
}

func replyResult(client bot.DiscordClient, i *discordgo.Interaction, msg string, err error) {
	if err != nil {
		bot.ReplyEphemeral(client, i, err.Error())
		return
	}
	bot.ReplyEphemeral(client, i, msg)
}

func optionMap(opts []*discordgo.ApplicationCommandInteractionDataOption) map[string]*discordgo.ApplicationCommandInteractionDataOption {
	m := make(map[string]*discordgo.ApplicationCommandInteractionDataOption, len(opts))
	for _, opt := range opts {
		if opt != nil {
			m[opt.Name] = opt
		}
	}
	return m
}

func stringOption(opts map[string]*discordgo.ApplicationCommandInteractionDataOption, name string) string {
	opt, ok := opts[name]
	if !ok || opt == nil || opt.Value == nil {
		return ""
	}
	if s, ok := opt.Value.(string); ok {
		return s
	}
	return ""
}
