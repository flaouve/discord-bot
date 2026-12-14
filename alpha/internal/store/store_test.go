package store

import (
	"context"
	"database/sql"
	"path/filepath"
	"testing"
	"time"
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

	tables := []string{
		"guild_settings",
		"warnings",
		"rules",
		"guild_log_config",
		"guild_log_categories",
		"guild_log_events",
		"timed_bans",
	}
	for _, tbl := range tables {
		var name string
		err := db.QueryRow(`SELECT name FROM sqlite_master WHERE type='table' AND name=?`, tbl).Scan(&name)
		if err != nil || name != tbl {
			t.Fatalf("expected table %q to exist, err=%v", tbl, err)
		}
	}

	var idxName string
	if err := db.QueryRow(`SELECT name FROM sqlite_master WHERE type='index' AND name='idx_timed_bans_expires_at'`).Scan(&idxName); err != nil || idxName != "idx_timed_bans_expires_at" {
		t.Fatalf("expected index idx_timed_bans_expires_at to exist, err=%v", err)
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

func TestLogTypesRegistryAndDefaults(t *testing.T) {
	cats := AllCategories()
	if len(cats) != 12 {
		t.Fatalf("expected 12 categories, got %d", len(cats))
	}
	if len(cats) > 25 {
		t.Fatalf("expected <= 25 categories for Discord UI limits, got %d", len(cats))
	}

	var expectedOrder []LogEventType
	totalEvents := 0
	for _, cat := range cats {
		if !IsValidCategory(cat) {
			t.Fatalf("expected %q to be valid category", cat)
		}
		catLabel := CategoryLabel(cat)
		if catLabel == "" || len(catLabel) > 100 {
			t.Fatalf("expected non-empty label <= 100 chars for %q, got %q", cat, catLabel)
		}
		wantDefault := cat == LogCatModeration
		if got := DefaultCategoryEnabled(cat); got != wantDefault {
			t.Fatalf("DefaultCategoryEnabled(%q) = %v, want %v", cat, got, wantDefault)
		}

		evs := EventsForCategory(cat)
		if len(evs) == 0 {
			t.Fatalf("expected events for category %q", cat)
		}
		if len(evs) > 25 {
			t.Fatalf("expected <= 25 events in category %q, got %d", cat, len(evs))
		}
		for _, ev := range evs {
			totalEvents++
			expectedOrder = append(expectedOrder, ev)
			if !IsValidEventType(ev) {
				t.Fatalf("expected %q to be valid event type", ev)
			}
			gotCat, ok := CategoryForEvent(ev)
			if !ok || gotCat != cat {
				t.Fatalf("CategoryForEvent(%q) = (%q, %v), want (%q, true)", ev, gotCat, ok, cat)
			}
			evLabel := EventLabel(ev)
			if evLabel == "" || len(evLabel) > 100 {
				t.Fatalf("expected non-empty EventLabel <= 100 chars for %q, got %q", ev, evLabel)
			}
		}
	}

	if totalEvents != 77 || totalEvents != len(eventRegistry) {
		t.Fatalf("expected 77 canonical event types matching registry, got total=%d registry=%d", totalEvents, len(eventRegistry))
	}

	all := AllEvents()
	if len(all) != 77 {
		t.Fatalf("expected AllEvents() len 77, got %d", len(all))
	}
	for i, ev := range all {
		if ev != expectedOrder[i] {
			t.Fatalf("AllEvents()[%d] = %q, want %q", i, ev, expectedOrder[i])
		}
	}

	for _, mode := range []RoutingMode{RoutingModeSingle, RoutingModePerCategory, RoutingModePerEvent} {
		if !IsValidRoutingMode(mode) {
			t.Fatalf("expected IsValidRoutingMode(%q) to be true", mode)
		}
	}
	if IsValidRoutingMode("invalid") {
		t.Fatal("expected IsValidRoutingMode(\"invalid\") to be false")
	}

	if IsValidCategory("nonexistent") {
		t.Fatal("expected nonexistent category to be invalid")
	}
	if IsValidEventType("nonexistent") {
		t.Fatal("expected nonexistent event to be invalid")
	}
	if DefaultCategoryEnabled("nonexistent") {
		t.Fatal("expected nonexistent category default to be false")
	}
}

func TestLogRepoDefaultsAndEnablePrecedence(t *testing.T) {
	db := setupTestDB(t)
	repo := NewLogRepo(db)
	ctx := context.Background()

	// Default settings for unknown guild:
	// - RoutingModeSingle
	// - GlobalEmbed = true
	// - Moderation events enabled; all other 6 categories disabled
	def, err := repo.Get(ctx, "guild-1")
	if err != nil {
		t.Fatalf("Get default failed: %v", err)
	}
	if def.GuildID != "guild-1" || def.RoutingMode != RoutingModeSingle || !def.GlobalEmbed || def.SingleChannelID != "" {
		t.Fatalf("unexpected default settings: %+v", def)
	}
	for _, cat := range AllCategories() {
		want := cat == LogCatModeration
		for _, ev := range EventsForCategory(cat) {
			if got := def.IsEventEnabled(ev); got != want {
				t.Fatalf("default IsEventEnabled(%q) = %v, want %v", ev, got, want)
			}
			if !def.UseEmbed(ev) {
				t.Fatalf("default UseEmbed(%q) = false, want true", ev)
			}
		}
	}
	if def.IsEventEnabled("unknown_event") {
		t.Fatal("expected unknown event to be disabled")
	}

	// Enable Messages category -> all message events become enabled.
	if err := repo.SetCategoryEnabled(ctx, "guild-1", LogCatMessages, true); err != nil {
		t.Fatalf("SetCategoryEnabled messages failed: %v", err)
	}
	// Disable only message_edit -> overrides category.
	if err := repo.SetEventEnabled(ctx, "guild-1", LogEventMessageEdit, false); err != nil {
		t.Fatalf("SetEventEnabled message_edit failed: %v", err)
	}
	// Also set an embed override on message_edit to verify SetCategoryEnabled does NOT wipe embed_override.
	boolFalse := false
	if err := repo.SetEventEmbed(ctx, "guild-1", LogEventMessageEdit, &boolFalse); err != nil {
		t.Fatalf("SetEventEmbed message_edit failed: %v", err)
	}
	// Enable single event member_join while member category remains disabled.
	if err := repo.SetEventEnabled(ctx, "guild-1", LogEventMemberJoin, true); err != nil {
		t.Fatalf("SetEventEnabled member_join failed: %v", err)
	}

	s, err := repo.Get(ctx, "guild-1")
	if err != nil {
		t.Fatalf("Get failed: %v", err)
	}
	if s.IsEventEnabled(LogEventMessageEdit) {
		t.Fatal("expected message_edit to be disabled by event override")
	}
	if !s.IsEventEnabled(LogEventMessageDelete) || !s.IsEventEnabled(LogEventMessageBulkDelete) {
		t.Fatal("expected message_delete and message_bulk_delete to be enabled")
	}
	if !s.IsEventEnabled(LogEventMemberJoin) || s.IsEventEnabled(LogEventMemberLeave) {
		t.Fatal("expected only member_join to be enabled in disabled member category")
	}

	// Toggling Messages category ON again must clear per-event enabled overrides in Messages
	// while keeping member_join's override and message_edit's embed_override intact.
	if err := repo.SetCategoryEnabled(ctx, "guild-1", LogCatMessages, true); err != nil {
		t.Fatalf("SetCategoryEnabled messages re-enable failed: %v", err)
	}
	s, err = repo.Get(ctx, "guild-1")
	if err != nil {
		t.Fatalf("Get after SetCategoryEnabled failed: %v", err)
	}
	if !s.IsEventEnabled(LogEventMessageEdit) {
		t.Fatal("expected message_edit to be enabled after category toggle cleared event enabled override")
	}
	if s.Events[LogEventMessageEdit].Enabled != nil {
		t.Fatalf("expected message_edit Enabled to be nil, got %v", *s.Events[LogEventMessageEdit].Enabled)
	}
	if s.UseEmbed(LogEventMessageEdit) {
		t.Fatal("expected message_edit EmbedOverride=false to be preserved when category enabled toggled")
	}
	if !s.IsEventEnabled(LogEventMemberJoin) {
		t.Fatal("expected member_join override in other category to remain intact")
	}

	// Disabling moderation category turns off moderation events.
	if err := repo.SetCategoryEnabled(ctx, "guild-1", LogCatModeration, false); err != nil {
		t.Fatalf("SetCategoryEnabled moderation false failed: %v", err)
	}
	s, err = repo.Get(ctx, "guild-1")
	if err != nil {
		t.Fatalf("Get after moderation disable failed: %v", err)
	}
	if s.IsEventEnabled(LogEventModBan) {
		t.Fatal("expected mod_ban to be disabled after disabling moderation category")
	}
}

func TestLogRepoEmbedOverridePrecedence(t *testing.T) {
	db := setupTestDB(t)
	repo := NewLogRepo(db)
	ctx := context.Background()

	boolTrue := true
	boolFalse := false

	// Global=false -> Category=true -> Event=false.
	if err := repo.SetGlobalEmbed(ctx, "guild-1", false); err != nil {
		t.Fatalf("SetGlobalEmbed false failed: %v", err)
	}
	if err := repo.SetCategoryEmbed(ctx, "guild-1", LogCatVoice, &boolTrue); err != nil {
		t.Fatalf("SetCategoryEmbed voice true failed: %v", err)
	}
	if err := repo.SetEventEmbed(ctx, "guild-1", LogEventVoiceJoin, &boolFalse); err != nil {
		t.Fatalf("SetEventEmbed voice_join false failed: %v", err)
	}

	s, err := repo.Get(ctx, "guild-1")
	if err != nil {
		t.Fatalf("Get failed: %v", err)
	}
	if s.UseEmbed(LogEventVoiceJoin) {
		t.Fatal("expected voice_join to use plain text (event override false)")
	}
	if !s.UseEmbed(LogEventVoiceLeave) {
		t.Fatal("expected voice_leave to use embed (category override true)")
	}
	if s.UseEmbed(LogEventModBan) {
		t.Fatal("expected mod_ban to use plain text (global false)")
	}

	// Clear event override -> falls back to category override (true).
	if err := repo.SetEventEmbed(ctx, "guild-1", LogEventVoiceJoin, nil); err != nil {
		t.Fatalf("SetEventEmbed nil failed: %v", err)
	}
	s, err = repo.Get(ctx, "guild-1")
	if err != nil {
		t.Fatalf("Get after clear event embed failed: %v", err)
	}
	if !s.UseEmbed(LogEventVoiceJoin) {
		t.Fatal("expected voice_join to fall back to category override true")
	}

	// Clear category override -> falls back to global (false).
	if err := repo.SetCategoryEmbed(ctx, "guild-1", LogCatVoice, nil); err != nil {
		t.Fatalf("SetCategoryEmbed nil failed: %v", err)
	}
	s, err = repo.Get(ctx, "guild-1")
	if err != nil {
		t.Fatalf("Get after clear category embed failed: %v", err)
	}
	if s.UseEmbed(LogEventVoiceJoin) {
		t.Fatal("expected voice_join to fall back to global false")
	}
}

func TestLogRepoChannelRoutingResolution(t *testing.T) {
	db := setupTestDB(t)
	repo := NewLogRepo(db)
	ctx := context.Background()

	// Default single mode with empty SingleChannelID falls back to legacy modlog channel ONLY for moderation.
	s, err := repo.Get(ctx, "guild-1")
	if err != nil {
		t.Fatalf("Get failed: %v", err)
	}
	if got := s.ResolveChannel(LogCatModeration, "legacy-modlog"); got != "legacy-modlog" {
		t.Fatalf("ResolveChannel(moderation) = %q, want legacy-modlog", got)
	}
	if got := s.ResolveChannel(LogCatMessages, "legacy-modlog"); got != "" {
		t.Fatalf("ResolveChannel(messages) = %q, want empty", got)
	}

	// Setting SingleChannelID routes all categories to SingleChannelID (overriding legacy fallback).
	if err := repo.SetSingleChannel(ctx, "guild-1", "single-ch"); err != nil {
		t.Fatalf("SetSingleChannel failed: %v", err)
	}
	s, err = repo.Get(ctx, "guild-1")
	if err != nil {
		t.Fatalf("Get after SetSingleChannel failed: %v", err)
	}
	for _, cat := range AllCategories() {
		if got := s.ResolveChannel(cat, "legacy-modlog"); got != "single-ch" {
			t.Fatalf("single mode ResolveChannel(%q) = %q, want single-ch", cat, got)
		}
	}

	// Switch to per_category mode and configure specific category channels.
	if err := repo.SetRoutingMode(ctx, "guild-1", RoutingModePerCategory); err != nil {
		t.Fatalf("SetRoutingMode failed: %v", err)
	}
	if err := repo.SetCategoryChannel(ctx, "guild-1", LogCatMessages, "msg-ch"); err != nil {
		t.Fatalf("SetCategoryChannel messages failed: %v", err)
	}
	if err := repo.SetCategoryChannel(ctx, "guild-1", LogCatVoice, "voice-ch"); err != nil {
		t.Fatalf("SetCategoryChannel voice failed: %v", err)
	}

	s, err = repo.Get(ctx, "guild-1")
	if err != nil {
		t.Fatalf("Get per_category failed: %v", err)
	}
	if got := s.ResolveChannel(LogCatMessages, "legacy-modlog"); got != "msg-ch" {
		t.Fatalf("per_category messages = %q, want msg-ch", got)
	}
	if got := s.ResolveChannel(LogCatVoice, "legacy-modlog"); got != "voice-ch" {
		t.Fatalf("per_category voice = %q, want voice-ch", got)
	}
	// Moderation without category channel falls back to legacy modlog.
	if got := s.ResolveChannel(LogCatModeration, "legacy-modlog"); got != "legacy-modlog" {
		t.Fatalf("per_category moderation fallback = %q, want legacy-modlog", got)
	}
	// Unconfigured non-moderation category returns "".
	if got := s.ResolveChannel(LogCatTyping, "legacy-modlog"); got != "" {
		t.Fatalf("per_category typing = %q, want empty", got)
	}

	// Clear single channel and verify invalid input guards.
	if err := repo.SetSingleChannel(ctx, "guild-1", ""); err != nil {
		t.Fatalf("SetSingleChannel clear failed: %v", err)
	}
	if err := repo.SetCategoryEnabled(ctx, "guild-1", "bad", true); err == nil {
		t.Fatal("expected error for invalid category")
	}
	if err := repo.SetEventEnabled(ctx, "guild-1", "bad", true); err == nil {
		t.Fatal("expected error for invalid event")
	}
	if err := repo.SetRoutingMode(ctx, "guild-1", "invalid"); err == nil {
		t.Fatal("expected error for invalid routing mode")
	}
}

func TestLogRepoPerEventRoutingAndPrecedence(t *testing.T) {
	db := setupTestDB(t)
	repo := NewLogRepo(db)
	ctx := context.Background()

	if err := repo.SetRoutingMode(ctx, "g1", RoutingModePerEvent); err != nil {
		t.Fatalf("SetRoutingMode(per_event) failed: %v", err)
	}
	if err := repo.SetSingleChannel(ctx, "g1", "single-ch"); err != nil {
		t.Fatalf("SetSingleChannel failed: %v", err)
	}
	if err := repo.SetCategoryChannel(ctx, "g1", LogCatVoice, "vc-cat-ch"); err != nil {
		t.Fatalf("SetCategoryChannel failed: %v", err)
	}
	boolFalse := false
	if err := repo.SetEventEmbed(ctx, "g1", LogEventVoiceJoin, &boolFalse); err != nil {
		t.Fatalf("SetEventEmbed failed: %v", err)
	}
	if err := repo.SetEventEnabled(ctx, "g1", LogEventVoiceJoin, true); err != nil {
		t.Fatalf("SetEventEnabled failed: %v", err)
	}
	if err := repo.SetEventChannel(ctx, "g1", LogEventVoiceJoin, "vj-ev-ch"); err != nil {
		t.Fatalf("SetEventChannel failed: %v", err)
	}

	s, err := repo.Get(ctx, "g1")
	if err != nil {
		t.Fatalf("Get failed: %v", err)
	}
	if s.RoutingMode != RoutingModePerEvent {
		t.Fatalf("RoutingMode = %q, want %q", s.RoutingMode, RoutingModePerEvent)
	}
	if got := s.ResolveChannelForEvent(LogEventVoiceJoin, "legacy"); got != "vj-ev-ch" {
		t.Fatalf("ResolveChannelForEvent(voice_join) = %q, want vj-ev-ch", got)
	}
	if got := s.ResolveChannelForEvent(LogEventVoiceLeave, "legacy"); got != "vc-cat-ch" {
		t.Fatalf("ResolveChannelForEvent(voice_leave) = %q, want vc-cat-ch", got)
	}
	if got := s.ResolveChannelForEvent(LogEventModBan, "legacy"); got != "legacy" {
		t.Fatalf("ResolveChannelForEvent(mod_ban) = %q, want legacy", got)
	}
	if got := s.ResolveChannelForEvent(LogEventMessageReactionAdd, "legacy"); got != "" {
		t.Fatalf("ResolveChannelForEvent(message_reaction_add) = %q, want empty", got)
	}
	if got := s.ResolveChannelForEvent("unknown_event", "legacy"); got != "" {
		t.Fatalf("ResolveChannelForEvent(unknown_event) = %q, want empty", got)
	}
	if got := s.ResolveChannel(LogCatVoice, "legacy"); got != "vc-cat-ch" {
		t.Fatalf("ResolveChannel(voice) in per_event mode = %q, want vc-cat-ch", got)
	}
	if got := s.ResolveChannel(LogCatModeration, "legacy"); got != "legacy" {
		t.Fatalf("ResolveChannel(moderation) in per_event mode = %q, want legacy", got)
	}
	if !s.IsEventEnabled(LogEventVoiceJoin) {
		t.Fatal("expected SetEventChannel not to clear Enabled")
	}
	if s.UseEmbed(LogEventVoiceJoin) {
		t.Fatal("expected SetEventChannel not to clear EmbedOverride=false")
	}

	// Clearing event channel preserves Enabled and EmbedOverride and falls back to category channel.
	if err := repo.SetEventChannel(ctx, "g1", LogEventVoiceJoin, ""); err != nil {
		t.Fatalf("SetEventChannel clear failed: %v", err)
	}
	s, err = repo.Get(ctx, "g1")
	if err != nil {
		t.Fatalf("Get after clear failed: %v", err)
	}
	if got := s.ResolveChannelForEvent(LogEventVoiceJoin, "legacy"); got != "vc-cat-ch" {
		t.Fatalf("after clear, ResolveChannelForEvent(voice_join) = %q, want vc-cat-ch", got)
	}
	if !s.IsEventEnabled(LogEventVoiceJoin) || s.UseEmbed(LogEventVoiceJoin) {
		t.Fatal("expected clearing event channel to preserve Enabled and EmbedOverride")
	}

	// Non-per_event routing modes ignore per-event channels.
	if err := repo.SetEventChannel(ctx, "g1", LogEventVoiceJoin, "vj-ev-ch"); err != nil {
		t.Fatalf("SetEventChannel re-set failed: %v", err)
	}
	if err := repo.SetRoutingMode(ctx, "g1", RoutingModePerCategory); err != nil {
		t.Fatalf("SetRoutingMode(per_category) failed: %v", err)
	}
	s, _ = repo.Get(ctx, "g1")
	if got := s.ResolveChannelForEvent(LogEventVoiceJoin, "legacy"); got != "vc-cat-ch" {
		t.Fatalf("per_category mode ResolveChannelForEvent(voice_join) = %q, want vc-cat-ch", got)
	}
	if err := repo.SetRoutingMode(ctx, "g1", RoutingModeSingle); err != nil {
		t.Fatalf("SetRoutingMode(single) failed: %v", err)
	}
	s, _ = repo.Get(ctx, "g1")
	if got := s.ResolveChannelForEvent(LogEventVoiceJoin, "legacy"); got != "single-ch" {
		t.Fatalf("single mode ResolveChannelForEvent(voice_join) = %q, want single-ch", got)
	}

	// Validation guards.
	if err := repo.SetEventChannel(ctx, "", LogEventVoiceJoin, "ch"); err == nil {
		t.Fatal("expected error for empty guildID")
	}
	if err := repo.SetEventChannel(ctx, "g1", "bad_event", "ch"); err == nil {
		t.Fatal("expected error for invalid event type")
	}
}

func TestMigrateLegacyGuildLogEventsAddsChannelIDColumn(t *testing.T) {
	db, err := Open(":memory:")
	if err != nil {
		t.Fatalf("Open failed: %v", err)
	}
	defer db.Close()

	ctx := context.Background()
	_, err = db.ExecContext(ctx, `
		CREATE TABLE guild_log_events (
			guild_id TEXT NOT NULL,
			event_type TEXT NOT NULL,
			enabled INTEGER,
			embed_override INTEGER,
			PRIMARY KEY (guild_id, event_type)
		);
		INSERT INTO guild_log_events (guild_id, event_type, enabled, embed_override)
		VALUES ('g1', 'message_edit', 1, 0);
	`)
	if err != nil {
		t.Fatalf("seed legacy schema failed: %v", err)
	}

	if err := Migrate(ctx, db); err != nil {
		t.Fatalf("first Migrate failed: %v", err)
	}
	if err := Migrate(ctx, db); err != nil {
		t.Fatalf("second Migrate failed: %v", err)
	}

	rows, err := db.QueryContext(ctx, `PRAGMA table_info(guild_log_events);`)
	if err != nil {
		t.Fatalf("PRAGMA table_info failed: %v", err)
	}
	defer rows.Close()

	var foundChannelID bool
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
			t.Fatalf("scan table_info failed: %v", err)
		}
		if name == "channel_id" {
			foundChannelID = true
			if notNull != 1 || !dfltValue.Valid || dfltValue.String != "''" {
				t.Fatalf("unexpected channel_id column spec: notNull=%d dflt=%+v", notNull, dfltValue)
			}
		}
	}
	if !foundChannelID {
		t.Fatal("expected channel_id column on guild_log_events after Migrate")
	}

	repo := NewLogRepo(db)
	s, err := repo.Get(ctx, "g1")
	if err != nil {
		t.Fatalf("Get after migration failed: %v", err)
	}
	ev, ok := s.Events[LogEventMessageEdit]
	if !ok {
		t.Fatal("expected preserved message_edit row")
	}
	if ev.Enabled == nil || !*ev.Enabled {
		t.Fatalf("expected Enabled=true preserved, got %v", ev.Enabled)
	}
	if ev.EmbedOverride == nil || *ev.EmbedOverride {
		t.Fatalf("expected EmbedOverride=false preserved, got %v", ev.EmbedOverride)
	}
	if ev.ChannelID != "" {
		t.Fatalf("expected ChannelID=\"\", got %q", ev.ChannelID)
	}
}

func TestTimedBanRepoCRUDAndListExpired(t *testing.T) {
	db := setupTestDB(t)
	repo := NewTimedBanRepo(db)
	ctx := context.Background()

	// Missing record.
	if _, found, err := repo.Get(ctx, "g1", "u1"); err != nil || found {
		t.Fatalf("expected missing timed ban, got found=%v err=%v", found, err)
	}

	now := time.Date(2026, 12, 13, 20, 0, 0, 0, time.UTC)

	ban1 := TimedBan{
		GuildID:     "g1",
		UserID:      "u1",
		ModeratorID: "mod1",
		Reason:      "first reason",
		ExpiresAt:   now.Add(-5 * time.Minute),
		CreatedAt:   now.Add(-24 * time.Hour),
	}
	ban2 := TimedBan{
		GuildID:     "g2",
		UserID:      "u2",
		ModeratorID: "mod2",
		Reason:      "boundary expiry",
		ExpiresAt:   now,
		CreatedAt:   now.Add(-1 * time.Hour),
	}
	banFuture := TimedBan{
		GuildID:     "g1",
		UserID:      "u3",
		ModeratorID: "mod1",
		Reason:      "still active",
		ExpiresAt:   now.Add(10 * time.Minute),
		CreatedAt:   now,
	}

	for _, b := range []TimedBan{ban2, banFuture, ban1} {
		if err := repo.Upsert(ctx, b); err != nil {
			t.Fatalf("Upsert %+v failed: %v", b, err)
		}
	}

	// Upsert overwrite for (g1, u1).
	ban1Updated := ban1
	ban1Updated.Reason = "updated reason"
	ban1Updated.ModeratorID = "mod9"
	if err := repo.Upsert(ctx, ban1Updated); err != nil {
		t.Fatalf("Upsert overwrite failed: %v", err)
	}

	got, found, err := repo.Get(ctx, "g1", "u1")
	if err != nil || !found {
		t.Fatalf("Get (g1, u1) failed: found=%v err=%v", found, err)
	}
	if got.Reason != "updated reason" || got.ModeratorID != "mod9" || !got.ExpiresAt.Equal(ban1.ExpiresAt) || !got.CreatedAt.Equal(ban1.CreatedAt) {
		t.Fatalf("unexpected Get result: %+v", got)
	}

	// ListExpired at now returns ban1Updated then ban2, excluding banFuture.
	expired, err := repo.ListExpired(ctx, now)
	if err != nil {
		t.Fatalf("ListExpired failed: %v", err)
	}
	if len(expired) != 2 {
		t.Fatalf("expected 2 expired bans, got %d: %+v", len(expired), expired)
	}
	if expired[0].GuildID != "g1" || expired[0].UserID != "u1" || expired[0].Reason != "updated reason" {
		t.Fatalf("unexpected expired[0]: %+v", expired[0])
	}
	if expired[1].GuildID != "g2" || expired[1].UserID != "u2" {
		t.Fatalf("unexpected expired[1]: %+v", expired[1])
	}

	// Delete ban1 and verify idempotent second delete.
	if err := repo.Delete(ctx, "g1", "u1"); err != nil {
		t.Fatalf("Delete failed: %v", err)
	}
	if err := repo.Delete(ctx, "g1", "u1"); err != nil {
		t.Fatalf("second Delete failed: %v", err)
	}
	if _, found, err := repo.Get(ctx, "g1", "u1"); err != nil || found {
		t.Fatalf("expected deleted ban to be absent, found=%v err=%v", found, err)
	}
}
