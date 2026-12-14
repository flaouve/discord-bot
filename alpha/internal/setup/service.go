package setup

import (
	"context"
	"fmt"
	"strings"
	"unicode/utf8"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/store"
	"github.com/bwmarrin/discordgo"
)

const maxSettingsSummaryLen = 2000

// Service implements /setup and /settings business logic.
type Service struct {
	guilds  *store.GuildRepo
	logs    *store.LogRepo
	botName string
}

// NewService constructs a setup Service backed by GuildRepo and the configured bot display name.
func NewService(guilds *store.GuildRepo, botName string) *Service {
	return NewServiceWithLogs(guilds, nil, botName)
}

// NewServiceWithLogs constructs a setup Service backed by GuildRepo, LogRepo, and botName.
func NewServiceWithLogs(guilds *store.GuildRepo, logs *store.LogRepo, botName string) *Service {
	if botName == "" {
		botName = "Kekse"
	}
	return &Service{guilds: guilds, logs: logs, botName: botName}
}

// Setup applies any provided server settings in one command, preserving omitted fields.
func (s *Service) Setup(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
	if i == nil || i.Interaction == nil || i.GuildID == "" {
		return
	}
	if !bot.HasPermission(i.Member, discordgo.PermissionManageGuild) {
		bot.ReplyEphemeral(client, i.Interaction, "You do not have permission to manage server settings.")
		return
	}

	data, ok := commandData(i)
	if !ok {
		return
	}
	opts := optionMap(data.Options)
	s.applyUpdates(ctx, client, i, opts, "Setup complete")
}

func (s *Service) applyUpdates(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate, opts map[string]*discordgo.ApplicationCommandInteractionDataOption, heading string) {
	cfg, err := s.guilds.Get(ctx, i.GuildID)
	if err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to load server settings.")
		return
	}

	if v, ok := stringOption(opts, "modlog_channel"); ok {
		cfg.ModlogChannelID = v
	}
	if v, ok := stringOption(opts, "welcome_channel"); ok {
		cfg.WelcomeChannelID = v
	}
	if v, ok := stringOption(opts, "welcome_message"); ok {
		cfg.WelcomeMessage = v
	}
	if v, ok := stringOption(opts, "autorole"); ok {
		cfg.AutoroleID = v
	}
	if nick, ok := stringOption(opts, "bot_nickname"); ok {
		nick = strings.TrimSpace(nick)
		if err := client.GuildMemberNickname(i.GuildID, "@me", nick); err != nil {
			bot.ReplyEphemeral(client, i.Interaction, "Failed to update bot server nickname: "+err.Error())
			return
		}
		cfg.BotNickname = nick
	}

	if err := s.guilds.Upsert(ctx, cfg); err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to save server settings.")
		return
	}

	var logCfgPtr *store.LogSettings
	if s.logs != nil {
		if logCfg, err := s.logs.Get(ctx, i.GuildID); err == nil {
			logCfgPtr = &logCfg
		}
	}

	bot.ReplyEphemeral(client, i.Interaction, s.formatSummary(heading, cfg, logCfgPtr))
}

func (s *Service) formatSummary(heading string, cfg store.GuildSettings, logCfg *store.LogSettings) string {
	ch := func(id string) string {
		if id == "" {
			return "Not set"
		}
		return "<#" + id + ">"
	}
	role := func(id string) string {
		if id == "" {
			return "Not set"
		}
		return "<@&" + id + ">"
	}
	text := func(v, fallback string) string {
		if v == "" {
			return fallback
		}
		return v
	}

	summary := fmt.Sprintf(
		"**%s** (%s)\n• Modlog Channel: %s\n• Welcome Channel: %s\n• Welcome Message: %s\n• Autorole: %s\n• Server Bot Nickname: %s\n• Embed Color: %s\n• Embed Footer: %s\n• Welcome Title: %s\n• Rules Title: %s\n• Modlog Title: %s",
		heading,
		s.botName,
		ch(cfg.ModlogChannelID),
		ch(cfg.WelcomeChannelID),
		text(cfg.WelcomeMessage, "Not set"),
		role(cfg.AutoroleID),
		text(cfg.BotNickname, s.botName+" (default)"),
		text(cfg.EmbedColor, "#5865F2 (default)"),
		text(cfg.EmbedFooter, "Not set"),
		text(cfg.WelcomeTitle, "Welcome! (default)"),
		text(cfg.RulesTitle, "Server Rules (default)"),
		text(cfg.ModlogTitle, "Moderation: {action} (default)"),
	)

	if logCfg != nil {
		summary += "\n\n" + formatLoggingSummary(*logCfg, cfg.ModlogChannelID)
	}

	return truncateSummary(summary, maxSettingsSummaryLen)
}

func formatLoggingSummary(logCfg store.LogSettings, legacyModlogID string) string {
	var b strings.Builder
	b.WriteString("**Logging Configuration**\n")

	switch logCfg.RoutingMode {
	case store.RoutingModePerEvent:
		b.WriteString("• Routing Mode: Per-Event (`per_event`)\n")
		var evParts []string
		for _, ev := range store.AllEvents() {
			if e, ok := logCfg.Events[ev]; ok && e.ChannelID != "" {
				evParts = append(evParts, fmt.Sprintf("`%s`: <#%s>", ev, e.ChannelID))
			}
		}
		if len(evParts) == 0 {
			b.WriteString("• Event Channels: None configured\n")
		} else {
			const maxSample = 8
			sample := evParts
			extra := ""
			if len(evParts) > maxSample {
				sample = evParts[:maxSample]
				extra = fmt.Sprintf(" (+%d more)", len(evParts)-maxSample)
			}
			b.WriteString(fmt.Sprintf("• Event Channels (%d): %s%s\n", len(evParts), strings.Join(sample, ", "), extra))
		}
		var catParts []string
		for _, cat := range store.AllCategories() {
			chID := logCfg.ResolveChannel(cat, legacyModlogID)
			if chID != "" {
				suffix := ""
				if c, ok := logCfg.Categories[cat]; (!ok || c.ChannelID == "") && cat == store.LogCatModeration && legacyModlogID != "" {
					suffix = " (modlog fallback)"
				}
				catParts = append(catParts, fmt.Sprintf("%s: <#%s>%s", store.CategoryLabel(cat), chID, suffix))
			}
		}
		if len(catParts) > 0 {
			b.WriteString("• Category Fallbacks: " + strings.Join(catParts, ", ") + "\n")
		}
	case store.RoutingModePerCategory:
		b.WriteString("• Routing Mode: Per-Category (`per_category`)\n")
		var chParts []string
		for _, cat := range store.AllCategories() {
			chID := logCfg.ResolveChannel(cat, legacyModlogID)
			if chID != "" {
				suffix := ""
				if c, ok := logCfg.Categories[cat]; (!ok || c.ChannelID == "") && cat == store.LogCatModeration && legacyModlogID != "" {
					suffix = " (modlog fallback)"
				}
				chParts = append(chParts, fmt.Sprintf("%s: <#%s>%s", store.CategoryLabel(cat), chID, suffix))
			}
		}
		if len(chParts) == 0 {
			b.WriteString("• Category Channels: None configured\n")
		} else {
			b.WriteString("• Category Channels: " + strings.Join(chParts, ", ") + "\n")
		}
	default:
		b.WriteString("• Routing Mode: Single (`single`)\n")
		chDisplay := "Not set"
		if logCfg.SingleChannelID != "" {
			chDisplay = "<#" + logCfg.SingleChannelID + ">"
		} else if legacyModlogID != "" {
			chDisplay = "<#" + legacyModlogID + "> (moderation fallback)"
		}
		b.WriteString("• Single Channel: " + chDisplay + "\n")
	}

	b.WriteString("• Global Format: " + formatModeLabel(logCfg.GlobalEmbed) + "\n")

	var enabledCats []string
	for _, cat := range store.AllCategories() {
		catOn := categoryEffectiveEnabled(logCfg, cat)
		events := store.EventsForCategory(cat)
		enabledCount := 0
		for _, ev := range events {
			if logCfg.IsEventEnabled(ev) {
				enabledCount++
			}
		}
		if catOn {
			if enabledCount < len(events) {
				enabledCats = append(enabledCats, fmt.Sprintf("%s (%d/%d events)", store.CategoryLabel(cat), enabledCount, len(events)))
			} else {
				enabledCats = append(enabledCats, store.CategoryLabel(cat))
			}
		} else if enabledCount > 0 {
			enabledCats = append(enabledCats, fmt.Sprintf("%s (partial: %d/%d)", store.CategoryLabel(cat), enabledCount, len(events)))
		}
	}
	if len(enabledCats) == 0 {
		b.WriteString("• Enabled Categories: None")
	} else {
		b.WriteString("• Enabled Categories: " + strings.Join(enabledCats, ", "))
	}
	return b.String()
}

func truncateSummary(s string, maxBytes int) string {
	if maxBytes <= 0 {
		return ""
	}
	if len(s) <= maxBytes {
		return s
	}
	if maxBytes <= 3 {
		limit := maxBytes
		for limit > 0 && !utf8.RuneStart(s[limit]) {
			limit--
		}
		return s[:limit]
	}
	limit := maxBytes - 3
	for limit > 0 && !utf8.RuneStart(s[limit]) {
		limit--
	}
	return s[:limit] + "..."
}

// SendAnnouncementEmbed posts a custom announcement embed to the target (or current) channel.
func (s *Service) SendAnnouncementEmbed(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
	if i == nil || i.Interaction == nil || i.GuildID == "" {
		return
	}
	if !bot.HasPermission(i.Member, discordgo.PermissionManageGuild) {
		bot.ReplyEphemeral(client, i.Interaction, "You do not have permission to send announcement embeds.")
		return
	}
	data, ok := commandData(i)
	if !ok {
		return
	}
	opts := optionMap(data.Options)
	title, _ := stringOption(opts, "title")
	desc, _ := stringOption(opts, "description")
	title = strings.TrimSpace(title)
	desc = strings.ReplaceAll(strings.TrimSpace(desc), `\n`, "\n")
	if title == "" || desc == "" {
		bot.ReplyEphemeral(client, i.Interaction, "Title and description are required.")
		return
	}

	targetCh, ok := stringOption(opts, "channel")
	if !ok || targetCh == "" {
		targetCh = i.ChannelID
	}

	var theme store.GuildSettings
	if s.guilds != nil {
		if loaded, err := s.guilds.Get(ctx, i.GuildID); err == nil {
			theme = loaded
		}
	}

	colorHex := theme.EmbedColor
	if overrideColor, ok := stringOption(opts, "color"); ok && strings.TrimSpace(overrideColor) != "" {
		if _, err := bot.ParseHexColor(overrideColor, bot.DefaultEmbedColor); err != nil {
			bot.ReplyEphemeral(client, i.Interaction, err.Error())
			return
		}
		colorHex = overrideColor
	}

	footer := theme.EmbedFooter
	if overrideFooter, ok := stringOption(opts, "footer"); ok {
		footer = strings.TrimSpace(overrideFooter)
	}

	embed := &discordgo.MessageEmbed{
		Title:       title,
		Description: desc,
	}
	bot.ApplyGuildTheme(embed, colorHex, footer, bot.DefaultEmbedColor)
	sanitizeEmbedBounds(embed)

	if _, err := client.ChannelMessageSendEmbed(targetCh, embed); err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to send embed: "+err.Error())
		return
	}
	bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Announcement embed sent to <#%s>.", targetCh))
}

func commandData(i *discordgo.InteractionCreate) (discordgo.ApplicationCommandInteractionData, bool) {
	if i == nil || i.Interaction == nil || i.Data == nil {
		return discordgo.ApplicationCommandInteractionData{}, false
	}
	switch d := i.Data.(type) {
	case discordgo.ApplicationCommandInteractionData:
		return d, true
	case *discordgo.ApplicationCommandInteractionData:
		if d == nil {
			return discordgo.ApplicationCommandInteractionData{}, false
		}
		return *d, true
	default:
		return discordgo.ApplicationCommandInteractionData{}, false
	}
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

func formatModeLabel(embed bool) string {
	if embed {
		return "Embed"
	}
	return "Plain Text"
}

func categoryEffectiveEnabled(settings store.LogSettings, cat store.LogCategory) bool {
	if c, ok := settings.Categories[cat]; ok && c.Enabled != nil {
		return *c.Enabled
	}
	return store.DefaultCategoryEnabled(cat)
}
