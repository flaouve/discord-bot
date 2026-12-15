package rules

import (
	"github.com/bwmarrin/discordgo"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/store"
)

// Register registers /rules (public view), /rules-manage (Manage Server / Admin),
// the rules_ui: component handler, and the rules_modal: modal handler on the router.
func Register(r *bot.Router, rules *store.RuleRepo, guilds *store.GuildRepo) {
	svc := NewService(rules, guilds)
	minRule := 1.0
	manageGuildPerm := int64(discordgo.PermissionManageGuild)

	r.RegisterCommand(&discordgo.ApplicationCommand{
		Name:        "rules",
		Description: "View server rules",
		Options: []*discordgo.ApplicationCommandOption{
			{
				Type:        discordgo.ApplicationCommandOptionSubCommand,
				Name:        "view",
				Description: "View server rules (all or a specific rule number)",
				Options: []*discordgo.ApplicationCommandOption{
					{
						Type:        discordgo.ApplicationCommandOptionInteger,
						Name:        "number",
						Description: "Specific rule number to view",
						MinValue:    &minRule,
					},
					{
						Type:        discordgo.ApplicationCommandOptionBoolean,
						Name:        "public",
						Description: "Show publicly in the channel (default: false, only visible to you)",
					},
				},
			},
		},
	}, 0, svc.HandleRules)

	r.RegisterCommand(&discordgo.ApplicationCommand{
		Name:                     "rules-manage",
		Description:              "Open the interactive server rules manager",
		DefaultMemberPermissions: &manageGuildPerm,
	}, manageGuildPerm, svc.HandleRulesManage)

	r.RegisterComponentWithPerm(rulesUIPrefix, manageGuildPerm, true, svc.HandleRulesComponent)
	r.RegisterModalWithPerm(rulesModalPrefix, manageGuildPerm, true, svc.HandleRulesModal)
}
