package rules

import (
	"github.com/bwmarrin/discordgo"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/store"
)

// Register registers the /rules slash command on the router.
// View is open to everyone; add/remove enforce Manage Server / Administrator inside the handler.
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
				Name:        "add",
				Description: "Add or replace a server rule (Manage Server / Admin only)",
				Options: []*discordgo.ApplicationCommandOption{
					{
						Type:        discordgo.ApplicationCommandOptionString,
						Name:        "text",
						Description: "Rule text",
						Required:    true,
					},
					{
						Type:        discordgo.ApplicationCommandOptionInteger,
						Name:        "number",
						Description: "Optional rule number (replaces existing rule at that number)",
						MinValue:    &minRule,
					},
				},
			},
			{
				Type:        discordgo.ApplicationCommandOptionSubCommand,
				Name:        "remove",
				Description: "Remove a server rule by number (Manage Server / Admin only)",
				Options: []*discordgo.ApplicationCommandOption{
					{
						Type:        discordgo.ApplicationCommandOptionInteger,
						Name:        "number",
						Description: "Rule number to remove",
						Required:    true,
						MinValue:    &minRule,
					},
				},
			},
		},
	}, 0, svc.HandleRules)
}
