use std::fs;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use kekse_bot::config::{load, LogLevel};
use tempfile::TempDir;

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
    _temp_dir: TempDir,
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
            _temp_dir: temp_dir,
        }
    }

    fn dir(&self) -> &std::path::Path {
        self._temp_dir.path()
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

#[test]
fn load_requires_token() {
    let _sb = EnvSandbox::new();
    std::env::set_var("DISCORD_TOKEN", "");
    let err = load().expect_err("expected error when DISCORD_TOKEN is empty");
    assert!(
        err.to_string().contains("DISCORD_TOKEN is required"),
        "unexpected error: {err}"
    );
}

#[test]
fn load_defaults_and_overrides() {
    let _sb = EnvSandbox::new();
    std::env::set_var("DISCORD_TOKEN", "tok-123");
    std::env::set_var("BOT_NAME", "");
    std::env::set_var("DB_PATH", "");

    let cfg = load().expect("unexpected error");
    assert_eq!(cfg.token, "tok-123");
    assert_eq!(cfg.bot_name, "Kekse");
    assert_eq!(cfg.db_path, "./kekse.db");
    assert_eq!(cfg.log_level, LogLevel::Info);
    assert_eq!(cfg.ban_expiry_interval, Duration::from_secs(15));
    assert_eq!(cfg.session_max_messages, 100);
}

#[test]
fn load_custom_bot_name_and_db_path() {
    let _sb = EnvSandbox::new();
    std::env::set_var("DISCORD_TOKEN", "tok-123");
    std::env::set_var("BOT_NAME", "Atlas");
    std::env::set_var("DB_PATH", "/tmp/custom.db");

    let cfg = load().expect("unexpected error");
    assert_eq!(cfg.bot_name, "Atlas");
    assert_eq!(cfg.db_path, "/tmp/custom.db");
}

#[test]
fn load_reads_dot_env_file() {
    let sb = EnvSandbox::new();
    let env_content =
        "# Bot config\nDISCORD_TOKEN=\"dot-tok-999\"\nBOT_NAME='Gopher'\nexport DB_PATH=./data/bot.db\n";
    fs::write(sb.dir().join(".env"), env_content).expect("write .env");

    let cfg = load().expect("unexpected error");
    assert_eq!(cfg.token, "dot-tok-999");
    assert_eq!(cfg.bot_name, "Gopher");
    assert_eq!(cfg.db_path, "./data/bot.db");
}

#[test]
fn load_optional_runtime_config_and_validation() {
    let _sb = EnvSandbox::new();
    std::env::set_var("DISCORD_TOKEN", "tok-123");
    std::env::set_var("LOG_LEVEL", "debug");
    std::env::set_var("BAN_EXPIRY_INTERVAL", "30s");
    std::env::set_var("SESSION_MAX_MESSAGES", "250");

    let cfg = load().expect("unexpected error");
    assert_eq!(cfg.log_level, LogLevel::Debug);
    assert_eq!(cfg.ban_expiry_interval, Duration::from_secs(30));
    assert_eq!(cfg.session_max_messages, 250);

    // Also test composite duration and warn/warning/error levels.
    std::env::set_var("LOG_LEVEL", "WARNING");
    std::env::set_var("BAN_EXPIRY_INTERVAL", "1m30s");
    let cfg2 = load().expect("composite duration + warning");
    assert_eq!(cfg2.log_level, LogLevel::Warn);
    assert_eq!(cfg2.ban_expiry_interval, Duration::from_secs(90));

    let invalid_cases = [
        ("invalid_log_level", "LOG_LEVEL", "verbose"),
        (
            "invalid_ban_expiry_duration",
            "BAN_EXPIRY_INTERVAL",
            "not-a-duration",
        ),
        ("non_positive_ban_expiry", "BAN_EXPIRY_INTERVAL", "0s"),
        (
            "invalid_session_max_messages",
            "SESSION_MAX_MESSAGES",
            "abc",
        ),
        (
            "non_positive_session_max_messages",
            "SESSION_MAX_MESSAGES",
            "0",
        ),
    ];

    for (name, key, val) in invalid_cases {
        std::env::set_var("LOG_LEVEL", "");
        std::env::set_var("BAN_EXPIRY_INTERVAL", "");
        std::env::set_var("SESSION_MAX_MESSAGES", "");
        std::env::set_var(key, val);
        assert!(
            load().is_err(),
            "expected error for case {name} ({key}={val:?})"
        );
    }
}

#[test]
fn load_custom_env_file() {
    let sb = EnvSandbox::new();
    let custom_path = sb.dir().join("custom.env");
    let env_content = "DISCORD_TOKEN=custom-tok\nBOT_NAME=CookieBot\n";
    fs::write(&custom_path, env_content).expect("write custom.env");
    std::env::set_var("ENV_FILE", &custom_path);

    let cfg = load().expect("unexpected error");
    assert_eq!(cfg.token, "custom-tok");
    assert_eq!(cfg.bot_name, "CookieBot");
}
