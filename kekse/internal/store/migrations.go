package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
)

var schemaStatements = []string{
	`CREATE TABLE IF NOT EXISTS guild_settings (
		guild_id TEXT PRIMARY KEY,
		modlog_channel_id TEXT NOT NULL DEFAULT '',
		welcome_channel_id TEXT NOT NULL DEFAULT '',
		welcome_message TEXT NOT NULL DEFAULT '',
		autorole_id TEXT NOT NULL DEFAULT '',
		bot_nickname TEXT NOT NULL DEFAULT '',
		embed_color TEXT NOT NULL DEFAULT '',
		embed_footer TEXT NOT NULL DEFAULT '',
		welcome_title TEXT NOT NULL DEFAULT '',
		rules_title TEXT NOT NULL DEFAULT '',
		modlog_title TEXT NOT NULL DEFAULT ''
	);`,
	`CREATE TABLE IF NOT EXISTS warnings (
		id INTEGER PRIMARY KEY AUTOINCREMENT,
		guild_id TEXT NOT NULL,
		user_id TEXT NOT NULL,
		moderator_id TEXT NOT NULL,
		reason TEXT NOT NULL,
		created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
	);`,
	`CREATE TABLE IF NOT EXISTS rules (
		guild_id TEXT NOT NULL,
		rule_number INTEGER NOT NULL,
		text TEXT NOT NULL,
		created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
		PRIMARY KEY (guild_id, rule_number)
	);`,
	`CREATE TABLE IF NOT EXISTS guild_log_config (
		guild_id TEXT PRIMARY KEY,
		routing_mode TEXT NOT NULL DEFAULT 'single',
		single_channel_id TEXT NOT NULL DEFAULT '',
		global_embed INTEGER NOT NULL DEFAULT 1
	);`,
	`CREATE TABLE IF NOT EXISTS guild_log_categories (
		guild_id TEXT NOT NULL,
		category TEXT NOT NULL,
		enabled INTEGER,
		channel_id TEXT NOT NULL DEFAULT '',
		embed_override INTEGER,
		PRIMARY KEY (guild_id, category)
	);`,
	`CREATE TABLE IF NOT EXISTS guild_log_events (
		guild_id TEXT NOT NULL,
		event_type TEXT NOT NULL,
		enabled INTEGER,
		channel_id TEXT NOT NULL DEFAULT '',
		embed_override INTEGER,
		PRIMARY KEY (guild_id, event_type)
	);`,
	`CREATE TABLE IF NOT EXISTS timed_bans (
		guild_id TEXT NOT NULL,
		user_id TEXT NOT NULL,
		moderator_id TEXT NOT NULL,
		reason TEXT NOT NULL,
		expires_at_ms INTEGER NOT NULL,
		created_at_ms INTEGER NOT NULL,
		PRIMARY KEY (guild_id, user_id)
	);`,
	`CREATE INDEX IF NOT EXISTS idx_timed_bans_expires_at ON timed_bans(expires_at_ms);`,
	`CREATE INDEX IF NOT EXISTS idx_warnings_guild_user_id ON warnings(guild_id, user_id, id DESC);`,
}

// Migrate applies idempotent schema migrations to the SQLite database inside a transaction.
func Migrate(ctx context.Context, db *sql.DB) error {
	if db == nil {
		return errors.New("migrate: db is nil")
	}

	tx, err := db.BeginTx(ctx, nil)
	if err != nil {
		return fmt.Errorf("migrate begin tx: %w", err)
	}
	defer func() { _ = tx.Rollback() }()

	for _, stmt := range schemaStatements {
		if _, err := tx.ExecContext(ctx, stmt); err != nil {
			return fmt.Errorf("migrate: %w", err)
		}
	}

	extraColumns := []string{
		"bot_nickname",
		"embed_color",
		"embed_footer",
		"welcome_title",
		"rules_title",
		"modlog_title",
	}
	for _, col := range extraColumns {
		if err := ensureColumn(ctx, tx, "guild_settings", col, "TEXT NOT NULL DEFAULT ''"); err != nil {
			return fmt.Errorf("migrate: %w", err)
		}
	}

	if err := ensureColumn(ctx, tx, "guild_log_events", "channel_id", "TEXT NOT NULL DEFAULT ''"); err != nil {
		return fmt.Errorf("migrate: %w", err)
	}

	if err := tx.Commit(); err != nil {
		return fmt.Errorf("migrate commit: %w", err)
	}
	return nil
}

func ensureColumn(ctx context.Context, tx *sql.Tx, table, column, def string) error {
	rows, err := tx.QueryContext(ctx, fmt.Sprintf("PRAGMA table_info(%s);", table))
	if err != nil {
		return err
	}
	defer rows.Close()

	for rows.Next() {
		var (
			cid       int
			name      string
			colType   string
			notNull   int
			dfltValue sql.NullString
			pk        int
		)
		if err := rows.Scan(&cid, &name, &colType, &notNull, &dfltValue, &pk); err != nil {
			return err
		}
		if name == column {
			return nil
		}
	}
	if err := rows.Err(); err != nil {
		return err
	}

	_, err = tx.ExecContext(ctx, fmt.Sprintf("ALTER TABLE %s ADD COLUMN %s %s;", table, column, def))
	return err
}
