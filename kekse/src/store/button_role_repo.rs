use std::collections::{HashMap, HashSet, VecDeque};

use chrono::Utc;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

use super::{SqliteDb, StoreError};

pub const MAX_PANELS_PER_GUILD: usize = 25;
pub const MAX_BUTTONS_PER_PANEL: usize = 25;
pub const MAX_ROLE_LINKS_PER_GUILD: usize = 50;
pub const MAX_RESOLVED_LINKED_ROLES: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum ButtonRoleStyle {
    #[default]
    Primary,
    Secondary,
    Success,
    Danger,
}

impl ButtonRoleStyle {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Primary => "primary",
            Self::Secondary => "secondary",
            Self::Success => "success",
            Self::Danger => "danger",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "primary" => Some(Self::Primary),
            "secondary" => Some(Self::Secondary),
            "success" => Some(Self::Success),
            "danger" => Some(Self::Danger),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ButtonRolePanel {
    pub id: i64,
    pub guild_id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub color_hex: String,
    pub channel_id: String,
    pub message_id: String,
    pub created_by: String,
    pub created_at_ms: i64,
    pub updated_at_ms: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewButtonRolePanel {
    pub guild_id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub color_hex: String,
    pub created_by: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ButtonRoleItem {
    pub id: i64,
    pub panel_id: i64,
    pub guild_id: String,
    pub role_id: String,
    pub label: String,
    pub style: ButtonRoleStyle,
    pub sort_order: i64,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewButtonRoleItem {
    pub panel_id: i64,
    pub guild_id: String,
    pub role_id: String,
    pub label: String,
    pub style: ButtonRoleStyle,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleLink {
    pub id: i64,
    pub guild_id: String,
    pub source_role_id: String,
    pub target_role_id: String,
    pub sync_remove: bool,
    pub created_at_ms: i64,
}

pub fn normalize_panel_slug(raw: &str) -> Result<String, StoreError> {
    let norm = raw.trim().to_ascii_lowercase();
    if norm.is_empty() || norm.len() > 32 {
        return Err(StoreError::Validation(
            "panel slug must be between 1 and 32 characters".to_string(),
        ));
    }
    if !norm
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
    {
        return Err(StoreError::Validation(
            "panel slug may only contain [a-z0-9_-]".to_string(),
        ));
    }
    Ok(norm)
}

fn validate_panel_fields(title: &str, description: &str) -> Result<(String, String), StoreError> {
    let title = title.trim().to_string();
    let title_len = title.chars().count();
    if title_len == 0 || title_len > 256 {
        return Err(StoreError::Validation(
            "panel title must be between 1 and 256 characters".to_string(),
        ));
    }
    let description = description.trim().to_string();
    if description.chars().count() > 4000 {
        return Err(StoreError::Validation(
            "panel description must be at most 4000 characters".to_string(),
        ));
    }
    Ok((title, description))
}

fn validate_item_label(label: &str) -> Result<String, StoreError> {
    let label = label.trim().to_string();
    let len = label.chars().count();
    if len == 0 || len > 80 {
        return Err(StoreError::Validation(
            "button label must be between 1 and 80 characters".to_string(),
        ));
    }
    Ok(label)
}

#[derive(Debug, Clone)]
pub struct ButtonRoleRepo {
    db: SqliteDb,
}

impl ButtonRoleRepo {
    pub fn new(db: SqliteDb) -> Self {
        Self { db }
    }

    pub async fn create_panel(
        &self,
        input: NewButtonRolePanel,
    ) -> Result<ButtonRolePanel, StoreError> {
        let guild_id = input.guild_id.trim().to_string();
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "create_panel: guild_id is required".to_string(),
            ));
        }
        let slug = normalize_panel_slug(&input.slug)?;
        let (title, description) = validate_panel_fields(&input.title, &input.description)?;
        let color_hex = input.color_hex.trim().to_string();
        let created_by = input.created_by.trim().to_string();
        let now_ms = Utc::now().timestamp_millis();

        self.db
            .call_mut(move |conn| {
                let tx = conn.transaction()?;
                let count_raw: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM button_role_panels WHERE guild_id = ?1",
                    [&guild_id],
                    |r| r.get(0),
                )?;
                if usize::try_from(count_raw).unwrap_or(0) >= MAX_PANELS_PER_GUILD {
                    return Err(StoreError::Validation(format!(
                        "maximum {MAX_PANELS_PER_GUILD} button role panels per server"
                    )));
                }

                let exists: Option<i64> = tx
                    .query_row(
                        "SELECT id FROM button_role_panels WHERE guild_id = ?1 AND slug = ?2",
                        params![&guild_id, &slug],
                        |r| r.get(0),
                    )
                    .optional()?;
                if exists.is_some() {
                    return Err(StoreError::Validation(format!(
                        "a panel with slug '{slug}' already exists"
                    )));
                }

                tx.execute(
                    r#"
                    INSERT INTO button_role_panels (
                        guild_id, slug, title, description, color_hex,
                        channel_id, message_id, created_by, created_at_ms, updated_at_ms
                    ) VALUES (?1, ?2, ?3, ?4, ?5, '', '', ?6, ?7, ?7)
                    "#,
                    params![
                        &guild_id,
                        &slug,
                        &title,
                        &description,
                        &color_hex,
                        &created_by,
                        now_ms,
                    ],
                )?;
                let id = tx.last_insert_rowid();
                tx.commit()?;

                Ok(ButtonRolePanel {
                    id,
                    guild_id,
                    slug,
                    title,
                    description,
                    color_hex,
                    channel_id: String::new(),
                    message_id: String::new(),
                    created_by,
                    created_at_ms: now_ms,
                    updated_at_ms: now_ms,
                })
            })
            .await
    }

    pub async fn get_panel_by_id(
        &self,
        guild_id: &str,
        panel_id: i64,
    ) -> Result<Option<ButtonRolePanel>, StoreError> {
        if guild_id.is_empty() {
            return Ok(None);
        }
        let gid = guild_id.to_string();
        self.db
            .call(move |conn| {
                conn.query_row(
                    r#"
                    SELECT id, guild_id, slug, title, description, color_hex,
                           channel_id, message_id, created_by, created_at_ms, updated_at_ms
                    FROM button_role_panels
                    WHERE guild_id = ?1 AND id = ?2
                    "#,
                    params![gid, panel_id],
                    map_panel_row,
                )
                .optional()
                .map_err(StoreError::from)
            })
            .await
    }

    pub async fn get_panel_by_slug(
        &self,
        guild_id: &str,
        slug: &str,
    ) -> Result<Option<ButtonRolePanel>, StoreError> {
        if guild_id.is_empty() || slug.trim().is_empty() {
            return Ok(None);
        }
        let gid = guild_id.to_string();
        let norm = slug.trim().to_ascii_lowercase();
        self.db
            .call(move |conn| {
                conn.query_row(
                    r#"
                    SELECT id, guild_id, slug, title, description, color_hex,
                           channel_id, message_id, created_by, created_at_ms, updated_at_ms
                    FROM button_role_panels
                    WHERE guild_id = ?1 AND slug = ?2
                    "#,
                    params![gid, norm],
                    map_panel_row,
                )
                .optional()
                .map_err(StoreError::from)
            })
            .await
    }

    pub async fn list_panels(&self, guild_id: &str) -> Result<Vec<ButtonRolePanel>, StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "list_panels: guild_id is required".to_string(),
            ));
        }
        let gid = guild_id.to_string();
        self.db
            .call(move |conn| {
                let mut stmt = conn.prepare(
                    r#"
                    SELECT id, guild_id, slug, title, description, color_hex,
                           channel_id, message_id, created_by, created_at_ms, updated_at_ms
                    FROM button_role_panels
                    WHERE guild_id = ?1
                    ORDER BY id ASC
                    "#,
                )?;
                let mut rows = stmt.query([gid])?;
                let mut out = Vec::new();
                while let Some(row) = rows.next()? {
                    out.push(map_panel_row(row)?);
                }
                Ok(out)
            })
            .await
    }

    pub async fn update_panel_embed(
        &self,
        guild_id: &str,
        panel_id: i64,
        title: &str,
        description: &str,
        color_hex: &str,
    ) -> Result<ButtonRolePanel, StoreError> {
        let gid = guild_id.trim().to_string();
        if gid.is_empty() {
            return Err(StoreError::Validation(
                "update_panel_embed: guild_id is required".to_string(),
            ));
        }
        let (title, description) = validate_panel_fields(title, description)?;
        let color_hex = color_hex.trim().to_string();
        let now_ms = Utc::now().timestamp_millis();

        self.db
            .call_mut(move |conn| {
                let changed = conn.execute(
                    r#"
                    UPDATE button_role_panels
                    SET title = ?1, description = ?2, color_hex = ?3, updated_at_ms = ?4
                    WHERE guild_id = ?5 AND id = ?6
                    "#,
                    params![title, description, color_hex, now_ms, &gid, panel_id],
                )?;
                if changed == 0 {
                    return Err(StoreError::Validation(
                        "button role panel not found".to_string(),
                    ));
                }
                conn.query_row(
                    r#"
                    SELECT id, guild_id, slug, title, description, color_hex,
                           channel_id, message_id, created_by, created_at_ms, updated_at_ms
                    FROM button_role_panels
                    WHERE guild_id = ?1 AND id = ?2
                    "#,
                    params![&gid, panel_id],
                    map_panel_row,
                )
                .map_err(StoreError::from)
            })
            .await
    }

    pub async fn set_panel_published(
        &self,
        guild_id: &str,
        panel_id: i64,
        channel_id: &str,
        message_id: &str,
    ) -> Result<(), StoreError> {
        let gid = guild_id.trim().to_string();
        let ch = channel_id.trim().to_string();
        let msg = message_id.trim().to_string();
        if gid.is_empty() {
            return Err(StoreError::Validation(
                "set_panel_published: guild_id is required".to_string(),
            ));
        }
        let now_ms = Utc::now().timestamp_millis();
        self.db
            .call_mut(move |conn| {
                let changed = conn.execute(
                    r#"
                    UPDATE button_role_panels
                    SET channel_id = ?1, message_id = ?2, updated_at_ms = ?3
                    WHERE guild_id = ?4 AND id = ?5
                    "#,
                    params![ch, msg, now_ms, gid, panel_id],
                )?;
                if changed == 0 {
                    return Err(StoreError::Validation(
                        "button role panel not found".to_string(),
                    ));
                }
                Ok(())
            })
            .await
    }

    pub async fn delete_panel(&self, guild_id: &str, panel_id: i64) -> Result<bool, StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "delete_panel: guild_id is required".to_string(),
            ));
        }
        let gid = guild_id.to_string();
        self.db
            .call_mut(move |conn| {
                let changed = conn.execute(
                    "DELETE FROM button_role_panels WHERE guild_id = ?1 AND id = ?2",
                    params![gid, panel_id],
                )?;
                Ok(changed > 0)
            })
            .await
    }

    pub async fn add_item(&self, input: NewButtonRoleItem) -> Result<ButtonRoleItem, StoreError> {
        let guild_id = input.guild_id.trim().to_string();
        let role_id = input.role_id.trim().to_string();
        if guild_id.is_empty() || role_id.is_empty() {
            return Err(StoreError::Validation(
                "add_item: guild_id and role_id are required".to_string(),
            ));
        }
        let label = validate_item_label(&input.label)?;
        let panel_id = input.panel_id;
        let style = input.style;
        let now_ms = Utc::now().timestamp_millis();

        self.db
            .call_mut(move |conn| {
                let tx = conn.transaction()?;

                let panel_exists: Option<i64> = tx
                    .query_row(
                        "SELECT id FROM button_role_panels WHERE guild_id = ?1 AND id = ?2",
                        params![&guild_id, panel_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if panel_exists.is_none() {
                    return Err(StoreError::Validation("button role panel not found".to_string()));
                }

                let count_raw: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM button_role_items WHERE panel_id = ?1 AND guild_id = ?2",
                    params![panel_id, &guild_id],
                    |r| r.get(0),
                )?;
                if usize::try_from(count_raw).unwrap_or(0) >= MAX_BUTTONS_PER_PANEL {
                    return Err(StoreError::Validation(format!(
                        "maximum {MAX_BUTTONS_PER_PANEL} buttons per panel"
                    )));
                }

                let dup: Option<i64> = tx
                    .query_row(
                        "SELECT id FROM button_role_items WHERE panel_id = ?1 AND role_id = ?2",
                        params![panel_id, &role_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if dup.is_some() {
                    return Err(StoreError::Validation(
                        "this role already has a button on this panel".to_string(),
                    ));
                }

                let sort_order: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(sort_order), -1) + 1 FROM button_role_items WHERE panel_id = ?1",
                    [panel_id],
                    |r| r.get(0),
                )?;

                tx.execute(
                    r#"
                    INSERT INTO button_role_items (
                        panel_id, guild_id, role_id, label, style, sort_order, created_at_ms
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                    "#,
                    params![
                        panel_id,
                        &guild_id,
                        &role_id,
                        &label,
                        style.as_str(),
                        sort_order,
                        now_ms,
                    ],
                )?;
                let id = tx.last_insert_rowid();
                tx.commit()?;

                Ok(ButtonRoleItem {
                    id,
                    panel_id,
                    guild_id,
                    role_id,
                    label,
                    style,
                    sort_order,
                    created_at_ms: now_ms,
                })
            })
            .await
    }

    pub async fn get_item(
        &self,
        guild_id: &str,
        panel_id: i64,
        item_id: i64,
    ) -> Result<Option<ButtonRoleItem>, StoreError> {
        if guild_id.is_empty() {
            return Ok(None);
        }
        let gid = guild_id.to_string();
        self.db
            .call(move |conn| {
                conn.query_row(
                    r#"
                    SELECT id, panel_id, guild_id, role_id, label, style, sort_order, created_at_ms
                    FROM button_role_items
                    WHERE guild_id = ?1 AND panel_id = ?2 AND id = ?3
                    "#,
                    params![gid, panel_id, item_id],
                    map_item_row,
                )
                .optional()
                .map_err(StoreError::from)
            })
            .await
    }

    pub async fn list_items(
        &self,
        guild_id: &str,
        panel_id: i64,
    ) -> Result<Vec<ButtonRoleItem>, StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "list_items: guild_id is required".to_string(),
            ));
        }
        let gid = guild_id.to_string();
        self.db
            .call(move |conn| {
                let mut stmt = conn.prepare(
                    r#"
                    SELECT id, panel_id, guild_id, role_id, label, style, sort_order, created_at_ms
                    FROM button_role_items
                    WHERE guild_id = ?1 AND panel_id = ?2
                    ORDER BY sort_order ASC, id ASC
                    "#,
                )?;
                let mut rows = stmt.query(params![gid, panel_id])?;
                let mut out = Vec::new();
                while let Some(row) = rows.next()? {
                    out.push(map_item_row(row)?);
                }
                Ok(out)
            })
            .await
    }

    pub async fn update_item(
        &self,
        guild_id: &str,
        panel_id: i64,
        item_id: i64,
        label: &str,
        style: ButtonRoleStyle,
    ) -> Result<ButtonRoleItem, StoreError> {
        let gid = guild_id.trim().to_string();
        if gid.is_empty() {
            return Err(StoreError::Validation(
                "update_item: guild_id is required".to_string(),
            ));
        }
        let label = validate_item_label(label)?;
        self.db
            .call_mut(move |conn| {
                let changed = conn.execute(
                    r#"
                    UPDATE button_role_items
                    SET label = ?1, style = ?2
                    WHERE guild_id = ?3 AND panel_id = ?4 AND id = ?5
                    "#,
                    params![label, style.as_str(), &gid, panel_id, item_id],
                )?;
                if changed == 0 {
                    return Err(StoreError::Validation(
                        "button role item not found".to_string(),
                    ));
                }
                conn.query_row(
                    r#"
                    SELECT id, panel_id, guild_id, role_id, label, style, sort_order, created_at_ms
                    FROM button_role_items
                    WHERE guild_id = ?1 AND panel_id = ?2 AND id = ?3
                    "#,
                    params![&gid, panel_id, item_id],
                    map_item_row,
                )
                .map_err(StoreError::from)
            })
            .await
    }

    pub async fn delete_item(
        &self,
        guild_id: &str,
        panel_id: i64,
        item_id: i64,
    ) -> Result<bool, StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "delete_item: guild_id is required".to_string(),
            ));
        }
        let gid = guild_id.to_string();
        self.db
            .call_mut(move |conn| {
                let changed = conn.execute(
                    "DELETE FROM button_role_items WHERE guild_id = ?1 AND panel_id = ?2 AND id = ?3",
                    params![gid, panel_id, item_id],
                )?;
                Ok(changed > 0)
            })
            .await
    }

    pub async fn add_link(
        &self,
        guild_id: &str,
        source_role_id: &str,
        target_role_id: &str,
        sync_remove: bool,
    ) -> Result<RoleLink, StoreError> {
        let gid = guild_id.trim().to_string();
        let source = source_role_id.trim().to_string();
        let target = target_role_id.trim().to_string();
        if gid.is_empty() || source.is_empty() || target.is_empty() {
            return Err(StoreError::Validation(
                "add_link: guild_id, source_role_id, and target_role_id are required".to_string(),
            ));
        }
        if source == target {
            return Err(StoreError::Validation(
                "a role cannot be linked to itself".to_string(),
            ));
        }
        let now_ms = Utc::now().timestamp_millis();

        self.db
            .call_mut(move |conn| {
                let tx = conn.transaction()?;

                let count_raw: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM role_links WHERE guild_id = ?1",
                    [&gid],
                    |r| r.get(0),
                )?;
                if usize::try_from(count_raw).unwrap_or(0) >= MAX_ROLE_LINKS_PER_GUILD {
                    return Err(StoreError::Validation(format!(
                        "maximum {MAX_ROLE_LINKS_PER_GUILD} role links per server"
                    )));
                }

                let existing_links = load_guild_links(&tx, &gid)?;
                if existing_links
                    .iter()
                    .any(|l| l.source_role_id == source && l.target_role_id == target)
                {
                    return Err(StoreError::Validation(
                        "this role link already exists".to_string(),
                    ));
                }

                // Adding source -> target creates a cycle iff source is reachable from target.
                let adjacency = build_adjacency(&existing_links);
                if is_reachable(&adjacency, &target, &source) {
                    return Err(StoreError::Validation(
                        "cannot add link: it would create a role link cycle".to_string(),
                    ));
                }

                tx.execute(
                    r#"
                    INSERT INTO role_links (
                        guild_id, source_role_id, target_role_id, sync_remove, created_at_ms
                    ) VALUES (?1, ?2, ?3, ?4, ?5)
                    "#,
                    params![
                        &gid,
                        &source,
                        &target,
                        if sync_remove { 1_i64 } else { 0_i64 },
                        now_ms,
                    ],
                )?;
                let id = tx.last_insert_rowid();
                tx.commit()?;

                Ok(RoleLink {
                    id,
                    guild_id: gid,
                    source_role_id: source,
                    target_role_id: target,
                    sync_remove,
                    created_at_ms: now_ms,
                })
            })
            .await
    }

    pub async fn get_link(
        &self,
        guild_id: &str,
        link_id: i64,
    ) -> Result<Option<RoleLink>, StoreError> {
        if guild_id.is_empty() {
            return Ok(None);
        }
        let gid = guild_id.to_string();
        self.db
            .call(move |conn| {
                conn.query_row(
                    r#"
                    SELECT id, guild_id, source_role_id, target_role_id, sync_remove, created_at_ms
                    FROM role_links
                    WHERE guild_id = ?1 AND id = ?2
                    "#,
                    params![gid, link_id],
                    map_link_row,
                )
                .optional()
                .map_err(StoreError::from)
            })
            .await
    }

    pub async fn list_links(&self, guild_id: &str) -> Result<Vec<RoleLink>, StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "list_links: guild_id is required".to_string(),
            ));
        }
        let gid = guild_id.to_string();
        self.db.call(move |conn| load_guild_links(conn, &gid)).await
    }

    pub async fn set_link_sync_remove(
        &self,
        guild_id: &str,
        link_id: i64,
        sync_remove: bool,
    ) -> Result<RoleLink, StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "set_link_sync_remove: guild_id is required".to_string(),
            ));
        }
        let gid = guild_id.to_string();
        self.db
            .call_mut(move |conn| {
                let changed = conn.execute(
                    "UPDATE role_links SET sync_remove = ?1 WHERE guild_id = ?2 AND id = ?3",
                    params![if sync_remove { 1_i64 } else { 0_i64 }, &gid, link_id],
                )?;
                if changed == 0 {
                    return Err(StoreError::Validation("role link not found".to_string()));
                }
                conn.query_row(
                    r#"
                    SELECT id, guild_id, source_role_id, target_role_id, sync_remove, created_at_ms
                    FROM role_links
                    WHERE guild_id = ?1 AND id = ?2
                    "#,
                    params![&gid, link_id],
                    map_link_row,
                )
                .map_err(StoreError::from)
            })
            .await
    }

    pub async fn delete_link(&self, guild_id: &str, link_id: i64) -> Result<bool, StoreError> {
        if guild_id.is_empty() {
            return Err(StoreError::Validation(
                "delete_link: guild_id is required".to_string(),
            ));
        }
        let gid = guild_id.to_string();
        self.db
            .call_mut(move |conn| {
                let changed = conn.execute(
                    "DELETE FROM role_links WHERE guild_id = ?1 AND id = ?2",
                    params![gid, link_id],
                )?;
                Ok(changed > 0)
            })
            .await
    }

    pub async fn resolve_linked_roles(
        &self,
        guild_id: &str,
        root_role_id: &str,
    ) -> Result<Vec<RoleLink>, StoreError> {
        if guild_id.is_empty() || root_role_id.is_empty() {
            return Ok(Vec::new());
        }
        let gid = guild_id.to_string();
        let root = root_role_id.to_string();
        self.db
            .call(move |conn| {
                let links = load_guild_links(conn, &gid)?;
                let adjacency = build_adjacency(&links);
                Ok(bfs_links_with_cap(
                    &adjacency,
                    &root,
                    false,
                    Some(MAX_RESOLVED_LINKED_ROLES),
                ))
            })
            .await
    }

    pub async fn linked_targets_for_removal(
        &self,
        guild_id: &str,
        removed_role_id: &str,
        remaining_held_roles: &[String],
    ) -> Result<Vec<String>, StoreError> {
        if guild_id.is_empty() || removed_role_id.is_empty() {
            return Ok(Vec::new());
        }
        let gid = guild_id.to_string();
        let removed = removed_role_id.to_string();
        let remaining = remaining_held_roles.to_vec();
        self.db
            .call(move |conn| {
                let links = load_guild_links(conn, &gid)?;
                let adjacency = build_adjacency(&links);

                let candidates =
                    bfs_links_with_cap(&adjacency, &removed, true, Some(MAX_RESOLVED_LINKED_ROLES));
                if candidates.is_empty() {
                    return Ok(Vec::new());
                }
                let candidate_set: HashSet<&str> = candidates
                    .iter()
                    .map(|l| l.target_role_id.as_str())
                    .collect();

                let mut kept_alive: HashSet<String> = HashSet::new();
                for held in &remaining {
                    if held == &removed || candidate_set.contains(held.as_str()) {
                        continue;
                    }
                    for link in bfs_links_with_cap(&adjacency, held, false, None) {
                        kept_alive.insert(link.target_role_id);
                    }
                }

                Ok(candidates
                    .into_iter()
                    .map(|l| l.target_role_id)
                    .filter(|t| !kept_alive.contains(t))
                    .collect())
            })
            .await
    }
}

fn load_guild_links(
    conn: &rusqlite::Connection,
    guild_id: &str,
) -> Result<Vec<RoleLink>, StoreError> {
    let mut stmt = conn.prepare(
        r#"
        SELECT id, guild_id, source_role_id, target_role_id, sync_remove, created_at_ms
        FROM role_links
        WHERE guild_id = ?1
        ORDER BY id ASC
        "#,
    )?;
    let mut rows = stmt.query([guild_id])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        out.push(map_link_row(row)?);
    }
    Ok(out)
}

fn build_adjacency(links: &[RoleLink]) -> HashMap<&str, Vec<&RoleLink>> {
    let mut adj: HashMap<&str, Vec<&RoleLink>> = HashMap::new();
    for link in links {
        adj.entry(link.source_role_id.as_str())
            .or_default()
            .push(link);
    }
    adj
}

fn is_reachable(adj: &HashMap<&str, Vec<&RoleLink>>, start: &str, goal: &str) -> bool {
    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    visited.insert(start);
    queue.push_back(start);

    while let Some(curr) = queue.pop_front() {
        if curr == goal {
            return true;
        }
        if let Some(edges) = adj.get(curr) {
            for edge in edges {
                let next = edge.target_role_id.as_str();
                if visited.insert(next) {
                    queue.push_back(next);
                }
            }
        }
    }
    false
}

fn bfs_links_with_cap(
    adj: &HashMap<&str, Vec<&RoleLink>>,
    root: &str,
    sync_remove_only: bool,
    cap: Option<usize>,
) -> Vec<RoleLink> {
    let mut visited = HashSet::new();
    let mut queue = VecDeque::new();
    let mut out = Vec::new();

    visited.insert(root);
    queue.push_back(root);

    while let Some(curr) = queue.pop_front() {
        if let Some(edges) = adj.get(curr) {
            for edge in edges {
                if sync_remove_only && !edge.sync_remove {
                    continue;
                }
                let next = edge.target_role_id.as_str();
                if visited.insert(next) {
                    out.push((*edge).clone());
                    if let Some(limit) = cap {
                        if out.len() >= limit {
                            return out;
                        }
                    }
                    queue.push_back(next);
                }
            }
        }
    }

    out
}

fn map_panel_row(row: &rusqlite::Row<'_>) -> Result<ButtonRolePanel, rusqlite::Error> {
    Ok(ButtonRolePanel {
        id: row.get(0)?,
        guild_id: row.get(1)?,
        slug: row.get(2)?,
        title: row.get(3)?,
        description: row.get(4)?,
        color_hex: row.get(5)?,
        channel_id: row.get(6)?,
        message_id: row.get(7)?,
        created_by: row.get(8)?,
        created_at_ms: row.get(9)?,
        updated_at_ms: row.get(10)?,
    })
}

fn map_item_row(row: &rusqlite::Row<'_>) -> Result<ButtonRoleItem, rusqlite::Error> {
    let style_raw: String = row.get(5)?;
    Ok(ButtonRoleItem {
        id: row.get(0)?,
        panel_id: row.get(1)?,
        guild_id: row.get(2)?,
        role_id: row.get(3)?,
        label: row.get(4)?,
        style: ButtonRoleStyle::parse(&style_raw).unwrap_or_default(),
        sort_order: row.get(6)?,
        created_at_ms: row.get(7)?,
    })
}

fn map_link_row(row: &rusqlite::Row<'_>) -> Result<RoleLink, rusqlite::Error> {
    Ok(RoleLink {
        id: row.get(0)?,
        guild_id: row.get(1)?,
        source_role_id: row.get(2)?,
        target_role_id: row.get(3)?,
        sync_remove: row.get::<_, i64>(4)? != 0,
        created_at_ms: row.get(5)?,
    })
}
