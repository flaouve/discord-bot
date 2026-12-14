package bot

import "context"

// ModAuditEntry describes a moderation action to be logged by the audit subsystem.
type ModAuditEntry struct {
	GuildID     string
	EventType   string // canonical LogEventType string, e.g. "mod_ban", "mod_unban"
	Action      string // "Ban", "Unban", "Kick", "Timeout", "Untimeout", "Warn"
	TargetID    string
	ModeratorID string
	Reason      string
	Details     string
}

// ModAuditLogger records moderation audit logs and tracks bot-initiated moderation
// actions to deduplicate against incoming Discord gateway events.
type ModAuditLogger interface {
	LogModeration(ctx context.Context, client DiscordClient, entry ModAuditEntry)
	MarkModAction(guildID, userID, action string)
	ClearModAction(guildID, userID, action string)
}
