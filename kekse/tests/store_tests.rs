use chrono::{TimeZone, Utc};
use kekse_bot::store::{
    parse_sqlite_datetime, GuildRepo, GuildSettings, LogCategory, LogEventType, LogRepo,
    RoutingMode, RuleRepo, SqliteDb, StoreError, TimedBan, TimedBanRepo, WarningRepo,
};
use tempfile::TempDir;

fn setup_test_db() -> SqliteDb {
    let db = SqliteDb::open(":memory:").expect("open :memory:");
    db.migrate().expect("migrate");
    db
}

#[test]
fn open_and_migrate_creates_tables() {
    let db = SqliteDb::open(":memory:").expect("open");
    db.migrate().expect("first migrate");
    db.migrate().expect("second migrate");

    let tables = [
        "guild_settings",
        "warnings",
        "rules",
        "guild_log_config",
        "guild_log_categories",
        "guild_log_events",
        "timed_bans",
    ];
    db.with_conn(|conn| {
        for tbl in tables {
            let name: String = conn.query_row(
                "SELECT name FROM sqlite_master WHERE type='table' AND name=?1",
                [tbl],
                |row| row.get(0),
            )?;
            assert_eq!(name, tbl);
        }
        let idx1: String = conn.query_row(
            "SELECT name FROM sqlite_master WHERE type='index' AND name='idx_timed_bans_expires_at'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(idx1, "idx_timed_bans_expires_at");
        let idx2: String = conn.query_row(
            "SELECT name FROM sqlite_master WHERE type='index' AND name='idx_warnings_guild_user_id'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(idx2, "idx_warnings_guild_user_id");
        Ok(())
    })
    .expect("verify tables and indexes");
}

#[test]
fn open_configures_pragmas_and_file_wal() {
    let mem_db = SqliteDb::open(":memory:").expect("open :memory:");
    mem_db
        .with_conn(|conn| {
            let fk: i64 = conn.query_row("PRAGMA foreign_keys", [], |row| row.get(0))?;
            assert_eq!(fk, 1);
            Ok(())
        })
        .expect("check memory pragmas");

    let dir = TempDir::new().expect("tempdir");
    let db_path = dir.path().join("test.db");
    let file_db = SqliteDb::open(db_path.to_str().unwrap()).expect("open file db");
    file_db
        .with_conn(|conn| {
            let fk: i64 = conn.query_row("PRAGMA foreign_keys", [], |row| row.get(0))?;
            assert_eq!(fk, 1);
            let mode: String = conn.query_row("PRAGMA journal_mode", [], |row| row.get(0))?;
            assert_eq!(mode, "wal");
            Ok(())
        })
        .expect("check file pragmas");
}

#[test]
fn migrate_schema_columns_and_defaults() {
    let db = setup_test_db();
    db.with_conn(|conn| {
        conn.execute("INSERT INTO guild_settings (guild_id) VALUES ('g1')", [])?;
        let (modlog, welcome_ch, welcome_msg, autorole): (String, String, String, String) = conn
            .query_row(
                "SELECT modlog_channel_id, welcome_channel_id, welcome_message, autorole_id FROM guild_settings WHERE guild_id = 'g1'",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )?;
        assert_eq!(modlog, "");
        assert_eq!(welcome_ch, "");
        assert_eq!(welcome_msg, "");
        assert_eq!(autorole, "");

        conn.execute(
            "INSERT INTO warnings (guild_id, user_id, moderator_id, reason) VALUES ('g1', 'u1', 'm1', 'spam')",
            [],
        )?;
        let (id, created_at): (i64, String) = conn.query_row(
            "SELECT id, created_at FROM warnings WHERE guild_id = 'g1'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        assert_eq!(id, 1);
        assert!(!created_at.is_empty());
        Ok(())
    })
    .expect("schema defaults");
}

#[tokio::test]
async fn guild_repo_get_and_preserve_fields() {
    let db = setup_test_db();
    let repo = GuildRepo::new(db);

    let got = repo.get("guild-1").await.expect("get unknown");
    assert_eq!(
        got,
        GuildSettings {
            guild_id: "guild-1".to_string(),
            ..Default::default()
        }
    );

    let mut s1 = repo.get("guild-1").await.expect("get before modlog");
    s1.modlog_channel_id = "modlog-ch-1".to_string();
    repo.upsert(s1).await.expect("upsert modlog");

    let mut s2 = repo.get("guild-1").await.expect("get before welcome");
    s2.welcome_channel_id = "welcome-ch-1".to_string();
    s2.welcome_message = "Welcome {user} to {server}!".to_string();
    repo.upsert(s2).await.expect("upsert welcome");

    let got = repo.get("guild-1").await.expect("get after welcome");
    let want = GuildSettings {
        guild_id: "guild-1".to_string(),
        modlog_channel_id: "modlog-ch-1".to_string(),
        welcome_channel_id: "welcome-ch-1".to_string(),
        welcome_message: "Welcome {user} to {server}!".to_string(),
        ..Default::default()
    };
    assert_eq!(got, want);

    let mut s3 = repo.get("guild-1").await.expect("get before autorole");
    s3.autorole_id = "role-1".to_string();
    repo.upsert(s3).await.expect("upsert autorole");

    let mut s4 = repo
        .get("guild-1")
        .await
        .expect("get before autorole clear");
    assert_eq!(s4.autorole_id, "role-1");
    assert_eq!(s4.modlog_channel_id, "modlog-ch-1");
    assert_eq!(s4.welcome_channel_id, "welcome-ch-1");
    s4.autorole_id.clear();
    repo.upsert(s4).await.expect("upsert autorole clear");

    let got = repo.get("guild-1").await.expect("get after autorole clear");
    assert_eq!(got, want);
}

#[tokio::test]
async fn warning_repo_add_and_list() {
    let db = setup_test_db();
    let repo = WarningRepo::new(db);

    let id1 = repo
        .add("guild-1", "user-1", "mod-1", "first warning")
        .await
        .expect("add 1");
    let id2 = repo
        .add("guild-1", "user-1", "mod-2", "second warning")
        .await
        .expect("add 2");
    let id3 = repo
        .add("guild-1", "user-1", "mod-1", "third warning")
        .await
        .expect("add 3");
    repo.add("guild-1", "user-2", "mod-1", "other user")
        .await
        .expect("add other user");
    repo.add("guild-2", "user-1", "mod-1", "other guild")
        .await
        .expect("add other guild");

    assert!(id1 < id2 && id2 < id3);

    let recent = repo
        .list_recent("guild-1", "user-1", 2)
        .await
        .expect("list_recent");
    assert_eq!(recent.len(), 2);
    assert_eq!(recent[0].id, id3);
    assert_eq!(recent[0].reason, "third warning");
    assert_eq!(recent[0].moderator_id, "mod-1");
    assert_eq!(recent[1].id, id2);
    assert_eq!(recent[1].reason, "second warning");
    assert_eq!(recent[1].moderator_id, "mod-2");

    for w in &recent {
        assert_eq!(w.guild_id, "guild-1");
        assert_eq!(w.user_id, "user-1");
        assert!(w.created_at.timestamp() > 0);
    }

    let empty = repo
        .list_recent("guild-1", "unknown-user", 10)
        .await
        .expect("list unknown");
    assert!(empty.is_empty());

    let zero_limit = repo
        .list_recent("guild-1", "user-1", 0)
        .await
        .expect("limit 0");
    assert!(zero_limit.is_empty());
}

#[tokio::test]
async fn rule_repo_lifecycle_and_gaps() {
    let db = setup_test_db();
    let repo = RuleRepo::new(db);

    let r1 = repo.add_auto("guild-1", "No spam").await.expect("add 1");
    assert_eq!(r1.number, 1);
    let r2 = repo
        .add_auto("guild-1", "Be respectful")
        .await
        .expect("add 2");
    assert_eq!(r2.number, 2);

    repo.remove("guild-1", 1).await.expect("remove 1");
    let err = repo.remove("guild-1", 1).await.unwrap_err();
    assert!(matches!(err, StoreError::RuleNotFound));

    let err_get = repo.get("guild-1", 1).await.unwrap_err();
    assert!(matches!(err_get, StoreError::RuleNotFound));

    let r3 = repo.add_auto("guild-1", "No NSFW").await.expect("add 3");
    assert_eq!(r3.number, 3);

    repo.set("guild-1", 1, "No advertising")
        .await
        .expect("set 1");
    repo.set("guild-1", 2, "Be kind").await.expect("set 2");

    let all = repo.list("guild-1").await.expect("list");
    assert_eq!(all.len(), 3);
    assert_eq!(all[0].number, 1);
    assert_eq!(all[0].text, "No advertising");
    assert_eq!(all[1].text, "Be kind");
    assert_eq!(all[2].number, 3);
}

#[tokio::test]
async fn rule_repo_replace_all_replaces_atomically_and_validates() {
    let db = setup_test_db();
    let repo = RuleRepo::new(db);

    repo.set("guild-1", 1, "Old rule 1").await.expect("set 1");
    repo.set("guild-1", 5, "Old rule 5").await.expect("set 5");
    repo.set("guild-2", 1, "Other guild rule")
        .await
        .expect("set other guild");

    let empty_gid_err = repo
        .replace_all("", &["Valid".to_string()])
        .await
        .unwrap_err();
    assert!(matches!(empty_gid_err, StoreError::Validation(_)));

    let empty_slice_err = repo.replace_all("guild-1", &[]).await.unwrap_err();
    assert!(matches!(empty_slice_err, StoreError::Validation(_)));

    let blank_entry_err = repo
        .replace_all("guild-1", &["Valid".to_string(), "   \t\n".to_string()])
        .await
        .unwrap_err();
    assert!(matches!(blank_entry_err, StoreError::Validation(_)));

    let untouched = repo.list("guild-1").await.expect("list untouched");
    assert_eq!(untouched.len(), 2);
    assert_eq!(untouched[0].number, 1);
    assert_eq!(untouched[0].text, "Old rule 1");
    assert_eq!(untouched[1].number, 5);
    assert_eq!(untouched[1].text, "Old rule 5");

    let replaced = repo
        .replace_all(
            "guild-1",
            &[
                "  First rule  ".to_string(),
                "Second rule\n".to_string(),
                "\tThird rule".to_string(),
            ],
        )
        .await
        .expect("replace_all");

    assert_eq!(replaced.len(), 3);
    assert_eq!(replaced[0].guild_id, "guild-1");
    assert_eq!(replaced[0].number, 1);
    assert_eq!(replaced[0].text, "First rule");
    assert_eq!(replaced[1].number, 2);
    assert_eq!(replaced[1].text, "Second rule");
    assert_eq!(replaced[2].number, 3);
    assert_eq!(replaced[2].text, "Third rule");

    let listed = repo.list("guild-1").await.expect("list replaced");
    assert_eq!(listed, replaced);

    let other_guild = repo.list("guild-2").await.expect("list guild-2");
    assert_eq!(other_guild.len(), 1);
    assert_eq!(other_guild[0].text, "Other guild rule");
}

#[test]
fn log_types_registry_and_defaults() {
    let cats = LogCategory::all();
    assert_eq!(cats.len(), 12);
    assert!(cats.len() <= 25);

    let mut expected_order = Vec::new();
    for &cat in cats {
        let label = cat.label();
        assert!(!label.is_empty() && label.len() <= 100);
        assert_eq!(cat.default_enabled(), cat == LogCategory::Moderation);

        let evs = cat.events();
        assert!(!evs.is_empty() && evs.len() <= 25);
        for &ev in evs {
            expected_order.push(ev);
            assert_eq!(ev.category(), cat);
            let ev_label = ev.label();
            assert!(!ev_label.is_empty() && ev_label.len() <= 100);
            assert_eq!(LogEventType::from_str_opt(ev.as_str()), Some(ev));
        }
        assert_eq!(LogCategory::from_str_opt(cat.as_str()), Some(cat));
    }

    assert_eq!(expected_order.len(), 77);
    let all = LogEventType::all();
    assert_eq!(all.len(), 77);
    assert_eq!(all, expected_order.as_slice());

    for mode in [
        RoutingMode::Single,
        RoutingMode::PerCategory,
        RoutingMode::PerEvent,
    ] {
        assert_eq!(RoutingMode::from_str_opt(mode.as_str()), Some(mode));
    }
    assert_eq!(RoutingMode::from_str_opt("invalid"), None);
    assert_eq!(LogCategory::from_str_opt("nonexistent"), None);
    assert_eq!(LogEventType::from_str_opt("nonexistent"), None);
}

#[tokio::test]
async fn log_repo_defaults_and_enable_precedence() {
    let db = setup_test_db();
    let repo = LogRepo::new(db);

    let def = repo.get("guild-1").await.expect("get default");
    assert_eq!(def.guild_id, "guild-1");
    assert_eq!(def.routing_mode, RoutingMode::Single);
    assert!(def.global_embed);
    assert_eq!(def.single_channel_id, "");

    for &cat in LogCategory::all() {
        let want = cat == LogCategory::Moderation;
        for &ev in cat.events() {
            assert_eq!(def.is_event_enabled(ev), want);
            assert!(def.use_embed(ev));
        }
    }

    repo.set_category_enabled("guild-1", LogCategory::Messages, true)
        .await
        .expect("enable messages");
    repo.set_event_enabled("guild-1", LogEventType::MessageEdit, false)
        .await
        .expect("disable message_edit");
    repo.set_event_embed("guild-1", LogEventType::MessageEdit, Some(false))
        .await
        .expect("set message_edit embed false");
    repo.set_event_enabled("guild-1", LogEventType::MemberJoin, true)
        .await
        .expect("enable member_join");

    let s = repo.get("guild-1").await.expect("get");
    assert!(!s.is_event_enabled(LogEventType::MessageEdit));
    assert!(s.is_event_enabled(LogEventType::MessageDelete));
    assert!(s.is_event_enabled(LogEventType::MessageBulkDelete));
    assert!(s.is_event_enabled(LogEventType::MemberJoin));
    assert!(!s.is_event_enabled(LogEventType::MemberLeave));

    repo.set_category_enabled("guild-1", LogCategory::Messages, true)
        .await
        .expect("re-enable messages");
    let s = repo.get("guild-1").await.expect("get after re-enable");
    assert!(s.is_event_enabled(LogEventType::MessageEdit));
    assert_eq!(
        s.events
            .get(&LogEventType::MessageEdit)
            .and_then(|e| e.enabled),
        None
    );
    assert!(!s.use_embed(LogEventType::MessageEdit));
    assert!(s.is_event_enabled(LogEventType::MemberJoin));

    repo.set_category_enabled("guild-1", LogCategory::Moderation, false)
        .await
        .expect("disable moderation");
    let s = repo.get("guild-1").await.expect("get after disable mod");
    assert!(!s.is_event_enabled(LogEventType::ModBan));
}

#[tokio::test]
async fn log_repo_embed_override_precedence() {
    let db = setup_test_db();
    let repo = LogRepo::new(db);

    repo.set_global_embed("guild-1", false)
        .await
        .expect("set global embed");
    repo.set_category_embed("guild-1", LogCategory::Voice, Some(true))
        .await
        .expect("set category embed");
    repo.set_event_embed("guild-1", LogEventType::VoiceJoin, Some(false))
        .await
        .expect("set event embed");

    let s = repo.get("guild-1").await.expect("get");
    assert!(!s.use_embed(LogEventType::VoiceJoin));
    assert!(s.use_embed(LogEventType::VoiceLeave));
    assert!(!s.use_embed(LogEventType::ModBan));

    repo.set_event_embed("guild-1", LogEventType::VoiceJoin, None)
        .await
        .expect("clear event embed");
    let s = repo.get("guild-1").await.expect("get after clear event");
    assert!(s.use_embed(LogEventType::VoiceJoin));

    repo.set_category_embed("guild-1", LogCategory::Voice, None)
        .await
        .expect("clear category embed");
    let s = repo.get("guild-1").await.expect("get after clear cat");
    assert!(!s.use_embed(LogEventType::VoiceJoin));
}

#[tokio::test]
async fn log_repo_channel_routing_resolution() {
    let db = setup_test_db();
    let repo = LogRepo::new(db);

    let s = repo.get("guild-1").await.expect("get");
    assert_eq!(
        s.resolve_channel(LogCategory::Moderation, "legacy-modlog"),
        "legacy-modlog"
    );
    assert_eq!(
        s.resolve_channel(LogCategory::Messages, "legacy-modlog"),
        ""
    );

    repo.set_single_channel("guild-1", "single-ch")
        .await
        .expect("set single");
    let s = repo.get("guild-1").await.expect("get single");
    for &cat in LogCategory::all() {
        assert_eq!(s.resolve_channel(cat, "legacy-modlog"), "single-ch");
    }

    repo.set_routing_mode("guild-1", RoutingMode::PerCategory)
        .await
        .expect("set per_category");
    repo.set_category_channel("guild-1", LogCategory::Messages, "msg-ch")
        .await
        .expect("set msg ch");
    repo.set_category_channel("guild-1", LogCategory::Voice, "voice-ch")
        .await
        .expect("set voice ch");

    let s = repo.get("guild-1").await.expect("get per_category");
    assert_eq!(
        s.resolve_channel(LogCategory::Messages, "legacy-modlog"),
        "msg-ch"
    );
    assert_eq!(
        s.resolve_channel(LogCategory::Voice, "legacy-modlog"),
        "voice-ch"
    );
    assert_eq!(
        s.resolve_channel(LogCategory::Moderation, "legacy-modlog"),
        "legacy-modlog"
    );
    assert_eq!(s.resolve_channel(LogCategory::Typing, "legacy-modlog"), "");

    repo.set_single_channel("guild-1", "")
        .await
        .expect("clear single");
    assert!(repo
        .set_category_enabled("", LogCategory::Messages, true)
        .await
        .is_err());
    assert!(repo.set_single_channel("", "ch").await.is_err());
}

#[tokio::test]
async fn log_repo_per_event_routing_and_precedence() {
    let db = setup_test_db();
    let repo = LogRepo::new(db);

    repo.set_routing_mode("g1", RoutingMode::PerEvent)
        .await
        .expect("set per_event");
    repo.set_single_channel("g1", "single-ch")
        .await
        .expect("set single");
    repo.set_category_channel("g1", LogCategory::Voice, "vc-cat-ch")
        .await
        .expect("set cat ch");
    repo.set_event_embed("g1", LogEventType::VoiceJoin, Some(false))
        .await
        .expect("set ev embed");
    repo.set_event_enabled("g1", LogEventType::VoiceJoin, true)
        .await
        .expect("set ev enabled");
    repo.set_event_channel("g1", LogEventType::VoiceJoin, "vj-ev-ch")
        .await
        .expect("set ev ch");

    let s = repo.get("g1").await.expect("get");
    assert_eq!(s.routing_mode, RoutingMode::PerEvent);
    assert_eq!(
        s.resolve_channel_for_event(LogEventType::VoiceJoin, "legacy"),
        "vj-ev-ch"
    );
    assert_eq!(
        s.resolve_channel_for_event(LogEventType::VoiceLeave, "legacy"),
        "vc-cat-ch"
    );
    assert_eq!(
        s.resolve_channel_for_event(LogEventType::ModBan, "legacy"),
        "legacy"
    );
    assert_eq!(
        s.resolve_channel_for_event(LogEventType::MessageReactionAdd, "legacy"),
        ""
    );
    assert_eq!(s.resolve_channel(LogCategory::Voice, "legacy"), "vc-cat-ch");
    assert_eq!(
        s.resolve_channel(LogCategory::Moderation, "legacy"),
        "legacy"
    );
    assert!(s.is_event_enabled(LogEventType::VoiceJoin));
    assert!(!s.use_embed(LogEventType::VoiceJoin));

    repo.set_event_channel("g1", LogEventType::VoiceJoin, "")
        .await
        .expect("clear ev ch");
    let s = repo.get("g1").await.expect("get after clear");
    assert_eq!(
        s.resolve_channel_for_event(LogEventType::VoiceJoin, "legacy"),
        "vc-cat-ch"
    );
    assert!(s.is_event_enabled(LogEventType::VoiceJoin));
    assert!(!s.use_embed(LogEventType::VoiceJoin));

    repo.set_event_channel("g1", LogEventType::VoiceJoin, "vj-ev-ch")
        .await
        .expect("re-set ev ch");
    repo.set_routing_mode("g1", RoutingMode::PerCategory)
        .await
        .expect("set per_category");
    let s = repo.get("g1").await.expect("get per_category");
    assert_eq!(
        s.resolve_channel_for_event(LogEventType::VoiceJoin, "legacy"),
        "vc-cat-ch"
    );

    repo.set_routing_mode("g1", RoutingMode::Single)
        .await
        .expect("set single");
    let s = repo.get("g1").await.expect("get single");
    assert_eq!(
        s.resolve_channel_for_event(LogEventType::VoiceJoin, "legacy"),
        "single-ch"
    );

    assert!(repo
        .set_event_channel("", LogEventType::VoiceJoin, "ch")
        .await
        .is_err());
}

#[tokio::test]
async fn migrate_legacy_guild_log_events_adds_channel_id_column() {
    let db = SqliteDb::open(":memory:").expect("open");
    db.with_conn(|conn| {
        conn.execute_batch(
            r#"
            CREATE TABLE guild_log_events (
                guild_id TEXT NOT NULL,
                event_type TEXT NOT NULL,
                enabled INTEGER,
                embed_override INTEGER,
                PRIMARY KEY (guild_id, event_type)
            );
            INSERT INTO guild_log_events (guild_id, event_type, enabled, embed_override)
            VALUES ('g1', 'message_edit', 1, 0);
            "#,
        )?;
        Ok(())
    })
    .expect("seed legacy schema");

    db.migrate().expect("first migrate");
    db.migrate().expect("second migrate");

    db.with_conn(|conn| {
        let mut stmt = conn.prepare("PRAGMA table_info(guild_log_events);")?;
        let mut found = false;
        let rows = stmt.query_map([], |row| {
            let name: String = row.get(1)?;
            let not_null: i64 = row.get(3)?;
            let dflt: Option<String> = row.get(4)?;
            Ok((name, not_null, dflt))
        })?;
        for r in rows {
            let (name, not_null, dflt) = r?;
            if name == "channel_id" {
                found = true;
                assert_eq!(not_null, 1);
                assert_eq!(dflt.as_deref(), Some("''"));
            }
        }
        assert!(found, "expected channel_id column after migrate");
        Ok(())
    })
    .expect("verify pragma table_info");

    let repo = LogRepo::new(db);
    let s = repo.get("g1").await.expect("get after migration");
    let ev = s
        .events
        .get(&LogEventType::MessageEdit)
        .expect("preserved row");
    assert_eq!(ev.enabled, Some(true));
    assert_eq!(ev.embed_override, Some(false));
    assert_eq!(ev.channel_id, "");
}

#[tokio::test]
async fn timed_ban_repo_crud_and_list_expired() {
    let db = setup_test_db();
    let repo = TimedBanRepo::new(db);

    assert!(repo.get("g1", "u1").await.expect("get missing").is_none());

    let now = Utc.with_ymd_and_hms(2026, 12, 13, 20, 0, 0).unwrap();
    let ban1 = TimedBan {
        guild_id: "g1".to_string(),
        user_id: "u1".to_string(),
        moderator_id: "mod1".to_string(),
        reason: "first reason".to_string(),
        expires_at: Some(now - chrono::Duration::minutes(5)),
        created_at: Some(now - chrono::Duration::hours(24)),
    };
    let ban2 = TimedBan {
        guild_id: "g2".to_string(),
        user_id: "u2".to_string(),
        moderator_id: "mod2".to_string(),
        reason: "boundary expiry".to_string(),
        expires_at: Some(now),
        created_at: Some(now - chrono::Duration::hours(1)),
    };
    let ban_future = TimedBan {
        guild_id: "g1".to_string(),
        user_id: "u3".to_string(),
        moderator_id: "mod1".to_string(),
        reason: "still active".to_string(),
        expires_at: Some(now + chrono::Duration::minutes(10)),
        created_at: Some(now),
    };

    for b in [ban2.clone(), ban_future.clone(), ban1.clone()] {
        repo.upsert(b).await.expect("upsert");
    }

    let mut ban1_updated = ban1.clone();
    ban1_updated.reason = "updated reason".to_string();
    ban1_updated.moderator_id = "mod9".to_string();
    repo.upsert(ban1_updated).await.expect("upsert overwrite");

    let got = repo
        .get("g1", "u1")
        .await
        .expect("get")
        .expect("expected ban");
    assert_eq!(got.reason, "updated reason");
    assert_eq!(got.moderator_id, "mod9");
    assert_eq!(got.expires_at, ban1.expires_at);
    assert_eq!(got.created_at, ban1.created_at);

    let expired = repo.list_expired(now).await.expect("list_expired");
    assert_eq!(expired.len(), 2);
    assert_eq!(expired[0].guild_id, "g1");
    assert_eq!(expired[0].user_id, "u1");
    assert_eq!(expired[0].reason, "updated reason");
    assert_eq!(expired[1].guild_id, "g2");
    assert_eq!(expired[1].user_id, "u2");

    repo.delete("g1", "u1").await.expect("delete 1");
    repo.delete("g1", "u1").await.expect("delete 2");
    assert!(repo
        .get("g1", "u1")
        .await
        .expect("get after delete")
        .is_none());
}

#[tokio::test]
async fn sqlite_current_timestamp_interop() {
    let db = setup_test_db();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO warnings (guild_id, user_id, moderator_id, reason, created_at) VALUES ('g1', 'u1', 'm1', 'legacy', '2026-12-13 18:45:12')",
            [],
        )?;
        conn.execute(
            "INSERT INTO rules (guild_id, rule_number, text, created_at) VALUES ('g1', 1, 'Legacy rule', '2026-12-13 18:45:12.123')",
            [],
        )?;
        Ok(())
    })
    .expect("seed legacy timestamps");

    let parsed_plain = parse_sqlite_datetime("2026-12-13 18:45:12").expect("plain sqlite dt");
    assert_eq!(
        parsed_plain,
        Utc.with_ymd_and_hms(2026, 12, 13, 18, 45, 12).unwrap()
    );
    assert!(parse_sqlite_datetime("2026-12-13T18:45:12Z").is_ok());

    let w_repo = WarningRepo::new(db.clone());
    let warnings = w_repo.list_recent("g1", "u1", 5).await.expect("warnings");
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].created_at, parsed_plain);

    let r_repo = RuleRepo::new(db);
    let rule = r_repo.get("g1", 1).await.expect("rule");
    assert_eq!(rule.text, "Legacy rule");
    assert_eq!(rule.created_at.timestamp(), parsed_plain.timestamp());
}
