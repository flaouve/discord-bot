package setup

import (
	"context"
	"fmt"
	"strings"

	"alpha-bot/internal/bot"
	"alpha-bot/internal/store"
	"github.com/bwmarrin/discordgo"
)

// Service implements /setup and /settings business logic.
type Service struct {
	guilds  *store.GuildRepo
	botName string
}

// NewService constructs a setup Service backed by GuildRepo and the configured bot display name.
func NewService(guilds *store.GuildRepo, botName string) *Service {
	if botName == "" {
		botName = "Alpha"
	}
	return &Service{guilds: guilds, botName: botName}
}

// Setup applies any provided server settings in one command, preserving omitted fields.
func (s *Service) Setup(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
	if i == nil || i.Interaction == nil || i.GuildID == "" {
		return
	}

	opts := optionMap(i.ApplicationCommandData().Options)
	s.applyUpdates(ctx, client, i, opts, "Setup complete")
}

// HandleSettings dispatches /settings subcommands (view, set, profile).
func (s *Service) HandleSettings(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
	if i == nil || i.Interaction == nil || i.GuildID == "" {
		return
	}
	subs := i.ApplicationCommandData().Options
	if len(subs) == 0 {
		bot.ReplyEphemeral(client, i.Interaction, "Please choose a subcommand: `view`, `set`, or `profile`.")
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
	default:
		bot.ReplyEphemeral(client, i.Interaction, "Unknown settings subcommand.")
	}
}

func (s *Service) viewSettings(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
	cfg, err := s.guilds.Get(ctx, i.GuildID)
	if err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to load server settings.")
		return
	}
	bot.ReplyEphemeral(client, i.Interaction, s.formatSummary("Current Settings", cfg))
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

	bot.ReplyEphemeral(client, i.Interaction, s.formatSummary(heading, cfg))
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

func (s *Service) formatSummary(heading string, cfg store.GuildSettings) string {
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

	return fmt.Sprintf(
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
	bot.ReplyEphemeral(client, i.Interaction, s.formatSummary("Embed Settings Updated", cfg))
}

// SendAnnouncementEmbed posts a custom announcement embed to the target (or current) channel.
func (s *Service) SendAnnouncementEmbed(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
	if i == nil || i.Interaction == nil || i.GuildID == "" {
		return
	}
	opts := optionMap(i.ApplicationCommandData().Options)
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

	if _, err := client.ChannelMessageSendEmbed(targetCh, embed); err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "Failed to send embed: "+err.Error())
		return
	}
	bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Announcement embed sent to <#%s>.", targetCh))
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
