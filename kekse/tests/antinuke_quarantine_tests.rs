mod common;

use std::sync::Arc;

use chrono::{Duration as ChronoDuration, Utc};
use common::{open_memory_db, FakeClient};
use kekse_bot::antinuke::{
    AntiNukeService, AUDIT_ACTION_CHANNEL_DELETE, AUDIT_ACTION_MEMBER_BAN_ADD,
    AUDIT_ACTION_MEMBER_KICK, AUDIT_ACTION_ROLE_DELETE, AUDIT_ACTION_WEBHOOK_CREATE,
};
use kekse_bot::bot::{
    ActiveOperationGuard, ApiQueue, ApplicationCommandData, AuditLogEntryInfo, ChannelCreateEvent,
    ChannelDeleteEvent, ChannelInfo, ChannelMessageInfo, ChannelType, CommandOption,
    CommandOptionValue, ConfirmationService, DiscordClient, DiscordError, Embed, GuildBanAddEvent,
    GuildMemberAdd, GuildMemberRemoveEvent, GuildMessageEvent, GuildRoleDetails, Interaction,
    InteractionData, InteractionType, Member, PermissionOverwriteData, Permissions,
    QuarantineEnforcer, Router, User, WebhookInfo, WebhookUpdateEvent,
};
use kekse_bot::logging::LoggingService;
use kekse_bot::quarantine::QuarantineService;
use kekse_bot::snapshot::SnapshotService;
use kekse_bot::store::{
    BypassScope, GuildRepo, GuildSettings, LogRepo, RuleRepo, SecurityRepo, SnapshotPeriod,
    SnapshotRepo, WhitelistEntry,
};

const GUILD_ID: &str = "100000000000000010";
const OWNER_ID: &str = "100000000000000011";
const BOT_ID: &str = "100000000000000012";
const ADMIN_ID: &str = "100000000000000013";
const MOD_ID: &str = "100000000000000014";
const ATTACKER_ID: &str = "100000000000000015";
const ROGUE_BOT_ID: &str = "100000000000000016";
const TARGET_ID: &str = "100000000000000017";
const TARGET_ADMIN_ID: &str = "100000000000000018";

const CH_GENERAL: &str = "200000000000000010";
const CH_VIP: &str = "200000000000000011";
const CH_QUARANTINE: &str = "200000000000000012";
const CH_JAIL: &str = "200000000000000013";
const CH_LOG: &str = "200000000000000014";

const ROLE_DANGEROUS: &str = "300000000000000010";
const ROLE_COSMETIC: &str = "300000000000000011";
const ROLE_MANAGED_DANGEROUS: &str = "300000000000000012";
const ROLE_VIP: &str = "300000000000000013";
const ROLE_UNRELATED: &str = "300000000000000014";
const ROLE_QUARANTINE: &str = "300000000000000015";
const ROLE_JAIL: &str = "300000000000000016";

struct Harness {
    client: Arc<FakeClient>,
    router: Arc<Router>,
    security_repo: Arc<SecurityRepo>,
    snapshots_repo: Arc<SnapshotRepo>,
    suppression: Arc<ActiveOperationGuard>,
    antinuke: Arc<AntiNukeService>,
    quarantine: Arc<QuarantineService>,
    snapshot_svc: Arc<SnapshotService>,
}

async fn build_harness() -> Harness {
    let db = open_memory_db();
    let client = Arc::new(FakeClient::new(BOT_ID));
    {
        let mut st = client.state.lock().unwrap();
        st.guild_names
            .insert(GUILD_ID.to_string(), "Fortress".to_string());
        st.guild_owners
            .insert(GUILD_ID.to_string(), OWNER_ID.to_string());
        st.channel_names
            .insert(CH_LOG.to_string(), "mod-log".to_string());

        st.member_positions
            .insert((GUILD_ID.to_string(), BOT_ID.to_string()), Ok((50, true)));
        st.member_positions
            .insert((GUILD_ID.to_string(), ADMIN_ID.to_string()), Ok((40, true)));
        st.member_positions
            .insert((GUILD_ID.to_string(), MOD_ID.to_string()), Ok((30, false)));
        st.member_positions.insert(
            (GUILD_ID.to_string(), ATTACKER_ID.to_string()),
            Ok((25, false)),
        );
        st.member_positions.insert(
            (GUILD_ID.to_string(), ROGUE_BOT_ID.to_string()),
            Ok((25, false)),
        );
        st.member_positions.insert(
            (GUILD_ID.to_string(), TARGET_ID.to_string()),
            Ok((10, false)),
        );
        st.member_positions.insert(
            (GUILD_ID.to_string(), TARGET_ADMIN_ID.to_string()),
            Ok((10, true)),
        );

        st.member_permissions.insert(
            (GUILD_ID.to_string(), BOT_ID.to_string()),
            Ok(Permissions::ALL),
        );
        st.member_permissions.insert(
            (GUILD_ID.to_string(), TARGET_ADMIN_ID.to_string()),
            Ok(Permissions::ADMINISTRATOR),
        );

        st.guild_roles.insert(
            GUILD_ID.to_string(),
            vec![
                GuildRoleDetails {
                    id: GUILD_ID.to_string(),
                    name: "@everyone".to_string(),
                    position: 0,
                    permissions: Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES,
                    ..Default::default()
                },
                GuildRoleDetails {
                    id: ROLE_DANGEROUS.to_string(),
                    name: "Staff Danger".to_string(),
                    position: 20,
                    permissions: Permissions::MANAGE_CHANNELS | Permissions::BAN_MEMBERS,
                    ..Default::default()
                },
                GuildRoleDetails {
                    id: ROLE_COSMETIC.to_string(),
                    name: "Blue Color".to_string(),
                    position: 5,
                    permissions: 0,
                    ..Default::default()
                },
                GuildRoleDetails {
                    id: ROLE_MANAGED_DANGEROUS.to_string(),
                    name: "Rogue Bot Role".to_string(),
                    position: 21,
                    managed: true,
                    permissions: Permissions::ADMINISTRATOR,
                    ..Default::default()
                },
                GuildRoleDetails {
                    id: ROLE_VIP.to_string(),
                    name: "VIP".to_string(),
                    position: 8,
                    permissions: 0,
                    ..Default::default()
                },
                GuildRoleDetails {
                    id: ROLE_UNRELATED.to_string(),
                    name: "Unrelated".to_string(),
                    position: 7,
                    permissions: 0,
                    ..Default::default()
                },
                GuildRoleDetails {
                    id: ROLE_QUARANTINE.to_string(),
                    name: "Quarantined".to_string(),
                    position: 15,
                    permissions: 0,
                    ..Default::default()
                },
                GuildRoleDetails {
                    id: ROLE_JAIL.to_string(),
                    name: "Jailed".to_string(),
                    position: 14,
                    permissions: 0,
                    ..Default::default()
                },
            ],
        );

        st.channels.insert(
            GUILD_ID.to_string(),
            vec![
                ChannelInfo {
                    id: CH_GENERAL.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "general".to_string(),
                    kind: ChannelType::GuildText,
                    position: 0,
                    permission_overwrites: vec![
                        PermissionOverwriteData {
                            id: GUILD_ID.to_string(),
                            kind: 0,
                            allow: Permissions::VIEW_CHANNEL,
                            deny: 0,
                        },
                        PermissionOverwriteData {
                            id: ROLE_UNRELATED.to_string(),
                            kind: 0,
                            allow: Permissions::EMBED_LINKS,
                            deny: 0,
                        },
                    ],
                    ..Default::default()
                },
                ChannelInfo {
                    id: CH_VIP.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "vip-lounge".to_string(),
                    kind: ChannelType::GuildText,
                    position: 1,
                    permission_overwrites: vec![
                        PermissionOverwriteData {
                            id: GUILD_ID.to_string(),
                            kind: 0,
                            allow: 0,
                            deny: Permissions::VIEW_CHANNEL,
                        },
                        PermissionOverwriteData {
                            id: ROLE_VIP.to_string(),
                            kind: 0,
                            allow: Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES,
                            deny: 0,
                        },
                    ],
                    ..Default::default()
                },
                ChannelInfo {
                    id: CH_QUARANTINE.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "quarantine-room".to_string(),
                    kind: ChannelType::GuildText,
                    position: 2,
                    permission_overwrites: vec![PermissionOverwriteData {
                        id: GUILD_ID.to_string(),
                        kind: 0,
                        allow: Permissions::READ_MESSAGE_HISTORY,
                        deny: 0,
                    }],
                    ..Default::default()
                },
                ChannelInfo {
                    id: CH_JAIL.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "jail-appeal".to_string(),
                    kind: ChannelType::GuildText,
                    position: 3,
                    ..Default::default()
                },
                ChannelInfo {
                    id: CH_LOG.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "mod-log".to_string(),
                    kind: ChannelType::GuildText,
                    position: 4,
                    ..Default::default()
                },
            ],
        );

        st.member_roles
            .entry((GUILD_ID.to_string(), ATTACKER_ID.to_string()))
            .or_default()
            .extend([ROLE_DANGEROUS.to_string(), ROLE_COSMETIC.to_string()]);
        st.member_roles
            .entry((GUILD_ID.to_string(), ROGUE_BOT_ID.to_string()))
            .or_default()
            .insert(ROLE_MANAGED_DANGEROUS.to_string());
        st.member_roles
            .entry((GUILD_ID.to_string(), TARGET_ID.to_string()))
            .or_default()
            .insert(ROLE_VIP.to_string());
    }

    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let rules = Arc::new(RuleRepo::new(db.clone()));
    let logs = Arc::new(LogRepo::new(db.clone()));
    let security_repo = Arc::new(SecurityRepo::new(db.clone()));
    let snapshots_repo = Arc::new(SnapshotRepo::new(db.clone()));
    let conf_repo = Arc::new(kekse_bot::store::ConfirmationRepo::new(db));

    guilds
        .upsert(GuildSettings {
            guild_id: GUILD_ID.to_string(),
            modlog_channel_id: CH_LOG.to_string(),
            ..Default::default()
        })
        .await
        .unwrap();

    let mut sec = security_repo.get_settings(GUILD_ID).await.unwrap();
    sec.anti_nuke_enabled = true;
    sec.webhook_protection_enabled = true;
    sec.anti_nuke_auto_restore = true;
    sec.channel_delete_limit = 2;
    sec.role_delete_limit = 2;
    sec.ban_limit = 2;
    sec.kick_limit = 2;
    sec.quarantine_role_id = ROLE_QUARANTINE.to_string();
    sec.quarantine_channel_ids = vec![CH_QUARANTINE.to_string()];
    sec.jail_role_id = ROLE_JAIL.to_string();
    sec.jail_channel_ids = vec![CH_JAIL.to_string()];
    security_repo.upsert_settings(sec).await.unwrap();

    let api_queue = Arc::new(ApiQueue::for_tests());
    let suppression = Arc::new(ActiveOperationGuard::new());
    let confirmations = Arc::new(ConfirmationService::new(conf_repo));
    let log_svc = Arc::new(LoggingService::new(logs, guilds.clone(), None));
    log_svc.set_security_repo(security_repo.clone());

    let router = Arc::new(Router::new());
    let quarantine = kekse_bot::quarantine::register(
        &router,
        security_repo.clone(),
        Some(rules),
        api_queue.clone(),
        Some(suppression.clone()),
        Some(log_svc.clone()),
    );
    let snapshot_svc = Arc::new(SnapshotService::new(
        snapshots_repo.clone(),
        api_queue.clone(),
        suppression.clone(),
        confirmations,
        guilds,
        Some(log_svc.clone()),
    ));
    let antinuke = kekse_bot::antinuke::register(
        &router,
        security_repo.clone(),
        Some(snapshots_repo.clone()),
        Some(snapshot_svc.clone()),
        suppression.clone(),
        api_queue,
        Some(log_svc),
    );

    Harness {
        client,
        router,
        security_repo,
        snapshots_repo,
        suppression,
        antinuke,
        quarantine,
        snapshot_svc,
    }
}

fn all_embeds(client: &FakeClient) -> Vec<(String, Embed)> {
    let mut out: Vec<(String, Embed)> = client
        .embeds()
        .into_iter()
        .map(|e| (e.channel_id, e.embed))
        .collect();
    for cm in client.complex_messages() {
        for emb in cm.data.embeds {
            out.push((cm.channel_id.clone(), emb));
        }
    }
    out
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

// ============================================================================
// 1. Anti-Nuke & Webhook Protection Tests
// ============================================================================

#[tokio::test]
async fn webhook_creation_deletes_unauthorized_preserves_whitelisted_and_logs_perm_error() {
    let h = build_harness().await;

    {
        let mut st = h.client.state.lock().unwrap();
        st.webhooks.insert(
            CH_GENERAL.to_string(),
            vec![
                WebhookInfo {
                    id: "wh-unauth".to_string(),
                    guild_id: GUILD_ID.to_string(),
                    channel_id: CH_GENERAL.to_string(),
                    name: "evil".to_string(),
                    user_id: Some(ATTACKER_ID.to_string()),
                },
                WebhookInfo {
                    id: "wh-owner".to_string(),
                    guild_id: GUILD_ID.to_string(),
                    channel_id: CH_GENERAL.to_string(),
                    name: "owner-hook".to_string(),
                    user_id: Some(OWNER_ID.to_string()),
                },
                WebhookInfo {
                    id: "wh-bot".to_string(),
                    guild_id: GUILD_ID.to_string(),
                    channel_id: CH_GENERAL.to_string(),
                    name: "bot-hook".to_string(),
                    user_id: Some(BOT_ID.to_string()),
                },
                WebhookInfo {
                    id: "wh-bypass".to_string(),
                    guild_id: GUILD_ID.to_string(),
                    channel_id: CH_GENERAL.to_string(),
                    name: "trusted-hook".to_string(),
                    user_id: Some(MOD_ID.to_string()),
                },
            ],
        );
    }

    h.security_repo
        .add_whitelist(WhitelistEntry {
            guild_id: GUILD_ID.to_string(),
            target_kind: "user".to_string(),
            target_id: MOD_ID.to_string(),
            scope: BypassScope::Webhook.as_str().to_string(),
            added_by: ADMIN_ID.to_string(),
            created_at_ms: Utc::now().timestamp_millis(),
        })
        .await
        .unwrap();

    // Owner, bot, and whitelisted actors are preserved
    for (idx, (uid, wid)) in [
        (OWNER_ID, "wh-owner"),
        (BOT_ID, "wh-bot"),
        (MOD_ID, "wh-bypass"),
    ]
    .iter()
    .enumerate()
    {
        h.router
            .handle_audit_log_entry(
                h.client.clone(),
                AuditLogEntryInfo {
                    id: format!("aud-keep-{idx}"),
                    guild_id: GUILD_ID.to_string(),
                    action_type: AUDIT_ACTION_WEBHOOK_CREATE,
                    user_id: (*uid).to_string(),
                    target_id: (*wid).to_string(),
                    created_at: Utc::now(),
                    ..Default::default()
                },
            )
            .await;
    }
    assert!(h.client.deleted_webhooks().is_empty());

    // Missing MANAGE_WEBHOOKS emits bot_permission_error safely
    {
        let mut st = h.client.state.lock().unwrap();
        st.member_permissions.insert(
            (GUILD_ID.to_string(), BOT_ID.to_string()),
            Ok(Permissions::VIEW_CHANNEL),
        );
    }
    h.router
        .handle_audit_log_entry(
            h.client.clone(),
            AuditLogEntryInfo {
                id: "aud-noperm".to_string(),
                guild_id: GUILD_ID.to_string(),
                action_type: AUDIT_ACTION_WEBHOOK_CREATE,
                user_id: ATTACKER_ID.to_string(),
                target_id: "wh-unauth".to_string(),
                created_at: Utc::now(),
                ..Default::default()
            },
        )
        .await;
    assert!(h.client.deleted_webhooks().is_empty());
    assert!(all_embeds(&h.client)
        .iter()
        .any(|(_, emb)| emb.fields.iter().any(|f| f.value == "bot_permission_error")));

    // Restore bot permissions and trigger via webhook_update fallback (new entry_id)
    {
        let mut st = h.client.state.lock().unwrap();
        st.member_permissions.insert(
            (GUILD_ID.to_string(), BOT_ID.to_string()),
            Ok(Permissions::ALL),
        );
        st.audit_logs.insert(
            GUILD_ID.to_string(),
            vec![AuditLogEntryInfo {
                id: "aud-unauth-2".to_string(),
                guild_id: GUILD_ID.to_string(),
                action_type: AUDIT_ACTION_WEBHOOK_CREATE,
                user_id: ATTACKER_ID.to_string(),
                target_id: "wh-unauth".to_string(),
                created_at: Utc::now(),
                ..Default::default()
            }],
        );
    }
    h.router
        .handle_webhook_update(
            h.client.clone(),
            WebhookUpdateEvent {
                guild_id: GUILD_ID.to_string(),
                channel_id: CH_GENERAL.to_string(),
            },
        )
        .await;
    assert_eq!(h.client.deleted_webhooks(), vec!["wh-unauth"]);
    assert!(all_embeds(&h.client)
        .iter()
        .any(|(_, emb)| emb.fields.iter().any(|f| f.value == "bot_webhook_delete")));
}

#[tokio::test]
async fn webhook_spam_and_everyone_abuse_purges_messages_and_deletes_webhook() {
    let h = build_harness().await;

    {
        let mut st = h.client.state.lock().unwrap();
        st.channel_messages.insert(
            CH_GENERAL.to_string(),
            vec![ChannelMessageInfo {
                id: "old-wh-msg".to_string(),
                channel_id: CH_GENERAL.to_string(),
                author_id: "wh-spam".to_string(),
                content: "earlier msg".to_string(),
                timestamp: Utc::now(),
                ..Default::default()
            }],
        );
    }

    // 3 @everyone/@here mentions in a single webhook message hits webhook_spam_mention_limit=3
    let ev = GuildMessageEvent {
        id: "spam-wh-msg".to_string(),
        guild_id: GUILD_ID.to_string(),
        channel_id: CH_GENERAL.to_string(),
        author_id: "wh-spam".to_string(),
        author_bot: true,
        webhook_id: Some("wh-spam".to_string()),
        content: "@everyone @here @everyone free scam".to_string(),
        mention_everyone: true,
        created_at: Utc::now(),
        ..Default::default()
    };
    assert!(h.antinuke.inspect_message(h.client.clone(), &ev).await);
    assert_eq!(h.client.deleted_webhooks(), vec!["wh-spam"]);
    let bulk = h.client.bulk_deleted_messages();
    assert_eq!(bulk.len(), 1);
    assert!(bulk[0].message_ids.contains(&"spam-wh-msg".to_string()));
    assert!(bulk[0].message_ids.contains(&"old-wh-msg".to_string()));
}

#[tokio::test]
async fn antinuke_dedup_thresholds_demotion_rogue_bot_auto_restore_and_suppression() {
    let h = build_harness().await;

    // 1. Entry ID dedup + stale >30s filter:
    // Same entry_id via both gateway channel_delete fallback AND direct audit_log_entry must count ONCE (limit=2 -> NOT breached!).
    let dup_entry = AuditLogEntryInfo {
        id: "aud-ch-1".to_string(),
        guild_id: GUILD_ID.to_string(),
        action_type: AUDIT_ACTION_CHANNEL_DELETE,
        user_id: ATTACKER_ID.to_string(),
        target_id: "999".to_string(),
        created_at: Utc::now(),
        ..Default::default()
    };
    {
        let mut st = h.client.state.lock().unwrap();
        st.audit_logs
            .insert(GUILD_ID.to_string(), vec![dup_entry.clone()]);
    }
    h.router
        .handle_channel_delete(
            h.client.clone(),
            ChannelDeleteEvent {
                guild_id: GUILD_ID.to_string(),
                channel_id: "999".to_string(),
                kind: ChannelType::GuildText,
                name: "temp".to_string(),
            },
        )
        .await;
    h.router
        .handle_audit_log_entry(h.client.clone(), dup_entry)
        .await;
    // Stale >30s entry also ignored
    h.router
        .handle_audit_log_entry(
            h.client.clone(),
            AuditLogEntryInfo {
                id: "aud-stale".to_string(),
                guild_id: GUILD_ID.to_string(),
                action_type: AUDIT_ACTION_CHANNEL_DELETE,
                user_id: ATTACKER_ID.to_string(),
                target_id: "998".to_string(),
                created_at: Utc::now() - ChronoDuration::seconds(45),
                ..Default::default()
            },
        )
        .await;
    assert!(h.client.role_removes().is_empty());

    // 2. When NO snapshot exists, 2nd channel delete breaches threshold -> removes dangerous role (keeps cosmetic), logs graceful no-snapshot notice
    h.router
        .handle_audit_log_entry(
            h.client.clone(),
            AuditLogEntryInfo {
                id: "aud-ch-2".to_string(),
                guild_id: GUILD_ID.to_string(),
                action_type: AUDIT_ACTION_CHANNEL_DELETE,
                user_id: ATTACKER_ID.to_string(),
                target_id: "997".to_string(),
                created_at: Utc::now(),
                ..Default::default()
            },
        )
        .await;
    let attacker_roles = h
        .client
        .guild_member_roles_list(GUILD_ID, ATTACKER_ID)
        .await
        .unwrap();
    assert!(!attacker_roles.contains(&ROLE_DANGEROUS.to_string()));
    assert!(attacker_roles.contains(&ROLE_COSMETIC.to_string()));
    assert!(all_embeds(&h.client).iter().any(|(_, emb)| {
        emb.fields
            .iter()
            .any(|f| f.value.contains("no snapshot existed"))
    }));

    // 3. Create a snapshot, then test suppression guard + mass ban/role/kick breach with auto-restore
    h.snapshot_svc
        .create_snapshot(
            h.client.clone(),
            GUILD_ID,
            SnapshotPeriod::Manual,
            "baseline",
            ADMIN_ID,
        )
        .await
        .unwrap();
    assert_eq!(h.snapshots_repo.list(GUILD_ID).await.unwrap().len(), 1);

    // While ActiveOperationGuard is held, Anti-Nuke MUST NOT self-trigger
    {
        let _guard = h.suppression.try_acquire_restore(GUILD_ID).unwrap();
        for idx in 1..=3 {
            h.router
                .handle_audit_log_entry(
                    h.client.clone(),
                    AuditLogEntryInfo {
                        id: format!("aud-suppressed-{idx}"),
                        guild_id: GUILD_ID.to_string(),
                        action_type: AUDIT_ACTION_ROLE_DELETE,
                        user_id: ATTACKER_ID.to_string(),
                        target_id: format!("r-{idx}"),
                        created_at: Utc::now(),
                        ..Default::default()
                    },
                )
                .await;
        }
        assert!(h.client.deleted_channels().is_empty());
    }

    // 4. Bypassed AntiNuke actor does NOT trigger
    h.security_repo
        .add_whitelist(WhitelistEntry {
            guild_id: GUILD_ID.to_string(),
            target_kind: "user".to_string(),
            target_id: MOD_ID.to_string(),
            scope: BypassScope::AntiNuke.as_str().to_string(),
            added_by: ADMIN_ID.to_string(),
            created_at_ms: Utc::now().timestamp_millis(),
        })
        .await
        .unwrap();
    for idx in 1..=3 {
        h.router
            .handle_audit_log_entry(
                h.client.clone(),
                AuditLogEntryInfo {
                    id: format!("aud-bypassed-{idx}"),
                    guild_id: GUILD_ID.to_string(),
                    action_type: AUDIT_ACTION_MEMBER_BAN_ADD,
                    user_id: MOD_ID.to_string(),
                    target_id: format!("u-{idx}"),
                    created_at: Utc::now(),
                    ..Default::default()
                },
            )
            .await;
    }
    assert!(h.client.deleted_channels().is_empty());

    // 5. Rogue managed-role bot hits mass kick threshold -> kick fails -> falls back to ban -> auto-restores snapshot
    {
        let mut st = h.client.state.lock().unwrap();
        st.kick_error = Some(DiscordError::Api("kick failed".to_string()));
        st.audit_logs.insert(
            GUILD_ID.to_string(),
            vec![
                AuditLogEntryInfo {
                    id: "aud-kick-1".to_string(),
                    guild_id: GUILD_ID.to_string(),
                    action_type: AUDIT_ACTION_MEMBER_KICK,
                    user_id: ROGUE_BOT_ID.to_string(),
                    target_id: "vic-1".to_string(),
                    created_at: Utc::now(),
                    ..Default::default()
                },
                AuditLogEntryInfo {
                    id: "aud-kick-2".to_string(),
                    guild_id: GUILD_ID.to_string(),
                    action_type: AUDIT_ACTION_MEMBER_KICK,
                    user_id: ROGUE_BOT_ID.to_string(),
                    target_id: "vic-2".to_string(),
                    created_at: Utc::now(),
                    ..Default::default()
                },
            ],
        );
    }
    h.router
        .handle_member_remove(
            h.client.clone(),
            GuildMemberRemoveEvent {
                guild_id: GUILD_ID.to_string(),
                user: User {
                    id: "vic-2".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
    assert_eq!(h.client.bans().len(), 1);
    assert_eq!(h.client.bans()[0].user_id, ROGUE_BOT_ID);
    assert!(!h.client.deleted_channels().is_empty());
    assert!(all_embeds(&h.client)
        .iter()
        .any(|(_, emb)| emb.fields.iter().any(|f| f.value == "bot_antinuke")));

    // Also verify GuildBanAddEvent gateway fallback works cleanly
    h.router
        .handle_guild_ban_add(
            h.client.clone(),
            GuildBanAddEvent {
                guild_id: GUILD_ID.to_string(),
                user: User {
                    id: "vic-3".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
}

// ============================================================================
// 2. Quarantine & Jail Tests
// ============================================================================

#[tokio::test]
async fn quarantine_and_jail_preserve_overwrites_mitigate_conflicts_sync_new_channels_rejoin_and_reject_admin(
) {
    let h = build_harness().await;

    // Manual /jail and /quarantine reject ADMINISTRATOR target
    h.router
        .handle_interaction(
            h.client.clone(),
            slash(
                MOD_ID,
                Permissions::MODERATE_MEMBERS,
                "jail",
                vec![CommandOption {
                    name: "user".to_string(),
                    value: CommandOptionValue::User(TARGET_ADMIN_ID.to_string()),
                }],
            ),
        )
        .await;
    let resp_msg = h.client.edits().pop().unwrap().content;
    assert!(resp_msg.contains("Administrator"));
    assert!(h
        .security_repo
        .get_restricted(GUILD_ID, TARGET_ADMIN_ID, "jail")
        .await
        .unwrap()
        .is_none());

    // Automatic quarantine on ADMINISTRATOR logs bot_hierarchy_error
    let auto_err = h
        .quarantine
        .apply_quarantine(h.client.clone(), GUILD_ID, TARGET_ADMIN_ID, BOT_ID, "auto")
        .await;
    assert!(auto_err.is_err());
    assert!(all_embeds(&h.client)
        .iter()
        .any(|(_, emb)| emb.fields.iter().any(|f| f.value == "bot_hierarchy_error")));

    // Quarantine TARGET_ID (who holds ROLE_VIP, which has explicit Allow on CH_VIP)
    h.router
        .handle_interaction(
            h.client.clone(),
            slash(
                MOD_ID,
                Permissions::MODERATE_MEMBERS,
                "quarantine",
                vec![
                    CommandOption {
                        name: "user".to_string(),
                        value: CommandOptionValue::User(TARGET_ID.to_string()),
                    },
                    CommandOption {
                        name: "reason".to_string(),
                        value: CommandOptionValue::String("suspected raid".to_string()),
                    },
                ],
            ),
        )
        .await;

    // 1. Saved roles stripped, Quarantine role assigned
    let target_roles = h
        .client
        .guild_member_roles_list(GUILD_ID, TARGET_ID)
        .await
        .unwrap();
    assert!(target_roles.contains(&ROLE_QUARANTINE.to_string()));
    assert!(!target_roles.contains(&ROLE_VIP.to_string()));

    // 2. Overwrites on CH_GENERAL preserve @everyone and ROLE_UNRELATED while adding ROLE_QUARANTINE Deny
    let chs = h.client.guild_channels_list(GUILD_ID).await.unwrap();
    let ch_gen = chs.iter().find(|c| c.id == CH_GENERAL).unwrap();
    assert!(ch_gen
        .permission_overwrites
        .iter()
        .any(|ow| ow.id == GUILD_ID && ow.allow == Permissions::VIEW_CHANNEL));
    assert!(ch_gen
        .permission_overwrites
        .iter()
        .any(|ow| ow.id == ROLE_UNRELATED && ow.allow == Permissions::EMBED_LINKS));
    assert!(ch_gen.permission_overwrites.iter().any(|ow| {
        ow.id == ROLE_QUARANTINE
            && ow.kind == 0
            && (ow.deny & (Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES))
                == (Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES)
    }));

    // 3. CH_QUARANTINE preserves unrelated @everyone bits (READ_MESSAGE_HISTORY) while denying VIEW_CHANNEL & allowing ROLE_QUARANTINE
    let ch_q = chs.iter().find(|c| c.id == CH_QUARANTINE).unwrap();
    let ev_q = ch_q
        .permission_overwrites
        .iter()
        .find(|ow| ow.id == GUILD_ID)
        .unwrap();
    assert!((ev_q.allow & Permissions::READ_MESSAGE_HISTORY) != 0);
    assert!((ev_q.deny & Permissions::VIEW_CHANNEL) != 0);

    // 4. Conflicting role Allow on CH_VIP mitigated via member-level Deny overwrite for TARGET_ID
    let ch_vip = chs.iter().find(|c| c.id == CH_VIP).unwrap();
    assert!(ch_vip.permission_overwrites.iter().any(|ow| {
        ow.id == TARGET_ID
            && ow.kind == 1
            && (ow.deny & (Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES))
                == (Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES)
    }));

    // 5. New channel creation syncs Quarantine & Jail Deny overwrites automatically
    let new_ch_id = "200000000000000099".to_string();
    {
        let mut st = h.client.state.lock().unwrap();
        st.channels.get_mut(GUILD_ID).unwrap().push(ChannelInfo {
            id: new_ch_id.clone(),
            guild_id: GUILD_ID.to_string(),
            name: "newly-created".to_string(),
            kind: ChannelType::GuildText,
            ..Default::default()
        });
    }
    h.router
        .handle_channel_create(
            h.client.clone(),
            ChannelCreateEvent {
                guild_id: GUILD_ID.to_string(),
                channel_id: new_ch_id.clone(),
                kind: ChannelType::GuildText,
                name: "newly-created".to_string(),
            },
        )
        .await;
    let chs_after_create = h.client.guild_channels_list(GUILD_ID).await.unwrap();
    let new_ch = chs_after_create.iter().find(|c| c.id == new_ch_id).unwrap();
    assert!(new_ch
        .permission_overwrites
        .iter()
        .any(|ow| ow.id == ROLE_QUARANTINE && (ow.deny & Permissions::VIEW_CHANNEL) != 0));
    assert!(new_ch
        .permission_overwrites
        .iter()
        .any(|ow| ow.id == ROLE_JAIL && (ow.deny & Permissions::VIEW_CHANNEL) != 0));

    // 6. Rejoin evasion: strip role in FakeClient, fire member_add -> Quarantine role re-applied
    {
        let mut st = h.client.state.lock().unwrap();
        st.member_roles
            .get_mut(&(GUILD_ID.to_string(), TARGET_ID.to_string()))
            .unwrap()
            .clear();
    }
    h.router
        .handle_member_add(
            h.client.clone(),
            GuildMemberAdd {
                guild_id: GUILD_ID.to_string(),
                member: Member {
                    guild_id: GUILD_ID.to_string(),
                    user: Some(User {
                        id: TARGET_ID.to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            },
        )
        .await;
    assert!(h
        .client
        .guild_member_roles_list(GUILD_ID, TARGET_ID)
        .await
        .unwrap()
        .contains(&ROLE_QUARANTINE.to_string()));

    // 7. /unquarantine cleans up member-level Deny overwrite and restores ROLE_VIP
    h.router
        .handle_interaction(
            h.client.clone(),
            slash(
                MOD_ID,
                Permissions::MODERATE_MEMBERS,
                "unquarantine",
                vec![CommandOption {
                    name: "user".to_string(),
                    value: CommandOptionValue::User(TARGET_ID.to_string()),
                }],
            ),
        )
        .await;
    let restored_roles = h
        .client
        .guild_member_roles_list(GUILD_ID, TARGET_ID)
        .await
        .unwrap();
    assert!(!restored_roles.contains(&ROLE_QUARANTINE.to_string()));
    assert!(restored_roles.contains(&ROLE_VIP.to_string()));

    let ch_vip_after = h
        .client
        .guild_channels_list(GUILD_ID)
        .await
        .unwrap()
        .into_iter()
        .find(|c| c.id == CH_VIP)
        .unwrap();
    assert!(!ch_vip_after
        .permission_overwrites
        .iter()
        .any(|ow| ow.id == TARGET_ID && ow.kind == 1));
}
