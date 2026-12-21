use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::RwLock;

use rusqlite::{params, OptionalExtension, ToSql};
use serde::{Deserialize, Serialize};

use super::{parse_json_or_warn, SqliteDb, StoreError};

pub const DEFAULT_ALLOWED_EXTENSIONS: &[&str] = &[".png", ".jpg", ".jpeg", ".webp", ".gif"];

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LockdownChannelState {
    pub channel_id: String,
    pub had_overwrite: bool,
    pub allow: u64,
    pub deny: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SecuritySettings {
    pub guild_id: String,
    pub security_log_channel_id: String,

    // Honeypot (R2)
    pub honeypot_enabled: bool,
    pub honeypot_channel_id: String,
    pub honeypot_action: String, // 'kick' | 'rule_ban' | 'quarantine'
    pub honeypot_rule_number: Option<i64>,
    pub honeypot_delete_days: i64,

    // Phishing & Masked Link Filter (R2)
    pub link_filter_enabled: bool,
    pub phishing_block_enabled: bool,
    pub masked_link_block_enabled: bool,
    pub malicious_url_ext_block_enabled: bool,
    pub link_action: String, // 'delete_only' | 'delete_warn' | 'delete_timeout' | 'delete_quarantine' | 'escalation'
    pub custom_blocked_domains: Vec<String>,
    pub custom_allowed_domains: Vec<String>,

    // File Extension Allowlist Filter (R2)
    pub file_filter_enabled: bool,
    pub allowed_extensions: Vec<String>,
    pub file_action: String,

    // Anti-Raid & New Account Filter (R2, default OFF!)
    pub anti_raid_enabled: bool,
    pub min_account_age_days: i64,
    pub join_rate_limit: i64,
    pub join_rate_window_secs: i64,
    pub anti_raid_action: String, // 'quarantine' | 'timeout' | 'kick' | 'lockdown'
    pub anti_raid_timeout_secs: i64,
    pub lockdown_active: bool,
    pub lockdown_channel_states: Vec<LockdownChannelState>,

    // Anti-Nuke & Webhook Protection (R3)
    pub anti_nuke_enabled: bool,
    pub webhook_protection_enabled: bool,
    pub webhook_spam_mention_limit: i64,
    pub webhook_spam_msg_limit: i64,
    pub webhook_spam_window_secs: i64,
    pub channel_delete_limit: i64,
    pub channel_delete_window_secs: i64,
    pub role_delete_limit: i64,
    pub role_delete_window_secs: i64,
    pub ban_limit: i64,
    pub ban_window_secs: i64,
    pub kick_limit: i64,
    pub kick_window_secs: i64,
    pub anti_nuke_auto_restore: bool,

    // Quarantine & Jail (R3)
    pub quarantine_role_id: String,
    pub quarantine_channel_ids: Vec<String>,
    pub jail_role_id: String,
    pub jail_channel_ids: Vec<String>,

    // Escalation (R3)
    pub escalation_enabled: bool,
    pub escalation_decay_per_day: i64,
    pub default_filter_rule_number: Option<i64>,
}

impl Default for SecuritySettings {
    fn default() -> Self {
        Self::default_for("")
    }
}

impl SecuritySettings {
    pub fn default_for(guild_id: impl Into<String>) -> Self {
        Self {
            guild_id: guild_id.into(),
            security_log_channel_id: String::new(),
            honeypot_enabled: false,
            honeypot_channel_id: String::new(),
            honeypot_action: "quarantine".to_string(),
            honeypot_rule_number: None,
            honeypot_delete_days: 1,
            link_filter_enabled: false,
            phishing_block_enabled: true,
            masked_link_block_enabled: true,
            malicious_url_ext_block_enabled: true,
            link_action: "delete_warn".to_string(),
            custom_blocked_domains: Vec::new(),
            custom_allowed_domains: Vec::new(),
            file_filter_enabled: false,
            allowed_extensions: DEFAULT_ALLOWED_EXTENSIONS
                .iter()
                .map(|s| (*s).to_string())
                .collect(),
            file_action: "delete_warn".to_string(),
            anti_raid_enabled: false,
            min_account_age_days: 14,
            join_rate_limit: 10,
            join_rate_window_secs: 60,
            anti_raid_action: "quarantine".to_string(),
            anti_raid_timeout_secs: 3600,
            lockdown_active: false,
            lockdown_channel_states: Vec::new(),
            anti_nuke_enabled: false,
            webhook_protection_enabled: true,
            webhook_spam_mention_limit: 3,
            webhook_spam_msg_limit: 5,
            webhook_spam_window_secs: 10,
            channel_delete_limit: 3,
            channel_delete_window_secs: 10,
            role_delete_limit: 3,
            role_delete_window_secs: 10,
            ban_limit: 5,
            ban_window_secs: 10,
            kick_limit: 5,
            kick_window_secs: 10,
            anti_nuke_auto_restore: true,
            quarantine_role_id: String::new(),
            quarantine_channel_ids: Vec::new(),
            jail_role_id: String::new(),
            jail_channel_ids: Vec::new(),
            escalation_enabled: false,
            escalation_decay_per_day: 0,
            default_filter_rule_number: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BypassTargetKind {
    Role,
    Channel,
    User,
}

impl BypassTargetKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Role => "role",
            Self::Channel => "channel",
            Self::User => "user",
        }
    }

    pub fn from_str_opt(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "role" => Some(Self::Role),
            "channel" => Some(Self::Channel),
            "user" => Some(Self::User),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BypassScope {
    All,
    FileFilter,
    LinkFilter,
    Honeypot,
    AntiRaid,
    AntiNuke,
    Webhook,
}

impl BypassScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::FileFilter => "file_filter",
            Self::LinkFilter => "link_filter",
            Self::Honeypot => "honeypot",
            Self::AntiRaid => "anti_raid",
            Self::AntiNuke => "anti_nuke",
            Self::Webhook => "webhook",
        }
    }

    pub fn from_str_opt(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "all" => Some(Self::All),
            "file_filter" => Some(Self::FileFilter),
            "link_filter" => Some(Self::LinkFilter),
            "honeypot" => Some(Self::Honeypot),
            "anti_raid" => Some(Self::AntiRaid),
            "anti_nuke" => Some(Self::AntiNuke),
            "webhook" => Some(Self::Webhook),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WhitelistEntry {
    pub guild_id: String,
    pub target_kind: String,
    pub target_id: String,
    pub scope: String,
    pub added_by: String,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestrictedKind {
    Quarantine,
    Jail,
}

impl RestrictedKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Quarantine => "quarantine",
            Self::Jail => "jail",
        }
    }

    pub fn from_str_opt(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "quarantine" => Some(Self::Quarantine),
            "jail" => Some(Self::Jail),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RestrictedMember {
    pub guild_id: String,
    pub user_id: String,
    pub kind: String,
    pub saved_roles: Vec<String>,
    pub overwritten_channel_ids: Vec<String>,
    pub moderator_id: String,
    pub reason: String,
    pub created_at_ms: i64,
}

#[derive(Debug)]
pub struct SecurityRepo {
    db: SqliteDb,
    cache: RwLock<HashMap<String, SecuritySettings>>,
    write_gen: AtomicU64,
}

impl SecurityRepo {
    pub fn new(db: SqliteDb) -> Self {
        Self {
            db,
            cache: RwLock::new(HashMap::new()),
            write_gen: AtomicU64::new(0),
        }
    }

    pub async fn get_settings(&self, guild_id: &str) -> Result<SecuritySettings, StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "security repo get_settings: guild_id is required".to_string(),
            ));
        }

        {
            let guard = self.cache.read().unwrap_or_else(|e| e.into_inner());
            if let Some(cached) = guard.get(guild_id) {
                return Ok(cached.clone());
            }
        }

        const QUERY: &str = r#"
            SELECT
                guild_id, security_log_channel_id,
                honeypot_enabled, honeypot_channel_id, honeypot_action, honeypot_rule_number, honeypot_delete_days,
                link_filter_enabled, phishing_block_enabled, masked_link_block_enabled, malicious_url_ext_block_enabled,
                link_action, custom_blocked_domains_json, custom_allowed_domains_json,
                file_filter_enabled, allowed_extensions_json, file_action,
                anti_raid_enabled, min_account_age_days, join_rate_limit, join_rate_window_secs,
                anti_raid_action, anti_raid_timeout_secs, lockdown_active, lockdown_channel_states_json,
                anti_nuke_enabled, webhook_protection_enabled, webhook_spam_mention_limit, webhook_spam_msg_limit,
                webhook_spam_window_secs, channel_delete_limit, channel_delete_window_secs,
                role_delete_limit, role_delete_window_secs, ban_limit, ban_window_secs,
                kick_limit, kick_window_secs, anti_nuke_auto_restore,
                quarantine_role_id, quarantine_channel_ids_json, jail_role_id, jail_channel_ids_json,
                escalation_enabled, escalation_decay_per_day, default_filter_rule_number
            FROM security_settings
            WHERE guild_id = ?1
        "#;

        let gen_before = self.write_gen.load(Ordering::Acquire);
        let gid = guild_id.to_string();
        let settings = self
            .db
            .call(move |conn| {
                let row = conn
                    .query_row(QUERY, [&gid], |row| {
                        let blocked_json: String = row.get(12)?;
                        let allowed_json: String = row.get(13)?;
                        let exts_json: String = row.get(15)?;
                        let lockdown_json: String = row.get(24)?;
                        let q_ch_json: String = row.get(40)?;
                        let j_ch_json: String = row.get(42)?;

                        Ok(SecuritySettings {
                            guild_id: row.get(0)?,
                            security_log_channel_id: row.get(1)?,
                            honeypot_enabled: row.get::<_, i64>(2)? != 0,
                            honeypot_channel_id: row.get(3)?,
                            honeypot_action: row.get(4)?,
                            honeypot_rule_number: row.get(5)?,
                            honeypot_delete_days: row.get(6)?,
                            link_filter_enabled: row.get::<_, i64>(7)? != 0,
                            phishing_block_enabled: row.get::<_, i64>(8)? != 0,
                            masked_link_block_enabled: row.get::<_, i64>(9)? != 0,
                            malicious_url_ext_block_enabled: row.get::<_, i64>(10)? != 0,
                            link_action: row.get(11)?,
                            custom_blocked_domains: parse_json_or_warn(
                                "security_settings",
                                "custom_blocked_domains",
                                &blocked_json,
                                Vec::new,
                            ),
                            custom_allowed_domains: parse_json_or_warn(
                                "security_settings",
                                "custom_allowed_domains",
                                &allowed_json,
                                Vec::new,
                            ),
                            file_filter_enabled: row.get::<_, i64>(14)? != 0,
                            allowed_extensions: parse_json_or_warn(
                                "security_settings",
                                "allowed_extensions",
                                &exts_json,
                                || {
                                    DEFAULT_ALLOWED_EXTENSIONS
                                        .iter()
                                        .map(|s| (*s).to_string())
                                        .collect()
                                },
                            ),
                            file_action: row.get(16)?,
                            anti_raid_enabled: row.get::<_, i64>(17)? != 0,
                            min_account_age_days: row.get(18)?,
                            join_rate_limit: row.get(19)?,
                            join_rate_window_secs: row.get(20)?,
                            anti_raid_action: row.get(21)?,
                            anti_raid_timeout_secs: row.get(22)?,
                            lockdown_active: row.get::<_, i64>(23)? != 0,
                            lockdown_channel_states: parse_json_or_warn(
                                "security_settings",
                                "lockdown_channel_states",
                                &lockdown_json,
                                Vec::new,
                            ),
                            anti_nuke_enabled: row.get::<_, i64>(25)? != 0,
                            webhook_protection_enabled: row.get::<_, i64>(26)? != 0,
                            webhook_spam_mention_limit: row.get(27)?,
                            webhook_spam_msg_limit: row.get(28)?,
                            webhook_spam_window_secs: row.get(29)?,
                            channel_delete_limit: row.get(30)?,
                            channel_delete_window_secs: row.get(31)?,
                            role_delete_limit: row.get(32)?,
                            role_delete_window_secs: row.get(33)?,
                            ban_limit: row.get(34)?,
                            ban_window_secs: row.get(35)?,
                            kick_limit: row.get(36)?,
                            kick_window_secs: row.get(37)?,
                            anti_nuke_auto_restore: row.get::<_, i64>(38)? != 0,
                            quarantine_role_id: row.get(39)?,
                            quarantine_channel_ids: parse_json_or_warn(
                                "security_settings",
                                "quarantine_channel_ids",
                                &q_ch_json,
                                Vec::new,
                            ),
                            jail_role_id: row.get(41)?,
                            jail_channel_ids: parse_json_or_warn(
                                "security_settings",
                                "jail_channel_ids",
                                &j_ch_json,
                                Vec::new,
                            ),
                            escalation_enabled: row.get::<_, i64>(43)? != 0,
                            escalation_decay_per_day: row.get(44)?,
                            default_filter_rule_number: row.get(45)?,
                        })
                    })
                    .optional()?;

                Ok(row.unwrap_or_else(|| SecuritySettings::default_for(gid)))
            })
            .await?;

        {
            let mut guard = self.cache.write().unwrap_or_else(|e| e.into_inner());
            if self.write_gen.load(Ordering::Acquire) == gen_before && !guard.contains_key(guild_id)
            {
                guard.insert(guild_id.to_string(), settings.clone());
            }
        }

        Ok(settings)
    }

    pub async fn upsert_settings(&self, settings: SecuritySettings) -> Result<(), StoreError> {
        if settings.guild_id.is_empty() {
            return Err(StoreError::Validation(
                "security repo upsert_settings: guild_id is required".to_string(),
            ));
        }

        let blocked_json = serde_json::to_string(&settings.custom_blocked_domains)
            .map_err(|e| StoreError::Validation(e.to_string()))?;
        let allowed_json = serde_json::to_string(&settings.custom_allowed_domains)
            .map_err(|e| StoreError::Validation(e.to_string()))?;
        let exts_json = serde_json::to_string(&settings.allowed_extensions)
            .map_err(|e| StoreError::Validation(e.to_string()))?;
        let lockdown_json = serde_json::to_string(&settings.lockdown_channel_states)
            .map_err(|e| StoreError::Validation(e.to_string()))?;
        let q_ch_json = serde_json::to_string(&settings.quarantine_channel_ids)
            .map_err(|e| StoreError::Validation(e.to_string()))?;
        let j_ch_json = serde_json::to_string(&settings.jail_channel_ids)
            .map_err(|e| StoreError::Validation(e.to_string()))?;

        const QUERY: &str = r#"
            INSERT INTO security_settings (
                guild_id, security_log_channel_id,
                honeypot_enabled, honeypot_channel_id, honeypot_action, honeypot_rule_number, honeypot_delete_days,
                link_filter_enabled, phishing_block_enabled, masked_link_block_enabled, malicious_url_ext_block_enabled,
                link_action, custom_blocked_domains_json, custom_allowed_domains_json,
                file_filter_enabled, allowed_extensions_json, file_action,
                anti_raid_enabled, min_account_age_days, join_rate_limit, join_rate_window_secs,
                anti_raid_action, anti_raid_timeout_secs, lockdown_active, lockdown_channel_states_json,
                anti_nuke_enabled, webhook_protection_enabled, webhook_spam_mention_limit, webhook_spam_msg_limit,
                webhook_spam_window_secs, channel_delete_limit, channel_delete_window_secs,
                role_delete_limit, role_delete_window_secs, ban_limit, ban_window_secs,
                kick_limit, kick_window_secs, anti_nuke_auto_restore,
                quarantine_role_id, quarantine_channel_ids_json, jail_role_id, jail_channel_ids_json,
                escalation_enabled, escalation_decay_per_day, default_filter_rule_number
            ) VALUES (
                ?1, ?2,
                ?3, ?4, ?5, ?6, ?7,
                ?8, ?9, ?10, ?11,
                ?12, ?13, ?14,
                ?15, ?16, ?17,
                ?18, ?19, ?20, ?21,
                ?22, ?23, ?24, ?25,
                ?26, ?27, ?28, ?29,
                ?30, ?31, ?32,
                ?33, ?34, ?35, ?36,
                ?37, ?38, ?39,
                ?40, ?41, ?42, ?43,
                ?44, ?45, ?46
            )
            ON CONFLICT(guild_id) DO UPDATE SET
                security_log_channel_id = excluded.security_log_channel_id,
                honeypot_enabled = excluded.honeypot_enabled,
                honeypot_channel_id = excluded.honeypot_channel_id,
                honeypot_action = excluded.honeypot_action,
                honeypot_rule_number = excluded.honeypot_rule_number,
                honeypot_delete_days = excluded.honeypot_delete_days,
                link_filter_enabled = excluded.link_filter_enabled,
                phishing_block_enabled = excluded.phishing_block_enabled,
                masked_link_block_enabled = excluded.masked_link_block_enabled,
                malicious_url_ext_block_enabled = excluded.malicious_url_ext_block_enabled,
                link_action = excluded.link_action,
                custom_blocked_domains_json = excluded.custom_blocked_domains_json,
                custom_allowed_domains_json = excluded.custom_allowed_domains_json,
                file_filter_enabled = excluded.file_filter_enabled,
                allowed_extensions_json = excluded.allowed_extensions_json,
                file_action = excluded.file_action,
                anti_raid_enabled = excluded.anti_raid_enabled,
                min_account_age_days = excluded.min_account_age_days,
                join_rate_limit = excluded.join_rate_limit,
                join_rate_window_secs = excluded.join_rate_window_secs,
                anti_raid_action = excluded.anti_raid_action,
                anti_raid_timeout_secs = excluded.anti_raid_timeout_secs,
                lockdown_active = excluded.lockdown_active,
                lockdown_channel_states_json = excluded.lockdown_channel_states_json,
                anti_nuke_enabled = excluded.anti_nuke_enabled,
                webhook_protection_enabled = excluded.webhook_protection_enabled,
                webhook_spam_mention_limit = excluded.webhook_spam_mention_limit,
                webhook_spam_msg_limit = excluded.webhook_spam_msg_limit,
                webhook_spam_window_secs = excluded.webhook_spam_window_secs,
                channel_delete_limit = excluded.channel_delete_limit,
                channel_delete_window_secs = excluded.channel_delete_window_secs,
                role_delete_limit = excluded.role_delete_limit,
                role_delete_window_secs = excluded.role_delete_window_secs,
                ban_limit = excluded.ban_limit,
                ban_window_secs = excluded.ban_window_secs,
                kick_limit = excluded.kick_limit,
                kick_window_secs = excluded.kick_window_secs,
                anti_nuke_auto_restore = excluded.anti_nuke_auto_restore,
                quarantine_role_id = excluded.quarantine_role_id,
                quarantine_channel_ids_json = excluded.quarantine_channel_ids_json,
                jail_role_id = excluded.jail_role_id,
                jail_channel_ids_json = excluded.jail_channel_ids_json,
                escalation_enabled = excluded.escalation_enabled,
                escalation_decay_per_day = excluded.escalation_decay_per_day,
                default_filter_rule_number = excluded.default_filter_rule_number
        "#;

        let db_settings = settings.clone();
        self.db
            .call_mut(move |conn| {
                conn.execute(
                    QUERY,
                    params![
                        db_settings.guild_id,
                        db_settings.security_log_channel_id,
                        bool_to_int(db_settings.honeypot_enabled),
                        db_settings.honeypot_channel_id,
                        db_settings.honeypot_action,
                        db_settings.honeypot_rule_number,
                        db_settings.honeypot_delete_days,
                        bool_to_int(db_settings.link_filter_enabled),
                        bool_to_int(db_settings.phishing_block_enabled),
                        bool_to_int(db_settings.masked_link_block_enabled),
                        bool_to_int(db_settings.malicious_url_ext_block_enabled),
                        db_settings.link_action,
                        blocked_json,
                        allowed_json,
                        bool_to_int(db_settings.file_filter_enabled),
                        exts_json,
                        db_settings.file_action,
                        bool_to_int(db_settings.anti_raid_enabled),
                        db_settings.min_account_age_days,
                        db_settings.join_rate_limit,
                        db_settings.join_rate_window_secs,
                        db_settings.anti_raid_action,
                        db_settings.anti_raid_timeout_secs,
                        bool_to_int(db_settings.lockdown_active),
                        lockdown_json,
                        bool_to_int(db_settings.anti_nuke_enabled),
                        bool_to_int(db_settings.webhook_protection_enabled),
                        db_settings.webhook_spam_mention_limit,
                        db_settings.webhook_spam_msg_limit,
                        db_settings.webhook_spam_window_secs,
                        db_settings.channel_delete_limit,
                        db_settings.channel_delete_window_secs,
                        db_settings.role_delete_limit,
                        db_settings.role_delete_window_secs,
                        db_settings.ban_limit,
                        db_settings.ban_window_secs,
                        db_settings.kick_limit,
                        db_settings.kick_window_secs,
                        bool_to_int(db_settings.anti_nuke_auto_restore),
                        db_settings.quarantine_role_id,
                        q_ch_json,
                        db_settings.jail_role_id,
                        j_ch_json,
                        bool_to_int(db_settings.escalation_enabled),
                        db_settings.escalation_decay_per_day,
                        db_settings.default_filter_rule_number,
                    ],
                )?;
                Ok(())
            })
            .await?;

        {
            let mut guard = self.cache.write().unwrap_or_else(|e| e.into_inner());
            self.write_gen.fetch_add(1, Ordering::Release);
            guard.remove(&settings.guild_id);
        }

        Ok(())
    }

    pub async fn add_whitelist(&self, entry: WhitelistEntry) -> Result<(), StoreError> {
        if entry.guild_id.is_empty()
            || entry.target_kind.is_empty()
            || entry.target_id.is_empty()
            || entry.scope.is_empty()
        {
            return Err(StoreError::Validation(
                "add_whitelist: guild_id, target_kind, target_id, and scope are required"
                    .to_string(),
            ));
        }

        const QUERY: &str = r#"
            INSERT INTO whitelist_entries (guild_id, target_kind, target_id, scope, added_by, created_at_ms)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(guild_id, target_kind, target_id, scope) DO UPDATE SET
                added_by = excluded.added_by,
                created_at_ms = excluded.created_at_ms
        "#;

        self.db
            .call_mut(move |conn| {
                conn.execute(
                    QUERY,
                    params![
                        entry.guild_id,
                        entry.target_kind,
                        entry.target_id,
                        entry.scope,
                        entry.added_by,
                        entry.created_at_ms,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn remove_whitelist(
        &self,
        guild_id: &str,
        target_kind: &str,
        target_id: &str,
        scope: &str,
    ) -> Result<bool, StoreError> {
        if guild_id.is_empty() || target_kind.is_empty() || target_id.is_empty() || scope.is_empty()
        {
            return Err(StoreError::Validation(
                "remove_whitelist: guild_id, target_kind, target_id, and scope are required"
                    .to_string(),
            ));
        }

        const QUERY: &str = r#"
            DELETE FROM whitelist_entries
            WHERE guild_id = ?1 AND target_kind = ?2 AND target_id = ?3 AND scope = ?4
        "#;

        let gid = guild_id.to_string();
        let kind = target_kind.to_string();
        let tid = target_id.to_string();
        let sc = scope.to_string();
        self.db
            .call_mut(move |conn| {
                let changed = conn.execute(QUERY, params![gid, kind, tid, sc])?;
                Ok(changed > 0)
            })
            .await
    }

    pub async fn list_whitelist(&self, guild_id: &str) -> Result<Vec<WhitelistEntry>, StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "list_whitelist: guild_id is required".to_string(),
            ));
        }

        const QUERY: &str = r#"
            SELECT guild_id, target_kind, target_id, scope, added_by, created_at_ms
            FROM whitelist_entries
            WHERE guild_id = ?1
            ORDER BY target_kind ASC, scope ASC, target_id ASC
        "#;

        let gid = guild_id.to_string();
        self.db
            .call(move |conn| {
                let mut stmt = conn.prepare(QUERY)?;
                let mut rows = stmt.query([gid])?;
                let mut out = Vec::new();
                while let Some(row) = rows.next()? {
                    out.push(WhitelistEntry {
                        guild_id: row.get(0)?,
                        target_kind: row.get(1)?,
                        target_id: row.get(2)?,
                        scope: row.get(3)?,
                        added_by: row.get(4)?,
                        created_at_ms: row.get(5)?,
                    });
                }
                Ok(out)
            })
            .await
    }

    pub async fn is_bypassed(
        &self,
        guild_id: &str,
        channel_id: &str,
        user_id: &str,
        member_roles: &[String],
        scope: &str,
    ) -> Result<bool, StoreError> {
        if guild_id.is_empty() || scope.is_empty() {
            return Ok(false);
        }

        let gid = guild_id.to_string();
        let ch_id = channel_id.to_string();
        let uid = user_id.to_string();
        let roles = member_roles.to_vec();
        let sc = scope.to_string();
        self.db
            .call(move |conn| {
                if !uid.is_empty() {
                    let hit: Option<i64> = conn
                        .query_row(
                            "SELECT 1 FROM whitelist_entries WHERE guild_id = ?1 AND target_kind = 'user' AND target_id = ?2 AND (scope = ?3 OR scope = 'all') LIMIT 1",
                            params![&gid, &uid, &sc],
                            |row| row.get(0),
                        )
                        .optional()?;
                    if hit.is_some() {
                        return Ok(true);
                    }
                }

                if !ch_id.is_empty() {
                    let hit: Option<i64> = conn
                        .query_row(
                            "SELECT 1 FROM whitelist_entries WHERE guild_id = ?1 AND target_kind = 'channel' AND target_id = ?2 AND (scope = ?3 OR scope = 'all') LIMIT 1",
                            params![&gid, &ch_id, &sc],
                            |row| row.get(0),
                        )
                        .optional()?;
                    if hit.is_some() {
                        return Ok(true);
                    }
                }

                if !roles.is_empty() {
                    let placeholders: Vec<&str> = roles.iter().map(|_| "?").collect();
                    let query = format!(
                        "SELECT 1 FROM whitelist_entries WHERE guild_id = ? AND target_kind = 'role' AND (scope = ? OR scope = 'all') AND target_id IN ({}) LIMIT 1",
                        placeholders.join(", ")
                    );
                    let mut sql_params: Vec<&dyn ToSql> = Vec::with_capacity(2 + roles.len());
                    sql_params.push(&gid);
                    sql_params.push(&sc);
                    for rid in &roles {
                        sql_params.push(rid);
                    }
                    let hit: Option<i64> = conn
                        .query_row(&query, sql_params.as_slice(), |row| row.get(0))
                        .optional()?;
                    if hit.is_some() {
                        return Ok(true);
                    }
                }

                Ok(false)
            })
            .await
    }

    pub async fn upsert_restricted(&self, entry: RestrictedMember) -> Result<(), StoreError> {
        if entry.guild_id.is_empty() || entry.user_id.is_empty() || entry.kind.is_empty() {
            return Err(StoreError::Validation(
                "upsert_restricted: guild_id, user_id, and kind are required".to_string(),
            ));
        }

        let roles_json = serde_json::to_string(&entry.saved_roles)
            .map_err(|e| StoreError::Validation(e.to_string()))?;
        let channels_json = serde_json::to_string(&entry.overwritten_channel_ids)
            .map_err(|e| StoreError::Validation(e.to_string()))?;

        const QUERY: &str = r#"
            INSERT INTO restricted_members (
                guild_id, user_id, kind, saved_roles_json, overwritten_channel_ids_json,
                moderator_id, reason, created_at_ms
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
            ON CONFLICT(guild_id, user_id, kind) DO UPDATE SET
                saved_roles_json = excluded.saved_roles_json,
                overwritten_channel_ids_json = excluded.overwritten_channel_ids_json,
                moderator_id = excluded.moderator_id,
                reason = excluded.reason,
                created_at_ms = excluded.created_at_ms
        "#;

        self.db
            .call_mut(move |conn| {
                conn.execute(
                    QUERY,
                    params![
                        entry.guild_id,
                        entry.user_id,
                        entry.kind,
                        roles_json,
                        channels_json,
                        entry.moderator_id,
                        entry.reason,
                        entry.created_at_ms,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn get_restricted(
        &self,
        guild_id: &str,
        user_id: &str,
        kind: &str,
    ) -> Result<Option<RestrictedMember>, StoreError> {
        if guild_id.is_empty() || user_id.is_empty() || kind.is_empty() {
            return Err(StoreError::Validation(
                "get_restricted: guild_id, user_id, and kind are required".to_string(),
            ));
        }

        const QUERY: &str = r#"
            SELECT guild_id, user_id, kind, saved_roles_json, overwritten_channel_ids_json,
                   moderator_id, reason, created_at_ms
            FROM restricted_members
            WHERE guild_id = ?1 AND user_id = ?2 AND kind = ?3
        "#;

        let gid = guild_id.to_string();
        let uid = user_id.to_string();
        let k = kind.to_string();
        self.db
            .call(move |conn| {
                conn.query_row(QUERY, params![gid, uid, k], map_restricted_row)
                    .optional()
                    .map_err(StoreError::from)
            })
            .await
    }

    pub async fn list_restricted_for_user(
        &self,
        guild_id: &str,
        user_id: &str,
    ) -> Result<Vec<RestrictedMember>, StoreError> {
        if guild_id.is_empty() || user_id.is_empty() {
            return Err(StoreError::Validation(
                "list_restricted_for_user: guild_id and user_id are required".to_string(),
            ));
        }

        const QUERY: &str = r#"
            SELECT guild_id, user_id, kind, saved_roles_json, overwritten_channel_ids_json,
                   moderator_id, reason, created_at_ms
            FROM restricted_members
            WHERE guild_id = ?1 AND user_id = ?2
            ORDER BY created_at_ms ASC
        "#;

        let gid = guild_id.to_string();
        let uid = user_id.to_string();
        self.db
            .call(move |conn| {
                let mut stmt = conn.prepare(QUERY)?;
                let mut rows = stmt.query(params![gid, uid])?;
                let mut out = Vec::new();
                while let Some(row) = rows.next()? {
                    out.push(map_restricted_row(row)?);
                }
                Ok(out)
            })
            .await
    }

    pub async fn delete_restricted(
        &self,
        guild_id: &str,
        user_id: &str,
        kind: &str,
    ) -> Result<bool, StoreError> {
        if guild_id.is_empty() || user_id.is_empty() || kind.is_empty() {
            return Err(StoreError::Validation(
                "delete_restricted: guild_id, user_id, and kind are required".to_string(),
            ));
        }

        let gid = guild_id.to_string();
        let uid = user_id.to_string();
        let k = kind.to_string();
        self.db
            .call_mut(move |conn| {
                let changed = conn.execute(
                    "DELETE FROM restricted_members WHERE guild_id = ?1 AND user_id = ?2 AND kind = ?3",
                    params![gid, uid, k],
                )?;
                Ok(changed > 0)
            })
            .await
    }
}

fn map_restricted_row(row: &rusqlite::Row<'_>) -> Result<RestrictedMember, rusqlite::Error> {
    let roles_json: String = row.get(3)?;
    let ch_json: String = row.get(4)?;
    let saved_roles = serde_json::from_str(&roles_json).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(3, rusqlite::types::Type::Text, Box::new(err))
    })?;
    let overwritten_channel_ids = serde_json::from_str(&ch_json).map_err(|err| {
        rusqlite::Error::FromSqlConversionFailure(4, rusqlite::types::Type::Text, Box::new(err))
    })?;
    Ok(RestrictedMember {
        guild_id: row.get(0)?,
        user_id: row.get(1)?,
        kind: row.get(2)?,
        saved_roles,
        overwritten_channel_ids,
        moderator_id: row.get(5)?,
        reason: row.get(6)?,
        created_at_ms: row.get(7)?,
    })
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuleEscalationPoints {
    pub guild_id: String,
    pub rule_number: i64,
    pub points: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EscalationTier {
    pub id: i64,
    pub guild_id: String,
    pub threshold_points: i64,
    pub action: String, // 'warn' | 'timeout' | 'jail' | 'rule_ban'
    pub duration_secs: i64,
    pub rule_number: Option<i64>,
}

#[derive(Debug)]
pub struct EscalationRepo {
    db: SqliteDb,
}

impl EscalationRepo {
    pub fn new(db: SqliteDb) -> Self {
        Self { db }
    }

    pub async fn set_rule_points(
        &self,
        guild_id: &str,
        rule_number: i64,
        points: i64,
    ) -> Result<(), StoreError> {
        if guild_id.is_empty() || rule_number <= 0 || points < 0 {
            return Err(StoreError::Validation(
                "set_rule_points: valid guild_id, rule_number > 0, and points >= 0 are required"
                    .to_string(),
            ));
        }

        const QUERY: &str = r#"
            INSERT INTO rule_escalation_points (guild_id, rule_number, points)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(guild_id, rule_number) DO UPDATE SET points = excluded.points
        "#;

        let gid = guild_id.to_string();
        self.db
            .call_mut(move |conn| {
                conn.execute(QUERY, params![gid, rule_number, points])?;
                Ok(())
            })
            .await
    }

    pub async fn get_rule_points(
        &self,
        guild_id: &str,
        rule_number: i64,
    ) -> Result<Option<i64>, StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "get_rule_points: guild_id is required".to_string(),
            ));
        }
        let gid = guild_id.to_string();
        self.db
            .call(move |conn| {
                conn.query_row(
                    "SELECT points FROM rule_escalation_points WHERE guild_id = ?1 AND rule_number = ?2",
                    params![gid, rule_number],
                    |row| row.get(0),
                )
                .optional()
                .map_err(StoreError::from)
            })
            .await
    }

    pub async fn list_rule_points(
        &self,
        guild_id: &str,
    ) -> Result<Vec<RuleEscalationPoints>, StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "list_rule_points: guild_id is required".to_string(),
            ));
        }
        let gid = guild_id.to_string();
        self.db
            .call(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT guild_id, rule_number, points FROM rule_escalation_points WHERE guild_id = ?1 ORDER BY rule_number ASC",
                )?;
                let mut rows = stmt.query([gid])?;
                let mut out = Vec::new();
                while let Some(row) = rows.next()? {
                    out.push(RuleEscalationPoints {
                        guild_id: row.get(0)?,
                        rule_number: row.get(1)?,
                        points: row.get(2)?,
                    });
                }
                Ok(out)
            })
            .await
    }

    pub async fn upsert_tier(
        &self,
        guild_id: &str,
        threshold_points: i64,
        action: &str,
        duration_secs: i64,
        rule_number: Option<i64>,
    ) -> Result<EscalationTier, StoreError> {
        if guild_id.is_empty() || threshold_points <= 0 || action.trim().is_empty() {
            return Err(StoreError::Validation(
                "upsert_tier: guild_id, threshold_points > 0, and action are required".to_string(),
            ));
        }

        const QUERY: &str = r#"
            INSERT INTO escalation_tiers (guild_id, threshold_points, action, duration_secs, rule_number)
            VALUES (?1, ?2, ?3, ?4, ?5)
            ON CONFLICT(guild_id, threshold_points) DO UPDATE SET
                action = excluded.action,
                duration_secs = excluded.duration_secs,
                rule_number = excluded.rule_number
        "#;

        let gid = guild_id.to_string();
        let act = action.to_string();
        self.db
            .call_mut(move |conn| {
                conn.execute(
                    QUERY,
                    params![&gid, threshold_points, act, duration_secs, rule_number],
                )?;
                conn.query_row(
                    "SELECT id, guild_id, threshold_points, action, duration_secs, rule_number FROM escalation_tiers WHERE guild_id = ?1 AND threshold_points = ?2",
                    params![&gid, threshold_points],
                    |row| {
                        Ok(EscalationTier {
                            id: row.get(0)?,
                            guild_id: row.get(1)?,
                            threshold_points: row.get(2)?,
                            action: row.get(3)?,
                            duration_secs: row.get(4)?,
                            rule_number: row.get(5)?,
                        })
                    },
                )
                .map_err(StoreError::from)
            })
            .await
    }

    pub async fn remove_tier(
        &self,
        guild_id: &str,
        threshold_points: i64,
    ) -> Result<bool, StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "remove_tier: guild_id is required".to_string(),
            ));
        }
        let gid = guild_id.to_string();
        self.db
            .call_mut(move |conn| {
                let changed = conn.execute(
                    "DELETE FROM escalation_tiers WHERE guild_id = ?1 AND threshold_points = ?2",
                    params![gid, threshold_points],
                )?;
                Ok(changed > 0)
            })
            .await
    }

    pub async fn list_tiers(&self, guild_id: &str) -> Result<Vec<EscalationTier>, StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "list_tiers: guild_id is required".to_string(),
            ));
        }
        let gid = guild_id.to_string();
        self.db
            .call(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT id, guild_id, threshold_points, action, duration_secs, rule_number FROM escalation_tiers WHERE guild_id = ?1 ORDER BY threshold_points ASC",
                )?;
                let mut rows = stmt.query([gid])?;
                let mut out = Vec::new();
                while let Some(row) = rows.next()? {
                    out.push(EscalationTier {
                        id: row.get(0)?,
                        guild_id: row.get(1)?,
                        threshold_points: row.get(2)?,
                        action: row.get(3)?,
                        duration_secs: row.get(4)?,
                        rule_number: row.get(5)?,
                    });
                }
                Ok(out)
            })
            .await
    }

    pub async fn add_user_points_atomic(
        &self,
        guild_id: &str,
        user_id: &str,
        delta: i64,
        decay_per_day: i64,
        now_ms: i64,
    ) -> Result<(i64, i64), StoreError> {
        if guild_id.is_empty() || user_id.is_empty() {
            return Err(StoreError::Validation(
                "add_user_points_atomic: guild_id and user_id are required".to_string(),
            ));
        }

        let gid = guild_id.to_string();
        let uid = user_id.to_string();
        self.db
            .call_mut(move |conn| {
                let tx = conn.transaction()?;
                let existing: Option<(i64, i64)> = tx
                    .query_row(
                        "SELECT points, updated_at_ms FROM user_escalation_points WHERE guild_id = ?1 AND user_id = ?2",
                        params![&gid, &uid],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()?;

                let decayed_prev = match existing {
                    Some((stored, updated_at_ms)) => {
                        compute_decayed_points(stored, updated_at_ms, decay_per_day, now_ms)
                    }
                    None => 0,
                };
                let new_points = decayed_prev.saturating_add(delta).max(0);

                tx.execute(
                    r#"
                    INSERT INTO user_escalation_points (guild_id, user_id, points, updated_at_ms)
                    VALUES (?1, ?2, ?3, ?4)
                    ON CONFLICT(guild_id, user_id) DO UPDATE SET
                        points = excluded.points,
                        updated_at_ms = excluded.updated_at_ms
                    "#,
                    params![&gid, &uid, new_points, now_ms],
                )?;
                tx.commit()?;
                Ok((decayed_prev, new_points))
            })
            .await
    }

    pub async fn get_user_points_decayed(
        &self,
        guild_id: &str,
        user_id: &str,
        decay_per_day: i64,
        now_ms: i64,
    ) -> Result<i64, StoreError> {
        if guild_id.is_empty() || user_id.is_empty() {
            return Err(StoreError::Validation(
                "get_user_points_decayed: guild_id and user_id are required".to_string(),
            ));
        }
        let gid = guild_id.to_string();
        let uid = user_id.to_string();
        self.db
            .call(move |conn| {
                let existing: Option<(i64, i64)> = conn
                    .query_row(
                        "SELECT points, updated_at_ms FROM user_escalation_points WHERE guild_id = ?1 AND user_id = ?2",
                        params![gid, uid],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )
                    .optional()?;
                Ok(match existing {
                    Some((stored, updated_at_ms)) => {
                        compute_decayed_points(stored, updated_at_ms, decay_per_day, now_ms)
                    }
                    None => 0,
                })
            })
            .await
    }

    pub async fn set_user_points(
        &self,
        guild_id: &str,
        user_id: &str,
        points: i64,
        now_ms: i64,
    ) -> Result<(), StoreError> {
        if guild_id.is_empty() || user_id.is_empty() {
            return Err(StoreError::Validation(
                "set_user_points: guild_id and user_id are required".to_string(),
            ));
        }
        let clamped = points.max(0);
        let gid = guild_id.to_string();
        let uid = user_id.to_string();
        self.db
            .call_mut(move |conn| {
                conn.execute(
                    r#"
                    INSERT INTO user_escalation_points (guild_id, user_id, points, updated_at_ms)
                    VALUES (?1, ?2, ?3, ?4)
                    ON CONFLICT(guild_id, user_id) DO UPDATE SET
                        points = excluded.points,
                        updated_at_ms = excluded.updated_at_ms
                    "#,
                    params![gid, uid, clamped, now_ms],
                )?;
                Ok(())
            })
            .await
    }
}

pub fn compute_decayed_points(
    stored: i64,
    updated_at_ms: i64,
    decay_per_day: i64,
    now_ms: i64,
) -> i64 {
    if decay_per_day <= 0 {
        return stored.max(0);
    }
    let days = (now_ms - updated_at_ms).max(0) / 86_400_000;
    let decay = days.saturating_mul(decay_per_day);
    stored.saturating_sub(decay).max(0)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingConfirmation {
    pub token_id: String,
    pub guild_id: String,
    pub user_id: String,
    pub action_kind: String,
    pub payload_json: String,
    pub expires_at_ms: i64,
    pub consumed: bool,
    pub created_at_ms: i64,
}

#[derive(Debug)]
pub struct ConfirmationRepo {
    db: SqliteDb,
}

impl ConfirmationRepo {
    pub fn new(db: SqliteDb) -> Self {
        Self { db }
    }

    pub async fn create(&self, item: PendingConfirmation) -> Result<(), StoreError> {
        if item.token_id.is_empty()
            || item.guild_id.is_empty()
            || item.user_id.is_empty()
            || item.action_kind.is_empty()
        {
            return Err(StoreError::Validation(
                "confirmation create: token_id, guild_id, user_id, and action_kind are required"
                    .to_string(),
            ));
        }

        const QUERY: &str = r#"
            INSERT INTO pending_confirmations (
                token_id, guild_id, user_id, action_kind, payload_json,
                expires_at_ms, consumed, created_at_ms
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
        "#;

        self.db
            .call_mut(move |conn| {
                conn.execute(
                    QUERY,
                    params![
                        item.token_id,
                        item.guild_id,
                        item.user_id,
                        item.action_kind,
                        item.payload_json,
                        item.expires_at_ms,
                        bool_to_int(item.consumed),
                        item.created_at_ms,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn consume(
        &self,
        token_id: &str,
        guild_id: &str,
        user_id: &str,
        now_ms: i64,
    ) -> Result<Option<PendingConfirmation>, StoreError> {
        if token_id.is_empty() || guild_id.is_empty() || user_id.is_empty() {
            return Ok(None);
        }

        let tid = token_id.to_string();
        let gid = guild_id.to_string();
        let uid = user_id.to_string();
        self.db
            .call_mut(move |conn| {
                let tx = conn.transaction()?;
                let changed = tx.execute(
                    r#"
                    UPDATE pending_confirmations
                    SET consumed = 1
                    WHERE token_id = ?1
                      AND guild_id = ?2
                      AND user_id = ?3
                      AND consumed = 0
                      AND expires_at_ms > ?4
                    "#,
                    params![&tid, &gid, &uid, now_ms],
                )?;

                if changed != 1 {
                    tx.rollback()?;
                    return Ok(None);
                }

                let row = tx.query_row(
                    r#"
                    SELECT token_id, guild_id, user_id, action_kind, payload_json,
                           expires_at_ms, consumed, created_at_ms
                    FROM pending_confirmations
                    WHERE token_id = ?1
                    "#,
                    [&tid],
                    |row| {
                        Ok(PendingConfirmation {
                            token_id: row.get(0)?,
                            guild_id: row.get(1)?,
                            user_id: row.get(2)?,
                            action_kind: row.get(3)?,
                            payload_json: row.get(4)?,
                            expires_at_ms: row.get(5)?,
                            consumed: row.get::<_, i64>(6)? != 0,
                            created_at_ms: row.get(7)?,
                        })
                    },
                )?;
                tx.commit()?;
                Ok(Some(row))
            })
            .await
    }

    pub async fn purge_expired(&self, now_ms: i64) -> Result<usize, StoreError> {
        self.db
            .call_mut(move |conn| {
                let deleted = conn.execute(
                    "DELETE FROM pending_confirmations WHERE expires_at_ms <= ?1 OR consumed = 1",
                    params![now_ms],
                )?;
                Ok(deleted)
            })
            .await
    }
}

fn bool_to_int(b: bool) -> i64 {
    if b {
        1
    } else {
        0
    }
}

#[cfg(test)]
mod audit_hardening_tests {
    use super::*;

    #[tokio::test]
    async fn corrupted_restricted_member_json_returns_error() {
        let db = SqliteDb::open(":memory:").expect("open in-memory db");
        db.migrate().expect("migrate");
        db.call_mut(|conn| {
            conn.execute(
                "INSERT INTO restricted_members (guild_id, user_id, kind, saved_roles_json, overwritten_channel_ids_json, moderator_id, reason, created_at_ms)
                 VALUES ('100', '200', 'quarantine', '{not-json', '[]', '300', 'test', 0)",
                [],
            )?;
            Ok(())
        })
        .await
        .expect("insert corrupted row");
        let repo = SecurityRepo::new(db);
        let res = repo.get_restricted("100", "200", "quarantine").await;
        assert!(res.is_err(), "corrupted saved_roles_json must fail loudly");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mem_db() -> SqliteDb {
        let db = SqliteDb::open(":memory:").unwrap();
        db.migrate().unwrap();
        db
    }

    #[tokio::test]
    async fn security_settings_defaults_and_whitelist_bypass() {
        let db = mem_db();
        let repo = SecurityRepo::new(db);

        let def = repo.get_settings("g1").await.unwrap();
        assert!(!def.anti_raid_enabled);
        assert_eq!(def.min_account_age_days, 14);
        assert_eq!(
            def.allowed_extensions,
            vec![".png", ".jpg", ".jpeg", ".webp", ".gif"]
        );

        let mut updated = def;
        updated.security_log_channel_id = "ch-sec".to_string();
        updated.link_filter_enabled = true;
        repo.upsert_settings(updated.clone()).await.unwrap();
        assert_eq!(repo.get_settings("g1").await.unwrap(), updated);

        repo.add_whitelist(WhitelistEntry {
            guild_id: "g1".to_string(),
            target_kind: "role".to_string(),
            target_id: "role-trusted".to_string(),
            scope: "all".to_string(),
            added_by: "admin".to_string(),
            created_at_ms: 1000,
        })
        .await
        .unwrap();

        assert!(repo
            .is_bypassed(
                "g1",
                "ch-1",
                "u-1",
                &["role-trusted".to_string()],
                "link_filter"
            )
            .await
            .unwrap());
        assert!(!repo
            .is_bypassed(
                "g1",
                "ch-1",
                "u-1",
                &["role-other".to_string()],
                "link_filter"
            )
            .await
            .unwrap());
    }

    #[tokio::test]
    async fn escalation_decay_and_confirmation_atomic_consume() {
        let db = mem_db();
        let esc = EscalationRepo::new(db.clone());
        let conf = ConfirmationRepo::new(db);

        let day_ms = 86_400_000_i64;
        let (prev, next) = esc
            .add_user_points_atomic("g1", "u1", 10, 2, 1_000_000)
            .await
            .unwrap();
        assert_eq!((prev, next), (0, 10));

        // 3 days later with decay 2/day => 10 - 6 = 4
        assert_eq!(
            esc.get_user_points_decayed("g1", "u1", 2, 1_000_000 + 3 * day_ms)
                .await
                .unwrap(),
            4
        );
        let (prev2, next2) = esc
            .add_user_points_atomic("g1", "u1", 5, 2, 1_000_000 + 3 * day_ms)
            .await
            .unwrap();
        assert_eq!((prev2, next2), (4, 9));

        conf.create(PendingConfirmation {
            token_id: "tok-1".to_string(),
            guild_id: "g1".to_string(),
            user_id: "admin-1".to_string(),
            action_kind: "restore".to_string(),
            payload_json: "{}".to_string(),
            expires_at_ms: 5000,
            consumed: false,
            created_at_ms: 1000,
        })
        .await
        .unwrap();

        // Wrong user rejected
        assert!(conf
            .consume("tok-1", "g1", "admin-2", 2000)
            .await
            .unwrap()
            .is_none());
        // Expired rejected
        assert!(conf
            .consume("tok-1", "g1", "admin-1", 5000)
            .await
            .unwrap()
            .is_none());
        // Valid succeeds once, replay fails
        assert!(conf
            .consume("tok-1", "g1", "admin-1", 2000)
            .await
            .unwrap()
            .is_some());
        assert!(conf
            .consume("tok-1", "g1", "admin-1", 2001)
            .await
            .unwrap()
            .is_none());
    }
}
