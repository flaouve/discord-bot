mod common;

use std::collections::HashSet;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{TimeZone, Utc};
use common::{open_memory_db, FakeClient};
use kekse_bot::bot::{
    ActiveOperationGuard, ApiQueue, ApplicationCommandData, ChannelInfo, ChannelType,
    CommandOption, CommandOptionValue, Component, ConfirmationService, DiscordClient, DiscordError,
    GuildRoleDetails, Interaction, InteractionData, InteractionResponse, InteractionResponseType,
    InteractionType, Member, MessageComponentData, Permissions, Router, User, CANCEL_PREFIX,
    CONFIRMATION_TTL_SECS, CONFIRM_PREFIX,
};
use kekse_bot::snapshot::{SnapshotService, TemplateId, TemplateService};
use kekse_bot::store::{
    compute_decayed_points, BypassScope, ConfirmationRepo, EscalationRepo, GuildRepo, LogRepo,
    NewSnapshot, NewTicketCategory, SecurityRepo, SnapshotPeriod, SnapshotQuota, SnapshotRepo,
    SqliteDb, StoreError, TicketRepo, GLOBAL_SNAPSHOT_LIMIT,
};
use kekse_bot::tickets::{MAX_MODAL_LABEL_LEN, MAX_MODAL_QUESTIONS, TICKET_UI_PREFIX};
use kekse_bot::{build_app, WiredApp};
use tokio::sync::Barrier;

const GUILD_A: &str = "100000000000000101";
const GUILD_B: &str = "100000000000000102";
const OWNER_ID: &str = "100000000000000103";
const BOT_ID: &str = "100000000000000104";
const ADMIN_ID: &str = "100000000000000105";
const ADMIN2_ID: &str = "100000000000000106";
const MOD_ID: &str = "100000000000000107";
const TARGET_USER_ID: &str = "100000000000000108";

const CH_CAT: &str = "200000000000000101";
const CH_GENERAL: &str = "200000000000000102";
const CH_MODLOG: &str = "200000000000000103";
const CH_TICKET_LOG: &str = "200000000000000104";

const ROLE_MEMBER: &str = "300000000000000101";

fn setup_client() -> Arc<FakeClient> {
    let client = Arc::new(FakeClient::new(BOT_ID));
    {
        let mut st = client.state.lock().unwrap();
        st.guild_names
            .insert(GUILD_A.to_string(), "Alpha Guild".to_string());
        st.guild_names
            .insert(GUILD_B.to_string(), "Beta Guild".to_string());
        st.guild_owners
            .insert(GUILD_A.to_string(), OWNER_ID.to_string());
        st.guild_owners
            .insert(GUILD_B.to_string(), OWNER_ID.to_string());
        st.channel_names
            .insert(CH_MODLOG.to_string(), "mod-log".to_string());
        st.channel_names
            .insert(CH_TICKET_LOG.to_string(), "ticket-log".to_string());

        for gid in [GUILD_A, GUILD_B] {
            st.member_positions
                .insert((gid.to_string(), BOT_ID.to_string()), Ok((50, true)));
            st.member_positions
                .insert((gid.to_string(), ADMIN_ID.to_string()), Ok((40, true)));
            st.member_positions
                .insert((gid.to_string(), ADMIN2_ID.to_string()), Ok((40, true)));
            st.member_positions
                .insert((gid.to_string(), MOD_ID.to_string()), Ok((25, false)));
            st.member_positions.insert(
                (gid.to_string(), TARGET_USER_ID.to_string()),
                Ok((5, false)),
            );

            st.member_permissions
                .insert((gid.to_string(), BOT_ID.to_string()), Ok(Permissions::ALL));
            st.member_permissions.insert(
                (gid.to_string(), ADMIN_ID.to_string()),
                Ok(Permissions::ADMINISTRATOR),
            );
            st.member_permissions.insert(
                (gid.to_string(), ADMIN2_ID.to_string()),
                Ok(Permissions::ADMINISTRATOR),
            );
            st.member_permissions.insert(
                (gid.to_string(), MOD_ID.to_string()),
                Ok(Permissions::MODERATE_MEMBERS | Permissions::MANAGE_GUILD),
            );
            st.member_permissions.insert(
                (gid.to_string(), TARGET_USER_ID.to_string()),
                Ok(Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES),
            );
        }

        st.guild_roles.insert(
            GUILD_A.to_string(),
            vec![
                GuildRoleDetails {
                    id: GUILD_A.to_string(),
                    name: "@everyone".to_string(),
                    position: 0,
                    permissions: Permissions::VIEW_CHANNEL,
                    ..Default::default()
                },
                GuildRoleDetails {
                    id: ROLE_MEMBER.to_string(),
                    name: "Member".to_string(),
                    position: 5,
                    permissions: Permissions::SEND_MESSAGES,
                    ..Default::default()
                },
            ],
        );
        st.channels.insert(
            GUILD_A.to_string(),
            vec![
                ChannelInfo {
                    id: CH_CAT.to_string(),
                    guild_id: GUILD_A.to_string(),
                    name: "General".to_string(),
                    kind: ChannelType::GuildCategory,
                    position: 0,
                    ..Default::default()
                },
                ChannelInfo {
                    id: CH_GENERAL.to_string(),
                    guild_id: GUILD_A.to_string(),
                    name: "general".to_string(),
                    kind: ChannelType::GuildText,
                    parent_id: Some(CH_CAT.to_string()),
                    position: 1,
                    ..Default::default()
                },
                ChannelInfo {
                    id: CH_MODLOG.to_string(),
                    guild_id: GUILD_A.to_string(),
                    name: "mod-log".to_string(),
                    kind: ChannelType::GuildText,
                    parent_id: Some(CH_CAT.to_string()),
                    position: 2,
                    ..Default::default()
                },
                ChannelInfo {
                    id: CH_TICKET_LOG.to_string(),
                    guild_id: GUILD_A.to_string(),
                    name: "ticket-log".to_string(),
                    kind: ChannelType::GuildText,
                    parent_id: Some(CH_CAT.to_string()),
                    position: 3,
                    ..Default::default()
                },
            ],
        );
    }
    client
}

fn slash_in(
    guild_id: &str,
    channel_id: &str,
    invoker_id: &str,
    perms: u64,
    cmd: &str,
    options: Vec<CommandOption>,
) -> Interaction {
    Interaction {
        id: format!("int-{cmd}-{invoker_id}"),
        token: "tok".to_string(),
        kind: InteractionType::ApplicationCommand,
        guild_id: guild_id.to_string(),
        channel_id: channel_id.to_string(),
        member: Some(Member {
            guild_id: guild_id.to_string(),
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

fn slash(invoker_id: &str, perms: u64, cmd: &str, options: Vec<CommandOption>) -> Interaction {
    slash_in(GUILD_A, CH_GENERAL, invoker_id, perms, cmd, options)
}

fn btn_in(guild_id: &str, invoker_id: &str, perms: u64, custom_id: &str) -> Interaction {
    Interaction {
        id: format!("btn-{custom_id}-{invoker_id}"),
        token: "tok".to_string(),
        kind: InteractionType::MessageComponent,
        guild_id: guild_id.to_string(),
        channel_id: CH_GENERAL.to_string(),
        member: Some(Member {
            guild_id: guild_id.to_string(),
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

fn opt_bool(name: &str, val: bool) -> CommandOption {
    CommandOption {
        name: name.to_string(),
        value: CommandOptionValue::Boolean(val),
    }
}

fn opt_user(name: &str, val: &str) -> CommandOption {
    CommandOption {
        name: name.to_string(),
        value: CommandOptionValue::User(val.to_string()),
    }
}

fn opt_channel(name: &str, val: &str) -> CommandOption {
    CommandOption {
        name: name.to_string(),
        value: CommandOptionValue::Channel(val.to_string()),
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

fn last_reply_text(client: &FakeClient) -> String {
    if let Some(last_edit) = client.edits().last() {
        return last_edit.content.clone();
    }
    if let Some(last_resp) = client.responses().last() {
        if let Some(data) = &last_resp.resp.data {
            if !data.content.is_empty() {
                return data.content.clone();
            }
            if let Some(emb) = data.embeds.first() {
                return format!("{} {}", emb.title, emb.description);
            }
        }
    }
    String::new()
}

// ============================================================================
// 1. Snapshot 40-cap stress & concurrency probes
// ============================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn snapshot_40_cap_concurrent_multi_task_and_multi_thread_stress() {
    // Part A: High-concurrency Tokio task storm across all 5 snapshot periods.
    let db = open_memory_db();
    let repo = Arc::new(SnapshotRepo::new(db));
    repo.set_quotas(SnapshotQuota {
        guild_id: GUILD_A.to_string(),
        hourly_quota: 10,
        daily_quota: 10,
        weekly_quota: 10,
        yearly_quota: 10,
    })
    .await
    .unwrap();

    let total_tasks = 80usize;
    let barrier = Arc::new(Barrier::new(total_tasks));
    let mut handles = Vec::with_capacity(total_tasks);

    for i in 0..total_tasks {
        let repo = Arc::clone(&repo);
        let barrier = Arc::clone(&barrier);
        let period = match i % 5 {
            0 => SnapshotPeriod::Hourly,
            1 => SnapshotPeriod::Daily,
            2 => SnapshotPeriod::Weekly,
            3 => SnapshotPeriod::Yearly,
            _ => SnapshotPeriod::Manual,
        };
        handles.push(tokio::spawn(async move {
            barrier.wait().await;
            repo.save_snapshot_with_retention(
                NewSnapshot {
                    guild_id: GUILD_A.to_string(),
                    period,
                    label: format!("storm-{i}"),
                    created_by: "stress".to_string(),
                    data_json: "{}".to_string(),
                    role_count: 2,
                    channel_count: 3,
                },
                1_000_000 + i as i64,
            )
            .await
            .unwrap();
            let count = repo.list(GUILD_A).await.unwrap().len();
            assert!(
                count <= GLOBAL_SNAPSHOT_LIMIT,
                "snapshot count ({count}) exceeded 40 mid-storm"
            );
        }));
    }

    for h in handles {
        h.await.unwrap();
    }

    let final_list = repo.list(GUILD_A).await.unwrap();
    assert_eq!(final_list.len(), GLOBAL_SNAPSHOT_LIMIT);

    for period in [
        SnapshotPeriod::Hourly,
        SnapshotPeriod::Daily,
        SnapshotPeriod::Weekly,
        SnapshotPeriod::Yearly,
    ] {
        let p_count = final_list.iter().filter(|s| s.period == period).count();
        assert!(
            p_count <= 10,
            "period {period:?} exceeded quota 10 (got {p_count})"
        );
    }

    // Part B: Multi-OS-thread contention on a file-backed WAL SQLite DB (shared SqliteDb handle).
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("snapshot_wal_stress.db");
    let dsn = db_path.to_str().unwrap().to_string();
    let shared_db = SqliteDb::open(&dsn).unwrap();
    shared_db.migrate().unwrap();

    let num_threads = 6usize;
    let saves_per_thread = 12usize;
    let thread_barrier = Arc::new(std::sync::Barrier::new(num_threads));
    let mut os_threads = Vec::with_capacity(num_threads);

    for tid in 0..num_threads {
        let db = shared_db.clone();
        let tb = Arc::clone(&thread_barrier);
        os_threads.push(std::thread::spawn(move || {
            let repo = SnapshotRepo::new(db);
            let rt = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            tb.wait();
            rt.block_on(async {
                for j in 0..saves_per_thread {
                    let ts = 2_000_000 + (tid * 100 + j) as i64;
                    repo.save_snapshot_with_retention(
                        NewSnapshot {
                            guild_id: GUILD_A.to_string(),
                            period: SnapshotPeriod::Manual,
                            label: format!("t{tid}-{j}"),
                            created_by: format!("worker-{tid}"),
                            data_json: "{}".to_string(),
                            role_count: 1,
                            channel_count: 1,
                        },
                        ts,
                    )
                    .await
                    .unwrap();
                    let len = repo.list(GUILD_A).await.unwrap().len();
                    assert!(
                        len <= GLOBAL_SNAPSHOT_LIMIT,
                        "WAL multi-thread exceeded 40: {len}"
                    );
                }
            });
        }));
    }

    for t in os_threads {
        t.join().unwrap();
    }

    let check_db = SqliteDb::open(&dsn).unwrap();
    let check_repo = SnapshotRepo::new(check_db);
    assert_eq!(
        check_repo.list(GUILD_A).await.unwrap().len(),
        GLOBAL_SNAPSHOT_LIMIT
    );
}

#[tokio::test]
async fn snapshot_multi_guild_isolation_at_40_cap() {
    let db = open_memory_db();
    let repo = Arc::new(SnapshotRepo::new(db));

    // Saturate Guild A to 45 saves -> capped at 40
    for i in 0..45_i64 {
        repo.save_snapshot_with_retention(
            NewSnapshot {
                guild_id: GUILD_A.to_string(),
                period: SnapshotPeriod::Manual,
                label: format!("a-{i}"),
                created_by: ADMIN_ID.to_string(),
                data_json: "{}".to_string(),
                role_count: 2,
                channel_count: 3,
            },
            10_000 + i,
        )
        .await
        .unwrap();
    }
    assert_eq!(repo.list(GUILD_A).await.unwrap().len(), 40);

    // Guild B must not be blocked or evicted by Guild A's 40 snapshots.
    for i in 0..40_i64 {
        repo.save_snapshot_with_retention(
            NewSnapshot {
                guild_id: GUILD_B.to_string(),
                period: SnapshotPeriod::Manual,
                label: format!("b-{i}"),
                created_by: ADMIN_ID.to_string(),
                data_json: "{}".to_string(),
                role_count: 4,
                channel_count: 5,
            },
            20_000 + i,
        )
        .await
        .unwrap();
    }
    let list_a = repo.list(GUILD_A).await.unwrap();
    let list_b = repo.list(GUILD_B).await.unwrap();
    assert_eq!(list_a.len(), 40);
    assert_eq!(list_b.len(), 40);
    assert!(list_a.iter().all(|s| s.guild_id == GUILD_A));
    assert!(list_b.iter().all(|s| s.guild_id == GUILD_B));
    assert_eq!(list_a[0].label, "a-44");
    assert_eq!(list_a[39].label, "a-5");
    assert_eq!(list_b[0].label, "b-39");
    assert_eq!(list_b[39].label, "b-0");

    // Additional saves in Guild A still keep Guild B untouched at 40.
    for i in 45..50_i64 {
        repo.save_snapshot_with_retention(
            NewSnapshot {
                guild_id: GUILD_A.to_string(),
                period: SnapshotPeriod::Manual,
                label: format!("a-{i}"),
                created_by: ADMIN_ID.to_string(),
                data_json: "{}".to_string(),
                role_count: 2,
                channel_count: 3,
            },
            30_000 + i,
        )
        .await
        .unwrap();
    }
    assert_eq!(repo.list(GUILD_A).await.unwrap().len(), 40);
    assert_eq!(repo.list(GUILD_B).await.unwrap().len(), 40);
    assert_eq!(repo.list(GUILD_B).await.unwrap()[0].label, "b-39");
}

#[tokio::test]
async fn snapshot_quota_boundaries_and_overflow_rejection() {
    let db = open_memory_db();
    let repo = SnapshotRepo::new(db.clone());

    // Exact 40 boundary (10+10+10+10 == 40) accepted
    repo.set_quotas(SnapshotQuota {
        guild_id: GUILD_A.to_string(),
        hourly_quota: 10,
        daily_quota: 10,
        weekly_quota: 10,
        yearly_quota: 10,
    })
    .await
    .unwrap();
    let saved = repo.get_quotas(GUILD_A).await.unwrap();
    assert_eq!(
        (
            saved.hourly_quota,
            saved.daily_quota,
            saved.weekly_quota,
            saved.yearly_quota
        ),
        (10, 10, 10, 10)
    );

    // 10+10+10+11 == 41 rejected
    let err_41 = repo
        .set_quotas(SnapshotQuota {
            guild_id: GUILD_A.to_string(),
            hourly_quota: 10,
            daily_quota: 10,
            weekly_quota: 10,
            yearly_quota: 11,
        })
        .await
        .unwrap_err();
    assert!(matches!(err_41, StoreError::Validation(_)));

    // Negative quota rejected for every field
    for neg_quota in [
        SnapshotQuota {
            guild_id: GUILD_A.to_string(),
            hourly_quota: -1,
            daily_quota: 1,
            weekly_quota: 1,
            yearly_quota: 1,
        },
        SnapshotQuota {
            guild_id: GUILD_A.to_string(),
            hourly_quota: 1,
            daily_quota: -1,
            weekly_quota: 1,
            yearly_quota: 1,
        },
        SnapshotQuota {
            guild_id: GUILD_A.to_string(),
            hourly_quota: 1,
            daily_quota: 1,
            weekly_quota: -5,
            yearly_quota: 1,
        },
        SnapshotQuota {
            guild_id: GUILD_A.to_string(),
            hourly_quota: 1,
            daily_quota: 1,
            weekly_quota: 1,
            yearly_quota: -100,
        },
    ] {
        let err = repo.set_quotas(neg_quota).await.unwrap_err();
        assert!(matches!(err, StoreError::Validation(_)));
    }

    // Overflow probe: i64::MAX + 1 must not wrap to negative!
    let overflow_err = repo
        .set_quotas(SnapshotQuota {
            guild_id: GUILD_A.to_string(),
            hourly_quota: i64::MAX,
            daily_quota: 1,
            weekly_quota: 0,
            yearly_quota: 0,
        })
        .await
        .unwrap_err();
    assert!(matches!(overflow_err, StoreError::Validation(_)));

    // Zero-quota period rejects periodic snapshot save
    repo.set_quotas(SnapshotQuota {
        guild_id: GUILD_A.to_string(),
        hourly_quota: 0,
        daily_quota: 1,
        weekly_quota: 1,
        yearly_quota: 1,
    })
    .await
    .unwrap();
    let zero_err = repo
        .save_snapshot_with_retention(
            NewSnapshot {
                guild_id: GUILD_A.to_string(),
                period: SnapshotPeriod::Hourly,
                label: "h-zero".to_string(),
                created_by: "system".to_string(),
                data_json: "{}".to_string(),
                role_count: 0,
                channel_count: 0,
            },
            1000,
        )
        .await
        .unwrap_err();
    assert!(matches!(zero_err, StoreError::Validation(_)));

    // Slash command `/snapshot quotas` boundary check (10+10+10+10 vs 10+10+10+11 & negative)
    let app: WiredApp = build_app(open_memory_db(), "Kekse");
    let client = setup_client();
    let c_dyn: Arc<dyn DiscordClient> = client.clone();

    app.router
        .handle_interaction(
            c_dyn.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "snapshot",
                vec![subcmd(
                    "quotas",
                    vec![
                        opt_int("hourly", 10),
                        opt_int("daily", 10),
                        opt_int("weekly", 10),
                        opt_int("yearly", 10),
                    ],
                )],
            ),
        )
        .await;
    assert!(last_reply_text(&client).contains("40/40"));

    app.router
        .handle_interaction(
            c_dyn.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "snapshot",
                vec![subcmd("quotas", vec![opt_int("yearly", 11)])],
            ),
        )
        .await;
    assert!(last_reply_text(&client).contains("Invalid snapshot quotas"));
    assert_eq!(
        app.snapshots_repo
            .get_quotas(GUILD_A)
            .await
            .unwrap()
            .yearly_quota,
        10
    );

    app.router
        .handle_interaction(
            c_dyn,
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "snapshot",
                vec![subcmd("quotas", vec![opt_int("hourly", -1)])],
            ),
        )
        .await;
    assert!(last_reply_text(&client).contains("Invalid snapshot quotas"));
    assert_eq!(
        app.snapshots_repo
            .get_quotas(GUILD_A)
            .await
            .unwrap()
            .hourly_quota,
        10
    );
}

// ============================================================================
// 2. Confirmation concurrency & security probes
// ============================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn confirmation_concurrent_double_click_only_one_succeeds() {
    let db = open_memory_db();
    let conf_repo = Arc::new(ConfirmationRepo::new(db));
    let clock_ms = Arc::new(AtomicI64::new(5_000_000));
    let clock_clone = Arc::clone(&clock_ms);

    let svc = Arc::new(ConfirmationService::with_clock(
        conf_repo,
        Arc::new(move || {
            Utc.timestamp_millis_opt(clock_clone.load(Ordering::SeqCst))
                .unwrap()
        }),
    ));
    let router = Arc::new(Router::new());
    svc.register(&router);

    let executions = Arc::new(AtomicUsize::new(0));
    let exec_clone = Arc::clone(&executions);
    svc.register_action("destructive_op", move |client, interaction, _conf| {
        let exec_clone = Arc::clone(&exec_clone);
        Box::pin(async move {
            exec_clone.fetch_add(1, Ordering::SeqCst);
            // Yield so if two callers somehow got in, overlap would be obvious
            tokio::time::sleep(Duration::from_millis(10)).await;
            let _ = client
                .interaction_respond(
                    &interaction,
                    InteractionResponse {
                        kind: InteractionResponseType::UpdateMessage,
                        data: Some(kekse_bot::bot::InteractionResponseData {
                            content: "Executed once".to_string(),
                            ..Default::default()
                        }),
                    },
                )
                .await;
        })
    });

    let client = setup_client();
    let c_dyn: Arc<dyn DiscordClient> = client.clone();

    let (token, _) = svc
        .create_prompt(GUILD_A, ADMIN_ID, "destructive_op", "{}", "Confirm", "Test")
        .await
        .unwrap();
    let custom_id = format!("{CONFIRM_PREFIX}{token}");

    let barrier = Arc::new(Barrier::new(2));
    let mut tasks = Vec::new();
    for _ in 0..2 {
        let r = Arc::clone(&router);
        let c = Arc::clone(&c_dyn);
        let b = Arc::clone(&barrier);
        let cid = custom_id.clone();
        tasks.push(tokio::spawn(async move {
            b.wait().await;
            r.handle_interaction(
                c,
                btn_in(GUILD_A, ADMIN_ID, Permissions::ADMINISTRATOR, &cid),
            )
            .await;
        }));
    }
    for t in tasks {
        t.await.unwrap();
    }

    assert_eq!(
        executions.load(Ordering::SeqCst),
        1,
        "concurrent double-click MUST execute action handler at most once"
    );

    let responses = client.responses();
    assert_eq!(responses.len(), 2);
    let succeeded = responses
        .iter()
        .filter(|r| {
            r.resp
                .data
                .as_ref()
                .is_some_and(|d| d.content == "Executed once")
        })
        .count();
    let rejected = responses
        .iter()
        .filter(|r| {
            r.resp.data.as_ref().is_some_and(|d| {
                d.content.contains("already used") || d.content.contains("expired")
            })
        })
        .count();
    assert_eq!(succeeded, 1);
    assert_eq!(rejected, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn confirmation_concurrent_double_click_on_snapshot_restore_runs_once() {
    let app = build_app(open_memory_db(), "Kekse");
    let client = setup_client();
    let c_dyn: Arc<dyn DiscordClient> = client.clone();

    let snap = app
        .snapshot_svc
        .create_snapshot(
            c_dyn.clone(),
            GUILD_A,
            SnapshotPeriod::Manual,
            "pre",
            ADMIN_ID,
        )
        .await
        .unwrap();

    app.router
        .handle_interaction(
            c_dyn.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "snapshot",
                vec![subcmd("restore", vec![opt_int("id", snap.id)])],
            ),
        )
        .await;

    let (confirm_id, _) = extract_confirm_cancel_ids(&client.responses().last().unwrap().resp);
    assert!(confirm_id.starts_with(CONFIRM_PREFIX));

    let barrier = Arc::new(Barrier::new(2));
    let mut tasks = Vec::new();
    for _ in 0..2 {
        let r = Arc::clone(&app.router);
        let c = Arc::clone(&c_dyn);
        let b = Arc::clone(&barrier);
        let cid = confirm_id.clone();
        tasks.push(tokio::spawn(async move {
            b.wait().await;
            r.handle_interaction(
                c,
                btn_in(GUILD_A, ADMIN_ID, Permissions::ADMINISTRATOR, &cid),
            )
            .await;
        }));
    }
    for t in tasks {
        t.await.unwrap();
    }

    // One click triggers DeferredUpdateMessage + restore; the second is rejected ephemerally.
    let responses = client.responses();
    let deferred_updates = responses
        .iter()
        .filter(|r| r.resp.kind == InteractionResponseType::DeferredUpdateMessage)
        .count();
    let rejections = responses
        .iter()
        .filter(|r| {
            r.resp
                .data
                .as_ref()
                .is_some_and(|d| d.content.contains("already used"))
        })
        .count();
    assert_eq!(deferred_updates, 1);
    assert_eq!(rejections, 1);
}

#[tokio::test]
async fn confirmation_expired_and_downgraded_admin_and_cross_guild_rejected() {
    let db = open_memory_db();
    let conf_repo = Arc::new(ConfirmationRepo::new(db));
    let clock_ms = Arc::new(AtomicI64::new(10_000_000));
    let clock_clone = Arc::clone(&clock_ms);

    let svc = Arc::new(ConfirmationService::with_clock(
        conf_repo,
        Arc::new(move || {
            Utc.timestamp_millis_opt(clock_clone.load(Ordering::SeqCst))
                .unwrap()
        }),
    ));
    let router = Arc::new(Router::new());
    svc.register(&router);

    let executions = Arc::new(AtomicUsize::new(0));
    let exec_clone = Arc::clone(&executions);
    svc.register_action("sensitive", move |_c, _i, _conf| {
        let exec_clone = Arc::clone(&exec_clone);
        Box::pin(async move {
            exec_clone.fetch_add(1, Ordering::SeqCst);
        })
    });

    let client = setup_client();
    let c_dyn: Arc<dyn DiscordClient> = client.clone();

    // 1. Expired token rejected even with valid admin AND even with guild owner
    let (tok_admin, _) = svc
        .create_prompt(GUILD_A, ADMIN_ID, "sensitive", "{}", "Confirm", "Admin")
        .await
        .unwrap();
    let (tok_owner, _) = svc
        .create_prompt(GUILD_A, OWNER_ID, "sensitive", "{}", "Confirm", "Owner")
        .await
        .unwrap();

    // Exact boundary: created_at + TTL * 1000 == expires_at_ms -> must fail (requires >)
    clock_ms.fetch_add(CONFIRMATION_TTL_SECS * 1000, Ordering::SeqCst);

    router
        .handle_interaction(
            c_dyn.clone(),
            btn_in(
                GUILD_A,
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                &format!("{CONFIRM_PREFIX}{tok_admin}"),
            ),
        )
        .await;
    assert!(last_reply_text(&client).contains("expired"));

    clock_ms.fetch_add(5_000, Ordering::SeqCst);
    router
        .handle_interaction(
            c_dyn.clone(),
            btn_in(
                GUILD_A,
                OWNER_ID,
                Permissions::ADMINISTRATOR,
                &format!("{CONFIRM_PREFIX}{tok_owner}"),
            ),
        )
        .await;
    assert!(last_reply_text(&client).contains("expired"));
    assert_eq!(executions.load(Ordering::SeqCst), 0);

    // 2. Downgraded user (admin removed after prompt creation) rejected on confirm click
    let (tok_downgrade, _) = svc
        .create_prompt(GUILD_A, ADMIN_ID, "sensitive", "{}", "Confirm", "Downgrade")
        .await
        .unwrap();

    // Remove ADMIN_ID's Administrator permission in the live guild state
    {
        let mut st = client.state.lock().unwrap();
        st.member_permissions.insert(
            (GUILD_A.to_string(), ADMIN_ID.to_string()),
            Ok(Permissions::MANAGE_GUILD),
        );
    }

    router
        .handle_interaction(
            c_dyn.clone(),
            btn_in(
                GUILD_A,
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                &format!("{CONFIRM_PREFIX}{tok_downgrade}"),
            ),
        )
        .await;
    assert!(
        last_reply_text(&client).contains("Administrator or server owner permission is required")
    );
    assert_eq!(executions.load(Ordering::SeqCst), 0);

    // Restore ADMIN_ID's admin permission and verify cross-guild injection fails
    {
        let mut st = client.state.lock().unwrap();
        st.member_permissions.insert(
            (GUILD_A.to_string(), ADMIN_ID.to_string()),
            Ok(Permissions::ADMINISTRATOR),
        );
    }
    router
        .handle_interaction(
            c_dyn.clone(),
            btn_in(
                GUILD_B,
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                &format!("{CONFIRM_PREFIX}{tok_downgrade}"),
            ),
        )
        .await;
    assert!(last_reply_text(&client)
        .contains("expired, already used, or belongs to a different administrator"));
    assert_eq!(executions.load(Ordering::SeqCst), 0);

    // 3. Cancel consumes token so subsequent confirm fails cleanly
    router
        .handle_interaction(
            c_dyn.clone(),
            btn_in(
                GUILD_A,
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                &format!("{CANCEL_PREFIX}{tok_downgrade}"),
            ),
        )
        .await;
    assert!(last_reply_text(&client).contains("Action cancelled"));

    router
        .handle_interaction(
            c_dyn,
            btn_in(
                GUILD_A,
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                &format!("{CONFIRM_PREFIX}{tok_downgrade}"),
            ),
        )
        .await;
    assert!(last_reply_text(&client).contains("already used"));
    assert_eq!(executions.load(Ordering::SeqCst), 0);
}

// ============================================================================
// 3. ApiQueue 429 & serialization probes
// ============================================================================

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn api_queue_same_guild_batch_serializes_without_interleaving_and_guilds_run_in_parallel() {
    let queue = Arc::new(ApiQueue::for_tests());
    let active_in_guild = Arc::new(AtomicUsize::new(0));
    let max_active = Arc::new(AtomicUsize::new(0));
    let trace = Arc::new(Mutex::new(Vec::<String>::new()));

    let jobs = 10usize;
    let start_barrier = Arc::new(Barrier::new(jobs));
    let mut handles = Vec::with_capacity(jobs);

    for job_id in 0..jobs {
        let q = Arc::clone(&queue);
        let active = Arc::clone(&active_in_guild);
        let max_a = Arc::clone(&max_active);
        let tr = Arc::clone(&trace);
        let sb = Arc::clone(&start_barrier);

        handles.push(tokio::spawn(async move {
            sb.wait().await;
            q.run(GUILD_A, || {
                let active = Arc::clone(&active);
                let max_a = Arc::clone(&max_a);
                let tr = Arc::clone(&tr);
                async move {
                    let cur = active.fetch_add(1, Ordering::SeqCst) + 1;
                    max_a.fetch_max(cur, Ordering::SeqCst);
                    tr.lock().unwrap().push(format!("enter:{job_id}"));
                    // Yield multiple times across await points to expose any interleaving bug
                    for _ in 0..3 {
                        tokio::task::yield_now().await;
                    }
                    tr.lock().unwrap().push(format!("exit:{job_id}"));
                    active.fetch_sub(1, Ordering::SeqCst);
                    Ok::<(), DiscordError>(())
                }
            })
            .await
            .unwrap();
        }));
    }

    for h in handles {
        h.await.unwrap();
    }

    assert_eq!(max_active.load(Ordering::SeqCst), 1);
    {
        let log = trace.lock().unwrap();
        assert_eq!(log.len(), jobs * 2);
        let (pairs, rem) = log.as_chunks::<2>();
        assert!(rem.is_empty());
        for pair in pairs {
            let enter_id = pair[0].strip_prefix("enter:").expect("enter event");
            let exit_id = pair[1].strip_prefix("exit:").expect("exit event");
            assert_eq!(
                enter_id, exit_id,
                "guild batch jobs interleaved: {:?}",
                *log
            );
        }
    }

    // Prove different guilds do NOT serialize against each other (barrier inside queue.run)
    let cross_barrier = Arc::new(Barrier::new(2));
    let q1 = Arc::clone(&queue);
    let q2 = Arc::clone(&queue);
    let b1 = Arc::clone(&cross_barrier);
    let b2 = Arc::clone(&cross_barrier);

    let parallel_res = tokio::time::timeout(Duration::from_secs(2), async {
        let t1 = tokio::spawn(async move {
            q1.run(GUILD_A, || {
                let b1 = Arc::clone(&b1);
                async move {
                    b1.wait().await;
                    Ok::<(), DiscordError>(())
                }
            })
            .await
        });
        let t2 = tokio::spawn(async move {
            q2.run(GUILD_B, || {
                let b2 = Arc::clone(&b2);
                async move {
                    b2.wait().await;
                    Ok::<(), DiscordError>(())
                }
            })
            .await
        });
        let (r1, r2) = tokio::join!(t1, t2);
        r1.unwrap().unwrap();
        r2.unwrap().unwrap();
    })
    .await;
    assert!(
        parallel_res.is_ok(),
        "distinct guilds deadlocked instead of running concurrently"
    );
}

#[tokio::test]
async fn api_queue_rate_limited_429_retries_to_max_and_fails_cleanly_when_exhausted() {
    // Default max_retries = 4 -> 4 failures + 1 success (5th attempt) MUST succeed
    let queue = ApiQueue::with_config(Duration::ZERO, 4);
    let attempts = Arc::new(AtomicUsize::new(0));
    let res = queue
        .run(GUILD_A, || {
            let attempts = Arc::clone(&attempts);
            async move {
                let cur = attempts.fetch_add(1, Ordering::SeqCst);
                if cur < 4 {
                    Err(DiscordError::RateLimited {
                        retry_after_ms: 1,
                        message: format!("429 #{cur}"),
                    })
                } else {
                    Ok("recovered-on-final-attempt")
                }
            }
        })
        .await;
    assert_eq!(res, Ok("recovered-on-final-attempt"));
    assert_eq!(attempts.load(Ordering::SeqCst), 5);

    // 5 consecutive 429s -> exceeds max_retries=4 -> fails cleanly on 5th attempt
    let fail_attempts = Arc::new(AtomicUsize::new(0));
    let err = queue
        .run(GUILD_A, || {
            let fail_attempts = Arc::clone(&fail_attempts);
            async move {
                let cur = fail_attempts.fetch_add(1, Ordering::SeqCst);
                Err::<(), DiscordError>(DiscordError::RateLimited {
                    retry_after_ms: 0,
                    message: format!("exhausted-{cur}"),
                })
            }
        })
        .await
        .unwrap_err();
    assert_eq!(fail_attempts.load(Ordering::SeqCst), 5);
    assert!(matches!(err, DiscordError::RateLimited { .. }));

    // max_retries = 0 -> fails on first 429 without retrying
    let zero_retry_q = ApiQueue::with_config(Duration::ZERO, 0);
    let zero_attempts = Arc::new(AtomicUsize::new(0));
    let zero_err = zero_retry_q
        .run(GUILD_A, || {
            let zero_attempts = Arc::clone(&zero_attempts);
            async move {
                zero_attempts.fetch_add(1, Ordering::SeqCst);
                Err::<(), DiscordError>(DiscordError::RateLimited {
                    retry_after_ms: 10,
                    message: "no-retry".to_string(),
                })
            }
        })
        .await
        .unwrap_err();
    assert_eq!(zero_attempts.load(Ordering::SeqCst), 1);
    assert!(matches!(zero_err, DiscordError::RateLimited { .. }));

    // Non-429 API error -> must NOT retry
    let api_attempts = Arc::new(AtomicUsize::new(0));
    let api_err = queue
        .run(GUILD_A, || {
            let api_attempts = Arc::clone(&api_attempts);
            async move {
                api_attempts.fetch_add(1, Ordering::SeqCst);
                Err::<(), DiscordError>(DiscordError::Api("Missing Permissions".to_string()))
            }
        })
        .await
        .unwrap_err();
    assert_eq!(api_attempts.load(Ordering::SeqCst), 1);
    assert!(matches!(api_err, DiscordError::Api(_)));
}

// ============================================================================
// 4. Escalation & Ticket boundary & Test Template idempotency probes
// ============================================================================

#[tokio::test]
async fn escalation_multi_day_decay_floors_at_zero_and_never_goes_negative() {
    let day_ms: i64 = 86_400_000;

    // Pure formula boundaries
    assert_eq!(compute_decayed_points(15, 1_000, 5, 1_000), 15);
    assert_eq!(compute_decayed_points(15, 1_000, 5, 1_000 + day_ms - 1), 15);
    assert_eq!(compute_decayed_points(15, 1_000, 5, 1_000 + day_ms), 10);
    assert_eq!(compute_decayed_points(15, 1_000, 5, 1_000 + 3 * day_ms), 0);
    // Multi-day overshoot must stay 0 (never negative)
    assert_eq!(compute_decayed_points(15, 1_000, 5, 1_000 + 30 * day_ms), 0);
    // Extreme decay_per_day must not overflow/underflow
    assert_eq!(
        compute_decayed_points(15, 1_000, i64::MAX, 1_000 + 10_000 * day_ms),
        0
    );
    // Clock skew backwards must not increase points
    assert_eq!(compute_decayed_points(15, 1_000_000, 5, 500_000), 15);

    // Repo + atomic add after full decay
    let db = open_memory_db();
    let repo = EscalationRepo::new(db);
    let t0 = 10_000_000_i64;

    let (prev, next) = repo
        .add_user_points_atomic(GUILD_A, TARGET_USER_ID, 12, 4, t0)
        .await
        .unwrap();
    assert_eq!((prev, next), (0, 12));

    // 10 days later: 12 - 10*4 = -28 -> floored to 0
    let after_10d = repo
        .get_user_points_decayed(GUILD_A, TARGET_USER_ID, 4, t0 + 10 * day_ms)
        .await
        .unwrap();
    assert_eq!(after_10d, 0);

    // Adding +5 points at day 10 starts from 0 -> 5 (not -23!)
    let (prev2, next2) = repo
        .add_user_points_atomic(GUILD_A, TARGET_USER_ID, 5, 4, t0 + 10 * day_ms)
        .await
        .unwrap();
    assert_eq!((prev2, next2), (0, 5));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn escalation_simultaneous_infract_calls_preserve_exact_points_and_tiers() {
    let app = build_app(open_memory_db(), "Kekse");
    let client = setup_client();
    let c_dyn: Arc<dyn DiscordClient> = client.clone();

    app.rules.set(GUILD_A, 1, "No spam or abuse").await.unwrap();

    // Configure escalation: enabled, Rule #1 = 5 pts, tiers at 15 (warn), 30 (timeout), 50 (rule_ban)
    for opt in [
        subcmd(
            "config",
            vec![opt_bool("enabled", true), opt_int("decay_per_day", 0)],
        ),
        subcmd(
            "set-rule",
            vec![opt_int("rule_number", 1), opt_int("points", 5)],
        ),
        subcmd(
            "add-tier",
            vec![opt_int("threshold_points", 15), opt_str("action", "warn")],
        ),
        subcmd(
            "add-tier",
            vec![
                opt_int("threshold_points", 30),
                opt_str("action", "timeout"),
                opt_str("duration", "10m"),
            ],
        ),
        subcmd(
            "add-tier",
            vec![
                opt_int("threshold_points", 50),
                opt_str("action", "rule_ban"),
                opt_int("rule_number", 1),
            ],
        ),
    ] {
        app.router
            .handle_interaction(
                c_dyn.clone(),
                slash(
                    ADMIN_ID,
                    Permissions::ADMINISTRATOR,
                    "escalation",
                    vec![opt],
                ),
            )
            .await;
    }

    let n = 10usize;
    let barrier = Arc::new(Barrier::new(n));
    let mut handles = Vec::with_capacity(n);

    for i in 0..n {
        let router = Arc::clone(&app.router);
        let c = Arc::clone(&c_dyn);
        let b = Arc::clone(&barrier);
        handles.push(tokio::spawn(async move {
            b.wait().await;
            router
                .handle_interaction(
                    c,
                    slash(
                        MOD_ID,
                        Permissions::MODERATE_MEMBERS,
                        "infract",
                        vec![
                            opt_user("user", TARGET_USER_ID),
                            opt_int("rule_number", 1),
                            opt_str("reason", &format!("burst-{i}")),
                        ],
                    ),
                )
                .await;
        }));
    }

    for h in handles {
        h.await.unwrap();
    }

    let total_pts = app
        .escalation_repo
        .get_user_points_decayed(GUILD_A, TARGET_USER_ID, 0, Utc::now().timestamp_millis())
        .await
        .unwrap();
    assert_eq!(total_pts, 50, "concurrent /infract lost point updates");

    // Verify all 3 tier actions actually fired across the 0 -> 50 progression
    assert_eq!(
        app.warnings
            .list_recent(GUILD_A, TARGET_USER_ID, 10)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(client.timeouts().len(), 1);
    assert_eq!(client.bans().len(), 1);
    assert_eq!(client.bans()[0].user_id, TARGET_USER_ID);
}

#[tokio::test]
async fn ticket_modal_truncates_over_5_long_utf8_questions_safely() {
    let app = build_app(open_memory_db(), "Kekse");
    let client = setup_client();
    let c_dyn: Arc<dyn DiscordClient> = client.clone();

    // 8 pipe-separated questions (plus blank entries), each > 45 UTF-8 chars with multi-byte Turkish & emojis
    let long_questions = [
        "1. Çok uzun Türkçe soru açıklaması ğüşiöçİĞÜŞİÖÇ 🚀🔥✅ ekstra metin devam ediyor",
        "   ",
        "2. İkinci uzun soru: sunucu güvenliği ve doğrulama adımları hakkında detaylı bilgi",
        "3. Third very long question exceeding forty five characters easily with details!",
        "4. Dördüncü soru öçşığüÖÇŞİĞÜ — lütfen tüm kanıt bağlantılarını buraya ekleyin lütfen",
        "5. Beşinci soru — elli karakterden uzun olan bu soru kırpılmalıdır mutlaka",
        "6. Altıncı soru kesinlikle 5 satır limitinden dolayı modalda görünmemeli",
        "7. Yedinci soru da kesilmeli",
    ]
    .join(" | ");

    let long_cat_name = "Çok Uzun Destek Kategorisi İsmi ğüşiöçİĞÜŞİÖÇ — 45 Karakter Sınırı Testi";

    app.router
        .handle_interaction(
            c_dyn.clone(),
            slash(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                "ticket",
                vec![subcmd(
                    "category-add",
                    vec![
                        opt_str("slug", "long-utf8"),
                        opt_str("name", long_cat_name),
                        opt_str("questions", &long_questions),
                        opt_channel("log_channel", CH_TICKET_LOG),
                    ],
                )],
            ),
        )
        .await;

    let cat = app
        .tickets_repo
        .get_category_by_slug(GUILD_A, "long-utf8")
        .await
        .unwrap()
        .expect("saved category");
    assert_eq!(cat.questions.len(), MAX_MODAL_QUESTIONS);
    for q in &cat.questions {
        let char_len = q.chars().count();
        assert!(
            char_len <= MAX_MODAL_LABEL_LEN,
            "stored question exceeded {MAX_MODAL_LABEL_LEN} chars ({char_len}): {q}"
        );
        assert!(q.ends_with("..."), "expected ellipsis truncation on {q}");
    }

    // Open modal via button click
    app.router
        .handle_interaction(
            c_dyn.clone(),
            btn_in(
                GUILD_A,
                TARGET_USER_ID,
                Permissions::VIEW_CHANNEL,
                &format!("{TICKET_UI_PREFIX}open:long-utf8"),
            ),
        )
        .await;

    let modal_resp = client.responses().last().unwrap().resp.clone();
    assert_eq!(modal_resp.kind, InteractionResponseType::Modal);
    let data = modal_resp.data.unwrap();
    assert!(data.title.chars().count() <= 45);
    assert_eq!(data.components.len(), MAX_MODAL_QUESTIONS);
    for row in &data.components {
        assert_eq!(row.components.len(), 1);
        match &row.components[0] {
            Component::TextInput { label, .. } => {
                assert!(
                    label.chars().count() <= MAX_MODAL_LABEL_LEN,
                    "modal label exceeded 45 chars: {label}"
                );
            }
            other => panic!("expected TextInput in modal row, got {other:?}"),
        }
    }

    // Also probe defensive runtime truncation if DB directly stores 7 oversized questions
    app.tickets_repo
        .upsert_category(
            NewTicketCategory {
                guild_id: GUILD_A.to_string(),
                slug: "raw-oversized".to_string(),
                name: "Raw Oversized Category Name Exceeding Forty Five Characters Easily"
                    .to_string(),
                description: "desc".to_string(),
                staff_role_ids: Vec::new(),
                log_channel_id: CH_TICKET_LOG.to_string(),
                parent_category_id: String::new(),
                questions: (1..=7)
                    .map(|i| format!("Soru #{i}: ğüşiöçİĞÜŞİÖÇ {}", "x".repeat(60)))
                    .collect(),
                enabled: true,
            },
            1000,
        )
        .await
        .unwrap();

    app.router
        .handle_interaction(
            c_dyn,
            btn_in(
                GUILD_A,
                TARGET_USER_ID,
                Permissions::VIEW_CHANNEL,
                &format!("{TICKET_UI_PREFIX}open:raw-oversized"),
            ),
        )
        .await;

    let raw_modal = client.responses().last().unwrap().resp.clone();
    assert_eq!(raw_modal.kind, InteractionResponseType::Modal);
    let raw_data = raw_modal.data.unwrap();
    assert!(raw_data.title.chars().count() <= 45);
    assert_eq!(raw_data.components.len(), 5);
    for row in &raw_data.components {
        if let Component::TextInput { label, .. } = &row.components[0] {
            assert!(label.chars().count() <= 45);
        }
    }
}

#[tokio::test]
async fn test_template_apply_twice_is_idempotent_preserves_safety_snapshots_and_disables_antiraid()
{
    let app = build_app(open_memory_db(), "Kekse");
    let client = setup_client();
    let c_dyn: Arc<dyn DiscordClient> = client.clone();

    // Even if anti_raid was somehow enabled beforehand, test_template must leave it false.
    let mut pre_sec = app.security_repo.get_settings(GUILD_A).await.unwrap();
    pre_sec.anti_raid_enabled = true;
    app.security_repo.upsert_settings(pre_sec).await.unwrap();

    // First apply
    let summary1 = app
        .template_svc
        .apply_template(c_dyn.clone(), GUILD_A, TemplateId::TestTemplate, ADMIN_ID)
        .await
        .unwrap();
    assert!(
        summary1.warnings.is_empty(),
        "warnings: {:?}",
        summary1.warnings
    );

    // Second apply immediately after first apply
    let summary2 = app
        .template_svc
        .apply_template(c_dyn.clone(), GUILD_A, TemplateId::TestTemplate, ADMIN_ID)
        .await
        .unwrap();
    assert!(
        summary2.warnings.is_empty(),
        "warnings: {:?}",
        summary2.warnings
    );

    // Both safety snapshots exist & are distinct (first is preserved!)
    assert_ne!(summary1.safety_snapshot_id, summary2.safety_snapshot_id);
    let snaps = app.snapshots_repo.list(GUILD_A).await.unwrap();
    assert_eq!(snaps.len(), 2);
    assert!(snaps.iter().all(|s| s.period == SnapshotPeriod::Manual));
    assert!(snaps.iter().any(|s| s.id == summary1.safety_snapshot_id));
    assert!(snaps.iter().any(|s| s.id == summary2.safety_snapshot_id));

    // Live guild has exact single clean set of channels and roles (no duplicates left behind)
    let live_channels = c_dyn.guild_channels_list(GUILD_A).await.unwrap();
    let live_roles = c_dyn.guild_roles_list(GUILD_A).await.unwrap();
    assert_eq!(live_channels.len(), summary1.channels_created);
    assert_eq!(live_channels.len(), summary2.channels_created);
    assert_eq!(summary2.channels_deleted, summary1.channels_created);
    assert_eq!(summary2.roles_deleted, summary1.roles_created);

    let live_channel_ids: HashSet<&str> = live_channels.iter().map(|c| c.id.as_str()).collect();
    let live_role_ids: HashSet<&str> = live_roles.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(live_channel_ids.len(), live_channels.len());
    assert_eq!(live_role_ids.len(), live_roles.len());

    // Wired state points to the NEW (second apply) live channels & roles, and anti_raid_enabled == false
    let gs = app.guilds.get(GUILD_A).await.unwrap();
    assert!(live_channel_ids.contains(gs.modlog_channel_id.as_str()));
    assert!(live_channel_ids.contains(gs.welcome_channel_id.as_str()));

    let sec = app.security_repo.get_settings(GUILD_A).await.unwrap();
    assert!(!sec.anti_raid_enabled, "anti_raid_enabled MUST be false");
    assert!(live_channel_ids.contains(sec.security_log_channel_id.as_str()));
    assert!(live_channel_ids.contains(sec.honeypot_channel_id.as_str()));
    assert!(live_role_ids.contains(sec.quarantine_role_id.as_str()));
    assert!(live_role_ids.contains(sec.jail_role_id.as_str()));
    assert_eq!(sec.quarantine_channel_ids.len(), 1);
    assert!(live_channel_ids.contains(sec.quarantine_channel_ids[0].as_str()));
    assert_eq!(sec.jail_channel_ids.len(), 1);
    assert!(live_channel_ids.contains(sec.jail_channel_ids[0].as_str()));

    // New Trusted (Bypass) role is actively whitelisted
    let trusted_role = live_roles
        .iter()
        .find(|r| r.name == "Trusted (Bypass)")
        .expect("Trusted (Bypass) role");
    assert!(app
        .security_repo
        .is_bypassed(
            GUILD_A,
            &sec.honeypot_channel_id,
            TARGET_USER_ID,
            std::slice::from_ref(&trusted_role.id),
            BypassScope::All.as_str(),
        )
        .await
        .unwrap());

    // Ticket categories wired cleanly to new log channel & parent category (no duplicates)
    let cats = app.tickets_repo.list_categories(GUILD_A).await.unwrap();
    assert_eq!(cats.len(), 3);
    for cat in &cats {
        assert!(live_channel_ids.contains(cat.log_channel_id.as_str()));
        assert!(live_channel_ids.contains(cat.parent_category_id.as_str()));
        assert!(!cat.staff_role_ids.is_empty());
        for rid in &cat.staff_role_ids {
            assert!(live_role_ids.contains(rid.as_str()));
        }
    }

    // Also verify wired LogRepo single channel points to live #mod-log
    let log_cfg = app.logs.get(GUILD_A).await.unwrap();
    assert_eq!(log_cfg.single_channel_id, gs.modlog_channel_id);

    // Silence unused imports check if any helper types are only used in some configs
    let _ = (
        ActiveOperationGuard::new,
        ConfirmationService::new,
        GuildRepo::new,
        LogRepo::new,
        SecurityRepo::new,
        SnapshotService::new,
        TemplateService::new,
        TicketRepo::new,
    );
}
