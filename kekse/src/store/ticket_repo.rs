use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{parse_json_or_warn, SqliteDb, StoreError};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TicketCategory {
    pub id: i64,
    pub guild_id: String,
    pub slug: String,
    pub name: String,
    pub description: String,
    pub staff_role_ids: Vec<String>,
    pub log_channel_id: String,
    pub parent_category_id: String,
    pub questions: Vec<String>,
    pub enabled: bool,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewTicketCategory {
    pub guild_id: String,
    pub slug: String,
    pub name: String,
    pub description: String,
    pub staff_role_ids: Vec<String>,
    pub log_channel_id: String,
    pub parent_category_id: String,
    pub questions: Vec<String>,
    pub enabled: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TicketRecord {
    pub id: i64,
    pub guild_id: String,
    pub ticket_number: i64,
    pub category_id: i64,
    pub channel_id: String,
    pub opener_id: String,
    pub status: String, // 'open' | 'closed'
    pub form_answers: Vec<String>,
    pub claimed_by: String,
    pub closed_by: String,
    pub transcript: String,
    pub created_at_ms: i64,
    pub closed_at_ms: Option<i64>,
}

#[derive(Debug)]
pub struct TicketRepo {
    db: SqliteDb,
}

impl TicketRepo {
    pub fn new(db: SqliteDb) -> Self {
        Self { db }
    }

    pub async fn upsert_category(
        &self,
        cat: NewTicketCategory,
        now_ms: i64,
    ) -> Result<TicketCategory, StoreError> {
        if cat.guild_id.is_empty() || cat.slug.trim().is_empty() || cat.name.trim().is_empty() {
            return Err(StoreError::Validation(
                "upsert_category: guild_id, slug, and name are required".to_string(),
            ));
        }

        let staff_json = serde_json::to_string(&cat.staff_role_ids)
            .map_err(|e| StoreError::Validation(e.to_string()))?;
        let questions_json = serde_json::to_string(&cat.questions)
            .map_err(|e| StoreError::Validation(e.to_string()))?;
        let slug = cat.slug.trim().to_ascii_lowercase();

        const UPSERT: &str = r#"
            INSERT INTO ticket_categories (
                guild_id, slug, name, description, staff_role_ids_json,
                log_channel_id, parent_category_id, questions_json, enabled, created_at_ms
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
            ON CONFLICT(guild_id, slug) DO UPDATE SET
                name = excluded.name,
                description = excluded.description,
                staff_role_ids_json = excluded.staff_role_ids_json,
                log_channel_id = excluded.log_channel_id,
                parent_category_id = excluded.parent_category_id,
                questions_json = excluded.questions_json,
                enabled = excluded.enabled
        "#;

        self.db
            .call_mut(move |conn| {
                conn.execute(
                    UPSERT,
                    params![
                        cat.guild_id,
                        slug,
                        cat.name.trim(),
                        cat.description,
                        staff_json,
                        cat.log_channel_id,
                        cat.parent_category_id,
                        questions_json,
                        if cat.enabled { 1_i64 } else { 0_i64 },
                        now_ms,
                    ],
                )?;

                conn.query_row(
                    r#"
                    SELECT id, guild_id, slug, name, description, staff_role_ids_json,
                           log_channel_id, parent_category_id, questions_json, enabled, created_at_ms
                    FROM ticket_categories
                    WHERE guild_id = ?1 AND slug = ?2
                    "#,
                    params![cat.guild_id, slug],
                    map_category_row,
                )
                .map_err(StoreError::from)
            })
            .await
    }

    pub async fn get_category(
        &self,
        guild_id: &str,
        id: i64,
    ) -> Result<Option<TicketCategory>, StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "get_category: guild_id is required".to_string(),
            ));
        }

        let gid = guild_id.to_string();
        self.db
            .call(move |conn| {
                conn.query_row(
                    r#"
                    SELECT id, guild_id, slug, name, description, staff_role_ids_json,
                           log_channel_id, parent_category_id, questions_json, enabled, created_at_ms
                    FROM ticket_categories
                    WHERE guild_id = ?1 AND id = ?2
                    "#,
                    params![gid, id],
                    map_category_row,
                )
                .optional()
                .map_err(StoreError::from)
            })
            .await
    }

    pub async fn get_category_by_slug(
        &self,
        guild_id: &str,
        slug: &str,
    ) -> Result<Option<TicketCategory>, StoreError> {
        if guild_id.is_empty() || slug.trim().is_empty() {
            return Ok(None);
        }

        let gid = guild_id.to_string();
        let norm = slug.trim().to_ascii_lowercase();
        self.db
            .call(move |conn| {
                conn.query_row(
                    r#"
                    SELECT id, guild_id, slug, name, description, staff_role_ids_json,
                           log_channel_id, parent_category_id, questions_json, enabled, created_at_ms
                    FROM ticket_categories
                    WHERE guild_id = ?1 AND slug = ?2
                    "#,
                    params![gid, norm],
                    map_category_row,
                )
                .optional()
                .map_err(StoreError::from)
            })
            .await
    }

    pub async fn list_categories(&self, guild_id: &str) -> Result<Vec<TicketCategory>, StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "list_categories: guild_id is required".to_string(),
            ));
        }

        let gid = guild_id.to_string();
        self.db
            .call(move |conn| {
                let mut stmt = conn.prepare(
                    r#"
                    SELECT id, guild_id, slug, name, description, staff_role_ids_json,
                           log_channel_id, parent_category_id, questions_json, enabled, created_at_ms
                    FROM ticket_categories
                    WHERE guild_id = ?1
                    ORDER BY id ASC
                    "#,
                )?;
                let mut rows = stmt.query([gid])?;
                let mut out = Vec::new();
                while let Some(row) = rows.next()? {
                    out.push(map_category_row(row)?);
                }
                Ok(out)
            })
            .await
    }

    pub async fn delete_category(&self, guild_id: &str, slug: &str) -> Result<bool, StoreError> {
        if guild_id.is_empty() || slug.trim().is_empty() {
            return Err(StoreError::Validation(
                "delete_category: guild_id and slug are required".to_string(),
            ));
        }

        let gid = guild_id.to_string();
        let norm = slug.trim().to_ascii_lowercase();
        self.db
            .call_mut(move |conn| {
                let changed = conn.execute(
                    "DELETE FROM ticket_categories WHERE guild_id = ?1 AND slug = ?2",
                    params![gid, norm],
                )?;
                Ok(changed > 0)
            })
            .await
    }

    pub async fn create_ticket_atomic(
        &self,
        guild_id: &str,
        category_id: i64,
        channel_id: &str,
        opener_id: &str,
        form_answers: &[String],
        now_ms: i64,
    ) -> Result<TicketRecord, StoreError> {
        self.create_ticket_atomic_inner(
            guild_id,
            category_id,
            channel_id,
            opener_id,
            form_answers,
            now_ms,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_ticket_atomic_with_limit(
        &self,
        guild_id: &str,
        category_id: i64,
        channel_id: &str,
        opener_id: &str,
        form_answers: &[String],
        now_ms: i64,
        max_open: usize,
    ) -> Result<TicketRecord, StoreError> {
        self.create_ticket_atomic_inner(
            guild_id,
            category_id,
            channel_id,
            opener_id,
            form_answers,
            now_ms,
            Some(max_open),
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn create_ticket_atomic_inner(
        &self,
        guild_id: &str,
        category_id: i64,
        channel_id: &str,
        opener_id: &str,
        form_answers: &[String],
        now_ms: i64,
        max_open: Option<usize>,
    ) -> Result<TicketRecord, StoreError> {
        if guild_id.is_empty() || channel_id.is_empty() || opener_id.is_empty() {
            return Err(StoreError::Validation(
                "create_ticket_atomic: guild_id, channel_id, and opener_id are required"
                    .to_string(),
            ));
        }

        let answers_json = serde_json::to_string(form_answers)
            .map_err(|e| StoreError::Validation(e.to_string()))?;
        let gid = guild_id.to_string();
        let ch_id = channel_id.to_string();
        let opener = opener_id.to_string();
        let answers_vec = form_answers.to_vec();

        self.db
            .call_mut(move |conn| {
                let tx = conn.transaction()?;

                if let Some(limit) = max_open {
                    let open_count_raw: i64 = tx.query_row(
                        "SELECT COUNT(*) FROM tickets WHERE guild_id = ?1 AND opener_id = ?2 AND status = 'open'",
                        params![&gid, &opener],
                        |row| row.get(0),
                    )?;
                    let open_count = usize::try_from(open_count_raw).unwrap_or(0);
                    if open_count >= limit {
                        return Err(StoreError::Validation(format!(
                            "You already have {open_count} open tickets (maximum {limit})."
                        )));
                    }
                }

                tx.execute(
                    r#"
                    INSERT INTO ticket_counters (guild_id, last_number)
                    VALUES (?1, 1)
                    ON CONFLICT(guild_id) DO UPDATE SET last_number = last_number + 1
                    "#,
                    [&gid],
                )?;
                let ticket_number: i64 = tx.query_row(
                    "SELECT last_number FROM ticket_counters WHERE guild_id = ?1",
                    [&gid],
                    |row| row.get(0),
                )?;

                tx.execute(
                    r#"
                    INSERT INTO tickets (
                        guild_id, ticket_number, category_id, channel_id, opener_id,
                        status, form_answers_json, claimed_by, closed_by, transcript,
                        created_at_ms, closed_at_ms
                    ) VALUES (?1, ?2, ?3, ?4, ?5, 'open', ?6, '', '', '', ?7, NULL)
                    "#,
                    params![
                        &gid,
                        ticket_number,
                        category_id,
                        &ch_id,
                        &opener,
                        answers_json,
                        now_ms,
                    ],
                )?;
                let id = tx.last_insert_rowid();
                tx.commit()?;

                Ok(TicketRecord {
                    id,
                    guild_id: gid,
                    ticket_number,
                    category_id,
                    channel_id: ch_id,
                    opener_id: opener,
                    status: "open".to_string(),
                    form_answers: answers_vec,
                    claimed_by: String::new(),
                    closed_by: String::new(),
                    transcript: String::new(),
                    created_at_ms: now_ms,
                    closed_at_ms: None,
                })
            })
            .await
    }

    pub async fn count_open_tickets_by_opener(
        &self,
        guild_id: &str,
        opener_id: &str,
    ) -> Result<usize, StoreError> {
        if guild_id.is_empty() || opener_id.is_empty() {
            return Ok(0);
        }

        let gid = guild_id.to_string();
        let opener = opener_id.to_string();
        self.db
            .call(move |conn| {
                let count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM tickets WHERE guild_id = ?1 AND opener_id = ?2 AND status = 'open'",
                    params![gid, opener],
                    |row| row.get(0),
                )?;
                Ok(usize::try_from(count).unwrap_or(0))
            })
            .await
    }

    pub async fn get_ticket_by_channel(
        &self,
        channel_id: &str,
    ) -> Result<Option<TicketRecord>, StoreError> {
        if channel_id.is_empty() {
            return Ok(None);
        }

        let ch_id = channel_id.to_string();
        self.db
            .call(move |conn| {
                conn.query_row(
                    r#"
                    SELECT id, guild_id, ticket_number, category_id, channel_id, opener_id,
                           status, form_answers_json, claimed_by, closed_by, transcript,
                           created_at_ms, closed_at_ms
                    FROM tickets
                    WHERE channel_id = ?1
                    ORDER BY id DESC
                    LIMIT 1
                    "#,
                    [ch_id],
                    map_ticket_row,
                )
                .optional()
                .map_err(StoreError::from)
            })
            .await
    }

    pub async fn get_ticket_by_id(
        &self,
        guild_id: &str,
        id: i64,
    ) -> Result<Option<TicketRecord>, StoreError> {
        if guild_id.is_empty() {
            return Ok(None);
        }

        let gid = guild_id.to_string();
        self.db
            .call(move |conn| {
                conn.query_row(
                    r#"
                    SELECT id, guild_id, ticket_number, category_id, channel_id, opener_id,
                           status, form_answers_json, claimed_by, closed_by, transcript,
                           created_at_ms, closed_at_ms
                    FROM tickets
                    WHERE guild_id = ?1 AND id = ?2
                    "#,
                    params![gid, id],
                    map_ticket_row,
                )
                .optional()
                .map_err(StoreError::from)
            })
            .await
    }

    pub async fn claim_ticket(
        &self,
        guild_id: &str,
        ticket_id: i64,
        claimed_by: &str,
    ) -> Result<bool, StoreError> {
        if guild_id.is_empty() || claimed_by.is_empty() {
            return Err(StoreError::Validation(
                "claim_ticket: guild_id and claimed_by are required".to_string(),
            ));
        }

        let gid = guild_id.to_string();
        let claimer = claimed_by.to_string();
        self.db
            .call_mut(move |conn| {
                let changed = conn.execute(
                    "UPDATE tickets SET claimed_by = ?1 WHERE guild_id = ?2 AND id = ?3 AND status = 'open' AND claimed_by = ''",
                    params![claimer, gid, ticket_id],
                )?;
                Ok(changed > 0)
            })
            .await
    }

    pub async fn close_ticket(
        &self,
        guild_id: &str,
        ticket_id: i64,
        closed_by: &str,
        transcript: &str,
        closed_at_ms: i64,
    ) -> Result<bool, StoreError> {
        if guild_id.is_empty() || closed_by.is_empty() {
            return Err(StoreError::Validation(
                "close_ticket: guild_id and closed_by are required".to_string(),
            ));
        }

        let gid = guild_id.to_string();
        let closer = closed_by.to_string();
        let trans = transcript.to_string();
        self.db
            .call_mut(move |conn| {
                let changed = conn.execute(
                    r#"
                    UPDATE tickets
                    SET status = 'closed',
                        closed_by = ?1,
                        transcript = ?2,
                        closed_at_ms = ?3
                    WHERE guild_id = ?4 AND id = ?5 AND status = 'open'
                    "#,
                    params![closer, trans, closed_at_ms, gid, ticket_id],
                )?;
                Ok(changed > 0)
            })
            .await
    }
}

fn map_category_row(row: &rusqlite::Row<'_>) -> Result<TicketCategory, rusqlite::Error> {
    let staff_json: String = row.get(5)?;
    let questions_json: String = row.get(8)?;
    Ok(TicketCategory {
        id: row.get(0)?,
        guild_id: row.get(1)?,
        slug: row.get(2)?,
        name: row.get(3)?,
        description: row.get(4)?,
        staff_role_ids: parse_json_or_warn(
            "ticket_categories",
            "staff_role_ids",
            &staff_json,
            Vec::new,
        ),
        log_channel_id: row.get(6)?,
        parent_category_id: row.get(7)?,
        questions: parse_json_or_warn("ticket_categories", "questions", &questions_json, Vec::new),
        enabled: row.get::<_, i64>(9)? != 0,
        created_at_ms: row.get(10)?,
    })
}

fn map_ticket_row(row: &rusqlite::Row<'_>) -> Result<TicketRecord, rusqlite::Error> {
    let answers_json: String = row.get(7)?;
    Ok(TicketRecord {
        id: row.get(0)?,
        guild_id: row.get(1)?,
        ticket_number: row.get(2)?,
        category_id: row.get(3)?,
        channel_id: row.get(4)?,
        opener_id: row.get(5)?,
        status: row.get(6)?,
        form_answers: parse_json_or_warn("tickets", "form_answers", &answers_json, Vec::new),
        claimed_by: row.get(8)?,
        closed_by: row.get(9)?,
        transcript: row.get(10)?,
        created_at_ms: row.get(11)?,
        closed_at_ms: row.get(12)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ticket_lifecycle_and_atomic_counter() {
        let db = SqliteDb::open(":memory:").unwrap();
        db.migrate().unwrap();
        let repo = TicketRepo::new(db);

        let cat = repo
            .upsert_category(
                NewTicketCategory {
                    guild_id: "g1".to_string(),
                    slug: "Support".to_string(),
                    name: "Support".to_string(),
                    description: "General help".to_string(),
                    staff_role_ids: vec!["r-staff".to_string()],
                    log_channel_id: "ch-log".to_string(),
                    parent_category_id: "cat-1".to_string(),
                    questions: vec!["Issue?".to_string()],
                    enabled: true,
                },
                1000,
            )
            .await
            .unwrap();
        assert_eq!(cat.slug, "support");

        let t1 = repo
            .create_ticket_atomic("g1", cat.id, "ch-t1", "u1", &["Broken".to_string()], 1001)
            .await
            .unwrap();
        let t2 = repo
            .create_ticket_atomic("g1", cat.id, "ch-t2", "u1", &["Other".to_string()], 1002)
            .await
            .unwrap();
        assert_eq!(t1.ticket_number, 1);
        assert_eq!(t2.ticket_number, 2);
        assert_eq!(
            repo.count_open_tickets_by_opener("g1", "u1").await.unwrap(),
            2
        );

        assert!(repo.claim_ticket("g1", t1.id, "mod-1").await.unwrap());
        assert!(repo
            .close_ticket("g1", t1.id, "mod-1", "transcript", 2000)
            .await
            .unwrap());
        assert!(!repo.claim_ticket("g1", t1.id, "mod-2").await.unwrap());
        assert_eq!(
            repo.count_open_tickets_by_opener("g1", "u1").await.unwrap(),
            1
        );
    }

    #[tokio::test]
    async fn ticket_atomic_with_limit_enforces_cap_inside_tx() {
        let db = SqliteDb::open(":memory:").unwrap();
        db.migrate().unwrap();
        let repo = TicketRepo::new(db);

        let cat = repo
            .upsert_category(
                NewTicketCategory {
                    guild_id: "g1".to_string(),
                    slug: "support".to_string(),
                    name: "Support".to_string(),
                    description: String::new(),
                    staff_role_ids: Vec::new(),
                    log_channel_id: String::new(),
                    parent_category_id: String::new(),
                    questions: Vec::new(),
                    enabled: true,
                },
                1000,
            )
            .await
            .unwrap();

        let t1 = repo
            .create_ticket_atomic_with_limit("g1", cat.id, "ch-1", "u1", &[], 1001, 2)
            .await
            .unwrap();
        let t2 = repo
            .create_ticket_atomic_with_limit("g1", cat.id, "ch-2", "u1", &[], 1002, 2)
            .await
            .unwrap();
        assert_eq!(t1.ticket_number, 1);
        assert_eq!(t2.ticket_number, 2);

        let err = repo
            .create_ticket_atomic_with_limit("g1", cat.id, "ch-3", "u1", &[], 1003, 2)
            .await
            .unwrap_err();
        assert!(matches!(err, StoreError::Validation(_)));
        assert!(err.to_string().contains("maximum 2"));
        assert_eq!(
            repo.count_open_tickets_by_opener("g1", "u1").await.unwrap(),
            2
        );

        // Closing one allows creating another, and ticket_number did not skip #3
        assert!(repo
            .close_ticket("g1", t1.id, "mod-1", "", 1004)
            .await
            .unwrap());
        let t3 = repo
            .create_ticket_atomic_with_limit("g1", cat.id, "ch-4", "u1", &[], 1005, 2)
            .await
            .unwrap();
        assert_eq!(t3.ticket_number, 3);
    }
}
