use chrono::Utc;
use rusqlite::{params, Connection, OptionalExtension, Row, TransactionBehavior};

use super::{SqliteDb, StoreError};

const DEFAULT_RING: &str = "Gold Ring";
const ROULETTE_GAME: &str = "roulette";
const ROULETTE_INITIAL_POINTS: i64 = 100;
const ROULETTE_STIMULUS_POINTS: i64 = 50;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserInteractionSummary {
    pub total_given: i64,
    pub total_received: i64,
    pub given_by_action: Vec<(String, i64)>,
    pub received_by_action: Vec<(String, i64)>,
    pub favorite_action: Option<(String, i64)>,
    pub top_partner: Option<(String, i64)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarriageRecord {
    pub user_a: String,
    pub user_b: String,
    pub married_at_ms: i64,
    pub ring: String,
}

impl MarriageRecord {
    pub fn partner_of(&self, user_id: &str) -> &str {
        if self.user_a == user_id {
            &self.user_b
        } else {
            &self.user_a
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MarriageProposal {
    pub id: i64,
    pub proposer_id: String,
    pub target_id: String,
    pub ring: String,
    pub status: String,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FamilyInfo {
    pub parents: Vec<(String, i64)>,
    pub children: Vec<(String, i64)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfessionSettings {
    pub guild_id: String,
    pub channel_id: String,
    pub approval_channel_id: String,
    pub require_approval: bool,
    pub allow_replies: bool,
    pub next_number: i64,
}

impl Default for ConfessionSettings {
    fn default() -> Self {
        Self {
            guild_id: String::new(),
            channel_id: String::new(),
            approval_channel_id: String::new(),
            require_approval: false,
            allow_replies: true,
            next_number: 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfessionRecord {
    pub id: i64,
    pub guild_id: String,
    pub confession_number: i64,
    pub author_id: String,
    pub content: String,
    pub status: String,
    pub message_id: String,
    pub thread_id: String,
    pub reviewer_id: String,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameOutcome {
    Win,
    Loss,
    Draw,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GameStats {
    pub user_id: String,
    pub game: String,
    pub wins: i64,
    pub losses: i64,
    pub draws: i64,
    pub points: i64,
    pub streak: i64,
    pub best_streak: i64,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouletteUpdate {
    pub stats: GameStats,
    pub stimulus_granted: bool,
}

#[derive(Debug, Clone)]
pub struct FunRepo {
    db: SqliteDb,
}

impl FunRepo {
    pub fn new(db: SqliteDb) -> Self {
        Self { db }
    }

    pub async fn increment_interaction(
        &self,
        actor_id: &str,
        target_id: &str,
        action: &str,
    ) -> Result<i64, StoreError> {
        let actor_id = require_non_empty(actor_id, "increment_interaction: actor_id")?;
        let target_id = require_non_empty(target_id, "increment_interaction: target_id")?;
        let action =
            require_non_empty(action, "increment_interaction: action")?.to_ascii_lowercase();
        let now_ms = now_millis();

        const QUERY: &str = r#"
            INSERT INTO interaction_counters (actor_id, target_id, action, count, updated_at_ms)
            VALUES (?1, ?2, ?3, 1, ?4)
            ON CONFLICT(actor_id, target_id, action) DO UPDATE SET
                count = count + 1,
                updated_at_ms = excluded.updated_at_ms
            RETURNING count
        "#;

        self.db
            .call_mut(move |conn| {
                let count: i64 =
                    conn.query_row(QUERY, params![actor_id, target_id, action, now_ms], |row| {
                        row.get(0)
                    })?;
                Ok(count)
            })
            .await
    }

    pub async fn get_user_interaction_summary(
        &self,
        user_id: &str,
    ) -> Result<UserInteractionSummary, StoreError> {
        let user_id = require_non_empty(user_id, "get_user_interaction_summary: user_id")?;

        const GIVEN_QUERY: &str = r#"
            SELECT action, SUM(count) AS total
            FROM interaction_counters
            WHERE actor_id = ?1
            GROUP BY action
            ORDER BY total DESC, action ASC
        "#;
        const RECEIVED_QUERY: &str = r#"
            SELECT action, SUM(count) AS total
            FROM interaction_counters
            WHERE target_id = ?1
            GROUP BY action
            ORDER BY total DESC, action ASC
        "#;
        const TOP_PARTNER_QUERY: &str = r#"
            SELECT partner_id, SUM(count) AS total
            FROM (
                SELECT target_id AS partner_id, count
                FROM interaction_counters
                WHERE actor_id = ?1 AND target_id != ?1
                UNION ALL
                SELECT actor_id AS partner_id, count
                FROM interaction_counters
                WHERE target_id = ?1 AND actor_id != ?1
            )
            GROUP BY partner_id
            ORDER BY total DESC, partner_id ASC
            LIMIT 1
        "#;

        self.db
            .call(move |conn| {
                let given_by_action = query_action_totals(conn, GIVEN_QUERY, &user_id)?;
                let received_by_action = query_action_totals(conn, RECEIVED_QUERY, &user_id)?;
                let total_given = given_by_action.iter().map(|(_, count)| *count).sum();
                let total_received = received_by_action.iter().map(|(_, count)| *count).sum();
                let favorite_action = given_by_action.first().cloned();
                let top_partner = conn
                    .query_row(TOP_PARTNER_QUERY, [&user_id], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
                    })
                    .optional()?;

                Ok(UserInteractionSummary {
                    total_given,
                    total_received,
                    given_by_action,
                    received_by_action,
                    favorite_action,
                    top_partner,
                })
            })
            .await
    }

    pub async fn create_proposal(
        &self,
        proposer_id: &str,
        target_id: &str,
        ring: &str,
    ) -> Result<MarriageProposal, StoreError> {
        let proposer_id = require_non_empty(proposer_id, "create_proposal: proposer_id")?;
        let target_id = require_non_empty(target_id, "create_proposal: target_id")?;
        if proposer_id == target_id {
            return Err(StoreError::Validation(
                "create_proposal: cannot propose to yourself".to_string(),
            ));
        }
        let ring_trimmed = ring.trim();
        let ring = if ring_trimmed.is_empty() {
            DEFAULT_RING.to_string()
        } else {
            ring_trimmed.to_string()
        };
        let now_ms = now_millis();

        self.db
            .call_mut(move |conn| {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                if is_married(&tx, &proposer_id)? {
                    return Err(StoreError::Validation(
                        "create_proposal: proposer is already married".to_string(),
                    ));
                }
                if is_married(&tx, &target_id)? {
                    return Err(StoreError::Validation(
                        "create_proposal: target is already married".to_string(),
                    ));
                }

                tx.execute(
                    r#"
                    INSERT INTO marriage_proposals (proposer_id, target_id, ring, status, created_at_ms)
                    VALUES (?1, ?2, ?3, 'pending', ?4)
                    "#,
                    params![proposer_id, target_id, ring, now_ms],
                )?;
                let id = tx.last_insert_rowid();
                tx.commit()?;

                Ok(MarriageProposal {
                    id,
                    proposer_id,
                    target_id,
                    ring,
                    status: "pending".to_string(),
                    created_at_ms: now_ms,
                })
            })
            .await
    }

    pub async fn get_proposal(
        &self,
        proposal_id: i64,
    ) -> Result<Option<MarriageProposal>, StoreError> {
        const QUERY: &str = r#"
            SELECT id, proposer_id, target_id, ring, status, created_at_ms
            FROM marriage_proposals
            WHERE id = ?1
        "#;

        self.db
            .call(move |conn| {
                conn.query_row(QUERY, [proposal_id], map_proposal_row)
                    .optional()
                    .map_err(StoreError::from)
            })
            .await
    }

    pub async fn accept_proposal(
        &self,
        proposal_id: i64,
        acceptor_id: &str,
    ) -> Result<MarriageRecord, StoreError> {
        let acceptor_id = require_non_empty(acceptor_id, "accept_proposal: acceptor_id")?;
        let now_ms = now_millis();

        const SELECT_PROPOSAL: &str = r#"
            SELECT id, proposer_id, target_id, ring, status, created_at_ms
            FROM marriage_proposals
            WHERE id = ?1
        "#;

        self.db
            .call_mut(move |conn| {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let proposal = tx
                    .query_row(SELECT_PROPOSAL, [proposal_id], map_proposal_row)
                    .optional()?
                    .ok_or_else(|| {
                        StoreError::Validation("accept_proposal: proposal not found".to_string())
                    })?;

                if proposal.status != "pending" {
                    return Err(StoreError::Validation(format!(
                        "accept_proposal: proposal is already {}",
                        proposal.status
                    )));
                }
                if proposal.target_id != acceptor_id {
                    return Err(StoreError::Validation(
                        "accept_proposal: only the target may accept this proposal".to_string(),
                    ));
                }
                if is_married(&tx, &proposal.proposer_id)? {
                    return Err(StoreError::Validation(
                        "accept_proposal: proposer is already married".to_string(),
                    ));
                }
                if is_married(&tx, &proposal.target_id)? {
                    return Err(StoreError::Validation(
                        "accept_proposal: target is already married".to_string(),
                    ));
                }

                tx.execute(
                    "UPDATE marriage_proposals SET status = 'accepted' WHERE id = ?1",
                    [proposal_id],
                )?;

                let (user_a, user_b) = if proposal.proposer_id <= proposal.target_id {
                    (proposal.proposer_id, proposal.target_id)
                } else {
                    (proposal.target_id, proposal.proposer_id)
                };

                tx.execute(
                    r#"
                    INSERT INTO marriages (user_a, user_b, married_at_ms, ring)
                    VALUES (?1, ?2, ?3, ?4)
                    "#,
                    params![user_a, user_b, now_ms, proposal.ring],
                )?;
                tx.commit()?;

                Ok(MarriageRecord {
                    user_a,
                    user_b,
                    married_at_ms: now_ms,
                    ring: proposal.ring,
                })
            })
            .await
    }

    pub async fn decline_proposal(
        &self,
        proposal_id: i64,
        decliner_id: &str,
    ) -> Result<MarriageProposal, StoreError> {
        let decliner_id = require_non_empty(decliner_id, "decline_proposal: decliner_id")?;

        const SELECT_PROPOSAL: &str = r#"
            SELECT id, proposer_id, target_id, ring, status, created_at_ms
            FROM marriage_proposals
            WHERE id = ?1
        "#;

        self.db
            .call_mut(move |conn| {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let mut proposal = tx
                    .query_row(SELECT_PROPOSAL, [proposal_id], map_proposal_row)
                    .optional()?
                    .ok_or_else(|| {
                        StoreError::Validation("decline_proposal: proposal not found".to_string())
                    })?;

                if proposal.status != "pending" {
                    return Err(StoreError::Validation(format!(
                        "decline_proposal: proposal is already {}",
                        proposal.status
                    )));
                }
                if decliner_id != proposal.target_id && decliner_id != proposal.proposer_id {
                    return Err(StoreError::Validation(
                        "decline_proposal: only the proposer or target may decline this proposal"
                            .to_string(),
                    ));
                }

                tx.execute(
                    "UPDATE marriage_proposals SET status = 'declined' WHERE id = ?1",
                    [proposal_id],
                )?;
                tx.commit()?;

                proposal.status = "declined".to_string();
                Ok(proposal)
            })
            .await
    }

    pub async fn get_marriage(&self, user_id: &str) -> Result<Option<MarriageRecord>, StoreError> {
        let user_id = require_non_empty(user_id, "get_marriage: user_id")?;

        self.db
            .call(move |conn| find_marriage(conn, &user_id))
            .await
    }

    pub async fn divorce(&self, user_id: &str) -> Result<Option<MarriageRecord>, StoreError> {
        let user_id = require_non_empty(user_id, "divorce: user_id")?;

        self.db
            .call_mut(move |conn| {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let existing = find_marriage(&tx, &user_id)?;
                if let Some(ref record) = existing {
                    tx.execute(
                        "DELETE FROM marriages WHERE user_a = ?1 AND user_b = ?2",
                        params![record.user_a, record.user_b],
                    )?;
                }
                tx.commit()?;
                Ok(existing)
            })
            .await
    }

    pub async fn adopt(&self, parent_id: &str, child_id: &str) -> Result<(), StoreError> {
        let parent_id = require_non_empty(parent_id, "adopt: parent_id")?;
        let child_id = require_non_empty(child_id, "adopt: child_id")?;
        if parent_id == child_id {
            return Err(StoreError::Validation(
                "adopt: cannot adopt yourself".to_string(),
            ));
        }
        let now_ms = now_millis();

        self.db
            .call_mut(move |conn| {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let exists: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM adoptions WHERE parent_id = ?1 AND child_id = ?2",
                    params![parent_id, child_id],
                    |row| row.get(0),
                )?;
                if exists > 0 {
                    return Err(StoreError::Validation(
                        "adopt: adoption relationship already exists".to_string(),
                    ));
                }

                // Prevent cycles of any length: reject if `parent_id` is already a descendant of `child_id`.
                let creates_cycle: i64 = tx.query_row(
                    r#"
                    WITH RECURSIVE descendants(id) AS (
                        SELECT child_id FROM adoptions WHERE parent_id = ?1
                        UNION
                        SELECT a.child_id FROM adoptions a
                        INNER JOIN descendants d ON a.parent_id = d.id
                    )
                    SELECT COUNT(*) FROM descendants WHERE id = ?2
                    "#,
                    params![child_id, parent_id],
                    |row| row.get(0),
                )?;
                if creates_cycle > 0 {
                    return Err(StoreError::Validation(
                        "adopt: cannot adopt your own ancestor".to_string(),
                    ));
                }

                tx.execute(
                    r#"
                    INSERT INTO adoptions (parent_id, child_id, adopted_at_ms)
                    VALUES (?1, ?2, ?3)
                    "#,
                    params![parent_id, child_id, now_ms],
                )?;
                tx.commit()?;
                Ok(())
            })
            .await
    }

    pub async fn get_family(&self, user_id: &str) -> Result<FamilyInfo, StoreError> {
        let user_id = require_non_empty(user_id, "get_family: user_id")?;

        const PARENTS_QUERY: &str = r#"
            SELECT parent_id, adopted_at_ms
            FROM adoptions
            WHERE child_id = ?1
            ORDER BY adopted_at_ms ASC, parent_id ASC
        "#;
        const CHILDREN_QUERY: &str = r#"
            SELECT child_id, adopted_at_ms
            FROM adoptions
            WHERE parent_id = ?1
            ORDER BY adopted_at_ms ASC, child_id ASC
        "#;

        self.db
            .call(move |conn| {
                let parents = query_id_timestamps(conn, PARENTS_QUERY, &user_id)?;
                let children = query_id_timestamps(conn, CHILDREN_QUERY, &user_id)?;
                Ok(FamilyInfo { parents, children })
            })
            .await
    }

    pub async fn get_confession_settings(
        &self,
        guild_id: &str,
    ) -> Result<ConfessionSettings, StoreError> {
        let guild_id = require_non_empty(guild_id, "get_confession_settings: guild_id")?;

        const QUERY: &str = r#"
            SELECT guild_id, channel_id, approval_channel_id, require_approval, allow_replies, next_number
            FROM confession_settings
            WHERE guild_id = ?1
        "#;

        self.db
            .call(move |conn| {
                let row = conn
                    .query_row(QUERY, [&guild_id], map_confession_settings_row)
                    .optional()?;
                Ok(row.unwrap_or_else(|| ConfessionSettings {
                    guild_id,
                    ..ConfessionSettings::default()
                }))
            })
            .await
    }

    pub async fn upsert_confession_settings(
        &self,
        settings: ConfessionSettings,
    ) -> Result<(), StoreError> {
        let guild_id =
            require_non_empty(&settings.guild_id, "upsert_confession_settings: guild_id")?;
        let channel_id = settings.channel_id.trim().to_string();
        let approval_channel_id = settings.approval_channel_id.trim().to_string();
        let require_approval = i64::from(settings.require_approval);
        let allow_replies = i64::from(settings.allow_replies);
        let next_number = settings.next_number.max(1);

        const QUERY: &str = r#"
            INSERT INTO confession_settings (
                guild_id, channel_id, approval_channel_id, require_approval, allow_replies, next_number
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
            ON CONFLICT(guild_id) DO UPDATE SET
                channel_id = excluded.channel_id,
                approval_channel_id = excluded.approval_channel_id,
                require_approval = excluded.require_approval,
                allow_replies = excluded.allow_replies
        "#;

        self.db
            .call_mut(move |conn| {
                conn.execute(
                    QUERY,
                    params![
                        guild_id,
                        channel_id,
                        approval_channel_id,
                        require_approval,
                        allow_replies,
                        next_number,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn create_confession(
        &self,
        guild_id: &str,
        author_id: &str,
        content: &str,
        status: &str,
    ) -> Result<ConfessionRecord, StoreError> {
        let guild_id = require_non_empty(guild_id, "create_confession: guild_id")?;
        let author_id = require_non_empty(author_id, "create_confession: author_id")?;
        let content = require_non_empty(content, "create_confession: content")?;
        let status = require_non_empty(status, "create_confession: status")?;
        let now_ms = now_millis();

        self.db
            .call_mut(move |conn| {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                tx.execute(
                    r#"
                    INSERT OR IGNORE INTO confession_settings (
                        guild_id, channel_id, approval_channel_id, require_approval, allow_replies, next_number
                    ) VALUES (?1, '', '', 0, 1, 1)
                    "#,
                    [&guild_id],
                )?;
                let current_next: i64 = tx.query_row(
                    "SELECT next_number FROM confession_settings WHERE guild_id = ?1",
                    [&guild_id],
                    |row| row.get(0),
                )?;
                let confession_number = current_next.max(1);
                tx.execute(
                    "UPDATE confession_settings SET next_number = ?1 WHERE guild_id = ?2",
                    params![confession_number + 1, &guild_id],
                )?;

                tx.execute(
                    r#"
                    INSERT INTO confessions (
                        guild_id, confession_number, author_id, content, status,
                        message_id, thread_id, reviewer_id, created_at_ms
                    ) VALUES (?1, ?2, ?3, ?4, ?5, '', '', '', ?6)
                    "#,
                    params![guild_id, confession_number, author_id, content, status, now_ms],
                )?;
                let id = tx.last_insert_rowid();
                tx.commit()?;

                Ok(ConfessionRecord {
                    id,
                    guild_id,
                    confession_number,
                    author_id,
                    content,
                    status,
                    message_id: String::new(),
                    thread_id: String::new(),
                    reviewer_id: String::new(),
                    created_at_ms: now_ms,
                })
            })
            .await
    }

    pub async fn get_confession(&self, id: i64) -> Result<Option<ConfessionRecord>, StoreError> {
        const QUERY: &str = r#"
            SELECT id, guild_id, confession_number, author_id, content, status,
                   message_id, thread_id, reviewer_id, created_at_ms
            FROM confessions
            WHERE id = ?1
        "#;

        self.db
            .call(move |conn| {
                conn.query_row(QUERY, [id], map_confession_row)
                    .optional()
                    .map_err(StoreError::from)
            })
            .await
    }

    pub async fn claim_confession_for_review(
        &self,
        id: i64,
        guild_id: &str,
        new_status: &str,
        reviewer_id: &str,
    ) -> Result<Option<ConfessionRecord>, StoreError> {
        let guild_id = require_non_empty(guild_id, "claim_confession_for_review: guild_id")?;
        let new_status = require_non_empty(new_status, "claim_confession_for_review: new_status")?;
        let reviewer_id = reviewer_id.trim().to_string();

        const QUERY: &str = r#"
            UPDATE confessions
            SET status = ?1, reviewer_id = ?2
            WHERE id = ?3 AND guild_id = ?4 AND status = 'pending'
            RETURNING id, guild_id, confession_number, author_id, content, status,
                      message_id, thread_id, reviewer_id, created_at_ms
        "#;

        self.db
            .call_mut(move |conn| {
                conn.query_row(
                    QUERY,
                    params![new_status, reviewer_id, id, guild_id],
                    map_confession_row,
                )
                .optional()
                .map_err(StoreError::from)
            })
            .await
    }

    pub async fn revert_confession_to_pending(
        &self,
        id: i64,
        guild_id: &str,
    ) -> Result<bool, StoreError> {
        let guild_id = require_non_empty(guild_id, "revert_confession_to_pending: guild_id")?;

        const QUERY: &str = r#"
            UPDATE confessions
            SET status = 'pending', reviewer_id = ''
            WHERE id = ?1 AND guild_id = ?2 AND status = 'publishing'
        "#;

        self.db
            .call_mut(move |conn| {
                let changed = conn.execute(QUERY, params![id, guild_id])?;
                Ok(changed > 0)
            })
            .await
    }

    pub async fn update_confession_status_and_message(
        &self,
        id: i64,
        status: &str,
        message_id: &str,
        reviewer_id: &str,
    ) -> Result<Option<ConfessionRecord>, StoreError> {
        let status = require_non_empty(status, "update_confession_status_and_message: status")?;
        let message_id = message_id.trim().to_string();
        let reviewer_id = reviewer_id.trim().to_string();

        const UPDATE_QUERY: &str = r#"
            UPDATE confessions
            SET status = ?1, message_id = ?2, reviewer_id = ?3
            WHERE id = ?4
        "#;
        const SELECT_QUERY: &str = r#"
            SELECT id, guild_id, confession_number, author_id, content, status,
                   message_id, thread_id, reviewer_id, created_at_ms
            FROM confessions
            WHERE id = ?1
        "#;

        self.db
            .call_mut(move |conn| {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let changed =
                    tx.execute(UPDATE_QUERY, params![status, message_id, reviewer_id, id])?;
                let record = if changed == 0 {
                    None
                } else {
                    tx.query_row(SELECT_QUERY, [id], map_confession_row)
                        .optional()?
                };
                tx.commit()?;
                Ok(record)
            })
            .await
    }

    pub async fn set_confession_thread(&self, id: i64, thread_id: &str) -> Result<(), StoreError> {
        let thread_id = thread_id.trim().to_string();

        self.db
            .call_mut(move |conn| {
                conn.execute(
                    "UPDATE confessions SET thread_id = ?1 WHERE id = ?2",
                    params![thread_id, id],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn get_game_stats(&self, user_id: &str, game: &str) -> Result<GameStats, StoreError> {
        let user_id = require_non_empty(user_id, "get_game_stats: user_id")?;
        let game = require_non_empty(game, "get_game_stats: game")?.to_ascii_lowercase();

        self.db
            .call(move |conn| {
                let existing = find_game_stats(conn, &user_id, &game)?;
                Ok(existing.unwrap_or_else(|| default_game_stats(user_id, game)))
            })
            .await
    }

    pub async fn get_all_game_stats(&self, user_id: &str) -> Result<Vec<GameStats>, StoreError> {
        let user_id = require_non_empty(user_id, "get_all_game_stats: user_id")?;

        const QUERY: &str = r#"
            SELECT user_id, game, wins, losses, draws, points, streak, best_streak, updated_at_ms
            FROM fun_game_stats
            WHERE user_id = ?1
            ORDER BY game ASC
        "#;

        self.db
            .call(move |conn| {
                let mut stmt = conn.prepare(QUERY)?;
                let mut rows = stmt.query([&user_id])?;
                let mut out = Vec::new();
                while let Some(row) = rows.next()? {
                    out.push(map_game_stats_row(row)?);
                }
                Ok(out)
            })
            .await
    }

    pub async fn record_game_outcome(
        &self,
        user_id: &str,
        game: &str,
        outcome: GameOutcome,
    ) -> Result<GameStats, StoreError> {
        let user_id = require_non_empty(user_id, "record_game_outcome: user_id")?;
        let game = require_non_empty(game, "record_game_outcome: game")?.to_ascii_lowercase();
        let now_ms = now_millis();

        self.db
            .call_mut(move |conn| {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let mut stats = find_game_stats(&tx, &user_id, &game)?
                    .unwrap_or_else(|| default_game_stats(user_id, game));

                match outcome {
                    GameOutcome::Win => {
                        stats.wins += 1;
                        stats.streak += 1;
                        stats.best_streak = stats.best_streak.max(stats.streak);
                        stats.points += 10;
                    }
                    GameOutcome::Draw => {
                        stats.draws += 1;
                        stats.streak = 0;
                        stats.points += 3;
                    }
                    GameOutcome::Loss => {
                        stats.losses += 1;
                        stats.streak = 0;
                    }
                }
                stats.updated_at_ms = now_ms;

                upsert_game_stats(&tx, &stats)?;
                tx.commit()?;
                Ok(stats)
            })
            .await
    }

    pub async fn update_roulette_result(
        &self,
        user_id: &str,
        delta_points: i64,
        won: bool,
    ) -> Result<RouletteUpdate, StoreError> {
        self.update_roulette_result_checked(user_id, 0, delta_points, won)
            .await?
            .ok_or_else(|| {
                StoreError::Validation(
                    "update_roulette_result: unexpected balance rejection".to_string(),
                )
            })
    }

    pub async fn update_roulette_result_checked(
        &self,
        user_id: &str,
        wager: i64,
        delta_points: i64,
        won: bool,
    ) -> Result<Option<RouletteUpdate>, StoreError> {
        let user_id = require_non_empty(user_id, "update_roulette_result: user_id")?;
        let now_ms = now_millis();

        self.db
            .call_mut(move |conn| {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let mut stats = find_game_stats(&tx, &user_id, ROULETTE_GAME)?
                    .unwrap_or_else(|| default_game_stats(user_id, ROULETTE_GAME.to_string()));

                if wager > 0 && stats.points > 0 && wager > stats.points {
                    return Ok(None);
                }

                if won {
                    stats.wins += 1;
                    stats.streak += 1;
                    stats.best_streak = stats.best_streak.max(stats.streak);
                } else {
                    stats.losses += 1;
                    stats.streak = 0;
                }

                let mut new_points = stats.points.saturating_add(delta_points).max(0);
                let stimulus_granted = if new_points == 0 {
                    new_points = ROULETTE_STIMULUS_POINTS;
                    true
                } else {
                    false
                };

                stats.points = new_points;
                stats.updated_at_ms = now_ms;

                upsert_game_stats(&tx, &stats)?;
                tx.commit()?;

                Ok(Some(RouletteUpdate {
                    stats,
                    stimulus_granted,
                }))
            })
            .await
    }

    pub async fn delete_pending_confession(&self, id: i64) -> Result<bool, StoreError> {
        self.db
            .call_mut(move |conn| {
                let changed = conn.execute(
                    "DELETE FROM confessions WHERE id = ?1 AND status = 'pending'",
                    params![id],
                )?;
                Ok(changed > 0)
            })
            .await
    }
}

fn require_non_empty(value: &str, label: &str) -> Result<String, StoreError> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(StoreError::Validation(format!("{label} is required")));
    }
    Ok(trimmed.to_string())
}

fn now_millis() -> i64 {
    Utc::now().timestamp_millis()
}

fn query_key_i64_pairs(
    conn: &Connection,
    query: &str,
    user_id: &str,
) -> Result<Vec<(String, i64)>, StoreError> {
    let mut stmt = conn.prepare(query)?;
    let mut rows = stmt.query([user_id])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.push((row.get::<_, String>(0)?, row.get::<_, i64>(1)?));
    }
    Ok(out)
}

fn query_action_totals(
    conn: &Connection,
    query: &str,
    user_id: &str,
) -> Result<Vec<(String, i64)>, StoreError> {
    query_key_i64_pairs(conn, query, user_id)
}

fn query_id_timestamps(
    conn: &Connection,
    query: &str,
    user_id: &str,
) -> Result<Vec<(String, i64)>, StoreError> {
    query_key_i64_pairs(conn, query, user_id)
}

fn is_married(conn: &Connection, user_id: &str) -> Result<bool, StoreError> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM marriages WHERE user_a = ?1 OR user_b = ?1",
        [user_id],
        |row| row.get(0),
    )?;
    Ok(count > 0)
}

fn find_marriage(conn: &Connection, user_id: &str) -> Result<Option<MarriageRecord>, StoreError> {
    const QUERY: &str = r#"
        SELECT user_a, user_b, married_at_ms, ring
        FROM marriages
        WHERE user_a = ?1 OR user_b = ?1
        LIMIT 1
    "#;
    conn.query_row(QUERY, [user_id], map_marriage_row)
        .optional()
        .map_err(StoreError::from)
}

fn default_game_stats(user_id: String, game: String) -> GameStats {
    let points = if game == ROULETTE_GAME {
        ROULETTE_INITIAL_POINTS
    } else {
        0
    };
    GameStats {
        user_id,
        game,
        wins: 0,
        losses: 0,
        draws: 0,
        points,
        streak: 0,
        best_streak: 0,
        updated_at_ms: 0,
    }
}

fn find_game_stats(
    conn: &Connection,
    user_id: &str,
    game: &str,
) -> Result<Option<GameStats>, StoreError> {
    const QUERY: &str = r#"
        SELECT user_id, game, wins, losses, draws, points, streak, best_streak, updated_at_ms
        FROM fun_game_stats
        WHERE user_id = ?1 AND game = ?2
    "#;
    conn.query_row(QUERY, params![user_id, game], map_game_stats_row)
        .optional()
        .map_err(StoreError::from)
}

fn upsert_game_stats(conn: &Connection, stats: &GameStats) -> Result<(), StoreError> {
    const QUERY: &str = r#"
        INSERT INTO fun_game_stats (
            user_id, game, wins, losses, draws, points, streak, best_streak, updated_at_ms
        ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
        ON CONFLICT(user_id, game) DO UPDATE SET
            wins = excluded.wins,
            losses = excluded.losses,
            draws = excluded.draws,
            points = excluded.points,
            streak = excluded.streak,
            best_streak = excluded.best_streak,
            updated_at_ms = excluded.updated_at_ms
    "#;
    conn.execute(
        QUERY,
        params![
            stats.user_id,
            stats.game,
            stats.wins,
            stats.losses,
            stats.draws,
            stats.points,
            stats.streak,
            stats.best_streak,
            stats.updated_at_ms,
        ],
    )?;
    Ok(())
}

fn map_marriage_row(row: &Row<'_>) -> Result<MarriageRecord, rusqlite::Error> {
    Ok(MarriageRecord {
        user_a: row.get(0)?,
        user_b: row.get(1)?,
        married_at_ms: row.get(2)?,
        ring: row.get(3)?,
    })
}

fn map_proposal_row(row: &Row<'_>) -> Result<MarriageProposal, rusqlite::Error> {
    Ok(MarriageProposal {
        id: row.get(0)?,
        proposer_id: row.get(1)?,
        target_id: row.get(2)?,
        ring: row.get(3)?,
        status: row.get(4)?,
        created_at_ms: row.get(5)?,
    })
}

fn map_confession_settings_row(row: &Row<'_>) -> Result<ConfessionSettings, rusqlite::Error> {
    let require_approval: i64 = row.get(3)?;
    let allow_replies: i64 = row.get(4)?;
    Ok(ConfessionSettings {
        guild_id: row.get(0)?,
        channel_id: row.get(1)?,
        approval_channel_id: row.get(2)?,
        require_approval: require_approval != 0,
        allow_replies: allow_replies != 0,
        next_number: row.get(5)?,
    })
}

fn map_confession_row(row: &Row<'_>) -> Result<ConfessionRecord, rusqlite::Error> {
    Ok(ConfessionRecord {
        id: row.get(0)?,
        guild_id: row.get(1)?,
        confession_number: row.get(2)?,
        author_id: row.get(3)?,
        content: row.get(4)?,
        status: row.get(5)?,
        message_id: row.get(6)?,
        thread_id: row.get(7)?,
        reviewer_id: row.get(8)?,
        created_at_ms: row.get(9)?,
    })
}

fn map_game_stats_row(row: &Row<'_>) -> Result<GameStats, rusqlite::Error> {
    Ok(GameStats {
        user_id: row.get(0)?,
        game: row.get(1)?,
        wins: row.get(2)?,
        losses: row.get(3)?,
        draws: row.get(4)?,
        points: row.get(5)?,
        streak: row.get(6)?,
        best_streak: row.get(7)?,
        updated_at_ms: row.get(8)?,
    })
}
