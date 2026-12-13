package moderation

import (
	"context"
	"log/slog"

	"alpha-bot/internal/bot"
	"alpha-bot/internal/store"
	"github.com/bwmarrin/discordgo"
)

// Register registers all moderation slash commands (/ban, /kick, /timeout, /warn, /warnings, /modlog) on r.
func Register(r *bot.Router, guilds *store.GuildRepo, warnings *store.WarningRepo, rules *store.RuleRepo) {
	if r == nil {
		return
	}

	svc := NewService(guilds, warnings, rules, slog.Default())
	banPerms := int64(discordgo.PermissionBanMembers)
	kickPerms := int64(discordgo.PermissionKickMembers)
	modPerms := int64(discordgo.PermissionModerateMembers)
	managePerms := int64(discordgo.PermissionManageGuild)
	minDeleteDays := float64(0)
	minRuleNum := float64(1)

	r.RegisterCommand(
		&discordgo.ApplicationCommand{
			Name:                     "ban",
			Description:              "Ban a member from the server",
			DefaultMemberPermissions: &banPerms,
			Options: []*discordgo.ApplicationCommandOption{
				{
					Type:        discordgo.ApplicationCommandOptionUser,
					Name:        "user",
					Description: "Member to ban",
					Required:    true,
				},
				{
					Type:        discordgo.ApplicationCommandOptionInteger,
					Name:        "rule_number",
					Description: "Server rule number violated (from /rules)",
					Required:    true,
					MinValue:    &minRuleNum,
				},
				{
					Type:        discordgo.ApplicationCommandOptionString,
					Name:        "reason",
					Description: "Additional reason for the ban",
					Required:    false,
				},
				{
					Type:        discordgo.ApplicationCommandOptionInteger,
					Name:        "delete_days",
					Description: "Days of message history to delete (0-7)",
					Required:    false,
					MinValue:    &minDeleteDays,
					MaxValue:    7,
				},
			},
		},
		discordgo.PermissionBanMembers,
		func(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
			opts := optionMap(i.ApplicationCommandData().Options)
			msg, err := svc.Ban(
				ctx,
				client,
				i.GuildID,
				invokerID(i),
				stringOption(opts, "user"),
				intOption(opts, "rule_number"),
				stringOption(opts, "reason"),
				intOption(opts, "delete_days"),
			)
			replyResult(client, i.Interaction, msg, err)
		},
	)

	r.RegisterCommand(
		&discordgo.ApplicationCommand{
			Name:                     "kick",
			Description:              "Kick a member from the server",
			DefaultMemberPermissions: &kickPerms,
			Options: []*discordgo.ApplicationCommandOption{
				{
					Type:        discordgo.ApplicationCommandOptionUser,
					Name:        "user",
					Description: "Member to kick",
					Required:    true,
				},
				{
					Type:        discordgo.ApplicationCommandOptionInteger,
					Name:        "rule_number",
					Description: "Server rule number violated (from /rules)",
					Required:    true,
					MinValue:    &minRuleNum,
				},
				{
					Type:        discordgo.ApplicationCommandOptionString,
					Name:        "reason",
					Description: "Additional reason for the kick",
					Required:    false,
				},
			},
		},
		discordgo.PermissionKickMembers,
		func(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
			opts := optionMap(i.ApplicationCommandData().Options)
			msg, err := svc.Kick(
				ctx,
				client,
				i.GuildID,
				invokerID(i),
				stringOption(opts, "user"),
				intOption(opts, "rule_number"),
				stringOption(opts, "reason"),
			)
			replyResult(client, i.Interaction, msg, err)
		},
	)

	r.RegisterCommand(
		&discordgo.ApplicationCommand{
			Name:                     "timeout",
			Description:              "Timeout a member for a duration (e.g. 10m, 2h)",
			DefaultMemberPermissions: &modPerms,
			Options: []*discordgo.ApplicationCommandOption{
				{
					Type:        discordgo.ApplicationCommandOptionUser,
					Name:        "user",
					Description: "Member to timeout",
					Required:    true,
				},
				{
					Type:        discordgo.ApplicationCommandOptionString,
					Name:        "duration",
					Description: "Timeout duration (e.g. 10m, 2h, 24h; max 28d)",
					Required:    true,
				},
				{
					Type:        discordgo.ApplicationCommandOptionInteger,
					Name:        "rule_number",
					Description: "Server rule number violated (from /rules)",
					Required:    true,
					MinValue:    &minRuleNum,
				},
				{
					Type:        discordgo.ApplicationCommandOptionString,
					Name:        "reason",
					Description: "Additional reason for the timeout",
					Required:    false,
				},
			},
		},
		discordgo.PermissionModerateMembers,
		func(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
			opts := optionMap(i.ApplicationCommandData().Options)
			msg, err := svc.Timeout(
				ctx,
				client,
				i.GuildID,
				invokerID(i),
				stringOption(opts, "user"),
				stringOption(opts, "duration"),
				intOption(opts, "rule_number"),
				stringOption(opts, "reason"),
			)
			replyResult(client, i.Interaction, msg, err)
		},
	)

	r.RegisterCommand(
		&discordgo.ApplicationCommand{
			Name:                     "warn",
			Description:              "Issue a warning to a member",
			DefaultMemberPermissions: &modPerms,
			Options: []*discordgo.ApplicationCommandOption{
				{
					Type:        discordgo.ApplicationCommandOptionUser,
					Name:        "user",
					Description: "Member to warn",
					Required:    true,
				},
				{
					Type:        discordgo.ApplicationCommandOptionInteger,
					Name:        "rule_number",
					Description: "Server rule number violated (from /rules)",
					Required:    true,
					MinValue:    &minRuleNum,
				},
				{
					Type:        discordgo.ApplicationCommandOptionString,
					Name:        "reason",
					Description: "Additional reason for the warning",
					Required:    false,
				},
			},
		},
		discordgo.PermissionModerateMembers,
		func(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
			opts := optionMap(i.ApplicationCommandData().Options)
			msg, err := svc.Warn(
				ctx,
				client,
				i.GuildID,
				invokerID(i),
				stringOption(opts, "user"),
				intOption(opts, "rule_number"),
				stringOption(opts, "reason"),
			)
			replyResult(client, i.Interaction, msg, err)
		},
	)

	r.RegisterCommand(
		&discordgo.ApplicationCommand{
			Name:                     "warnings",
			Description:              "List recent warnings for a member",
			DefaultMemberPermissions: &modPerms,
			Options: []*discordgo.ApplicationCommandOption{
				{
					Type:        discordgo.ApplicationCommandOptionUser,
					Name:        "user",
					Description: "Member whose warnings to view",
					Required:    true,
				},
			},
		},
		discordgo.PermissionModerateMembers,
		func(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
			opts := optionMap(i.ApplicationCommandData().Options)
			msg, err := svc.ListWarnings(ctx, i.GuildID, stringOption(opts, "user"))
			replyResult(client, i.Interaction, msg, err)
		},
	)

	r.RegisterCommand(
		&discordgo.ApplicationCommand{
			Name:                     "modlog",
			Description:              "Configure or clear the moderation audit-log channel",
			DefaultMemberPermissions: &managePerms,
			Options: []*discordgo.ApplicationCommandOption{
				{
					Type:         discordgo.ApplicationCommandOptionChannel,
					Name:         "channel",
					Description:  "Channel for moderation audit logs (omit to clear)",
					Required:     false,
					ChannelTypes: []discordgo.ChannelType{discordgo.ChannelTypeGuildText},
				},
			},
		},
		discordgo.PermissionManageGuild,
		func(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
			opts := optionMap(i.ApplicationCommandData().Options)
			msg, err := svc.SetModlog(ctx, i.GuildID, stringOption(opts, "channel"))
			replyResult(client, i.Interaction, msg, err)
		},
	)
}

func replyResult(client bot.DiscordClient, i *discordgo.Interaction, msg string, err error) {
	if err != nil {
		bot.ReplyEphemeral(client, i, err.Error())
		return
	}
	bot.ReplyEphemeral(client, i, msg)
}

func invokerID(i *discordgo.InteractionCreate) string {
	if i == nil || i.Interaction == nil {
		return ""
	}
	if i.Member != nil && i.Member.User != nil {
		return i.Member.User.ID
	}
	if i.User != nil {
		return i.User.ID
	}
	return ""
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

func intOption(opts map[string]*discordgo.ApplicationCommandInteractionDataOption, name string) int {
	opt, ok := opts[name]
	if !ok || opt == nil || opt.Value == nil {
		return 0
	}
	switch v := opt.Value.(type) {
	case int:
		return v
	case int64:
		return int(v)
	case float64:
		return int(v)
	default:
		return 0
	}
}
