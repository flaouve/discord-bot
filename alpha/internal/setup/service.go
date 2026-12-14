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

// HandleSettings dispatches /settings subcommands (view, set, profile, embed, logs, log_toggle, log_channel, log_format).
func (s *Service) HandleSettings(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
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
	subs := data.Options
	if len(subs) == 0 || subs[0] == nil {
		bot.ReplyEphemeral(client, i.Interaction, "Please choose a subcommand: `view`, `set`, `profile`, `embed`, `logs`, `log_toggle`, `log_channel`, or `log_format`.")
		return
	}

	sub := subs[0]
	switch sub.Name {
	case "view":
		s.viewSettings(ctx, client, i)
	case "set":
		s.applyUpdates(ctx, client, i, optionMap(sub.Options), "Settings updated")
	case "profile":
		s.updateProfile(ctx, client, i, optionMap(sub.Options))
	case "embed":
		s.updateEmbedTheme(ctx, client, i, optionMap(sub.Options))
	case "logs":
		s.openLogPanel(ctx, client, i, optionMap(sub.Options))
	case "log_toggle":
		s.logToggle(ctx, client, i, optionMap(sub.Options))
	case "log_channel":
		s.logChannel(ctx, client, i, optionMap(sub.Options))
	case "log_format":
		s.logFormat(ctx, client, i, optionMap(sub.Options))
	default:
		bot.ReplyEphemeral(client, i.Interaction, "Unknown settings subcommand.")
	}
}

const maxAutocompleteChoices = 25

// HandleSettingsAutocomplete responds to autocomplete requests for /settings subcommands.
func (s *Service) HandleSettingsAutocomplete(_ context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
	if i == nil || i.Interaction == nil || client == nil {
		return
	}

	respondChoices := func(choices []*discordgo.ApplicationCommandOptionChoice) {
		if choices == nil {
			choices = []*discordgo.ApplicationCommandOptionChoice{}
		}
		_ = client.InteractionRespond(i.Interaction, &discordgo.InteractionResponse{
			Type: discordgo.InteractionApplicationCommandAutocompleteResult,
			Data: &discordgo.InteractionResponseData{
				Choices: choices,
			},
		})
	}

	if i.GuildID == "" || !bot.HasPermission(i.Member, discordgo.PermissionManageGuild) {
		respondChoices(nil)
		return
	}

	data, ok := commandData(i)
	if !ok {
		respondChoices(nil)
		return
	}
	subs := data.Options
	if len(subs) == 0 || subs[0] == nil {
		respondChoices(nil)
		return
	}

	sub := subs[0]
	switch sub.Name {
	case "log_toggle", "log_channel", "log_format":
	default:
		respondChoices(nil)
		return
	}

	var (
		catStr       string
		focusedName  string
		focusedQuery string
	)
	for _, opt := range sub.Options {
		if opt == nil {
			continue
		}
		if opt.Name == "category" {
			if v, ok := opt.Value.(string); ok {
				catStr = strings.ToLower(strings.TrimSpace(v))
			}
		}
		if opt.Focused {
			focusedName = opt.Name
			if v, ok := opt.Value.(string); ok {
				focusedQuery = strings.ToLower(strings.TrimSpace(v))
			}
		}
	}

	if focusedName != "event" {
		respondChoices(nil)
		return
	}

	var candidates []store.LogEventType
	if catStr != "" && store.IsValidCategory(store.LogCategory(catStr)) {
		candidates = store.EventsForCategory(store.LogCategory(catStr))
	} else {
		candidates = store.AllEvents()
	}

	choices := make([]*discordgo.ApplicationCommandOptionChoice, 0, maxAutocompleteChoices)
	for _, ev := range candidates {
		label := store.EventLabel(ev)
		if focusedQuery != "" &&
			!strings.Contains(strings.ToLower(string(ev)), focusedQuery) &&
			!strings.Contains(strings.ToLower(label), focusedQuery) {
			continue
		}
		choices = append(choices, &discordgo.ApplicationCommandOptionChoice{
			Name:  truncateSummary(fmt.Sprintf("%s (%s)", label, ev), 100),
			Value: string(ev),
		})
		if len(choices) >= maxAutocompleteChoices {
			break
		}
	}

	respondChoices(choices)
}

func (s *Service) viewSettings(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
	cfg, err := s.guilds.Get(ctx, i.GuildID)
	if err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to load server settings.")
		return
	}
	var logCfgPtr *store.LogSettings
	if s.logs != nil {
		logCfg, err := s.logs.Get(ctx, i.GuildID)
		if err != nil {
			bot.ReplyEphemeral(client, i.Interaction, "Failed to load logging settings.")
			return
		}
		logCfgPtr = &logCfg
	}
	bot.ReplyEphemeral(client, i.Interaction, s.formatSummary("Current Settings", cfg, logCfgPtr))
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

func (s *Service) updateProfile(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate, opts map[string]*discordgo.ApplicationCommandInteractionDataOption) {
	nick, _ := stringOption(opts, "nickname")
	nick = strings.TrimSpace(nick)

	if err := client.GuildMemberNickname(i.GuildID, "@me", nick); err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to update bot server profile: "+err.Error())
		return
	}

	cfg, err := s.guilds.Get(ctx, i.GuildID)
	if err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to load server settings.")
		return
	}
	cfg.BotNickname = nick
	if err := s.guilds.Upsert(ctx, cfg); err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to save server profile.")
		return
	}

	if nick == "" {
		bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Bot server nickname reset to default (%s).", s.botName))
		return
	}
	bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Bot server nickname updated to **%s**.", nick))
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

func (s *Service) updateEmbedTheme(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate, opts map[string]*discordgo.ApplicationCommandInteractionDataOption) {
	cfg, err := s.guilds.Get(ctx, i.GuildID)
	if err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to load server settings.")
		return
	}

	if v, ok := stringOption(opts, "color"); ok {
		v = strings.TrimSpace(v)
		if v != "" {
			if _, err := bot.ParseHexColor(v, bot.DefaultEmbedColor); err != nil {
				bot.ReplyEphemeral(client, i.Interaction, err.Error())
				return
			}
			if !strings.HasPrefix(v, "#") {
				v = "#" + v
			}
		}
		cfg.EmbedColor = strings.ToUpper(v)
	}
	if v, ok := stringOption(opts, "footer"); ok {
		cfg.EmbedFooter = strings.TrimSpace(v)
	}
	if v, ok := stringOption(opts, "welcome_title"); ok {
		cfg.WelcomeTitle = strings.TrimSpace(v)
	}
	if v, ok := stringOption(opts, "rules_title"); ok {
		cfg.RulesTitle = strings.TrimSpace(v)
	}
	if v, ok := stringOption(opts, "modlog_title"); ok {
		cfg.ModlogTitle = strings.TrimSpace(v)
	}

	if err := s.guilds.Upsert(ctx, cfg); err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to save embed settings.")
		return
	}

	var logCfgPtr *store.LogSettings
	if s.logs != nil {
		if logCfg, err := s.logs.Get(ctx, i.GuildID); err == nil {
			logCfgPtr = &logCfg
		}
	}
	bot.ReplyEphemeral(client, i.Interaction, s.formatSummary("Embed Settings Updated", cfg, logCfgPtr))
}

func (s *Service) logToggle(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate, opts map[string]*discordgo.ApplicationCommandInteractionDataOption) {
	if s.logs == nil {
		bot.ReplyEphemeral(client, i.Interaction, "Event logging is not configured.")
		return
	}

	enabled, ok := boolOption(opts, "enabled")
	if !ok {
		bot.ReplyEphemeral(client, i.Interaction, "Missing required `enabled` option.")
		return
	}

	catRaw, _ := stringOption(opts, "category")
	evRaw, _ := stringOption(opts, "event")
	catStr := strings.ToLower(strings.TrimSpace(catRaw))
	evStr := strings.ToLower(strings.TrimSpace(evRaw))

	if catStr == "" && evStr == "" {
		bot.ReplyEphemeral(client, i.Interaction, "Please provide a `category` or an `event` to toggle.")
		return
	}

	if catStr != "" && !store.IsValidCategory(store.LogCategory(catStr)) {
		bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Unknown logging category %q.", catRaw))
		return
	}

	if evStr != "" {
		ev := store.LogEventType(evStr)
		if !store.IsValidEventType(ev) {
			bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Unknown logging event %q. Use `/settings logs` to browse event keys.", evRaw))
			return
		}
		if catStr != "" {
			ownerCat, _ := store.CategoryForEvent(ev)
			if ownerCat != store.LogCategory(catStr) {
				bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Event `%s` belongs to **%s**, not **%s**.", ev, store.CategoryLabel(ownerCat), store.CategoryLabel(store.LogCategory(catStr))))
				return
			}
		}
		if err := s.logs.SetEventEnabled(ctx, i.GuildID, ev, enabled); err != nil {
			bot.ReplyEphemeral(client, i.Interaction, "Failed to update event logging setting.")
			return
		}
		bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Event **%s** (`%s`) logging **%s**.", store.EventLabel(ev), ev, enabledWord(enabled)))
		return
	}

	cat := store.LogCategory(catStr)
	if err := s.logs.SetCategoryEnabled(ctx, i.GuildID, cat, enabled); err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to update category logging setting.")
		return
	}
	bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Category **%s** (`%s`) logging **%s**.", store.CategoryLabel(cat), cat, enabledWord(enabled)))
}

func (s *Service) logChannel(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate, opts map[string]*discordgo.ApplicationCommandInteractionDataOption) {
	if s.logs == nil {
		bot.ReplyEphemeral(client, i.Interaction, "Event logging is not configured.")
		return
	}

	modeRaw, _ := stringOption(opts, "mode")
	catRaw, _ := stringOption(opts, "category")
	evRaw, _ := stringOption(opts, "event")
	chRaw, _ := stringOption(opts, "channel")

	modeStr := strings.ToLower(strings.TrimSpace(modeRaw))
	catStr := strings.ToLower(strings.TrimSpace(catRaw))
	evStr := strings.ToLower(strings.TrimSpace(evRaw))
	chID := strings.TrimSpace(chRaw)

	if modeStr != "" && !store.IsValidRoutingMode(store.RoutingMode(modeStr)) {
		bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Invalid routing mode %q. Choose `single`, `per_category`, or `per_event`.", modeRaw))
		return
	}
	if catStr != "" && !store.IsValidCategory(store.LogCategory(catStr)) {
		bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Unknown logging category %q.", catRaw))
		return
	}
	if evStr != "" {
		ev := store.LogEventType(evStr)
		if !store.IsValidEventType(ev) {
			bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Unknown logging event %q. Use `/settings logs` to browse event keys.", evRaw))
			return
		}
		if catStr != "" {
			ownerCat, _ := store.CategoryForEvent(ev)
			if ownerCat != store.LogCategory(catStr) {
				bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Event `%s` belongs to **%s**, not **%s**.", ev, store.CategoryLabel(ownerCat), store.CategoryLabel(store.LogCategory(catStr))))
				return
			}
		}
	}

	if modeStr != "" {
		if err := s.logs.SetRoutingMode(ctx, i.GuildID, store.RoutingMode(modeStr)); err != nil {
			bot.ReplyEphemeral(client, i.Interaction, "Failed to update log routing mode.")
			return
		}
	}

	if evStr != "" {
		ev := store.LogEventType(evStr)
		if err := s.logs.SetEventChannel(ctx, i.GuildID, ev, chID); err != nil {
			bot.ReplyEphemeral(client, i.Interaction, "Failed to update event log channel.")
			return
		}
		if modeStr == "" && chID != "" {
			if err := s.logs.SetRoutingMode(ctx, i.GuildID, store.RoutingModePerEvent); err != nil {
				bot.ReplyEphemeral(client, i.Interaction, "Failed to switch routing mode to per-event.")
				return
			}
		}
	} else if catStr != "" {
		cat := store.LogCategory(catStr)
		if err := s.logs.SetCategoryChannel(ctx, i.GuildID, cat, chID); err != nil {
			bot.ReplyEphemeral(client, i.Interaction, "Failed to update category log channel.")
			return
		}
		if modeStr == "" && chID != "" {
			if err := s.logs.SetRoutingMode(ctx, i.GuildID, store.RoutingModePerCategory); err != nil {
				bot.ReplyEphemeral(client, i.Interaction, "Failed to switch routing mode to per-category.")
				return
			}
		}
	} else if chID != "" || modeStr == "" {
		if err := s.logs.SetSingleChannel(ctx, i.GuildID, chID); err != nil {
			bot.ReplyEphemeral(client, i.Interaction, "Failed to update single log channel.")
			return
		}
		if chID != "" && modeStr == "" {
			if err := s.logs.SetRoutingMode(ctx, i.GuildID, store.RoutingModeSingle); err != nil {
				bot.ReplyEphemeral(client, i.Interaction, "Failed to switch routing mode to single.")
				return
			}
		}
	}

	logCfg, err := s.logs.Get(ctx, i.GuildID)
	if err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Log channel settings updated, but failed to reload summary.")
		return
	}
	var legacyModlogID string
	if s.guilds != nil {
		if guildCfg, err := s.guilds.Get(ctx, i.GuildID); err == nil {
			legacyModlogID = guildCfg.ModlogChannelID
		}
	}
	bot.ReplyEphemeral(client, i.Interaction, truncateSummary("Log channel routing updated.\n\n"+formatLoggingSummary(logCfg, legacyModlogID), maxSettingsSummaryLen))
}

func (s *Service) logFormat(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate, opts map[string]*discordgo.ApplicationCommandInteractionDataOption) {
	if s.logs == nil {
		bot.ReplyEphemeral(client, i.Interaction, "Event logging is not configured.")
		return
	}

	embedVal, ok := boolOption(opts, "embed")
	if !ok {
		bot.ReplyEphemeral(client, i.Interaction, "Missing required `embed` option.")
		return
	}

	catRaw, _ := stringOption(opts, "category")
	evRaw, _ := stringOption(opts, "event")
	resetVal, _ := boolOption(opts, "reset")

	catStr := strings.ToLower(strings.TrimSpace(catRaw))
	evStr := strings.ToLower(strings.TrimSpace(evRaw))

	if catStr != "" && !store.IsValidCategory(store.LogCategory(catStr)) {
		bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Unknown logging category %q.", catRaw))
		return
	}

	if evStr != "" {
		ev := store.LogEventType(evStr)
		if !store.IsValidEventType(ev) {
			bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Unknown logging event %q. Use `/settings logs` to browse event keys.", evRaw))
			return
		}
		if catStr != "" {
			ownerCat, _ := store.CategoryForEvent(ev)
			if ownerCat != store.LogCategory(catStr) {
				bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Event `%s` belongs to **%s**, not **%s**.", ev, store.CategoryLabel(ownerCat), store.CategoryLabel(store.LogCategory(catStr))))
				return
			}
		}
		var override *bool
		if !resetVal {
			override = &embedVal
		}
		if err := s.logs.SetEventEmbed(ctx, i.GuildID, ev, override); err != nil {
			bot.ReplyEphemeral(client, i.Interaction, "Failed to update event log format.")
			return
		}
		if resetVal {
			bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Event **%s** (`%s`) format override cleared (inherits category/global format).", store.EventLabel(ev), ev))
			return
		}
		bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Event **%s** (`%s`) format set to **%s**.", store.EventLabel(ev), ev, formatModeLabel(embedVal)))
		return
	}

	if catStr != "" {
		cat := store.LogCategory(catStr)
		var override *bool
		if !resetVal {
			override = &embedVal
		}
		if err := s.logs.SetCategoryEmbed(ctx, i.GuildID, cat, override); err != nil {
			bot.ReplyEphemeral(client, i.Interaction, "Failed to update category log format.")
			return
		}
		if resetVal {
			bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Category **%s** (`%s`) format override cleared (inherits global format).", store.CategoryLabel(cat), cat))
			return
		}
		bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Category **%s** (`%s`) format set to **%s**.", store.CategoryLabel(cat), cat, formatModeLabel(embedVal)))
		return
	}

	if resetVal {
		bot.ReplyEphemeral(client, i.Interaction, "Specify a `category` or `event` when using `reset: true`.")
		return
	}

	if err := s.logs.SetGlobalEmbed(ctx, i.GuildID, embedVal); err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to update global log format.")
		return
	}
	bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Global log format set to **%s**.", formatModeLabel(embedVal)))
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

func boolOption(opts map[string]*discordgo.ApplicationCommandInteractionDataOption, name string) (bool, bool) {
	opt, ok := opts[name]
	if !ok || opt == nil {
		return false, false
	}
	v, ok := opt.Value.(bool)
	return v, ok
}

func enabledWord(v bool) string {
	if v {
		return "enabled"
	}
	return "disabled"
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
