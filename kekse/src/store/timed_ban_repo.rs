use chrono::{DateTime, TimeZone, Utc};
use rusqlite::OptionalExtension;

use super::{SqliteDb, StoreError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimedBan {
    pub guild_id: String,
    pub user_id: String,
    pub moderator_id: String,
    pub reason: String,
    pub expires_at: Option<DateTime<Utc>>,
    pub created_at: Option<DateTime<Utc>>,
}

#[derive(Debug)]
pub struct TimedBanRepo {
    db: SqliteDb,
}

impl TimedBanRepo {
    pub fn new(db: SqliteDb) -> Self {
        Self { db }
    }

    pub async fn upsert(&self, ban: TimedBan) -> Result<(), StoreError> {
        if ban.guild_id.is_empty() || ban.user_id.is_empty() || ban.moderator_id.is_empty() {
            return Err(StoreError::Validation(
                "timed ban repo upsert: guild_id, user_id, and moderator_id are required"
                    .to_string(),
            ));
        }
        let Some(expires_at) = ban.expires_at else {
            return Err(StoreError::Validation(
                "timed ban repo upsert: expires_at is required".to_string(),
            ));
        };
        let created_at = ban.created_at.unwrap_or_else(Utc::now);

        const QUERY: &str = r#"
            INSERT INTO timed_bans (guild_id, user_id, moderator_id, reason, expires_at_ms, created_at_ms)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(guild_id, user_id) DO UPDATE SET
                moderator_id = excluded.moderator_id,
                reason = excluded.reason,
                expires_at_ms = excluded.expires_at_ms,
                created_at_ms = excluded.created_at_ms
        "#;

        let expires_ms = expires_at.timestamp_millis();
        let created_ms = created_at.timestamp_millis();
        self.db
            .call_mut(move |conn| {
                conn.execute(
                    QUERY,
                    rusqlite::params![
                        ban.guild_id,
                        ban.user_id,
                        ban.moderator_id,
                        ban.reason,
                        expires_ms,
                        created_ms,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn delete(&self, guild_id: &str, user_id: &str) -> Result<(), StoreError> {
        if guild_id.is_empty() || user_id.is_empty() {
            return Err(StoreError::Validation(
                "timed ban repo delete: guild_id and user_id are required".to_string(),
            ));
        }

        let gid = guild_id.to_string();
        let uid = user_id.to_string();
        self.db
            .call_mut(move |conn| {
                conn.execute(
                    "DELETE FROM timed_bans WHERE guild_id = ?1 AND user_id = ?2",
                    rusqlite::params![gid, uid],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn get(&self, guild_id: &str, user_id: &str) -> Result<Option<TimedBan>, StoreError> {
        if guild_id.is_empty() || user_id.is_empty() {
            return Err(StoreError::Validation(
                "timed ban repo get: guild_id and user_id are required".to_string(),
            ));
        }

        const QUERY: &str = r#"
            SELECT guild_id, user_id, moderator_id, reason, expires_at_ms, created_at_ms
            FROM timed_bans
            WHERE guild_id = ?1 AND user_id = ?2
        "#;

        let gid = guild_id.to_string();
        let uid = user_id.to_string();
        self.db
            .call(move |conn| {
                let row = conn
                    .query_row(QUERY, rusqlite::params![gid, uid], |row| {
                        let expires_ms: i64 = row.get(4)?;
                        let created_ms: i64 = row.get(5)?;
                        Ok(TimedBan {
                            guild_id: row.get(0)?,
                            user_id: row.get(1)?,
                            moderator_id: row.get(2)?,
                            reason: row.get(3)?,
                            expires_at: Utc.timestamp_millis_opt(expires_ms).single(),
                            created_at: Utc.timestamp_millis_opt(created_ms).single(),
                        })
                    })
                    .optional()?;
                Ok(row)
            })
            .await
    }

    pub async fn list_expired(&self, now: DateTime<Utc>) -> Result<Vec<TimedBan>, StoreError> {
        const QUERY: &str = r#"
            SELECT guild_id, user_id, moderator_id, reason, expires_at_ms, created_at_ms
            FROM timed_bans
            WHERE expires_at_ms <= ?1
            ORDER BY expires_at_ms ASC, guild_id ASC, user_id ASC
        "#;

        let now_ms = now.timestamp_millis();
        self.db
            .call(move |conn| {
                let mut stmt = conn.prepare(QUERY)?;
                let mut rows = stmt.query([now_ms])?;
                let mut out = Vec::new();
                while let Some(row) = rows.next()? {
                    let expires_ms: i64 = row.get(4)?;
                    let created_ms: i64 = row.get(5)?;
                    out.push(TimedBan {
                        guild_id: row.get(0)?,
                        user_id: row.get(1)?,
                        moderator_id: row.get(2)?,
                        reason: row.get(3)?,
                        expires_at: Utc.timestamp_millis_opt(expires_ms).single(),
                        created_at: Utc.timestamp_millis_opt(created_ms).single(),
                    });
                }
                Ok(out)
            })
            .await
    }
}
