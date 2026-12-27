use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{SqliteDb, StoreError};

pub const DEFAULT_NAME_TEMPLATE: &str = "{user}'s Room";
pub const DEFAULT_USER_LIMIT: u16 = 0;
pub const DEFAULT_BITRATE_KBPS: u16 = 64;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TempVoiceSettings {
    pub guild_id: String,
    pub enabled: bool,
    pub creator_channel_id: String,
    pub category_id: String,
    pub interface_channel_id: String,
    pub interface_message_id: String,
    pub name_template: String,
    pub default_user_limit: u16,
    pub default_bitrate_kbps: u16,
}

impl TempVoiceSettings {
    pub fn default_for(guild_id: &str) -> Self {
        Self {
            guild_id: guild_id.to_string(),
            enabled: false,
            creator_channel_id: String::new(),
            category_id: String::new(),
            interface_channel_id: String::new(),
            interface_message_id: String::new(),
            name_template: DEFAULT_NAME_TEMPLATE.to_string(),
            default_user_limit: DEFAULT_USER_LIMIT,
            default_bitrate_kbps: DEFAULT_BITRATE_KBPS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TempVoiceChannel {
    pub channel_id: String,
    pub guild_id: String,
    pub owner_id: String,
    pub locked: bool,
    pub hidden: bool,
    pub user_limit: u16,
    pub bitrate_kbps: u16,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone)]
pub struct TempVoiceRepo {
    db: SqliteDb,
}

impl TempVoiceRepo {
    pub fn new(db: SqliteDb) -> Self {
        Self { db }
    }

    pub async fn get_settings(&self, guild_id: &str) -> Result<TempVoiceSettings, StoreError> {
        let gid = guild_id.to_string();
        let fallback_gid = gid.clone();
        self.db
            .call(move |conn| {
                let row = conn
                    .query_row(
                        r#"
                        SELECT guild_id, enabled, creator_channel_id, category_id,
                               interface_channel_id, interface_message_id, name_template,
                               default_user_limit, default_bitrate_kbps
                        FROM temp_voice_settings
                        WHERE guild_id = ?1
                        "#,
                        params![gid],
                        map_settings_row,
                    )
                    .optional()?;
                Ok(row.unwrap_or_else(|| TempVoiceSettings::default_for(&fallback_gid)))
            })
            .await
    }

    pub async fn upsert_settings(&self, cfg: &TempVoiceSettings) -> Result<(), StoreError> {
        if cfg.guild_id.is_empty() {
            return Err(StoreError::Validation(
                "upsert_settings: guild_id is required".to_string(),
            ));
        }

        let cfg = cfg.clone();
        const UPSERT: &str = r#"
            INSERT INTO temp_voice_settings (
                guild_id, enabled, creator_channel_id, category_id,
                interface_channel_id, interface_message_id, name_template,
                default_user_limit, default_bitrate_kbps
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
            ON CONFLICT(guild_id) DO UPDATE SET
                enabled = excluded.enabled,
                creator_channel_id = excluded.creator_channel_id,
                category_id = excluded.category_id,
                interface_channel_id = excluded.interface_channel_id,
                interface_message_id = excluded.interface_message_id,
                name_template = excluded.name_template,
                default_user_limit = excluded.default_user_limit,
                default_bitrate_kbps = excluded.default_bitrate_kbps
        "#;

        self.db
            .call_mut(move |conn| {
                conn.execute(
                    UPSERT,
                    params![
                        cfg.guild_id,
                        if cfg.enabled { 1_i64 } else { 0_i64 },
                        cfg.creator_channel_id,
                        cfg.category_id,
                        cfg.interface_channel_id,
                        cfg.interface_message_id,
                        cfg.name_template,
                        i64::from(cfg.default_user_limit),
                        i64::from(cfg.default_bitrate_kbps),
                    ],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn delete_settings(&self, guild_id: &str) -> Result<(), StoreError> {
        let gid = guild_id.to_string();
        self.db
            .call_mut(move |conn| {
                conn.execute(
                    "DELETE FROM temp_voice_settings WHERE guild_id = ?1",
                    params![gid],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn create_channel(&self, ch: &TempVoiceChannel) -> Result<(), StoreError> {
        if ch.guild_id.is_empty() || ch.channel_id.is_empty() || ch.owner_id.is_empty() {
            return Err(StoreError::Validation(
                "create_channel: guild_id, channel_id, and owner_id are required".to_string(),
            ));
        }

        let ch = ch.clone();
        const INSERT: &str = r#"
            INSERT INTO temp_voice_channels (
                channel_id, guild_id, owner_id, locked, hidden,
                user_limit, bitrate_kbps, created_at_ms
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
        "#;

        self.db
            .call_mut(move |conn| {
                conn.execute(
                    INSERT,
                    params![
                        ch.channel_id,
                        ch.guild_id,
                        ch.owner_id,
                        if ch.locked { 1_i64 } else { 0_i64 },
                        if ch.hidden { 1_i64 } else { 0_i64 },
                        i64::from(ch.user_limit),
                        i64::from(ch.bitrate_kbps),
                        ch.created_at_ms,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn get_channel(
        &self,
        guild_id: &str,
        channel_id: &str,
    ) -> Result<Option<TempVoiceChannel>, StoreError> {
        let gid = guild_id.to_string();
        let ch_id = channel_id.to_string();
        self.db
            .call(move |conn| {
                conn.query_row(
                    r#"
                    SELECT channel_id, guild_id, owner_id, locked, hidden,
                           user_limit, bitrate_kbps, created_at_ms
                    FROM temp_voice_channels
                    WHERE guild_id = ?1 AND channel_id = ?2
                    "#,
                    params![gid, ch_id],
                    map_channel_row,
                )
                .optional()
                .map_err(StoreError::from)
            })
            .await
    }

    pub async fn get_channel_by_id(
        &self,
        channel_id: &str,
    ) -> Result<Option<TempVoiceChannel>, StoreError> {
        let ch_id = channel_id.to_string();
        self.db
            .call(move |conn| {
                conn.query_row(
                    r#"
                    SELECT channel_id, guild_id, owner_id, locked, hidden,
                           user_limit, bitrate_kbps, created_at_ms
                    FROM temp_voice_channels
                    WHERE channel_id = ?1
                    "#,
                    params![ch_id],
                    map_channel_row,
                )
                .optional()
                .map_err(StoreError::from)
            })
            .await
    }

    pub async fn list_channels(&self, guild_id: &str) -> Result<Vec<TempVoiceChannel>, StoreError> {
        let gid = guild_id.to_string();
        self.db
            .call(move |conn| {
                let mut stmt = conn.prepare(
                    r#"
                    SELECT channel_id, guild_id, owner_id, locked, hidden,
                           user_limit, bitrate_kbps, created_at_ms
                    FROM temp_voice_channels
                    WHERE guild_id = ?1
                    ORDER BY created_at_ms ASC, channel_id ASC
                    "#,
                )?;
                let mut rows = stmt.query(params![gid])?;
                let mut out = Vec::new();
                while let Some(row) = rows.next()? {
                    out.push(map_channel_row(row)?);
                }
                Ok(out)
            })
            .await
    }

    pub async fn find_owner_channel(
        &self,
        guild_id: &str,
        owner_id: &str,
    ) -> Result<Option<TempVoiceChannel>, StoreError> {
        let gid = guild_id.to_string();
        let owner = owner_id.to_string();
        self.db
            .call(move |conn| {
                conn.query_row(
                    r#"
                    SELECT channel_id, guild_id, owner_id, locked, hidden,
                           user_limit, bitrate_kbps, created_at_ms
                    FROM temp_voice_channels
                    WHERE guild_id = ?1 AND owner_id = ?2
                    ORDER BY created_at_ms DESC, channel_id DESC
                    LIMIT 1
                    "#,
                    params![gid, owner],
                    map_channel_row,
                )
                .optional()
                .map_err(StoreError::from)
            })
            .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn update_channel_state(
        &self,
        guild_id: &str,
        channel_id: &str,
        owner_id: &str,
        locked: bool,
        hidden: bool,
        user_limit: u16,
        bitrate_kbps: u16,
    ) -> Result<bool, StoreError> {
        let gid = guild_id.to_string();
        let ch_id = channel_id.to_string();
        let owner = owner_id.to_string();
        self.db
            .call_mut(move |conn| {
                let changed = conn.execute(
                    r#"
                    UPDATE temp_voice_channels
                    SET owner_id = ?1,
                        locked = ?2,
                        hidden = ?3,
                        user_limit = ?4,
                        bitrate_kbps = ?5
                    WHERE guild_id = ?6 AND channel_id = ?7
                    "#,
                    params![
                        owner,
                        if locked { 1_i64 } else { 0_i64 },
                        if hidden { 1_i64 } else { 0_i64 },
                        i64::from(user_limit),
                        i64::from(bitrate_kbps),
                        gid,
                        ch_id,
                    ],
                )?;
                Ok(changed > 0)
            })
            .await
    }

    pub async fn delete_channel(
        &self,
        guild_id: &str,
        channel_id: &str,
    ) -> Result<bool, StoreError> {
        let gid = guild_id.to_string();
        let ch_id = channel_id.to_string();
        self.db
            .call_mut(move |conn| {
                let changed = conn.execute(
                    "DELETE FROM temp_voice_channels WHERE guild_id = ?1 AND channel_id = ?2",
                    params![gid, ch_id],
                )?;
                Ok(changed > 0)
            })
            .await
    }

    pub async fn delete_channel_by_id(&self, channel_id: &str) -> Result<bool, StoreError> {
        let ch_id = channel_id.to_string();
        self.db
            .call_mut(move |conn| {
                let changed = conn.execute(
                    "DELETE FROM temp_voice_channels WHERE channel_id = ?1",
                    params![ch_id],
                )?;
                Ok(changed > 0)
            })
            .await
    }
}

fn map_settings_row(row: &rusqlite::Row<'_>) -> Result<TempVoiceSettings, rusqlite::Error> {
    let name_template: String = row.get(6)?;
    let default_user_limit: i64 = row.get(7)?;
    let default_bitrate_kbps: i64 = row.get(8)?;
    Ok(TempVoiceSettings {
        guild_id: row.get(0)?,
        enabled: row.get::<_, i64>(1)? != 0,
        creator_channel_id: row.get(2)?,
        category_id: row.get(3)?,
        interface_channel_id: row.get(4)?,
        interface_message_id: row.get(5)?,
        name_template: if name_template.is_empty() {
            DEFAULT_NAME_TEMPLATE.to_string()
        } else {
            name_template
        },
        default_user_limit: u16::try_from(default_user_limit.max(0)).unwrap_or(DEFAULT_USER_LIMIT),
        default_bitrate_kbps: u16::try_from(default_bitrate_kbps.max(0))
            .unwrap_or(DEFAULT_BITRATE_KBPS),
    })
}

fn map_channel_row(row: &rusqlite::Row<'_>) -> Result<TempVoiceChannel, rusqlite::Error> {
    let user_limit: i64 = row.get(5)?;
    let bitrate_kbps: i64 = row.get(6)?;
    Ok(TempVoiceChannel {
        channel_id: row.get(0)?,
        guild_id: row.get(1)?,
        owner_id: row.get(2)?,
        locked: row.get::<_, i64>(3)? != 0,
        hidden: row.get::<_, i64>(4)? != 0,
        user_limit: u16::try_from(user_limit.max(0)).unwrap_or(DEFAULT_USER_LIMIT),
        bitrate_kbps: u16::try_from(bitrate_kbps.max(0)).unwrap_or(DEFAULT_BITRATE_KBPS),
        created_at_ms: row.get(7)?,
    })
}
