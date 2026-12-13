package store

import (
	"context"
	"path/filepath"
	"testing"
)

func TestOpenAndMigrateCreatesTables(t *testing.T) {
	db, err := Open(":memory:")
	if err != nil {
		t.Fatalf("Open failed: %v", err)
	}
	defer db.Close()

	if err := Migrate(context.Background(), db); err != nil {
		t.Fatalf("Migrate failed: %v", err)
	}
	if err := Migrate(context.Background(), db); err != nil {
		t.Fatalf("second Migrate failed: %v", err)
	}

	tables := []string{"guild_settings", "warnings"}
	for _, tbl := range tables {
		var name string
		err := db.QueryRow(`SELECT name FROM sqlite_master WHERE type='table' AND name=?`, tbl).Scan(&name)
		if err != nil || name != tbl {
			t.Fatalf("expected table %q to exist, err=%v", tbl, err)
		}
	}
}

func TestOpenConfiguresPragmasAndFileWAL(t *testing.T) {
	memDB, err := Open(":memory:")
	if err != nil {
		t.Fatalf("Open(:memory:) failed: %v", err)
	}
	defer memDB.Close()

	var fk int
	if err := memDB.QueryRow(`PRAGMA foreign_keys`).Scan(&fk); err != nil {
		t.Fatalf("query foreign_keys failed: %v", err)
	}
	if fk != 1 {
		t.Fatalf("expected foreign_keys=1, got %d", fk)
	}

	dbPath := filepath.Join(t.TempDir(), "test.db")
	fileDB, err := Open(dbPath)
	if err != nil {
		t.Fatalf("Open(%q) failed: %v", dbPath, err)
	}
	defer fileDB.Close()

	if err := fileDB.QueryRow(`PRAGMA foreign_keys`).Scan(&fk); err != nil {
		t.Fatalf("query file foreign_keys failed: %v", err)
	}
	if fk != 1 {
		t.Fatalf("expected file foreign_keys=1, got %d", fk)
	}

	var mode string
	if err := fileDB.QueryRow(`PRAGMA journal_mode`).Scan(&mode); err != nil {
		t.Fatalf("query journal_mode failed: %v", err)
	}
	if mode != "wal" {
		t.Fatalf("expected journal_mode=wal, got %q", mode)
	}
}

func TestMigrateSchemaColumnsAndDefaults(t *testing.T) {
	db, err := Open(":memory:")
	if err != nil {
		t.Fatalf("Open failed: %v", err)
	}
	defer db.Close()

	if err := Migrate(context.Background(), db); err != nil {
		t.Fatalf("Migrate failed: %v", err)
	}

	if _, err := db.Exec(`INSERT INTO guild_settings (guild_id) VALUES ('g1')`); err != nil {
		t.Fatalf("insert default guild_settings failed: %v", err)
	}

	var modlog, welcomeCh, welcomeMsg, autorole string
	err = db.QueryRow(
		`SELECT modlog_channel_id, welcome_channel_id, welcome_message, autorole_id FROM guild_settings WHERE guild_id = 'g1'`,
	).Scan(&modlog, &welcomeCh, &welcomeMsg, &autorole)
	if err != nil {
		t.Fatalf("select guild_settings failed: %v", err)
	}
	if modlog != "" || welcomeCh != "" || welcomeMsg != "" || autorole != "" {
		t.Fatalf("expected empty string defaults, got modlog=%q welcomeCh=%q welcomeMsg=%q autorole=%q", modlog, welcomeCh, welcomeMsg, autorole)
	}

	if _, err := db.Exec(
		`INSERT INTO warnings (guild_id, user_id, moderator_id, reason) VALUES ('g1', 'u1', 'm1', 'spam')`,
	); err != nil {
		t.Fatalf("insert warning failed: %v", err)
	}

	var id int64
	var createdAt string
	if err := db.QueryRow(`SELECT id, created_at FROM warnings WHERE guild_id = 'g1'`).Scan(&id, &createdAt); err != nil {
		t.Fatalf("select warning failed: %v", err)
	}
	if id != 1 || createdAt == "" {
		t.Fatalf("expected id=1 and non-empty created_at, got id=%d created_at=%q", id, createdAt)
	}
}
