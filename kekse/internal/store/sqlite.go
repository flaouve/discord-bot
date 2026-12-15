package store

import (
	"database/sql"
	"fmt"
	"strings"

	_ "modernc.org/sqlite"
)

func isMemoryDSN(dsn string) bool {
	trimmed := strings.TrimSpace(dsn)
	return trimmed == ":memory:" ||
		strings.HasPrefix(trimmed, "file::memory:") ||
		strings.Contains(trimmed, "mode=memory")
}

// Open opens a SQLite database connection, serializes writes to a single
// connection, and configures foreign keys, busy timeout, and WAL journaling (for file DSNs).
func Open(dsn string) (*sql.DB, error) {
	db, err := sql.Open("sqlite", dsn)
	if err != nil {
		return nil, fmt.Errorf("open sqlite: %w", err)
	}

	// SQLite allows one writer at a time; keeping a single open connection
	// prevents SQLITE_BUSY errors and ensures connection-scoped PRAGMAs persist.
	db.SetMaxOpenConns(1)

	if _, err := db.Exec(`PRAGMA foreign_keys = ON;`); err != nil {
		_ = db.Close()
		return nil, fmt.Errorf("enable foreign_keys: %w", err)
	}
	if _, err := db.Exec(`PRAGMA busy_timeout = 5000;`); err != nil {
		_ = db.Close()
		return nil, fmt.Errorf("set busy_timeout: %w", err)
	}

	if !isMemoryDSN(dsn) {
		if _, err := db.Exec(`PRAGMA journal_mode = WAL;`); err != nil {
			_ = db.Close()
			return nil, fmt.Errorf("enable wal journal_mode: %w", err)
		}
		if _, err := db.Exec(`PRAGMA synchronous = NORMAL;`); err != nil {
			_ = db.Close()
			return nil, fmt.Errorf("set synchronous normal: %w", err)
		}
	}

	return db, nil
}
