use chrono::{DateTime, Utc};

use super::{parse_sqlite_datetime, SqliteDb, StoreError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    pub id: i64,
    pub guild_id: String,
    pub user_id: String,
    pub moderator_id: String,
    pub reason: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug)]
pub struct WarningRepo {
    db: SqliteDb,
}

impl WarningRepo {
    pub fn new(db: SqliteDb) -> Self {
        Self { db }
    }

    pub async fn add(
        &self,
        guild_id: &str,
        user_id: &str,
        mod_id: &str,
        reason: &str,
    ) -> Result<i64, StoreError> {
        if guild_id.is_empty() || user_id.is_empty() || mod_id.is_empty() {
            return Err(StoreError::Validation(
                "warning repo add: guild_id, user_id, and moderator_id are required".to_string(),
            ));
        }

        const QUERY: &str = r#"
            INSERT INTO warnings (guild_id, user_id, moderator_id, reason)
            VALUES (?1, ?2, ?3, ?4)
        "#;

        self.db.with_conn(|conn| {
            conn.execute(QUERY, rusqlite::params![guild_id, user_id, mod_id, reason])?;
            Ok(conn.last_insert_rowid())
        })
    }

    pub async fn list_recent(
        &self,
        guild_id: &str,
        user_id: &str,
        limit: i64,
    ) -> Result<Vec<Warning>, StoreError> {
        if guild_id.is_empty() || user_id.is_empty() {
            return Err(StoreError::Validation(
                "warning repo list: guild_id and user_id are required".to_string(),
            ));
        }
        if limit <= 0 {
            return Ok(Vec::new());
        }

        const QUERY: &str = r#"
            SELECT id, guild_id, user_id, moderator_id, reason, created_at
            FROM warnings
            WHERE guild_id = ?1 AND user_id = ?2
            ORDER BY id DESC
            LIMIT ?3
        "#;

        self.db.with_conn(|conn| {
            let mut stmt = conn.prepare(QUERY)?;
            let mut rows = stmt.query(rusqlite::params![guild_id, user_id, limit])?;
            let mut warnings = Vec::new();
            while let Some(row) = rows.next()? {
                let raw_dt: String = row.get(5)?;
                let created_at = parse_sqlite_datetime(&raw_dt)?;
                warnings.push(Warning {
                    id: row.get(0)?,
                    guild_id: row.get(1)?,
                    user_id: row.get(2)?,
                    moderator_id: row.get(3)?,
                    reason: row.get(4)?,
                    created_at,
                });
            }
            Ok(warnings)
        })
    }
}
