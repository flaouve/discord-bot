package setup

import (
	"context"
	"fmt"
	"log/slog"
	"strings"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/store"
	"github.com/bwmarrin/discordgo"
)

const settingsLogPrefix = "settings_log:"

func (s *Service) openLogPanel(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate, opts map[string]*discordgo.ApplicationCommandInteractionDataOption) {
	if s.logs == nil {
		bot.ReplyEphemeral(client, i.Interaction, "Event logging is not configured.")
		return
	}

	cat := store.LogCatModeration
	if catRaw, ok := stringOption(opts, "category"); ok && strings.TrimSpace(catRaw) != "" {
		cand := store.LogCategory(strings.ToLower(strings.TrimSpace(catRaw)))
		if !store.IsValidCategory(cand) {
			bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Unknown logging category %q.", catRaw))
			return
		}
		cat = cand
	}
	ev := firstEventForCategory(cat)

	settings, err := s.logs.Get(ctx, i.GuildID)
	if err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to load logging settings.")
		return
	}
	guildCfg := s.loadGuildSettingsBestEffort(ctx, i.GuildID)

	embed, components := buildLogPanel(client, i.GuildID, settings, guildCfg, cat, ev)
	err = client.InteractionRespond(i.Interaction, &discordgo.InteractionResponse{
		Type: discordgo.InteractionResponseChannelMessageWithSource,
		Data: &discordgo.InteractionResponseData{
			Embeds:     []*discordgo.MessageEmbed{embed},
			Components: components,
			Flags:      discordgo.MessageFlagsEphemeral,
		},
	})
	if err != nil {
		slog.Error("failed to send logging panel response", "guild_id", i.GuildID, "error", err)
	}
}

// HandleLogComponent handles interactive component callbacks prefixed with "settings_log:".
func (s *Service) HandleLogComponent(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
	if i == nil || i.Interaction == nil || i.GuildID == "" {
		return
	}
	if !bot.HasPermission(i.Member, discordgo.PermissionManageGuild) {
		bot.ReplyEphemeral(client, i.Interaction, "You do not have permission to manage logging settings.")
		return
	}
	if s.logs == nil {
		bot.ReplyEphemeral(client, i.Interaction, "Event logging is not configured.")
		return
	}

	data, ok := componentData(i)
	if !ok {
		return
	}
	trimmed := strings.TrimPrefix(data.CustomID, settingsLogPrefix)
	parts := strings.Split(trimmed, ":")
	action := partAt(parts, 0)

	cat := parseCategory(partAt(parts, 1))
	ev := parseEventForCategory(cat, partAt(parts, 2))

	switch action {
	case "cat":
		if len(data.Values) > 0 {
			cand := store.LogCategory(strings.ToLower(strings.TrimSpace(data.Values[0])))
			if store.IsValidCategory(cand) {
				cat = cand
			}
		}
		ev = firstEventForCategory(cat)

	case "ev":
		if len(data.Values) > 0 {
			cand := store.LogEventType(strings.ToLower(strings.TrimSpace(data.Values[0])))
			if owner, ok := store.CategoryForEvent(cand); ok && owner == cat {
				ev = cand
			}
		}

	case "ch":
		if len(data.Values) > 0 {
			chID := strings.TrimSpace(data.Values[0])
			if chID != "" {
				settings, err := s.logs.Get(ctx, i.GuildID)
				if err != nil {
					bot.ReplyEphemeral(client, i.Interaction, "Failed to load logging settings.")
					return
				}
				switch settings.RoutingMode {
				case store.RoutingModePerEvent:
					if err := s.logs.SetEventChannel(ctx, i.GuildID, ev, chID); err != nil {
						bot.ReplyEphemeral(client, i.Interaction, "Failed to update event log channel.")
						return
					}
				case store.RoutingModePerCategory:
					if err := s.logs.SetCategoryChannel(ctx, i.GuildID, cat, chID); err != nil {
						bot.ReplyEphemeral(client, i.Interaction, "Failed to update category log channel.")
						return
					}
				default:
					if err := s.logs.SetSingleChannel(ctx, i.GuildID, chID); err != nil {
						bot.ReplyEphemeral(client, i.Interaction, "Failed to update single log channel.")
						return
					}
				}
			}
		}

	case "cat_toggle":
		settings, err := s.logs.Get(ctx, i.GuildID)
		if err != nil {
			bot.ReplyEphemeral(client, i.Interaction, "Failed to load logging settings.")
			return
		}
		next := !categoryEffectiveEnabled(settings, cat)
		if err := s.logs.SetCategoryEnabled(ctx, i.GuildID, cat, next); err != nil {
			bot.ReplyEphemeral(client, i.Interaction, "Failed to toggle category logging.")
			return
		}

	case "ev_toggle":
		settings, err := s.logs.Get(ctx, i.GuildID)
		if err != nil {
			bot.ReplyEphemeral(client, i.Interaction, "Failed to load logging settings.")
			return
		}
		next := !settings.IsEventEnabled(ev)
		if err := s.logs.SetEventEnabled(ctx, i.GuildID, ev, next); err != nil {
			bot.ReplyEphemeral(client, i.Interaction, "Failed to toggle event logging.")
			return
		}

	case "mode":
		settings, err := s.logs.Get(ctx, i.GuildID)
		if err != nil {
			bot.ReplyEphemeral(client, i.Interaction, "Failed to load logging settings.")
			return
		}
		var nextMode store.RoutingMode
		switch settings.RoutingMode {
		case store.RoutingModeSingle:
			nextMode = store.RoutingModePerCategory
		case store.RoutingModePerCategory:
			nextMode = store.RoutingModePerEvent
		default:
			nextMode = store.RoutingModeSingle
		}
		if err := s.logs.SetRoutingMode(ctx, i.GuildID, nextMode); err != nil {
			bot.ReplyEphemeral(client, i.Interaction, "Failed to switch routing mode.")
			return
		}

	case "cat_fmt":
		settings, err := s.logs.Get(ctx, i.GuildID)
		if err != nil {
			bot.ReplyEphemeral(client, i.Interaction, "Failed to load logging settings.")
			return
		}
		var next bool
		if catCfg, ok := settings.Categories[cat]; ok && catCfg.EmbedOverride != nil {
			next = !*catCfg.EmbedOverride
		} else {
			next = !settings.GlobalEmbed
		}
		if err := s.logs.SetCategoryEmbed(ctx, i.GuildID, cat, &next); err != nil {
			bot.ReplyEphemeral(client, i.Interaction, "Failed to toggle category format.")
			return
		}

	case "global_fmt":
		settings, err := s.logs.Get(ctx, i.GuildID)
		if err != nil {
			bot.ReplyEphemeral(client, i.Interaction, "Failed to load logging settings.")
			return
		}
		if err := s.logs.SetGlobalEmbed(ctx, i.GuildID, !settings.GlobalEmbed); err != nil {
			bot.ReplyEphemeral(client, i.Interaction, "Failed to toggle global format.")
			return
		}

	case "ev_fmt":
		settings, err := s.logs.Get(ctx, i.GuildID)
		if err != nil {
			bot.ReplyEphemeral(client, i.Interaction, "Failed to load logging settings.")
			return
		}
		next := !settings.UseEmbed(ev)
		if err := s.logs.SetEventEmbed(ctx, i.GuildID, ev, &next); err != nil {
			bot.ReplyEphemeral(client, i.Interaction, "Failed to toggle event format.")
			return
		}

	case "clear_ch":
		settings, err := s.logs.Get(ctx, i.GuildID)
		if err != nil {
			bot.ReplyEphemeral(client, i.Interaction, "Failed to load logging settings.")
			return
		}
		switch settings.RoutingMode {
		case store.RoutingModePerEvent:
			if err := s.logs.SetEventChannel(ctx, i.GuildID, ev, ""); err != nil {
				bot.ReplyEphemeral(client, i.Interaction, "Failed to clear event log channel.")
				return
			}
		case store.RoutingModePerCategory:
			if err := s.logs.SetCategoryChannel(ctx, i.GuildID, cat, ""); err != nil {
				bot.ReplyEphemeral(client, i.Interaction, "Failed to clear category log channel.")
				return
			}
		default:
			if err := s.logs.SetSingleChannel(ctx, i.GuildID, ""); err != nil {
				bot.ReplyEphemeral(client, i.Interaction, "Failed to clear single log channel.")
				return
			}
		}

	default:
		bot.ReplyEphemeral(client, i.Interaction, "Unknown logging panel action.")
		return
	}

	updated, err := s.logs.Get(ctx, i.GuildID)
	if err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Updated setting, but failed to reload logging settings.")
		return
	}
	guildCfg := s.loadGuildSettingsBestEffort(ctx, i.GuildID)

	embed, components := buildLogPanel(client, i.GuildID, updated, guildCfg, cat, ev)
	err = client.InteractionRespond(i.Interaction, &discordgo.InteractionResponse{
		Type: discordgo.InteractionResponseUpdateMessage,
		Data: &discordgo.InteractionResponseData{
			Embeds:     []*discordgo.MessageEmbed{embed},
			Components: components,
			Flags:      discordgo.MessageFlagsEphemeral,
		},
	})
	if err != nil {
		slog.Error("failed to update logging panel", "guild_id", i.GuildID, "error", err)
	}
}

func (s *Service) loadGuildSettingsBestEffort(ctx context.Context, guildID string) store.GuildSettings {
	if s.guilds == nil {
		return store.GuildSettings{GuildID: guildID}
	}
	cfg, err := s.guilds.Get(ctx, guildID)
	if err != nil {
		return store.GuildSettings{GuildID: guildID}
	}
	return cfg
}

func buildLogPanel(
	client bot.DiscordClient,
	guildID string,
	settings store.LogSettings,
	guildCfg store.GuildSettings,
	cat store.LogCategory,
	ev store.LogEventType,
) (*discordgo.MessageEmbed, []discordgo.MessageComponent) {
	catEnabled := categoryEffectiveEnabled(settings, cat)
	evEnabled := settings.IsEventEnabled(ev)

	catEmbed := categoryEffectiveEmbed(settings, cat)
	catFmtSuffix := "inherited"
	if c, ok := settings.Categories[cat]; ok && c.EmbedOverride != nil {
		catFmtSuffix = "override"
	}

	evEmbed := settings.UseEmbed(ev)
	evFmtSuffix := "inherited"
	if e, ok := settings.Events[ev]; ok && e.EmbedOverride != nil {
		evFmtSuffix = "override"
	}

	routingLabel := "Single"
	switch settings.RoutingMode {
	case store.RoutingModePerCategory:
		routingLabel = "Per-Cat"
	case store.RoutingModePerEvent:
		routingLabel = "Per-Event"
	}

	resolvedCh := settings.ResolveChannelForEvent(ev, guildCfg.ModlogChannelID)
	chValue := "Not set"
	if resolvedCh != "" {
		chValue = "<#" + resolvedCh + ">"
		switch settings.RoutingMode {
		case store.RoutingModePerEvent:
			if e, ok := settings.Events[ev]; !ok || e.ChannelID == "" {
				if c, ok := settings.Categories[cat]; ok && c.ChannelID != "" {
					chValue += " (category fallback)"
				} else if cat == store.LogCatModeration && guildCfg.ModlogChannelID != "" {
					chValue += " (modlog fallback)"
				}
			}
		case store.RoutingModePerCategory:
			if c, ok := settings.Categories[cat]; (!ok || c.ChannelID == "") && cat == store.LogCatModeration && guildCfg.ModlogChannelID != "" {
				chValue += " (modlog fallback)"
			}
		default:
			if settings.SingleChannelID == "" && cat == store.LogCatModeration && guildCfg.ModlogChannelID != "" {
				chValue += " (modlog fallback)"
			}
		}
	}

	var statusLines []string
	for _, c := range store.AllCategories() {
		state := "OFF"
		if categoryEffectiveEnabled(settings, c) {
			state = "ON"
		}
		line := fmt.Sprintf("• **%s**: %s", store.CategoryLabel(c), state)
		if settings.RoutingMode == store.RoutingModePerCategory || settings.RoutingMode == store.RoutingModePerEvent {
			if ch := settings.ResolveChannel(c, guildCfg.ModlogChannelID); ch != "" {
				line += fmt.Sprintf(" → <#%s>", ch)
			}
			if settings.RoutingMode == store.RoutingModePerEvent {
				evChCount := 0
				for _, catEv := range store.EventsForCategory(c) {
					if e, ok := settings.Events[catEv]; ok && e.ChannelID != "" {
						evChCount++
					}
				}
				if evChCount > 0 {
					line += fmt.Sprintf(" (+%d ev)", evChCount)
				}
			}
		}
		statusLines = append(statusLines, line)
	}

	guildName := ""
	if client != nil {
		guildName = client.GuildName(guildID)
	}
	desc := "Configure event logging categories, individual events, destination channels, and embed/plain-text format."
	if guildName != "" {
		desc = fmt.Sprintf("**Server:** %s\n%s", guildName, desc)
	}

	embed := &discordgo.MessageEmbed{
		Title:       "Event Logging Configuration",
		Description: desc,
		Fields: []*discordgo.MessageEmbedField{
			{
				Name:   "Routing Mode",
				Value:  fmt.Sprintf("`%s`", settings.RoutingMode),
				Inline: true,
			},
			{
				Name:   "Destination Channel",
				Value:  chValue,
				Inline: true,
			},
			{
				Name:   "Global Format",
				Value:  formatModeLabel(settings.GlobalEmbed),
				Inline: true,
			},
			{
				Name:   "Selected Category",
				Value:  fmt.Sprintf("**%s** (`%s`)\nStatus: **%s** | Format: **%s** (%s)", store.CategoryLabel(cat), cat, onOffLabel(catEnabled), formatModeLabel(catEmbed), catFmtSuffix),
				Inline: false,
			},
			{
				Name:   "Selected Event",
				Value:  fmt.Sprintf("**%s** (`%s`)\nStatus: **%s** | Format: **%s** (%s)", store.EventLabel(ev), ev, onOffLabel(evEnabled), formatModeLabel(evEmbed), evFmtSuffix),
				Inline: false,
			},
			{
				Name:   "All Categories",
				Value:  strings.Join(statusLines, "\n"),
				Inline: false,
			},
		},
	}
	bot.ApplyGuildTheme(embed, guildCfg.EmbedColor, guildCfg.EmbedFooter, bot.DefaultEmbedColor)
	sanitizeEmbedBounds(embed)

	// Row 1: Category StringSelectMenu
	cats := store.AllCategories()
	catOptions := make([]discordgo.SelectMenuOption, 0, len(cats))
	for _, c := range cats {
		state := "OFF"
		if categoryEffectiveEnabled(settings, c) {
			state = "ON"
		}
		catOptions = append(catOptions, discordgo.SelectMenuOption{
			Label:       truncateSummary(store.CategoryLabel(c), 100),
			Value:       truncateSummary(string(c), 100),
			Description: truncateSummary(fmt.Sprintf("Status: %s | Format: %s", state, formatModeLabel(categoryEffectiveEmbed(settings, c))), 100),
			Default:     c == cat,
		})
	}

	// Row 2: Event StringSelectMenu
	events := store.EventsForCategory(cat)
	evOptions := make([]discordgo.SelectMenuOption, 0, len(events))
	for _, e := range events {
		evState := "OFF"
		if settings.IsEventEnabled(e) {
			evState = "ON"
		}
		evOptions = append(evOptions, discordgo.SelectMenuOption{
			Label:       truncateSummary(store.EventLabel(e), 100),
			Value:       truncateSummary(string(e), 100),
			Description: truncateSummary(fmt.Sprintf("%s — %s (%s)", e, evState, formatModeLabel(settings.UseEmbed(e))), 100),
			Default:     e == ev,
		})
	}

	// Row 3: ChannelSelectMenu placeholder
	chPlaceholder := "Set single destination channel for all logs"
	switch settings.RoutingMode {
	case store.RoutingModePerEvent:
		chPlaceholder = truncateSummary(fmt.Sprintf("Set channel for %s", store.EventLabel(ev)), 100)
	case store.RoutingModePerCategory:
		chPlaceholder = truncateSummary(fmt.Sprintf("Set channel for %s", store.CategoryLabel(cat)), 100)
	}

	catBtnStyle := discordgo.SecondaryButton
	if catEnabled {
		catBtnStyle = discordgo.SuccessButton
	}
	evBtnStyle := discordgo.SecondaryButton
	if evEnabled {
		evBtnStyle = discordgo.SuccessButton
	}

	components := []discordgo.MessageComponent{
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.SelectMenu{
					MenuType:    discordgo.StringSelectMenu,
					CustomID:    settingsLogPrefix + "cat",
					Placeholder: "Select log category",
					Options:     catOptions,
				},
			},
		},
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.SelectMenu{
					MenuType:    discordgo.StringSelectMenu,
					CustomID:    fmt.Sprintf("%sev:%s", settingsLogPrefix, cat),
					Placeholder: "Select event type",
					Options:     evOptions,
				},
			},
		},
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.SelectMenu{
					MenuType:     discordgo.ChannelSelectMenu,
					CustomID:     fmt.Sprintf("%sch:%s:%s", settingsLogPrefix, cat, ev),
					Placeholder:  chPlaceholder,
					ChannelTypes: []discordgo.ChannelType{discordgo.ChannelTypeGuildText},
				},
			},
		},
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.Button{
					Label:    "Category: " + onOffLabel(catEnabled),
					Style:    catBtnStyle,
					CustomID: fmt.Sprintf("%scat_toggle:%s:%s", settingsLogPrefix, cat, ev),
				},
				discordgo.Button{
					Label:    "Event: " + onOffLabel(evEnabled),
					Style:    evBtnStyle,
					CustomID: fmt.Sprintf("%sev_toggle:%s:%s", settingsLogPrefix, cat, ev),
				},
				discordgo.Button{
					Label:    "Routing: " + routingLabel,
					Style:    discordgo.PrimaryButton,
					CustomID: fmt.Sprintf("%smode:%s:%s", settingsLogPrefix, cat, ev),
				},
				discordgo.Button{
					Label:    "Cat Format: " + shortFormatLabel(catEmbed),
					Style:    discordgo.PrimaryButton,
					CustomID: fmt.Sprintf("%scat_fmt:%s:%s", settingsLogPrefix, cat, ev),
				},
				discordgo.Button{
					Label:    "Global Format: " + shortFormatLabel(settings.GlobalEmbed),
					Style:    discordgo.PrimaryButton,
					CustomID: fmt.Sprintf("%sglobal_fmt:%s:%s", settingsLogPrefix, cat, ev),
				},
			},
		},
		discordgo.ActionsRow{
			Components: []discordgo.MessageComponent{
				discordgo.Button{
					Label:    "Event Format: " + shortFormatLabel(evEmbed),
					Style:    discordgo.PrimaryButton,
					CustomID: fmt.Sprintf("%sev_fmt:%s:%s", settingsLogPrefix, cat, ev),
				},
				discordgo.Button{
					Label:    "Clear Channel",
					Style:    discordgo.DangerButton,
					CustomID: fmt.Sprintf("%sclear_ch:%s:%s", settingsLogPrefix, cat, ev),
				},
			},
		},
	}

	return embed, components
}

func categoryEffectiveEmbed(settings store.LogSettings, cat store.LogCategory) bool {
	if c, ok := settings.Categories[cat]; ok && c.EmbedOverride != nil {
		return *c.EmbedOverride
	}
	return settings.GlobalEmbed
}

func onOffLabel(on bool) string {
	if on {
		return "ON"
	}
	return "OFF"
}

func shortFormatLabel(embed bool) string {
	if embed {
		return "Embed"
	}
	return "Text"
}

func firstEventForCategory(cat store.LogCategory) store.LogEventType {
	events := store.EventsForCategory(cat)
	if len(events) > 0 {
		return events[0]
	}
	return store.LogEventModBan
}

func parseCategory(raw string) store.LogCategory {
	cand := store.LogCategory(strings.ToLower(strings.TrimSpace(raw)))
	if store.IsValidCategory(cand) {
		return cand
	}
	return store.LogCatModeration
}

func parseEventForCategory(cat store.LogCategory, raw string) store.LogEventType {
	cand := store.LogEventType(strings.ToLower(strings.TrimSpace(raw)))
	if owner, ok := store.CategoryForEvent(cand); ok && owner == cat {
		return cand
	}
	return firstEventForCategory(cat)
}

func componentData(i *discordgo.InteractionCreate) (discordgo.MessageComponentInteractionData, bool) {
	if i == nil || i.Interaction == nil || i.Data == nil {
		return discordgo.MessageComponentInteractionData{}, false
	}
	switch d := i.Data.(type) {
	case discordgo.MessageComponentInteractionData:
		return d, true
	case *discordgo.MessageComponentInteractionData:
		if d == nil {
			return discordgo.MessageComponentInteractionData{}, false
		}
		return *d, true
	default:
		return discordgo.MessageComponentInteractionData{}, false
	}
}

func partAt(parts []string, idx int) string {
	if idx < 0 || idx >= len(parts) {
		return ""
	}
	return parts[idx]
}

const (
	maxEmbedTitleLen  = 256
	maxEmbedDescLen   = 4096
	maxEmbedFieldName = 256
	maxEmbedFieldVal  = 1024
	maxEmbedFooterLen = 2048
	maxEmbedTotalLen  = 6000
)

func sanitizeEmbedBounds(embed *discordgo.MessageEmbed) {
	if embed == nil {
		return
	}
	embed.Title = truncateSummary(embed.Title, maxEmbedTitleLen)
	embed.Description = truncateSummary(embed.Description, maxEmbedDescLen)
	for _, f := range embed.Fields {
		if f == nil {
			continue
		}
		f.Name = truncateSummary(f.Name, maxEmbedFieldName)
		f.Value = truncateSummary(f.Value, maxEmbedFieldVal)
	}
	if embed.Footer != nil {
		embed.Footer.Text = truncateSummary(embed.Footer.Text, maxEmbedFooterLen)
	}

	excess := embedTotalLen(embed) - maxEmbedTotalLen
	if excess <= 0 {
		return
	}

	trim := func(s *string) {
		if excess <= 0 || len(*s) == 0 {
			return
		}
		before := len(*s)
		target := before - excess
		if target < 0 {
			target = 0
		}
		*s = truncateSummary(*s, target)
		excess -= before - len(*s)
	}

	if embed.Footer != nil {
		trim(&embed.Footer.Text)
	}
	trim(&embed.Description)
	for idx := len(embed.Fields) - 1; idx >= 0 && excess > 0; idx-- {
		if embed.Fields[idx] != nil {
			trim(&embed.Fields[idx].Value)
		}
	}
	trim(&embed.Title)
}

func embedTotalLen(embed *discordgo.MessageEmbed) int {
	total := len(embed.Title) + len(embed.Description)
	for _, f := range embed.Fields {
		if f != nil {
			total += len(f.Name) + len(f.Value)
		}
	}
	if embed.Footer != nil {
		total += len(embed.Footer.Text)
	}
	return total
}
