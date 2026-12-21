use std::fs::File;
use std::io::{BufRead, BufReader, ErrorKind};
use std::time::Duration;

use thiserror::Error;
use tracing::level_filters::LevelFilter;
use tracing::{warn, Level};

const DEFAULT_ENV_FILE: &str = ".env";
const DEFAULT_BOT_NAME: &str = "Kekse";
const DEFAULT_DB_PATH: &str = "./kekse.db";
const DEFAULT_LOG_LEVEL: LogLevel = LogLevel::Info;
const DEFAULT_BAN_EXPIRY_INTERVAL: Duration = Duration::from_secs(15);
const DEFAULT_SESSION_MAX_MESSAGES: usize = 100;

const DEFAULT_SNAPSHOT_INTERVAL: Duration = Duration::from_secs(300);
const DEFAULT_DB_BUSY_TIMEOUT_MS: u64 = 5_000;
const DEFAULT_DB_SYNCHRONOUS_MODE: &str = "NORMAL";
const DEFAULT_GLOBAL_SNAPSHOT_LIMIT: usize = 40;

const DEFAULT_EMBED_COLOR_VALUE: u32 = 0x5865F2;
const DEFAULT_API_STEP_DELAY: Duration = Duration::from_millis(350);
const DEFAULT_API_MAX_RETRIES: usize = 4;
const DEFAULT_API_MAX_BACKOFF: Duration = Duration::from_secs(30);
const DEFAULT_API_RETRY_AFTER_MS: u64 = 1_000;
const DEFAULT_CONFIRMATION_TTL: Duration = Duration::from_secs(120);

const DEFAULT_LOG_MAX_CACHED_MESSAGES_PER_GUILD: usize = 500;
const DEFAULT_LOG_MOD_ACTION_DEDUP_TTL: Duration = Duration::from_secs(15);
const DEFAULT_LOG_DISPATCHER_QUEUE_SIZE: usize = 256;
const DEFAULT_LOG_MOD_DISPATCHER_QUEUE_SIZE: usize = 128;
const DEFAULT_LOG_CHANNEL_BACKOFF_THRESHOLD: u32 = 3;
const DEFAULT_LOG_CHANNEL_BACKOFF_DURATION: Duration = Duration::from_secs(30);
const DEFAULT_LOG_MAX_BULK_DELETE_SNIPPETS: usize = 10;
const DEFAULT_LOG_MAX_BULK_DELETE_SNIPPET_CHARS: usize = 120;

const DEFAULT_MOD_RECENT_WARNINGS_LIMIT: usize = 10;
const DEFAULT_ONBOARDING_WELCOME_MESSAGE: &str = "Welcome {user} to {server}!";
const DEFAULT_ONBOARDING_ROLE_MENU_TITLE: &str = "Role Menu";

const DEFAULT_SECURITY_QUARANTINE_ROLE_NAME: &str = "Quarantined";
const DEFAULT_SECURITY_JAIL_ROLE_NAME: &str = "Jailed";
const DEFAULT_SECURITY_RESTRICTION_ROLE_COLOR: u32 = 0x992D22;
const DEFAULT_SECURITY_FILTER_TIMEOUT_DURATION: Duration = Duration::from_secs(600);
const DEFAULT_SECURITY_HONEYPOT_CHANNEL_NAME: &str = "honeypot";
const DEFAULT_SECURITY_HONEYPOT_DELETE_DAYS: u8 = 1;
const DEFAULT_SECURITY_ANTIRAID_MAX_GUILDS: usize = 1024;
const DEFAULT_ANTINUKE_MAX_SEEN_AUDIT_IDS: usize = 500;
const DEFAULT_ANTINUKE_MAX_AUDIT_AGE: Duration = Duration::from_secs(30);
const DEFAULT_ANTINUKE_MAX_TRACKED_WINDOWS: usize = 2048;
const DEFAULT_ANTINUKE_WEBHOOK_FETCH_LIMIT: usize = 50;
const DEFAULT_ANTINUKE_AUDIT_FETCH_LIMIT: usize = 10;

const DEFAULT_TICKETS_MAX_OPEN_PER_USER: usize = 3;
const DEFAULT_TICKETS_TRANSCRIPT_FETCH_LIMIT: usize = 100;

const DEFAULT_SNAPSHOT_LIST_DISPLAY_LIMIT: usize = 25;
const DEFAULT_SNAPSHOT_TEMPLATE_VOICE_BITRATE: i32 = 64_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LogLevel {
    Debug,
    #[default]
    Info,
    Warn,
    Error,
}

impl LogLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }

    pub fn to_tracing_level(self) -> Level {
        match self {
            Self::Debug => Level::DEBUG,
            Self::Info => Level::INFO,
            Self::Warn => Level::WARN,
            Self::Error => Level::ERROR,
        }
    }

    pub fn to_level_filter(self) -> LevelFilter {
        LevelFilter::from_level(self.to_tracing_level())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkersConfig {
    pub snapshot_interval: Duration,
}

impl Default for WorkersConfig {
    fn default() -> Self {
        Self {
            snapshot_interval: DEFAULT_SNAPSHOT_INTERVAL,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DatabaseConfig {
    pub busy_timeout_ms: u64,
    pub synchronous_mode: String,
    pub global_snapshot_limit: usize,
}

impl Default for DatabaseConfig {
    fn default() -> Self {
        Self {
            busy_timeout_ms: DEFAULT_DB_BUSY_TIMEOUT_MS,
            synchronous_mode: DEFAULT_DB_SYNCHRONOUS_MODE.to_string(),
            global_snapshot_limit: DEFAULT_GLOBAL_SNAPSHOT_LIMIT,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscordRuntimeConfig {
    pub default_embed_color: u32,
    pub api_step_delay: Duration,
    pub api_max_retries: usize,
    pub api_max_backoff: Duration,
    pub api_default_retry_after_ms: u64,
    pub confirmation_ttl: Duration,
}

impl Default for DiscordRuntimeConfig {
    fn default() -> Self {
        Self {
            default_embed_color: DEFAULT_EMBED_COLOR_VALUE,
            api_step_delay: DEFAULT_API_STEP_DELAY,
            api_max_retries: DEFAULT_API_MAX_RETRIES,
            api_max_backoff: DEFAULT_API_MAX_BACKOFF,
            api_default_retry_after_ms: DEFAULT_API_RETRY_AFTER_MS,
            confirmation_ttl: DEFAULT_CONFIRMATION_TTL,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoggingRuntimeConfig {
    pub max_cached_messages_per_guild: usize,
    pub mod_action_dedup_ttl: Duration,
    pub dispatcher_queue_size: usize,
    pub mod_dispatcher_queue_size: usize,
    pub channel_backoff_threshold: u32,
    pub channel_backoff_duration: Duration,
    pub max_bulk_delete_snippets: usize,
    pub max_bulk_delete_snippet_chars: usize,
}

impl Default for LoggingRuntimeConfig {
    fn default() -> Self {
        Self {
            max_cached_messages_per_guild: DEFAULT_LOG_MAX_CACHED_MESSAGES_PER_GUILD,
            mod_action_dedup_ttl: DEFAULT_LOG_MOD_ACTION_DEDUP_TTL,
            dispatcher_queue_size: DEFAULT_LOG_DISPATCHER_QUEUE_SIZE,
            mod_dispatcher_queue_size: DEFAULT_LOG_MOD_DISPATCHER_QUEUE_SIZE,
            channel_backoff_threshold: DEFAULT_LOG_CHANNEL_BACKOFF_THRESHOLD,
            channel_backoff_duration: DEFAULT_LOG_CHANNEL_BACKOFF_DURATION,
            max_bulk_delete_snippets: DEFAULT_LOG_MAX_BULK_DELETE_SNIPPETS,
            max_bulk_delete_snippet_chars: DEFAULT_LOG_MAX_BULK_DELETE_SNIPPET_CHARS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModerationConfig {
    pub recent_warnings_limit: usize,
    pub default_welcome_message: String,
    pub default_role_menu_title: String,
}

impl Default for ModerationConfig {
    fn default() -> Self {
        Self {
            recent_warnings_limit: DEFAULT_MOD_RECENT_WARNINGS_LIMIT,
            default_welcome_message: DEFAULT_ONBOARDING_WELCOME_MESSAGE.to_string(),
            default_role_menu_title: DEFAULT_ONBOARDING_ROLE_MENU_TITLE.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SecurityConfig {
    pub quarantine_role_name: String,
    pub jail_role_name: String,
    pub restriction_role_color: u32,
    pub filter_timeout_duration: Duration,
    pub honeypot_channel_name: String,
    pub honeypot_ban_delete_days: u8,
    pub antiraid_max_tracked_guilds: usize,
    pub antinuke_max_seen_audit_ids: usize,
    pub antinuke_max_audit_age: Duration,
    pub antinuke_max_tracked_windows: usize,
    pub antinuke_webhook_fetch_limit: usize,
    pub antinuke_audit_fetch_limit: usize,
    pub extra_dangerous_extensions: Vec<String>,
    pub extra_phishing_domains: Vec<String>,
    pub extra_protected_brands: Vec<String>,
}

impl Default for SecurityConfig {
    fn default() -> Self {
        Self {
            quarantine_role_name: DEFAULT_SECURITY_QUARANTINE_ROLE_NAME.to_string(),
            jail_role_name: DEFAULT_SECURITY_JAIL_ROLE_NAME.to_string(),
            restriction_role_color: DEFAULT_SECURITY_RESTRICTION_ROLE_COLOR,
            filter_timeout_duration: DEFAULT_SECURITY_FILTER_TIMEOUT_DURATION,
            honeypot_channel_name: DEFAULT_SECURITY_HONEYPOT_CHANNEL_NAME.to_string(),
            honeypot_ban_delete_days: DEFAULT_SECURITY_HONEYPOT_DELETE_DAYS,
            antiraid_max_tracked_guilds: DEFAULT_SECURITY_ANTIRAID_MAX_GUILDS,
            antinuke_max_seen_audit_ids: DEFAULT_ANTINUKE_MAX_SEEN_AUDIT_IDS,
            antinuke_max_audit_age: DEFAULT_ANTINUKE_MAX_AUDIT_AGE,
            antinuke_max_tracked_windows: DEFAULT_ANTINUKE_MAX_TRACKED_WINDOWS,
            antinuke_webhook_fetch_limit: DEFAULT_ANTINUKE_WEBHOOK_FETCH_LIMIT,
            antinuke_audit_fetch_limit: DEFAULT_ANTINUKE_AUDIT_FETCH_LIMIT,
            extra_dangerous_extensions: Vec::new(),
            extra_phishing_domains: Vec::new(),
            extra_protected_brands: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TicketsConfig {
    pub max_open_per_user: usize,
    pub transcript_fetch_limit: usize,
}

impl Default for TicketsConfig {
    fn default() -> Self {
        Self {
            max_open_per_user: DEFAULT_TICKETS_MAX_OPEN_PER_USER,
            transcript_fetch_limit: DEFAULT_TICKETS_TRANSCRIPT_FETCH_LIMIT,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotsConfig {
    pub list_display_limit: usize,
    pub template_voice_bitrate: i32,
}

impl Default for SnapshotsConfig {
    fn default() -> Self {
        Self {
            list_display_limit: DEFAULT_SNAPSHOT_LIST_DISPLAY_LIMIT,
            template_voice_bitrate: DEFAULT_SNAPSHOT_TEMPLATE_VOICE_BITRATE,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FeedbackConfig {
    pub bot_feedback_channel_id: String,
    pub bot_owner_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    pub token: String,
    pub bot_name: String,
    pub db_path: String,
    pub log_level: LogLevel,
    pub ban_expiry_interval: Duration,
    pub session_max_messages: usize,
    pub workers: WorkersConfig,
    pub database: DatabaseConfig,
    pub discord: DiscordRuntimeConfig,
    pub logging: LoggingRuntimeConfig,
    pub moderation: ModerationConfig,
    pub security: SecurityConfig,
    pub tickets: TicketsConfig,
    pub snapshots: SnapshotsConfig,
    pub feedback: FeedbackConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            token: String::new(),
            bot_name: DEFAULT_BOT_NAME.to_string(),
            db_path: DEFAULT_DB_PATH.to_string(),
            log_level: DEFAULT_LOG_LEVEL,
            ban_expiry_interval: DEFAULT_BAN_EXPIRY_INTERVAL,
            session_max_messages: DEFAULT_SESSION_MAX_MESSAGES,
            workers: WorkersConfig::default(),
            database: DatabaseConfig::default(),
            discord: DiscordRuntimeConfig::default(),
            logging: LoggingRuntimeConfig::default(),
            moderation: ModerationConfig::default(),
            security: SecurityConfig::default(),
            tickets: TicketsConfig::default(),
            snapshots: SnapshotsConfig::default(),
            feedback: FeedbackConfig::default(),
        }
    }
}

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("DISCORD_TOKEN is required")]
    MissingToken,
    #[error("invalid LOG_LEVEL {0:?}: must be debug, info, warn, or error")]
    InvalidLogLevel(String),
    #[error("invalid {name} {raw:?}: must be a positive duration")]
    InvalidPositiveDuration { name: &'static str, raw: String },
    #[error("invalid {name} {raw:?}: must be a non-negative duration")]
    InvalidDuration { name: &'static str, raw: String },
    #[error("invalid {name} {raw:?}: must be a positive integer")]
    InvalidPositiveInt { name: &'static str, raw: String },
    #[error("invalid {name} {raw:?}: {reason}")]
    InvalidValue {
        name: &'static str,
        raw: String,
        reason: &'static str,
    },
    #[error("invalid DB_SYNCHRONOUS {0:?}: must be OFF, NORMAL, FULL, or EXTRA")]
    InvalidDbSynchronous(String),
    #[error("failed to read env file {path:?}: {source}")]
    Io {
        path: String,
        source: std::io::Error,
    },
}

pub fn load() -> Result<Config, ConfigError> {
    let (env_path, explicit) = resolve_env_file_path();
    load_dot_env(&env_path, explicit)?;
    build_config_from_env()
}

pub async fn load_async() -> Result<Config, ConfigError> {
    let (env_path, explicit) = resolve_env_file_path();
    load_dot_env_async(&env_path, explicit).await?;
    build_config_from_env()
}

fn resolve_env_file_path() -> (String, bool) {
    let env_file_raw = env_or_empty("ENV_FILE");
    let env_file = env_file_raw.trim();
    if env_file.is_empty() {
        (DEFAULT_ENV_FILE.to_string(), false)
    } else {
        (env_file.to_string(), true)
    }
}

fn build_config_from_env() -> Result<Config, ConfigError> {
    let token = env_or_empty("DISCORD_TOKEN").trim().to_string();
    if token.is_empty() {
        return Err(ConfigError::MissingToken);
    }

    let bot_name = env_or_default_str("BOT_NAME", DEFAULT_BOT_NAME);
    let db_path = env_or_default_str("DB_PATH", DEFAULT_DB_PATH);
    let log_level = parse_log_level(&env_or_empty("LOG_LEVEL"))?;
    let ban_expiry_interval = parse_positive_duration(
        &env_or_empty("BAN_EXPIRY_INTERVAL"),
        "BAN_EXPIRY_INTERVAL",
        DEFAULT_BAN_EXPIRY_INTERVAL,
    )?;
    let session_max_messages = parse_positive_int(
        &env_or_empty("SESSION_MAX_MESSAGES"),
        "SESSION_MAX_MESSAGES",
        DEFAULT_SESSION_MAX_MESSAGES,
    )?;

    let workers = WorkersConfig {
        snapshot_interval: parse_positive_duration(
            &env_or_empty("SNAPSHOT_INTERVAL"),
            "SNAPSHOT_INTERVAL",
            DEFAULT_SNAPSHOT_INTERVAL,
        )?,
    };

    let sync_raw = env_or_empty("DB_SYNCHRONOUS");
    let synchronous_mode = parse_db_synchronous(&sync_raw)?;
    let database = DatabaseConfig {
        busy_timeout_ms: parse_u64(
            &env_or_empty("DB_BUSY_TIMEOUT_MS"),
            "DB_BUSY_TIMEOUT_MS",
            DEFAULT_DB_BUSY_TIMEOUT_MS,
            0,
        )?,
        synchronous_mode,
        global_snapshot_limit: parse_usize(
            &env_or_empty("GLOBAL_SNAPSHOT_LIMIT"),
            "GLOBAL_SNAPSHOT_LIMIT",
            DEFAULT_GLOBAL_SNAPSHOT_LIMIT,
            1,
        )?,
    };

    let discord = DiscordRuntimeConfig {
        default_embed_color: parse_u32_hex(
            &env_or_empty("DEFAULT_EMBED_COLOR"),
            "DEFAULT_EMBED_COLOR",
            DEFAULT_EMBED_COLOR_VALUE,
        )?,
        api_step_delay: parse_non_negative_duration(
            &env_or_empty("DISCORD_API_STEP_DELAY"),
            "DISCORD_API_STEP_DELAY",
            DEFAULT_API_STEP_DELAY,
        )?,
        api_max_retries: parse_usize(
            &env_or_empty("DISCORD_API_MAX_RETRIES"),
            "DISCORD_API_MAX_RETRIES",
            DEFAULT_API_MAX_RETRIES,
            0,
        )?,
        api_max_backoff: parse_positive_duration(
            &env_or_empty("DISCORD_API_MAX_BACKOFF"),
            "DISCORD_API_MAX_BACKOFF",
            DEFAULT_API_MAX_BACKOFF,
        )?,
        api_default_retry_after_ms: parse_u64(
            &env_or_empty("DISCORD_DEFAULT_RETRY_AFTER_MS"),
            "DISCORD_DEFAULT_RETRY_AFTER_MS",
            DEFAULT_API_RETRY_AFTER_MS,
            1,
        )?,
        confirmation_ttl: parse_positive_duration(
            &env_or_empty("CONFIRMATION_TTL"),
            "CONFIRMATION_TTL",
            DEFAULT_CONFIRMATION_TTL,
        )?,
    };

    let logging = LoggingRuntimeConfig {
        max_cached_messages_per_guild: parse_usize(
            &env_or_empty("LOG_MAX_CACHED_MESSAGES_PER_GUILD"),
            "LOG_MAX_CACHED_MESSAGES_PER_GUILD",
            DEFAULT_LOG_MAX_CACHED_MESSAGES_PER_GUILD,
            1,
        )?,
        mod_action_dedup_ttl: parse_positive_duration(
            &env_or_empty("LOG_MOD_ACTION_DEDUP_TTL"),
            "LOG_MOD_ACTION_DEDUP_TTL",
            DEFAULT_LOG_MOD_ACTION_DEDUP_TTL,
        )?,
        dispatcher_queue_size: parse_usize(
            &env_or_empty("LOG_DISPATCHER_QUEUE_SIZE"),
            "LOG_DISPATCHER_QUEUE_SIZE",
            DEFAULT_LOG_DISPATCHER_QUEUE_SIZE,
            1,
        )?,
        mod_dispatcher_queue_size: parse_usize(
            &env_or_empty("LOG_MOD_DISPATCHER_QUEUE_SIZE"),
            "LOG_MOD_DISPATCHER_QUEUE_SIZE",
            DEFAULT_LOG_MOD_DISPATCHER_QUEUE_SIZE,
            1,
        )?,
        channel_backoff_threshold: parse_u32(
            &env_or_empty("LOG_CHANNEL_BACKOFF_THRESHOLD"),
            "LOG_CHANNEL_BACKOFF_THRESHOLD",
            DEFAULT_LOG_CHANNEL_BACKOFF_THRESHOLD,
            1,
        )?,
        channel_backoff_duration: parse_positive_duration(
            &env_or_empty("LOG_CHANNEL_BACKOFF_DURATION"),
            "LOG_CHANNEL_BACKOFF_DURATION",
            DEFAULT_LOG_CHANNEL_BACKOFF_DURATION,
        )?,
        max_bulk_delete_snippets: parse_usize(
            &env_or_empty("LOG_MAX_BULK_DELETE_SNIPPETS"),
            "LOG_MAX_BULK_DELETE_SNIPPETS",
            DEFAULT_LOG_MAX_BULK_DELETE_SNIPPETS,
            1,
        )?,
        max_bulk_delete_snippet_chars: parse_usize(
            &env_or_empty("LOG_MAX_BULK_DELETE_SNIPPET_CHARS"),
            "LOG_MAX_BULK_DELETE_SNIPPET_CHARS",
            DEFAULT_LOG_MAX_BULK_DELETE_SNIPPET_CHARS,
            1,
        )?,
    };

    let moderation = ModerationConfig {
        recent_warnings_limit: parse_usize(
            &env_or_empty("MOD_RECENT_WARNINGS_LIMIT"),
            "MOD_RECENT_WARNINGS_LIMIT",
            DEFAULT_MOD_RECENT_WARNINGS_LIMIT,
            1,
        )?,
        default_welcome_message: env_or_default_str(
            "ONBOARDING_DEFAULT_WELCOME_MESSAGE",
            DEFAULT_ONBOARDING_WELCOME_MESSAGE,
        ),
        default_role_menu_title: env_or_default_str(
            "ONBOARDING_DEFAULT_ROLE_MENU_TITLE",
            DEFAULT_ONBOARDING_ROLE_MENU_TITLE,
        ),
    };

    let security = SecurityConfig {
        quarantine_role_name: env_or_default_str(
            "SECURITY_QUARANTINE_ROLE_NAME",
            DEFAULT_SECURITY_QUARANTINE_ROLE_NAME,
        ),
        jail_role_name: env_or_default_str(
            "SECURITY_JAIL_ROLE_NAME",
            DEFAULT_SECURITY_JAIL_ROLE_NAME,
        ),
        restriction_role_color: parse_u32_hex(
            &env_or_empty("SECURITY_RESTRICTION_ROLE_COLOR"),
            "SECURITY_RESTRICTION_ROLE_COLOR",
            DEFAULT_SECURITY_RESTRICTION_ROLE_COLOR,
        )?,
        filter_timeout_duration: parse_positive_duration(
            &env_or_empty("SECURITY_FILTER_TIMEOUT_DURATION"),
            "SECURITY_FILTER_TIMEOUT_DURATION",
            DEFAULT_SECURITY_FILTER_TIMEOUT_DURATION,
        )?,
        honeypot_channel_name: env_or_default_str(
            "SECURITY_HONEYPOT_CHANNEL_NAME",
            DEFAULT_SECURITY_HONEYPOT_CHANNEL_NAME,
        ),
        honeypot_ban_delete_days: parse_u8(
            &env_or_empty("SECURITY_HONEYPOT_DELETE_DAYS"),
            "SECURITY_HONEYPOT_DELETE_DAYS",
            DEFAULT_SECURITY_HONEYPOT_DELETE_DAYS,
            0,
            7,
        )?,
        antiraid_max_tracked_guilds: parse_usize(
            &env_or_empty("SECURITY_ANTIRAID_MAX_GUILDS"),
            "SECURITY_ANTIRAID_MAX_GUILDS",
            DEFAULT_SECURITY_ANTIRAID_MAX_GUILDS,
            1,
        )?,
        antinuke_max_seen_audit_ids: parse_usize(
            &env_or_empty("ANTINUKE_MAX_SEEN_AUDIT_IDS"),
            "ANTINUKE_MAX_SEEN_AUDIT_IDS",
            DEFAULT_ANTINUKE_MAX_SEEN_AUDIT_IDS,
            1,
        )?,
        antinuke_max_audit_age: parse_positive_duration(
            &env_or_empty("ANTINUKE_MAX_AUDIT_AGE"),
            "ANTINUKE_MAX_AUDIT_AGE",
            DEFAULT_ANTINUKE_MAX_AUDIT_AGE,
        )?,
        antinuke_max_tracked_windows: parse_usize(
            &env_or_empty("ANTINUKE_MAX_TRACKED_WINDOWS"),
            "ANTINUKE_MAX_TRACKED_WINDOWS",
            DEFAULT_ANTINUKE_MAX_TRACKED_WINDOWS,
            1,
        )?,
        antinuke_webhook_fetch_limit: parse_usize(
            &env_or_empty("ANTINUKE_WEBHOOK_FETCH_LIMIT"),
            "ANTINUKE_WEBHOOK_FETCH_LIMIT",
            DEFAULT_ANTINUKE_WEBHOOK_FETCH_LIMIT,
            1,
        )?,
        antinuke_audit_fetch_limit: parse_usize(
            &env_or_empty("ANTINUKE_AUDIT_FETCH_LIMIT"),
            "ANTINUKE_AUDIT_FETCH_LIMIT",
            DEFAULT_ANTINUKE_AUDIT_FETCH_LIMIT,
            1,
        )?,
        extra_dangerous_extensions: parse_csv_list(&env_or_empty(
            "SECURITY_EXTRA_DANGEROUS_EXTENSIONS",
        )),
        extra_phishing_domains: parse_csv_list(&env_or_empty("SECURITY_EXTRA_PHISHING_DOMAINS")),
        extra_protected_brands: parse_csv_list(&env_or_empty("SECURITY_EXTRA_PROTECTED_BRANDS")),
    };

    let tickets = TicketsConfig {
        max_open_per_user: parse_usize(
            &env_or_empty("TICKETS_MAX_OPEN_PER_USER"),
            "TICKETS_MAX_OPEN_PER_USER",
            DEFAULT_TICKETS_MAX_OPEN_PER_USER,
            1,
        )?,
        transcript_fetch_limit: parse_usize(
            &env_or_empty("TICKETS_TRANSCRIPT_FETCH_LIMIT"),
            "TICKETS_TRANSCRIPT_FETCH_LIMIT",
            DEFAULT_TICKETS_TRANSCRIPT_FETCH_LIMIT,
            1,
        )?,
    };

    let snapshots = SnapshotsConfig {
        list_display_limit: parse_usize(
            &env_or_empty("SNAPSHOT_LIST_DISPLAY_LIMIT"),
            "SNAPSHOT_LIST_DISPLAY_LIMIT",
            DEFAULT_SNAPSHOT_LIST_DISPLAY_LIMIT,
            1,
        )?,
        template_voice_bitrate: parse_i32(
            &env_or_empty("SNAPSHOT_TEMPLATE_VOICE_BITRATE"),
            "SNAPSHOT_TEMPLATE_VOICE_BITRATE",
            DEFAULT_SNAPSHOT_TEMPLATE_VOICE_BITRATE,
            8_000,
            i32::MAX,
        )?,
    };

    let feedback = FeedbackConfig {
        bot_feedback_channel_id: env_or_empty("BOT_FEEDBACK_CHANNEL_ID").trim().to_string(),
        bot_owner_id: env_or_empty("BOT_OWNER_ID").trim().to_string(),
    };

    Ok(Config {
        token,
        bot_name,
        db_path,
        log_level,
        ban_expiry_interval,
        session_max_messages,
        workers,
        database,
        discord,
        logging,
        moderation,
        security,
        tickets,
        snapshots,
        feedback,
    })
}

fn env_or_empty(key: &str) -> String {
    std::env::var(key).unwrap_or_default()
}

fn env_or_default_str(key: &str, fallback: &str) -> String {
    let raw = env_or_empty(key);
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        fallback.to_string()
    } else {
        trimmed.to_string()
    }
}

fn parse_log_level(raw: &str) -> Result<LogLevel, ConfigError> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return Ok(DEFAULT_LOG_LEVEL);
    }
    match trimmed.as_str() {
        "debug" => Ok(LogLevel::Debug),
        "info" => Ok(LogLevel::Info),
        "warn" | "warning" => Ok(LogLevel::Warn),
        "error" => Ok(LogLevel::Error),
        _ => Err(ConfigError::InvalidLogLevel(raw.to_string())),
    }
}

fn parse_db_synchronous(raw: &str) -> Result<String, ConfigError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(DEFAULT_DB_SYNCHRONOUS_MODE.to_string());
    }
    let upper = trimmed.to_ascii_uppercase();
    match upper.as_str() {
        "OFF" | "NORMAL" | "FULL" | "EXTRA" => Ok(upper),
        _ => Err(ConfigError::InvalidDbSynchronous(raw.to_string())),
    }
}

fn parse_positive_duration(
    raw: &str,
    name: &'static str,
    fallback: Duration,
) -> Result<Duration, ConfigError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(fallback);
    }
    parse_go_duration(trimmed).ok_or_else(|| ConfigError::InvalidPositiveDuration {
        name,
        raw: raw.to_string(),
    })
}

fn parse_non_negative_duration(
    raw: &str,
    name: &'static str,
    fallback: Duration,
) -> Result<Duration, ConfigError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(fallback);
    }
    if matches!(
        trimmed,
        "0" | "+0" | "0ns" | "0us" | "0µs" | "0μs" | "0ms" | "0s" | "0m" | "0h"
    ) {
        return Ok(Duration::ZERO);
    }
    parse_go_duration(trimmed).ok_or_else(|| ConfigError::InvalidDuration {
        name,
        raw: raw.to_string(),
    })
}

pub fn parse_bool(raw: &str, name: &'static str, fallback: bool) -> Result<bool, ConfigError> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return Ok(fallback);
    }
    match trimmed.as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        _ => Err(ConfigError::InvalidValue {
            name,
            raw: raw.to_string(),
            reason: "must be a boolean (true/false/1/0/yes/no/on/off)",
        }),
    }
}

pub fn parse_u32_hex(raw: &str, name: &'static str, fallback: u32) -> Result<u32, ConfigError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(fallback);
    }
    let hex = trimmed
        .strip_prefix('#')
        .or_else(|| trimmed.strip_prefix("0x"))
        .or_else(|| trimmed.strip_prefix("0X"))
        .unwrap_or(trimmed);
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(ConfigError::InvalidValue {
            name,
            raw: raw.to_string(),
            reason: "must be a 6-digit hex color such as #5865F2 or 0x5865F2",
        });
    }
    u32::from_str_radix(hex, 16).map_err(|_| ConfigError::InvalidValue {
        name,
        raw: raw.to_string(),
        reason: "must be a valid 6-digit hex color",
    })
}

pub fn parse_csv_list(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect()
}

pub fn parse_usize(
    raw: &str,
    name: &'static str,
    fallback: usize,
    min: usize,
) -> Result<usize, ConfigError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(fallback);
    }
    let val = trimmed
        .parse::<usize>()
        .map_err(|_| ConfigError::InvalidValue {
            name,
            raw: raw.to_string(),
            reason: "must be a valid non-negative integer",
        })?;
    if val < min {
        return Err(ConfigError::InvalidValue {
            name,
            raw: raw.to_string(),
            reason: if min == 1 {
                "must be a positive integer"
            } else {
                "value below minimum"
            },
        });
    }
    Ok(val)
}

pub fn parse_u64(
    raw: &str,
    name: &'static str,
    fallback: u64,
    min: u64,
) -> Result<u64, ConfigError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(fallback);
    }
    let val = trimmed
        .parse::<u64>()
        .map_err(|_| ConfigError::InvalidValue {
            name,
            raw: raw.to_string(),
            reason: "must be a valid non-negative integer",
        })?;
    if val < min {
        return Err(ConfigError::InvalidValue {
            name,
            raw: raw.to_string(),
            reason: if min == 1 {
                "must be a positive integer"
            } else {
                "value below minimum"
            },
        });
    }
    Ok(val)
}

fn parse_u32(raw: &str, name: &'static str, fallback: u32, min: u32) -> Result<u32, ConfigError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(fallback);
    }
    let val = trimmed
        .parse::<u32>()
        .map_err(|_| ConfigError::InvalidValue {
            name,
            raw: raw.to_string(),
            reason: "must be a valid non-negative integer",
        })?;
    if val < min {
        return Err(ConfigError::InvalidValue {
            name,
            raw: raw.to_string(),
            reason: "value below minimum",
        });
    }
    Ok(val)
}

pub fn parse_u8(
    raw: &str,
    name: &'static str,
    fallback: u8,
    min: u8,
    max: u8,
) -> Result<u8, ConfigError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(fallback);
    }
    let val = trimmed
        .parse::<u8>()
        .map_err(|_| ConfigError::InvalidValue {
            name,
            raw: raw.to_string(),
            reason: "must be a valid integer between 0 and 255",
        })?;
    if val < min || val > max {
        return Err(ConfigError::InvalidValue {
            name,
            raw: raw.to_string(),
            reason: "value out of allowed range",
        });
    }
    Ok(val)
}

pub fn parse_i32(
    raw: &str,
    name: &'static str,
    fallback: i32,
    min: i32,
    max: i32,
) -> Result<i32, ConfigError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(fallback);
    }
    let val = trimmed
        .parse::<i32>()
        .map_err(|_| ConfigError::InvalidValue {
            name,
            raw: raw.to_string(),
            reason: "must be a valid signed 32-bit integer",
        })?;
    if val < min || val > max {
        return Err(ConfigError::InvalidValue {
            name,
            raw: raw.to_string(),
            reason: "value out of allowed range",
        });
    }
    Ok(val)
}

pub fn parse_go_duration(raw: &str) -> Option<Duration> {
    let mut s = raw.trim();
    if s.is_empty() {
        return None;
    }
    if let Some(rest) = s.strip_prefix('+') {
        s = rest;
    } else if s.starts_with('-') {
        return None;
    }
    if s.is_empty() || s == "0" {
        return None;
    }

    let mut total_ns: u128 = 0;
    while !s.is_empty() {
        let mut int_part: u128 = 0;
        let mut has_int = false;
        while let Some(b) = s.bytes().next() {
            if b.is_ascii_digit() {
                has_int = true;
                int_part = int_part.checked_mul(10)?.checked_add((b - b'0') as u128)?;
                s = &s[1..];
            } else {
                break;
            }
        }

        let mut frac_num: u128 = 0;
        let mut frac_scale: u128 = 1;
        let mut has_frac = false;
        if let Some(rest) = s.strip_prefix('.') {
            s = rest;
            while let Some(b) = s.bytes().next() {
                if b.is_ascii_digit() {
                    has_frac = true;
                    if frac_scale < 1_000_000_000 {
                        frac_num = frac_num.checked_mul(10)?.checked_add((b - b'0') as u128)?;
                        frac_scale *= 10;
                    }
                    s = &s[1..];
                } else {
                    break;
                }
            }
        }

        if !has_int && !has_frac {
            return None;
        }

        let (unit_ns, rest) = if let Some(r) = s.strip_prefix("ns") {
            (1u128, r)
        } else if let Some(r) = s.strip_prefix("us") {
            (1_000u128, r)
        } else if let Some(r) = s.strip_prefix("µs") {
            (1_000u128, r)
        } else if let Some(r) = s.strip_prefix("μs") {
            (1_000u128, r)
        } else if let Some(r) = s.strip_prefix("ms") {
            (1_000_000u128, r)
        } else if let Some(r) = s.strip_prefix('s') {
            (1_000_000_000u128, r)
        } else if let Some(r) = s.strip_prefix('m') {
            (60 * 1_000_000_000u128, r)
        } else {
            let r = s.strip_prefix('h')?;
            (3_600 * 1_000_000_000u128, r)
        };
        s = rest;

        let part_ns = int_part
            .checked_mul(unit_ns)?
            .checked_add(frac_num.checked_mul(unit_ns)? / frac_scale)?;
        total_ns = total_ns.checked_add(part_ns)?;
        if total_ns > i64::MAX as u128 {
            return None;
        }
    }

    if total_ns == 0 {
        return None;
    }
    Some(Duration::from_nanos(total_ns as u64))
}

fn parse_positive_int(
    raw: &str,
    name: &'static str,
    fallback: usize,
) -> Result<usize, ConfigError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(fallback);
    }
    match trimmed.parse::<isize>() {
        Ok(n) if n > 0 => Ok(n as usize),
        _ => Err(ConfigError::InvalidPositiveInt {
            name,
            raw: raw.to_string(),
        }),
    }
}

fn is_valid_env_key(key: &str) -> bool {
    !key.is_empty()
        && !key.contains('=')
        && !key.contains('\0')
        && key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn apply_env_line(raw_line: &str) {
    let line = raw_line.trim();
    if line.is_empty() || line.starts_with('#') {
        return;
    }
    let line = line.strip_prefix("export ").unwrap_or(line);
    let Some((key, val)) = line.split_once('=') else {
        return;
    };
    let key = key.trim();
    let mut val = val.trim();
    if !is_valid_env_key(key) {
        return;
    }
    if val.len() >= 2
        && ((val.starts_with('"') && val.ends_with('"'))
            || (val.starts_with('\'') && val.ends_with('\'')))
    {
        val = &val[1..val.len() - 1];
    }
    if std::env::var_os(key).is_none() {
        std::env::set_var(key, val);
    }
}

fn load_dot_env(path: &str, warn_if_missing: bool) -> Result<(), ConfigError> {
    let file = match File::open(path) {
        Ok(f) => f,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            if warn_if_missing {
                warn!(path = %path, "explicit ENV_FILE path does not exist; continuing without loading it");
            }
            return Ok(());
        }
        Err(err) => {
            return Err(ConfigError::Io {
                path: path.to_string(),
                source: err,
            })
        }
    };

    let reader = BufReader::new(file);
    for line_res in reader.lines() {
        let line = line_res.map_err(|err| ConfigError::Io {
            path: path.to_string(),
            source: err,
        })?;
        apply_env_line(&line);
    }
    Ok(())
}

async fn load_dot_env_async(path: &str, warn_if_missing: bool) -> Result<(), ConfigError> {
    let contents = match tokio::fs::read_to_string(path).await {
        Ok(c) => c,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            if warn_if_missing {
                warn!(path = %path, "explicit ENV_FILE path does not exist; continuing without loading it");
            }
            return Ok(());
        }
        Err(err) => {
            return Err(ConfigError::Io {
                path: path.to_string(),
                source: err,
            })
        }
    };

    for line in contents.lines() {
        apply_env_line(line);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_default_and_parsers_work() {
        let cfg = Config::default();
        assert_eq!(cfg.bot_name, "Kekse");
        assert_eq!(cfg.db_path, "./kekse.db");
        assert_eq!(cfg.database.busy_timeout_ms, 5_000);
        assert_eq!(cfg.database.synchronous_mode, "NORMAL");
        assert_eq!(cfg.database.global_snapshot_limit, 40);
        assert_eq!(cfg.discord.default_embed_color, 0x5865F2);
        assert_eq!(cfg.discord.api_step_delay, Duration::from_millis(350));
        assert_eq!(cfg.discord.api_max_retries, 4);
        assert_eq!(cfg.discord.api_max_backoff, Duration::from_secs(30));
        assert_eq!(cfg.discord.api_default_retry_after_ms, 1_000);
        assert_eq!(cfg.discord.confirmation_ttl, Duration::from_secs(120));
        assert_eq!(cfg.tickets.max_open_per_user, 3);
        assert_eq!(cfg.snapshots.template_voice_bitrate, 64_000);

        assert!(parse_bool("true", "B", false).unwrap());
        assert!(!parse_bool("OFF", "B", true).unwrap());
        assert!(parse_bool("maybe", "B", false).is_err());

        assert_eq!(parse_u32_hex("#992D22", "C", 0).unwrap(), 0x992D22);
        assert_eq!(parse_u32_hex("0x5865f2", "C", 0).unwrap(), 0x5865F2);
        assert_eq!(parse_u32_hex("abcdef", "C", 0).unwrap(), 0xABCDEF);
        assert!(parse_u32_hex("12345", "C", 0).is_err());

        assert_eq!(
            parse_csv_list(" .exe , , .bat, .ps1 "),
            vec![".exe", ".bat", ".ps1"]
        );

        assert_eq!(parse_usize("0", "U", 5, 0).unwrap(), 0);
        assert!(parse_usize("0", "U", 5, 1).is_err());
        assert_eq!(parse_u64("2500", "U64", 10, 0).unwrap(), 2500);
        assert_eq!(parse_u8("7", "D", 1, 0, 7).unwrap(), 7);
        assert!(parse_u8("8", "D", 1, 0, 7).is_err());
        assert_eq!(
            parse_i32("64000", "BR", 64000, 8000, i32::MAX).unwrap(),
            64000
        );
        assert!(parse_i32("4000", "BR", 64000, 8000, i32::MAX).is_err());

        assert_eq!(parse_db_synchronous("full").unwrap(), "FULL");
        assert!(parse_db_synchronous("invalid").is_err());
        assert_eq!(
            parse_non_negative_duration("0ms", "D", Duration::from_secs(1)).unwrap(),
            Duration::ZERO
        );
    }

    #[tokio::test]
    async fn missing_explicit_env_file_warns_and_succeeds() {
        let res = load_dot_env_async("/tmp/nonexistent-kekse-env-file-99999.env", true).await;
        assert!(res.is_ok());
    }
}
