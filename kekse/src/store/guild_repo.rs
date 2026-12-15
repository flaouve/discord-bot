use std::collections::HashMap;
use std::sync::RwLock;

use rusqlite::OptionalExtension;

use super::{SqliteDb, StoreError};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuildSettings {
    pub guild_id: String,
    pub modlog_channel_id: String,
    pub welcome_channel_id: String,
    pub welcome_message: String,
    pub autorole_id: String,
    pub bot_nickname: String,
    pub embed_color: String,
    pub embed_footer: String,
    pub welcome_title: String,
    pub rules_title: String,
    pub modlog_title: String,
}

#[derive(Debug)]
pub struct GuildRepo {
    db: SqliteDb,
    cache: RwLock<HashMap<String, GuildSettings>>,
}

impl GuildRepo {
    pub fn new(db: SqliteDb) -> Self {
        Self {
            db,
            cache: RwLock::new(HashMap::new()),
        }
    }

    pub async fn get(&self, guild_id: &str) -> Result<GuildSettings, StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "guild repo get: guild_id is required".to_string(),
            ));
        }

        if let Ok(guard) = self.cache.read() {
            if let Some(cached) = guard.get(guild_id) {
                return Ok(cached.clone());
            }
        }

        const QUERY: &str = r#"
            SELECT guild_id, modlog_channel_id, welcome_channel_id, welcome_message, autorole_id, bot_nickname,
                   embed_color, embed_footer, welcome_title, rules_title, modlog_title
            FROM guild_settings
            WHERE guild_id = ?1
        "#;

        let gid = guild_id.to_string();
        let settings = self.db.with_conn(|conn| {
            let row = conn
                .query_row(QUERY, [&gid], |row| {
                    Ok(GuildSettings {
                        guild_id: row.get(0)?,
                        modlog_channel_id: row.get(1)?,
                        welcome_channel_id: row.get(2)?,
                        welcome_message: row.get(3)?,
                        autorole_id: row.get(4)?,
                        bot_nickname: row.get(5)?,
                        embed_color: row.get(6)?,
                        embed_footer: row.get(7)?,
                        welcome_title: row.get(8)?,
                        rules_title: row.get(9)?,
                        modlog_title: row.get(10)?,
                    })
                })
                .optional()?;

            Ok(row.unwrap_or_else(|| GuildSettings {
                guild_id: gid.clone(),
                ..Default::default()
            }))
        })?;

        if let Ok(mut guard) = self.cache.write() {
            guard.insert(guild_id.to_string(), settings.clone());
        }

        Ok(settings)
    }

    pub async fn upsert(&self, settings: GuildSettings) -> Result<(), StoreError> {
        if settings.guild_id.is_empty() {
            return Err(StoreError::Validation(
                "guild repo upsert: guild_id is required".to_string(),
            ));
        }

        const QUERY: &str = r#"
            INSERT INTO guild_settings (
                guild_id,
                modlog_channel_id,
                welcome_channel_id,
                welcome_message,
                autorole_id,
                bot_nickname,
                embed_color,
                embed_footer,
                welcome_title,
                rules_title,
                modlog_title
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
            ON CONFLICT(guild_id) DO UPDATE SET
                modlog_channel_id = excluded.modlog_channel_id,
                welcome_channel_id = excluded.welcome_channel_id,
                welcome_message = excluded.welcome_message,
                autorole_id = excluded.autorole_id,
                bot_nickname = excluded.bot_nickname,
                embed_color = excluded.embed_color,
                embed_footer = excluded.embed_footer,
                welcome_title = excluded.welcome_title,
                rules_title = excluded.rules_title,
                modlog_title = excluded.modlog_title
        "#;

        self.db.with_conn(|conn| {
            conn.execute(
                QUERY,
                rusqlite::params![
                    settings.guild_id,
                    settings.modlog_channel_id,
                    settings.welcome_channel_id,
                    settings.welcome_message,
                    settings.autorole_id,
                    settings.bot_nickname,
                    settings.embed_color,
                    settings.embed_footer,
                    settings.welcome_title,
                    settings.rules_title,
                    settings.modlog_title,
                ],
            )?;
            Ok(())
        })?;

        if let Ok(mut guard) = self.cache.write() {
            guard.insert(settings.guild_id.clone(), settings);
        }

        Ok(())
    }
}
