pub mod guild_repo;
pub mod log_repo;
pub mod log_types;
pub mod rule_repo;
pub mod timed_ban_repo;
pub mod warning_repo;

pub use guild_repo::{GuildRepo, GuildSettings};
pub use log_repo::{CategoryConfig, EventConfig, LogRepo, LogSettings};
pub use log_types::{
    all_categories, all_events, category_for_event, category_label, default_category_enabled,
    event_label, events_for_category, is_valid_category, is_valid_event_type,
    is_valid_routing_mode, LogCategory, LogEventType, RoutingMode,
};
pub use rule_repo::{Rule, RuleRepo};
pub use timed_ban_repo::{TimedBan, TimedBanRepo};
pub use warning_repo::{Warning, WarningRepo};

use std::sync::{Arc, Mutex};

use chrono::{DateTime, NaiveDateTime, TimeZone, Utc};
use rusqlite::{Connection, OpenFlags, Transaction};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("rule not found")]
    RuleNotFound,
    #[error("{0}")]
    Validation(String),
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("invalid datetime {0:?}: {1}")]
    InvalidDateTime(String, String),
    #[error("database mutex poisoned")]
    Poisoned,
}

#[derive(Clone)]
pub struct SqliteDb {
    conn: Arc<Mutex<Connection>>,
}

impl std::fmt::Debug for SqliteDb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SqliteDb").finish_non_exhaustive()
    }
}

pub fn is_memory_dsn(dsn: &str) -> bool {
    let trimmed = dsn.trim();
    trimmed == ":memory:"
        || trimmed.starts_with("file::memory:")
        || trimmed.contains("mode=memory")
}

impl SqliteDb {
    pub fn open(dsn: &str) -> Result<Self, StoreError> {
        let trimmed = dsn.trim();
        let conn = if trimmed == ":memory:" {
            Connection::open_in_memory()?
        } else if trimmed.starts_with("file:") {
            Connection::open_with_flags(
                trimmed,
                OpenFlags::SQLITE_OPEN_READ_WRITE
                    | OpenFlags::SQLITE_OPEN_CREATE
                    | OpenFlags::SQLITE_OPEN_URI,
            )?
        } else {
            Connection::open(trimmed)?
        };

        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000;")?;
        if !is_memory_dsn(trimmed) {
            conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;")?;
        }

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    pub fn with_conn<F, T>(&self, f: F) -> Result<T, StoreError>
    where
        F: FnOnce(&Connection) -> Result<T, StoreError>,
    {
        let guard = self.conn.lock().map_err(|_| StoreError::Poisoned)?;
        f(&guard)
    }

    pub fn with_conn_mut<F, T>(&self, f: F) -> Result<T, StoreError>
    where
        F: FnOnce(&mut Connection) -> Result<T, StoreError>,
    {
        let mut guard = self.conn.lock().map_err(|_| StoreError::Poisoned)?;
        f(&mut guard)
    }

    pub fn migrate(&self) -> Result<(), StoreError> {
        self.with_conn_mut(|conn| {
            let tx = conn.transaction()?;

            for stmt in SCHEMA_STATEMENTS {
                tx.execute_batch(stmt)?;
            }

            let extra_columns = [
                "bot_nickname",
                "embed_color",
                "embed_footer",
                "welcome_title",
                "rules_title",
                "modlog_title",
            ];
            for col in extra_columns {
                ensure_column(&tx, "guild_settings", col, "TEXT NOT NULL DEFAULT ''")?;
            }

            ensure_column(&tx, "guild_log_events", "channel_id", "TEXT NOT NULL DEFAULT ''")?;

            tx.commit()?;
            Ok(())
        })
    }
}

const SCHEMA_STATEMENTS: &[&str] = &[
    r#"CREATE TABLE IF NOT EXISTS guild_settings (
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
    );"#,
    r#"CREATE TABLE IF NOT EXISTS warnings (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        guild_id TEXT NOT NULL,
        user_id TEXT NOT NULL,
        moderator_id TEXT NOT NULL,
        reason TEXT NOT NULL,
        created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
    );"#,
    r#"CREATE TABLE IF NOT EXISTS rules (
        guild_id TEXT NOT NULL,
        rule_number INTEGER NOT NULL,
        text TEXT NOT NULL,
        created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP,
        PRIMARY KEY (guild_id, rule_number)
    );"#,
    r#"CREATE TABLE IF NOT EXISTS guild_log_config (
        guild_id TEXT PRIMARY KEY,
        routing_mode TEXT NOT NULL DEFAULT 'single',
        single_channel_id TEXT NOT NULL DEFAULT '',
        global_embed INTEGER NOT NULL DEFAULT 1
    );"#,
    r#"CREATE TABLE IF NOT EXISTS guild_log_categories (
        guild_id TEXT NOT NULL,
        category TEXT NOT NULL,
        enabled INTEGER,
        channel_id TEXT NOT NULL DEFAULT '',
        embed_override INTEGER,
        PRIMARY KEY (guild_id, category)
    );"#,
    r#"CREATE TABLE IF NOT EXISTS guild_log_events (
        guild_id TEXT NOT NULL,
        event_type TEXT NOT NULL,
        enabled INTEGER,
        channel_id TEXT NOT NULL DEFAULT '',
        embed_override INTEGER,
        PRIMARY KEY (guild_id, event_type)
    );"#,
    r#"CREATE TABLE IF NOT EXISTS timed_bans (
        guild_id TEXT NOT NULL,
        user_id TEXT NOT NULL,
        moderator_id TEXT NOT NULL,
        reason TEXT NOT NULL,
        expires_at_ms INTEGER NOT NULL,
        created_at_ms INTEGER NOT NULL,
        PRIMARY KEY (guild_id, user_id)
    );"#,
    "CREATE INDEX IF NOT EXISTS idx_timed_bans_expires_at ON timed_bans(expires_at_ms);",
    "CREATE INDEX IF NOT EXISTS idx_warnings_guild_user_id ON warnings(guild_id, user_id, id DESC);",
];

fn ensure_column(
    tx: &Transaction<'_>,
    table: &str,
    column: &str,
    def: &str,
) -> Result<(), StoreError> {
    let pragma = format!("PRAGMA table_info({table});");
    let mut found = false;
    {
        let mut stmt = tx.prepare(&pragma)?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let name: String = row.get(1)?;
            if name == column {
                found = true;
                break;
            }
        }
    }
    if !found {
        let alter = format!("ALTER TABLE {table} ADD COLUMN {column} {def};");
        tx.execute_batch(&alter)?;
    }
    Ok(())
}

pub fn parse_sqlite_datetime(raw: &str) -> Result<DateTime<Utc>, StoreError> {
    let s = raw.trim();
    if let Ok(dt) = NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S") {
        return Ok(Utc.from_utc_datetime(&dt));
    }
    if let Ok(dt) = NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S%.f") {
        return Ok(Utc.from_utc_datetime(&dt));
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(s) {
        return Ok(dt.with_timezone(&Utc));
    }
    Err(StoreError::InvalidDateTime(
        raw.to_string(),
        "expected SQLite DATETIME or RFC3339".to_string(),
    ))
}
