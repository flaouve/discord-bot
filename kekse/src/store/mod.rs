pub mod button_role_repo;
pub mod feedback_repo;
pub mod fun_repo;
pub mod guild_repo;
pub mod log_repo;
pub mod log_types;
pub mod rule_repo;
pub mod security_repo;
pub mod snapshot_repo;
pub mod temp_voice_repo;
pub mod ticket_repo;
pub mod timed_ban_repo;
pub mod warning_repo;

pub use button_role_repo::{
    normalize_panel_slug, ButtonRoleItem, ButtonRolePanel, ButtonRoleRepo, ButtonRoleStyle,
    NewButtonRoleItem, NewButtonRolePanel, RoleLink, MAX_BUTTONS_PER_PANEL, MAX_PANELS_PER_GUILD,
    MAX_RESOLVED_LINKED_ROLES, MAX_ROLE_LINKS_PER_GUILD,
};
pub use feedback_repo::{FeedbackRecord, FeedbackRepo, FeedbackTarget, NewFeedback};
pub use fun_repo::{
    ConfessionRecord, ConfessionSettings, FamilyInfo, FunRepo, GameOutcome, GameStats,
    MarriageProposal, MarriageRecord, RouletteUpdate, UserInteractionSummary,
};
pub use guild_repo::{GuildRepo, GuildSettings};
pub use log_repo::{CategoryConfig, EventConfig, LogRepo, LogSettings};
pub use log_types::{
    all_categories, all_events, category_for_event, category_label, default_category_enabled,
    event_label, events_for_category, is_valid_category, is_valid_event_type,
    is_valid_routing_mode, LogCategory, LogEventType, RoutingMode,
};
pub use rule_repo::{Rule, RuleRepo};
pub use security_repo::{
    compute_decayed_points, BypassScope, BypassTargetKind, ConfirmationRepo, EscalationRepo,
    EscalationTier, LockdownChannelState, PendingConfirmation, RestrictedKind, RestrictedMember,
    RuleEscalationPoints, SecurityRepo, SecuritySettings, WhitelistEntry,
    DEFAULT_ALLOWED_EXTENSIONS,
};
pub use snapshot_repo::{
    NewSnapshot, SnapshotPeriod, SnapshotQuota, SnapshotRecord, SnapshotRepo, SnapshotSummary,
    GLOBAL_SNAPSHOT_LIMIT,
};
pub use temp_voice_repo::{
    TempVoiceChannel, TempVoiceRepo, TempVoiceSettings, DEFAULT_BITRATE_KBPS,
    DEFAULT_NAME_TEMPLATE, DEFAULT_USER_LIMIT,
};
pub use ticket_repo::{NewTicketCategory, TicketCategory, TicketRecord, TicketRepo};
pub use timed_ban_repo::{TimedBan, TimedBanRepo};
pub use warning_repo::{Warning, WarningRepo};

use std::sync::{Arc, Mutex};

use chrono::{DateTime, NaiveDateTime, TimeZone, Utc};
use rusqlite::{Connection, OpenFlags, Transaction};
use thiserror::Error;

pub(crate) fn parse_json_or_warn<T, F>(table: &str, column: &str, raw: &str, fallback: F) -> T
where
    T: serde::de::DeserializeOwned,
    F: FnOnce() -> T,
{
    match serde_json::from_str(raw) {
        Ok(val) => val,
        Err(err) => {
            tracing::warn!(table, column, error = %err, "malformed JSON in SQLite column, using fallback");
            fallback()
        }
    }
}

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
    #[error("database task failed: {0}")]
    TaskJoin(String),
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
    trimmed == ":memory:" || trimmed.starts_with("file::memory:") || trimmed.contains("mode=memory")
}

impl SqliteDb {
    pub fn open(dsn: &str) -> Result<Self, StoreError> {
        Self::open_with_config(dsn, 5000, "NORMAL")
    }

    pub fn open_with_config(
        dsn: &str,
        busy_timeout_ms: u64,
        synchronous_mode: &str,
    ) -> Result<Self, StoreError> {
        let sync_upper = synchronous_mode.trim().to_ascii_uppercase();
        match sync_upper.as_str() {
            "OFF" | "NORMAL" | "FULL" | "EXTRA" => {}
            _ => {
                return Err(StoreError::Validation(format!(
                    "invalid sqlite synchronous mode {synchronous_mode:?}: must be OFF, NORMAL, FULL, or EXTRA"
                )));
            }
        }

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

        conn.execute_batch(&format!(
            "PRAGMA foreign_keys = ON; PRAGMA busy_timeout = {busy_timeout_ms};"
        ))?;
        if !is_memory_dsn(trimmed) {
            conn.execute_batch(&format!(
                "PRAGMA journal_mode = WAL; PRAGMA synchronous = {sync_upper};"
            ))?;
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

    pub async fn call<F, T>(&self, f: F) -> Result<T, StoreError>
    where
        F: FnOnce(&Connection) -> Result<T, StoreError> + Send + 'static,
        T: Send + 'static,
    {
        let conn = Arc::clone(&self.conn);
        tokio::task::spawn_blocking(move || {
            let guard = conn.lock().map_err(|_| StoreError::Poisoned)?;
            f(&guard)
        })
        .await
        .map_err(|e| StoreError::TaskJoin(e.to_string()))?
    }

    pub async fn call_mut<F, T>(&self, f: F) -> Result<T, StoreError>
    where
        F: FnOnce(&mut Connection) -> Result<T, StoreError> + Send + 'static,
        T: Send + 'static,
    {
        let conn = Arc::clone(&self.conn);
        tokio::task::spawn_blocking(move || {
            let mut guard = conn.lock().map_err(|_| StoreError::Poisoned)?;
            f(&mut guard)
        })
        .await
        .map_err(|e| StoreError::TaskJoin(e.to_string()))?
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
                "feedback_channel_id",
            ];
            for col in extra_columns {
                ensure_column(&tx, "guild_settings", col, "TEXT NOT NULL DEFAULT ''")?;
            }

            ensure_column(
                &tx,
                "guild_log_events",
                "channel_id",
                "TEXT NOT NULL DEFAULT ''",
            )?;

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
        modlog_title TEXT NOT NULL DEFAULT '',
        feedback_channel_id TEXT NOT NULL DEFAULT ''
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
    r#"CREATE TABLE IF NOT EXISTS security_settings (
        guild_id TEXT PRIMARY KEY,
        security_log_channel_id TEXT NOT NULL DEFAULT '',
        honeypot_enabled INTEGER NOT NULL DEFAULT 0,
        honeypot_channel_id TEXT NOT NULL DEFAULT '',
        honeypot_action TEXT NOT NULL DEFAULT 'quarantine',
        honeypot_rule_number INTEGER,
        honeypot_delete_days INTEGER NOT NULL DEFAULT 1,
        link_filter_enabled INTEGER NOT NULL DEFAULT 0,
        phishing_block_enabled INTEGER NOT NULL DEFAULT 1,
        masked_link_block_enabled INTEGER NOT NULL DEFAULT 1,
        malicious_url_ext_block_enabled INTEGER NOT NULL DEFAULT 1,
        link_action TEXT NOT NULL DEFAULT 'delete_warn',
        custom_blocked_domains_json TEXT NOT NULL DEFAULT '[]',
        custom_allowed_domains_json TEXT NOT NULL DEFAULT '[]',
        file_filter_enabled INTEGER NOT NULL DEFAULT 0,
        allowed_extensions_json TEXT NOT NULL DEFAULT '[".png",".jpg",".jpeg",".webp",".gif"]',
        file_action TEXT NOT NULL DEFAULT 'delete_warn',
        anti_raid_enabled INTEGER NOT NULL DEFAULT 0,
        min_account_age_days INTEGER NOT NULL DEFAULT 14,
        join_rate_limit INTEGER NOT NULL DEFAULT 10,
        join_rate_window_secs INTEGER NOT NULL DEFAULT 60,
        anti_raid_action TEXT NOT NULL DEFAULT 'quarantine',
        anti_raid_timeout_secs INTEGER NOT NULL DEFAULT 3600,
        lockdown_active INTEGER NOT NULL DEFAULT 0,
        lockdown_channel_states_json TEXT NOT NULL DEFAULT '[]',
        anti_nuke_enabled INTEGER NOT NULL DEFAULT 0,
        webhook_protection_enabled INTEGER NOT NULL DEFAULT 1,
        webhook_spam_mention_limit INTEGER NOT NULL DEFAULT 3,
        webhook_spam_msg_limit INTEGER NOT NULL DEFAULT 5,
        webhook_spam_window_secs INTEGER NOT NULL DEFAULT 10,
        channel_delete_limit INTEGER NOT NULL DEFAULT 3,
        channel_delete_window_secs INTEGER NOT NULL DEFAULT 10,
        role_delete_limit INTEGER NOT NULL DEFAULT 3,
        role_delete_window_secs INTEGER NOT NULL DEFAULT 10,
        ban_limit INTEGER NOT NULL DEFAULT 5,
        ban_window_secs INTEGER NOT NULL DEFAULT 10,
        kick_limit INTEGER NOT NULL DEFAULT 5,
        kick_window_secs INTEGER NOT NULL DEFAULT 10,
        anti_nuke_auto_restore INTEGER NOT NULL DEFAULT 1,
        quarantine_role_id TEXT NOT NULL DEFAULT '',
        quarantine_channel_ids_json TEXT NOT NULL DEFAULT '[]',
        jail_role_id TEXT NOT NULL DEFAULT '',
        jail_channel_ids_json TEXT NOT NULL DEFAULT '[]',
        escalation_enabled INTEGER NOT NULL DEFAULT 0,
        escalation_decay_per_day INTEGER NOT NULL DEFAULT 0,
        default_filter_rule_number INTEGER
    );"#,
    r#"CREATE TABLE IF NOT EXISTS whitelist_entries (
        guild_id TEXT NOT NULL,
        target_kind TEXT NOT NULL,
        target_id TEXT NOT NULL,
        scope TEXT NOT NULL,
        added_by TEXT NOT NULL DEFAULT '',
        created_at_ms INTEGER NOT NULL,
        PRIMARY KEY (guild_id, target_kind, target_id, scope)
    );"#,
    "CREATE INDEX IF NOT EXISTS idx_whitelist_guild ON whitelist_entries(guild_id);",
    r#"CREATE TABLE IF NOT EXISTS restricted_members (
        guild_id TEXT NOT NULL,
        user_id TEXT NOT NULL,
        kind TEXT NOT NULL,
        saved_roles_json TEXT NOT NULL DEFAULT '[]',
        overwritten_channel_ids_json TEXT NOT NULL DEFAULT '[]',
        moderator_id TEXT NOT NULL DEFAULT '',
        reason TEXT NOT NULL DEFAULT '',
        created_at_ms INTEGER NOT NULL,
        PRIMARY KEY (guild_id, user_id, kind)
    );"#,
    r#"CREATE TABLE IF NOT EXISTS rule_escalation_points (
        guild_id TEXT NOT NULL,
        rule_number INTEGER NOT NULL,
        points INTEGER NOT NULL,
        PRIMARY KEY (guild_id, rule_number)
    );"#,
    r#"CREATE TABLE IF NOT EXISTS escalation_tiers (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        guild_id TEXT NOT NULL,
        threshold_points INTEGER NOT NULL,
        action TEXT NOT NULL,
        duration_secs INTEGER NOT NULL DEFAULT 0,
        rule_number INTEGER
    );"#,
    "CREATE UNIQUE INDEX IF NOT EXISTS idx_escalation_tier_unique ON escalation_tiers(guild_id, threshold_points);",
    r#"CREATE TABLE IF NOT EXISTS user_escalation_points (
        guild_id TEXT NOT NULL,
        user_id TEXT NOT NULL,
        points INTEGER NOT NULL DEFAULT 0,
        updated_at_ms INTEGER NOT NULL,
        PRIMARY KEY (guild_id, user_id)
    );"#,
    r#"CREATE TABLE IF NOT EXISTS pending_confirmations (
        token_id TEXT PRIMARY KEY,
        guild_id TEXT NOT NULL,
        user_id TEXT NOT NULL,
        action_kind TEXT NOT NULL,
        payload_json TEXT NOT NULL,
        expires_at_ms INTEGER NOT NULL,
        consumed INTEGER NOT NULL DEFAULT 0,
        created_at_ms INTEGER NOT NULL
    );"#,
    "CREATE INDEX IF NOT EXISTS idx_pending_conf_expires ON pending_confirmations(expires_at_ms);",
    r#"CREATE TABLE IF NOT EXISTS snapshot_quotas (
        guild_id TEXT PRIMARY KEY,
        hourly_quota INTEGER NOT NULL DEFAULT 10,
        daily_quota INTEGER NOT NULL DEFAULT 3,
        weekly_quota INTEGER NOT NULL DEFAULT 2,
        yearly_quota INTEGER NOT NULL DEFAULT 2
    );"#,
    r#"CREATE TABLE IF NOT EXISTS snapshots (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        guild_id TEXT NOT NULL,
        period TEXT NOT NULL,
        label TEXT NOT NULL DEFAULT '',
        created_by TEXT NOT NULL DEFAULT '',
        data_json TEXT NOT NULL,
        role_count INTEGER NOT NULL DEFAULT 0,
        channel_count INTEGER NOT NULL DEFAULT 0,
        created_at_ms INTEGER NOT NULL
    );"#,
    "CREATE INDEX IF NOT EXISTS idx_snapshots_guild_period_created ON snapshots(guild_id, period, created_at_ms DESC, id DESC);",
    "CREATE INDEX IF NOT EXISTS idx_snapshots_guild_created ON snapshots(guild_id, created_at_ms ASC, id ASC);",
    r#"CREATE TABLE IF NOT EXISTS ticket_categories (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        guild_id TEXT NOT NULL,
        slug TEXT NOT NULL,
        name TEXT NOT NULL,
        description TEXT NOT NULL DEFAULT '',
        staff_role_ids_json TEXT NOT NULL DEFAULT '[]',
        log_channel_id TEXT NOT NULL DEFAULT '',
        parent_category_id TEXT NOT NULL DEFAULT '',
        questions_json TEXT NOT NULL DEFAULT '[]',
        enabled INTEGER NOT NULL DEFAULT 1,
        created_at_ms INTEGER NOT NULL
    );"#,
    "CREATE UNIQUE INDEX IF NOT EXISTS idx_ticket_categories_slug ON ticket_categories(guild_id, slug);",
    r#"CREATE TABLE IF NOT EXISTS ticket_counters (
        guild_id TEXT PRIMARY KEY,
        last_number INTEGER NOT NULL DEFAULT 0
    );"#,
    r#"CREATE TABLE IF NOT EXISTS tickets (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        guild_id TEXT NOT NULL,
        ticket_number INTEGER NOT NULL,
        category_id INTEGER NOT NULL,
        channel_id TEXT NOT NULL,
        opener_id TEXT NOT NULL,
        status TEXT NOT NULL DEFAULT 'open',
        form_answers_json TEXT NOT NULL DEFAULT '[]',
        claimed_by TEXT NOT NULL DEFAULT '',
        closed_by TEXT NOT NULL DEFAULT '',
        transcript TEXT NOT NULL DEFAULT '',
        created_at_ms INTEGER NOT NULL,
        closed_at_ms INTEGER
    );"#,
    "CREATE INDEX IF NOT EXISTS idx_tickets_guild_status ON tickets(guild_id, status);",
    "CREATE INDEX IF NOT EXISTS idx_tickets_channel ON tickets(channel_id);",
    r#"CREATE TABLE IF NOT EXISTS feedback (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        target TEXT NOT NULL,
        guild_id TEXT NOT NULL DEFAULT '',
        user_id TEXT NOT NULL,
        username TEXT NOT NULL DEFAULT '',
        subject TEXT NOT NULL DEFAULT '',
        content TEXT NOT NULL,
        created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP
    );"#,
    "CREATE INDEX IF NOT EXISTS idx_feedback_target_guild ON feedback (target, guild_id, id DESC);",
    r#"CREATE TABLE IF NOT EXISTS interaction_counters (
        actor_id TEXT NOT NULL,
        target_id TEXT NOT NULL,
        action TEXT NOT NULL,
        count INTEGER NOT NULL DEFAULT 0,
        updated_at_ms INTEGER NOT NULL,
        PRIMARY KEY (actor_id, target_id, action)
    );"#,
    "CREATE INDEX IF NOT EXISTS idx_interaction_counters_actor ON interaction_counters(actor_id);",
    "CREATE INDEX IF NOT EXISTS idx_interaction_counters_target ON interaction_counters(target_id);",
    r#"CREATE TABLE IF NOT EXISTS marriages (
        user_a TEXT NOT NULL,
        user_b TEXT NOT NULL,
        married_at_ms INTEGER NOT NULL,
        ring TEXT NOT NULL DEFAULT 'Gold Ring',
        PRIMARY KEY (user_a, user_b)
    );"#,
    "CREATE INDEX IF NOT EXISTS idx_marriages_user_a ON marriages(user_a);",
    "CREATE INDEX IF NOT EXISTS idx_marriages_user_b ON marriages(user_b);",
    r#"CREATE TABLE IF NOT EXISTS marriage_proposals (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        proposer_id TEXT NOT NULL,
        target_id TEXT NOT NULL,
        ring TEXT NOT NULL DEFAULT 'Gold Ring',
        status TEXT NOT NULL DEFAULT 'pending',
        created_at_ms INTEGER NOT NULL
    );"#,
    r#"CREATE TABLE IF NOT EXISTS adoptions (
        parent_id TEXT NOT NULL,
        child_id TEXT NOT NULL,
        adopted_at_ms INTEGER NOT NULL,
        PRIMARY KEY (parent_id, child_id)
    );"#,
    "CREATE INDEX IF NOT EXISTS idx_adoptions_child ON adoptions(child_id);",
    r#"CREATE TABLE IF NOT EXISTS confession_settings (
        guild_id TEXT PRIMARY KEY,
        channel_id TEXT NOT NULL DEFAULT '',
        approval_channel_id TEXT NOT NULL DEFAULT '',
        require_approval INTEGER NOT NULL DEFAULT 0,
        allow_replies INTEGER NOT NULL DEFAULT 1,
        next_number INTEGER NOT NULL DEFAULT 1
    );"#,
    r#"CREATE TABLE IF NOT EXISTS confessions (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        guild_id TEXT NOT NULL,
        confession_number INTEGER NOT NULL,
        author_id TEXT NOT NULL,
        content TEXT NOT NULL,
        status TEXT NOT NULL DEFAULT 'pending',
        message_id TEXT NOT NULL DEFAULT '',
        thread_id TEXT NOT NULL DEFAULT '',
        reviewer_id TEXT NOT NULL DEFAULT '',
        created_at_ms INTEGER NOT NULL
    );"#,
    "CREATE INDEX IF NOT EXISTS idx_confessions_guild_number ON confessions(guild_id, confession_number);",
    r#"CREATE TABLE IF NOT EXISTS fun_game_stats (
        user_id TEXT NOT NULL,
        game TEXT NOT NULL,
        wins INTEGER NOT NULL DEFAULT 0,
        losses INTEGER NOT NULL DEFAULT 0,
        draws INTEGER NOT NULL DEFAULT 0,
        points INTEGER NOT NULL DEFAULT 0,
        streak INTEGER NOT NULL DEFAULT 0,
        best_streak INTEGER NOT NULL DEFAULT 0,
        updated_at_ms INTEGER NOT NULL,
        PRIMARY KEY (user_id, game)
    );"#,
    r#"CREATE TABLE IF NOT EXISTS temp_voice_settings (
        guild_id TEXT PRIMARY KEY,
        enabled INTEGER NOT NULL DEFAULT 0,
        creator_channel_id TEXT NOT NULL DEFAULT '',
        category_id TEXT NOT NULL DEFAULT '',
        interface_channel_id TEXT NOT NULL DEFAULT '',
        interface_message_id TEXT NOT NULL DEFAULT '',
        name_template TEXT NOT NULL DEFAULT '{user}''s Room',
        default_user_limit INTEGER NOT NULL DEFAULT 0,
        default_bitrate_kbps INTEGER NOT NULL DEFAULT 64
    );"#,
    r#"CREATE TABLE IF NOT EXISTS temp_voice_channels (
        channel_id TEXT PRIMARY KEY,
        guild_id TEXT NOT NULL,
        owner_id TEXT NOT NULL,
        locked INTEGER NOT NULL DEFAULT 0,
        hidden INTEGER NOT NULL DEFAULT 0,
        user_limit INTEGER NOT NULL DEFAULT 0,
        bitrate_kbps INTEGER NOT NULL DEFAULT 64,
        created_at_ms INTEGER NOT NULL
    );"#,
    "CREATE INDEX IF NOT EXISTS idx_temp_voice_channels_guild_owner ON temp_voice_channels(guild_id, owner_id);",
    r#"CREATE TABLE IF NOT EXISTS button_role_panels (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        guild_id TEXT NOT NULL,
        slug TEXT NOT NULL,
        title TEXT NOT NULL,
        description TEXT NOT NULL DEFAULT '',
        color_hex TEXT NOT NULL DEFAULT '',
        channel_id TEXT NOT NULL DEFAULT '',
        message_id TEXT NOT NULL DEFAULT '',
        created_by TEXT NOT NULL DEFAULT '',
        created_at_ms INTEGER NOT NULL,
        updated_at_ms INTEGER NOT NULL
    );"#,
    "CREATE UNIQUE INDEX IF NOT EXISTS idx_button_role_panels_slug ON button_role_panels(guild_id, slug);",
    "CREATE INDEX IF NOT EXISTS idx_button_role_panels_guild ON button_role_panels(guild_id, id ASC);",
    r#"CREATE TABLE IF NOT EXISTS button_role_items (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        panel_id INTEGER NOT NULL,
        guild_id TEXT NOT NULL,
        role_id TEXT NOT NULL,
        label TEXT NOT NULL,
        style TEXT NOT NULL DEFAULT 'primary',
        sort_order INTEGER NOT NULL DEFAULT 0,
        created_at_ms INTEGER NOT NULL,
        FOREIGN KEY (panel_id) REFERENCES button_role_panels(id) ON DELETE CASCADE
    );"#,
    "CREATE UNIQUE INDEX IF NOT EXISTS idx_button_role_items_panel_role ON button_role_items(panel_id, role_id);",
    "CREATE INDEX IF NOT EXISTS idx_button_role_items_panel_sort ON button_role_items(panel_id, sort_order ASC, id ASC);",
    r#"CREATE TABLE IF NOT EXISTS role_links (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        guild_id TEXT NOT NULL,
        source_role_id TEXT NOT NULL,
        target_role_id TEXT NOT NULL,
        sync_remove INTEGER NOT NULL DEFAULT 1,
        created_at_ms INTEGER NOT NULL
    );"#,
    "CREATE UNIQUE INDEX IF NOT EXISTS idx_role_links_unique ON role_links(guild_id, source_role_id, target_role_id);",
    "CREATE INDEX IF NOT EXISTS idx_role_links_source ON role_links(guild_id, source_role_id);",
    "CREATE INDEX IF NOT EXISTS idx_role_links_target ON role_links(guild_id, target_role_id);",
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn open_with_config_validates_sync_and_runs_async_calls() {
        let invalid = SqliteDb::open_with_config(":memory:", 5000, "BOGUS");
        assert!(matches!(invalid, Err(StoreError::Validation(_))));

        let db = SqliteDb::open_with_config(":memory:", 2500, "full").expect("open_with_config");
        db.migrate().expect("migrate");

        db.call_mut(|conn| {
            conn.execute(
                "INSERT INTO guild_settings (guild_id) VALUES ('g-async')",
                [],
            )?;
            Ok(())
        })
        .await
        .expect("call_mut insert");

        let count: i64 = db
            .call(|conn| {
                let c: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM guild_settings WHERE guild_id = 'g-async'",
                    [],
                    |r| r.get(0),
                )?;
                Ok(c)
            })
            .await
            .expect("call select");
        assert_eq!(count, 1);
    }
}
