package moderation

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"strings"
	"time"

	"alpha-bot/internal/bot"
	"alpha-bot/internal/store"
	"github.com/bwmarrin/discordgo"
)

const (
	defaultReason       = "No reason provided"
	maxTimeoutDuration  = 28 * 24 * time.Hour
	recentWarningsLimit = 10
)

var (
	errInvalidDuration = errors.New("duration must be positive and at most 28 days (e.g. 10m, 2h, 24h)")
	errSelfOrBotTarget = errors.New("you cannot target yourself or the bot")
	errMissingTarget   = errors.New("target user is required")
)

// Service implements moderation actions, validation, warning persistence, and audit logging.
type Service struct {
	guilds   *store.GuildRepo
	warnings *store.WarningRepo
	rules    *store.RuleRepo
	logger   *slog.Logger
}

// NewService creates a moderation Service using the given repositories and logger.
func NewService(guilds *store.GuildRepo, warnings *store.WarningRepo, rules *store.RuleRepo, logger *slog.Logger) *Service {
	if logger == nil {
		logger = slog.Default()
	}
	return &Service{
		guilds:   guilds,
		warnings: warnings,
		rules:    rules,
		logger:   logger,
	}
}

// Ban bans targetID from guildID, logs to the modlog channel if configured, and returns a user-facing message.
func (s *Service) Ban(ctx context.Context, client bot.DiscordClient, guildID, modID, targetID string, ruleNumber int, reason string, deleteDays int) (string, error) {
	if err := validateTarget(client, modID, targetID); err != nil {
		return "", err
	}
	fullReason, err := s.resolveRuleReason(ctx, guildID, ruleNumber, reason)
	if err != nil {
		return "", err
	}
	if deleteDays < 0 || deleteDays > 7 {
		deleteDays = 0
	}

	if err := client.GuildBanCreateWithReason(guildID, targetID, fullReason, deleteDays); err != nil {
		return "", fmt.Errorf("failed to ban user: %w", err)
	}

	s.logModAction(ctx, client, guildID, "Ban", targetID, modID, fullReason, "")
	return fmt.Sprintf("Banned <@%s>. Reason: %s", targetID, fullReason), nil
}

// Kick kicks targetID from guildID, logs to the modlog channel if configured, and returns a user-facing message.
func (s *Service) Kick(ctx context.Context, client bot.DiscordClient, guildID, modID, targetID string, ruleNumber int, reason string) (string, error) {
	if err := validateTarget(client, modID, targetID); err != nil {
		return "", err
	}
	fullReason, err := s.resolveRuleReason(ctx, guildID, ruleNumber, reason)
	if err != nil {
		return "", err
	}

	if err := client.GuildMemberDeleteWithReason(guildID, targetID, fullReason); err != nil {
		return "", fmt.Errorf("failed to kick user: %w", err)
	}

	s.logModAction(ctx, client, guildID, "Kick", targetID, modID, fullReason, "")
	return fmt.Sprintf("Kicked <@%s>. Reason: %s", targetID, fullReason), nil
}

// Timeout times out targetID for durationStr, logs to the modlog channel if configured, and returns a user-facing message.
func (s *Service) Timeout(ctx context.Context, client bot.DiscordClient, guildID, modID, targetID, durationStr string, ruleNumber int, reason string) (string, error) {
	if err := validateTarget(client, modID, targetID); err != nil {
		return "", err
	}
	d, err := parseTimeoutDuration(durationStr)
	if err != nil {
		return "", err
	}
	fullReason, err := s.resolveRuleReason(ctx, guildID, ruleNumber, reason)
	if err != nil {
		return "", err
	}

	until := time.Now().Add(d)
	if err := client.GuildMemberTimeout(guildID, targetID, &until); err != nil {
		return "", fmt.Errorf("failed to timeout user: %w", err)
	}

	s.logModAction(ctx, client, guildID, "Timeout", targetID, modID, fullReason, d.String())
	return fmt.Sprintf("Timed out <@%s> for %s. Reason: %s", targetID, d, fullReason), nil
}

// Warn persists a warning for targetID, logs to the modlog channel if configured, and returns a user-facing message.
func (s *Service) Warn(ctx context.Context, client bot.DiscordClient, guildID, modID, targetID string, ruleNumber int, reason string) (string, error) {
	if err := validateTarget(client, modID, targetID); err != nil {
		return "", err
	}
	fullReason, err := s.resolveRuleReason(ctx, guildID, ruleNumber, reason)
	if err != nil {
		return "", err
	}

	id, err := s.warnings.Add(ctx, guildID, targetID, modID, fullReason)
	if err != nil {
		return "", fmt.Errorf("failed to record warning: %w", err)
	}

	s.logModAction(ctx, client, guildID, "Warn", targetID, modID, fullReason, fmt.Sprintf("#%d", id))
	return fmt.Sprintf("Warned <@%s> (Warning #%d). Reason: %s", targetID, id, fullReason), nil
}

// ListWarnings formats up to the 10 most recent warnings for targetID in guildID.
func (s *Service) ListWarnings(ctx context.Context, guildID, targetID string) (string, error) {
	if targetID == "" {
		return "", errMissingTarget
	}

	items, err := s.warnings.ListRecent(ctx, guildID, targetID, recentWarningsLimit)
	if err != nil {
		return "", fmt.Errorf("failed to fetch warnings: %w", err)
	}
	if len(items) == 0 {
		return fmt.Sprintf("No warnings found for <@%s>.", targetID), nil
	}

	var b strings.Builder
	fmt.Fprintf(&b, "Recent warnings for <@%s>:\n", targetID)
	for _, w := range items {
		fmt.Fprintf(&b, "- #%d by <@%s> (%s): %s\n", w.ID, w.ModeratorID, w.CreatedAt.UTC().Format("2006-01-02 15:04 UTC"), w.Reason)
	}
	return strings.TrimSpace(b.String()), nil
}

// SetModlog updates or clears the guild's modlog_channel_id while preserving other guild settings.
func (s *Service) SetModlog(ctx context.Context, guildID, channelID string) (string, error) {
	settings, err := s.guilds.Get(ctx, guildID)
	if err != nil {
		return "", fmt.Errorf("failed to load guild settings: %w", err)
	}
	settings.ModlogChannelID = channelID
	if err := s.guilds.Upsert(ctx, settings); err != nil {
		return "", fmt.Errorf("failed to save modlog channel: %w", err)
	}

	if channelID == "" {
		return "Modlog channel cleared.", nil
	}
	return fmt.Sprintf("Modlog channel set to <#%s>.", channelID), nil
}

func (s *Service) logModAction(ctx context.Context, client bot.DiscordClient, guildID, action, targetID, modID, reason, extra string) {
	if s.guilds == nil || client == nil {
		return
	}
	settings, err := s.guilds.Get(ctx, guildID)
	if err != nil {
		s.logger.Error("failed to load guild settings for modlog", "guild_id", guildID, "error", err)
		return
	}
	if settings.ModlogChannelID == "" {
		return
	}

	fields := []*discordgo.MessageEmbedField{
		{Name: "Action", Value: action, Inline: true},
		{Name: "Target", Value: fmt.Sprintf("<@%s> (%s)", targetID, targetID), Inline: true},
		{Name: "Moderator", Value: fmt.Sprintf("<@%s> (%s)", modID, modID), Inline: true},
		{Name: "Reason", Value: reason, Inline: false},
	}
	if extra != "" {
		fields = append(fields, &discordgo.MessageEmbedField{Name: "Details", Value: extra, Inline: true})
	}

	titleTmpl := strings.TrimSpace(settings.ModlogTitle)
	if titleTmpl == "" {
		titleTmpl = "Moderation: {action}"
	}
	title := strings.ReplaceAll(titleTmpl, "{action}", action)
	if !strings.Contains(titleTmpl, "{action}") {
		title = fmt.Sprintf("%s: %s", titleTmpl, action)
	}

	embed := &discordgo.MessageEmbed{
		Title:     title,
		Fields:    fields,
		Timestamp: time.Now().UTC().Format(time.RFC3339),
	}
	bot.ApplyGuildTheme(embed, settings.EmbedColor, settings.EmbedFooter, bot.DefaultEmbedColor)

	if _, err := client.ChannelMessageSendEmbed(settings.ModlogChannelID, embed); err != nil {
		s.logger.Error("failed to send modlog embed", "guild_id", guildID, "channel_id", settings.ModlogChannelID, "error", err)
	}
}

func validateTarget(client bot.DiscordClient, invokerID, targetID string) error {
	if targetID == "" {
		return errMissingTarget
	}
	botID := ""
	if client != nil {
		botID = client.BotUserID()
	}
	if targetID == invokerID || (botID != "" && targetID == botID) {
		return errSelfOrBotTarget
	}
	return nil
}

func (s *Service) resolveRuleReason(ctx context.Context, guildID string, ruleNumber int, customReason string) (string, error) {
	if ruleNumber < 1 {
		return "", errors.New("rule_number is required and must be >= 1")
	}
	if s.rules == nil {
		return "", errors.New("rules repository is not configured")
	}
	rule, err := s.rules.Get(ctx, guildID, ruleNumber)
	if errors.Is(err, store.ErrRuleNotFound) {
		return "", fmt.Errorf("rule #%d does not exist; use /rules view to see available rules or /rules add to create one", ruleNumber)
	}
	if err != nil {
		return "", fmt.Errorf("failed to verify rule #%d: %w", ruleNumber, err)
	}

	custom := strings.TrimSpace(customReason)
	if custom == "" {
		return fmt.Sprintf("Rule #%d: %s", rule.Number, rule.Text), nil
	}
	return fmt.Sprintf("Rule #%d (%s): %s", rule.Number, rule.Text, custom), nil
}

func normalizeReason(reason string) string {
	trimmed := strings.TrimSpace(reason)
	if trimmed == "" {
		return defaultReason
	}
	return trimmed
}

func parseTimeoutDuration(raw string) (time.Duration, error) {
	d, err := time.ParseDuration(strings.TrimSpace(raw))
	if err != nil || d <= 0 || d > maxTimeoutDuration {
		return 0, errInvalidDuration
	}
	return d, nil
}
