package rules

import (
	"context"
	"errors"
	"fmt"
	"strconv"
	"strings"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/store"
	"github.com/bwmarrin/discordgo"
)

const (
	rulesUIPrefix    = "rules_ui:"
	rulesModalPrefix = "rules_modal:"
	maxSelectOptions = 25
)

// Service implements /rules view, /rules manage, and interactive rules UI logic.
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
		s.viewRules(ctx, client, i, nil)
		return
	}

	sub := subs[0]
	switch sub.Name {
	case "view":
		s.viewRules(ctx, client, i, optionMap(sub.Options))
	default:
		bot.ReplyEphemeral(client, i.Interaction, "Unknown rules subcommand.")
	}
}

// HandleRulesManage opens the interactive rules manager (Manage Server / Administrator only).
func (s *Service) HandleRulesManage(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
	if i == nil || i.Interaction == nil || i.GuildID == "" {
		return
	}
	if !bot.HasPermission(i.Member, discordgo.PermissionManageGuild) {
		bot.ReplyEphemeral(client, i.Interaction, "You do not have permission to manage server rules.")
		return
	}
	s.openManagePanel(ctx, client, i, false, "")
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
			Description: "No server rules have been configured yet.\nUse `/rules-manage` to create your first server rule.",
		}
		bot.ApplyGuildTheme(embed, theme.EmbedColor, theme.EmbedFooter, bot.DefaultEmbedColor)
		var comps []discordgo.MessageComponent
		if bot.HasPermission(i.Member, discordgo.PermissionManageGuild) {
			comps = manageShortcutRow()
		}
		replyEmbedWithComponents(client, i.Interaction, embed, comps, discordgo.MessageFlagsEphemeral)
		return
	}

	var b strings.Builder
	for _, r := range list {
		fmt.Fprintf(&b, "**%d.** %s\n", r.Number, r.Text)
	}
	embed := &discordgo.MessageEmbed{
		Title:       bot.TruncateRunes(title, 256),
		Description: bot.TruncateRunes(strings.TrimSpace(b.String()), 4096),
	}
	bot.ApplyGuildTheme(embed, theme.EmbedColor, theme.EmbedFooter, bot.DefaultEmbedColor)
	countLabel := ruleCountLabel(len(list))
	if embed.Footer != nil && strings.TrimSpace(embed.Footer.Text) != "" {
		embed.Footer.Text = bot.TruncateRunes(fmt.Sprintf("%s • %s", countLabel, embed.Footer.Text), 2048)
	} else {
		embed.Footer = &discordgo.MessageEmbedFooter{Text: countLabel}
	}
	var comps []discordgo.MessageComponent
	if !isPublic && bot.HasPermission(i.Member, discordgo.PermissionManageGuild) {
		comps = manageShortcutRow()
	}
	replyEmbedWithComponents(client, i.Interaction, embed, comps, flags)
}

func ruleCountLabel(n int) string {
	if n == 1 {
		return "1 rule"
	}
	return fmt.Sprintf("%d rules", n)
}

// HandleRulesComponent handles interactive component callbacks prefixed with "rules_ui:".
func (s *Service) HandleRulesComponent(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
	if i == nil || i.Interaction == nil || i.GuildID == "" {
		return
	}
	if !bot.HasPermission(i.Member, discordgo.PermissionManageGuild) {
		bot.ReplyEphemeral(client, i.Interaction, "You do not have permission to manage server rules.")
		return
	}

	data, ok := componentData(i)
	if !ok {
		return
	}
	action := strings.TrimPrefix(data.CustomID, rulesUIPrefix)
	switch action {
	case "manage":
		s.openManagePanel(ctx, client, i, true, "")
	case "view":
		s.updateToViewPanel(ctx, client, i)
	case "add_modal":
		openAddRuleModal(client, i)
	case "remove_modal":
		openRemoveRuleModal(client, i)
	case "remove_select":
		if len(data.Values) == 0 {
			s.openManagePanel(ctx, client, i, true, "Please select a rule to remove.")
			return
		}
		num, err := strconv.Atoi(strings.TrimSpace(data.Values[0]))
		if err != nil || num < 1 {
			s.openManagePanel(ctx, client, i, true, "Invalid rule number selected.")
			return
		}
		err = s.rules.Remove(ctx, i.GuildID, num)
		if errors.Is(err, store.ErrRuleNotFound) {
			s.openManagePanel(ctx, client, i, true, fmt.Sprintf("Rule #%d does not exist.", num))
			return
		}
		if err != nil {
			bot.ReplyEphemeral(client, i.Interaction, "Failed to remove rule.")
			return
		}
		s.openManagePanel(ctx, client, i, true, fmt.Sprintf("Removed rule **#%d**.", num))
	default:
		bot.ReplyEphemeral(client, i.Interaction, "Unknown rules action.")
	}
}

// HandleRulesModal handles modal submissions prefixed with "rules_modal:".
func (s *Service) HandleRulesModal(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
	if i == nil || i.Interaction == nil || i.GuildID == "" {
		return
	}
	if !bot.HasPermission(i.Member, discordgo.PermissionManageGuild) {
		bot.ReplyEphemeral(client, i.Interaction, "You do not have permission to manage server rules.")
		return
	}

	data, ok := modalData(i)
	if !ok {
		bot.ReplyEphemeral(client, i.Interaction, "Invalid modal submission.")
		return
	}
	fields := modalFieldValues(data.Components)
	action := strings.TrimPrefix(data.CustomID, rulesModalPrefix)

	switch action {
	case "add":
		text := strings.TrimSpace(fields["text"])
		if text == "" {
			bot.ReplyEphemeral(client, i.Interaction, "Rule text cannot be empty.")
			return
		}
		numRaw := strings.TrimSpace(fields["number"])
		var (
			rule store.Rule
			err  error
		)
		if numRaw != "" {
			num, convErr := strconv.Atoi(numRaw)
			if convErr != nil || num < 1 {
				bot.ReplyEphemeral(client, i.Interaction, "Rule number must be a positive integer (>= 1).")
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
		s.openManagePanel(ctx, client, i, true, fmt.Sprintf("Saved rule **#%d**.", rule.Number))

	case "remove":
		num, convErr := strconv.Atoi(strings.TrimSpace(fields["number"]))
		if convErr != nil || num < 1 {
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
		s.openManagePanel(ctx, client, i, true, fmt.Sprintf("Removed rule **#%d**.", num))

	default:
		bot.ReplyEphemeral(client, i.Interaction, "Unknown rules modal.")
	}
}

func (s *Service) openManagePanel(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate, update bool, notice string) {
	list, err := s.rules.List(ctx, i.GuildID)
	if err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to load server rules.")
		return
	}
	theme := s.loadTheme(ctx, i.GuildID)
	embed, comps := buildManagePanel(theme, list, notice)
	if update {
		updateEmbedWithComponents(client, i.Interaction, embed, comps)
		return
	}
	replyEmbedWithComponents(client, i.Interaction, embed, comps, discordgo.MessageFlagsEphemeral)
}

func (s *Service) updateToViewPanel(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
	list, err := s.rules.List(ctx, i.GuildID)
	if err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to load server rules.")
		return
	}
	theme := s.loadTheme(ctx, i.GuildID)
	title := strings.TrimSpace(theme.RulesTitle)
	if title == "" {
		title = "Server Rules"
	}

	var embed *discordgo.MessageEmbed
	if len(list) == 0 {
		embed = &discordgo.MessageEmbed{
			Title:       title,
			Description: "No server rules have been configured yet.\nUse `/rules-manage` to create your first server rule.",
		}
		bot.ApplyGuildTheme(embed, theme.EmbedColor, theme.EmbedFooter, bot.DefaultEmbedColor)
	} else {
		var b strings.Builder
		for _, r := range list {
			fmt.Fprintf(&b, "**%d.** %s\n", r.Number, r.Text)
		}
		embed = &discordgo.MessageEmbed{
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
	}

	updateEmbedWithComponents(client, i.Interaction, embed, manageShortcutRow())
}

func (s *Service) loadTheme(ctx context.Context, guildID string) store.GuildSettings {
	var theme store.GuildSettings
	if s.guilds != nil && guildID != "" {
		if loaded, err := s.guilds.Get(ctx, guildID); err == nil {
			theme = loaded
		}
	}
	return theme
}

func manageShortcutRow() []discordgo.MessageComponent {
	return []discordgo.MessageComponent{
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.Button{
					Label:    "Manage Rules",
					Style:    discordgo.SecondaryButton,
					CustomID: rulesUIPrefix + "manage",
				},
			},
		},
	}
}

func buildManagePanel(theme store.GuildSettings, list []store.Rule, notice string) (*discordgo.MessageEmbed, []discordgo.MessageComponent) {
	statusLine := "⚪ No rules configured yet."
	if len(list) > 0 {
		statusLine = fmt.Sprintf("🟢 **%s** configured.", ruleCountLabel(len(list)))
	}

	var b strings.Builder
	b.WriteString(statusLine)
	if notice != "" {
		b.WriteString("\n\n> ")
		b.WriteString(notice)
	}
	if len(list) > 0 {
		b.WriteString("\n\n")
		for _, r := range list {
			fmt.Fprintf(&b, "**%d.** %s\n", r.Number, r.Text)
		}
	} else {
		b.WriteString("\n\nClick **Add / Edit Rule** below to create your first server rule.")
	}

	title := strings.TrimSpace(theme.RulesTitle)
	if title == "" {
		title = "Server Rules"
	}
	embed := &discordgo.MessageEmbed{
		Title:       title + " — Manager",
		Description: strings.TrimSpace(b.String()),
	}
	bot.ApplyGuildTheme(embed, theme.EmbedColor, theme.EmbedFooter, bot.DefaultEmbedColor)

	var components []discordgo.MessageComponent
	if len(list) > 0 && len(list) <= maxSelectOptions {
		opts := make([]discordgo.SelectMenuOption, 0, len(list))
		for _, r := range list {
			label := fmt.Sprintf("#%d — %s", r.Number, truncateRuleLabel(r.Text, 80))
			opts = append(opts, discordgo.SelectMenuOption{
				Label: label,
				Value: strconv.Itoa(r.Number),
			})
		}
		components = append(components, discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.SelectMenu{
					MenuType:    discordgo.StringSelectMenu,
					CustomID:    rulesUIPrefix + "remove_select",
					Placeholder: "Select a rule to remove...",
					Options:     opts,
				},
			},
		})
	}

	buttons := []discordgo.MessageComponent{
		discordgo.Button{
			Label:    "Add / Edit Rule",
			Style:    discordgo.PrimaryButton,
			CustomID: rulesUIPrefix + "add_modal",
		},
	}
	if len(list) > maxSelectOptions {
		buttons = append(buttons, discordgo.Button{
			Label:    "Remove by #",
			Style:    discordgo.DangerButton,
			CustomID: rulesUIPrefix + "remove_modal",
		})
	}
	buttons = append(buttons, discordgo.Button{
		Label:    "Back to View",
		Style:    discordgo.SecondaryButton,
		CustomID: rulesUIPrefix + "view",
	})

	components = append(components, discordgo.ActionsRow{Components: buttons})
	return embed, components
}

func truncateRuleLabel(s string, maxLen int) string {
	s = strings.TrimSpace(strings.ReplaceAll(s, "\n", " "))
	return bot.TruncateRunes(s, maxLen)
}

func openAddRuleModal(client bot.DiscordClient, i *discordgo.InteractionCreate) {
	if client == nil || i == nil || i.Interaction == nil {
		return
	}
	_ = client.InteractionRespond(i.Interaction, &discordgo.InteractionResponse{
		Type: discordgo.InteractionResponseModal,
		Data: &discordgo.InteractionResponseData{
			CustomID: rulesModalPrefix + "add",
			Title:    "Add or Edit Rule",
			Components: []discordgo.MessageComponent{
				discordgo.ActionsRow{
					Components: []discordgo.MessageComponent{
						discordgo.TextInput{
							CustomID:    "number",
							Label:       "Rule Number (optional, leave empty = auto)",
							Style:       discordgo.TextInputShort,
							Placeholder: "e.g. 1",
							Required:    false,
							MaxLength:   6,
						},
					},
				},
				discordgo.ActionsRow{
					Components: []discordgo.MessageComponent{
						discordgo.TextInput{
							CustomID:    "text",
							Label:       "Rule Text",
							Style:       discordgo.TextInputParagraph,
							Placeholder: "Describe the server rule...",
							Required:    true,
							MaxLength:   1000,
						},
					},
				},
			},
		},
	})
}

func openRemoveRuleModal(client bot.DiscordClient, i *discordgo.InteractionCreate) {
	if client == nil || i == nil || i.Interaction == nil {
		return
	}
	_ = client.InteractionRespond(i.Interaction, &discordgo.InteractionResponse{
		Type: discordgo.InteractionResponseModal,
		Data: &discordgo.InteractionResponseData{
			CustomID: rulesModalPrefix + "remove",
			Title:    "Remove Rule",
			Components: []discordgo.MessageComponent{
				discordgo.ActionsRow{
					Components: []discordgo.MessageComponent{
						discordgo.TextInput{
							CustomID:    "number",
							Label:       "Rule Number to Remove",
							Style:       discordgo.TextInputShort,
							Placeholder: "e.g. 1",
							Required:    true,
							MaxLength:   6,
						},
					},
				},
			},
		},
	})
}

func componentData(i *discordgo.InteractionCreate) (discordgo.MessageComponentInteractionData, bool) {
	if i == nil || i.Interaction == nil {
		return discordgo.MessageComponentInteractionData{}, false
	}
	data, ok := i.Data.(discordgo.MessageComponentInteractionData)
	return data, ok
}

func modalData(i *discordgo.InteractionCreate) (discordgo.ModalSubmitInteractionData, bool) {
	if i == nil || i.Interaction == nil {
		return discordgo.ModalSubmitInteractionData{}, false
	}
	switch d := i.Data.(type) {
	case discordgo.ModalSubmitInteractionData:
		return d, true
	case *discordgo.ModalSubmitInteractionData:
		if d == nil {
			return discordgo.ModalSubmitInteractionData{}, false
		}
		return *d, true
	default:
		return discordgo.ModalSubmitInteractionData{}, false
	}
}

func modalFieldValues(rows []discordgo.MessageComponent) map[string]string {
	out := make(map[string]string)
	for _, row := range rows {
		var comps []discordgo.MessageComponent
		switch r := row.(type) {
		case discordgo.ActionsRow:
			comps = r.Components
		case *discordgo.ActionsRow:
			if r != nil {
				comps = r.Components
			}
		}
		for _, c := range comps {
			switch ti := c.(type) {
			case discordgo.TextInput:
				out[ti.CustomID] = ti.Value
			case *discordgo.TextInput:
				if ti != nil {
					out[ti.CustomID] = ti.Value
				}
			}
		}
	}
	return out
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
	replyEmbedWithComponents(client, i, embed, nil, flags)
}

func replyEmbedWithComponents(client bot.DiscordClient, i *discordgo.Interaction, embed *discordgo.MessageEmbed, components []discordgo.MessageComponent, flags discordgo.MessageFlags) {
	if client == nil || i == nil || embed == nil {
		return
	}
	_ = client.InteractionRespond(i, &discordgo.InteractionResponse{
		Type: discordgo.InteractionResponseChannelMessageWithSource,
		Data: &discordgo.InteractionResponseData{
			Embeds:     []*discordgo.MessageEmbed{embed},
			Components: components,
			Flags:      flags,
		},
	})
}

func updateEmbedWithComponents(client bot.DiscordClient, i *discordgo.Interaction, embed *discordgo.MessageEmbed, components []discordgo.MessageComponent) {
	if client == nil || i == nil || embed == nil {
		return
	}
	_ = client.InteractionRespond(i, &discordgo.InteractionResponse{
		Type: discordgo.InteractionResponseUpdateMessage,
		Data: &discordgo.InteractionResponseData{
			Embeds:     []*discordgo.MessageEmbed{embed},
			Components: components,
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
