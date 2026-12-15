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

// Setup launches the interactive 4-step server setup wizard ephemerally.
func (s *Service) Setup(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
	if i == nil || i.Interaction == nil || i.GuildID == "" {
		return
	}
	if !bot.HasPermission(i.Member, discordgo.PermissionManageGuild) {
		bot.ReplyEphemeral(client, i.Interaction, "You do not have permission to manage server settings.")
		return
	}
	s.respondWizardStep(ctx, client, i, 1, discordgo.InteractionResponseChannelMessageWithSource)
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
	if client != nil && targetCh != "" {
		if chGuild, err := client.ChannelGuildID(targetCh); err != nil || (chGuild != "" && chGuild != i.GuildID) {
			bot.ReplyEphemeral(client, i.Interaction, "Target channel must belong to this server.")
			return
		}
		need := int64(discordgo.PermissionViewChannel | discordgo.PermissionSendMessages | discordgo.PermissionEmbedLinks)
		if uid := bot.InvokerID(i); uid != "" {
			if perms, err := client.UserChannelPermissions(uid, targetCh); err == nil && (perms&need) != need {
				bot.ReplyEphemeral(client, i.Interaction, "You do not have permission to send embeds in that channel.")
				return
			}
		}
		if botID := client.BotUserID(); botID != "" {
			if perms, err := client.UserChannelPermissions(botID, targetCh); err == nil && (perms&need) != need {
				bot.ReplyEphemeral(client, i.Interaction, "I do not have permission to send embeds in that channel.")
				return
			}
		}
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

	if _, err := client.ChannelMessageSendComplex(targetCh, &discordgo.MessageSend{
		Embeds:          []*discordgo.MessageEmbed{embed},
		AllowedMentions: &discordgo.MessageAllowedMentions{},
	}); err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to send announcement embed.")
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
