mod common;

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use chrono::{TimeZone, Utc};
use common::{open_memory_db, FakeClient};
use kekse_bot::bot::{
    ApiQueue, ApplicationCommandData, ChannelInfo, ChannelMessageInfo, ChannelType, CommandOption,
    CommandOptionValue, Component, Embed, GuildMemberProfile, GuildRoleDetails, Interaction,
    InteractionData, InteractionResponseType, InteractionType, Member, MessageComponentData,
    ModalInputValue, ModalSubmitData, Permissions, Router, User,
};
use kekse_bot::escalation::EscalationService;
use kekse_bot::logging::LoggingService;
use kekse_bot::moderation::ModerationService;
use kekse_bot::quarantine::QuarantineService;
use kekse_bot::store::{
    all_categories, all_events, EscalationRepo, GuildRepo, GuildSettings, LogRepo, RuleRepo,
    SecurityRepo, TimedBanRepo, WarningRepo,
};
use kekse_bot::tickets::{TICKET_MODAL_PREFIX, TICKET_UI_PREFIX};
use kekse_bot::{build_app, WiredApp};

const GUILD_ID: &str = "100000000000000020";
const OWNER_ID: &str = "100000000000000021";
const BOT_ID: &str = "100000000000000022";
const ADMIN_ID: &str = "100000000000000023";
const MOD_ID: &str = "100000000000000024";
const STAFF_ID: &str = "100000000000000025";
const USER_ID: &str = "100000000000000026";
const OTHER_USER_ID: &str = "100000000000000027";
const OTHER_STAFF_ID: &str = "100000000000000028";

const CH_GENERAL: &str = "200000000000000020";
const CH_MODLOG: &str = "200000000000000021";
const CH_SECLOG: &str = "200000000000000022";
const CH_TICKET_LOG: &str = "200000000000000023";
const CH_TICKET_CAT: &str = "200000000000000024";

const ROLE_STAFF: &str = "300000000000000020";
const ROLE_JAIL: &str = "300000000000000021";

fn setup_client() -> Arc<FakeClient> {
    let client = Arc::new(FakeClient::new(BOT_ID));
    {
        let mut st = client.state.lock().unwrap();
        st.guild_names
            .insert(GUILD_ID.to_string(), "Ops Guild".to_string());
        st.guild_owners
            .insert(GUILD_ID.to_string(), OWNER_ID.to_string());
        st.channel_names
            .insert(CH_MODLOG.to_string(), "mod-log".to_string());
        st.channel_names
            .insert(CH_SECLOG.to_string(), "security-log".to_string());
        st.channel_names
            .insert(CH_TICKET_LOG.to_string(), "ticket-logs".to_string());

        st.member_positions
            .insert((GUILD_ID.to_string(), BOT_ID.to_string()), Ok((50, true)));
        st.member_positions
            .insert((GUILD_ID.to_string(), ADMIN_ID.to_string()), Ok((40, true)));
        st.member_positions
            .insert((GUILD_ID.to_string(), MOD_ID.to_string()), Ok((25, false)));
        st.member_positions.insert(
            (GUILD_ID.to_string(), STAFF_ID.to_string()),
            Ok((15, false)),
        );
        st.member_positions
            .insert((GUILD_ID.to_string(), USER_ID.to_string()), Ok((5, false)));
        st.member_positions.insert(
            (GUILD_ID.to_string(), OTHER_USER_ID.to_string()),
            Ok((5, false)),
        );

        st.member_permissions.insert(
            (GUILD_ID.to_string(), BOT_ID.to_string()),
            Ok(Permissions::ALL),
        );
        st.member_permissions.insert(
            (GUILD_ID.to_string(), STAFF_ID.to_string()),
            Ok(Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES),
        );
        st.member_permissions.insert(
            (GUILD_ID.to_string(), OTHER_STAFF_ID.to_string()),
            Ok(Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES),
        );
        st.member_permissions.insert(
            (GUILD_ID.to_string(), USER_ID.to_string()),
            Ok(Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES),
        );
        st.member_permissions.insert(
            (GUILD_ID.to_string(), OTHER_USER_ID.to_string()),
            Ok(Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES),
        );

        st.member_roles
            .entry((GUILD_ID.to_string(), STAFF_ID.to_string()))
            .or_default()
            .insert(ROLE_STAFF.to_string());
        st.member_roles
            .entry((GUILD_ID.to_string(), OTHER_STAFF_ID.to_string()))
            .or_default()
            .insert(ROLE_STAFF.to_string());

        st.guild_roles.insert(
            GUILD_ID.to_string(),
            vec![
                GuildRoleDetails {
                    id: GUILD_ID.to_string(),
                    name: "@everyone".to_string(),
                    position: 0,
                    ..Default::default()
                },
                GuildRoleDetails {
                    id: ROLE_STAFF.to_string(),
                    name: "Support Staff".to_string(),
                    position: 15,
                    ..Default::default()
                },
                GuildRoleDetails {
                    id: ROLE_JAIL.to_string(),
                    name: "Jailed".to_string(),
                    position: 10,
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
                    ..Default::default()
                },
                ChannelInfo {
                    id: CH_MODLOG.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "mod-log".to_string(),
                    kind: ChannelType::GuildText,
                    ..Default::default()
                },
                ChannelInfo {
                    id: CH_SECLOG.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "security-log".to_string(),
                    kind: ChannelType::GuildText,
                    ..Default::default()
                },
                ChannelInfo {
                    id: CH_TICKET_LOG.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "ticket-logs".to_string(),
                    kind: ChannelType::GuildText,
                    ..Default::default()
                },
                ChannelInfo {
                    id: CH_TICKET_CAT.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "Tickets".to_string(),
                    kind: ChannelType::GuildCategory,
                    ..Default::default()
                },
            ],
        );
    }

    client
}

fn slash(
    invoker_id: &str,
    perms: u64,
    roles: Vec<&str>,
    channel_id: &str,
    cmd: &str,
    options: Vec<CommandOption>,
) -> Interaction {
    Interaction {
        id: "int-1".to_string(),
        token: "tok".to_string(),
        kind: InteractionType::ApplicationCommand,
        guild_id: GUILD_ID.to_string(),
        channel_id: channel_id.to_string(),
        member: Some(Member {
            guild_id: GUILD_ID.to_string(),
            permissions: perms,
            roles: roles.into_iter().map(str::to_string).collect(),
            user: Some(User {
                id: invoker_id.to_string(),
                username: format!("u-{invoker_id}"),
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

fn opt_ch(name: &str, val: &str) -> CommandOption {
    CommandOption {
        name: name.to_string(),
        value: CommandOptionValue::Channel(val.to_string()),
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

fn last_reply_text(client: &FakeClient) -> String {
    let edits = client.edits();
    if let Some(e) = edits.last() {
        return e.content.clone();
    }
    let resps = client.responses();
    if let Some(r) = resps.last() {
        if let Some(d) = &r.resp.data {
            return d.content.clone();
        }
    }
    String::new()
}

// ============================================================================
// 1. Flexible Rule-Based Escalation Tests
// ============================================================================

#[tokio::test]
async fn escalation_rule_validation_decay_tiers_non_recursion_and_rule_ban() {
    let db = open_memory_db();
    let client = setup_client();

    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let warnings = Arc::new(WarningRepo::new(db.clone()));
    let rules = Arc::new(RuleRepo::new(db.clone()));
    let logs = Arc::new(LogRepo::new(db.clone()));
    let timed_bans = Arc::new(TimedBanRepo::new(db.clone()));
    let security_repo = Arc::new(SecurityRepo::new(db.clone()));
    let escalation_repo = Arc::new(EscalationRepo::new(db.clone()));

    guilds
        .upsert(GuildSettings {
            guild_id: GUILD_ID.to_string(),
            modlog_channel_id: CH_MODLOG.to_string(),
            ..Default::default()
        })
        .await
        .unwrap();

    let mut sec = security_repo.get_settings(GUILD_ID).await.unwrap();
    sec.security_log_channel_id = CH_SECLOG.to_string();
    sec.jail_role_id = ROLE_JAIL.to_string();
    security_repo.upsert_settings(sec).await.unwrap();

    let log_svc = Arc::new(LoggingService::new(
        logs,
        guilds.clone(),
        Some(timed_bans.clone()),
    ));
    log_svc.set_security_repo(security_repo.clone());

    let router = Arc::new(Router::new());
    let mod_svc = Arc::new(ModerationService::with_deps(
        Some(guilds.clone()),
        Some(warnings.clone()),
        Some(rules.clone()),
        Some(timed_bans),
        Some(log_svc.clone()),
    ));
    let quarantine_svc = Arc::new(QuarantineService::new(
        security_repo.clone(),
        Some(rules.clone()),
        Arc::new(ApiQueue::for_tests()),
        None,
        Some(log_svc.clone()),
    ));

    let base_ms = 1_700_000_000_000_i64;
    let clock_ms = Arc::new(AtomicI64::new(base_ms));
    let clock_c = Arc::clone(&clock_ms);
    let esc_svc = Arc::new(EscalationService::with_clock(
        security_repo.clone(),
        escalation_repo.clone(),
        rules.clone(),
        mod_svc,
        Some(quarantine_svc),
        Some(log_svc),
        Arc::new(move || clock_c.load(Ordering::SeqCst)),
    ));

    // Validate missing rule is rejected on /escalation set-rule and /escalation add-tier rule_ban
    esc_svc
        .handle_escalation_cmd(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                vec![],
                CH_GENERAL,
                "escalation",
                vec![subcmd(
                    "set-rule",
                    vec![opt_int("rule_number", 99), opt_int("points", 10)],
                )],
            ),
        )
        .await;
    assert!(last_reply_text(&client).contains("Rule #99 does not exist"));

    // Create rule 1 and rule 2
    rules.set(GUILD_ID, 1, "No harassment").await.unwrap();
    rules.set(GUILD_ID, 2, "Severe misconduct").await.unwrap();

    // Missing rule_number rejected for rule_ban tier
    esc_svc
        .handle_escalation_cmd(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                vec![],
                CH_GENERAL,
                "escalation",
                vec![subcmd(
                    "add-tier",
                    vec![
                        opt_int("threshold_points", 50),
                        opt_str("action", "rule_ban"),
                    ],
                )],
            ),
        )
        .await;
    assert!(last_reply_text(&client).contains("rule_number is required"));

    // Configure escalation: enabled=true, decay=5/day
    esc_svc
        .handle_escalation_cmd(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                vec![],
                CH_GENERAL,
                "escalation",
                vec![subcmd(
                    "config",
                    vec![
                        opt_bool("enabled", true),
                        opt_int("decay_per_day", 5),
                        opt_int("default_rule_number", 1),
                    ],
                )],
            ),
        )
        .await;

    // Rule #1 -> 10 pts
    esc_svc
        .handle_escalation_cmd(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                vec![],
                CH_GENERAL,
                "escalation",
                vec![subcmd(
                    "set-rule",
                    vec![opt_int("rule_number", 1), opt_int("points", 10)],
                )],
            ),
        )
        .await;

    // Tiers: 10->warn, 20->timeout(1h), 30->jail, 40->rule_ban(rule 2)
    for opts in [
        vec![opt_int("threshold_points", 10), opt_str("action", "warn")],
        vec![
            opt_int("threshold_points", 20),
            opt_str("action", "timeout"),
            opt_str("duration", "1h"),
        ],
        vec![opt_int("threshold_points", 30), opt_str("action", "jail")],
        vec![
            opt_int("threshold_points", 40),
            opt_str("action", "rule_ban"),
            opt_int("rule_number", 2),
        ],
    ] {
        esc_svc
            .handle_escalation_cmd(
                client.clone(),
                slash(
                    ADMIN_ID,
                    Permissions::ADMINISTRATOR,
                    vec![],
                    CH_GENERAL,
                    "escalation",
                    vec![subcmd("add-tier", opts)],
                ),
            )
            .await;
    }

    // Also test add + remove tier
    esc_svc
        .handle_escalation_cmd(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                vec![],
                CH_GENERAL,
                "escalation",
                vec![subcmd(
                    "add-tier",
                    vec![opt_int("threshold_points", 99), opt_str("action", "warn")],
                )],
            ),
        )
        .await;
    esc_svc
        .handle_escalation_cmd(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                vec![],
                CH_GENERAL,
                "escalation",
                vec![subcmd("remove-tier", vec![opt_int("threshold_points", 99)])],
            ),
        )
        .await;
    assert_eq!(escalation_repo.list_tiers(GUILD_ID).await.unwrap().len(), 4);

    // 1st /infract (+10 => 10) -> warn (non-recursive: warnings count == 1, points == 10)
    esc_svc
        .handle_infract_cmd(
            client.clone(),
            slash(
                MOD_ID,
                Permissions::MODERATE_MEMBERS,
                vec![],
                CH_GENERAL,
                "infract",
                vec![opt_user("user", USER_ID), opt_int("rule_number", 1)],
            ),
        )
        .await;
    assert_eq!(
        warnings
            .list_recent(GUILD_ID, USER_ID, 20)
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        escalation_repo
            .get_user_points_decayed(GUILD_ID, USER_ID, 5, clock_ms.load(Ordering::SeqCst))
            .await
            .unwrap(),
        10
    );

    // Advance 23h59m (< 1 full day) -> integer-day decay = 0 (still 10 pts)
    clock_ms.fetch_add(86_400_000 - 60_000, Ordering::SeqCst);
    esc_svc
        .handle_escalation_cmd(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                vec![],
                CH_GENERAL,
                "escalation",
                vec![subcmd("status", vec![opt_user("user", USER_ID)])],
            ),
        )
        .await;
    assert!(last_reply_text(&client).contains("**10** decayed points"));

    // Advance another 2m (now 1 full day + 1m since write) -> decay = 5 pts => 5 pts on read!
    clock_ms.fetch_add(120_000, Ordering::SeqCst);
    esc_svc
        .handle_escalation_cmd(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                vec![],
                CH_GENERAL,
                "escalation",
                vec![subcmd("status", vec![opt_user("user", USER_ID)])],
            ),
        )
        .await;
    assert!(last_reply_text(&client).contains("**5** decayed points"));

    // 2nd /infract (+10 from 5 => 15) -> no new tier crossed (10 <= 15, 20 > 15)
    esc_svc
        .handle_infract_cmd(
            client.clone(),
            slash(
                MOD_ID,
                Permissions::MODERATE_MEMBERS,
                vec![],
                CH_GENERAL,
                "infract",
                vec![opt_user("user", USER_ID), opt_int("rule_number", 1)],
            ),
        )
        .await;
    assert!(client.timeouts().is_empty());

    // 3rd /infract (+10 => 25) -> crosses 20 -> timeout
    esc_svc
        .handle_infract_cmd(
            client.clone(),
            slash(
                MOD_ID,
                Permissions::MODERATE_MEMBERS,
                vec![],
                CH_GENERAL,
                "infract",
                vec![opt_user("user", USER_ID), opt_int("rule_number", 1)],
            ),
        )
        .await;
    assert_eq!(client.timeouts().len(), 1);

    // 4th /infract (+10 => 35) -> crosses 30 -> jail
    esc_svc
        .handle_infract_cmd(
            client.clone(),
            slash(
                MOD_ID,
                Permissions::MODERATE_MEMBERS,
                vec![],
                CH_GENERAL,
                "infract",
                vec![opt_user("user", USER_ID), opt_int("rule_number", 1)],
            ),
        )
        .await;
    assert!(security_repo
        .get_restricted(GUILD_ID, USER_ID, "jail")
        .await
        .unwrap()
        .is_some());

    // 5th /infract (+10 => 45) -> crosses 40 -> rule_ban(rule 2)
    esc_svc
        .handle_infract_cmd(
            client.clone(),
            slash(
                MOD_ID,
                Permissions::MODERATE_MEMBERS,
                vec![],
                CH_GENERAL,
                "infract",
                vec![opt_user("user", USER_ID), opt_int("rule_number", 1)],
            ),
        )
        .await;
    assert_eq!(client.bans().len(), 1);
    assert!(client.bans()[0].reason.contains("Severe misconduct"));

    // 6th /infract (+10 => 55) -> already above max tier (40) -> max tier repeat executes again!
    esc_svc
        .handle_infract_cmd(
            client.clone(),
            slash(
                MOD_ID,
                Permissions::MODERATE_MEMBERS,
                vec![],
                CH_GENERAL,
                "infract",
                vec![opt_user("user", USER_ID), opt_int("rule_number", 1)],
            ),
        )
        .await;
    assert_eq!(client.bans().len(), 2);

    // Verify bot_escalation ModLog routed to CH_SECLOG
    assert!(
        all_embeds(&client)
            .iter()
            .any(|(ch, emb)| ch == CH_SECLOG
                && emb.fields.iter().any(|f| f.value == "bot_escalation"))
    );

    // Reset points
    esc_svc
        .handle_escalation_cmd(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                vec![],
                CH_GENERAL,
                "escalation",
                vec![subcmd("reset", vec![opt_user("user", USER_ID)])],
            ),
        )
        .await;
    assert_eq!(
        escalation_repo
            .get_user_points_decayed(GUILD_ID, USER_ID, 5, clock_ms.load(Ordering::SeqCst))
            .await
            .unwrap(),
        0
    );
    let _ = router;
}

// ============================================================================
// 2. Multi-Purpose Ticket System + Extended ModLog Routing Tests
// ============================================================================

#[tokio::test]
async fn ticket_lifecycle_defaults_custom_modal_cap_auth_transcript_and_extended_modlog_routing() {
    // Verify 12/77 log registries untouched
    assert_eq!(all_categories().len(), 12);
    assert_eq!(all_events().len(), 77);

    let db = open_memory_db();
    let app: WiredApp = build_app(db, "Kekse");
    let client = setup_client();

    app.guilds
        .upsert(GuildSettings {
            guild_id: GUILD_ID.to_string(),
            modlog_channel_id: CH_MODLOG.to_string(),
            ..Default::default()
        })
        .await
        .unwrap();

    // Initially security_log_channel_id is empty -> bot actions fall back to CH_MODLOG!
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                vec![],
                CH_GENERAL,
                "ticket",
                vec![subcmd(
                    "setup-defaults",
                    vec![
                        opt_ch("log_channel", CH_TICKET_LOG),
                        opt_ch("parent_category", CH_TICKET_CAT),
                        opt_str("staff_roles", ROLE_STAFF),
                    ],
                )],
            ),
        )
        .await;
    assert!(all_embeds(&client)
        .iter()
        .any(|(ch, emb)| ch == CH_MODLOG && emb.fields.iter().any(|f| f.value == "bot_ticket")));

    // Now set security_log_channel_id -> subsequent bot actions route to CH_SECLOG!
    let mut sec = app.security_repo.get_settings(GUILD_ID).await.unwrap();
    sec.security_log_channel_id = CH_SECLOG.to_string();
    app.security_repo.upsert_settings(sec).await.unwrap();

    let cats = app.tickets_repo.list_categories(GUILD_ID).await.unwrap();
    let slugs: Vec<&str> = cats.iter().map(|c| c.slug.as_str()).collect();
    assert!(slugs.contains(&"general-support"));
    assert!(slugs.contains(&"appeal"));
    assert!(slugs.contains(&"cs2-support"));
    assert!(slugs.contains(&"bug-report"));

    // Custom category with 6 pipe-separated questions (>5) and one >45-char label -> capped at 5 & <=45 chars
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                vec![],
                CH_GENERAL,
                "ticket",
                vec![subcmd(
                    "category-add",
                    vec![
                        opt_str("slug", "vip-help"),
                        opt_str("name", "VIP Help"),
                        opt_str("description", "Priority help"),
                        opt_str("staff_roles", ROLE_STAFF),
                        opt_ch("log_channel", CH_TICKET_LOG),
                        opt_str(
                            "questions",
                            "Q1|Q2|Q3|Q4|This label is definitely longer than forty five characters total|Q6-ignored",
                        ),
                    ],
                )],
            ),
        )
        .await;

    // Remove & re-add a temporary category
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                vec![],
                CH_GENERAL,
                "ticket",
                vec![subcmd(
                    "category-add",
                    vec![opt_str("slug", "temp"), opt_str("name", "Temp")],
                )],
            ),
        )
        .await;
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                vec![],
                CH_GENERAL,
                "ticket",
                vec![subcmd("category-remove", vec![opt_str("slug", "temp")])],
            ),
        )
        .await;
    assert!(app
        .tickets_repo
        .get_category_by_slug(GUILD_ID, "temp")
        .await
        .unwrap()
        .is_none());

    // Post panel
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                vec![],
                CH_GENERAL,
                "ticket",
                vec![subcmd("panel", vec![opt_ch("channel", CH_GENERAL)])],
            ),
        )
        .await;
    let panel_msg = client.complex_messages().pop().unwrap();
    assert_eq!(panel_msg.channel_id, CH_GENERAL);
    assert!(panel_msg.data.components.len() == 2);

    // Click open button for vip-help -> returns Modal with 5 inputs, each label <= 45 chars
    app.router
        .handle_interaction(
            client.clone(),
            Interaction {
                id: "int-open-vip".to_string(),
                token: "tok".to_string(),
                kind: InteractionType::MessageComponent,
                guild_id: GUILD_ID.to_string(),
                channel_id: CH_GENERAL.to_string(),
                member: Some(Member {
                    guild_id: GUILD_ID.to_string(),
                    permissions: Permissions::VIEW_CHANNEL,
                    user: Some(User {
                        id: USER_ID.to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                data: InteractionData::MessageComponent(MessageComponentData {
                    custom_id: format!("{TICKET_UI_PREFIX}open:vip-help"),
                    component_type: 2,
                    values: Vec::new(),
                }),
                ..Default::default()
            },
        )
        .await;
    let modal = client.responses().pop().unwrap().resp;
    assert_eq!(modal.kind, InteractionResponseType::Modal);
    let modal_data = modal.data.unwrap();
    assert_eq!(modal_data.components.len(), 5);
    for row in &modal_data.components {
        if let Component::TextInput { label, .. } = &row.components[0] {
            assert!(label.chars().count() <= 45);
        }
    }

    // Submit modal 3 times -> atomic ticket numbers #1, #2, #3 + private overwrites; 4th attempt hits 3-open cap!
    let mut opened_channels = Vec::new();
    for attempt in 1..=4 {
        if attempt <= 3 {
            app.router
                .handle_interaction(
                    client.clone(),
                    Interaction {
                        id: format!("int-sub-{attempt}"),
                        token: "tok".to_string(),
                        kind: InteractionType::ModalSubmit,
                        guild_id: GUILD_ID.to_string(),
                        channel_id: CH_GENERAL.to_string(),
                        member: Some(Member {
                            guild_id: GUILD_ID.to_string(),
                            permissions: Permissions::VIEW_CHANNEL,
                            user: Some(User {
                                id: USER_ID.to_string(),
                                ..Default::default()
                            }),
                            ..Default::default()
                        }),
                        data: InteractionData::ModalSubmit(ModalSubmitData {
                            custom_id: format!("{TICKET_MODAL_PREFIX}vip-help"),
                            components: vec![vec![ModalInputValue {
                                custom_id: "q_0".to_string(),
                                value: format!("Issue #{attempt}"),
                            }]],
                        }),
                        ..Default::default()
                    },
                )
                .await;
            let ticket_ch = client.created_channels().last().unwrap().clone();
            assert!(ticket_ch
                .permission_overwrites
                .iter()
                .any(|ow| ow.id == GUILD_ID && (ow.deny & Permissions::VIEW_CHANNEL) != 0));
            assert!(ticket_ch
                .permission_overwrites
                .iter()
                .any(|ow| ow.id == USER_ID && ow.kind == 1));
            assert!(ticket_ch
                .permission_overwrites
                .iter()
                .any(|ow| ow.id == ROLE_STAFF && ow.kind == 0));
            opened_channels.push(ticket_ch.id);
        } else {
            // 4th open request via select menu hits MAX_OPEN_TICKETS_PER_USER=3 cap
            app.router
                .handle_interaction(
                    client.clone(),
                    Interaction {
                        id: "int-open-4".to_string(),
                        token: "tok".to_string(),
                        kind: InteractionType::MessageComponent,
                        guild_id: GUILD_ID.to_string(),
                        channel_id: CH_GENERAL.to_string(),
                        member: Some(Member {
                            guild_id: GUILD_ID.to_string(),
                            permissions: Permissions::VIEW_CHANNEL,
                            user: Some(User {
                                id: USER_ID.to_string(),
                                ..Default::default()
                            }),
                            ..Default::default()
                        }),
                        data: InteractionData::MessageComponent(MessageComponentData {
                            custom_id: format!("{TICKET_UI_PREFIX}select"),
                            component_type: 3,
                            values: vec!["vip-help".to_string()],
                        }),
                        ..Default::default()
                    },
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
                .contains("maximum 3"));
        }
    }

    let t1_ch = opened_channels[0].clone();

    // Non-staff opener CANNOT claim ticket
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                USER_ID,
                Permissions::VIEW_CHANNEL,
                vec![],
                &t1_ch,
                "ticket",
                vec![subcmd("claim", vec![])],
            ),
        )
        .await;
    assert!(last_reply_text(&client).contains("Only ticket staff"));

    // Staff member CAN claim ticket
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                STAFF_ID,
                Permissions::VIEW_CHANNEL,
                vec![ROLE_STAFF],
                &t1_ch,
                "ticket",
                vec![subcmd("claim", vec![])],
            ),
        )
        .await;
    assert!(last_reply_text(&client).contains("claimed ticket **#1**"));

    // Non-opener non-staff CANNOT close claimed ticket
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                OTHER_USER_ID,
                Permissions::VIEW_CHANNEL,
                vec![],
                &t1_ch,
                "ticket",
                vec![subcmd("close", vec![])],
            ),
        )
        .await;
    assert!(last_reply_text(&client).contains(
        "Only the staff member who claimed this ticket or members with Manage Channels can close it."
    ));

    // Opener CANNOT close claimed ticket
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                USER_ID,
                Permissions::VIEW_CHANNEL,
                vec![],
                &t1_ch,
                "ticket",
                vec![subcmd("close", vec![])],
            ),
        )
        .await;
    assert!(last_reply_text(&client).contains(
        "Only the staff member who claimed this ticket or members with Manage Channels can close it."
    ));

    // Non-claimer staff CANNOT close claimed ticket (without Manage Channels)
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                OTHER_STAFF_ID,
                Permissions::VIEW_CHANNEL,
                vec![ROLE_STAFF],
                &t1_ch,
                "ticket",
                vec![subcmd("close", vec![])],
            ),
        )
        .await;
    assert!(last_reply_text(&client).contains(
        "Only the staff member who claimed this ticket or members with Manage Channels can close it."
    ));

    // Populate messages newest-first in FakeClient; close must reverse to chronological oldest-first
    let t_old = Utc.with_ymd_and_hms(2026, 12, 16, 10, 0, 0).unwrap();
    let t_new = Utc.with_ymd_and_hms(2026, 12, 16, 10, 5, 0).unwrap();
    {
        let mut st = client.state.lock().unwrap();
        st.channel_messages.insert(
            t1_ch.clone(),
            vec![
                ChannelMessageInfo {
                    id: "tm-2".to_string(),
                    channel_id: t1_ch.clone(),
                    author_id: STAFF_ID.to_string(),
                    author_username: "staff".to_string(),
                    content: "SECOND_MESSAGE".to_string(),
                    timestamp: t_new,
                    ..Default::default()
                },
                ChannelMessageInfo {
                    id: "tm-1".to_string(),
                    channel_id: t1_ch.clone(),
                    author_id: USER_ID.to_string(),
                    author_username: "opener".to_string(),
                    content: "FIRST_MESSAGE".to_string(),
                    timestamp: t_old,
                    ..Default::default()
                },
            ],
        );
    }

    // Claiming staff closes ticket -> transcript uploaded to CH_TICKET_LOG, channel deleted, bot_ticket routed to CH_SECLOG
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                STAFF_ID,
                Permissions::VIEW_CHANNEL,
                vec![ROLE_STAFF],
                &t1_ch,
                "ticket",
                vec![subcmd("close", vec![opt_str("reason", "Resolved")])],
            ),
        )
        .await;

    let atts = client.sent_attachments();
    assert_eq!(atts.len(), 1);
    assert_eq!(atts[0].channel_id, CH_TICKET_LOG);
    assert_eq!(atts[0].files.len(), 3);
    assert_eq!(atts[0].files[0].0, "ticket-1.txt");
    assert_eq!(atts[0].files[1].0, "ticket-1-simple.html");
    assert_eq!(atts[0].files[2].0, "ticket-1-rich.html");
    let transcript = String::from_utf8(atts[0].files[0].1.clone()).unwrap();
    let pos_first = transcript.find("FIRST_MESSAGE").unwrap();
    let pos_second = transcript.find("SECOND_MESSAGE").unwrap();
    assert!(pos_first < pos_second, "transcript must be chronological");
    assert!(client.deleted_channels().contains(&t1_ch));
    assert!(all_embeds(&client)
        .iter()
        .any(|(ch, emb)| ch == CH_SECLOG && emb.fields.iter().any(|f| f.value == "bot_ticket")));

    // Test graceful fallback when NO log channel is configured anywhere (no category log, no security log, no modlog)
    let t2_ch = opened_channels[1].clone();
    let mut cat = app
        .tickets_repo
        .get_category_by_slug(GUILD_ID, "vip-help")
        .await
        .unwrap()
        .unwrap();
    cat.log_channel_id.clear();
    app.tickets_repo
        .upsert_category(
            kekse_bot::store::NewTicketCategory {
                guild_id: GUILD_ID.to_string(),
                slug: cat.slug,
                name: cat.name,
                description: cat.description,
                staff_role_ids: cat.staff_role_ids,
                log_channel_id: String::new(),
                parent_category_id: cat.parent_category_id,
                questions: cat.questions,
                enabled: true,
            },
            Utc::now().timestamp_millis(),
        )
        .await
        .unwrap();
    let mut sec = app.security_repo.get_settings(GUILD_ID).await.unwrap();
    sec.security_log_channel_id.clear();
    app.security_repo.upsert_settings(sec).await.unwrap();
    app.guilds
        .upsert(GuildSettings {
            guild_id: GUILD_ID.to_string(),
            modlog_channel_id: String::new(),
            ..Default::default()
        })
        .await
        .unwrap();

    // Opener CANNOT close unclaimed ticket
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                USER_ID,
                Permissions::VIEW_CHANNEL,
                vec![],
                &t2_ch,
                "ticket",
                vec![subcmd("close", vec![])],
            ),
        )
        .await;
    assert!(last_reply_text(&client)
        .contains("Only ticket staff or members with Manage Channels can close this ticket."));
    assert!(!client.deleted_channels().contains(&t2_ch));

    // Staff member closes unclaimed ticket -> saved to DB only
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                STAFF_ID,
                Permissions::VIEW_CHANNEL,
                vec![ROLE_STAFF],
                &t2_ch,
                "ticket",
                vec![subcmd("close", vec![])],
            ),
        )
        .await;
    assert!(last_reply_text(&client).contains("saved to DB only"));
    assert!(client.deleted_channels().contains(&t2_ch));
}

#[tokio::test]
async fn ticket_close_authorization_rules() {
    let db = open_memory_db();
    let app: WiredApp = build_app(db, "Kekse");
    let client = setup_client();

    app.tickets_repo
        .upsert_category(
            kekse_bot::store::NewTicketCategory {
                guild_id: GUILD_ID.to_string(),
                slug: "support".to_string(),
                name: "Support".to_string(),
                description: "General support".to_string(),
                staff_role_ids: vec![ROLE_STAFF.to_string()],
                log_channel_id: CH_TICKET_LOG.to_string(),
                parent_category_id: CH_TICKET_CAT.to_string(),
                questions: vec![],
                enabled: true,
            },
            Utc::now().timestamp_millis(),
        )
        .await
        .unwrap();

    let open_ticket = |id: &str| {
        let router = app.router.clone();
        let client = client.clone();
        let id = id.to_string();
        async move {
            router
                .handle_interaction(
                    client.clone(),
                    Interaction {
                        id,
                        token: "tok".to_string(),
                        kind: InteractionType::MessageComponent,
                        guild_id: GUILD_ID.to_string(),
                        channel_id: CH_GENERAL.to_string(),
                        member: Some(Member {
                            guild_id: GUILD_ID.to_string(),
                            permissions: Permissions::VIEW_CHANNEL,
                            user: Some(User {
                                id: USER_ID.to_string(),
                                ..Default::default()
                            }),
                            ..Default::default()
                        }),
                        data: InteractionData::MessageComponent(MessageComponentData {
                            custom_id: format!("{TICKET_UI_PREFIX}open:support"),
                            component_type: 2,
                            values: Vec::new(),
                        }),
                        ..Default::default()
                    },
                )
                .await;
            client.created_channels().last().unwrap().id.clone()
        }
    };

    // Ticket 1: unclaimed — opener denied, category staff allowed
    let t1_ch = open_ticket("open-1").await;

    app.router
        .handle_interaction(
            client.clone(),
            slash(
                USER_ID,
                Permissions::VIEW_CHANNEL,
                vec![],
                &t1_ch,
                "ticket",
                vec![subcmd("close", vec![])],
            ),
        )
        .await;
    assert!(last_reply_text(&client)
        .contains("Only ticket staff or members with Manage Channels can close this ticket."));
    assert!(!client.deleted_channels().contains(&t1_ch));

    app.router
        .handle_interaction(
            client.clone(),
            slash(
                STAFF_ID,
                Permissions::VIEW_CHANNEL,
                vec![ROLE_STAFF],
                &t1_ch,
                "ticket",
                vec![subcmd("close", vec![])],
            ),
        )
        .await;
    assert!(client.deleted_channels().contains(&t1_ch));

    // Ticket 2: claimed by STAFF_ID — opener and non-claimer staff denied, claimer allowed
    let t2_ch = open_ticket("open-2").await;

    app.router
        .handle_interaction(
            client.clone(),
            slash(
                STAFF_ID,
                Permissions::VIEW_CHANNEL,
                vec![ROLE_STAFF],
                &t2_ch,
                "ticket",
                vec![subcmd("claim", vec![])],
            ),
        )
        .await;
    assert!(last_reply_text(&client).contains("claimed ticket"));

    for (caller_id, roles) in [(USER_ID, vec![]), (OTHER_STAFF_ID, vec![ROLE_STAFF])] {
        app.router
            .handle_interaction(
                client.clone(),
                slash(
                    caller_id,
                    Permissions::VIEW_CHANNEL,
                    roles,
                    &t2_ch,
                    "ticket",
                    vec![subcmd("close", vec![])],
                ),
            )
            .await;
        assert!(last_reply_text(&client).contains(
            "Only the staff member who claimed this ticket or members with Manage Channels can close it."
        ));
        assert!(!client.deleted_channels().contains(&t2_ch));
    }

    app.router
        .handle_interaction(
            client.clone(),
            slash(
                STAFF_ID,
                Permissions::VIEW_CHANNEL,
                vec![ROLE_STAFF],
                &t2_ch,
                "ticket",
                vec![subcmd("close", vec![])],
            ),
        )
        .await;
    assert!(client.deleted_channels().contains(&t2_ch));

    // Ticket 3: claimed by STAFF_ID — member with MANAGE_CHANNELS (even without staff role) allowed
    let t3_ch = open_ticket("open-3").await;

    app.router
        .handle_interaction(
            client.clone(),
            slash(
                STAFF_ID,
                Permissions::VIEW_CHANNEL,
                vec![ROLE_STAFF],
                &t3_ch,
                "ticket",
                vec![subcmd("claim", vec![])],
            ),
        )
        .await;

    app.router
        .handle_interaction(
            client.clone(),
            slash(
                MOD_ID,
                Permissions::MANAGE_CHANNELS,
                vec![],
                &t3_ch,
                "ticket",
                vec![subcmd("close", vec![])],
            ),
        )
        .await;
    assert!(client.deleted_channels().contains(&t3_ch));
}

#[tokio::test]
async fn close_ticket_uploads_txt_simple_and_rich_html_transcripts() {
    let db = open_memory_db();
    let app: WiredApp = build_app(db, "Kekse");
    let client = setup_client();

    app.tickets_repo
        .upsert_category(
            kekse_bot::store::NewTicketCategory {
                guild_id: GUILD_ID.to_string(),
                slug: "support".to_string(),
                name: "Support".to_string(),
                description: "General support".to_string(),
                staff_role_ids: vec![ROLE_STAFF.to_string()],
                log_channel_id: CH_TICKET_LOG.to_string(),
                parent_category_id: CH_TICKET_CAT.to_string(),
                questions: vec!["Summary".to_string()],
                enabled: true,
            },
            Utc::now().timestamp_millis(),
        )
        .await
        .unwrap();

    // Open ticket #1 via modal submission so form answers are recorded too.
    app.router
        .handle_interaction(
            client.clone(),
            Interaction {
                id: "int-html-open".to_string(),
                token: "tok".to_string(),
                kind: InteractionType::ModalSubmit,
                guild_id: GUILD_ID.to_string(),
                channel_id: CH_GENERAL.to_string(),
                member: Some(Member {
                    guild_id: GUILD_ID.to_string(),
                    permissions: Permissions::VIEW_CHANNEL,
                    user: Some(User {
                        id: USER_ID.to_string(),
                        username: "alice_user".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                data: InteractionData::ModalSubmit(ModalSubmitData {
                    custom_id: format!("{TICKET_MODAL_PREFIX}support"),
                    components: vec![vec![ModalInputValue {
                        custom_id: "q_0".to_string(),
                        value: "Cannot connect to server".to_string(),
                    }]],
                }),
                ..Default::default()
            },
        )
        .await;
    let ticket_ch = client.created_channels().last().unwrap().id.clone();

    // Claim ticket #1 as STAFF_ID.
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                STAFF_ID,
                Permissions::VIEW_CHANNEL,
                vec![ROLE_STAFF],
                &ticket_ch,
                "ticket",
                vec![subcmd("claim", vec![])],
            ),
        )
        .await;
    assert!(last_reply_text(&client).contains("claimed ticket **#1**"));

    let t1 = Utc.with_ymd_and_hms(2026, 12, 20, 12, 0, 0).unwrap();
    let t2 = Utc.with_ymd_and_hms(2026, 12, 20, 12, 1, 0).unwrap();
    let t3 = Utc.with_ymd_and_hms(2026, 12, 20, 12, 2, 0).unwrap();

    // Seed GuildMemberProfile for opener & claimer; leave OTHER_USER_ID missing (returns Err) to test fallback.
    // Also seed OTHER_STAFF_ID with explicit Err and role_ids in member_roles to verify role fallback.
    {
        let mut st = client.state.lock().unwrap();
        st.member_profiles.insert(
            (GUILD_ID.to_string(), USER_ID.to_string()),
            Ok(GuildMemberProfile {
                user_id: USER_ID.to_string(),
                username: "alice_user".to_string(),
                global_name: "Alice Global".to_string(),
                nickname: "AliceNick".to_string(),
                avatar_url: "https://cdn.discordapp.com/avatars/alice/hash.png".to_string(),
                is_bot: false,
                role_ids: vec![ROLE_JAIL.to_string()],
            }),
        );
        st.member_profiles.insert(
            (GUILD_ID.to_string(), STAFF_ID.to_string()),
            Ok(GuildMemberProfile {
                user_id: STAFF_ID.to_string(),
                username: "bob_staff".to_string(),
                global_name: "Bob Global".to_string(),
                nickname: "BobHelper".to_string(),
                avatar_url: "https://cdn.discordapp.com/avatars/bob/hash.png".to_string(),
                is_bot: false,
                role_ids: vec![ROLE_STAFF.to_string()],
            }),
        );
        st.member_profiles.insert(
            (GUILD_ID.to_string(), OTHER_USER_ID.to_string()),
            Err(kekse_bot::bot::DiscordError::NotFound {
                code: 10007,
                message: "Unknown Member".to_string(),
            }),
        );
        st.member_profiles.insert(
            (GUILD_ID.to_string(), OTHER_STAFF_ID.to_string()),
            Err(kekse_bot::bot::DiscordError::Api(
                "profile unavailable".to_string(),
            )),
        );

        // Messages newest-first (FakeClient contract).
        st.channel_messages.insert(
            ticket_ch.clone(),
            vec![
                ChannelMessageInfo {
                    id: "m-3".to_string(),
                    channel_id: ticket_ch.clone(),
                    author_id: OTHER_USER_ID.to_string(),
                    author_username: "ghost_other".to_string(),
                    author_global_name: "Ghost Global".to_string(),
                    author_avatar_url: "https://cdn.discordapp.com/avatars/ghost/hash.png"
                        .to_string(),
                    content: "Hello from departed user".to_string(),
                    timestamp: t3,
                    ..Default::default()
                },
                ChannelMessageInfo {
                    id: "m-2".to_string(),
                    channel_id: ticket_ch.clone(),
                    author_id: STAFF_ID.to_string(),
                    author_username: "bob_staff".to_string(),
                    content: "Checking your connection logs now".to_string(),
                    timestamp: t2,
                    ..Default::default()
                },
                ChannelMessageInfo {
                    id: "m-1".to_string(),
                    channel_id: ticket_ch.clone(),
                    author_id: USER_ID.to_string(),
                    author_username: "alice_user".to_string(),
                    content: "Please help me connect".to_string(),
                    timestamp: t1,
                    ..Default::default()
                },
            ],
        );
    }

    // Close ticket #1 as claiming staff.
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                STAFF_ID,
                Permissions::VIEW_CHANNEL,
                vec![ROLE_STAFF],
                &ticket_ch,
                "ticket",
                vec![subcmd("close", vec![opt_str("reason", "All fixed")])],
            ),
        )
        .await;

    let uploads = client.sent_attachments();
    assert_eq!(
        uploads.len(),
        1,
        "expected one multi-attachment upload message"
    );
    assert_eq!(uploads[0].channel_id, CH_TICKET_LOG);
    let filenames: Vec<&str> = uploads[0]
        .files
        .iter()
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(
        filenames,
        vec!["ticket-1.txt", "ticket-1-simple.html", "ticket-1-rich.html",]
    );

    let txt = String::from_utf8(uploads[0].files[0].1.clone()).unwrap();
    let simple = String::from_utf8(uploads[0].files[1].1.clone()).unwrap();
    let rich = String::from_utf8(uploads[0].files[2].1.clone()).unwrap();

    assert!(txt.contains("Please help me connect"));
    assert!(txt.contains("Checking your connection logs now"));
    assert!(txt.contains("Hello from departed user"));

    for (label, html) in [("simple", &simple), ("rich", &rich)] {
        assert!(html.contains("Opener"), "{label} missing Opener label");
        assert!(
            html.contains("Claimed Staff"),
            "{label} missing Claimed Staff label"
        );
        assert!(html.contains("Other"), "{label} missing Other label");
        assert!(
            html.contains("alice_user"),
            "{label} missing opener username"
        );
        assert!(
            html.contains("AliceNick"),
            "{label} missing opener nickname"
        );
        assert!(
            html.contains("bob_staff"),
            "{label} missing claimer username"
        );
        assert!(
            html.contains("BobHelper"),
            "{label} missing claimer nickname"
        );
        assert!(
            html.contains("Support Staff"),
            "{label} missing staff role name"
        );
        assert!(html.contains("Jailed"), "{label} missing opener role name");
        assert!(
            html.contains("https://cdn.discordapp.com/avatars/alice/hash.png"),
            "{label} missing opener avatar URL"
        );
        assert!(
            html.contains("https://cdn.discordapp.com/avatars/bob/hash.png"),
            "{label} missing claimer avatar URL"
        );
        assert!(
            html.contains("ghost_other"),
            "{label} missing fallback username for departed user"
        );
        assert!(
            html.contains("https://cdn.discordapp.com/avatars/ghost/hash.png"),
            "{label} missing fallback avatar URL for departed user"
        );
        assert!(
            html.contains("Please help me connect"),
            "{label} missing opener message"
        );
        assert!(
            html.contains("Checking your connection logs now"),
            "{label} missing claimer message"
        );
        assert!(
            html.contains("Hello from departed user"),
            "{label} missing other user message"
        );
    }

    assert!(client.deleted_channels().contains(&ticket_ch));
}
