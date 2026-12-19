use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::RwLock;

use rusqlite::{OptionalExtension, ToSql};

use super::log_types::{LogCategory, LogEventType, RoutingMode};
use super::{SqliteDb, StoreError};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CategoryConfig {
    pub enabled: Option<bool>,
    pub channel_id: String,
    pub embed_override: Option<bool>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EventConfig {
    pub enabled: Option<bool>,
    pub channel_id: String,
    pub embed_override: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogSettings {
    pub guild_id: String,
    pub routing_mode: RoutingMode,
    pub single_channel_id: String,
    pub global_embed: bool,
    pub categories: HashMap<LogCategory, CategoryConfig>,
    pub events: HashMap<LogEventType, EventConfig>,
}

impl LogSettings {
    pub fn is_event_enabled(&self, event_type: LogEventType) -> bool {
        if let Some(ev) = self.events.get(&event_type) {
            if let Some(enabled) = ev.enabled {
                return enabled;
            }
        }
        let cat = event_type.category();
        if let Some(c) = self.categories.get(&cat) {
            if let Some(enabled) = c.enabled {
                return enabled;
            }
        }
        cat.default_enabled()
    }

    pub fn use_embed(&self, event_type: LogEventType) -> bool {
        if let Some(ev) = self.events.get(&event_type) {
            if let Some(ov) = ev.embed_override {
                return ov;
            }
        }
        let cat = event_type.category();
        if let Some(c) = self.categories.get(&cat) {
            if let Some(ov) = c.embed_override {
                return ov;
            }
        }
        self.global_embed
    }

    pub fn resolve_channel(&self, cat: LogCategory, legacy_modlog_channel_id: &str) -> String {
        if self.routing_mode == RoutingMode::PerCategory
            || self.routing_mode == RoutingMode::PerEvent
        {
            if let Some(c) = self.categories.get(&cat) {
                if !c.channel_id.is_empty() {
                    return c.channel_id.clone();
                }
            }
            if cat == LogCategory::Moderation {
                return legacy_modlog_channel_id.to_string();
            }
            return String::new();
        }

        if !self.single_channel_id.is_empty() {
            return self.single_channel_id.clone();
        }
        if cat == LogCategory::Moderation {
            return legacy_modlog_channel_id.to_string();
        }
        String::new()
    }

    pub fn resolve_channel_for_event(
        &self,
        ev: LogEventType,
        legacy_modlog_channel_id: &str,
    ) -> String {
        let cat = ev.category();
        if self.routing_mode == RoutingMode::PerEvent {
            if let Some(e) = self.events.get(&ev) {
                if !e.channel_id.is_empty() {
                    return e.channel_id.clone();
                }
            }
            if let Some(c) = self.categories.get(&cat) {
                if !c.channel_id.is_empty() {
                    return c.channel_id.clone();
                }
            }
            if cat == LogCategory::Moderation {
                return legacy_modlog_channel_id.to_string();
            }
            return String::new();
        }
        self.resolve_channel(cat, legacy_modlog_channel_id)
    }
}

#[derive(Debug)]
pub struct LogRepo {
    db: SqliteDb,
    cache: RwLock<HashMap<String, LogSettings>>,
    write_gen: AtomicU64,
}

impl LogRepo {
    pub fn new(db: SqliteDb) -> Self {
        Self {
            db,
            cache: RwLock::new(HashMap::new()),
            write_gen: AtomicU64::new(0),
        }
    }

    fn invalidate(&self, guild_id: &str) {
        if guild_id.is_empty() {
            return;
        }
        let mut guard = self.cache.write().unwrap_or_else(|e| e.into_inner());
        self.write_gen.fetch_add(1, Ordering::Release);
        guard.remove(guild_id);
    }

    pub async fn get(&self, guild_id: &str) -> Result<LogSettings, StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "log repo get: guild_id is required".to_string(),
            ));
        }

        {
            let guard = self.cache.read().unwrap_or_else(|e| e.into_inner());
            if let Some(cached) = guard.get(guild_id) {
                return Ok(cached.clone());
            }
        }

        let gen_before = self.write_gen.load(Ordering::Acquire);
        let gid = guild_id.to_string();
        let settings = self
            .db
            .call(move |conn| {
                let mut settings = LogSettings {
                    guild_id: gid.clone(),
                    routing_mode: RoutingMode::Single,
                    single_channel_id: String::new(),
                    global_embed: true,
                    categories: HashMap::new(),
                    events: HashMap::new(),
                };

                const CFG_QUERY: &str = r#"
                    SELECT routing_mode, single_channel_id, global_embed
                    FROM guild_log_config
                    WHERE guild_id = ?1
                "#;
                let cfg_row: Option<(String, String, i64)> = conn
                    .query_row(CFG_QUERY, [&gid], |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                    })
                    .optional()?;
                if let Some((mode, single_ch, global_embed)) = cfg_row {
                    settings.routing_mode =
                        RoutingMode::from_str_opt(&mode).unwrap_or(RoutingMode::Single);
                    settings.single_channel_id = single_ch;
                    settings.global_embed = global_embed != 0;
                }

                const CAT_QUERY: &str = r#"
                    SELECT category, enabled, channel_id, embed_override
                    FROM guild_log_categories
                    WHERE guild_id = ?1
                "#;
                let mut cat_stmt = conn.prepare(CAT_QUERY)?;
                let mut cat_rows = cat_stmt.query([&gid])?;
                while let Some(row) = cat_rows.next()? {
                    let cat_name: String = row.get(0)?;
                    let enabled: Option<i64> = row.get(1)?;
                    let channel_id: String = row.get(2)?;
                    let embed_override: Option<i64> = row.get(3)?;
                    if let Some(cat) = LogCategory::from_str_opt(&cat_name) {
                        settings.categories.insert(
                            cat,
                            CategoryConfig {
                                enabled: enabled.map(|v| v != 0),
                                channel_id,
                                embed_override: embed_override.map(|v| v != 0),
                            },
                        );
                    }
                }

                const EV_QUERY: &str = r#"
                    SELECT event_type, enabled, channel_id, embed_override
                    FROM guild_log_events
                    WHERE guild_id = ?1
                "#;
                let mut ev_stmt = conn.prepare(EV_QUERY)?;
                let mut ev_rows = ev_stmt.query([&gid])?;
                while let Some(row) = ev_rows.next()? {
                    let ev_name: String = row.get(0)?;
                    let enabled: Option<i64> = row.get(1)?;
                    let channel_id: String = row.get(2)?;
                    let embed_override: Option<i64> = row.get(3)?;
                    if let Some(ev) = LogEventType::from_str_opt(&ev_name) {
                        settings.events.insert(
                            ev,
                            EventConfig {
                                enabled: enabled.map(|v| v != 0),
                                channel_id,
                                embed_override: embed_override.map(|v| v != 0),
                            },
                        );
                    }
                }

                Ok(settings)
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

    pub async fn set_category_enabled(
        &self,
        guild_id: &str,
        cat: LogCategory,
        enabled: bool,
    ) -> Result<(), StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "log repo set category enabled: guild_id is required".to_string(),
            ));
        }

        let gid = guild_id.to_string();
        self.db
            .call_mut(move |conn| {
                let tx = conn.transaction()?;

                const UPSERT_CAT: &str = r#"
                    INSERT INTO guild_log_categories (guild_id, category, enabled)
                    VALUES (?1, ?2, ?3)
                    ON CONFLICT(guild_id, category) DO UPDATE SET
                        enabled = excluded.enabled
                "#;
                tx.execute(
                    UPSERT_CAT,
                    rusqlite::params![gid, cat.as_str(), bool_to_int(enabled)],
                )?;

                let events = cat.events();
                if !events.is_empty() {
                    let placeholders: Vec<&str> = events.iter().map(|_| "?").collect();
                    let clear_query = format!(
                        "UPDATE guild_log_events SET enabled = NULL WHERE guild_id = ? AND event_type IN ({})",
                        placeholders.join(", ")
                    );
                    let mut params: Vec<&dyn ToSql> = Vec::with_capacity(1 + events.len());
                    params.push(&gid);
                    let ev_strs: Vec<&'static str> = events.iter().map(|e| e.as_str()).collect();
                    for s in &ev_strs {
                        params.push(s);
                    }
                    tx.execute(&clear_query, params.as_slice())?;
                }

                tx.commit()?;
                Ok(())
            })
            .await?;

        self.invalidate(guild_id);
        Ok(())
    }

    pub async fn set_event_enabled(
        &self,
        guild_id: &str,
        ev: LogEventType,
        enabled: bool,
    ) -> Result<(), StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "log repo set event enabled: guild_id is required".to_string(),
            ));
        }

        const QUERY: &str = r#"
            INSERT INTO guild_log_events (guild_id, event_type, enabled)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(guild_id, event_type) DO UPDATE SET
                enabled = excluded.enabled
        "#;
        let gid = guild_id.to_string();
        self.db
            .call_mut(move |conn| {
                conn.execute(
                    QUERY,
                    rusqlite::params![gid, ev.as_str(), bool_to_int(enabled)],
                )?;
                Ok(())
            })
            .await?;
        self.invalidate(guild_id);
        Ok(())
    }

    pub async fn set_routing_mode(
        &self,
        guild_id: &str,
        mode: RoutingMode,
    ) -> Result<(), StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "log repo set routing mode: guild_id is required".to_string(),
            ));
        }

        const QUERY: &str = r#"
            INSERT INTO guild_log_config (guild_id, routing_mode)
            VALUES (?1, ?2)
            ON CONFLICT(guild_id) DO UPDATE SET
                routing_mode = excluded.routing_mode
        "#;
        let gid = guild_id.to_string();
        self.db
            .call_mut(move |conn| {
                conn.execute(QUERY, rusqlite::params![gid, mode.as_str()])?;
                Ok(())
            })
            .await?;
        self.invalidate(guild_id);
        Ok(())
    }

    pub async fn set_single_channel(
        &self,
        guild_id: &str,
        channel_id: &str,
    ) -> Result<(), StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "log repo set single channel: guild_id is required".to_string(),
            ));
        }

        const QUERY: &str = r#"
            INSERT INTO guild_log_config (guild_id, single_channel_id)
            VALUES (?1, ?2)
            ON CONFLICT(guild_id) DO UPDATE SET
                single_channel_id = excluded.single_channel_id
        "#;
        let gid = guild_id.to_string();
        let ch = channel_id.to_string();
        self.db
            .call_mut(move |conn| {
                conn.execute(QUERY, rusqlite::params![gid, ch])?;
                Ok(())
            })
            .await?;
        self.invalidate(guild_id);
        Ok(())
    }

    pub async fn set_category_channel(
        &self,
        guild_id: &str,
        cat: LogCategory,
        channel_id: &str,
    ) -> Result<(), StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "log repo set category channel: guild_id is required".to_string(),
            ));
        }

        const QUERY: &str = r#"
            INSERT INTO guild_log_categories (guild_id, category, channel_id)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(guild_id, category) DO UPDATE SET
                channel_id = excluded.channel_id
        "#;
        let gid = guild_id.to_string();
        let ch = channel_id.to_string();
        self.db
            .call_mut(move |conn| {
                conn.execute(QUERY, rusqlite::params![gid, cat.as_str(), ch])?;
                Ok(())
            })
            .await?;
        self.invalidate(guild_id);
        Ok(())
    }

    pub async fn set_event_channel(
        &self,
        guild_id: &str,
        ev: LogEventType,
        channel_id: &str,
    ) -> Result<(), StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "log repo set event channel: guild_id is required".to_string(),
            ));
        }

        const QUERY: &str = r#"
            INSERT INTO guild_log_events (guild_id, event_type, channel_id)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(guild_id, event_type) DO UPDATE SET
                channel_id = excluded.channel_id
        "#;
        let gid = guild_id.to_string();
        let ch = channel_id.to_string();
        self.db
            .call_mut(move |conn| {
                conn.execute(QUERY, rusqlite::params![gid, ev.as_str(), ch])?;
                Ok(())
            })
            .await?;
        self.invalidate(guild_id);
        Ok(())
    }

    pub async fn set_global_embed(&self, guild_id: &str, embed: bool) -> Result<(), StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "log repo set global embed: guild_id is required".to_string(),
            ));
        }

        const QUERY: &str = r#"
            INSERT INTO guild_log_config (guild_id, global_embed)
            VALUES (?1, ?2)
            ON CONFLICT(guild_id) DO UPDATE SET
                global_embed = excluded.global_embed
        "#;
        let gid = guild_id.to_string();
        self.db
            .call_mut(move |conn| {
                conn.execute(QUERY, rusqlite::params![gid, bool_to_int(embed)])?;
                Ok(())
            })
            .await?;
        self.invalidate(guild_id);
        Ok(())
    }

    pub async fn set_category_embed(
        &self,
        guild_id: &str,
        cat: LogCategory,
        embed: Option<bool>,
    ) -> Result<(), StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "log repo set category embed: guild_id is required".to_string(),
            ));
        }

        const QUERY: &str = r#"
            INSERT INTO guild_log_categories (guild_id, category, embed_override)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(guild_id, category) DO UPDATE SET
                embed_override = excluded.embed_override
        "#;
        let gid = guild_id.to_string();
        self.db
            .call_mut(move |conn| {
                conn.execute(
                    QUERY,
                    rusqlite::params![gid, cat.as_str(), embed.map(bool_to_int)],
                )?;
                Ok(())
            })
            .await?;
        self.invalidate(guild_id);
        Ok(())
    }

    pub async fn set_event_embed(
        &self,
        guild_id: &str,
        ev: LogEventType,
        embed: Option<bool>,
    ) -> Result<(), StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "log repo set event embed: guild_id is required".to_string(),
            ));
        }

        const QUERY: &str = r#"
            INSERT INTO guild_log_events (guild_id, event_type, embed_override)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(guild_id, event_type) DO UPDATE SET
                embed_override = excluded.embed_override
        "#;
        let gid = guild_id.to_string();
        self.db
            .call_mut(move |conn| {
                conn.execute(
                    QUERY,
                    rusqlite::params![gid, ev.as_str(), embed.map(bool_to_int)],
                )?;
                Ok(())
            })
            .await?;
        self.invalidate(guild_id);
        Ok(())
    }
}

fn bool_to_int(b: bool) -> i64 {
    if b {
        1
    } else {
        0
    }
}
