use chrono::{DateTime, Utc};
use rusqlite::params;

use super::{parse_sqlite_datetime, SqliteDb, StoreError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedbackTarget {
    Server,
    Bot,
}

impl FeedbackTarget {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Server => "server",
            Self::Bot => "bot",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "server" => Some(Self::Server),
            "bot" => Some(Self::Bot),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewFeedback {
    pub target: FeedbackTarget,
    pub guild_id: String,
    pub user_id: String,
    pub username: String,
    pub subject: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeedbackRecord {
    pub id: i64,
    pub target: FeedbackTarget,
    pub guild_id: String,
    pub user_id: String,
    pub username: String,
    pub subject: String,
    pub content: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct FeedbackRepo {
    db: SqliteDb,
}

impl FeedbackRepo {
    pub fn new(db: SqliteDb) -> Self {
        Self { db }
    }

    pub async fn create(&self, input: NewFeedback) -> Result<FeedbackRecord, StoreError> {
        let target = input.target;
        let guild_id = input.guild_id.trim().to_string();
        let user_id = input.user_id.trim().to_string();
        let username = input.username.trim().to_string();
        let subject = input.subject.trim().to_string();
        let content = input.content.trim().to_string();

        if content.is_empty() {
            return Err(StoreError::Validation(
                "feedback repo create: content is required".to_string(),
            ));
        }
        if target == FeedbackTarget::Server && guild_id.is_empty() {
            return Err(StoreError::Validation(
                "feedback repo create: guild_id is required for server feedback".to_string(),
            ));
        }

        const INSERT_QUERY: &str = r#"
            INSERT INTO feedback (target, guild_id, user_id, username, subject, content)
            VALUES (?1, ?2, ?3, ?4, ?5, ?6)
        "#;
        const SELECT_QUERY: &str = r#"
            SELECT id, target, guild_id, user_id, username, subject, content, created_at
            FROM feedback
            WHERE id = ?1
        "#;

        self.db
            .call_mut(move |conn| {
                conn.execute(
                    INSERT_QUERY,
                    params![
                        target.as_str(),
                        guild_id,
                        user_id,
                        username,
                        subject,
                        content
                    ],
                )?;
                let id = conn.last_insert_rowid();
                conn.query_row(SELECT_QUERY, [id], map_feedback_row)
                    .map_err(StoreError::from)
            })
            .await
    }

    pub async fn list_by_guild(
        &self,
        guild_id: &str,
        limit: usize,
    ) -> Result<Vec<FeedbackRecord>, StoreError> {
        let gid = guild_id.trim().to_string();
        if gid.is_empty() {
            return Err(StoreError::Validation(
                "feedback repo list_by_guild: guild_id is required".to_string(),
            ));
        }
        if limit == 0 {
            return Ok(Vec::new());
        }

        const QUERY: &str = r#"
            SELECT id, target, guild_id, user_id, username, subject, content, created_at
            FROM feedback
            WHERE target = 'server' AND guild_id = ?1
            ORDER BY id DESC
            LIMIT ?2
        "#;

        let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
        self.db
            .call(move |conn| {
                let mut stmt = conn.prepare(QUERY)?;
                let mut rows = stmt.query(params![gid, limit_i64])?;
                let mut records = Vec::new();
                while let Some(row) = rows.next()? {
                    records.push(map_feedback_row(row)?);
                }
                Ok(records)
            })
            .await
    }

    pub async fn list_bot(&self, limit: usize) -> Result<Vec<FeedbackRecord>, StoreError> {
        if limit == 0 {
            return Ok(Vec::new());
        }

        const QUERY: &str = r#"
            SELECT id, target, guild_id, user_id, username, subject, content, created_at
            FROM feedback
            WHERE target = 'bot'
            ORDER BY id DESC
            LIMIT ?1
        "#;

        let limit_i64 = i64::try_from(limit).unwrap_or(i64::MAX);
        self.db
            .call(move |conn| {
                let mut stmt = conn.prepare(QUERY)?;
                let mut rows = stmt.query(params![limit_i64])?;
                let mut records = Vec::new();
                while let Some(row) = rows.next()? {
                    records.push(map_feedback_row(row)?);
                }
                Ok(records)
            })
            .await
    }

    pub async fn count_by_guild(&self, guild_id: &str) -> Result<usize, StoreError> {
        let gid = guild_id.trim().to_string();
        if gid.is_empty() {
            return Err(StoreError::Validation(
                "feedback repo count_by_guild: guild_id is required".to_string(),
            ));
        }

        const QUERY: &str = r#"
            SELECT COUNT(*) FROM feedback WHERE target = 'server' AND guild_id = ?1
        "#;

        self.db
            .call(move |conn| {
                let count: i64 = conn.query_row(QUERY, [gid], |row| row.get(0))?;
                Ok(usize::try_from(count).unwrap_or(0))
            })
            .await
    }

    pub async fn count_bot(&self) -> Result<usize, StoreError> {
        const QUERY: &str = r#"
            SELECT COUNT(*) FROM feedback WHERE target = 'bot'
        "#;

        self.db
            .call(move |conn| {
                let count: i64 = conn.query_row(QUERY, [], |row| row.get(0))?;
                Ok(usize::try_from(count).unwrap_or(0))
            })
            .await
    }
}

fn map_feedback_row(row: &rusqlite::Row<'_>) -> Result<FeedbackRecord, rusqlite::Error> {
    let target_raw: String = row.get(1)?;
    let target = FeedbackTarget::parse(&target_raw).ok_or_else(|| {
        rusqlite::Error::FromSqlConversionFailure(
            1,
            rusqlite::types::Type::Text,
            Box::new(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("invalid feedback target: {target_raw:?}"),
            )),
        )
    })?;
    let raw_dt: String = row.get(7)?;
    let created_at = parse_sqlite_datetime(&raw_dt).map_err(|e| {
        rusqlite::Error::FromSqlConversionFailure(7, rusqlite::types::Type::Text, Box::new(e))
    })?;

    Ok(FeedbackRecord {
        id: row.get(0)?,
        target,
        guild_id: row.get(2)?,
        user_id: row.get(3)?,
        username: row.get(4)?,
        subject: row.get(5)?,
        content: row.get(6)?,
        created_at,
    })
}
