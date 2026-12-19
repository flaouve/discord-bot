use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{SqliteDb, StoreError};

pub const GLOBAL_SNAPSHOT_LIMIT: usize = 40;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SnapshotPeriod {
    Hourly,
    Daily,
    Weekly,
    Yearly,
    Manual,
}

impl SnapshotPeriod {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Hourly => "hourly",
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::Yearly => "yearly",
            Self::Manual => "manual",
        }
    }

    pub fn from_str_opt(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "hourly" => Some(Self::Hourly),
            "daily" => Some(Self::Daily),
            "weekly" => Some(Self::Weekly),
            "yearly" => Some(Self::Yearly),
            "manual" => Some(Self::Manual),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotQuota {
    pub guild_id: String,
    pub hourly_quota: i64,
    pub daily_quota: i64,
    pub weekly_quota: i64,
    pub yearly_quota: i64,
}

impl Default for SnapshotQuota {
    fn default() -> Self {
        Self::default_for("")
    }
}

impl SnapshotQuota {
    pub fn default_for(guild_id: impl Into<String>) -> Self {
        Self {
            guild_id: guild_id.into(),
            hourly_quota: 10,
            daily_quota: 3,
            weekly_quota: 2,
            yearly_quota: 2,
        }
    }

    pub fn quota_for_period(&self, period: SnapshotPeriod) -> i64 {
        match period {
            SnapshotPeriod::Hourly => self.hourly_quota,
            SnapshotPeriod::Daily => self.daily_quota,
            SnapshotPeriod::Weekly => self.weekly_quota,
            SnapshotPeriod::Yearly => self.yearly_quota,
            SnapshotPeriod::Manual => GLOBAL_SNAPSHOT_LIMIT as i64,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSnapshot {
    pub guild_id: String,
    pub period: SnapshotPeriod,
    pub label: String,
    pub created_by: String,
    pub data_json: String,
    pub role_count: i64,
    pub channel_count: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotSummary {
    pub id: i64,
    pub guild_id: String,
    pub period: SnapshotPeriod,
    pub label: String,
    pub created_by: String,
    pub role_count: i64,
    pub channel_count: i64,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotRecord {
    pub id: i64,
    pub guild_id: String,
    pub period: SnapshotPeriod,
    pub label: String,
    pub created_by: String,
    pub data_json: String,
    pub role_count: i64,
    pub channel_count: i64,
    pub created_at_ms: i64,
}

#[derive(Debug)]
pub struct SnapshotRepo {
    db: SqliteDb,
    global_limit: usize,
}

impl SnapshotRepo {
    pub fn new(db: SqliteDb) -> Self {
        Self::with_global_limit(db, GLOBAL_SNAPSHOT_LIMIT)
    }

    pub fn with_global_limit(db: SqliteDb, global_limit: usize) -> Self {
        Self {
            db,
            global_limit: global_limit.max(1),
        }
    }

    pub fn global_limit(&self) -> usize {
        self.global_limit
    }

    pub async fn get_quotas(&self, guild_id: &str) -> Result<SnapshotQuota, StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "snapshot repo get_quotas: guild_id is required".to_string(),
            ));
        }

        let gid = guild_id.to_string();
        self.db
            .call(move |conn| {
                let row = conn
                    .query_row(
                        "SELECT guild_id, hourly_quota, daily_quota, weekly_quota, yearly_quota FROM snapshot_quotas WHERE guild_id = ?1",
                        [&gid],
                        |row| {
                            Ok(SnapshotQuota {
                                guild_id: row.get(0)?,
                                hourly_quota: row.get(1)?,
                                daily_quota: row.get(2)?,
                                weekly_quota: row.get(3)?,
                                yearly_quota: row.get(4)?,
                            })
                        },
                    )
                    .optional()?;
                Ok(row.unwrap_or_else(|| SnapshotQuota::default_for(gid)))
            })
            .await
    }

    pub async fn set_quotas(&self, quota: SnapshotQuota) -> Result<(), StoreError> {
        if quota.guild_id.is_empty() {
            return Err(StoreError::Validation(
                "snapshot repo set_quotas: guild_id is required".to_string(),
            ));
        }
        if quota.hourly_quota < 0
            || quota.daily_quota < 0
            || quota.weekly_quota < 0
            || quota.yearly_quota < 0
        {
            return Err(StoreError::Validation(
                "snapshot quotas cannot be negative".to_string(),
            ));
        }
        let sum = quota
            .hourly_quota
            .saturating_add(quota.daily_quota)
            .saturating_add(quota.weekly_quota)
            .saturating_add(quota.yearly_quota);
        let global_limit = self.global_limit;
        if sum > global_limit as i64 {
            return Err(StoreError::Validation(format!(
                "total periodic snapshot quotas ({sum}) cannot exceed global limit of {global_limit}"
            )));
        }

        const QUERY: &str = r#"
            INSERT INTO snapshot_quotas (guild_id, hourly_quota, daily_quota, weekly_quota, yearly_quota)
            VALUES (?1, ?2, ?3, ?4, ?5)
            ON CONFLICT(guild_id) DO UPDATE SET
                hourly_quota = excluded.hourly_quota,
                daily_quota = excluded.daily_quota,
                weekly_quota = excluded.weekly_quota,
                yearly_quota = excluded.yearly_quota
        "#;

        self.db
            .call_mut(move |conn| {
                conn.execute(
                    QUERY,
                    params![
                        quota.guild_id,
                        quota.hourly_quota,
                        quota.daily_quota,
                        quota.weekly_quota,
                        quota.yearly_quota,
                    ],
                )?;
                Ok(())
            })
            .await
    }

    pub async fn save_snapshot_with_retention(
        &self,
        snap: NewSnapshot,
        now_ms: i64,
    ) -> Result<SnapshotRecord, StoreError> {
        if snap.guild_id.is_empty() {
            return Err(StoreError::Validation(
                "save_snapshot_with_retention: guild_id is required".to_string(),
            ));
        }

        let global_limit = self.global_limit as i64;
        self.db
            .call_mut(move |conn| {
                let tx = conn.transaction()?;

                let quota_row = tx
                    .query_row(
                        "SELECT guild_id, hourly_quota, daily_quota, weekly_quota, yearly_quota FROM snapshot_quotas WHERE guild_id = ?1",
                        [&snap.guild_id],
                        |row| {
                            Ok(SnapshotQuota {
                                guild_id: row.get(0)?,
                                hourly_quota: row.get(1)?,
                                daily_quota: row.get(2)?,
                                weekly_quota: row.get(3)?,
                                yearly_quota: row.get(4)?,
                            })
                        },
                    )
                    .optional()?
                    .unwrap_or_else(|| SnapshotQuota::default_for(&snap.guild_id));

                let period_str = snap.period.as_str();
                let period_quota = quota_row.quota_for_period(snap.period);
                if snap.period != SnapshotPeriod::Manual && period_quota <= 0 {
                    return Err(StoreError::Validation(format!(
                        "snapshot quota for period '{period_str}' is 0"
                    )));
                }

                tx.execute(
                    r#"
                    INSERT INTO snapshots (
                        guild_id, period, label, created_by, data_json,
                        role_count, channel_count, created_at_ms
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                    "#,
                    params![
                        snap.guild_id,
                        period_str,
                        snap.label,
                        snap.created_by,
                        snap.data_json,
                        snap.role_count,
                        snap.channel_count,
                        now_ms,
                    ],
                )?;
                let inserted_id = tx.last_insert_rowid();

                if snap.period != SnapshotPeriod::Manual {
                    tx.execute(
                        r#"
                        DELETE FROM snapshots
                        WHERE id IN (
                            SELECT id FROM snapshots
                            WHERE guild_id = ?1 AND period = ?2
                            ORDER BY created_at_ms DESC, id DESC
                            LIMIT -1 OFFSET ?3
                        )
                        "#,
                        params![snap.guild_id, period_str, period_quota],
                    )?;
                }

                tx.execute(
                    r#"
                    DELETE FROM snapshots
                    WHERE id IN (
                        SELECT id FROM snapshots
                        WHERE guild_id = ?1
                        ORDER BY created_at_ms DESC, id DESC
                        LIMIT -1 OFFSET ?2
                    )
                    "#,
                    params![snap.guild_id, global_limit],
                )?;

                tx.commit()?;

                Ok(SnapshotRecord {
                    id: inserted_id,
                    guild_id: snap.guild_id,
                    period: snap.period,
                    label: snap.label,
                    created_by: snap.created_by,
                    data_json: snap.data_json,
                    role_count: snap.role_count,
                    channel_count: snap.channel_count,
                    created_at_ms: now_ms,
                })
            })
            .await
    }

    pub async fn list(&self, guild_id: &str) -> Result<Vec<SnapshotSummary>, StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "snapshot repo list: guild_id is required".to_string(),
            ));
        }

        const QUERY: &str = r#"
            SELECT id, guild_id, period, label, created_by, role_count, channel_count, created_at_ms
            FROM snapshots
            WHERE guild_id = ?1
            ORDER BY created_at_ms DESC, id DESC
        "#;

        let gid = guild_id.to_string();
        self.db
            .call(move |conn| {
                let mut stmt = conn.prepare(QUERY)?;
                let mut rows = stmt.query([gid])?;
                let mut out = Vec::new();
                while let Some(row) = rows.next()? {
                    out.push(map_summary_row(row)?);
                }
                Ok(out)
            })
            .await
    }

    pub async fn get(
        &self,
        guild_id: &str,
        snapshot_id: i64,
    ) -> Result<Option<SnapshotRecord>, StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "snapshot repo get: guild_id is required".to_string(),
            ));
        }

        const QUERY: &str = r#"
            SELECT id, guild_id, period, label, created_by, data_json, role_count, channel_count, created_at_ms
            FROM snapshots
            WHERE guild_id = ?1 AND id = ?2
        "#;

        let gid = guild_id.to_string();
        self.db
            .call(move |conn| {
                conn.query_row(QUERY, params![gid, snapshot_id], map_record_row)
                    .optional()
                    .map_err(StoreError::from)
            })
            .await
    }

    pub async fn latest(&self, guild_id: &str) -> Result<Option<SnapshotRecord>, StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "snapshot repo latest: guild_id is required".to_string(),
            ));
        }

        const QUERY: &str = r#"
            SELECT id, guild_id, period, label, created_by, data_json, role_count, channel_count, created_at_ms
            FROM snapshots
            WHERE guild_id = ?1
            ORDER BY created_at_ms DESC, id DESC
            LIMIT 1
        "#;

        let gid = guild_id.to_string();
        self.db
            .call(move |conn| {
                conn.query_row(QUERY, [gid], map_record_row)
                    .optional()
                    .map_err(StoreError::from)
            })
            .await
    }

    pub async fn latest_for_period(
        &self,
        guild_id: &str,
        period: SnapshotPeriod,
    ) -> Result<Option<SnapshotSummary>, StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "snapshot repo latest_for_period: guild_id is required".to_string(),
            ));
        }

        const QUERY: &str = r#"
            SELECT id, guild_id, period, label, created_by, role_count, channel_count, created_at_ms
            FROM snapshots
            WHERE guild_id = ?1 AND period = ?2
            ORDER BY created_at_ms DESC, id DESC
            LIMIT 1
        "#;

        let gid = guild_id.to_string();
        self.db
            .call(move |conn| {
                conn.query_row(QUERY, params![gid, period.as_str()], map_summary_row)
                    .optional()
                    .map_err(StoreError::from)
            })
            .await
    }

    pub async fn delete(&self, guild_id: &str, snapshot_id: i64) -> Result<bool, StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "snapshot repo delete: guild_id is required".to_string(),
            ));
        }

        let gid = guild_id.to_string();
        self.db
            .call_mut(move |conn| {
                let changed = conn.execute(
                    "DELETE FROM snapshots WHERE guild_id = ?1 AND id = ?2",
                    params![gid, snapshot_id],
                )?;
                Ok(changed > 0)
            })
            .await
    }
}

fn map_summary_row(row: &rusqlite::Row<'_>) -> Result<SnapshotSummary, rusqlite::Error> {
    let period_raw: String = row.get(2)?;
    Ok(SnapshotSummary {
        id: row.get(0)?,
        guild_id: row.get(1)?,
        period: SnapshotPeriod::from_str_opt(&period_raw).unwrap_or(SnapshotPeriod::Manual),
        label: row.get(3)?,
        created_by: row.get(4)?,
        role_count: row.get(5)?,
        channel_count: row.get(6)?,
        created_at_ms: row.get(7)?,
    })
}

fn map_record_row(row: &rusqlite::Row<'_>) -> Result<SnapshotRecord, rusqlite::Error> {
    let period_raw: String = row.get(2)?;
    Ok(SnapshotRecord {
        id: row.get(0)?,
        guild_id: row.get(1)?,
        period: SnapshotPeriod::from_str_opt(&period_raw).unwrap_or(SnapshotPeriod::Manual),
        label: row.get(3)?,
        created_by: row.get(4)?,
        data_json: row.get(5)?,
        role_count: row.get(6)?,
        channel_count: row.get(7)?,
        created_at_ms: row.get(8)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn snapshot_quota_validation_and_global_40_cap() {
        let db = SqliteDb::open(":memory:").unwrap();
        db.migrate().unwrap();
        let repo = SnapshotRepo::new(db);

        let err = repo
            .set_quotas(SnapshotQuota {
                guild_id: "g1".to_string(),
                hourly_quota: 20,
                daily_quota: 10,
                weekly_quota: 10,
                yearly_quota: 5,
            })
            .await
            .unwrap_err();
        assert!(matches!(err, StoreError::Validation(_)));

        // Save 15 hourly (default quota 10) -> only 10 kept
        for i in 0..15_i64 {
            repo.save_snapshot_with_retention(
                NewSnapshot {
                    guild_id: "g1".to_string(),
                    period: SnapshotPeriod::Hourly,
                    label: format!("h-{i}"),
                    created_by: "system".to_string(),
                    data_json: "{}".to_string(),
                    role_count: 1,
                    channel_count: 2,
                },
                1000 + i,
            )
            .await
            .unwrap();
        }
        assert_eq!(repo.list("g1").await.unwrap().len(), 10);

        // Save 35 manual snapshots -> total 10 + 35 = 45 -> capped strictly at 40
        for i in 0..35_i64 {
            repo.save_snapshot_with_retention(
                NewSnapshot {
                    guild_id: "g1".to_string(),
                    period: SnapshotPeriod::Manual,
                    label: format!("m-{i}"),
                    created_by: "admin".to_string(),
                    data_json: "{}".to_string(),
                    role_count: 1,
                    channel_count: 2,
                },
                2000 + i,
            )
            .await
            .unwrap();
        }
        let all = repo.list("g1").await.unwrap();
        assert_eq!(all.len(), GLOBAL_SNAPSHOT_LIMIT);
        assert_eq!(all[0].label, "m-34");
    }

    #[tokio::test]
    async fn snapshot_with_global_limit_respects_custom_cap() {
        let db = SqliteDb::open(":memory:").unwrap();
        db.migrate().unwrap();
        let repo = SnapshotRepo::with_global_limit(db, 5);
        assert_eq!(repo.global_limit(), 5);

        let err = repo
            .set_quotas(SnapshotQuota {
                guild_id: "g1".to_string(),
                hourly_quota: 2,
                daily_quota: 2,
                weekly_quota: 2,
                yearly_quota: 0,
            })
            .await
            .unwrap_err();
        assert!(matches!(err, StoreError::Validation(_)));

        for i in 0..8_i64 {
            repo.save_snapshot_with_retention(
                NewSnapshot {
                    guild_id: "g1".to_string(),
                    period: SnapshotPeriod::Manual,
                    label: format!("m-{i}"),
                    created_by: "admin".to_string(),
                    data_json: "{}".to_string(),
                    role_count: 1,
                    channel_count: 1,
                },
                3000 + i,
            )
            .await
            .unwrap();
        }
        let all = repo.list("g1").await.unwrap();
        assert_eq!(all.len(), 5);
        assert_eq!(all[0].label, "m-7");
    }
}
