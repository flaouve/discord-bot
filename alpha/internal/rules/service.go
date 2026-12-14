package rules

import (
	"context"
	"errors"
	"fmt"
	"strings"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/store"
	"github.com/bwmarrin/discordgo"
)

// Service implements /rules view, add, and remove business logic.
type Service struct {
	rules  *store.RuleRepo
	guilds *store.GuildRepo
}

// NewService constructs a rules Service backed by RuleRepo and optional GuildRepo.
func NewService(rules *store.RuleRepo, guilds *store.GuildRepo) *Service {
	return &Service{rules: rules, guilds: guilds}
}

// HandleRules dispatches /rules subcommands.
func (s *Service) HandleRules(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
	if i == nil || i.Interaction == nil || i.GuildID == "" {
		return
	}
	subs := i.ApplicationCommandData().Options
	if len(subs) == 0 {
		bot.ReplyEphemeral(client, i.Interaction, "Please choose a subcommand: `view`, `add`, or `remove`.")
		return
	}

	sub := subs[0]
	switch sub.Name {
	case "view":
		s.viewRules(ctx, client, i, optionMap(sub.Options))
	case "add":
		if !bot.HasPermission(i.Member, discordgo.PermissionManageGuild) {
			bot.ReplyEphemeral(client, i.Interaction, "You do not have permission to manage server rules.")
			return
		}
		s.addRule(ctx, client, i, optionMap(sub.Options))
	case "remove":
		if !bot.HasPermission(i.Member, discordgo.PermissionManageGuild) {
			bot.ReplyEphemeral(client, i.Interaction, "You do not have permission to manage server rules.")
			return
		}
		s.removeRule(ctx, client, i, optionMap(sub.Options))
	default:
		bot.ReplyEphemeral(client, i.Interaction, "Unknown rules subcommand.")
	}
}

func (s *Service) viewRules(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate, opts map[string]*discordgo.ApplicationCommandInteractionDataOption) {
	isPublic := boolOption(opts, "public")
	var flags discordgo.MessageFlags
	if !isPublic {
		flags = discordgo.MessageFlagsEphemeral
	}

	var theme store.GuildSettings
	if s.guilds != nil {
		if loaded, err := s.guilds.Get(ctx, i.GuildID); err == nil {
			theme = loaded
		}
	}

	if num, hasNum := intOption(opts, "number"); hasNum {
		if num < 1 {
			bot.ReplyEphemeral(client, i.Interaction, "Rule number must be at least 1.")
			return
		}
		rule, err := s.rules.Get(ctx, i.GuildID, num)
		if errors.Is(err, store.ErrRuleNotFound) {
			bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Rule #%d does not exist.", num))
			return
		}
		if err != nil {
			bot.ReplyEphemeral(client, i.Interaction, "Failed to load rule.")
			return
		}
		embed := &discordgo.MessageEmbed{
			Title:       fmt.Sprintf("Rule #%d", rule.Number),
			Description: rule.Text,
		}
		bot.ApplyGuildTheme(embed, theme.EmbedColor, theme.EmbedFooter, bot.DefaultEmbedColor)
		replyEmbed(client, i.Interaction, embed, flags)
		return
	}

	list, err := s.rules.List(ctx, i.GuildID)
	if err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to load server rules.")
		return
	}

	title := strings.TrimSpace(theme.RulesTitle)
	if title == "" {
		title = "Server Rules"
	}

	if len(list) == 0 {
		embed := &discordgo.MessageEmbed{
			Title:       title,
			Description: "No server rules have been configured yet.\nUse `/rules add` to create your first server rule.",
		}
		bot.ApplyGuildTheme(embed, theme.EmbedColor, theme.EmbedFooter, bot.DefaultEmbedColor)
		replyEmbed(client, i.Interaction, embed, discordgo.MessageFlagsEphemeral)
		return
	}

	var b strings.Builder
	for _, r := range list {
		fmt.Fprintf(&b, "**%d.** %s\n", r.Number, r.Text)
	}
	embed := &discordgo.MessageEmbed{
		Title:       title,
		Description: strings.TrimSpace(b.String()),
	}
	bot.ApplyGuildTheme(embed, theme.EmbedColor, theme.EmbedFooter, bot.DefaultEmbedColor)
	countLabel := ruleCountLabel(len(list))
	if embed.Footer != nil && strings.TrimSpace(embed.Footer.Text) != "" {
		embed.Footer.Text = fmt.Sprintf("%s • %s", countLabel, embed.Footer.Text)
	} else {
		embed.Footer = &discordgo.MessageEmbedFooter{Text: countLabel}
	}
	replyEmbed(client, i.Interaction, embed, flags)
}

func ruleCountLabel(n int) string {
	if n == 1 {
		return "1 rule"
	}
	return fmt.Sprintf("%d rules", n)
}

func (s *Service) addRule(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate, opts map[string]*discordgo.ApplicationCommandInteractionDataOption) {
	text, _ := stringOption(opts, "text")
	text = strings.TrimSpace(text)
	if text == "" {
		bot.ReplyEphemeral(client, i.Interaction, "Rule text cannot be empty.")
		return
	}

	num, hasNum := intOption(opts, "number")
	var (
		rule store.Rule
		err  error
	)
	if hasNum {
		if num < 1 {
			bot.ReplyEphemeral(client, i.Interaction, "Rule number must be at least 1.")
			return
		}
		rule, err = s.rules.Set(ctx, i.GuildID, num, text)
	} else {
		rule, err = s.rules.AddAuto(ctx, i.GuildID, text)
	}
	if err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to save rule.")
		return
	}

	bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Saved rule **#%d**: %s", rule.Number, rule.Text))
}

func (s *Service) removeRule(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate, opts map[string]*discordgo.ApplicationCommandInteractionDataOption) {
	num, ok := intOption(opts, "number")
	if !ok || num < 1 {
		bot.ReplyEphemeral(client, i.Interaction, "Please provide a valid rule number (>= 1).")
		return
	}

	err := s.rules.Remove(ctx, i.GuildID, num)
	if errors.Is(err, store.ErrRuleNotFound) {
		bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Rule #%d does not exist.", num))
		return
	}
	if err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to remove rule.")
		return
	}

	bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Removed rule **#%d**.", num))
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

func stringOption(opts map[string]*discordgo.ApplicationCommandInteractionDataOption, name string) (string, bool) {
	opt, ok := opts[name]
	if !ok || opt == nil {
		return "", false
	}
	v, ok := opt.Value.(string)
	return v, ok
}

func boolOption(opts map[string]*discordgo.ApplicationCommandInteractionDataOption, name string) bool {
	opt, ok := opts[name]
	if !ok || opt == nil {
		return false
	}
	v, ok := opt.Value.(bool)
	return ok && v
}

func replyEmbed(client bot.DiscordClient, i *discordgo.Interaction, embed *discordgo.MessageEmbed, flags discordgo.MessageFlags) {
	if client == nil || i == nil || embed == nil {
		return
	}
	_ = client.InteractionRespond(i, &discordgo.InteractionResponse{
		Type: discordgo.InteractionResponseChannelMessageWithSource,
		Data: &discordgo.InteractionResponseData{
			Embeds: []*discordgo.MessageEmbed{embed},
			Flags:  flags,
		},
	})
}

func intOption(opts map[string]*discordgo.ApplicationCommandInteractionDataOption, name string) (int, bool) {
	opt, ok := opts[name]
	if !ok || opt == nil {
		return 0, false
	}
	switch v := opt.Value.(type) {
	case float64:
		return int(v), true
	case int64:
		return int(v), true
	case int:
		return v, true
	default:
		return 0, false
	}
}
