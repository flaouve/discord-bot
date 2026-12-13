package rules

import (
	"context"
	"errors"
	"fmt"
	"strings"

	"alpha-bot/internal/bot"
	"alpha-bot/internal/store"
	"github.com/bwmarrin/discordgo"
)

// Service implements /rules view, add, and remove business logic.
type Service struct {
	rules *store.RuleRepo
}

// NewService constructs a rules Service backed by RuleRepo.
func NewService(rules *store.RuleRepo) *Service {
	return &Service{rules: rules}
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
		s.viewRules(ctx, client, i)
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

func (s *Service) viewRules(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
	list, err := s.rules.List(ctx, i.GuildID)
	if err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to load server rules.")
		return
	}
	if len(list) == 0 {
		bot.ReplyEphemeral(client, i.Interaction, "No server rules have been configured yet.")
		return
	}

	var b strings.Builder
	b.WriteString("**Server Rules**\n")
	for _, r := range list {
		fmt.Fprintf(&b, "**%d.** %s\n", r.Number, r.Text)
	}
	bot.ReplyEphemeral(client, i.Interaction, strings.TrimSpace(b.String()))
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
