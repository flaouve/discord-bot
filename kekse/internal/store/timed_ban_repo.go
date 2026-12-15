package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"time"
)

// TimedBan represents a persisted temporary ban awaiting automatic unban on expiry.
type TimedBan struct {
	GuildID     string
	UserID      string
	ModeratorID string
	Reason      string
	ExpiresAt   time.Time
	CreatedAt   time.Time
}

// TimedBanRepo persists and queries timed bans in SQLite.
type TimedBanRepo struct {
	db *sql.DB
}

// NewTimedBanRepo creates a TimedBanRepo backed by the given SQLite database.
func NewTimedBanRepo(db *sql.DB) *TimedBanRepo {
	return &TimedBanRepo{db: db}
}

// Upsert inserts or replaces a timed ban record for (ban.GuildID, ban.UserID).
func (r *TimedBanRepo) Upsert(ctx context.Context, ban TimedBan) error {
	if r == nil || r.db == nil {
		return errors.New("timed ban repo upsert: db is nil")
	}
	if ban.GuildID == "" || ban.UserID == "" || ban.ModeratorID == "" {
		return errors.New("timed ban repo upsert: guild_id, user_id, and moderator_id are required")
	}
	if ban.ExpiresAt.IsZero() {
		return errors.New("timed ban repo upsert: expires_at is required")
	}

	createdAt := ban.CreatedAt
	if createdAt.IsZero() {
		createdAt = time.Now().UTC()
	}

	const query = `
		INSERT INTO timed_bans (guild_id, user_id, moderator_id, reason, expires_at_ms, created_at_ms)
		VALUES (?, ?, ?, ?, ?, ?)
		ON CONFLICT(guild_id, user_id) DO UPDATE SET
			moderator_id = excluded.moderator_id,
			reason = excluded.reason,
			expires_at_ms = excluded.expires_at_ms,
			created_at_ms = excluded.created_at_ms
	`
	_, err := r.db.ExecContext(
		ctx,
		query,
		ban.GuildID,
		ban.UserID,
		ban.ModeratorID,
		ban.Reason,
		ban.ExpiresAt.UTC().UnixMilli(),
		createdAt.UTC().UnixMilli(),
	)
	if err != nil {
		return fmt.Errorf("timed ban repo upsert: %w", err)
	}
	return nil
}

// Delete removes any timed ban record for (guildID, userID).
func (r *TimedBanRepo) Delete(ctx context.Context, guildID, userID string) error {
	if r == nil || r.db == nil {
		return errors.New("timed ban repo delete: db is nil")
	}
	if guildID == "" || userID == "" {
		return errors.New("timed ban repo delete: guild_id and user_id are required")
	}

	if _, err := r.db.ExecContext(ctx, `DELETE FROM timed_bans WHERE guild_id = ? AND user_id = ?`, guildID, userID); err != nil {
		return fmt.Errorf("timed ban repo delete: %w", err)
	}
	return nil
}

// Get retrieves the timed ban for (guildID, userID), returning (zero, false, nil) if absent.
func (r *TimedBanRepo) Get(ctx context.Context, guildID, userID string) (TimedBan, bool, error) {
	if r == nil || r.db == nil {
		return TimedBan{}, false, errors.New("timed ban repo get: db is nil")
	}
	if guildID == "" || userID == "" {
		return TimedBan{}, false, errors.New("timed ban repo get: guild_id and user_id are required")
	}

	const query = `
		SELECT guild_id, user_id, moderator_id, reason, expires_at_ms, created_at_ms
		FROM timed_bans
		WHERE guild_id = ? AND user_id = ?
	`
	var (
		ban         TimedBan
		expiresAtMs int64
		createdAtMs int64
	)
	err := r.db.QueryRowContext(ctx, query, guildID, userID).Scan(
		&ban.GuildID,
		&ban.UserID,
		&ban.ModeratorID,
		&ban.Reason,
		&expiresAtMs,
		&createdAtMs,
	)
	if errors.Is(err, sql.ErrNoRows) {
		return TimedBan{}, false, nil
	}
	if err != nil {
		return TimedBan{}, false, fmt.Errorf("timed ban repo get: %w", err)
	}

	ban.ExpiresAt = time.UnixMilli(expiresAtMs).UTC()
	ban.CreatedAt = time.UnixMilli(createdAtMs).UTC()
	return ban, true, nil
}

// ListExpired returns all timed bans whose ExpiresAt is at or before now, ordered earliest first.
func (r *TimedBanRepo) ListExpired(ctx context.Context, now time.Time) ([]TimedBan, error) {
	if r == nil || r.db == nil {
		return nil, errors.New("timed ban repo list expired: db is nil")
	}

	const query = `
		SELECT guild_id, user_id, moderator_id, reason, expires_at_ms, created_at_ms
		FROM timed_bans
		WHERE expires_at_ms <= ?
		ORDER BY expires_at_ms ASC, guild_id ASC, user_id ASC
	`
	rows, err := r.db.QueryContext(ctx, query, now.UTC().UnixMilli())
	if err != nil {
		return nil, fmt.Errorf("timed ban repo list expired: %w", err)
	}
	defer rows.Close()

	var out []TimedBan
	for rows.Next() {
		var (
			ban         TimedBan
			expiresAtMs int64
			createdAtMs int64
		)
		if err := rows.Scan(
			&ban.GuildID,
			&ban.UserID,
			&ban.ModeratorID,
			&ban.Reason,
			&expiresAtMs,
			&createdAtMs,
		); err != nil {
			return nil, fmt.Errorf("timed ban repo list expired scan: %w", err)
		}
		ban.ExpiresAt = time.UnixMilli(expiresAtMs).UTC()
		ban.CreatedAt = time.UnixMilli(createdAtMs).UTC()
		out = append(out, ban)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("timed ban repo list expired rows: %w", err)
	}
	return out, nil
}
