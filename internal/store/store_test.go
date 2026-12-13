package store

import (
	"context"
	"database/sql"
	"path/filepath"
	"testing"
)

func setupTestDB(t *testing.T) *sql.DB {
	t.Helper()
	db, err := Open(":memory:")
	if err != nil {
		t.Fatalf("Open failed: %v", err)
	}
	t.Cleanup(func() {
		_ = db.Close()
	})
	if err := Migrate(context.Background(), db); err != nil {
		t.Fatalf("Migrate failed: %v", err)
	}
	return db
}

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

func TestGuildRepoGetAndPreserveFields(t *testing.T) {
	db := setupTestDB(t)
	repo := NewGuildRepo(db)
	ctx := context.Background()

	// Unknown guild returns zero-value GuildSettings with GuildID populated and nil error.
	got, err := repo.Get(ctx, "guild-1")
	if err != nil {
		t.Fatalf("Get unknown guild failed: %v", err)
	}
	wantEmpty := GuildSettings{GuildID: "guild-1"}
	if got != wantEmpty {
		t.Fatalf("expected %+v, got %+v", wantEmpty, got)
	}

	// Set modlog channel via read-modify-write.
	s1, err := repo.Get(ctx, "guild-1")
	if err != nil {
		t.Fatalf("Get before modlog upsert failed: %v", err)
	}
	s1.ModlogChannelID = "modlog-ch-1"
	if err := repo.Upsert(ctx, s1); err != nil {
		t.Fatalf("Upsert modlog failed: %v", err)
	}

	// Update welcome settings via read-modify-write and verify ModlogChannelID is preserved.
	s2, err := repo.Get(ctx, "guild-1")
	if err != nil {
		t.Fatalf("Get before welcome upsert failed: %v", err)
	}
	s2.WelcomeChannelID = "welcome-ch-1"
	s2.WelcomeMessage = "Welcome {user} to {server}!"
	if err := repo.Upsert(ctx, s2); err != nil {
		t.Fatalf("Upsert welcome failed: %v", err)
	}

	got, err = repo.Get(ctx, "guild-1")
	if err != nil {
		t.Fatalf("Get after welcome upsert failed: %v", err)
	}
	want := GuildSettings{
		GuildID:          "guild-1",
		ModlogChannelID:  "modlog-ch-1",
		WelcomeChannelID: "welcome-ch-1",
		WelcomeMessage:   "Welcome {user} to {server}!",
	}
	if got != want {
		t.Fatalf("expected %+v, got %+v", want, got)
	}

	// Update autorole and then clear it via read-modify-write.
	s3, err := repo.Get(ctx, "guild-1")
	if err != nil {
		t.Fatalf("Get before autorole upsert failed: %v", err)
	}
	s3.AutoroleID = "role-1"
	if err := repo.Upsert(ctx, s3); err != nil {
		t.Fatalf("Upsert autorole failed: %v", err)
	}

	s4, err := repo.Get(ctx, "guild-1")
	if err != nil {
		t.Fatalf("Get before autorole clear failed: %v", err)
	}
	if s4.AutoroleID != "role-1" || s4.ModlogChannelID != "modlog-ch-1" || s4.WelcomeChannelID != "welcome-ch-1" {
		t.Fatalf("unexpected settings after autorole upsert: %+v", s4)
	}
	s4.AutoroleID = ""
	if err := repo.Upsert(ctx, s4); err != nil {
		t.Fatalf("Upsert autorole clear failed: %v", err)
	}

	got, err = repo.Get(ctx, "guild-1")
	if err != nil {
		t.Fatalf("Get after autorole clear failed: %v", err)
	}
	if got != want {
		t.Fatalf("expected %+v after clearing autorole, got %+v", want, got)
	}
}

func TestWarningRepoAddAndList(t *testing.T) {
	db := setupTestDB(t)
	repo := NewWarningRepo(db)
	ctx := context.Background()

	id1, err := repo.Add(ctx, "guild-1", "user-1", "mod-1", "first warning")
	if err != nil {
		t.Fatalf("Add 1 failed: %v", err)
	}
	id2, err := repo.Add(ctx, "guild-1", "user-1", "mod-2", "second warning")
	if err != nil {
		t.Fatalf("Add 2 failed: %v", err)
	}
	id3, err := repo.Add(ctx, "guild-1", "user-1", "mod-1", "third warning")
	if err != nil {
		t.Fatalf("Add 3 failed: %v", err)
	}
	// Other user and other guild warnings should be isolated.
	if _, err := repo.Add(ctx, "guild-1", "user-2", "mod-1", "other user"); err != nil {
		t.Fatalf("Add other user failed: %v", err)
	}
	if _, err := repo.Add(ctx, "guild-2", "user-1", "mod-1", "other guild"); err != nil {
		t.Fatalf("Add other guild failed: %v", err)
	}

	if !(id1 < id2 && id2 < id3) {
		t.Fatalf("expected strictly increasing warning ids, got %d, %d, %d", id1, id2, id3)
	}

	recent, err := repo.ListRecent(ctx, "guild-1", "user-1", 2)
	if err != nil {
		t.Fatalf("ListRecent failed: %v", err)
	}
	if len(recent) != 2 {
		t.Fatalf("expected 2 warnings, got %d", len(recent))
	}

	if recent[0].ID != id3 || recent[0].Reason != "third warning" || recent[0].ModeratorID != "mod-1" {
		t.Fatalf("unexpected first recent warning: %+v", recent[0])
	}
	if recent[1].ID != id2 || recent[1].Reason != "second warning" || recent[1].ModeratorID != "mod-2" {
		t.Fatalf("unexpected second recent warning: %+v", recent[1])
	}
	for i, w := range recent {
		if w.GuildID != "guild-1" || w.UserID != "user-1" {
			t.Fatalf("warning[%d] has wrong guild/user: %+v", i, w)
		}
		if w.CreatedAt.IsZero() {
			t.Fatalf("warning[%d] expected non-zero CreatedAt", i)
		}
	}

	empty, err := repo.ListRecent(ctx, "guild-1", "unknown-user", 10)
	if err != nil {
		t.Fatalf("ListRecent unknown user failed: %v", err)
	}
	if len(empty) != 0 {
		t.Fatalf("expected 0 warnings for unknown user, got %d", len(empty))
	}
}

func TestRuleRepoLifecycleAndGaps(t *testing.T) {
	db := setupTestDB(t)
	repo := NewRuleRepo(db)
	ctx := context.Background()

	r1, err := repo.AddAuto(ctx, "guild-1", "No spam")
	if err != nil || r1.Number != 1 {
		t.Fatalf("expected rule #1, got %+v, err=%v", r1, err)
	}
	r2, err := repo.AddAuto(ctx, "guild-1", "Be respectful")
	if err != nil || r2.Number != 2 {
		t.Fatalf("expected rule #2, got %+v, err=%v", r2, err)
	}

	// Remove rule 1; gap #1 stays empty on next AddAuto.
	if err := repo.Remove(ctx, "guild-1", 1); err != nil {
		t.Fatalf("Remove #1 failed: %v", err)
	}
	r3, err := repo.AddAuto(ctx, "guild-1", "No NSFW")
	if err != nil || r3.Number != 3 {
		t.Fatalf("expected rule #3 (leaving #1 empty), got %+v, err=%v", r3, err)
	}

	// Set explicitly fills #1 or overwrites #2.
	if _, err := repo.Set(ctx, "guild-1", 1, "No advertising"); err != nil {
		t.Fatalf("Set #1 failed: %v", err)
	}
	if _, err := repo.Set(ctx, "guild-1", 2, "Be kind"); err != nil {
		t.Fatalf("Set #2 overwrite failed: %v", err)
	}

	all, err := repo.List(ctx, "guild-1")
	if err != nil {
		t.Fatalf("List failed: %v", err)
	}
	if len(all) != 3 || all[0].Number != 1 || all[0].Text != "No advertising" || all[1].Text != "Be kind" || all[2].Number != 3 {
		t.Fatalf("unexpected rules list: %+v", all)
	}
}
