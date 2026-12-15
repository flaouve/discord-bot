package onboarding

import (
	"context"
	"log/slog"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/store"
	"github.com/bwmarrin/discordgo"
)

// Register registers the /rolemenu slash command,
// the role_toggle: component handler, and the GuildMemberAdd handler on r.
func Register(r *bot.Router, guilds *store.GuildRepo) {
	if r == nil {
		return
	}

	svc := NewService(guilds, slog.Default())
	manageRolesPerms := int64(discordgo.PermissionManageRoles)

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
			msg, err := svc.CreateRoleMenuForGuildWithInvoker(ctx, client, i.GuildID, bot.InvokerID(i), i.ChannelID, stringOption(opts, "title"), stringOption(opts, "roles"))
			replyResult(client, i.Interaction, msg, err)
		},
	)

	r.RegisterComponentWithPerm(roleTogglePrefix, 0, true, svc.HandleRoleToggle)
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
