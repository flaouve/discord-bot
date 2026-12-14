package rules

import (
	"github.com/bwmarrin/discordgo"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/store"
)

// Register registers the /rules slash command, rules_ui: component handler,
// and rules_modal: modal handler on the router.
// View is open to everyone; manage enforces Manage Server / Administrator inside the handler.
func Register(r *bot.Router, rules *store.RuleRepo, guilds *store.GuildRepo) {
	svc := NewService(rules, guilds)
	minRule := 1.0

	r.RegisterCommand(&discordgo.ApplicationCommand{
		Name:        "rules",
		Description: "View or manage server rules",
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
			{
				Type:        discordgo.ApplicationCommandOptionSubCommand,
				Name:        "manage",
				Description: "Open the interactive server rules manager (Manage Server / Admin only)",
			},
		},
	}, 0, svc.HandleRules)

	r.RegisterComponent(rulesUIPrefix, svc.HandleRulesComponent)
	r.RegisterModal(rulesModalPrefix, svc.HandleRulesModal)
}
