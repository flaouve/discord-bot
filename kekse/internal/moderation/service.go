package moderation

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"net/http"
	"strings"
	"time"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/store"
	"github.com/bwmarrin/discordgo"
)

const (
	defaultReason       = "No reason provided"
	maxTimeoutDuration  = 28 * 24 * time.Hour
	recentWarningsLimit = 10
)

var (
	errInvalidDuration = errors.New("duration must be positive and at most 28 days (e.g. 10m, 2h, 4d)")
	errSelfOrBotTarget = errors.New("you cannot target yourself or the bot")
	errMissingTarget   = errors.New("target user is required")
)

// Service implements moderation actions, validation, warning persistence, and audit logging.
type Service struct {
	guilds    *store.GuildRepo
	warnings  *store.WarningRepo
	rules     *store.RuleRepo
	timedBans *store.TimedBanRepo
	audit     bot.ModAuditLogger
	logger    *slog.Logger
}

// NewService creates a moderation Service using the given repositories and logger.
func NewService(guilds *store.GuildRepo, warnings *store.WarningRepo, rules *store.RuleRepo, logger *slog.Logger) *Service {
	return NewServiceWithDeps(guilds, warnings, rules, nil, nil, logger)
}

// NewServiceWithDeps creates a moderation Service with optional timed-ban persistence and audit logger.
func NewServiceWithDeps(
	guilds *store.GuildRepo,
	warnings *store.WarningRepo,
	rules *store.RuleRepo,
	timedBans *store.TimedBanRepo,
	audit bot.ModAuditLogger,
	logger *slog.Logger,
) *Service {
	if logger == nil {
		logger = slog.Default()
	}
	return &Service{
		guilds:    guilds,
		warnings:  warnings,
		rules:     rules,
		timedBans: timedBans,
		audit:     audit,
		logger:    logger,
	}
}

// Ban bans targetID from guildID (permanently when durationStr is empty, or temporarily otherwise),
// logs the action, and returns a user-facing message.
func (s *Service) Ban(ctx context.Context, client bot.DiscordClient, guildID, modID, targetID string, ruleNumber int, reason string, deleteDays int, durationStr string) (string, error) {
	if err := validateModerationTarget(client, guildID, modID, targetID, discordgo.PermissionBanMembers, false); err != nil {
		return "", err
	}

	trimmedDuration := strings.TrimSpace(durationStr)
	var banDuration time.Duration
	if trimmedDuration != "" {
		parsed, err := ParseDuration(trimmedDuration)
		if err != nil {
			return "", err
		}
		if s.timedBans == nil {
			return "", errors.New("timed bans repository is not configured")
		}
		banDuration = parsed
	}

	fullReason, err := s.resolveRuleReason(ctx, guildID, ruleNumber, reason)
	if err != nil {
		return "", err
	}
	if deleteDays < 0 || deleteDays > 7 {
		return "", errors.New("delete_days must be between 0 and 7")
	}

	if client == nil {
		return "", errors.New("discord client is not configured")
	}
	if s.audit != nil {
		s.audit.MarkModAction(guildID, targetID, "ban")
	}
	if err := client.GuildBanCreateWithReason(guildID, targetID, bot.TruncateRunes(fullReason, 512), deleteDays); err != nil {
		if s.audit != nil {
			s.audit.ClearModAction(guildID, targetID, "ban")
		}
		return "", fmt.Errorf("failed to ban user: %w", err)
	}

	if trimmedDuration == "" {
		if s.timedBans != nil {
			if err := s.timedBans.Delete(ctx, guildID, targetID); err != nil {
				s.logger.Warn("failed to clear stale timed ban after permanent ban", "guild_id", guildID, "user_id", targetID, "error", err)
			}
		}
		s.emitAudit(ctx, client, bot.ModAuditEntry{
			GuildID:     guildID,
			EventType:   string(store.LogEventModBan),
			Action:      "Ban",
			TargetID:    targetID,
			ModeratorID: modID,
			Reason:      fullReason,
		})
		return fmt.Sprintf("Banned <@%s>. Reason: %s", targetID, fullReason), nil
	}

	now := time.Now().UTC()
	expiresAt := now.Add(banDuration)
	formattedDuration := FormatDuration(banDuration)
	details := fmt.Sprintf("Duration: %s (expires %s)", formattedDuration, expiresAt.Format(time.RFC3339))

	if err := s.timedBans.Upsert(ctx, store.TimedBan{
		GuildID:     guildID,
		UserID:      targetID,
		ModeratorID: modID,
		Reason:      fullReason,
		ExpiresAt:   expiresAt,
		CreatedAt:   now,
	}); err != nil {
		s.logger.Error("failed to persist timed ban", "guild_id", guildID, "user_id", targetID, "error", err)
		if s.audit != nil {
			s.audit.MarkModAction(guildID, targetID, "unban")
		}
		if rbErr := client.GuildBanDelete(guildID, targetID); rbErr == nil {
			if s.audit != nil {
				s.audit.ClearModAction(guildID, targetID, "ban")
			}
			return "", fmt.Errorf("failed to save timed ban expiry; ban was rolled back: %w", err)
		} else {
			if s.audit != nil {
				s.audit.ClearModAction(guildID, targetID, "unban")
			}
			s.logger.Error("failed to roll back ban after timed ban upsert failure", "guild_id", guildID, "user_id", targetID, "upsert_error", err, "rollback_error", rbErr)
		}
		s.emitAudit(ctx, client, bot.ModAuditEntry{
			GuildID:     guildID,
			EventType:   string(store.LogEventModBan),
			Action:      "Ban",
			TargetID:    targetID,
			ModeratorID: modID,
			Reason:      fullReason,
			Details:     details + " (timed ban save & rollback failed)",
		})
		return "", fmt.Errorf("banned <@%s>, but failed to save timed ban expiry: %w", targetID, err)
	}

	s.emitAudit(ctx, client, bot.ModAuditEntry{
		GuildID:     guildID,
		EventType:   string(store.LogEventModBan),
		Action:      "Ban",
		TargetID:    targetID,
		ModeratorID: modID,
		Reason:      fullReason,
		Details:     details,
	})
	return fmt.Sprintf("Banned <@%s> for %s (expires <t:%d:R>). Reason: %s", targetID, formattedDuration, expiresAt.Unix(), fullReason), nil
}

// Unban lifts an existing ban on targetID in guildID, removes any pending timed ban record,
// logs the action, and returns a user-facing message.
func (s *Service) Unban(ctx context.Context, client bot.DiscordClient, guildID, modID, targetID, reason string) (string, error) {
	if err := validateModerationTarget(client, guildID, modID, targetID, discordgo.PermissionBanMembers, false); err != nil {
		return "", err
	}
	fullReason := normalizeReason(reason)
	if client == nil {
		return "", errors.New("discord client is not configured")
	}

	if s.audit != nil {
		s.audit.MarkModAction(guildID, targetID, "unban")
	}
	if err := client.GuildBanDelete(guildID, targetID); err != nil {
		if s.audit != nil {
			s.audit.ClearModAction(guildID, targetID, "unban")
		}
		if isUnknownBanError(err) {
			if s.timedBans != nil {
				if delErr := s.timedBans.Delete(ctx, guildID, targetID); delErr != nil {
					s.logger.Warn("failed to clear stale timed ban on unknown ban", "guild_id", guildID, "user_id", targetID, "error", delErr)
				}
			}
			return "", fmt.Errorf("User <@%s> is not currently banned.", targetID)
		}
		return "", fmt.Errorf("failed to unban user: %w", err)
	}

	if s.timedBans != nil {
		if err := s.timedBans.Delete(ctx, guildID, targetID); err != nil {
			s.logger.Warn("failed to delete timed ban record after unban", "guild_id", guildID, "user_id", targetID, "error", err)
		}
	}

	s.emitAudit(ctx, client, bot.ModAuditEntry{
		GuildID:     guildID,
		EventType:   string(store.LogEventModUnban),
		Action:      "Unban",
		TargetID:    targetID,
		ModeratorID: modID,
		Reason:      fullReason,
	})
	return fmt.Sprintf("Unbanned <@%s>. Reason: %s", targetID, fullReason), nil
}

// Kick kicks targetID from guildID, logs to the modlog channel if configured, and returns a user-facing message.
func (s *Service) Kick(ctx context.Context, client bot.DiscordClient, guildID, modID, targetID string, ruleNumber int, reason string) (string, error) {
	if err := validateModerationTarget(client, guildID, modID, targetID, discordgo.PermissionKickMembers, false); err != nil {
		return "", err
	}
	fullReason, err := s.resolveRuleReason(ctx, guildID, ruleNumber, reason)
	if err != nil {
		return "", err
	}

	if client == nil {
		return "", errors.New("discord client is not configured")
	}
	if err := client.GuildMemberDeleteWithReason(guildID, targetID, bot.TruncateRunes(fullReason, 512)); err != nil {
		return "", fmt.Errorf("failed to kick user: %w", err)
	}

	s.emitAudit(ctx, client, bot.ModAuditEntry{
		GuildID:     guildID,
		EventType:   string(store.LogEventModKick),
		Action:      "Kick",
		TargetID:    targetID,
		ModeratorID: modID,
		Reason:      fullReason,
	})
	return fmt.Sprintf("Kicked <@%s>. Reason: %s", targetID, fullReason), nil
}

// Timeout times out targetID for durationStr, logs to the modlog channel if configured, and returns a user-facing message.
func (s *Service) Timeout(ctx context.Context, client bot.DiscordClient, guildID, modID, targetID, durationStr string, ruleNumber int, reason string) (string, error) {
	if err := validateModerationTarget(client, guildID, modID, targetID, discordgo.PermissionModerateMembers, true); err != nil {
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

	if client == nil {
		return "", errors.New("discord client is not configured")
	}
	until := time.Now().Add(d)
	if s.audit != nil {
		s.audit.MarkModAction(guildID, targetID, "timeout")
	}
	if err := client.GuildMemberTimeout(guildID, targetID, &until); err != nil {
		if s.audit != nil {
			s.audit.ClearModAction(guildID, targetID, "timeout")
		}
		return "", fmt.Errorf("failed to timeout user: %w", err)
	}

	formatted := FormatDuration(d)
	s.emitAudit(ctx, client, bot.ModAuditEntry{
		GuildID:     guildID,
		EventType:   string(store.LogEventModTimeout),
		Action:      "Timeout",
		TargetID:    targetID,
		ModeratorID: modID,
		Reason:      fullReason,
		Details:     formatted,
	})
	return fmt.Sprintf("Timed out <@%s> for %s. Reason: %s", targetID, formatted, fullReason), nil
}

// Untimeout removes an active timeout from targetID in guildID, logs the action, and returns a user-facing message.
func (s *Service) Untimeout(ctx context.Context, client bot.DiscordClient, guildID, modID, targetID, reason string) (string, error) {
	if err := validateModerationTarget(client, guildID, modID, targetID, discordgo.PermissionModerateMembers, true); err != nil {
		return "", err
	}
	fullReason := normalizeReason(reason)
	if client == nil {
		return "", errors.New("discord client is not configured")
	}

	if s.audit != nil {
		s.audit.MarkModAction(guildID, targetID, "untimeout")
	}
	if err := client.GuildMemberTimeout(guildID, targetID, nil); err != nil {
		if s.audit != nil {
			s.audit.ClearModAction(guildID, targetID, "untimeout")
		}
		return "", fmt.Errorf("failed to remove timeout: %w", err)
	}

	s.emitAudit(ctx, client, bot.ModAuditEntry{
		GuildID:     guildID,
		EventType:   string(store.LogEventModUntimeout),
		Action:      "Untimeout",
		TargetID:    targetID,
		ModeratorID: modID,
		Reason:      fullReason,
	})
	return fmt.Sprintf("Removed timeout for <@%s>. Reason: %s", targetID, fullReason), nil
}

// Warn persists a warning for targetID, logs to the modlog channel if configured, and returns a user-facing message.
func (s *Service) Warn(ctx context.Context, client bot.DiscordClient, guildID, modID, targetID string, ruleNumber int, reason string) (string, error) {
	if err := validateModerationTarget(client, guildID, modID, targetID, 0, true); err != nil {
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

	s.emitAudit(ctx, client, bot.ModAuditEntry{
		GuildID:     guildID,
		EventType:   string(store.LogEventModWarn),
		Action:      "Warn",
		TargetID:    targetID,
		ModeratorID: modID,
		Reason:      fullReason,
		Details:     fmt.Sprintf("#%d", id),
	})
	return fmt.Sprintf("Warned <@%s> (Warning #%d). Reason: %s", targetID, id, fullReason), nil
}

// ProcessExpiredBans checks for timed bans that have expired at or before now, lifts them via client,
// cleans up persisted rows, and logs unbans. Returns the count of expired bans unbanned.
func (s *Service) ProcessExpiredBans(ctx context.Context, client bot.DiscordClient, now time.Time) (int, error) {
	if s == nil || s.timedBans == nil {
		return 0, errors.New("timed bans repository is not configured")
	}
	if client == nil {
		return 0, errors.New("discord client is not configured")
	}

	expired, err := s.timedBans.ListExpired(ctx, now)
	if err != nil {
		return 0, err
	}

	processed := 0
	for _, ban := range expired {
		if ctx.Err() != nil {
			return processed, ctx.Err()
		}

		if s.audit != nil {
			s.audit.MarkModAction(ban.GuildID, ban.UserID, "unban")
		}
		err := client.GuildBanDelete(ban.GuildID, ban.UserID)
		if err == nil || isUnknownBanError(err) {
			cleanCtx, cancelClean := context.WithTimeout(context.WithoutCancel(ctx), 5*time.Second)
			if delErr := s.timedBans.Delete(cleanCtx, ban.GuildID, ban.UserID); delErr != nil {
				s.logger.Error("failed to delete expired timed ban", "guild_id", ban.GuildID, "user_id", ban.UserID, "error", delErr)
			}
			if err == nil {
				modID := client.BotUserID()
				if modID == "" {
					modID = "system"
				}
				reason := fmt.Sprintf("Timed ban expired (original reason: %s)", ban.Reason)
				s.emitAudit(cleanCtx, client, bot.ModAuditEntry{
					GuildID:     ban.GuildID,
					EventType:   string(store.LogEventModUnban),
					Action:      "Unban",
					TargetID:    ban.UserID,
					ModeratorID: modID,
					Reason:      reason,
					Details:     "Automatic timed ban expiry",
				})
				processed++
			} else if s.audit != nil {
				s.audit.ClearModAction(ban.GuildID, ban.UserID, "unban")
			}
			cancelClean()
			continue
		}

		if s.audit != nil {
			s.audit.ClearModAction(ban.GuildID, ban.UserID, "unban")
		}
		s.logger.Warn("failed to unban expired timed ban, will retry", "guild_id", ban.GuildID, "user_id", ban.UserID, "error", err)
	}

	return processed, nil
}

// StartBanExpiryWorker runs an immediate expired-ban sweep and then polls every interval until ctx is canceled.
// The returned channel is closed when the worker exits cleanly.
func (s *Service) StartBanExpiryWorker(ctx context.Context, client bot.DiscordClient, interval time.Duration) <-chan struct{} {
	done := make(chan struct{})
	if interval <= 0 {
		interval = 15 * time.Second
	}

	go func() {
		defer close(done)
		if ctx.Err() != nil {
			return
		}

		sweep := func(now time.Time) {
			defer func() {
				if rec := recover(); rec != nil {
					s.logger.Error("panic recovered in timed ban expiry sweep", "panic", rec)
				}
			}()
			if _, err := s.ProcessExpiredBans(ctx, client, now); err != nil && ctx.Err() == nil {
				s.logger.Warn("timed ban expiry sweep failed", "error", err)
			}
		}

		sweep(time.Now().UTC())

		ticker := time.NewTicker(interval)
		defer ticker.Stop()

		for {
			select {
			case <-ctx.Done():
				return
			case now := <-ticker.C:
				sweep(now.UTC())
			}
		}
	}()

	return done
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
	return bot.TruncateRunes(strings.TrimSpace(b.String()), 2000), nil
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

func (s *Service) emitAudit(ctx context.Context, client bot.DiscordClient, entry bot.ModAuditEntry) {
	if s.audit != nil {
		s.audit.LogModeration(ctx, client, entry)
		return
	}
	s.logModAction(ctx, client, entry.GuildID, entry.Action, entry.TargetID, entry.ModeratorID, entry.Reason, entry.Details)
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

func validateModerationTarget(client bot.DiscordClient, guildID, invokerID, targetID string, requiredBotPerm int64, blockAdmin bool) error {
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
	if client == nil || guildID == "" {
		return nil
	}

	ownerID, ownerErr := client.GuildOwnerID(guildID)
	if ownerErr == nil && ownerID != "" && targetID == ownerID {
		return errors.New("you cannot moderate the server owner")
	}

	if botID != "" && requiredBotPerm != 0 {
		botPerms, err := client.GuildMemberPermissions(guildID, botID)
		if err == nil {
			if (botPerms&requiredBotPerm) != requiredBotPerm &&
				(botPerms&discordgo.PermissionAdministrator) != discordgo.PermissionAdministrator {
				return errors.New("bot lacks the required permission for this action")
			}
		}
	}

	// Target may not be a current guild member (e.g. /ban or /unban by user ID).
	targetPos, targetAdmin, targetErr := client.MemberHighestRolePosition(guildID, targetID)
	if targetErr != nil {
		return nil
	}
	if blockAdmin && targetAdmin {
		return errors.New("you cannot timeout or warn an administrator")
	}

	if invokerID != "" && (ownerErr != nil || invokerID != ownerID) {
		invokerPos, _, err := client.MemberHighestRolePosition(guildID, invokerID)
		if err != nil {
			return fmt.Errorf("failed to verify your role hierarchy: %w", err)
		}
		if invokerPos <= targetPos {
			return errors.New("you cannot moderate a member with an equal or higher role")
		}
	}

	if botID != "" && (ownerErr != nil || botID != ownerID) {
		botPos, _, err := client.MemberHighestRolePosition(guildID, botID)
		if err == nil && botPos <= targetPos {
			return errors.New("bot cannot moderate a member with an equal or higher role")
		}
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
		return "", fmt.Errorf("rule #%d does not exist; use /rules view to see available rules or /rules-manage to create one", ruleNumber)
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
	d, err := ParseDuration(raw)
	if err != nil || d <= 0 || d > maxTimeoutDuration {
		return 0, errInvalidDuration
	}
	return d, nil
}

func isUnknownBanError(err error) bool {
	if err == nil {
		return false
	}
	var restErr *discordgo.RESTError
	if !errors.As(err, &restErr) || restErr == nil {
		return false
	}
	if restErr.Message != nil && restErr.Message.Code == discordgo.ErrCodeUnknownBan {
		return true
	}
	if restErr.Response != nil && restErr.Response.StatusCode == http.StatusNotFound {
		return true
	}
	return false
}
