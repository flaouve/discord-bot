mod common;

use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration as StdDuration;

use async_trait::async_trait;
use chrono::{Duration as ChronoDuration, TimeZone, Utc};
use common::{open_memory_db, FakeClient};
use kekse_bot::bot::{DiscordClient, DiscordError, ModAuditEntry, ModAuditLogger};
use kekse_bot::config::{load as load_config, parse_go_duration, ConfigError};
use kekse_bot::logging::formatter::{
    MAX_EMBED_DESCRIPTION_CHARS, MAX_EMBED_FIELDS, MAX_EMBED_FIELD_NAME_CHARS,
    MAX_EMBED_FIELD_VALUE_CHARS, MAX_EMBED_FOOTER_CHARS, MAX_EMBED_TITLE_CHARS,
    MAX_EMBED_TOTAL_CHARS, MAX_PLAIN_TEXT_CHARS,
};
use kekse_bot::logging::{
    embed_total_chars, format_bulk_delete_snippets, render_embed, render_plain_text, truncate_text,
    CachedMessage, GuildCreateEvent, LogEntry, LogField, LogGuild, LogMember, LogMessage, LogUser,
    LoggingService, MessageCreateEvent, StateCache, MAX_CACHED_MESSAGES_PER_GUILD,
};
use kekse_bot::moderation::{format_duration, parse_duration, ModerationService};
use kekse_bot::store::{
    GuildRepo, GuildSettings, LogCategory, LogEventType, LogRepo, RoutingMode, RuleRepo, SqliteDb,
    TimedBan, TimedBanRepo, WarningRepo,
};
use tempfile::TempDir;
use tokio_util::sync::CancellationToken;

static ENV_LOCK: Mutex<()> = Mutex::new(());

const TRACKED_VARS: &[&str] = &[
    "DISCORD_TOKEN",
    "BOT_NAME",
    "DB_PATH",
    "ENV_FILE",
    "LOG_LEVEL",
    "BAN_EXPIRY_INTERVAL",
    "SESSION_MAX_MESSAGES",
];

struct EnvSandbox {
    _guard: MutexGuard<'static, ()>,
    orig_dir: PathBuf,
    saved_vars: Vec<(&'static str, Option<String>)>,
    temp_dir: TempDir,
}

impl EnvSandbox {
    fn new() -> Self {
        let guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let orig_dir = std::env::current_dir().expect("get current_dir");
        let temp_dir = TempDir::new().expect("create tempdir");

        let mut saved_vars = Vec::with_capacity(TRACKED_VARS.len());
        for &key in TRACKED_VARS {
            saved_vars.push((key, std::env::var(key).ok()));
            std::env::remove_var(key);
        }

        std::env::set_current_dir(temp_dir.path()).expect("chdir to tempdir");

        Self {
            _guard: guard,
            orig_dir,
            saved_vars,
            temp_dir,
        }
    }

    fn dir(&self) -> &std::path::Path {
        self.temp_dir.path()
    }
}

impl Drop for EnvSandbox {
    fn drop(&mut self) {
        let _ = std::env::set_current_dir(&self.orig_dir);
        for (key, orig) in &self.saved_vars {
            match orig {
                Some(val) => std::env::set_var(key, val),
                None => std::env::remove_var(key),
            }
        }
    }
}

// ============================================================================
// Probe Target 1: Config & .env edge cases
// ============================================================================

#[test]
fn probe_config_dotenv_quoted_hash_equals_export_and_precedence() {
    let sb = EnvSandbox::new();
    let env_content = "\
        \n\
        # Leading comment\n\
           # Indented comment\n\
        INVALID_LINE_WITHOUT_EQUALS\n\
        =empty_key_ignored\n\
        export DISCORD_TOKEN=\"tok#hash=eq\"\n\
        export   BOT_NAME='Bot #1 = Test'\n\
        DB_PATH=\"./data/kekse=1#2.db\"\n\
        LOG_LEVEL=warn\n\
        BAN_EXPIRY_INTERVAL=1500ms\n\
    ";
    fs::write(sb.dir().join(".env"), env_content).expect("write .env");

    // Pre-existing env var (even empty? Wait: if set, .env must not overwrite).
    std::env::set_var("LOG_LEVEL", "error");

    let cfg = load_config().expect("load config from complex .env");
    assert_eq!(cfg.token, "tok#hash=eq");
    assert_eq!(cfg.bot_name, "Bot #1 = Test");
    assert_eq!(cfg.db_path, "./data/kekse=1#2.db");
    assert_eq!(cfg.log_level, kekse_bot::config::LogLevel::Error);
    assert_eq!(cfg.ban_expiry_interval, StdDuration::from_millis(1500));

    // Mismatched quotes should NOT be stripped (matching Go).
    std::env::remove_var("BOT_NAME");
    fs::write(sb.dir().join(".env"), "BOT_NAME=\"mismatched'\n").expect("rewrite .env");
    let cfg2 = load_config().expect("mismatched quote");
    assert_eq!(cfg2.bot_name, "\"mismatched'");

    // CRLF line endings in .env
    std::env::remove_var("DISCORD_TOKEN");
    std::env::remove_var("BOT_NAME");
    fs::write(
        sb.dir().join(".env"),
        "DISCORD_TOKEN=\"crlf-tok\"\r\nBOT_NAME='CRLF Bot'\r\n",
    )
    .expect("write crlf .env");
    let cfg3 = load_config().expect("crlf .env");
    assert_eq!(cfg3.token, "crlf-tok");
    assert_eq!(cfg3.bot_name, "CRLF Bot");
}

#[test]
fn probe_config_missing_env_file_vs_io_error() {
    let sb = EnvSandbox::new();

    // Missing ENV_FILE is silently ignored if DISCORD_TOKEN is in process env.
    std::env::set_var("DISCORD_TOKEN", "proc-tok");
    std::env::set_var(
        "ENV_FILE",
        sb.dir().join("does_not_exist.env").to_str().unwrap(),
    );
    let cfg = load_config().expect("missing env file should be ignored");
    assert_eq!(cfg.token, "proc-tok");

    // Passing a directory as ENV_FILE triggers an OS read error (EISDIR), not NotFound.
    let dir_path = sb.dir().join("env_dir");
    fs::create_dir(&dir_path).expect("mkdir");
    std::env::set_var("ENV_FILE", dir_path.to_str().unwrap());
    let err = load_config().expect_err("directory as ENV_FILE must fail with I/O error");
    assert!(
        matches!(err, ConfigError::Io { .. }),
        "expected ConfigError::Io, got {err:?}"
    );
}

#[test]
fn probe_config_ban_expiry_interval_go_differential() {
    let valid_cases = [
        ("1500ms", StdDuration::from_millis(1500)),
        (".5s", StdDuration::from_millis(500)),
        ("1.s", StdDuration::from_secs(1)),
        ("+5s", StdDuration::from_secs(5)),
        ("1µs", StdDuration::from_micros(1)),
        ("1μs", StdDuration::from_micros(1)),
        ("1us", StdDuration::from_micros(1)),
        ("1h2m3s4ms5us6ns", StdDuration::new(3723, 4_005_006)),
        (
            "9223372036854775807ns",
            StdDuration::from_nanos(i64::MAX as u64),
        ),
        (
            "2562047h47m16.854775807s",
            StdDuration::from_nanos(i64::MAX as u64),
        ),
    ];
    for (raw, expected) in valid_cases {
        assert_eq!(
            parse_go_duration(raw),
            Some(expected),
            "expected valid Go duration for {raw:?}"
        );
    }

    let invalid_cases = [
        "",
        "   ",
        "0",
        "0s",
        "+0s",
        "-5s",
        "-1ms",
        "1w",
        "1d",
        ".s",
        "1s-2s",
        "1h 30m",
        "1e2s",
        "0.0000000001s",
        "9223372036854775808ns",
        "2562047h47m16.854775808s",
        "9999999999999999999999999ns",
    ];
    for raw in invalid_cases {
        assert_eq!(
            parse_go_duration(raw),
            None,
            "expected None for invalid/overflow/non-positive Go duration {raw:?}"
        );
    }

    // Differential edge probe: Go time.ParseDuration("0.0000000005h") == 1800ns (> 0).
    // Verify whether Rust's 9-digit fractional truncation diverges here.
    let sub_ns_hour = parse_go_duration("0.0000000005h");
    if sub_ns_hour != Some(StdDuration::from_nanos(1800)) {
        eprintln!(
            "CHALLENGER NOTE (non-blocking precision diff): parse_go_duration(\"0.0000000005h\") = {:?} (Go returns 1800ns)",
            sub_ns_hour
        );
    }
}

// ============================================================================
// Probe Target 2: SQLite & kekse.db parity + concurrent async stress
// ============================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn probe_kekse_db_copy_migration_and_rw_parity() {
    let db_src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("kekse.db");
    if !db_src.exists() {
        return;
    }

    let tmp = TempDir::new().expect("tempdir");
    let db_dst = tmp.path().join("kekse.db");
    fs::copy(&db_src, &db_dst).expect("copy kekse.db");
    for ext in ["-wal", "-shm"] {
        let s = PathBuf::from(format!("{}{}", db_src.display(), ext));
        if s.exists() {
            let d = PathBuf::from(format!("{}{}", db_dst.display(), ext));
            fs::copy(&s, &d).expect("copy wal/shm");
        }
    }

    let db = SqliteDb::open(db_dst.to_str().unwrap()).expect("open copied kekse.db");
    db.migrate().expect("migrate #1");
    db.migrate().expect("migrate #2 (idempotent)");

    let guild_repo = GuildRepo::new(db.clone());
    let rule_repo = RuleRepo::new(db.clone());
    let log_repo = LogRepo::new(db.clone());
    let warn_repo = WarningRepo::new(db.clone());
    let ban_repo = TimedBanRepo::new(db.clone());

    let gs = guild_repo
        .get("1581743497797570772")
        .await
        .expect("read existing guild_settings");
    assert_eq!(gs.modlog_channel_id, "1581743498640629865");

    let rules = rule_repo
        .list("1581743497797570772")
        .await
        .expect("read existing rules with CURRENT_TIMESTAMP");
    assert_eq!(rules.len(), 3);
    assert_eq!(rules[0].number, 1);
    assert_eq!(rules[0].text, "naber");

    let ls = log_repo
        .get("1581743497797570772")
        .await
        .expect("read existing log settings");
    assert_eq!(ls.routing_mode, RoutingMode::Single);
    assert_eq!(ls.single_channel_id, "1581743498640629865");
    assert!(ls.global_embed);
    assert!(ls.is_event_enabled(LogEventType::TypingStart));
    assert!(ls.is_event_enabled(LogEventType::MessageCreate));

    // Read/write across all repos on migrated copy
    let new_rule = rule_repo
        .add_auto("1581743497797570772", "challenger rule")
        .await
        .expect("add rule");
    assert_eq!(new_rule.number, 4);

    let warn_id = warn_repo
        .add("1581743497797570772", "u-ch", "m-ch", "test warn")
        .await
        .expect("add warning");
    let warnings = warn_repo
        .list_recent("1581743497797570772", "u-ch", 5)
        .await
        .expect("list warnings");
    assert_eq!(warnings.len(), 1);
    assert_eq!(warnings[0].id, warn_id);

    let now = Utc::now();
    ban_repo
        .upsert(TimedBan {
            guild_id: "1581743497797570772".to_string(),
            user_id: "u-ban".to_string(),
            moderator_id: "m-ch".to_string(),
            reason: "timed".to_string(),
            expires_at: Some(now - ChronoDuration::seconds(1)),
            created_at: Some(now - ChronoDuration::seconds(10)),
        })
        .await
        .expect("upsert timed ban");
    let expired = ban_repo.list_expired(now).await.expect("list expired");
    assert_eq!(expired.len(), 1);
    ban_repo
        .delete("1581743497797570772", "u-ban")
        .await
        .expect("delete timed ban");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn probe_sqlite_concurrent_async_reads_writes_no_deadlock_and_cache_coherence() {
    let tmp = TempDir::new().expect("tempdir");
    let db_path = tmp.path().join("concurrent.db");
    let db = SqliteDb::open(db_path.to_str().unwrap()).expect("open file db");
    db.migrate().expect("migrate");

    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let logs = Arc::new(LogRepo::new(db.clone()));
    let rules = Arc::new(RuleRepo::new(db.clone()));
    let bans = Arc::new(TimedBanRepo::new(db.clone()));
    let warnings = Arc::new(WarningRepo::new(db.clone()));

    let mut handles = Vec::new();
    for worker in 0..16usize {
        let guilds = Arc::clone(&guilds);
        let logs = Arc::clone(&logs);
        let rules = Arc::clone(&rules);
        let bans = Arc::clone(&bans);
        let warnings = Arc::clone(&warnings);
        handles.push(tokio::spawn(async move {
            let gid = format!("g-{}", worker % 4);
            for iter in 0..30usize {
                let mut gs = guilds.get(&gid).await.expect("guild get");
                gs.modlog_channel_id = format!("ch-{worker}-{iter}");
                guilds.upsert(gs).await.expect("guild upsert");

                let _ = logs.get(&gid).await.expect("log get");
                logs.set_category_enabled(&gid, LogCategory::Messages, iter % 2 == 0)
                    .await
                    .expect("set_category_enabled");
                logs.set_event_enabled(&gid, LogEventType::MessageEdit, iter % 3 == 0)
                    .await
                    .expect("set_event_enabled");
                logs.set_routing_mode(
                    &gid,
                    if iter % 2 == 0 {
                        RoutingMode::PerCategory
                    } else {
                        RoutingMode::PerEvent
                    },
                )
                .await
                .expect("set_routing_mode");

                let r = rules
                    .add_auto(&gid, &format!("rule-{worker}-{iter}"))
                    .await
                    .expect("rule add_auto");
                let got_r = rules.get(&gid, r.number).await.expect("rule get");
                assert_eq!(got_r.number, r.number);

                let uid = format!("u-{worker}");
                let _ = warnings
                    .add(&gid, &uid, "mod-1", &format!("warn-{iter}"))
                    .await
                    .expect("warn add");
                let _ = warnings
                    .list_recent(&gid, &uid, 5)
                    .await
                    .expect("warn list");

                let now = Utc::now();
                bans.upsert(TimedBan {
                    guild_id: gid.clone(),
                    user_id: uid.clone(),
                    moderator_id: "mod-1".to_string(),
                    reason: format!("ban-{iter}"),
                    expires_at: Some(now + ChronoDuration::seconds(60)),
                    created_at: Some(now),
                })
                .await
                .expect("ban upsert");
                let _ = bans.get(&gid, &uid).await.expect("ban get");
                let _ = bans.list_expired(now).await.expect("ban list_expired");
                if iter % 5 == 0 {
                    bans.delete(&gid, &uid).await.expect("ban delete");
                }
            }
        }));
    }

    tokio::time::timeout(StdDuration::from_secs(15), async {
        for h in handles {
            h.await.expect("worker panicked");
        }
    })
    .await
    .expect("concurrent repo stress timed out (potential deadlock)");

    // Verify cache coherence after writes settle: cached GuildRepo/LogRepo must match DB.
    for g in 0..4 {
        let gid = format!("g-{g}");
        let cached_g = guilds.get(&gid).await.expect("guild get");
        let fresh_guilds = GuildRepo::new(db.clone());
        let db_g = fresh_guilds.get(&gid).await.expect("fresh guild get");
        assert_eq!(
            cached_g, db_g,
            "GuildRepo cache diverged from SQLite for {gid}"
        );

        let cached_l = logs.get(&gid).await.expect("log get");
        let fresh_logs = LogRepo::new(db.clone());
        let db_l = fresh_logs.get(&gid).await.expect("fresh log get");
        assert_eq!(
            cached_l, db_l,
            "LogRepo cache diverged from SQLite for {gid}"
        );
    }
}

// ============================================================================
// Probe Target 3: parse_duration / format_duration differential
// ============================================================================

#[test]
fn probe_duration_boundaries_overflow_and_invalid_inputs() {
    // 28d == 672h == 4w
    let d_28d = parse_duration("28d").expect("28d");
    let d_672h = parse_duration("672h").expect("672h");
    let d_4w = parse_duration("4w").expect("4w");
    assert_eq!(d_28d, d_672h);
    assert_eq!(d_672h, d_4w);
    assert_eq!(d_4w, ChronoDuration::days(28));
    assert_eq!(format_duration(d_28d), "4w");
    assert_eq!(format_duration(d_672h), "4w");
    assert_eq!(format_duration(d_4w), "4w");

    // 4w1s parses cleanly and formats as 4w1s
    let d_4w1s = parse_duration("4w1s").expect("4w1s");
    assert_eq!(
        d_4w1s,
        ChronoDuration::days(28) + ChronoDuration::seconds(1)
    );
    assert_eq!(format_duration(d_4w1s), "4w1s");

    // Mixed case & whitespace trimming
    assert_eq!(
        format_duration(parse_duration("  1W2D3H4M5S \t").expect("mixed case")),
        "1w2d3h4m5s"
    );

    // Near i64::MAX nanoseconds (9_223_372_036_854_775_807 ns = 15250w1d23h47m16.854775807s)
    assert_eq!(
        parse_duration("9223372036s").expect("max whole seconds in i64 ns"),
        ChronoDuration::seconds(9_223_372_036)
    );
    assert!(parse_duration("9223372037s").is_err());
    assert!(parse_duration("15250w").is_ok());
    assert!(parse_duration("15251w").is_err());
    assert!(parse_duration("15250w1d23h47m16s").is_ok());
    assert!(parse_duration("15250w1d23h47m17s").is_err());
    assert!(parse_duration("99999999999999999999999s").is_err());

    // Format max i64 nanoseconds without panicking
    let max_ns_dur = ChronoDuration::nanoseconds(i64::MAX);
    let formatted_max = format_duration(max_ns_dur);
    assert!(formatted_max.starts_with("15250w"));
    assert!(formatted_max.ends_with("854775807ns"));

    // Zero, negative, whitespace, non-ASCII, unsupported units
    for bad in [
        "",
        "   ",
        "0s",
        "0w0d0h0m0s",
        "-5m",
        "+5m",
        "1w 2d",
        "1.5h",
        "5ms",
        "10us",
        "10µs",
        "10ns",
        "10ğ",
        "🔥",
        "1🔥",
        "4d5",
        "w",
    ] {
        assert!(parse_duration(bad).is_err(), "expected Err for {bad:?}");
    }

    assert_eq!(format_duration(ChronoDuration::zero()), "0s");
    assert_eq!(format_duration(ChronoDuration::nanoseconds(500)), "500ns");
}

// ============================================================================
// Probe Target 4: Timed ban concurrency & failure recovery
// ============================================================================

#[derive(Default)]
struct TrackingAudit {
    entries: Mutex<Vec<ModAuditEntry>>,
    marked: Mutex<Vec<String>>,
    cleared: Mutex<Vec<String>>,
}

#[async_trait]
impl ModAuditLogger for TrackingAudit {
    async fn log_moderation(&self, _client: Arc<dyn DiscordClient>, entry: ModAuditEntry) {
        self.entries.lock().unwrap().push(entry);
    }

    fn mark_mod_action(&self, guild_id: &str, user_id: &str, action: &str) {
        self.marked
            .lock()
            .unwrap()
            .push(format!("{guild_id}:{user_id}:{action}"));
    }

    fn clear_mod_action(&self, guild_id: &str, user_id: &str, action: &str) {
        self.cleared
            .lock()
            .unwrap()
            .push(format!("{guild_id}:{user_id}:{action}"));
    }
}

#[tokio::test]
async fn probe_timed_ban_db_upsert_failure_rollback_and_double_failure() {
    let db = open_memory_db();
    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let warnings = Arc::new(WarningRepo::new(db.clone()));
    let rules = Arc::new(RuleRepo::new(db.clone()));
    let timed_bans = Arc::new(TimedBanRepo::new(db.clone()));
    let audit = Arc::new(TrackingAudit::default());

    rules.set("g1", 1, "No spam").await.expect("seed rule");

    // Force timed_bans INSERT to fail with SQLite trigger abort
    db.with_conn(|conn| {
        conn.execute_batch(
            "CREATE TRIGGER fail_timed_ban_insert BEFORE INSERT ON timed_bans
             BEGIN SELECT RAISE(ABORT, 'simulated disk error'); END;",
        )?;
        Ok(())
    })
    .expect("create abort trigger");

    let svc = ModerationService::with_deps(
        Some(guilds),
        Some(warnings),
        Some(rules),
        Some(timed_bans),
        Some(audit.clone()),
    );

    // Case A: DB upsert fails, Discord rollback succeeds
    let client = Arc::new(FakeClient::new("bot-1"));
    {
        let mut st = client.state.lock().unwrap();
        st.guild_owners.insert("g1".into(), "owner-1".into());
        st.member_positions
            .insert(("g1".into(), "bot-1".into()), Ok((100, true)));
        st.member_positions
            .insert(("g1".into(), "mod-1".into()), Ok((50, false)));
        st.member_positions
            .insert(("g1".into(), "u-1".into()), Ok((1, false)));
    }
    let err = svc
        .ban(client.clone(), "g1", "mod-1", "u-1", 1, "test", 0, "1h")
        .await
        .expect_err("expected rollback error");
    assert!(
        err.to_string().contains("ban was rolled back"),
        "got: {err}"
    );
    assert_eq!(client.bans().len(), 1);
    assert_eq!(client.unbans().len(), 1);
    assert!(audit.entries.lock().unwrap().is_empty());
    assert!(audit
        .cleared
        .lock()
        .unwrap()
        .contains(&"g1:u-1:ban".to_string()));
    assert!(audit
        .marked
        .lock()
        .unwrap()
        .contains(&"g1:u-1:unban".to_string()));

    // Case B: DB upsert fails AND Discord rollback ALSO fails
    let audit_b = Arc::new(TrackingAudit::default());
    let svc_b = ModerationService::with_deps(
        None,
        None,
        Some(Arc::new(RuleRepo::new(db.clone()))),
        Some(Arc::new(TimedBanRepo::new(db.clone()))),
        Some(audit_b.clone()),
    );
    let client_b = Arc::new(FakeClient::new("bot-1"));
    {
        let mut st = client_b.state.lock().unwrap();
        st.guild_owners.insert("g1".into(), "owner-1".into());
        st.member_positions
            .insert(("g1".into(), "bot-1".into()), Ok((100, true)));
        st.member_positions
            .insert(("g1".into(), "mod-1".into()), Ok((50, false)));
        st.member_positions
            .insert(("g1".into(), "u-1".into()), Ok((1, false)));
        st.default_unban_error = Some(DiscordError::Api("503 service unavailable".into()));
    }
    let err_b = svc_b
        .ban(client_b.clone(), "g1", "mod-1", "u-1", 1, "test", 0, "1h")
        .await
        .expect_err("expected double failure error");
    assert!(
        err_b
            .to_string()
            .contains("failed to save timed ban expiry"),
        "got: {err_b}"
    );
    assert!(audit_b
        .cleared
        .lock()
        .unwrap()
        .contains(&"g1:u-1:unban".to_string()));
    let entries_b = audit_b.entries.lock().unwrap();
    assert_eq!(entries_b.len(), 1);
    assert!(entries_b[0]
        .details
        .contains("timed ban save & rollback failed"));
}

#[tokio::test]
async fn probe_expired_ban_transient_vs_unknown_ban_10026_and_404() {
    let db = open_memory_db();
    let timed_bans = Arc::new(TimedBanRepo::new(db.clone()));
    let audit = Arc::new(TrackingAudit::default());
    let svc = ModerationService::with_deps(
        None,
        None,
        None,
        Some(timed_bans.clone()),
        Some(audit.clone()),
    );

    let now = Utc::now();
    for (uid, mins) in [("u-404", 5), ("u-10026", 4), ("u-transient", 3)] {
        timed_bans
            .upsert(TimedBan {
                guild_id: "g1".into(),
                user_id: uid.into(),
                moderator_id: "mod-1".into(),
                reason: format!("reason-{uid}"),
                expires_at: Some(now - ChronoDuration::minutes(mins)),
                created_at: Some(now - ChronoDuration::hours(1)),
            })
            .await
            .unwrap();
    }

    let client = Arc::new(FakeClient::new("bot-1"));
    {
        let mut st = client.state.lock().unwrap();
        st.unban_results.insert(
            ("g1".into(), "u-404".into()),
            VecDeque::from([Err(DiscordError::UnknownBan)]),
        );
        st.unban_results.insert(
            ("g1".into(), "u-10026".into()),
            VecDeque::from([Err(DiscordError::UnknownBan)]),
        );
        st.unban_results.insert(
            ("g1".into(), "u-transient".into()),
            VecDeque::from([Err(DiscordError::Api("429 rate limited".into())), Ok(())]),
        );
    }

    // Pass 1: 404 & 10026 deleted without audit; transient retained for retry
    let processed1 = svc
        .process_expired_bans(client.clone(), now)
        .await
        .expect("sweep 1");
    assert_eq!(processed1, 0);
    assert!(timed_bans.get("g1", "u-404").await.unwrap().is_none());
    assert!(timed_bans.get("g1", "u-10026").await.unwrap().is_none());
    assert!(timed_bans.get("g1", "u-transient").await.unwrap().is_some());
    assert!(audit.entries.lock().unwrap().is_empty());

    // Pass 2: transient succeeds, row deleted, audit emitted
    let processed2 = svc
        .process_expired_bans(client.clone(), now)
        .await
        .expect("sweep 2");
    assert_eq!(processed2, 1);
    assert!(timed_bans.get("g1", "u-transient").await.unwrap().is_none());
    let entries = audit.entries.lock().unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].target_id, "u-transient");
}

// ============================================================================
// Probe Target 5: Logging StateCache & Formatter & Dispatcher stress
// ============================================================================

#[test]
fn probe_formatter_utf8_boundaries_turkish_and_emoji_exact_limits() {
    // Pattern mixing 1-byte ASCII, 2-byte Turkish chars, and 4-byte emoji
    let unit = "ağüşiöçĞÜŞİÖÇ🔥"; // 1 + 12*2 + 4 = 29 bytes
    let long = unit.repeat(300); // 8700 bytes

    for limit in [0usize, 1, 2, 3, 4, 120, 256, 1024, 2000, 2048, 4096] {
        let out = truncate_text(&long, limit);
        assert!(
            out.len() <= limit,
            "truncate_text exceeded byte limit {limit}: got {}",
            out.len()
        );
        // Also test exact boundary straddling a 4-byte emoji
        let boundary_str = format!("{}🔥tail", "x".repeat(limit.saturating_sub(4)));
        let out2 = truncate_text(&boundary_str, limit);
        assert!(out2.len() <= limit);
    }

    // 25 fields + max title/desc/footer -> total <= 6000 bytes
    let mut fields = Vec::new();
    for i in 0..30 {
        fields.push(LogField {
            name: format!("Alan-{i}-{}", "ğüşiöç🔥".repeat(40)),
            value: "Değer-ğüşiöçĞÜŞİÖÇ🔥".repeat(80),
            inline: i % 2 == 0,
        });
    }
    let entry = LogEntry {
        guild_id: "g1".into(),
        event_type: LogEventType::MessageEdit,
        title: "Başlık-🔥-".repeat(50),
        description: "Açıklama-ğüşiöç🔥".repeat(400),
        fields,
        thumbnail_url: String::new(),
        timestamp: Some(Utc::now()),
    };
    let gs = GuildSettings {
        guild_id: "g1".into(),
        embed_color: "#5865F2".into(),
        embed_footer: "Altbilgi-🔥-".repeat(300),
        ..Default::default()
    };

    let embed = render_embed(&entry, &gs);
    assert!(embed.title.chars().count() <= MAX_EMBED_TITLE_CHARS);
    assert!(embed.description.chars().count() <= MAX_EMBED_DESCRIPTION_CHARS);
    assert!(embed.fields.len() <= MAX_EMBED_FIELDS);
    for f in &embed.fields {
        assert!(f.name.chars().count() <= MAX_EMBED_FIELD_NAME_CHARS);
        assert!(f.value.chars().count() <= MAX_EMBED_FIELD_VALUE_CHARS);
    }
    if let Some(footer) = &embed.footer {
        assert!(footer.text.chars().count() <= MAX_EMBED_FOOTER_CHARS);
    }
    assert!(
        embed_total_chars(&embed) <= MAX_EMBED_TOTAL_CHARS,
        "embed total {} > {}",
        embed_total_chars(&embed),
        MAX_EMBED_TOTAL_CHARS
    );

    // Plain text boundary with @everyone & @here straddling byte 1995..2005
    let pad = "a".repeat(1980);
    let plain_entry = LogEntry {
        guild_id: "g1".into(),
        event_type: LogEventType::MessageCreate,
        title: "T".into(),
        description: format!("{pad}@everyone @here 🔥ğüş"),
        fields: vec![],
        thumbnail_url: String::new(),
        timestamp: None,
    };
    let plain = render_plain_text(&plain_entry);
    assert!(
        plain.len() <= MAX_PLAIN_TEXT_CHARS,
        "plain len {} > 2000",
        plain.len()
    );
    assert!(!plain.contains("@everyone"));
    assert!(!plain.contains("@here"));

    // Bulk delete snippets with multi-byte author & content > 120 and > 1024 bytes
    let msgs: Vec<CachedMessage> = (0..15)
        .map(|i| CachedMessage {
            id: format!("m-{i}"),
            guild_id: "g1".into(),
            channel_id: "c1".into(),
            author_id: format!("u-{i}"),
            author_tag: format!("Kullanıcı{i}🔥#0001"),
            content: "ğüşiöçĞÜŞİÖÇ🔥".repeat(20),
            attachment_urls: vec![],
        })
        .collect();
    let snippets = format_bulk_delete_snippets(&msgs, 20);
    assert!(snippets.len() <= MAX_EMBED_FIELD_VALUE_CHARS);

    // Single message with huge multi-byte author_tag > 1024 bytes
    let huge_author = vec![CachedMessage {
        id: "m-huge".into(),
        guild_id: "g1".into(),
        channel_id: "c1".into(),
        author_id: "u1".into(),
        author_tag: "ğ🔥".repeat(300),
        content: "hello".into(),
        attachment_urls: vec![],
    }];
    let single_snippet = format_bulk_delete_snippets(&huge_author, 1);
    assert!(single_snippet.len() <= MAX_EMBED_FIELD_VALUE_CHARS);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn probe_dispatcher_high_volume_burst_cancel_drain_and_30s_backoff() {
    let db = open_memory_db();
    let logs = Arc::new(LogRepo::new(db.clone()));
    let guilds = Arc::new(GuildRepo::new(db.clone()));

    let clock_sec = Arc::new(AtomicI64::new(1_700_000_000));
    let clock_clone = Arc::clone(&clock_sec);
    let svc = Arc::new(LoggingService::with_clock(
        logs.clone(),
        guilds.clone(),
        None,
        Arc::new(move || {
            Utc.timestamp_opt(clock_clone.load(Ordering::SeqCst), 0)
                .unwrap()
        }),
    ));

    logs.set_routing_mode("g1", RoutingMode::PerEvent)
        .await
        .unwrap();
    logs.set_category_enabled("g1", LogCategory::Messages, true)
        .await
        .unwrap();
    logs.set_event_channel("g1", LogEventType::ModWarn, "ch-good")
        .await
        .unwrap();
    logs.set_event_channel("g1", LogEventType::MessageCreate, "ch-good")
        .await
        .unwrap();
    logs.set_event_channel("g1", LogEventType::MessageDelete, "ch-bad")
        .await
        .unwrap();

    // Seed guild member/channel cache
    svc.on_guild_create(
        &GuildCreateEvent {
            guild: LogGuild {
                id: "g1".into(),
                name: "Test".into(),
                members: vec![LogMember {
                    guild_id: "g1".into(),
                    user: LogUser {
                        id: "u1".into(),
                        username: "alice".into(),
                        ..Default::default()
                    },
                    ..Default::default()
                }],
                ..Default::default()
            },
        },
        None,
    )
    .await;

    let client = Arc::new(FakeClient::new("bot-1"));
    {
        let mut st = client.state.lock().unwrap();
        st.send_errors.insert(
            "ch-bad".into(),
            VecDeque::from([
                Err(DiscordError::Api("err1".into())),
                Err(DiscordError::Api("err2".into())),
                Err(DiscordError::Api("err3".into())),
                Err(DiscordError::Api("probe-fail".into())),
                Ok(()),
            ]),
        );
    }

    let client_dyn: Arc<dyn DiscordClient> = client.clone();

    // Test 3-failure backoff + 30s recovery before starting dispatcher (deterministic sync fallback)
    for i in 0..4 {
        svc.on_message_delete(
            &client_dyn,
            &kekse_bot::logging::MessageDeleteEvent {
                id: format!("del-{i}"),
                guild_id: "g1".into(),
                channel_id: "c1".into(),
                before_delete: None,
            },
        )
        .await;
    }
    // At t+29s still backed off; ch-good still delivers
    clock_sec.fetch_add(29, Ordering::SeqCst);
    svc.on_message_delete(
        &client_dyn,
        &kekse_bot::logging::MessageDeleteEvent {
            id: "del-backed-off".into(),
            guild_id: "g1".into(),
            channel_id: "c1".into(),
            before_delete: None,
        },
    )
    .await;
    svc.log_moderation(
        client.clone(),
        ModAuditEntry {
            guild_id: "g1".into(),
            event_type: LogEventType::ModWarn.as_str().into(),
            action: "Warn".into(),
            target_id: "u1".into(),
            moderator_id: "m1".into(),
            reason: "r".into(),
            details: String::new(),
        },
    )
    .await;
    assert_eq!(client.complex_messages().len(), 1);

    // At t+30s: probe fails ("probe-fail") -> re-backs off for another 30s
    clock_sec.fetch_add(1, Ordering::SeqCst);
    svc.on_message_delete(
        &client_dyn,
        &kekse_bot::logging::MessageDeleteEvent {
            id: "del-probe-fail".into(),
            guild_id: "g1".into(),
            channel_id: "c1".into(),
            before_delete: None,
        },
    )
    .await;
    clock_sec.fetch_add(29, Ordering::SeqCst);
    svc.on_message_delete(
        &client_dyn,
        &kekse_bot::logging::MessageDeleteEvent {
            id: "del-still-backed-off".into(),
            guild_id: "g1".into(),
            channel_id: "c1".into(),
            before_delete: None,
        },
    )
    .await;
    assert_eq!(client.complex_messages().len(), 1);

    // Advance +1s (30s since probe-fail): probe succeeds -> resets backoff!
    clock_sec.fetch_add(1, Ordering::SeqCst);
    svc.on_message_delete(
        &client_dyn,
        &kekse_bot::logging::MessageDeleteEvent {
            id: "del-recover".into(),
            guild_id: "g1".into(),
            channel_id: "c1".into(),
            before_delete: None,
        },
    )
    .await;
    assert_eq!(client.complex_messages().len(), 2);

    // Now test high-volume burst + cancellation drain
    let cancel = CancellationToken::new();
    let disp_handle = svc.start_dispatcher(cancel.clone());

    let mut tasks = Vec::new();
    for t in 0..8usize {
        let svc = Arc::clone(&svc);
        let client_dyn = Arc::clone(&client_dyn);
        let client = Arc::clone(&client);
        tasks.push(tokio::spawn(async move {
            for i in 0..80usize {
                if i % 4 == 0 {
                    svc.log_moderation(
                        client.clone(),
                        ModAuditEntry {
                            guild_id: "g1".into(),
                            event_type: LogEventType::ModWarn.as_str().into(),
                            action: "Warn".into(),
                            target_id: "u1".into(),
                            moderator_id: "m1".into(),
                            reason: format!("burst-{t}-{i}"),
                            details: String::new(),
                        },
                    )
                    .await;
                } else {
                    svc.on_message_create(
                        &client_dyn,
                        &MessageCreateEvent {
                            message: LogMessage {
                                id: format!("m-{t}-{i}"),
                                guild_id: "g1".into(),
                                channel_id: "c1".into(),
                                author: Some(LogUser {
                                    id: "u1".into(),
                                    username: "alice".into(),
                                    ..Default::default()
                                }),
                                content: format!("msg-{t}-{i}"),
                                ..Default::default()
                            },
                        },
                    )
                    .await;
                }
            }
        }));
    }

    for h in tasks {
        h.await.unwrap();
    }

    cancel.cancel();
    tokio::time::timeout(StdDuration::from_secs(10), disp_handle)
        .await
        .expect("dispatcher drain timed out")
        .expect("dispatcher panicked");

    // Cache should have bounded 500 messages for g1
    for i in 0..600usize {
        svc.cache().set_message(CachedMessage {
            id: format!("fifo-{i}"),
            guild_id: "g2".into(),
            channel_id: "c2".into(),
            author_id: "u2".into(),
            author_tag: "bob".into(),
            content: "hi".into(),
            attachment_urls: vec![],
        });
    }
    assert!(svc.cache().get_message("g2", "fifo-0").is_none());
    assert!(svc.cache().get_message("g2", "fifo-99").is_none());
    assert!(svc.cache().get_message("g2", "fifo-100").is_some());
    assert!(svc
        .cache()
        .get_message(
            "g2",
            &format!("fifo-{}", MAX_CACHED_MESSAGES_PER_GUILD + 99)
        )
        .is_some());
}

#[test]
fn probe_state_cache_concurrent_threads_fifo_and_user_guild_index() {
    let cache = Arc::new(StateCache::new());
    let mut handles = Vec::new();
    for t in 0..8usize {
        let c = Arc::clone(&cache);
        handles.push(std::thread::spawn(move || {
            for i in 0..200usize {
                let gid = format!("g-{}", i % 3);
                let uid = format!("u-{}", t);
                c.set_message(CachedMessage {
                    id: format!("m-{t}-{i}"),
                    guild_id: gid.clone(),
                    channel_id: "c1".into(),
                    author_id: uid.clone(),
                    author_tag: "t".into(),
                    content: "x".into(),
                    attachment_urls: vec![],
                });
                let _ = c.get_message(&gid, &format!("m-{t}-{i}"));
                c.set_member(
                    &gid,
                    kekse_bot::logging::MemberSnapshot {
                        user_id: uid.clone(),
                        guild_id: gid.clone(),
                        ..Default::default()
                    },
                );
                let _ = c.guilds_for_user(&uid);
                c.mark_mod_action(&gid, &uid, "ban");
                if i % 3 == 0 {
                    let _ = c.consume_mod_action(&gid, &uid, "ban");
                }
                if i % 50 == 0 {
                    c.pop_member(&gid, &uid);
                }
            }
        }));
    }
    for h in handles {
        h.join().expect("cache thread panicked");
    }
    cache.clear_guild("g-0");
    cache.clear_guild("g-1");
    cache.clear_guild("g-2");
    for t in 0..8usize {
        assert!(cache.guilds_for_user(&format!("u-{t}")).is_empty());
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn probe_guild_and_log_repo_cold_miss_vs_write_cache_coherence() {
    let db = open_memory_db();
    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let logs = Arc::new(LogRepo::new(db.clone()));

    let n = 1000usize;
    let barrier = Arc::new(tokio::sync::Barrier::new(2));

    let g_read = Arc::clone(&guilds);
    let l_read = Arc::clone(&logs);
    let b_read = Arc::clone(&barrier);
    let reader = tokio::spawn(async move {
        b_read.wait().await;
        for i in 0..n {
            let gid = format!("race-{i}");
            let _ = g_read.get(&gid).await.unwrap();
            let _ = l_read.get(&gid).await.unwrap();
        }
    });

    let g_write = Arc::clone(&guilds);
    let l_write = Arc::clone(&logs);
    let b_write = Arc::clone(&barrier);
    let writer = tokio::spawn(async move {
        b_write.wait().await;
        for i in 0..n {
            let gid = format!("race-{i}");
            g_write
                .upsert(GuildSettings {
                    guild_id: gid.clone(),
                    modlog_channel_id: format!("ch-{i}"),
                    ..Default::default()
                })
                .await
                .unwrap();
            l_write
                .set_single_channel(&gid, &format!("log-{i}"))
                .await
                .unwrap();
        }
    });

    reader.await.unwrap();
    writer.await.unwrap();

    let fresh_guilds = GuildRepo::new(db.clone());
    let fresh_logs = LogRepo::new(db.clone());
    let mut guild_stale = 0usize;
    let mut log_stale = 0usize;
    for i in 0..n {
        let gid = format!("race-{i}");
        if guilds.get(&gid).await.unwrap() != fresh_guilds.get(&gid).await.unwrap() {
            guild_stale += 1;
        }
        if logs.get(&gid).await.unwrap() != fresh_logs.get(&gid).await.unwrap() {
            log_stale += 1;
        }
    }
    assert_eq!(
        guild_stale, 0,
        "GuildRepo cache coherence bug: {guild_stale}/{n} entries stale vs DB"
    );
    assert_eq!(
        log_stale, 0,
        "LogRepo cache coherence bug: {log_stale}/{n} entries stale vs DB"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn probe_concurrent_expired_bans_and_worker_cancel() {
    let db = open_memory_db();
    let timed_bans = Arc::new(TimedBanRepo::new(db.clone()));
    let audit = Arc::new(TrackingAudit::default());
    let svc = Arc::new(ModerationService::with_deps(
        None,
        None,
        None,
        Some(timed_bans.clone()),
        Some(audit.clone()),
    ));

    let now = Utc::now();
    for i in 0..20 {
        timed_bans
            .upsert(TimedBan {
                guild_id: "g1".into(),
                user_id: format!("u-{i}"),
                moderator_id: "mod-1".into(),
                reason: format!("reason-{i}"),
                expires_at: Some(now - ChronoDuration::seconds(10)),
                created_at: Some(now - ChronoDuration::hours(1)),
            })
            .await
            .unwrap();
    }

    let client = Arc::new(FakeClient::new("bot-1"));
    let cancel = CancellationToken::new();
    let worker =
        svc.start_ban_expiry_worker(cancel.clone(), client.clone(), StdDuration::from_millis(5));
    tokio::time::sleep(StdDuration::from_millis(50)).await;
    cancel.cancel();
    tokio::time::timeout(StdDuration::from_secs(5), worker)
        .await
        .expect("worker stop timeout")
        .expect("worker panicked");

    assert!(timed_bans.list_expired(now).await.unwrap().is_empty());
    assert_eq!(audit.entries.lock().unwrap().len(), 20);
}
