pub mod discord_template;
mod panel;
pub mod templates;

pub use discord_template::{parse_discord_template_json, parse_template_code, DiscordTemplateData};
pub use panel::{
    SNAPSHOT_MODAL_PREFIX, SNAPSHOT_UI_PREFIX, TEMPLATE_MODAL_PREFIX, TEMPLATE_UI_PREFIX,
};
pub use templates::{
    all_templates, find_template, TemplateApplySummary, TemplateChannelSpec, TemplateDefinition,
    TemplateId, TemplateOverwriteSpec, TemplateOverwriteTarget, TemplateRoleSpec, TemplateService,
    TemplateStyle, TEMPLATE_CONFIRM_ACTION,
};

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::warn;

use crate::bot::embed::sanitize_embed_bounds;
use crate::bot::{
    apply_guild_theme, check_bot_guild_permissions, check_invoker_admin_or_owner, defer_ephemeral,
    invoker_id, log_enforcement_error, reply_ephemeral, reply_or_edit, truncate_runes,
    ActiveOperationGuard, ApiQueue, ChannelInfo, ChannelType, CommandDef, CommandOption,
    CommandOptionDef, CommandOptionType, CommandOptionValue, ConfirmationService,
    CreateChannelSpec, DiscordClient, Embed, GuildRoleDetails, GuildRoleSpec, Interaction,
    InteractionResponse, InteractionResponseData, InteractionResponseType, MessageSend,
    ModAuditEntry, ModAuditLogger, PermissionOverwriteData, Permissions, RolePositionUpdate,
    Router, SnapshotRestorer, DEFAULT_EMBED_COLOR, EPHEMERAL_FLAG,
};
use crate::config::SnapshotsConfig;
use crate::i18n::{pick, tr_de_loc, Locale};
use crate::store::{
    GuildRepo, LogRepo, NewSnapshot, PendingConfirmation, SecurityRepo, SnapshotPeriod,
    SnapshotRecord, SnapshotRepo, TicketRepo,
};

pub const DEFAULT_SNAPSHOT_INTERVAL: Duration = Duration::from_secs(300);
pub const SNAPSHOT_CONFIRM_ACTION: &str = "snapshot_restore";

pub const HOURLY_INTERVAL_MS: i64 = 3_600_000;
pub const DAILY_INTERVAL_MS: i64 = 86_400_000;
pub const WEEKLY_INTERVAL_MS: i64 = 7 * 86_400_000;
pub const YEARLY_INTERVAL_MS: i64 = 365 * 86_400_000;

pub type SnapshotClock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotRole {
    pub id: String,
    pub name: String,
    pub color: u32,
    pub hoist: bool,
    pub mentionable: bool,
    pub permissions: u64,
    pub position: i64,
    pub managed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotChannel {
    pub id: String,
    pub name: String,
    pub kind: ChannelType,
    pub parent_id: Option<String>,
    pub position: i64,
    pub topic: String,
    pub nsfw: bool,
    pub rate_limit_per_user: u16,
    pub bitrate: u32,
    pub user_limit: u16,
    pub permission_overwrites: Vec<PermissionOverwriteData>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuildSnapshotData {
    pub guild_id: String,
    pub guild_name: String,
    pub roles: Vec<SnapshotRole>,
    pub channels: Vec<SnapshotChannel>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotRestorePayload {
    pub snapshot_id: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RestoreSummary {
    pub snapshot_id: i64,
    pub label: String,
    pub roles_deleted: usize,
    pub roles_recreated: usize,
    pub roles_preserved: usize,
    pub channels_deleted: usize,
    pub channels_recreated: usize,
    pub created_channels: Vec<ChannelInfo>,
    pub created_roles: Vec<GuildRoleDetails>,
    pub role_id_map: HashMap<String, String>,
    pub category_id_map: HashMap<String, String>,
    pub warnings: Vec<String>,
}

impl RestoreSummary {
    pub fn report_text(&self) -> String {
        let mut lines = vec![format!(
            "Snapshot #{} ({}) restored: {} role(s) recreated ({} preserved), {} channel(s) recreated.",
            self.snapshot_id,
            if self.label.is_empty() { "unlabeled" } else { &self.label },
            self.roles_recreated,
            self.roles_preserved,
            self.channels_recreated,
        )];
        if !self.warnings.is_empty() {
            lines.push(format!(
                "Warnings ({}): {}",
                self.warnings.len(),
                self.warnings.join("; ")
            ));
        }
        truncate_runes(&lines.join("\n"), 4096)
    }
}

#[derive(Clone)]
pub struct SnapshotService {
    snapshots: Arc<SnapshotRepo>,
    queue: Arc<ApiQueue>,
    suppression: Arc<ActiveOperationGuard>,
    confirmations: Arc<ConfirmationService>,
    guilds: Arc<GuildRepo>,
    audit: Option<Arc<dyn ModAuditLogger>>,
    clock: SnapshotClock,
    list_display_limit: usize,
    default_embed_color: u32,
}

impl SnapshotService {
    pub fn new(
        snapshots: Arc<SnapshotRepo>,
        queue: Arc<ApiQueue>,
        suppression: Arc<ActiveOperationGuard>,
        confirmations: Arc<ConfirmationService>,
        guilds: Arc<GuildRepo>,
        audit: Option<Arc<dyn ModAuditLogger>>,
    ) -> Self {
        Self::with_clock(
            snapshots,
            queue,
            suppression,
            confirmations,
            guilds,
            audit,
            Arc::new(Utc::now),
        )
    }

    pub fn with_clock(
        snapshots: Arc<SnapshotRepo>,
        queue: Arc<ApiQueue>,
        suppression: Arc<ActiveOperationGuard>,
        confirmations: Arc<ConfirmationService>,
        guilds: Arc<GuildRepo>,
        audit: Option<Arc<dyn ModAuditLogger>>,
        clock: SnapshotClock,
    ) -> Self {
        Self::with_config(
            snapshots,
            queue,
            suppression,
            confirmations,
            guilds,
            audit,
            clock,
            &SnapshotsConfig::default(),
            DEFAULT_EMBED_COLOR,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn with_config(
        snapshots: Arc<SnapshotRepo>,
        queue: Arc<ApiQueue>,
        suppression: Arc<ActiveOperationGuard>,
        confirmations: Arc<ConfirmationService>,
        guilds: Arc<GuildRepo>,
        audit: Option<Arc<dyn ModAuditLogger>>,
        clock: SnapshotClock,
        cfg: &SnapshotsConfig,
        default_embed_color: u32,
    ) -> Self {
        Self {
            snapshots,
            queue,
            suppression,
            confirmations,
            guilds,
            audit,
            clock,
            list_display_limit: cfg.list_display_limit.max(1),
            default_embed_color,
        }
    }

    pub fn with_runtime_config(mut self, cfg: &SnapshotsConfig, default_embed_color: u32) -> Self {
        self.list_display_limit = cfg.list_display_limit.max(1);
        self.default_embed_color = default_embed_color;
        self
    }

    pub fn register_confirmations(self: &Arc<Self>) {
        let svc = Arc::clone(self);
        self.confirmations.register_action(
            SNAPSHOT_CONFIRM_ACTION,
            move |client, interaction, conf| {
                let svc = Arc::clone(&svc);
                Box::pin(async move {
                    svc.handle_restore_confirmed(client, interaction, conf)
                        .await;
                })
            },
        );
    }

    pub fn register_commands(self: &Arc<Self>, router: &Router) {
        self.register_confirmations();

        let svc = Arc::clone(self);
        router.register_command(
            snapshot_command_def_with_limit(self.snapshots.global_limit()),
            Permissions::ADMINISTRATOR,
            move |client, interaction| {
                let svc = Arc::clone(&svc);
                Box::pin(async move {
                    svc.handle_command(client, interaction).await;
                })
            },
        );

        let svc = Arc::clone(self);
        router.register_component_with_perm(
            SNAPSHOT_UI_PREFIX,
            Permissions::ADMINISTRATOR,
            true,
            move |client, interaction| {
                let svc = Arc::clone(&svc);
                Box::pin(async move {
                    svc.handle_snapshot_component(client, interaction).await;
                })
            },
        );

        let svc = Arc::clone(self);
        router.register_modal_with_perm(
            SNAPSHOT_MODAL_PREFIX,
            Permissions::ADMINISTRATOR,
            true,
            move |client, interaction| {
                let svc = Arc::clone(&svc);
                Box::pin(async move {
                    svc.handle_snapshot_modal(client, interaction).await;
                })
            },
        );
    }

    pub async fn capture_guild_data(
        &self,
        client: &dyn DiscordClient,
        guild_id: &str,
    ) -> Result<GuildSnapshotData, String> {
        if guild_id.is_empty() {
            return Err("Guild ID is required.".to_string());
        }

        let mut roles: Vec<SnapshotRole> = client
            .guild_roles_list(guild_id)
            .await
            .map_err(|e| format!("Failed to fetch guild roles: {e}"))?
            .into_iter()
            .map(|r| SnapshotRole {
                id: r.id,
                name: r.name,
                color: r.color,
                hoist: r.hoist,
                mentionable: r.mentionable,
                permissions: r.permissions,
                position: r.position,
                managed: r.managed,
            })
            .collect();
        roles.sort_by(|a, b| a.position.cmp(&b.position).then_with(|| a.id.cmp(&b.id)));

        let mut channels: Vec<SnapshotChannel> = client
            .guild_channels_list(guild_id)
            .await
            .map_err(|e| format!("Failed to fetch guild channels: {e}"))?
            .into_iter()
            .map(|ch| SnapshotChannel {
                id: ch.id,
                name: ch.name,
                kind: ch.kind,
                parent_id: ch.parent_id,
                position: ch.position,
                topic: ch.topic,
                nsfw: ch.nsfw,
                rate_limit_per_user: ch.rate_limit_per_user,
                bitrate: ch.bitrate,
                user_limit: ch.user_limit,
                permission_overwrites: ch.permission_overwrites,
            })
            .collect();
        channels.sort_by(|a, b| {
            let a_cat = a.kind != ChannelType::GuildCategory;
            let b_cat = b.kind != ChannelType::GuildCategory;
            a_cat
                .cmp(&b_cat)
                .then_with(|| a.position.cmp(&b.position))
                .then_with(|| a.id.cmp(&b.id))
        });

        Ok(GuildSnapshotData {
            guild_id: guild_id.to_string(),
            guild_name: client.guild_name(guild_id),
            roles,
            channels,
        })
    }

    pub async fn create_snapshot(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        period: SnapshotPeriod,
        label: &str,
        created_by: &str,
    ) -> Result<SnapshotRecord, String> {
        let data = self.capture_guild_data(client.as_ref(), guild_id).await?;
        let role_count = data.roles.len() as i64;
        let channel_count = data.channels.len() as i64;
        let data_json = serde_json::to_string(&data)
            .map_err(|e| format!("Failed to serialize snapshot data: {e}"))?;
        let now_ms = (self.clock)().timestamp_millis();

        let clean_label = truncate_runes(label.trim(), 100);
        let record = self
            .snapshots
            .save_snapshot_with_retention(
                NewSnapshot {
                    guild_id: guild_id.to_string(),
                    period,
                    label: clean_label.clone(),
                    created_by: created_by.to_string(),
                    data_json,
                    role_count,
                    channel_count,
                },
                now_ms,
            )
            .await
            .map_err(|e| format!("Failed to persist snapshot: {e}"))?;

        self.emit_audit(
            &client,
            ModAuditEntry {
                guild_id: guild_id.to_string(),
                event_type: "bot_snapshot".to_string(),
                action: "Snapshot Created".to_string(),
                target_id: record.id.to_string(),
                moderator_id: if created_by.is_empty() {
                    "system".to_string()
                } else {
                    created_by.to_string()
                },
                reason: if clean_label.is_empty() {
                    format!("{} snapshot", period.as_str())
                } else {
                    clean_label
                },
                details: format!("Roles: {role_count}, Channels: {channel_count}"),
            },
        )
        .await;

        Ok(record)
    }

    pub async fn run_periodic_tick(&self, client: Arc<dyn DiscordClient>) -> usize {
        let cancel = CancellationToken::new();
        self.run_periodic_tick_with_cancel(client, &cancel).await
    }

    pub async fn run_periodic_tick_with_cancel(
        &self,
        client: Arc<dyn DiscordClient>,
        cancel: &CancellationToken,
    ) -> usize {
        let guild_ids = client.cached_guild_ids();
        let mut created = 0usize;
        let now_ms = (self.clock)().timestamp_millis();

        for guild_id in guild_ids {
            if cancel.is_cancelled() {
                break;
            }
            if guild_id.is_empty() {
                continue;
            }
            let quotas = match self.snapshots.get_quotas(&guild_id).await {
                Ok(q) => q,
                Err(err) => {
                    warn!(guild_id = %guild_id, error = %err, "failed to load snapshot quotas");
                    continue;
                }
            };

            let schedule = [
                (
                    SnapshotPeriod::Hourly,
                    quotas.hourly_quota,
                    HOURLY_INTERVAL_MS,
                ),
                (SnapshotPeriod::Daily, quotas.daily_quota, DAILY_INTERVAL_MS),
                (
                    SnapshotPeriod::Weekly,
                    quotas.weekly_quota,
                    WEEKLY_INTERVAL_MS,
                ),
                (
                    SnapshotPeriod::Yearly,
                    quotas.yearly_quota,
                    YEARLY_INTERVAL_MS,
                ),
            ];

            for (period, quota, interval_ms) in schedule {
                if cancel.is_cancelled() {
                    break;
                }
                if quota <= 0 {
                    continue;
                }
                let latest = match self.snapshots.latest_for_period(&guild_id, period).await {
                    Ok(v) => v,
                    Err(err) => {
                        warn!(
                            guild_id = %guild_id,
                            period = period.as_str(),
                            error = %err,
                            "failed to check latest periodic snapshot"
                        );
                        continue;
                    }
                };
                let is_due = match latest {
                    None => true,
                    Some(summary) => now_ms.saturating_sub(summary.created_at_ms) >= interval_ms,
                };
                if !is_due {
                    continue;
                }

                let label = format!("auto-{}", period.as_str());
                match self
                    .create_snapshot(client.clone(), &guild_id, period, &label, "system")
                    .await
                {
                    Ok(_) => created += 1,
                    Err(err) => {
                        warn!(
                            guild_id = %guild_id,
                            period = period.as_str(),
                            error = %err,
                            "periodic snapshot capture failed"
                        );
                    }
                }
            }
        }

        created
    }

    pub fn start_periodic_worker(
        self: &Arc<Self>,
        cancel: CancellationToken,
        client: Arc<dyn DiscordClient>,
        interval: Duration,
    ) -> JoinHandle<()> {
        let effective_interval = if interval.is_zero() {
            DEFAULT_SNAPSHOT_INTERVAL
        } else {
            interval
        };
        let svc = Arc::clone(self);

        tokio::spawn(async move {
            if cancel.is_cancelled() {
                return;
            }

            svc.run_periodic_tick_with_cancel(client.clone(), &cancel)
                .await;

            let mut ticker = tokio::time::interval(effective_interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            ticker.tick().await;

            loop {
                tokio::select! {
                    biased;
                    _ = cancel.cancelled() => return,
                    _ = ticker.tick() => {
                        if cancel.is_cancelled() {
                            return;
                        }
                        svc.run_periodic_tick_with_cancel(client.clone(), &cancel)
                .await;
                    }
                }
            }
        })
    }

    pub async fn restore_record(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        record: &SnapshotRecord,
        actor_id: &str,
        reason: &str,
    ) -> Result<RestoreSummary, String> {
        let _guard = self.suppression.try_acquire_restore(guild_id).ok_or_else(|| {
            "Another snapshot restore or template apply operation is already in progress for this server.".to_string()
        })?;
        self.restore_record_with_guard(client, guild_id, record, actor_id, reason)
            .await
    }

    async fn restore_record_with_guard(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        record: &SnapshotRecord,
        actor_id: &str,
        reason: &str,
    ) -> Result<RestoreSummary, String> {
        let data: GuildSnapshotData = serde_json::from_str(&record.data_json)
            .map_err(|e| format!("Invalid snapshot payload for #{}: {e}", record.id))?;

        let required_perms = Permissions::MANAGE_ROLES | Permissions::MANAGE_CHANNELS;
        if let Err(err) =
            check_bot_guild_permissions(client.as_ref(), guild_id, required_perms).await
        {
            log_enforcement_error(
                self.audit.as_ref(),
                client.clone(),
                guild_id,
                "bot_permission_error",
                "SnapshotRestore",
                guild_id,
                &err,
            )
            .await;
            return Err(err);
        }

        let mut warnings = Vec::new();
        let existing_channels = self
            .queue
            .run(guild_id, || client.guild_channels_list(guild_id))
            .await
            .map_err(|e| format!("Failed to list existing channels: {e}"))?;

        let mut ch_to_delete = existing_channels;
        ch_to_delete.sort_by_key(|ch| ch.kind == ChannelType::GuildCategory);

        let mut channels_deleted = 0usize;
        for ch in &ch_to_delete {
            match self
                .queue
                .run(guild_id, || client.guild_channel_delete(&ch.id))
                .await
            {
                Ok(()) => channels_deleted += 1,
                Err(err) => {
                    warnings.push(format!("Could not delete channel #{}: {err}", ch.name));
                }
            }
        }

        let existing_roles = self
            .queue
            .run(guild_id, || client.guild_roles_list(guild_id))
            .await
            .map_err(|e| format!("Failed to list existing roles: {e}"))?;

        let bot_id = client.bot_user_id();
        let owner_id = client.guild_owner_id(guild_id).await.unwrap_or_default();
        let bot_top_pos = if !bot_id.is_empty() && bot_id != owner_id {
            client
                .member_highest_role_position(guild_id, &bot_id)
                .await
                .map(|(p, _)| p)
                .unwrap_or(0)
        } else {
            i64::MAX
        };

        let mut kept_roles: Vec<GuildRoleDetails> = Vec::new();
        let mut roles_deleted = 0usize;
        for role in existing_roles {
            let is_everyone = role.id == guild_id;
            let above_or_equal_bot = bot_id != owner_id && role.position >= bot_top_pos;
            if is_everyone || role.managed || above_or_equal_bot {
                kept_roles.push(role);
                continue;
            }
            match self
                .queue
                .run(guild_id, || client.guild_role_delete(guild_id, &role.id))
                .await
            {
                Ok(()) => roles_deleted += 1,
                Err(err) => {
                    warnings.push(format!("Could not delete role @{}: {err}", role.name));
                    kept_roles.push(role);
                }
            }
        }

        let mut role_id_map: HashMap<String, String> = HashMap::new();
        if !data.guild_id.is_empty() {
            role_id_map.insert(data.guild_id.clone(), guild_id.to_string());
        }
        role_id_map.insert(guild_id.to_string(), guild_id.to_string());

        let kept_ids: HashSet<String> = kept_roles.iter().map(|r| r.id.clone()).collect();
        for kr in &kept_roles {
            role_id_map.insert(kr.id.clone(), kr.id.clone());
        }

        // Preserve overwrites referencing managed roles by name if IDs changed across guilds.
        for sr in data.roles.iter().filter(|r| r.managed) {
            if !role_id_map.contains_key(&sr.id) {
                if let Some(kr) = kept_roles.iter().find(|k| k.managed && k.name == sr.name) {
                    role_id_map.insert(sr.id.clone(), kr.id.clone());
                }
            }
        }

        let mut roles_to_create: Vec<SnapshotRole> = data
            .roles
            .iter()
            .filter(|r| {
                r.id != data.guild_id
                    && r.id != guild_id
                    && r.name != "@everyone"
                    && !r.managed
                    && !kept_ids.contains(&r.id)
            })
            .cloned()
            .collect();
        roles_to_create.sort_by(|a, b| a.position.cmp(&b.position).then_with(|| a.id.cmp(&b.id)));

        let mut created_roles = Vec::new();
        let mut reorder_updates = Vec::new();
        for sr in &roles_to_create {
            let spec = GuildRoleSpec {
                name: sr.name.clone(),
                color: sr.color,
                hoist: sr.hoist,
                mentionable: sr.mentionable,
                permissions: sr.permissions,
            };
            let created = match self
                .queue
                .run(guild_id, || {
                    client.guild_role_create(guild_id, spec.clone())
                })
                .await
            {
                Ok(r) => r,
                Err(err) => {
                    warnings.push(format!("Failed to recreate role {}: {err}", sr.name));
                    continue;
                }
            };
            role_id_map.insert(sr.id.clone(), created.id.clone());
            let target_pos = if bot_id != owner_id && bot_top_pos > 1 && sr.position >= bot_top_pos
            {
                bot_top_pos - 1
            } else {
                sr.position.max(1)
            };
            reorder_updates.push(RolePositionUpdate {
                role_id: created.id.clone(),
                position: target_pos,
            });
            created_roles.push(created);
        }

        if !reorder_updates.is_empty() {
            if let Err(err) = self
                .queue
                .run(guild_id, || {
                    client.guild_roles_reorder(guild_id, &reorder_updates)
                })
                .await
            {
                warnings.push(format!("Role reorder partially failed: {err}"));
            }
        }

        let mut category_id_map: HashMap<String, String> = HashMap::new();
        let mut created_channels = Vec::new();

        let mut categories: Vec<&SnapshotChannel> = data
            .channels
            .iter()
            .filter(|ch| ch.kind == ChannelType::GuildCategory)
            .collect();
        categories.sort_by(|a, b| a.position.cmp(&b.position).then_with(|| a.id.cmp(&b.id)));

        for cat in categories {
            let spec = CreateChannelSpec {
                name: cat.name.clone(),
                kind: ChannelType::GuildCategory,
                parent_id: None,
                position: Some(cat.position),
                topic: None,
                nsfw: None,
                rate_limit_per_user: None,
                bitrate: None,
                user_limit: None,
                permission_overwrites: remap_overwrites(&cat.permission_overwrites, &role_id_map),
            };
            match create_channel_with_fallback(&self.queue, &client, guild_id, spec, &mut warnings)
                .await
            {
                Ok(created) => {
                    category_id_map.insert(cat.id.clone(), created.id.clone());
                    created_channels.push(created);
                }
                Err(err) => {
                    warnings.push(format!("Failed to recreate category {}: {err}", cat.name));
                }
            }
        }

        let mut non_categories: Vec<&SnapshotChannel> = data
            .channels
            .iter()
            .filter(|ch| ch.kind != ChannelType::GuildCategory)
            .collect();
        non_categories.sort_by(|a, b| a.position.cmp(&b.position).then_with(|| a.id.cmp(&b.id)));

        for ch in non_categories {
            let mapped_parent = ch
                .parent_id
                .as_ref()
                .and_then(|pid| category_id_map.get(pid).cloned());
            let spec = CreateChannelSpec {
                name: ch.name.clone(),
                kind: ch.kind,
                parent_id: mapped_parent,
                position: Some(ch.position),
                topic: if ch.topic.is_empty() {
                    None
                } else {
                    Some(ch.topic.clone())
                },
                nsfw: Some(ch.nsfw),
                rate_limit_per_user: if ch.rate_limit_per_user > 0 {
                    Some(ch.rate_limit_per_user)
                } else {
                    None
                },
                bitrate: if ch.bitrate > 0 {
                    Some(ch.bitrate)
                } else {
                    None
                },
                user_limit: if ch.user_limit > 0 {
                    Some(ch.user_limit)
                } else {
                    None
                },
                permission_overwrites: remap_overwrites(&ch.permission_overwrites, &role_id_map),
            };
            match create_channel_with_fallback(&self.queue, &client, guild_id, spec, &mut warnings)
                .await
            {
                Ok(created) => created_channels.push(created),
                Err(err) => {
                    warnings.push(format!("Failed to recreate channel #{}: {err}", ch.name));
                }
            }
        }

        let summary = RestoreSummary {
            snapshot_id: record.id,
            label: record.label.clone(),
            roles_deleted,
            roles_recreated: created_roles.len(),
            roles_preserved: kept_roles.len(),
            channels_deleted,
            channels_recreated: created_channels.len(),
            created_channels,
            created_roles,
            role_id_map,
            category_id_map,
            warnings,
        };

        self.emit_audit(
            &client,
            ModAuditEntry {
                guild_id: guild_id.to_string(),
                event_type: "bot_snapshot".to_string(),
                action: "Snapshot Restored".to_string(),
                target_id: record.id.to_string(),
                moderator_id: if actor_id.is_empty() {
                    "system".to_string()
                } else {
                    actor_id.to_string()
                },
                reason: reason.to_string(),
                details: summary.report_text(),
            },
        )
        .await;

        Ok(summary)
    }

    pub async fn post_restore_report(
        &self,
        client: &Arc<dyn DiscordClient>,
        guild_id: &str,
        summary: &RestoreSummary,
    ) -> Option<String> {
        let target_ch = self
            .resolve_report_channel(guild_id, &summary.created_channels)
            .await?;

        let theme = self.guilds.get(guild_id).await.unwrap_or_default();
        let mut embed = Embed {
            title: "Snapshot Restore Complete".to_string(),
            description: truncate_runes(&summary.report_text(), 4000),
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &theme.embed_color,
            &theme.embed_footer,
            self.default_embed_color,
        );
        sanitize_embed_bounds(&mut embed);

        let _ = client
            .channel_message_send_complex(
                &target_ch,
                MessageSend {
                    embeds: vec![embed],
                    suppress_mentions: true,
                    ..Default::default()
                },
            )
            .await;

        Some(target_ch)
    }

    async fn post_error_report(
        &self,
        client: &Arc<dyn DiscordClient>,
        guild_id: &str,
        title: &str,
        message: &str,
    ) -> Option<String> {
        let existing_channels = client
            .guild_channels_list(guild_id)
            .await
            .unwrap_or_default();
        let target_ch = match self
            .resolve_report_channel(guild_id, &existing_channels)
            .await
        {
            Some(ch) => ch,
            None => {
                let created = self
                    .queue
                    .run(guild_id, || {
                        client.guild_channel_create(
                            guild_id,
                            CreateChannelSpec {
                                name: "mod-log".to_string(),
                                kind: ChannelType::GuildText,
                                ..Default::default()
                            },
                        )
                    })
                    .await
                    .ok()?;
                created.id
            }
        };

        let theme = self.guilds.get(guild_id).await.unwrap_or_default();
        let mut embed = Embed {
            title: truncate_runes(title, 256),
            description: truncate_runes(message, 4000),
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &theme.embed_color,
            &theme.embed_footer,
            self.default_embed_color,
        );
        sanitize_embed_bounds(&mut embed);

        if let Err(err) = client
            .channel_message_send_complex(
                &target_ch,
                MessageSend {
                    embeds: vec![embed],
                    suppress_mentions: true,
                    ..Default::default()
                },
            )
            .await
        {
            warn!(guild_id, channel_id = %target_ch, error = %err, "failed to post fallback snapshot error report");
            return None;
        }
        Some(target_ch)
    }

    async fn resolve_report_channel(
        &self,
        guild_id: &str,
        created_channels: &[ChannelInfo],
    ) -> Option<String> {
        if let Ok(settings) = self.guilds.get(guild_id).await {
            if !settings.modlog_channel_id.is_empty()
                && created_channels
                    .iter()
                    .any(|c| c.id == settings.modlog_channel_id && c.kind == ChannelType::GuildText)
            {
                return Some(settings.modlog_channel_id);
            }
        }
        if let Some(ch) = created_channels
            .iter()
            .find(|c| c.kind == ChannelType::GuildText && c.name.eq_ignore_ascii_case("mod-log"))
        {
            return Some(ch.id.clone());
        }
        created_channels
            .iter()
            .find(|c| c.kind == ChannelType::GuildText)
            .map(|c| c.id.clone())
    }

    async fn handle_command(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        if interaction.guild_id.is_empty() {
            return;
        }
        let actor_id = invoker_id(&interaction);
        if let Err(err) =
            check_invoker_admin_or_owner(client.as_ref(), &interaction.guild_id, &actor_id).await
        {
            reply_ephemeral(client.as_ref(), &interaction, &err).await;
            return;
        }

        let Some(data) = interaction.application_command_data() else {
            return;
        };

        match data.subcommand() {
            Some(("create", opts)) => self.cmd_create(client, &interaction, &actor_id, opts).await,
            Some(("list" | "panel", _)) => {
                self.open_panel(client.as_ref(), &interaction, false, "")
                    .await
            }
            Some(("quotas", opts)) => self.cmd_quotas(client, &interaction, opts).await,
            Some(("restore", opts)) => {
                self.cmd_restore_prompt(client, &interaction, &actor_id, opts)
                    .await
            }
            _ => {
                let locale = Locale::from_interaction(&interaction);
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Unknown snapshot subcommand.",
                        "Bilinmeyen anlık görüntü alt komutu.",
                        "Unbekannter Snapshot-Unterbefehl.",
                    ),
                )
                .await;
            }
        }
    }

    async fn cmd_create(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: &Interaction,
        actor_id: &str,
        opts: &[CommandOption],
    ) {
        let locale = Locale::from_interaction(interaction);
        let deferred = defer_ephemeral(&client, interaction).await;
        let label = sub_string(opts, "label").unwrap_or("manual").trim();
        let effective_label = if label.is_empty() { "manual" } else { label };

        match self
            .create_snapshot(
                client.clone(),
                &interaction.guild_id,
                SnapshotPeriod::Manual,
                effective_label,
                actor_id,
            )
            .await
        {
            Ok(rec) => {
                let msg = match locale {
                    Locale::En => format!(
                        "Snapshot **#{}** created (`{}`): {} role(s), {} channel(s).",
                        rec.id, rec.label, rec.role_count, rec.channel_count
                    ),
                    Locale::Tr => format!(
                        "Anlık görüntü **#{}** oluşturuldu (`{}`): {} rol, {} kanal.",
                        rec.id, rec.label, rec.role_count, rec.channel_count
                    ),
                    Locale::De => format!(
                        "Snapshot **#{}** erstellt (`{}`): {} Rolle(n), {} Kanal/Kanäle.",
                        rec.id, rec.label, rec.role_count, rec.channel_count
                    ),
                };
                reply_or_edit(&client, interaction, deferred, &msg).await;
            }
            Err(err) => {
                reply_or_edit(&client, interaction, deferred, &err).await;
            }
        }
    }

    async fn reply_quotas_embed(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        description: String,
    ) {
        let locale = Locale::from_interaction(interaction);
        let theme = self
            .guilds
            .get(&interaction.guild_id)
            .await
            .unwrap_or_default();
        let mut embed = Embed {
            title: pick(
                locale,
                "Snapshot Quotas",
                "Anlık Görüntü Kotaları",
                "Snapshot-Limits",
            )
            .to_string(),
            description,
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &theme.embed_color,
            &theme.embed_footer,
            self.default_embed_color,
        );
        sanitize_embed_bounds(&mut embed);
        let _ = client
            .interaction_respond(
                interaction,
                InteractionResponse {
                    kind: InteractionResponseType::ChannelMessageWithSource,
                    data: Some(InteractionResponseData {
                        embeds: vec![embed],
                        flags: EPHEMERAL_FLAG,
                        ..Default::default()
                    }),
                },
            )
            .await;
    }

    async fn cmd_quotas(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: &Interaction,
        opts: &[CommandOption],
    ) {
        let locale = Locale::from_interaction(interaction);
        let hourly = sub_int(opts, "hourly");
        let daily = sub_int(opts, "daily");
        let weekly = sub_int(opts, "weekly");
        let yearly = sub_int(opts, "yearly");

        let mut current = match self.snapshots.get_quotas(&interaction.guild_id).await {
            Ok(q) => q,
            Err(err) => {
                let msg = match locale {
                    Locale::En => format!("Failed to load snapshot quotas: {err}"),
                    Locale::Tr => format!("Anlık görüntü kotaları yüklenemedi: {err}"),
                    Locale::De => format!("Snapshot-Limits konnten nicht geladen werden: {err}"),
                };
                reply_ephemeral(client.as_ref(), interaction, &msg).await;
                return;
            }
        };

        let global_limit = self.snapshots.global_limit();
        if hourly.is_none() && daily.is_none() && weekly.is_none() && yearly.is_none() {
            let sum = current.hourly_quota
                + current.daily_quota
                + current.weekly_quota
                + current.yearly_quota;
            let count = self
                .snapshots
                .list(&interaction.guild_id)
                .await
                .map(|v| v.len())
                .unwrap_or(0);
            let desc = match locale {
                Locale::En => format!(
                    "Current snapshot quotas — Hourly: **{}**, Daily: **{}**, Weekly: **{}**, Yearly: **{}** (allocated: {}/{}, stored: {}/{}).",
                    current.hourly_quota,
                    current.daily_quota,
                    current.weekly_quota,
                    current.yearly_quota,
                    sum,
                    global_limit,
                    count,
                    global_limit
                ),
                Locale::Tr => format!(
                    "Mevcut anlık görüntü kotaları — Saatlik: **{}**, Günlük: **{}**, Haftalık: **{}**, Yıllık: **{}** (ayrılan: {}/{}, kayıtlı: {}/{}).",
                    current.hourly_quota,
                    current.daily_quota,
                    current.weekly_quota,
                    current.yearly_quota,
                    sum,
                    global_limit,
                    count,
                    global_limit
                ),
                Locale::De => format!(
                    "Aktuelle Snapshot-Limits — Stündlich: **{}**, Täglich: **{}**, Wöchentlich: **{}**, Jährlich: **{}** (zugewiesen: {}/{}, gespeichert: {}/{}).",
                    current.hourly_quota,
                    current.daily_quota,
                    current.weekly_quota,
                    current.yearly_quota,
                    sum,
                    global_limit,
                    count,
                    global_limit
                ),
            };
            self.reply_quotas_embed(client.as_ref(), interaction, desc)
                .await;
            return;
        }

        if let Some(v) = hourly {
            current.hourly_quota = v;
        }
        if let Some(v) = daily {
            current.daily_quota = v;
        }
        if let Some(v) = weekly {
            current.weekly_quota = v;
        }
        if let Some(v) = yearly {
            current.yearly_quota = v;
        }

        if let Err(err) = self.snapshots.set_quotas(current.clone()).await {
            let msg = match locale {
                Locale::En => format!("Invalid snapshot quotas: {err}"),
                Locale::Tr => format!("Geçersiz anlık görüntü kotaları: {err}"),
                Locale::De => format!("Ungültige Snapshot-Limits: {err}"),
            };
            reply_ephemeral(client.as_ref(), interaction, &msg).await;
            return;
        }

        let sum = current.hourly_quota
            + current.daily_quota
            + current.weekly_quota
            + current.yearly_quota;
        let desc = match locale {
            Locale::En => format!(
                "Updated snapshot quotas — Hourly: **{}**, Daily: **{}**, Weekly: **{}**, Yearly: **{}** (allocated: {}/{}).",
                current.hourly_quota,
                current.daily_quota,
                current.weekly_quota,
                current.yearly_quota,
                sum,
                global_limit
            ),
            Locale::Tr => format!(
                "Anlık görüntü kotaları güncellendi — Saatlik: **{}**, Günlük: **{}**, Haftalık: **{}**, Yıllık: **{}** (ayrılan: {}/{}).",
                current.hourly_quota,
                current.daily_quota,
                current.weekly_quota,
                current.yearly_quota,
                sum,
                global_limit
            ),
            Locale::De => format!(
                "Snapshot-Limits aktualisiert — Stündlich: **{}**, Täglich: **{}**, Wöchentlich: **{}**, Jährlich: **{}** (zugewiesen: {}/{}).",
                current.hourly_quota,
                current.daily_quota,
                current.weekly_quota,
                current.yearly_quota,
                sum,
                global_limit
            ),
        };
        self.reply_quotas_embed(client.as_ref(), interaction, desc)
            .await;
    }

    async fn cmd_restore_prompt(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: &Interaction,
        actor_id: &str,
        opts: &[CommandOption],
    ) {
        let locale = Locale::from_interaction(interaction);
        let Some(snapshot_id) = sub_int(opts, "id") else {
            reply_ephemeral(
                client.as_ref(),
                interaction,
                pick(
                    locale,
                    "Snapshot `id` is required.",
                    "Anlık görüntü `id` zorunludur.",
                    "Snapshot-`id` ist erforderlich.",
                ),
            )
            .await;
            return;
        };

        self.prompt_restore_by_id(client.as_ref(), interaction, actor_id, snapshot_id)
            .await;
    }

    async fn handle_restore_confirmed(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
        conf: PendingConfirmation,
    ) {
        let locale = Locale::from_interaction(&interaction);
        let _ = client
            .interaction_respond(
                &interaction,
                InteractionResponse {
                    kind: InteractionResponseType::DeferredUpdateMessage,
                    data: None,
                },
            )
            .await;

        let payload: SnapshotRestorePayload = match serde_json::from_str(&conf.payload_json) {
            Ok(p) => p,
            Err(err) => {
                let msg = match locale {
                    Locale::En => format!("Invalid confirmation payload: {err}"),
                    Locale::Tr => format!("Geçersiz onay verisi: {err}"),
                    Locale::De => format!("Ungültige Bestätigungsdaten: {err}"),
                };
                let _ = client.interaction_response_edit(&interaction, &msg).await;
                return;
            }
        };

        let Some(_guard) = self.suppression.try_acquire_restore(&conf.guild_id) else {
            let _ = client
                .interaction_response_edit(
                    &interaction,
                    pick(
                        locale,
                        "Another snapshot restore or template apply operation is already in progress.",
                        "Başka bir anlık görüntü geri yükleme veya şablon uygulama işlemi zaten sürüyor.",
                        "Eine andere Snapshot-Wiederherstellung oder Vorlagenanwendung läuft bereits.",
                    ),
                )
                .await;
            return;
        };

        let record = match self
            .snapshots
            .get(&conf.guild_id, payload.snapshot_id)
            .await
        {
            Ok(Some(rec)) => rec,
            Ok(None) => {
                let msg = match locale {
                    Locale::En => format!("Snapshot #{} no longer exists.", payload.snapshot_id),
                    Locale::Tr => {
                        format!(
                            "#{} numaralı anlık görüntü artık mevcut değil.",
                            payload.snapshot_id
                        )
                    }
                    Locale::De => {
                        format!("Snapshot #{} existiert nicht mehr.", payload.snapshot_id)
                    }
                };
                let _ = client.interaction_response_edit(&interaction, &msg).await;
                return;
            }
            Err(err) => {
                let msg = match locale {
                    Locale::En => {
                        format!("Failed to load snapshot #{}: {err}", payload.snapshot_id)
                    }
                    Locale::Tr => {
                        format!(
                            "#{} numaralı anlık görüntü yüklenemedi: {err}",
                            payload.snapshot_id
                        )
                    }
                    Locale::De => format!(
                        "Snapshot #{} konnte nicht geladen werden: {err}",
                        payload.snapshot_id
                    ),
                };
                let _ = client.interaction_response_edit(&interaction, &msg).await;
                return;
            }
        };

        // Update the confirmation message BEFORE deleting any channels.
        let accept_msg = match locale {
            Locale::En => format!(
                "Confirmation accepted. Restoring snapshot #{} — channels will be rebuilt shortly...",
                record.id
            ),
            Locale::Tr => format!(
                "Onay kabul edildi. Anlık görüntü #{} geri yükleniyor — kanallar kısa süre içinde yeniden oluşturulacak...",
                record.id
            ),
            Locale::De => format!(
                "Bestätigung akzeptiert. Snapshot #{} wird wiederhergestellt — Kanäle werden in Kürze neu erstellt...",
                record.id
            ),
        };
        let _ = client
            .interaction_response_edit(&interaction, &accept_msg)
            .await;

        match self
            .restore_record_with_guard(
                client.clone(),
                &conf.guild_id,
                &record,
                &conf.user_id,
                "Manual confirmation restore",
            )
            .await
        {
            Ok(summary) => {
                self.post_restore_report(&client, &conf.guild_id, &summary)
                    .await;
            }
            Err(err) => {
                let err_msg = format!("Snapshot restore failed: {err}");
                self.emit_audit(
                    &client,
                    ModAuditEntry {
                        guild_id: conf.guild_id.clone(),
                        event_type: "bot_snapshot".to_string(),
                        action: "Snapshot Restore Failed".to_string(),
                        target_id: record.id.to_string(),
                        moderator_id: if conf.user_id.is_empty() {
                            "system".to_string()
                        } else {
                            conf.user_id.clone()
                        },
                        reason: "Manual confirmation restore".to_string(),
                        details: err_msg.clone(),
                    },
                )
                .await;

                let edit_text = truncate_runes(&err_msg, 2000);
                if let Err(edit_err) = client
                    .interaction_response_edit(&interaction, &edit_text)
                    .await
                {
                    warn!(
                        guild_id = %conf.guild_id,
                        snapshot_id = record.id,
                        error = %edit_err,
                        "interaction_response_edit failed after snapshot restore error; falling back to channel report"
                    );
                    self.post_error_report(
                        &client,
                        &conf.guild_id,
                        &format!("Snapshot #{} Restore Failed", record.id),
                        &err_msg,
                    )
                    .await;
                }
            }
        }
    }

    async fn emit_audit(&self, client: &Arc<dyn DiscordClient>, mut entry: ModAuditEntry) {
        entry.action = truncate_runes(&entry.action, 256);
        entry.reason = truncate_runes(&entry.reason, 1024);
        entry.details = truncate_runes(&entry.details, 4096);
        if let Some(audit) = &self.audit {
            audit.log_bot_action(Arc::clone(client), entry).await;
        }
    }
}

#[async_trait]
impl SnapshotRestorer for SnapshotService {
    async fn restore_latest_auto(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        trigger_reason: &str,
    ) -> Result<String, String> {
        let latest = self
            .snapshots
            .latest(guild_id)
            .await
            .map_err(|e| format!("Failed to load latest snapshot: {e}"))?;

        let Some(record) = latest else {
            let msg = format!(
                "Auto-restore skipped ({trigger_reason}): no snapshot exists for guild {guild_id}."
            );
            self.emit_audit(
                &client,
                ModAuditEntry {
                    guild_id: guild_id.to_string(),
                    event_type: "bot_snapshot".to_string(),
                    action: "Auto-Restore Skipped".to_string(),
                    target_id: guild_id.to_string(),
                    moderator_id: "system".to_string(),
                    reason: trigger_reason.to_string(),
                    details: msg.clone(),
                },
            )
            .await;
            return Ok(msg);
        };

        let summary = self
            .restore_record(client.clone(), guild_id, &record, "system", trigger_reason)
            .await?;
        self.post_restore_report(&client, guild_id, &summary).await;
        Ok(summary.report_text())
    }
}

#[allow(clippy::too_many_arguments)]
pub fn register(
    router: &Router,
    snapshots: Arc<SnapshotRepo>,
    confirmations: Arc<ConfirmationService>,
    queue: Arc<ApiQueue>,
    suppression: Arc<ActiveOperationGuard>,
    guilds: Arc<GuildRepo>,
    logs: Arc<LogRepo>,
    security: Arc<SecurityRepo>,
    tickets: Arc<TicketRepo>,
    audit: Option<Arc<dyn ModAuditLogger>>,
) -> (Arc<SnapshotService>, Arc<TemplateService>) {
    register_with_config(
        router,
        snapshots,
        confirmations,
        queue,
        suppression,
        guilds,
        logs,
        security,
        tickets,
        audit,
        &SnapshotsConfig::default(),
        DEFAULT_EMBED_COLOR,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn register_with_config(
    router: &Router,
    snapshots: Arc<SnapshotRepo>,
    confirmations: Arc<ConfirmationService>,
    queue: Arc<ApiQueue>,
    suppression: Arc<ActiveOperationGuard>,
    guilds: Arc<GuildRepo>,
    logs: Arc<LogRepo>,
    security: Arc<SecurityRepo>,
    tickets: Arc<TicketRepo>,
    audit: Option<Arc<dyn ModAuditLogger>>,
    cfg: &SnapshotsConfig,
    default_embed_color: u32,
) -> (Arc<SnapshotService>, Arc<TemplateService>) {
    let snapshot_svc = Arc::new(SnapshotService::with_config(
        snapshots,
        Arc::clone(&queue),
        Arc::clone(&suppression),
        Arc::clone(&confirmations),
        Arc::clone(&guilds),
        audit.clone(),
        Arc::new(Utc::now),
        cfg,
        default_embed_color,
    ));
    snapshot_svc.register_commands(router);

    let template_svc = Arc::new(TemplateService::with_config(
        Arc::clone(&snapshot_svc),
        confirmations,
        queue,
        suppression,
        guilds,
        logs,
        security,
        tickets,
        audit,
        cfg,
        default_embed_color,
    ));
    template_svc.register_commands(router);

    (snapshot_svc, template_svc)
}

pub(crate) async fn create_channel_with_fallback(
    queue: &ApiQueue,
    client: &Arc<dyn DiscordClient>,
    guild_id: &str,
    spec: CreateChannelSpec,
    warnings: &mut Vec<String>,
) -> Result<ChannelInfo, String> {
    let orig_kind = spec.kind;
    match queue
        .run(guild_id, || {
            client.guild_channel_create(guild_id, spec.clone())
        })
        .await
    {
        Ok(ch) => Ok(ch),
        Err(err) => {
            let fallback_kind = match orig_kind {
                ChannelType::GuildNews | ChannelType::GuildForum | ChannelType::GuildMedia => {
                    Some(ChannelType::GuildText)
                }
                ChannelType::GuildStageVoice => Some(ChannelType::GuildVoice),
                _ => None,
            };
            let Some(fb) = fallback_kind else {
                return Err(err.to_string());
            };
            let mut fb_spec = spec;
            fb_spec.kind = fb;
            let orig_name = fb_spec.name.clone();
            match queue
                .run(guild_id, || {
                    client.guild_channel_create(guild_id, fb_spec.clone())
                })
                .await
            {
                Ok(created) => {
                    warnings.push(format!(
                        "Channel #{orig_name} ({orig_kind:?}) fell back to {fb:?}: {err}"
                    ));
                    Ok(created)
                }
                Err(fb_err) => Err(format!(
                    "{orig_kind:?} failed ({err}); {fb:?} fallback failed ({fb_err})"
                )),
            }
        }
    }
}

pub(crate) fn remap_overwrites(
    overwrites: &[PermissionOverwriteData],
    role_id_map: &HashMap<String, String>,
) -> Vec<PermissionOverwriteData> {
    let mut out = Vec::new();
    for ow in overwrites {
        if ow.kind == 0 {
            if let Some(new_id) = role_id_map.get(&ow.id) {
                out.push(PermissionOverwriteData {
                    id: new_id.clone(),
                    kind: 0,
                    allow: ow.allow,
                    deny: ow.deny,
                });
            }
        } else {
            out.push(ow.clone());
        }
    }
    out
}

fn snapshot_command_def_with_limit(global_limit: usize) -> CommandDef {
    let limit = global_limit.max(1) as i64;
    CommandDef {
        name: "snapshot".to_string(),
        description: "Capture, inspect, configure quotas, and restore server snapshots".to_string(),
        description_localizations: tr_de_loc(
            "Sunucu anlık görüntülerini al, incele, kotaları ayarla ve geri yükle",
            "Server-Snapshots erstellen, prüfen, Limits setzen und wiederherstellen",
        ),
        default_member_permissions: Some(Permissions::ADMINISTRATOR),
        options: vec![
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "create".to_string(),
                description: "Create a manual snapshot of the current server structure".to_string(),
                options: vec![CommandOptionDef {
                    kind: CommandOptionType::String,
                    name: "label".to_string(),
                    description: "Optional descriptive label for this snapshot".to_string(),
                    required: false,
                    ..Default::default()
                }],
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "list".to_string(),
                description: "List saved snapshots and current retention quotas".to_string(),
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "panel".to_string(),
                description: "Open the interactive Snapshot Manager panel".to_string(),
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "quotas".to_string(),
                description: format!(
                    "View or update periodic snapshot quotas (global sum <= {limit})"
                ),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::Integer,
                        name: "hourly".to_string(),
                        description: "Max hourly snapshots to keep".to_string(),
                        min_value: Some(0),
                        max_value: Some(limit),
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::Integer,
                        name: "daily".to_string(),
                        description: "Max daily snapshots to keep".to_string(),
                        min_value: Some(0),
                        max_value: Some(limit),
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::Integer,
                        name: "weekly".to_string(),
                        description: "Max weekly snapshots to keep".to_string(),
                        min_value: Some(0),
                        max_value: Some(limit),
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::Integer,
                        name: "yearly".to_string(),
                        description: "Max yearly snapshots to keep".to_string(),
                        min_value: Some(0),
                        max_value: Some(limit),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "restore".to_string(),
                description:
                    "Restore the server structure from a saved snapshot (confirmation required)"
                        .to_string(),
                options: vec![CommandOptionDef {
                    kind: CommandOptionType::Integer,
                    name: "id".to_string(),
                    description: "Snapshot ID from /snapshot list".to_string(),
                    required: true,
                    min_value: Some(1),
                    ..Default::default()
                }],
                ..Default::default()
            },
        ],
        ..Default::default()
    }
}

pub(crate) fn sub_string<'a>(opts: &'a [CommandOption], name: &str) -> Option<&'a str> {
    opts.iter()
        .find(|o| o.name == name)
        .and_then(|o| match &o.value {
            CommandOptionValue::String(s) => Some(s.as_str()),
            _ => None,
        })
}

pub(crate) fn sub_int(opts: &[CommandOption], name: &str) -> Option<i64> {
    opts.iter()
        .find(|o| o.name == name)
        .and_then(|o| match &o.value {
            CommandOptionValue::Integer(v) => Some(*v),
            _ => None,
        })
}

#[cfg(test)]
pub(crate) mod test_support {
    use std::collections::{HashMap, HashSet};
    use std::sync::Mutex;

    use async_trait::async_trait;
    use chrono::{DateTime, Utc};

    use crate::bot::{
        AuditLogEntryInfo, ChannelInfo, ChannelMessageInfo, ChannelType, CreateChannelSpec,
        DiscordClient, DiscordError, Embed, GuildRoleDetails, GuildRoleSpec, Interaction,
        InteractionResponse, MessageSend, ModAuditEntry, ModAuditLogger, PermissionOverwriteData,
        Permissions, RoleInfo, RolePositionUpdate, WebhookInfo,
    };

    #[derive(Default)]
    pub struct StubState {
        pub next_id: u64,
        pub guild_ids: Vec<String>,
        pub roles: HashMap<String, Vec<GuildRoleDetails>>,
        pub channels: HashMap<String, Vec<ChannelInfo>>,
        pub fail_roles_list: bool,
        pub fail_interaction_edit_after_wipe: bool,
        pub fail_channel_kinds: HashSet<u8>,
        pub deleted_channels: Vec<String>,
        pub deleted_roles: Vec<String>,
        pub role_reorders: Vec<Vec<RolePositionUpdate>>,
        pub sent_complex: Vec<(String, MessageSend)>,
        pub responses: Vec<InteractionResponse>,
        pub edits: Vec<String>,
        pub rules_channel_updates: Vec<(String, String)>,
    }

    pub struct StubClient {
        pub state: Mutex<StubState>,
    }

    impl StubClient {
        pub fn new() -> Self {
            Self {
                state: Mutex::new(StubState {
                    next_id: 100,
                    guild_ids: vec!["g1".to_string()],
                    ..Default::default()
                }),
            }
        }
    }

    #[async_trait]
    impl DiscordClient for StubClient {
        fn bot_user_id(&self) -> String {
            "bot-1".to_string()
        }
        fn guild_name(&self, guild_id: &str) -> String {
            format!("Guild-{guild_id}")
        }
        fn channel_name(&self, _: &str) -> String {
            String::new()
        }
        fn role_name(&self, _: &str, _: &str) -> String {
            String::new()
        }
        fn cached_guild_ids(&self) -> Vec<String> {
            self.state.lock().unwrap().guild_ids.clone()
        }
        async fn interaction_respond(
            &self,
            _: &Interaction,
            resp: InteractionResponse,
        ) -> Result<(), DiscordError> {
            self.state.lock().unwrap().responses.push(resp);
            Ok(())
        }
        async fn interaction_response_edit(
            &self,
            _: &Interaction,
            content: &str,
        ) -> Result<(), DiscordError> {
            let mut st = self.state.lock().unwrap();
            if st.fail_interaction_edit_after_wipe && content.contains("failed") {
                return Err(DiscordError::NotFound {
                    code: 10003,
                    message: "Unknown Channel".to_string(),
                });
            }
            st.edits.push(content.to_string());
            Ok(())
        }
        async fn followup_message_create(
            &self,
            _: &Interaction,
            _: bool,
            _: &str,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn channel_message_send(&self, _: &str, _: &str) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn channel_message_send_embed(&self, _: &str, _: Embed) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn channel_message_send_complex(
            &self,
            channel_id: &str,
            data: MessageSend,
        ) -> Result<(), DiscordError> {
            self.state
                .lock()
                .unwrap()
                .sent_complex
                .push((channel_id.to_string(), data));
            Ok(())
        }
        async fn guild_ban_create_with_reason(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: u8,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_ban_delete(&self, _: &str, _: &str) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_member_delete_with_reason(
            &self,
            _: &str,
            _: &str,
            _: &str,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_member_timeout(
            &self,
            _: &str,
            _: &str,
            _: Option<DateTime<Utc>>,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_member_role_add(
            &self,
            _: &str,
            _: &str,
            _: &str,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_member_role_remove(
            &self,
            _: &str,
            _: &str,
            _: &str,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn member_has_role(&self, _: &str, _: &str, _: &str) -> Result<bool, DiscordError> {
            Ok(false)
        }
        async fn guild_member_nickname(
            &self,
            _: &str,
            _: &str,
            _: &str,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_owner_id(&self, _: &str) -> Result<String, DiscordError> {
            Ok("owner-1".to_string())
        }
        async fn member_highest_role_position(
            &self,
            _: &str,
            _: &str,
        ) -> Result<(i64, bool), DiscordError> {
            Ok((50, false))
        }
        async fn guild_member_permissions(&self, _: &str, _: &str) -> Result<u64, DiscordError> {
            Ok(Permissions::ADMINISTRATOR)
        }
        async fn role_info(&self, _: &str, role_id: &str) -> Result<RoleInfo, DiscordError> {
            Ok(RoleInfo {
                id: role_id.to_string(),
                ..Default::default()
            })
        }
        async fn channel_guild_id(&self, _: &str) -> Result<String, DiscordError> {
            Ok("g1".to_string())
        }
        async fn user_channel_permissions(&self, _: &str, _: &str) -> Result<u64, DiscordError> {
            Ok(Permissions::ALL)
        }
        async fn message_delete(&self, _: &str, _: &str) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn messages_bulk_delete(&self, _: &str, _: &[String]) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn channel_messages_list(
            &self,
            _: &str,
            _: u16,
        ) -> Result<Vec<ChannelMessageInfo>, DiscordError> {
            Ok(Vec::new())
        }
        async fn channel_message_send_with_attachment(
            &self,
            _: &str,
            _: MessageSend,
            _: &str,
            _: Vec<u8>,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_channels_list(
            &self,
            guild_id: &str,
        ) -> Result<Vec<ChannelInfo>, DiscordError> {
            Ok(self
                .state
                .lock()
                .unwrap()
                .channels
                .get(guild_id)
                .cloned()
                .unwrap_or_default())
        }
        async fn guild_channel_create(
            &self,
            guild_id: &str,
            spec: CreateChannelSpec,
        ) -> Result<ChannelInfo, DiscordError> {
            let mut st = self.state.lock().unwrap();
            if st.fail_channel_kinds.contains(&(spec.kind as u8)) {
                return Err(DiscordError::Api("non-community guild".to_string()));
            }
            st.next_id += 1;
            let id = format!("ch-{}", st.next_id);
            let info = ChannelInfo {
                id,
                guild_id: guild_id.to_string(),
                name: spec.name,
                kind: spec.kind,
                parent_id: spec.parent_id,
                position: spec.position.unwrap_or(0),
                topic: spec.topic.unwrap_or_default(),
                nsfw: spec.nsfw.unwrap_or(false),
                rate_limit_per_user: spec.rate_limit_per_user.unwrap_or(0),
                bitrate: spec.bitrate.unwrap_or(0),
                user_limit: spec.user_limit.unwrap_or(0),
                permission_overwrites: spec.permission_overwrites,
            };
            st.channels
                .entry(guild_id.to_string())
                .or_default()
                .push(info.clone());
            Ok(info)
        }
        async fn guild_channel_delete(&self, channel_id: &str) -> Result<(), DiscordError> {
            let mut st = self.state.lock().unwrap();
            st.deleted_channels.push(channel_id.to_string());
            for list in st.channels.values_mut() {
                list.retain(|c| c.id != channel_id);
            }
            Ok(())
        }
        async fn channel_permission_overwrite_set(
            &self,
            _: &str,
            _: PermissionOverwriteData,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn channel_permission_overwrite_delete(
            &self,
            _: &str,
            _: &str,
            _: u8,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_roles_list(
            &self,
            guild_id: &str,
        ) -> Result<Vec<GuildRoleDetails>, DiscordError> {
            let st = self.state.lock().unwrap();
            if st.fail_roles_list {
                return Err(DiscordError::Api("simulated failure".to_string()));
            }
            Ok(st.roles.get(guild_id).cloned().unwrap_or_default())
        }
        async fn guild_role_create(
            &self,
            guild_id: &str,
            spec: GuildRoleSpec,
        ) -> Result<GuildRoleDetails, DiscordError> {
            let mut st = self.state.lock().unwrap();
            st.next_id += 1;
            let id = format!("role-{}", st.next_id);
            let pos = st.roles.get(guild_id).map(|v| v.len() as i64).unwrap_or(1);
            let details = GuildRoleDetails {
                id,
                name: spec.name,
                color: spec.color,
                hoist: spec.hoist,
                mentionable: spec.mentionable,
                permissions: spec.permissions,
                position: pos,
                managed: false,
            };
            st.roles
                .entry(guild_id.to_string())
                .or_default()
                .push(details.clone());
            Ok(details)
        }
        async fn guild_role_edit(
            &self,
            _: &str,
            role_id: &str,
            spec: GuildRoleSpec,
        ) -> Result<GuildRoleDetails, DiscordError> {
            Ok(GuildRoleDetails {
                id: role_id.to_string(),
                name: spec.name,
                color: spec.color,
                hoist: spec.hoist,
                mentionable: spec.mentionable,
                permissions: spec.permissions,
                position: 1,
                managed: false,
            })
        }
        async fn guild_roles_reorder(
            &self,
            guild_id: &str,
            positions: &[RolePositionUpdate],
        ) -> Result<(), DiscordError> {
            let mut st = self.state.lock().unwrap();
            st.role_reorders.push(positions.to_vec());
            if let Some(list) = st.roles.get_mut(guild_id) {
                for upd in positions {
                    if let Some(r) = list.iter_mut().find(|r| r.id == upd.role_id) {
                        r.position = upd.position;
                    }
                }
            }
            Ok(())
        }
        async fn guild_role_delete(
            &self,
            guild_id: &str,
            role_id: &str,
        ) -> Result<(), DiscordError> {
            let mut st = self.state.lock().unwrap();
            st.deleted_roles.push(role_id.to_string());
            if let Some(list) = st.roles.get_mut(guild_id) {
                list.retain(|r| r.id != role_id);
            }
            Ok(())
        }
        async fn guild_member_roles_list(
            &self,
            _: &str,
            _: &str,
        ) -> Result<Vec<String>, DiscordError> {
            Ok(Vec::new())
        }
        async fn channel_webhooks_list(&self, _: &str) -> Result<Vec<WebhookInfo>, DiscordError> {
            Ok(Vec::new())
        }
        async fn webhook_delete(&self, _: &str) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn set_guild_rules_channel(
            &self,
            guild_id: &str,
            channel_id: &str,
        ) -> Result<(), DiscordError> {
            self.state
                .lock()
                .unwrap()
                .rules_channel_updates
                .push((guild_id.to_string(), channel_id.to_string()));
            Ok(())
        }
        async fn guild_audit_logs_list(
            &self,
            _: &str,
            _: Option<u8>,
            _: u8,
        ) -> Result<Vec<AuditLogEntryInfo>, DiscordError> {
            Ok(Vec::new())
        }
    }

    #[derive(Default)]
    pub struct RecordingAudit {
        pub entries: Mutex<Vec<ModAuditEntry>>,
    }

    #[async_trait]
    impl ModAuditLogger for RecordingAudit {
        async fn log_moderation(&self, _: std::sync::Arc<dyn DiscordClient>, entry: ModAuditEntry) {
            self.entries.lock().unwrap().push(entry);
        }
        fn mark_mod_action(&self, _: &str, _: &str, _: &str) {}
        fn clear_mod_action(&self, _: &str, _: &str, _: &str) {}
    }

    pub fn make_channel(id: &str, name: &str, kind: ChannelType) -> ChannelInfo {
        ChannelInfo {
            id: id.to_string(),
            guild_id: "g1".to_string(),
            name: name.to_string(),
            kind,
            ..Default::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicI64, Ordering};

    use chrono::TimeZone;

    use super::test_support::{make_channel, RecordingAudit, StubClient};
    use super::*;
    use crate::store::{ConfirmationRepo, SnapshotQuota, SqliteDb};

    fn make_service(
        db: &SqliteDb,
        clock_ms: Arc<AtomicI64>,
        audit: Arc<RecordingAudit>,
    ) -> (Arc<SnapshotService>, Arc<SnapshotRepo>) {
        let snapshots = Arc::new(SnapshotRepo::new(db.clone()));
        let confirmations = Arc::new(ConfirmationService::new(Arc::new(ConfirmationRepo::new(
            db.clone(),
        ))));
        let queue = Arc::new(ApiQueue::for_tests());
        let suppression = Arc::new(ActiveOperationGuard::new());
        let guilds = Arc::new(GuildRepo::new(db.clone()));
        let svc = Arc::new(SnapshotService::with_clock(
            Arc::clone(&snapshots),
            queue,
            suppression,
            confirmations,
            guilds,
            Some(audit),
            Arc::new(move || {
                Utc.timestamp_millis_opt(clock_ms.load(Ordering::SeqCst))
                    .unwrap()
            }),
        ));
        (svc, snapshots)
    }

    #[test]
    fn remap_overwrites_preserves_members_and_maps_roles() {
        let mut map = HashMap::new();
        map.insert("old-guild".to_string(), "new-guild".to_string());
        map.insert("old-mod".to_string(), "new-mod".to_string());
        map.insert("managed-1".to_string(), "managed-1".to_string());

        let input = vec![
            PermissionOverwriteData {
                id: "old-guild".to_string(),
                kind: 0,
                allow: 0,
                deny: Permissions::SEND_MESSAGES,
            },
            PermissionOverwriteData {
                id: "old-mod".to_string(),
                kind: 0,
                allow: Permissions::VIEW_CHANNEL,
                deny: 0,
            },
            PermissionOverwriteData {
                id: "managed-1".to_string(),
                kind: 0,
                allow: Permissions::ADMINISTRATOR,
                deny: 0,
            },
            PermissionOverwriteData {
                id: "deleted-role".to_string(),
                kind: 0,
                allow: Permissions::VIEW_CHANNEL,
                deny: 0,
            },
            PermissionOverwriteData {
                id: "user-42".to_string(),
                kind: 1,
                allow: 0,
                deny: Permissions::VIEW_CHANNEL,
            },
        ];

        let remapped = remap_overwrites(&input, &map);
        assert_eq!(remapped.len(), 4);
        assert_eq!(remapped[0].id, "new-guild");
        assert_eq!(remapped[1].id, "new-mod");
        assert_eq!(remapped[2].id, "managed-1");
        assert_eq!(remapped[3].id, "user-42");
        assert_eq!(remapped[3].kind, 1);
    }

    #[tokio::test]
    async fn periodic_tick_respects_due_intervals_quotas_and_cancel() {
        let db = SqliteDb::open(":memory:").unwrap();
        db.migrate().unwrap();
        let clock_ms = Arc::new(AtomicI64::new(10_000_000_000));
        let audit = Arc::new(RecordingAudit::default());
        let (svc, repo) = make_service(&db, Arc::clone(&clock_ms), audit);
        let client: Arc<dyn DiscordClient> = Arc::new(StubClient::new());

        repo.set_quotas(SnapshotQuota {
            guild_id: "g1".to_string(),
            hourly_quota: 5,
            daily_quota: 2,
            weekly_quota: 0,
            yearly_quota: 0,
        })
        .await
        .unwrap();

        // First tick: Hourly + Daily are due (Weekly/Yearly have quota 0 -> skipped).
        assert_eq!(svc.run_periodic_tick(Arc::clone(&client)).await, 2);
        assert_eq!(repo.list("g1").await.unwrap().len(), 2);

        // Immediately ticking again: nothing due.
        assert_eq!(svc.run_periodic_tick(Arc::clone(&client)).await, 0);

        // Advance +1h -> only Hourly due.
        clock_ms.fetch_add(HOURLY_INTERVAL_MS, Ordering::SeqCst);
        assert_eq!(svc.run_periodic_tick(Arc::clone(&client)).await, 1);
        assert_eq!(repo.list("g1").await.unwrap().len(), 3);

        // Worker cancellation stops cleanly.
        let cancel = CancellationToken::new();
        let handle =
            svc.start_periodic_worker(cancel.clone(), Arc::clone(&client), Duration::from_secs(60));
        cancel.cancel();
        handle.await.unwrap();
    }

    #[tokio::test]
    async fn restore_latest_auto_empty_and_non_community_fallback() {
        let db = SqliteDb::open(":memory:").unwrap();
        db.migrate().unwrap();
        let clock_ms = Arc::new(AtomicI64::new(5_000_000));
        let audit = Arc::new(RecordingAudit::default());
        let (svc, _repo) = make_service(&db, clock_ms, Arc::clone(&audit));
        let stub = Arc::new(StubClient::new());
        {
            let mut st = stub.state.lock().unwrap();
            st.roles.insert(
                "g1".to_string(),
                vec![
                    GuildRoleDetails {
                        id: "g1".to_string(),
                        name: "@everyone".to_string(),
                        position: 0,
                        ..Default::default()
                    },
                    GuildRoleDetails {
                        id: "r-managed".to_string(),
                        name: "ManagedBot".to_string(),
                        position: 5,
                        managed: true,
                        ..Default::default()
                    },
                    GuildRoleDetails {
                        id: "r-mod".to_string(),
                        name: "Moderator".to_string(),
                        position: 3,
                        managed: false,
                        ..Default::default()
                    },
                ],
            );
            st.channels.insert(
                "g1".to_string(),
                vec![
                    make_channel("ch-cat", "Staff", ChannelType::GuildCategory),
                    ChannelInfo {
                        id: "ch-forum".to_string(),
                        guild_id: "g1".to_string(),
                        name: "forum-help".to_string(),
                        kind: ChannelType::GuildForum,
                        parent_id: Some("ch-cat".to_string()),
                        position: 1,
                        permission_overwrites: vec![
                            PermissionOverwriteData {
                                id: "r-managed".to_string(),
                                kind: 0,
                                allow: Permissions::VIEW_CHANNEL,
                                deny: 0,
                            },
                            PermissionOverwriteData {
                                id: "r-mod".to_string(),
                                kind: 0,
                                allow: Permissions::SEND_MESSAGES,
                                deny: 0,
                            },
                        ],
                        ..Default::default()
                    },
                    make_channel("ch-log", "mod-log", ChannelType::GuildText),
                ],
            );
        }
        let client: Arc<dyn DiscordClient> = stub.clone();

        // Empty snapshot case handled gracefully with audit log.
        let empty_msg = svc
            .restore_latest_auto(Arc::clone(&client), "g1", "anti_nuke")
            .await
            .unwrap();
        assert!(empty_msg.contains("no snapshot exists"));
        assert_eq!(audit.entries.lock().unwrap().len(), 1);

        // Capture snapshot, simulate nuke + non-community GuildForum failure.
        svc.create_snapshot(
            Arc::clone(&client),
            "g1",
            SnapshotPeriod::Manual,
            "pre-nuke",
            "admin-1",
        )
        .await
        .unwrap();
        {
            let mut st = stub.state.lock().unwrap();
            st.fail_channel_kinds.insert(ChannelType::GuildForum as u8);
            st.channels.get_mut("g1").unwrap().clear();
        }

        let res = svc
            .restore_latest_auto(Arc::clone(&client), "g1", "channel_delete_breach")
            .await
            .unwrap();
        assert!(res.contains("restored"));

        let st = stub.state.lock().unwrap();
        assert!(!st.role_reorders.is_empty());
        let recreated_channels = st.channels.get("g1").unwrap();
        // forum-help fell back to GuildText and preserved kept managed role overwrite.
        let forum_fb = recreated_channels
            .iter()
            .find(|c| c.name == "forum-help")
            .expect("forum-help recreated");
        assert_eq!(forum_fb.kind, ChannelType::GuildText);
        assert!(forum_fb
            .permission_overwrites
            .iter()
            .any(|ow| ow.id == "r-managed"));
        assert!(!st.sent_complex.is_empty());
    }
}
