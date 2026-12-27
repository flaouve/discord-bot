mod common;

use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, TimeZone, Utc};
use common::{open_memory_db, FakeClient};
use kekse_bot::bot::{
    ActiveOperationGuard, ApiQueue, ApplicationCommandData, AuditLogEntryInfo, ChannelInfo,
    ChannelMessageInfo, ChannelType, CommandOption, CommandOptionValue, Component,
    ConfirmationService, CreateChannelSpec, DiscordClient, DiscordError, Embed, GuildRoleDetails,
    GuildRoleSpec, Interaction, InteractionData, InteractionResponse, InteractionType, Member,
    MessageComponentData, MessageSend, ModAuditEntry, ModAuditLogger, PermissionOverwriteData,
    Permissions, RoleInfo, RolePositionUpdate, Router, User, WebhookInfo, CANCEL_PREFIX,
    CONFIRMATION_TTL_SECS, CONFIRM_PREFIX,
};
use kekse_bot::logging::LoggingService;
use kekse_bot::snapshot::templates::TemplateApplyPayload;
use kekse_bot::snapshot::{
    all_templates, parse_discord_template_json, SnapshotService, TemplateId, TemplateService,
    DAILY_INTERVAL_MS, HOURLY_INTERVAL_MS, WEEKLY_INTERVAL_MS, YEARLY_INTERVAL_MS,
};
use kekse_bot::store::{
    BypassScope, ConfirmationRepo, GuildRepo, LogRepo, SecurityRepo, SnapshotPeriod, SnapshotQuota,
    SnapshotRepo, GLOBAL_SNAPSHOT_LIMIT,
};
use kekse_bot::{build_app, WiredApp};
use tokio_util::sync::CancellationToken;

const GUILD_ID: &str = "100000000000000030";
const OWNER_ID: &str = "100000000000000031";
const BOT_ID: &str = "100000000000000032";
const ADMIN_ID: &str = "100000000000000033";
const ADMIN2_ID: &str = "100000000000000034";
const NON_ADMIN_ID: &str = "100000000000000035";

const CH_CAT: &str = "200000000000000030";
const CH_GENERAL: &str = "200000000000000031";
const CH_NEWS: &str = "200000000000000032";
const CH_STAGE: &str = "200000000000000033";
const CH_MODLOG: &str = "200000000000000034";

const ROLE_MANAGED: &str = "300000000000000030";
const ROLE_HIGH: &str = "300000000000000031";
const ROLE_MEMBER: &str = "300000000000000032";
const ROLE_MOD: &str = "300000000000000033";

fn setup_client() -> Arc<FakeClient> {
    let client = Arc::new(FakeClient::new(BOT_ID));
    {
        let mut st = client.state.lock().unwrap();
        st.guild_names
            .insert(GUILD_ID.to_string(), "Snap Guild".to_string());
        st.guild_owners
            .insert(GUILD_ID.to_string(), OWNER_ID.to_string());
        st.channel_names
            .insert(CH_MODLOG.to_string(), "mod-log".to_string());

        st.member_positions
            .insert((GUILD_ID.to_string(), BOT_ID.to_string()), Ok((50, true)));
        st.member_positions
            .insert((GUILD_ID.to_string(), ADMIN_ID.to_string()), Ok((40, true)));
        st.member_positions.insert(
            (GUILD_ID.to_string(), ADMIN2_ID.to_string()),
            Ok((40, true)),
        );
        st.member_positions.insert(
            (GUILD_ID.to_string(), NON_ADMIN_ID.to_string()),
            Ok((5, false)),
        );

        st.member_permissions.insert(
            (GUILD_ID.to_string(), BOT_ID.to_string()),
            Ok(Permissions::ALL),
        );
        st.member_permissions.insert(
            (GUILD_ID.to_string(), ADMIN_ID.to_string()),
            Ok(Permissions::ADMINISTRATOR),
        );
        st.member_permissions.insert(
            (GUILD_ID.to_string(), ADMIN2_ID.to_string()),
            Ok(Permissions::ADMINISTRATOR),
        );
        st.member_permissions.insert(
            (GUILD_ID.to_string(), NON_ADMIN_ID.to_string()),
            Ok(Permissions::MANAGE_GUILD),
        );

        st.guild_roles.insert(
            GUILD_ID.to_string(),
            vec![
                GuildRoleDetails {
                    id: GUILD_ID.to_string(),
                    name: "@everyone".to_string(),
                    position: 0,
                    permissions: Permissions::VIEW_CHANNEL,
                    ..Default::default()
                },
                GuildRoleDetails {
                    id: ROLE_MEMBER.to_string(),
                    name: "Member".to_string(),
                    position: 5,
                    color: 0x112233,
                    permissions: Permissions::SEND_MESSAGES,
                    ..Default::default()
                },
                GuildRoleDetails {
                    id: ROLE_MOD.to_string(),
                    name: "Moderator".to_string(),
                    position: 20,
                    hoist: true,
                    permissions: Permissions::KICK_MEMBERS,
                    ..Default::default()
                },
                GuildRoleDetails {
                    id: ROLE_MANAGED.to_string(),
                    name: "IntegrationBot".to_string(),
                    position: 30,
                    managed: true,
                    ..Default::default()
                },
                GuildRoleDetails {
                    id: ROLE_HIGH.to_string(),
                    name: "HigherRole".to_string(),
                    position: 60,
                    permissions: Permissions::ADMINISTRATOR,
                    ..Default::default()
                },
            ],
        );

        st.channels.insert(
            GUILD_ID.to_string(),
            vec![
                ChannelInfo {
                    id: CH_CAT.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "Community".to_string(),
                    kind: ChannelType::GuildCategory,
                    position: 0,
                    ..Default::default()
                },
                ChannelInfo {
                    id: CH_GENERAL.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "general".to_string(),
                    kind: ChannelType::GuildText,
                    parent_id: Some(CH_CAT.to_string()),
                    position: 1,
                    permission_overwrites: vec![
                        PermissionOverwriteData {
                            id: GUILD_ID.to_string(),
                            kind: 0,
                            allow: Permissions::VIEW_CHANNEL,
                            deny: 0,
                        },
                        PermissionOverwriteData {
                            id: ROLE_MEMBER.to_string(),
                            kind: 0,
                            allow: Permissions::SEND_MESSAGES,
                            deny: 0,
                        },
                        PermissionOverwriteData {
                            id: ROLE_MANAGED.to_string(),
                            kind: 0,
                            allow: Permissions::EMBED_LINKS,
                            deny: 0,
                        },
                        PermissionOverwriteData {
                            id: ROLE_HIGH.to_string(),
                            kind: 0,
                            allow: Permissions::MANAGE_CHANNELS,
                            deny: 0,
                        },
                        PermissionOverwriteData {
                            id: ADMIN_ID.to_string(),
                            kind: 1,
                            allow: Permissions::VIEW_CHANNEL,
                            deny: 0,
                        },
                    ],
                    ..Default::default()
                },
                ChannelInfo {
                    id: CH_NEWS.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "announcements".to_string(),
                    kind: ChannelType::GuildNews,
                    parent_id: Some(CH_CAT.to_string()),
                    position: 2,
                    ..Default::default()
                },
                ChannelInfo {
                    id: CH_STAGE.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "townhall".to_string(),
                    kind: ChannelType::GuildStageVoice,
                    parent_id: Some(CH_CAT.to_string()),
                    position: 3,
                    bitrate: 64_000,
                    ..Default::default()
                },
                ChannelInfo {
                    id: CH_MODLOG.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "mod-log".to_string(),
                    kind: ChannelType::GuildText,
                    position: 4,
                    ..Default::default()
                },
            ],
        );
    }

    client
}

fn slash(invoker_id: &str, perms: u64, cmd: &str, options: Vec<CommandOption>) -> Interaction {
    Interaction {
        id: "int-1".to_string(),
        token: "tok".to_string(),
        kind: InteractionType::ApplicationCommand,
        guild_id: GUILD_ID.to_string(),
        channel_id: CH_GENERAL.to_string(),
        member: Some(Member {
            guild_id: GUILD_ID.to_string(),
            permissions: perms,
            user: Some(User {
                id: invoker_id.to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            id: "cmd".to_string(),
            name: cmd.to_string(),
            options,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn btn(invoker_id: &str, perms: u64, custom_id: &str) -> Interaction {
    Interaction {
        id: "int-btn".to_string(),
        token: "tok".to_string(),
        kind: InteractionType::MessageComponent,
        guild_id: GUILD_ID.to_string(),
        channel_id: CH_GENERAL.to_string(),
        member: Some(Member {
            guild_id: GUILD_ID.to_string(),
            permissions: perms,
            user: Some(User {
                id: invoker_id.to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: custom_id.to_string(),
            component_type: 2,
            values: Vec::new(),
        }),
        ..Default::default()
    }
}

fn subcmd(name: &str, options: Vec<CommandOption>) -> CommandOption {
    CommandOption {
        name: name.to_string(),
        value: CommandOptionValue::SubCommand(options),
    }
}

fn opt_str(name: &str, val: &str) -> CommandOption {
    CommandOption {
        name: name.to_string(),
        value: CommandOptionValue::String(val.to_string()),
    }
}

fn opt_int(name: &str, val: i64) -> CommandOption {
    CommandOption {
        name: name.to_string(),
        value: CommandOptionValue::Integer(val),
    }
}

fn extract_confirm_cancel_ids(resp: &InteractionResponse) -> (String, String) {
    let data = resp.data.as_ref().expect("prompt response data");
    let mut confirm_id = String::new();
    let mut cancel_id = String::new();
    for row in &data.components {
        for comp in &row.components {
            if let Component::Button { custom_id, .. } = comp {
                if custom_id.starts_with(CONFIRM_PREFIX) {
                    confirm_id = custom_id.clone();
                } else if custom_id.starts_with(CANCEL_PREFIX) {
                    cancel_id = custom_id.clone();
                }
            }
        }
    }
    (confirm_id, cancel_id)
}

/// Wrapper client that fails `guild_roles_list` to verify pre-apply safety snapshot abort behavior.
struct FailingRolesClient {
    inner: Arc<FakeClient>,
}

#[async_trait]
impl DiscordClient for FailingRolesClient {
    fn bot_user_id(&self) -> String {
        self.inner.bot_user_id()
    }
    fn guild_name(&self, guild_id: &str) -> String {
        self.inner.guild_name(guild_id)
    }
    fn channel_name(&self, channel_id: &str) -> String {
        self.inner.channel_name(channel_id)
    }
    fn role_name(&self, guild_id: &str, role_id: &str) -> String {
        self.inner.role_name(guild_id, role_id)
    }
    async fn interaction_respond(
        &self,
        i: &Interaction,
        r: InteractionResponse,
    ) -> Result<(), DiscordError> {
        self.inner.interaction_respond(i, r).await
    }
    async fn interaction_response_edit(
        &self,
        i: &Interaction,
        c: &str,
    ) -> Result<(), DiscordError> {
        self.inner.interaction_response_edit(i, c).await
    }
    async fn followup_message_create(
        &self,
        i: &Interaction,
        e: bool,
        c: &str,
    ) -> Result<(), DiscordError> {
        self.inner.followup_message_create(i, e, c).await
    }
    async fn channel_message_send(&self, ch: &str, c: &str) -> Result<(), DiscordError> {
        self.inner.channel_message_send(ch, c).await
    }
    async fn channel_message_send_embed(&self, ch: &str, e: Embed) -> Result<(), DiscordError> {
        self.inner.channel_message_send_embed(ch, e).await
    }
    async fn channel_message_send_complex(
        &self,
        ch: &str,
        d: MessageSend,
    ) -> Result<(), DiscordError> {
        self.inner.channel_message_send_complex(ch, d).await
    }
    async fn guild_ban_create_with_reason(
        &self,
        g: &str,
        u: &str,
        r: &str,
        d: u8,
    ) -> Result<(), DiscordError> {
        self.inner.guild_ban_create_with_reason(g, u, r, d).await
    }
    async fn guild_ban_delete(&self, g: &str, u: &str) -> Result<(), DiscordError> {
        self.inner.guild_ban_delete(g, u).await
    }
    async fn guild_member_delete_with_reason(
        &self,
        g: &str,
        u: &str,
        r: &str,
    ) -> Result<(), DiscordError> {
        self.inner.guild_member_delete_with_reason(g, u, r).await
    }
    async fn guild_member_timeout(
        &self,
        g: &str,
        u: &str,
        until: Option<DateTime<Utc>>,
    ) -> Result<(), DiscordError> {
        self.inner.guild_member_timeout(g, u, until).await
    }
    async fn guild_member_role_add(&self, g: &str, u: &str, r: &str) -> Result<(), DiscordError> {
        self.inner.guild_member_role_add(g, u, r).await
    }
    async fn guild_member_role_remove(
        &self,
        g: &str,
        u: &str,
        r: &str,
    ) -> Result<(), DiscordError> {
        self.inner.guild_member_role_remove(g, u, r).await
    }
    async fn member_has_role(&self, g: &str, u: &str, r: &str) -> Result<bool, DiscordError> {
        self.inner.member_has_role(g, u, r).await
    }
    async fn guild_member_nickname(&self, g: &str, u: &str, n: &str) -> Result<(), DiscordError> {
        self.inner.guild_member_nickname(g, u, n).await
    }
    async fn guild_owner_id(&self, g: &str) -> Result<String, DiscordError> {
        self.inner.guild_owner_id(g).await
    }
    async fn member_highest_role_position(
        &self,
        g: &str,
        u: &str,
    ) -> Result<(i64, bool), DiscordError> {
        self.inner.member_highest_role_position(g, u).await
    }
    async fn guild_member_permissions(&self, g: &str, u: &str) -> Result<u64, DiscordError> {
        self.inner.guild_member_permissions(g, u).await
    }
    async fn role_info(&self, g: &str, r: &str) -> Result<RoleInfo, DiscordError> {
        self.inner.role_info(g, r).await
    }
    async fn channel_guild_id(&self, ch: &str) -> Result<String, DiscordError> {
        self.inner.channel_guild_id(ch).await
    }
    async fn user_channel_permissions(&self, u: &str, ch: &str) -> Result<u64, DiscordError> {
        self.inner.user_channel_permissions(u, ch).await
    }
    async fn message_delete(&self, ch: &str, m: &str) -> Result<(), DiscordError> {
        self.inner.message_delete(ch, m).await
    }
    async fn messages_bulk_delete(&self, ch: &str, ids: &[String]) -> Result<(), DiscordError> {
        self.inner.messages_bulk_delete(ch, ids).await
    }
    async fn channel_messages_list(
        &self,
        ch: &str,
        l: u16,
    ) -> Result<Vec<ChannelMessageInfo>, DiscordError> {
        self.inner.channel_messages_list(ch, l).await
    }
    async fn channel_message_send_with_attachment(
        &self,
        ch: &str,
        d: MessageSend,
        f: &str,
        b: Vec<u8>,
    ) -> Result<(), DiscordError> {
        self.inner
            .channel_message_send_with_attachment(ch, d, f, b)
            .await
    }
    async fn guild_channels_list(&self, g: &str) -> Result<Vec<ChannelInfo>, DiscordError> {
        self.inner.guild_channels_list(g).await
    }
    async fn guild_channel_create(
        &self,
        g: &str,
        s: CreateChannelSpec,
    ) -> Result<ChannelInfo, DiscordError> {
        self.inner.guild_channel_create(g, s).await
    }
    async fn guild_channel_delete(&self, ch: &str) -> Result<(), DiscordError> {
        self.inner.guild_channel_delete(ch).await
    }
    async fn channel_permission_overwrite_set(
        &self,
        ch: &str,
        o: PermissionOverwriteData,
    ) -> Result<(), DiscordError> {
        self.inner.channel_permission_overwrite_set(ch, o).await
    }
    async fn channel_permission_overwrite_delete(
        &self,
        ch: &str,
        t: &str,
        k: u8,
    ) -> Result<(), DiscordError> {
        self.inner
            .channel_permission_overwrite_delete(ch, t, k)
            .await
    }
    async fn guild_roles_list(&self, _g: &str) -> Result<Vec<GuildRoleDetails>, DiscordError> {
        Err(DiscordError::Api(
            "simulated roles fetch failure".to_string(),
        ))
    }
    async fn guild_role_create(
        &self,
        g: &str,
        s: GuildRoleSpec,
    ) -> Result<GuildRoleDetails, DiscordError> {
        self.inner.guild_role_create(g, s).await
    }
    async fn guild_role_edit(
        &self,
        g: &str,
        r: &str,
        s: GuildRoleSpec,
    ) -> Result<GuildRoleDetails, DiscordError> {
        self.inner.guild_role_edit(g, r, s).await
    }
    async fn guild_roles_reorder(
        &self,
        g: &str,
        p: &[RolePositionUpdate],
    ) -> Result<(), DiscordError> {
        self.inner.guild_roles_reorder(g, p).await
    }
    async fn guild_role_delete(&self, g: &str, r: &str) -> Result<(), DiscordError> {
        self.inner.guild_role_delete(g, r).await
    }
    async fn guild_member_roles_list(&self, g: &str, u: &str) -> Result<Vec<String>, DiscordError> {
        self.inner.guild_member_roles_list(g, u).await
    }
    async fn channel_webhooks_list(&self, ch: &str) -> Result<Vec<WebhookInfo>, DiscordError> {
        self.inner.channel_webhooks_list(ch).await
    }
    async fn webhook_delete(&self, w: &str) -> Result<(), DiscordError> {
        self.inner.webhook_delete(w).await
    }
    async fn guild_audit_logs_list(
        &self,
        g: &str,
        a: Option<u8>,
        l: u8,
    ) -> Result<Vec<AuditLogEntryInfo>, DiscordError> {
        self.inner.guild_audit_logs_list(g, a, l).await
    }
}

// ============================================================================
// 1. Snapshot Quotas, Global 40-Cap & Periodic Worker Tests
// ============================================================================

#[tokio::test]
async fn snapshot_quotas_partial_merge_sum_validation_global_40_cap_and_periodic_worker() {
    let db = open_memory_db();
    let app: WiredApp = build_app(db.clone(), "Kekse");
    let client = setup_client();

    // Default quotas = 10/3/2/2
    let def_q = app.snapshots_repo.get_quotas(GUILD_ID).await.unwrap();
    assert_eq!(
        (
            def_q.hourly_quota,
            def_q.daily_quota,
            def_q.weekly_quota,
            def_q.yearly_quota
        ),
        (10, 3, 2, 2)
    );

    // Partial /snapshot quotas update merges with existing values
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "snapshot",
                vec![subcmd("quotas", vec![opt_int("hourly", 20)])],
            ),
        )
        .await;
    let merged = app.snapshots_repo.get_quotas(GUILD_ID).await.unwrap();
    assert_eq!(
        (
            merged.hourly_quota,
            merged.daily_quota,
            merged.weekly_quota,
            merged.yearly_quota
        ),
        (20, 3, 2, 2)
    );

    // Reject if sum > 40 (20 + 20 + 2 + 2 = 44 > 40)
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "snapshot",
                vec![subcmd("quotas", vec![opt_int("daily", 20)])],
            ),
        )
        .await;
    assert!(client
        .responses()
        .last()
        .unwrap()
        .resp
        .data
        .as_ref()
        .unwrap()
        .content
        .contains("cannot exceed"));
    assert_eq!(
        app.snapshots_repo
            .get_quotas(GUILD_ID)
            .await
            .unwrap()
            .daily_quota,
        3
    );

    // Set quotas to 25/10/3/2 = 40 and create 55 mixed snapshots across all 5 periods -> NEVER exceeds 40!
    app.snapshots_repo
        .set_quotas(SnapshotQuota {
            guild_id: GUILD_ID.to_string(),
            hourly_quota: 25,
            daily_quota: 10,
            weekly_quota: 3,
            yearly_quota: 2,
        })
        .await
        .unwrap();

    let base_ms = 1_700_000_000_000_i64;
    let mut periods = Vec::new();
    periods.extend(std::iter::repeat_n(SnapshotPeriod::Hourly, 25));
    periods.extend(std::iter::repeat_n(SnapshotPeriod::Daily, 10));
    periods.extend(std::iter::repeat_n(SnapshotPeriod::Weekly, 3));
    periods.extend(std::iter::repeat_n(SnapshotPeriod::Yearly, 2));
    periods.extend(std::iter::repeat_n(SnapshotPeriod::Manual, 15));
    for (i, p) in periods.into_iter().enumerate() {
        app.snapshot_svc
            .create_snapshot(client.clone(), GUILD_ID, p, &format!("snap-{i}"), ADMIN_ID)
            .await
            .unwrap();
        let count = app.snapshots_repo.list(GUILD_ID).await.unwrap().len();
        assert!(
            count <= GLOBAL_SNAPSHOT_LIMIT,
            "global cap exceeded at iteration {i}: {count}"
        );
    }
    assert_eq!(
        app.snapshots_repo.list(GUILD_ID).await.unwrap().len(),
        GLOBAL_SNAPSHOT_LIMIT
    );

    // Periodic worker tick test with controllable clock on separate guild
    let periodic_guild = "100000000000000099";
    {
        let mut st = client.state.lock().unwrap();
        st.guild_names
            .insert(periodic_guild.to_string(), "Periodic".to_string());
    }
    let clock_ms = Arc::new(AtomicI64::new(base_ms));
    let clock_c = Arc::clone(&clock_ms);
    let periodic_svc = Arc::new(SnapshotService::with_clock(
        app.snapshots_repo.clone(),
        Arc::new(ApiQueue::for_tests()),
        app.suppression.clone(),
        app.confirmations.clone(),
        app.guilds.clone(),
        None,
        Arc::new(move || {
            Utc.timestamp_millis_opt(clock_c.load(Ordering::SeqCst))
                .unwrap()
        }),
    ));

    // Fresh guild: all 4 periodic tiers (hourly, daily, weekly, yearly) are due
    let created_1 = periodic_svc.run_periodic_tick(client.clone()).await;
    assert!(created_1 >= 4);

    // Immediate tick: nothing is due
    let created_2 = periodic_svc.run_periodic_tick(client.clone()).await;
    assert_eq!(created_2, 0);

    // Advance 1h -> only hourly is due
    clock_ms.fetch_add(HOURLY_INTERVAL_MS, Ordering::SeqCst);
    let created_3 = periodic_svc.run_periodic_tick(client.clone()).await;
    assert_eq!(created_3, 1);

    // Advance 1d -> hourly + daily due
    clock_ms.fetch_add(DAILY_INTERVAL_MS, Ordering::SeqCst);
    let created_4 = periodic_svc.run_periodic_tick(client.clone()).await;
    assert_eq!(created_4, 2);

    // Advance 7d -> hourly + daily + weekly due
    clock_ms.fetch_add(WEEKLY_INTERVAL_MS, Ordering::SeqCst);
    let created_5 = periodic_svc.run_periodic_tick(client.clone()).await;
    assert_eq!(created_5, 3);

    // Advance 365d -> all 4 due
    clock_ms.fetch_add(YEARLY_INTERVAL_MS, Ordering::SeqCst);
    let created_6 = periodic_svc.run_periodic_tick(client.clone()).await;
    assert_eq!(created_6, 4);

    // start_periodic_worker stops cleanly on CancellationToken
    let cancel = CancellationToken::new();
    let handle =
        periodic_svc.start_periodic_worker(cancel.clone(), client, Duration::from_millis(25));
    cancel.cancel();
    tokio::time::timeout(Duration::from_secs(2), handle)
        .await
        .expect("periodic worker stop timeout")
        .expect("periodic worker join");
}

// ============================================================================
// 2. Snapshot Restore, Confirmation Security, 429 Retry, Remap & Fallback
// ============================================================================

#[tokio::test]
async fn snapshot_restore_confirmation_security_and_ttl_expiry() {
    let db = open_memory_db();
    let client = setup_client();
    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let snapshots_repo = Arc::new(SnapshotRepo::new(db.clone()));
    let conf_repo = Arc::new(ConfirmationRepo::new(db));

    let clock_ms = Arc::new(AtomicI64::new(1_700_000_000_000));
    let clock_c = Arc::clone(&clock_ms);
    let confirmations = Arc::new(ConfirmationService::with_clock(
        conf_repo,
        Arc::new(move || {
            Utc.timestamp_millis_opt(clock_c.load(Ordering::SeqCst))
                .unwrap()
        }),
    ));
    let suppression = Arc::new(ActiveOperationGuard::new());
    let queue = Arc::new(ApiQueue::for_tests());

    let router = Arc::new(Router::new());
    confirmations.register(&router);
    let snap_svc = Arc::new(SnapshotService::new(
        snapshots_repo,
        queue,
        suppression,
        confirmations,
        guilds,
        None,
    ));
    snap_svc.register_commands(&router);

    let rec = snap_svc
        .create_snapshot(
            client.clone(),
            GUILD_ID,
            SnapshotPeriod::Manual,
            "pre-wipe",
            ADMIN_ID,
        )
        .await
        .unwrap();

    // Non-admin rejected from /snapshot restore
    router
        .handle_interaction(
            client.clone(),
            slash(
                NON_ADMIN_ID,
                Permissions::MANAGE_GUILD,
                "snapshot",
                vec![subcmd("restore", vec![opt_int("id", rec.id)])],
            ),
        )
        .await;
    assert!(client
        .responses()
        .last()
        .unwrap()
        .resp
        .data
        .as_ref()
        .unwrap()
        .content
        .contains("permission"));

    // Admin requests /snapshot restore -> receives Confirm / Cancel prompt
    router
        .handle_interaction(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "snapshot",
                vec![subcmd("restore", vec![opt_int("id", rec.id)])],
            ),
        )
        .await;
    let prompt_resp = client.responses().pop().unwrap().resp;
    let (confirm_id, cancel_id) = extract_confirm_cancel_ids(&prompt_resp);
    assert!(!confirm_id.is_empty() && !cancel_id.is_empty());

    // Wrong admin rejected
    router
        .handle_interaction(
            client.clone(),
            btn(ADMIN2_ID, Permissions::ADMINISTRATOR, &confirm_id),
        )
        .await;
    assert!(client
        .responses()
        .last()
        .unwrap()
        .resp
        .data
        .as_ref()
        .unwrap()
        .content
        .contains("expired, already used, or belongs to a different administrator"));

    // Non-admin rejected on button click
    router
        .handle_interaction(
            client.clone(),
            btn(NON_ADMIN_ID, Permissions::MANAGE_GUILD, &confirm_id),
        )
        .await;
    assert!(client
        .responses()
        .last()
        .unwrap()
        .resp
        .data
        .as_ref()
        .unwrap()
        .content
        .contains("permission"));

    // Valid admin confirms -> pre-wipe confirmation edit BEFORE wipe + restore completes
    router
        .handle_interaction(
            client.clone(),
            btn(ADMIN_ID, Permissions::ADMINISTRATOR, &confirm_id),
        )
        .await;
    assert!(!client.edits().is_empty());
    assert!(client.edits()[0].content.contains("Confirmation accepted"));

    // Replay of same token rejected
    router
        .handle_interaction(
            client.clone(),
            btn(ADMIN_ID, Permissions::ADMINISTRATOR, &confirm_id),
        )
        .await;
    assert!(client
        .responses()
        .last()
        .unwrap()
        .resp
        .data
        .as_ref()
        .unwrap()
        .content
        .contains("already used"));

    // TTL expiry rejection on new prompt
    router
        .handle_interaction(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "snapshot",
                vec![subcmd("restore", vec![opt_int("id", rec.id)])],
            ),
        )
        .await;
    let prompt2 = client.responses().pop().unwrap().resp;
    let (confirm_id_2, _) = extract_confirm_cancel_ids(&prompt2);
    clock_ms.fetch_add(CONFIRMATION_TTL_SECS * 1000, Ordering::SeqCst);
    router
        .handle_interaction(
            client.clone(),
            btn(ADMIN_ID, Permissions::ADMINISTRATOR, &confirm_id_2),
        )
        .await;
    assert!(client
        .responses()
        .last()
        .unwrap()
        .resp
        .data
        .as_ref()
        .unwrap()
        .content
        .contains("expired"));
}

#[tokio::test]
async fn snapshot_restore_429_retry_role_reorder_overwrite_remap_and_non_community_fallback() {
    let db = open_memory_db();
    let client = setup_client();
    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let logs = Arc::new(LogRepo::new(db.clone()));
    let security_repo = Arc::new(SecurityRepo::new(db.clone()));
    let snapshots_repo = Arc::new(SnapshotRepo::new(db.clone()));
    let conf_repo = Arc::new(ConfirmationRepo::new(db));

    let log_svc = Arc::new(LoggingService::new(logs, guilds.clone(), None));
    log_svc.set_security_repo(security_repo);

    let snap_svc = Arc::new(SnapshotService::new(
        snapshots_repo,
        Arc::new(ApiQueue::for_tests()),
        Arc::new(ActiveOperationGuard::new()),
        Arc::new(ConfirmationService::new(conf_repo)),
        guilds,
        Some(log_svc),
    ));

    let rec = snap_svc
        .create_snapshot(
            client.clone(),
            GUILD_ID,
            SnapshotPeriod::Manual,
            "full",
            ADMIN_ID,
        )
        .await
        .unwrap();

    // Inject 429 rate-limit responses AND non-Community channel kind failures
    {
        let mut st = client.state.lock().unwrap();
        st.role_create_errors
            .push_back(Err(DiscordError::RateLimited {
                retry_after_ms: 0,
                message: "429 role".to_string(),
            }));
        st.channel_create_errors
            .push_back(Err(DiscordError::RateLimited {
                retry_after_ms: 0,
                message: "429 chan".to_string(),
            }));
        st.fail_channel_create_kinds
            .insert(ChannelType::GuildNews as u8);
        st.fail_channel_create_kinds
            .insert(ChannelType::GuildStageVoice as u8);
    }

    let summary = snap_svc
        .restore_record(client.clone(), GUILD_ID, &rec, ADMIN_ID, "test restore")
        .await
        .unwrap();

    // Kept roles: @everyone, ROLE_MANAGED, ROLE_HIGH (3 preserved); recreated: ROLE_MEMBER, ROLE_MOD (2)
    assert_eq!(summary.roles_preserved, 3);
    assert_eq!(summary.roles_recreated, 2);
    assert!(!client.state.lock().unwrap().role_reorders.is_empty());

    // Non-Community fallback converted GuildNews -> GuildText and GuildStageVoice -> GuildVoice
    let news_restored = summary
        .created_channels
        .iter()
        .find(|c| c.name == "announcements")
        .unwrap();
    assert_eq!(news_restored.kind, ChannelType::GuildText);
    let stage_restored = summary
        .created_channels
        .iter()
        .find(|c| c.name == "townhall")
        .unwrap();
    assert_eq!(stage_restored.kind, ChannelType::GuildVoice);
    assert_eq!(summary.warnings.len(), 2);

    // Overwrites on recreated #general preserve @everyone, ROLE_MANAGED, ROLE_HIGH, member ADMIN_ID, AND remap ROLE_MEMBER -> new ID
    let new_member_id = summary.role_id_map.get(ROLE_MEMBER).unwrap();
    assert_ne!(new_member_id, ROLE_MEMBER);
    let gen_restored = summary
        .created_channels
        .iter()
        .find(|c| c.name == "general")
        .unwrap();
    assert!(gen_restored
        .permission_overwrites
        .iter()
        .any(|ow| ow.id == GUILD_ID && ow.kind == 0));
    assert!(gen_restored
        .permission_overwrites
        .iter()
        .any(|ow| ow.id == ROLE_MANAGED && ow.kind == 0));
    assert!(gen_restored
        .permission_overwrites
        .iter()
        .any(|ow| ow.id == ROLE_HIGH && ow.kind == 0));
    assert!(gen_restored
        .permission_overwrites
        .iter()
        .any(|ow| ow.id == ADMIN_ID && ow.kind == 1));
    assert!(gen_restored
        .permission_overwrites
        .iter()
        .any(|ow| ow.id == *new_member_id && ow.kind == 0));

    // Post-restore report targets #mod-log
    let dc: Arc<dyn DiscordClient> = client.clone();
    let report_ch = snap_svc.post_restore_report(&dc, GUILD_ID, &summary).await;
    let modlog_id = summary
        .created_channels
        .iter()
        .find(|c| c.name == "mod-log")
        .unwrap()
        .id
        .clone();
    assert_eq!(report_ch, Some(modlog_id.clone()));
    assert!(client
        .complex_messages()
        .iter()
        .any(|m| m.channel_id == modlog_id
            && m.data.embeds[0].title.contains("Snapshot Restore Complete")));
}

// ============================================================================
// 3. Server Templates (All 11 + Safety Snapshot Abort + Test Şablonu)
// ============================================================================

#[tokio::test]
async fn template_list_and_apply_all_11_templates_and_test_template_wiring() {
    let db = open_memory_db();
    let app: WiredApp = build_app(db.clone(), "Kekse");
    let client = setup_client();

    // /template list via Router returns all 13 templates
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "template",
                vec![subcmd("list", vec![])],
            ),
        )
        .await;
    let list_resp = client.responses().pop().unwrap().resp.data.unwrap();
    assert_eq!(list_resp.embeds[0].fields.len(), 13);

    // /template apply prompts confirmation
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "template",
                vec![subcmd("apply", vec![opt_str("name", "community")])],
            ),
        )
        .await;
    let prompt = client.responses().pop().unwrap().resp;
    let (confirm_id, cancel_id) = extract_confirm_cancel_ids(&prompt);
    assert!(!confirm_id.is_empty());
    // Cancel works cleanly without deleting anything
    app.router
        .handle_interaction(
            client.clone(),
            btn(ADMIN_ID, Permissions::ADMINISTRATOR, &cancel_id),
        )
        .await;
    assert!(client.deleted_channels().is_empty());

    // Build fast TemplateService (ApiQueue::for_tests()) sharing repos for testing all 11 templates + safety snapshot abort
    let fast_queue = Arc::new(ApiQueue::for_tests());
    let fast_snap = Arc::new(SnapshotService::new(
        app.snapshots_repo.clone(),
        fast_queue.clone(),
        app.suppression.clone(),
        app.confirmations.clone(),
        app.guilds.clone(),
        Some(app.log_svc.clone()),
    ));
    let fast_tpl = TemplateService::new(
        fast_snap,
        app.confirmations.clone(),
        fast_queue,
        app.suppression.clone(),
        app.guilds.clone(),
        app.logs.clone(),
        app.security_repo.clone(),
        app.tickets_repo.clone(),
        Some(app.log_svc.clone()),
    );

    // Pre-apply safety snapshot failure ABORTS without deleting any channels or roles
    let failing_client: Arc<dyn DiscordClient> = Arc::new(FailingRolesClient {
        inner: client.clone(),
    });
    let abort_res = fast_tpl
        .apply_template(failing_client, GUILD_ID, TemplateId::Community, ADMIN_ID)
        .await;
    assert!(abort_res.is_err());
    assert!(abort_res
        .unwrap_err()
        .contains("Pre-apply safety snapshot failed"));
    assert!(client.deleted_channels().is_empty());

    // Apply all 13 templates cleanly; each takes a pre-apply safety snapshot before wiping!
    let templates = all_templates();
    assert_eq!(templates.len(), 13);
    for tpl in &templates {
        let snaps_before = app.snapshots_repo.list(GUILD_ID).await.unwrap().len();
        let summary = fast_tpl
            .apply_template(client.clone(), GUILD_ID, tpl.id, ADMIN_ID)
            .await
            .unwrap_or_else(|e| panic!("template {} failed: {e}", tpl.key));

        let safety_snap = app
            .snapshots_repo
            .get(GUILD_ID, summary.safety_snapshot_id)
            .await
            .unwrap()
            .expect("safety snapshot persisted");
        assert!(safety_snap.label.contains(tpl.key));
        assert!(
            app.snapshots_repo.list(GUILD_ID).await.unwrap().len()
                >= snaps_before.min(GLOBAL_SNAPSHOT_LIMIT)
        );
        assert_eq!(summary.roles_created, tpl.roles.len());
        assert!(summary.channels_created >= tpl.channels.len());
    }

    // Verify Test Şablonu (last applied or apply explicitly) creates & wires all feature roles/channels with anti_raid_enabled == false
    let test_summary = fast_tpl
        .apply_template(client.clone(), GUILD_ID, TemplateId::TestTemplate, ADMIN_ID)
        .await
        .unwrap();
    let ch_names: Vec<&str> = test_summary
        .created_channels
        .iter()
        .map(|c| c.name.as_str())
        .collect();
    for expected in [
        "rules",
        "mod-log",
        "security-log",
        "welcome",
        "roles",
        "general",
        "honeypot",
        "quarantine-room",
        "jail-appeal",
        "tickets-panel",
        "tickets-logs",
        "file-filter-test",
        "link-filter-test",
        "feedback",
        "confessions",
        "bot-commands",
    ] {
        assert!(
            ch_names.iter().any(|n| n.contains(expected)),
            "test_template missing channel #{expected}"
        );
    }

    let role_names: Vec<&str> = test_summary
        .created_roles
        .iter()
        .map(|r| r.name.as_str())
        .collect();
    for expected in [
        "Admin",
        "Moderator",
        "Trusted (Bypass)",
        "Quarantined",
        "Jailed",
        "Member",
    ] {
        assert!(
            role_names.contains(&expected),
            "test_template missing role {expected}"
        );
    }

    let sec = app.security_repo.get_settings(GUILD_ID).await.unwrap();
    assert!(!sec.anti_raid_enabled, "anti_raid_enabled MUST stay false");
    assert!(!sec.honeypot_channel_id.is_empty());
    assert!(!sec.quarantine_role_id.is_empty());
    assert_eq!(sec.quarantine_channel_ids.len(), 1);
    assert!(!sec.jail_role_id.is_empty());
    assert_eq!(sec.jail_channel_ids.len(), 1);
    assert!(!sec.security_log_channel_id.is_empty());

    let trusted_id = test_summary
        .created_roles
        .iter()
        .find(|r| r.name == "Trusted (Bypass)")
        .unwrap()
        .id
        .clone();
    assert!(app
        .security_repo
        .is_bypassed(
            GUILD_ID,
            "",
            "any-user",
            &[trusted_id],
            BypassScope::All.as_str()
        )
        .await
        .unwrap());
}

// Unused helper check: keep ApiQueue 429 retry directly verified end-to-end as well
#[tokio::test]
async fn api_queue_sequential_order_and_429_backoff() {
    let queue = ApiQueue::for_tests();
    let hits = Arc::new(AtomicUsize::new(0));
    let res = queue
        .run(GUILD_ID, || {
            let h = Arc::clone(&hits);
            async move {
                let n = h.fetch_add(1, Ordering::SeqCst);
                if n < 2 {
                    Err(DiscordError::RateLimited {
                        retry_after_ms: 0,
                        message: "429".to_string(),
                    })
                } else {
                    Ok("ok")
                }
            }
        })
        .await;
    assert_eq!(res, Ok("ok"));
    assert_eq!(hits.load(Ordering::SeqCst), 3);
}

// ============================================================================
// 4. Custom Discord Template Links (apply_custom_template + /template custom)
// ============================================================================

#[derive(Default)]
struct RecordingTemplateAudit {
    entries: Mutex<Vec<ModAuditEntry>>,
}

#[async_trait]
impl ModAuditLogger for RecordingTemplateAudit {
    async fn log_moderation(&self, _client: Arc<dyn DiscordClient>, entry: ModAuditEntry) {
        self.entries.lock().unwrap().push(entry);
    }
    fn mark_mod_action(&self, _guild_id: &str, _user_id: &str, _action: &str) {}
    fn clear_mod_action(&self, _guild_id: &str, _user_id: &str, _action: &str) {}
}

fn sample_custom_template_json() -> &'static str {
    r#"{
        "code": "8Cs5nqcZ8ytv",
        "name": "Gaming Hub",
        "description": "Custom community template",
        "usage_count": 42,
        "serialized_source_guild": {
            "name": "Source Hub",
            "roles": [
                {
                    "id": 0,
                    "name": "@everyone",
                    "color": 0,
                    "hoist": false,
                    "mentionable": false,
                    "permissions": "1024",
                    "position": 0
                },
                {
                    "id": 1,
                    "name": "Admin",
                    "color": 15158332,
                    "hoist": true,
                    "mentionable": false,
                    "permissions": "8",
                    "position": 1
                },
                {
                    "id": 2,
                    "name": "ManagedBot",
                    "color": 0,
                    "hoist": false,
                    "mentionable": false,
                    "permissions": "0",
                    "position": 2,
                    "managed": true
                }
            ],
            "channels": [
                {
                    "id": 10,
                    "type": 4,
                    "name": "Lobby",
                    "position": 0,
                    "parent_id": null,
                    "permission_overwrites": [
                        { "id": 0, "type": 0, "allow": "1024", "deny": "0" }
                    ]
                },
                {
                    "id": 11,
                    "type": 0,
                    "name": "general",
                    "position": 1,
                    "parent_id": 10,
                    "topic": "Chat here",
                    "nsfw": false,
                    "rate_limit_per_user": 5,
                    "permission_overwrites": [
                        { "id": 0, "type": 0, "allow": "1024", "deny": "0" },
                        { "id": 1, "type": 0, "allow": "2048", "deny": "0" },
                        { "id": 999, "type": 1, "allow": "1024", "deny": "0" }
                    ]
                },
                {
                    "id": 12,
                    "type": 2,
                    "name": "Voice 1",
                    "position": 2,
                    "parent_id": 10,
                    "bitrate": 64000,
                    "user_limit": 10,
                    "permission_overwrites": [
                        { "id": 1, "type": 0, "allow": "1048576", "deny": "0" }
                    ]
                }
            ]
        }
    }"#
}

#[tokio::test]
async fn apply_custom_template_takes_safety_snapshot_and_recreates_roles_channels_with_remapped_overwrites(
) {
    let db = open_memory_db();
    let app: WiredApp = build_app(db.clone(), "Kekse");
    let client = setup_client();
    let audit = Arc::new(RecordingTemplateAudit::default());

    let fast_queue = Arc::new(ApiQueue::for_tests());
    let fast_snap = Arc::new(SnapshotService::new(
        app.snapshots_repo.clone(),
        fast_queue.clone(),
        app.suppression.clone(),
        app.confirmations.clone(),
        app.guilds.clone(),
        Some(audit.clone()),
    ));
    let fast_tpl = TemplateService::new(
        fast_snap,
        app.confirmations.clone(),
        fast_queue,
        app.suppression.clone(),
        app.guilds.clone(),
        app.logs.clone(),
        app.security_repo.clone(),
        app.tickets_repo.clone(),
        Some(audit.clone()),
    );

    let tpl = parse_discord_template_json(sample_custom_template_json()).unwrap();
    let summary = fast_tpl
        .apply_custom_template(client.clone(), GUILD_ID, &tpl, ADMIN_ID)
        .await
        .unwrap();

    assert_eq!(summary.template_key, "custom:8Cs5nqcZ8ytv");
    assert_eq!(summary.template_name, "Gaming Hub");

    // Pre-apply safety snapshot persisted with expected label
    let safety_snap = app
        .snapshots_repo
        .get(GUILD_ID, summary.safety_snapshot_id)
        .await
        .unwrap()
        .expect("safety snapshot persisted");
    assert_eq!(safety_snap.label, "pre-custom-template-8Cs5nqcZ8ytv");
    assert!(safety_snap.channel_count >= 5);

    // @everyone and managed role must NOT be recreated; only Admin is created
    assert_eq!(summary.roles_created, 1);
    assert_eq!(summary.created_roles[0].name, "Admin");
    let admin_role_id = summary.created_roles[0].id.clone();

    // Categories and channels created with mapped parent_id and remapped role overwrites
    assert_eq!(summary.channels_created, 3);
    let lobby = summary
        .created_channels
        .iter()
        .find(|c| c.name == "Lobby" && c.kind == ChannelType::GuildCategory)
        .expect("Lobby category created");
    assert!(lobby
        .permission_overwrites
        .iter()
        .any(|ow| ow.id == GUILD_ID && ow.kind == 0 && ow.allow == 1024));

    let general = summary
        .created_channels
        .iter()
        .find(|c| c.name == "general" && c.kind == ChannelType::GuildText)
        .expect("general text channel created");
    assert_eq!(general.parent_id.as_deref(), Some(lobby.id.as_str()));
    assert_eq!(general.topic, "Chat here");
    assert_eq!(general.rate_limit_per_user, 5);
    assert!(general
        .permission_overwrites
        .iter()
        .any(|ow| ow.id == GUILD_ID && ow.kind == 0 && ow.allow == 1024));
    assert!(general
        .permission_overwrites
        .iter()
        .any(|ow| ow.id == admin_role_id && ow.kind == 0 && ow.allow == 2048));
    assert!(!general
        .permission_overwrites
        .iter()
        .any(|ow| ow.id == "0" || ow.id == "1" || ow.id == "999"));

    let voice = summary
        .created_channels
        .iter()
        .find(|c| c.name == "Voice 1" && c.kind == ChannelType::GuildVoice)
        .expect("Voice 1 channel created");
    assert_eq!(voice.parent_id.as_deref(), Some(lobby.id.as_str()));
    assert_eq!(voice.bitrate, 64_000);
    assert_eq!(voice.user_limit, 10);
    assert!(voice
        .permission_overwrites
        .iter()
        .any(|ow| ow.id == admin_role_id && ow.kind == 0 && ow.allow == 1_048_576));

    // bot_template audit entry emitted
    let entries = audit.entries.lock().unwrap();
    assert!(entries
        .iter()
        .any(|e| e.event_type == "bot_template" && e.target_id == "custom:8Cs5nqcZ8ytv"));
}

#[tokio::test]
async fn apply_custom_template_aborts_when_permission_missing_or_lock_held() {
    let db = open_memory_db();
    let app: WiredApp = build_app(db.clone(), "Kekse");
    let client = setup_client();

    let fast_queue = Arc::new(ApiQueue::for_tests());
    let fast_snap = Arc::new(SnapshotService::new(
        app.snapshots_repo.clone(),
        fast_queue.clone(),
        app.suppression.clone(),
        app.confirmations.clone(),
        app.guilds.clone(),
        None,
    ));
    let fast_tpl = TemplateService::new(
        fast_snap,
        app.confirmations.clone(),
        fast_queue,
        app.suppression.clone(),
        app.guilds.clone(),
        app.logs.clone(),
        app.security_repo.clone(),
        app.tickets_repo.clone(),
        None,
    );
    let tpl = parse_discord_template_json(sample_custom_template_json()).unwrap();

    // 1. Missing MANAGE_CHANNELS / MANAGE_ROLES aborts without deleting anything
    {
        let mut st = client.state.lock().unwrap();
        st.member_permissions.insert(
            (GUILD_ID.to_string(), BOT_ID.to_string()),
            Ok(Permissions::SEND_MESSAGES),
        );
    }
    let perm_err = fast_tpl
        .apply_custom_template(client.clone(), GUILD_ID, &tpl, ADMIN_ID)
        .await
        .unwrap_err();
    assert!(perm_err.contains("permission") || perm_err.contains("Manage"));
    assert!(client.deleted_channels().is_empty());
    assert!(client.state.lock().unwrap().deleted_roles.is_empty());

    // Restore bot permissions
    {
        let mut st = client.state.lock().unwrap();
        st.member_permissions.insert(
            (GUILD_ID.to_string(), BOT_ID.to_string()),
            Ok(Permissions::ALL),
        );
    }

    // 2. Active restore lock held aborts without deleting anything
    let held_guard = app
        .suppression
        .try_acquire_restore(GUILD_ID)
        .expect("acquire restore guard");
    let lock_err = fast_tpl
        .apply_custom_template(client.clone(), GUILD_ID, &tpl, ADMIN_ID)
        .await
        .unwrap_err();
    assert!(lock_err.contains("already in progress"));
    assert!(client.deleted_channels().is_empty());
    assert!(client.state.lock().unwrap().deleted_roles.is_empty());
    drop(held_guard);

    // 3. Pre-apply safety snapshot failure aborts without deleting anything
    let failing_client: Arc<dyn DiscordClient> = Arc::new(FailingRolesClient {
        inner: client.clone(),
    });
    let snap_err = fast_tpl
        .apply_custom_template(failing_client, GUILD_ID, &tpl, ADMIN_ID)
        .await
        .unwrap_err();
    assert!(snap_err.contains("Pre-apply safety snapshot failed"));
    assert!(client.deleted_channels().is_empty());
    assert!(client.state.lock().unwrap().deleted_roles.is_empty());
}

#[tokio::test]
async fn apply_custom_template_slash_command_prompts_and_applies_on_confirm() {
    let db = open_memory_db();
    let client = setup_client();
    let tpl = parse_discord_template_json(sample_custom_template_json()).unwrap();
    {
        let mut st = client.state.lock().unwrap();
        st.discord_templates
            .insert("8Cs5nqcZ8ytv".to_string(), Ok(tpl));
    }

    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let logs = Arc::new(LogRepo::new(db.clone()));
    let security = Arc::new(SecurityRepo::new(db.clone()));
    let snapshots_repo = Arc::new(SnapshotRepo::new(db.clone()));
    let conf_repo = Arc::new(ConfirmationRepo::new(db.clone()));
    let tickets = Arc::new(kekse_bot::store::TicketRepo::new(db));

    let confirmations = Arc::new(ConfirmationService::new(conf_repo));
    let suppression = Arc::new(ActiveOperationGuard::new());
    let queue = Arc::new(ApiQueue::for_tests());
    let router = Arc::new(Router::new());
    confirmations.register(&router);

    let snap_svc = Arc::new(SnapshotService::new(
        snapshots_repo.clone(),
        queue.clone(),
        suppression.clone(),
        confirmations.clone(),
        guilds.clone(),
        None,
    ));
    let tpl_svc = Arc::new(TemplateService::new(
        snap_svc,
        confirmations,
        queue,
        suppression,
        guilds,
        logs,
        security,
        tickets,
        None,
    ));
    tpl_svc.register_commands(&router);

    // Invalid link rejected ephemerally before fetching
    router
        .handle_interaction(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "template",
                vec![subcmd(
                    "custom",
                    vec![opt_str("link", "https://evil.com/abc")],
                )],
            ),
        )
        .await;
    let err_resp = client.responses().pop().unwrap().resp.data.unwrap();
    assert!(err_resp.content.contains("Unsupported template URL"));

    // Valid link prompts confirmation with Confirm / Cancel buttons
    router
        .handle_interaction(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "template",
                vec![subcmd(
                    "custom",
                    vec![opt_str("link", "https://discord.new/8Cs5nqcZ8ytv")],
                )],
            ),
        )
        .await;
    let prompt = client.responses().pop().unwrap().resp;
    let (confirm_id, cancel_id) = extract_confirm_cancel_ids(&prompt);
    assert!(!confirm_id.is_empty() && !cancel_id.is_empty());

    // Confirm triggers fetch + apply_custom_template
    router
        .handle_interaction(
            client.clone(),
            btn(ADMIN_ID, Permissions::ADMINISTRATOR, &confirm_id),
        )
        .await;
    assert!(client
        .edits()
        .iter()
        .any(|e| e.content.contains("Confirmation accepted")));
    let snaps = snapshots_repo.list(GUILD_ID).await.unwrap();
    assert!(snaps
        .iter()
        .any(|s| s.label == "pre-custom-template-8Cs5nqcZ8ytv"));
    let channels = client
        .state
        .lock()
        .unwrap()
        .channels
        .get(GUILD_ID)
        .cloned()
        .unwrap();
    assert!(channels.iter().any(|c| c.name == "Lobby"));
    assert!(channels.iter().any(|c| c.name == "general"));
}

#[test]
fn template_apply_payload_deserializes_legacy_builtin_json() {
    let payload: TemplateApplyPayload =
        serde_json::from_str(r#"{"template_key":"community"}"#).unwrap();
    assert_eq!(payload.template_key, "community");
    assert_eq!(payload.custom_code, None);
}
