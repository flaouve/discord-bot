use chrono::{DateTime, Utc};
use rusqlite::OptionalExtension;

use super::{parse_sqlite_datetime, SqliteDb, StoreError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rule {
    pub guild_id: String,
    pub number: i64,
    pub text: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug)]
pub struct RuleRepo {
    db: SqliteDb,
}

impl RuleRepo {
    pub fn new(db: SqliteDb) -> Self {
        Self { db }
    }

    pub async fn add_auto(&self, guild_id: &str, text: &str) -> Result<Rule, StoreError> {
        if guild_id.is_empty() || text.is_empty() {
            return Err(StoreError::Validation(
                "rule repo add: guild_id and text are required".to_string(),
            ));
        }

        let gid = guild_id.to_string();
        let txt = text.to_string();
        self.db
            .call_mut(move |conn| {
                let tx = conn.transaction()?;
                let next_num: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(rule_number), 0) + 1 FROM rules WHERE guild_id = ?1",
                    [&gid],
                    |row| row.get(0),
                )?;

                const INSERT_QUERY: &str = r#"
                    INSERT INTO rules (guild_id, rule_number, text)
                    VALUES (?1, ?2, ?3)
                    ON CONFLICT(guild_id, rule_number) DO UPDATE SET
                        text = excluded.text
                "#;
                tx.execute(INSERT_QUERY, rusqlite::params![gid, next_num, txt])?;

                let (ret_gid, number, rule_text, raw_dt): (String, i64, String, String) = tx.query_row(
                    "SELECT guild_id, rule_number, text, created_at FROM rules WHERE guild_id = ?1 AND rule_number = ?2",
                    rusqlite::params![gid, next_num],
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
                )?;
                let created_at = parse_sqlite_datetime(&raw_dt)?;
                tx.commit()?;

                Ok(Rule {
                    guild_id: ret_gid,
                    number,
                    text: rule_text,
                    created_at,
                })
            })
            .await
    }

    pub async fn set(
        &self,
        guild_id: &str,
        rule_number: i64,
        text: &str,
    ) -> Result<Rule, StoreError> {
        if guild_id.is_empty() || rule_number < 1 || text.is_empty() {
            return Err(StoreError::Validation(
                "rule repo set: guild_id, rule_number >= 1, and text are required".to_string(),
            ));
        }

        const QUERY: &str = r#"
            INSERT INTO rules (guild_id, rule_number, text)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(guild_id, rule_number) DO UPDATE SET
                text = excluded.text
        "#;
        let gid = guild_id.to_string();
        let txt = text.to_string();
        self.db
            .call_mut(move |conn| {
                conn.execute(QUERY, rusqlite::params![gid, rule_number, txt])?;
                Ok(())
            })
            .await?;

        self.get(guild_id, rule_number).await
    }

    pub async fn get(&self, guild_id: &str, rule_number: i64) -> Result<Rule, StoreError> {
        if guild_id.is_empty() || rule_number < 1 {
            return Err(StoreError::Validation(
                "rule repo get: guild_id and rule_number >= 1 are required".to_string(),
            ));
        }

        const QUERY: &str = r#"
            SELECT guild_id, rule_number, text, created_at
            FROM rules
            WHERE guild_id = ?1 AND rule_number = ?2
        "#;

        let gid = guild_id.to_string();
        self.db
            .call(move |conn| {
                let row = conn
                    .query_row(QUERY, rusqlite::params![gid, rule_number], |row| {
                        Ok((
                            row.get::<_, String>(0)?,
                            row.get::<_, i64>(1)?,
                            row.get::<_, String>(2)?,
                            row.get::<_, String>(3)?,
                        ))
                    })
                    .optional()?;

                let Some((ret_gid, number, text, raw_dt)) = row else {
                    return Err(StoreError::RuleNotFound);
                };
                let created_at = parse_sqlite_datetime(&raw_dt)?;
                Ok(Rule {
                    guild_id: ret_gid,
                    number,
                    text,
                    created_at,
                })
            })
            .await
    }

    pub async fn remove(&self, guild_id: &str, rule_number: i64) -> Result<(), StoreError> {
        if guild_id.is_empty() || rule_number < 1 {
            return Err(StoreError::Validation(
                "rule repo remove: guild_id and rule_number >= 1 are required".to_string(),
            ));
        }

        let gid = guild_id.to_string();
        let affected = self
            .db
            .call_mut(move |conn| {
                let n = conn.execute(
                    "DELETE FROM rules WHERE guild_id = ?1 AND rule_number = ?2",
                    rusqlite::params![gid, rule_number],
                )?;
                Ok(n)
            })
            .await?;

        if affected == 0 {
            return Err(StoreError::RuleNotFound);
        }
        Ok(())
    }

    pub async fn list(&self, guild_id: &str) -> Result<Vec<Rule>, StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "rule repo list: guild_id is required".to_string(),
            ));
        }

        const QUERY: &str = r#"
            SELECT guild_id, rule_number, text, created_at
            FROM rules
            WHERE guild_id = ?1
            ORDER BY rule_number ASC
        "#;

        let gid = guild_id.to_string();
        self.db
            .call(move |conn| {
                let mut stmt = conn.prepare(QUERY)?;
                let mut rows = stmt.query([gid])?;
                let mut out = Vec::new();
                while let Some(row) = rows.next()? {
                    let raw_dt: String = row.get(3)?;
                    let created_at = parse_sqlite_datetime(&raw_dt)?;
                    out.push(Rule {
                        guild_id: row.get(0)?,
                        number: row.get(1)?,
                        text: row.get(2)?,
                        created_at,
                    });
                }
                Ok(out)
            })
            .await
    }

    pub async fn replace_all(
        &self,
        guild_id: &str,
        texts: &[String],
    ) -> Result<Vec<Rule>, StoreError> {
        if guild_id.is_empty() || texts.is_empty() {
            return Err(StoreError::Validation(
                "rule repo replace_all: guild_id and non-empty texts are required".to_string(),
            ));
        }

        let mut trimmed = Vec::with_capacity(texts.len());
        for text in texts {
            let t = text.trim();
            if t.is_empty() {
                return Err(StoreError::Validation(
                    "rule repo replace_all: rule text must not be empty".to_string(),
                ));
            }
            trimmed.push(t.to_string());
        }

        let gid = guild_id.to_string();
        self.db
            .call_mut(move |conn| {
                let tx = conn.transaction()?;
                tx.execute("DELETE FROM rules WHERE guild_id = ?1", [&gid])?;

                for (idx, text) in trimmed.iter().enumerate() {
                    let rule_number = (idx + 1) as i64;
                    tx.execute(
                        "INSERT INTO rules (guild_id, rule_number, text) VALUES (?1, ?2, ?3)",
                        rusqlite::params![&gid, rule_number, text],
                    )?;
                }

                let mut out = Vec::with_capacity(trimmed.len());
                {
                    let mut stmt = tx.prepare(
                        "SELECT guild_id, rule_number, text, created_at FROM rules WHERE guild_id = ?1 ORDER BY rule_number ASC",
                    )?;
                    let mut rows = stmt.query([&gid])?;
                    while let Some(row) = rows.next()? {
                        let raw_dt: String = row.get(3)?;
                        let created_at = parse_sqlite_datetime(&raw_dt)?;
                        out.push(Rule {
                            guild_id: row.get(0)?,
                            number: row.get(1)?,
                            text: row.get(2)?,
                            created_at,
                        });
                    }
                }
                tx.commit()?;
                Ok(out)
            })
            .await
    }
}
