package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"time"
)

// Warning represents a persisted moderation warning issued to a guild member.
type Warning struct {
	ID          int64
	GuildID     string
	UserID      string
	ModeratorID string
	Reason      string
	CreatedAt   time.Time
}

// WarningRepo persists and queries moderation warnings in SQLite.
type WarningRepo struct {
	db *sql.DB
}

// NewWarningRepo creates a WarningRepo backed by the given SQLite database.
func NewWarningRepo(db *sql.DB) *WarningRepo {
	return &WarningRepo{db: db}
}

// Add inserts a new warning and returns its generated row ID.
func (r *WarningRepo) Add(ctx context.Context, guildID, userID, modID, reason string) (int64, error) {
	if r == nil || r.db == nil {
		return 0, errors.New("warning repo add: db is nil")
	}
	if guildID == "" || userID == "" || modID == "" {
		return 0, errors.New("warning repo add: guild_id, user_id, and moderator_id are required")
	}

	const query = `
		INSERT INTO warnings (guild_id, user_id, moderator_id, reason)
		VALUES (?, ?, ?, ?)
	`

	res, err := r.db.ExecContext(ctx, query, guildID, userID, modID, reason)
	if err != nil {
		return 0, fmt.Errorf("warning repo add: %w", err)
	}

	id, err := res.LastInsertId()
	if err != nil {
		return 0, fmt.Errorf("warning repo add last insert id: %w", err)
	}

	return id, nil
}

// ListRecent returns up to limit most recent warnings for userID in guildID,
// ordered from newest to oldest by descending id.
func (r *WarningRepo) ListRecent(ctx context.Context, guildID, userID string, limit int) ([]Warning, error) {
	if r == nil || r.db == nil {
		return nil, errors.New("warning repo list: db is nil")
	}
	if guildID == "" || userID == "" {
		return nil, errors.New("warning repo list: guild_id and user_id are required")
	}
	if limit <= 0 {
		return nil, nil
	}

	const query = `
		SELECT id, guild_id, user_id, moderator_id, reason, created_at
		FROM warnings
		WHERE guild_id = ? AND user_id = ?
		ORDER BY id DESC
		LIMIT ?
	`

	rows, err := r.db.QueryContext(ctx, query, guildID, userID, limit)
	if err != nil {
		return nil, fmt.Errorf("warning repo list: %w", err)
	}
	defer rows.Close()

	var warnings []Warning
	for rows.Next() {
		var w Warning
		if err := rows.Scan(
			&w.ID,
			&w.GuildID,
			&w.UserID,
			&w.ModeratorID,
			&w.Reason,
			&w.CreatedAt,
		); err != nil {
			return nil, fmt.Errorf("warning repo list scan: %w", err)
		}
		warnings = append(warnings, w)
	}
	if err := rows.Err(); err != nil {
		return nil, fmt.Errorf("warning repo list rows: %w", err)
	}

	return warnings, nil
}
