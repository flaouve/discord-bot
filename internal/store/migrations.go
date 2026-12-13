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
}

// Migrate applies idempotent schema migrations to the SQLite database.
func Migrate(ctx context.Context, db *sql.DB) error {
	if db == nil {
		return errors.New("migrate: db is nil")
	}

	for _, stmt := range schemaStatements {
		if _, err := db.ExecContext(ctx, stmt); err != nil {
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
		if err := ensureColumn(ctx, db, "guild_settings", col, "TEXT NOT NULL DEFAULT ''"); err != nil {
			return fmt.Errorf("migrate: %w", err)
		}
	}

	return nil
}

func ensureColumn(ctx context.Context, db *sql.DB, table, column, def string) error {
	rows, err := db.QueryContext(ctx, fmt.Sprintf("PRAGMA table_info(%s);", table))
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

	_, err = db.ExecContext(ctx, fmt.Sprintf("ALTER TABLE %s ADD COLUMN %s %s;", table, column, def))
	return err
}
