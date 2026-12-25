mod common;

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use chrono::{Duration as ChronoDuration, TimeZone, Utc};
use common::{open_memory_db, FakeClient};
use kekse_bot::bot::{
    ApiQueue, ApplicationCommandData, AttachmentInfo, ChannelInfo, ChannelType, CommandOption,
    CommandOptionValue, DiscordClient, Embed, GuildMemberAdd, GuildMessageEvent,
    GuildMessageUpdateEvent, GuildRoleDetails, Interaction, InteractionData,
    InteractionResponseType, InteractionType, Member, MessageComponentData, ModalInputValue,
    ModalSubmitData, PermissionOverwriteData, Permissions, User,
};
use kekse_bot::logging::LoggingService;
use kekse_bot::quarantine::QuarantineService;
use kekse_bot::security::{SecurityService, SECURITY_MODAL_PREFIX, SECURITY_UI_PREFIX};
use kekse_bot::store::{
    BypassScope, BypassTargetKind, GuildRepo, GuildSettings, LogRepo, RuleRepo, SecurityRepo,
    WarningRepo, DEFAULT_ALLOWED_EXTENSIONS,
};
use kekse_bot::{build_app, WiredApp};

const GUILD_ID: &str = "100000000000000001";
const OWNER_ID: &str = "100000000000000002";
const BOT_ID: &str = "100000000000000003";
const ADMIN_ID: &str = "100000000000000004";
const MOD_ID: &str = "100000000000000005";
const USER_ID: &str = "100000000000000006";
const HIGH_USER_ID: &str = "100000000000000007";
const GENERAL_CH: &str = "200000000000000001";
const LOG_CH: &str = "200000000000000002";
const SEC_LOG_CH: &str = "200000000000000003";

fn setup_client() -> Arc<FakeClient> {
    let client = Arc::new(FakeClient::new(BOT_ID));
    {
        let mut st = client.state.lock().unwrap();
        st.guild_names
            .insert(GUILD_ID.to_string(), "Security Guild".to_string());
        st.guild_owners
            .insert(GUILD_ID.to_string(), OWNER_ID.to_string());
        st.channel_names
            .insert(GENERAL_CH.to_string(), "general".to_string());
        st.channel_names
            .insert(LOG_CH.to_string(), "mod-log".to_string());
        st.channel_names
            .insert(SEC_LOG_CH.to_string(), "security-log".to_string());

        st.member_positions
            .insert((GUILD_ID.to_string(), BOT_ID.to_string()), Ok((50, true)));
        st.member_positions
            .insert((GUILD_ID.to_string(), ADMIN_ID.to_string()), Ok((40, true)));
        st.member_positions
            .insert((GUILD_ID.to_string(), MOD_ID.to_string()), Ok((20, false)));
        st.member_positions
            .insert((GUILD_ID.to_string(), USER_ID.to_string()), Ok((5, false)));
        st.member_positions.insert(
            (GUILD_ID.to_string(), HIGH_USER_ID.to_string()),
            Ok((60, false)),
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
            (GUILD_ID.to_string(), MOD_ID.to_string()),
            Ok(Permissions::MANAGE_GUILD | Permissions::MODERATE_MEMBERS),
        );
        st.member_permissions.insert(
            (GUILD_ID.to_string(), USER_ID.to_string()),
            Ok(Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES),
        );

        st.channels.insert(
            GUILD_ID.to_string(),
            vec![
                ChannelInfo {
                    id: GENERAL_CH.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "general".to_string(),
                    kind: ChannelType::GuildText,
                    position: 0,
                    ..Default::default()
                },
                ChannelInfo {
                    id: LOG_CH.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "mod-log".to_string(),
                    kind: ChannelType::GuildText,
                    position: 1,
                    ..Default::default()
                },
            ],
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
                    id: "300000000000000001".to_string(),
                    name: "Trusted".to_string(),
                    position: 10,
                    ..Default::default()
                },
            ],
        );
    }
    client
}

fn slash(invoker_id: &str, perms: u64, cmd_name: &str, options: Vec<CommandOption>) -> Interaction {
    Interaction {
        id: "int-cmd".to_string(),
        token: "tok".to_string(),
        kind: InteractionType::ApplicationCommand,
        guild_id: GUILD_ID.to_string(),
        channel_id: GENERAL_CH.to_string(),
        member: Some(Member {
            guild_id: GUILD_ID.to_string(),
            permissions: perms,
            user: Some(User {
                id: invoker_id.to_string(),
                username: format!("user-{invoker_id}"),
                ..Default::default()
            }),
            ..Default::default()
        }),
        user: None,
        message: None,
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            id: "cmd".to_string(),
            name: cmd_name.to_string(),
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

fn subgrp(name: &str, sub: CommandOption) -> CommandOption {
    CommandOption {
        name: name.to_string(),
        value: CommandOptionValue::SubCommandGroup(vec![sub]),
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

fn component_click(invoker_id: &str, perms: u64, custom_id: &str) -> Interaction {
    Interaction {
        id: "int-comp".to_string(),
        token: "tok".to_string(),
        kind: InteractionType::MessageComponent,
        guild_id: GUILD_ID.to_string(),
        channel_id: GENERAL_CH.to_string(),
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

fn modal_submit(
    invoker_id: &str,
    perms: u64,
    custom_id: &str,
    field_id: &str,
    value: &str,
) -> Interaction {
    Interaction {
        id: "int-modal".to_string(),
        token: "tok".to_string(),
        kind: InteractionType::ModalSubmit,
        guild_id: GUILD_ID.to_string(),
        channel_id: GENERAL_CH.to_string(),
        member: Some(Member {
            guild_id: GUILD_ID.to_string(),
            permissions: perms,
            user: Some(User {
                id: invoker_id.to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        data: InteractionData::ModalSubmit(ModalSubmitData {
            custom_id: custom_id.to_string(),
            components: vec![vec![ModalInputValue {
                custom_id: field_id.to_string(),
                value: value.to_string(),
            }]],
        }),
        ..Default::default()
    }
}

fn msg_event(id: &str, ch_id: &str, author_id: &str, content: &str) -> GuildMessageEvent {
    GuildMessageEvent {
        id: id.to_string(),
        guild_id: GUILD_ID.to_string(),
        channel_id: ch_id.to_string(),
        author_id: author_id.to_string(),
        author_username: "tester".to_string(),
        author_bot: false,
        webhook_id: None,
        member_roles: Vec::new(),
        content: content.to_string(),
        attachments: Vec::new(),
        mention_everyone: false,
        created_at: Utc::now(),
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

fn last_response_text(client: &FakeClient) -> String {
    let resp = client.responses().pop().expect("expected response");
    if let Some(d) = resp.resp.data {
        if !d.content.is_empty() {
            return d.content;
        }
        if let Some(emb) = d.embeds.first() {
            return format!("{} | {}", emb.title, emb.description);
        }
    }
    String::new()
}

async fn setup_app_with_logs() -> (WiredApp, Arc<FakeClient>) {
    let db = open_memory_db();
    let app = build_app(db, "Kekse");
    let client = setup_client();
    app.guilds
        .upsert(GuildSettings {
            guild_id: GUILD_ID.to_string(),
            modlog_channel_id: LOG_CH.to_string(),
            ..Default::default()
        })
        .await
        .unwrap();
    let mut sec = app.security_repo.get_settings(GUILD_ID).await.unwrap();
    sec.security_log_channel_id = SEC_LOG_CH.to_string();
    app.security_repo.upsert_settings(sec).await.unwrap();
    (app, client)
}

fn snowflake_for_timestamp(dt: chrono::DateTime<Utc>) -> String {
    let ms = u64::try_from(dt.timestamp_millis() - 1_420_070_400_000).unwrap_or(1);
    (ms << 22).to_string()
}

// ============================================================================
// 1. Honeypot Tests
// ============================================================================

#[tokio::test]
async fn honeypot_auto_creates_channel_and_reuses_existing_and_validates_rule_ban() {
    let (app, client) = setup_app_with_logs().await;

    // Missing rule rejection for action=rule_ban
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "security",
                vec![subgrp(
                    "honeypot",
                    subcmd(
                        "enable",
                        vec![opt_str("action", "rule_ban"), opt_int("rule_number", 99)],
                    ),
                )],
            ),
        )
        .await;
    assert!(last_response_text(&client).contains("Rule #99 does not exist"));
    assert!(
        !app.security_repo
            .get_settings(GUILD_ID)
            .await
            .unwrap()
            .honeypot_enabled
    );

    // Enable without channel -> auto-creates #honeypot
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "security",
                vec![subgrp(
                    "honeypot",
                    subcmd("enable", vec![opt_str("action", "kick")]),
                )],
            ),
        )
        .await;
    let created = client.created_channels();
    assert_eq!(created.len(), 1);
    assert_eq!(created[0].name, "honeypot");
    let hp_id = created[0].id.clone();

    let sec = app.security_repo.get_settings(GUILD_ID).await.unwrap();
    assert!(sec.honeypot_enabled);
    assert_eq!(sec.honeypot_channel_id, hp_id);
    assert_eq!(sec.honeypot_action, "kick");

    // Disable & re-enable after clearing channel_id -> selects existing #honeypot without creating duplicate
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "security",
                vec![subgrp("honeypot", subcmd("disable", vec![]))],
            ),
        )
        .await;
    let mut s = app.security_repo.get_settings(GUILD_ID).await.unwrap();
    s.honeypot_channel_id.clear();
    app.security_repo.upsert_settings(s).await.unwrap();

    app.rules
        .set(GUILD_ID, 3, "Honeypot spam trap")
        .await
        .unwrap();
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "security",
                vec![subgrp(
                    "honeypot",
                    subcmd(
                        "enable",
                        vec![
                            opt_str("action", "rule_ban"),
                            opt_int("rule_number", 3),
                            opt_int("delete_days", 2),
                        ],
                    ),
                )],
            ),
        )
        .await;
    assert_eq!(client.created_channels().len(), 1);
    let sec = app.security_repo.get_settings(GUILD_ID).await.unwrap();
    assert_eq!(sec.honeypot_channel_id, hp_id);
    assert_eq!(sec.honeypot_action, "rule_ban");
    assert_eq!(sec.honeypot_rule_number, Some(3));
    assert_eq!(sec.honeypot_delete_days, 2);

    // Also allow explicit channel selection
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "security",
                vec![subgrp(
                    "honeypot",
                    subcmd(
                        "enable",
                        vec![
                            opt_str("action", "quarantine"),
                            opt_ch("channel", GENERAL_CH),
                        ],
                    ),
                )],
            ),
        )
        .await;
    let sec = app.security_repo.get_settings(GUILD_ID).await.unwrap();
    assert_eq!(sec.honeypot_channel_id, GENERAL_CH);
}

#[tokio::test]
async fn honeypot_enforces_kick_rule_ban_quarantine_update_hierarchy_bypass_and_modlog() {
    let (app, client) = setup_app_with_logs().await;
    app.rules.set(GUILD_ID, 1, "No spam bots").await.unwrap();

    // Create #honeypot via enable (kick)
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "security",
                vec![subgrp(
                    "honeypot",
                    subcmd("enable", vec![opt_str("action", "kick")]),
                )],
            ),
        )
        .await;
    let hp_id = app
        .security_repo
        .get_settings(GUILD_ID)
        .await
        .unwrap()
        .honeypot_channel_id;

    // 1. Bypassed user is ignored
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                "bypass",
                vec![subcmd(
                    "add",
                    vec![opt_str("scope", "honeypot"), opt_user("user", USER_ID)],
                )],
            ),
        )
        .await;
    app.router
        .handle_message_create(
            client.clone(),
            msg_event("msg-bypass", &hp_id, USER_ID, "hello"),
        )
        .await;
    assert!(client.deleted_messages().is_empty());
    assert!(client.kicks().is_empty());

    // Remove bypass
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                "bypass",
                vec![subcmd(
                    "remove",
                    vec![opt_str("scope", "honeypot"), opt_user("user", USER_ID)],
                )],
            ),
        )
        .await;

    // 2. Kick on message_create + bot_honeypot ModLog
    app.router
        .handle_message_create(
            client.clone(),
            msg_event("msg-kick", &hp_id, USER_ID, "free nitro"),
        )
        .await;
    assert_eq!(client.deleted_messages().len(), 1);
    assert_eq!(client.deleted_messages()[0].message_id, "msg-kick");
    assert_eq!(client.kicks().len(), 1);
    assert_eq!(client.kicks()[0].user_id, USER_ID);
    assert!(all_embeds(&client)
        .iter()
        .any(|(ch, emb)| ch == SEC_LOG_CH && emb.fields.iter().any(|f| f.value == "bot_honeypot")));

    // 3. RuleBan on message_update
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "security",
                vec![subgrp(
                    "honeypot",
                    subcmd(
                        "enable",
                        vec![
                            opt_str("action", "rule_ban"),
                            opt_int("rule_number", 1),
                            opt_int("delete_days", 3),
                        ],
                    ),
                )],
            ),
        )
        .await;
    app.router
        .handle_message_update(
            client.clone(),
            GuildMessageUpdateEvent {
                id: "msg-upd".to_string(),
                guild_id: GUILD_ID.to_string(),
                channel_id: hp_id.clone(),
                author_id: USER_ID.to_string(),
                content: Some("edited bait".to_string()),
                ..Default::default()
            },
        )
        .await;
    assert!(client
        .deleted_messages()
        .iter()
        .any(|d| d.message_id == "msg-upd"));
    let bans = client.bans();
    assert_eq!(bans.len(), 1);
    assert_eq!(bans[0].user_id, USER_ID);
    assert_eq!(bans[0].delete_message_days, 3);
    assert!(bans[0].reason.contains("No spam bots"));

    // 4. Hierarchy failure logs bot_hierarchy_error safely without banning/kicking
    app.router
        .handle_message_create(
            client.clone(),
            msg_event("msg-high", &hp_id, HIGH_USER_ID, "oops"),
        )
        .await;
    assert!(client
        .deleted_messages()
        .iter()
        .any(|d| d.message_id == "msg-high"));
    assert_eq!(client.bans().len(), 1);
    assert!(all_embeds(&client)
        .iter()
        .any(|(_, emb)| emb.fields.iter().any(|f| f.value == "bot_hierarchy_error")));

    // 5. Quarantine action
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "security",
                vec![subgrp(
                    "honeypot",
                    subcmd("enable", vec![opt_str("action", "quarantine")]),
                )],
            ),
        )
        .await;
    app.router
        .handle_message_create(
            client.clone(),
            msg_event("msg-quar", &hp_id, USER_ID, "trap"),
        )
        .await;
    let restricted = app
        .security_repo
        .get_restricted(GUILD_ID, USER_ID, "quarantine")
        .await
        .unwrap();
    assert!(restricted.is_some());
}

// ============================================================================
// 2. Phishing & Masked Link Filter Tests
// ============================================================================

#[tokio::test]
async fn link_filter_blocks_phishing_masked_homograph_double_ext_and_respects_custom_lists_and_bypass(
) {
    let (app, client) = setup_app_with_logs().await;

    // Enable link filter with delete_warn
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                "security",
                vec![subgrp(
                    "link-filter",
                    subcmd(
                        "config",
                        vec![
                            opt_bool("enabled", true),
                            opt_bool("phishing", true),
                            opt_bool("masked_links", true),
                            opt_bool("malicious_urls", true),
                            opt_str("action", "delete_warn"),
                        ],
                    ),
                )],
            ),
        )
        .await;

    let bad_messages = [
        ("m1", "Claim free Nitro at https://discord-nitro.com/claim"),
        ("m2", "Steam trade: https://steamcommunity.ru/id/fake"),
        ("m3", "Typosquat: https://dlscord.com/login"),
        ("m4", "Punycode: https://xn--d1acpjx3f.xn--p1ai/gift"),
        ("m5", "Homograph: https://d\u{0456}scord.com/nitro"), // Cyrillic і
        ("m6", "Zero-width: https://d\u{200b}lscord.com/gift"),
        (
            "m7",
            "Masked mismatch: [discord.com](https://evil.com/steal)",
        ),
        (
            "m8",
            "Masked angle brackets: [discord.com](<https://evil.com/steal>)",
        ),
        (
            "m9",
            "Lookalike subdomain: [discord.com](https://discord.com.evil.com/auth)",
        ),
        (
            "m10",
            "Multi-part TLD mismatch: [shop.co.uk](https://evil.co.uk/pay)",
        ),
        (
            "m11",
            "Turkish TLD mismatch: [bank.com.tr](https://phish.com.tr/login)",
        ),
        (
            "m12",
            "Malicious double ext: https://cdn.example.org/drop/archive.7z.exe",
        ),
        ("m13", "Scr URL: https://files.example.org/invoice.scr"),
        ("m14", "Bat URL: https://files.example.org/run.bat"),
        (
            "m15",
            "Trap double ext: https://files.example.org/photo.exe.png",
        ),
    ];

    for (mid, content) in bad_messages {
        app.router
            .handle_message_create(client.clone(), msg_event(mid, GENERAL_CH, USER_ID, content))
            .await;
        assert!(
            client
                .deleted_messages()
                .iter()
                .any(|d| d.message_id == mid),
            "expected link filter to delete message {mid}: {content}"
        );
    }

    // Legitimate subdomain & multi-part TLD match must NOT be deleted
    let good_messages = [
        (
            "ok1",
            "Support: [discord.com](https://support.discord.com/hc)",
        ),
        (
            "ok2",
            "UK site: [portal.co.uk](https://shop.portal.co.uk/home)",
        ),
        (
            "ok3",
            "TR site: [portal.com.tr](https://cdn.portal.com.tr/docs)",
        ),
        (
            "ok4",
            "Normal image link: https://cdn.example.org/image.png",
        ),
    ];
    let deleted_before = client.deleted_messages().len();
    for (mid, content) in good_messages {
        app.router
            .handle_message_create(client.clone(), msg_event(mid, GENERAL_CH, USER_ID, content))
            .await;
    }
    assert_eq!(client.deleted_messages().len(), deleted_before);

    // Custom block & allow domain lists
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                "security",
                vec![subgrp(
                    "link-filter",
                    subcmd("block-domain", vec![opt_str("domain", "badvendor.net")]),
                )],
            ),
        )
        .await;
    app.router
        .handle_message_create(
            client.clone(),
            msg_event(
                "m-custom-blk",
                GENERAL_CH,
                USER_ID,
                "Visit https://sub.badvendor.net/x",
            ),
        )
        .await;
    assert!(client
        .deleted_messages()
        .iter()
        .any(|d| d.message_id == "m-custom-blk"));

    app.router
        .handle_interaction(
            client.clone(),
            slash(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                "security",
                vec![subgrp(
                    "link-filter",
                    subcmd("allow-domain", vec![opt_str("domain", "badvendor.net")]),
                )],
            ),
        )
        .await;
    let deleted_before = client.deleted_messages().len();
    app.router
        .handle_message_create(
            client.clone(),
            msg_event(
                "m-custom-allow",
                GENERAL_CH,
                USER_ID,
                "Visit https://sub.badvendor.net/x",
            ),
        )
        .await;
    assert_eq!(client.deleted_messages().len(), deleted_before);

    // message_update edit inspection
    app.router
        .handle_message_update(
            client.clone(),
            GuildMessageUpdateEvent {
                id: "m-edit-bad".to_string(),
                guild_id: GUILD_ID.to_string(),
                channel_id: GENERAL_CH.to_string(),
                author_id: USER_ID.to_string(),
                content: Some("Edited in: https://dlscord.com/free".to_string()),
                ..Default::default()
            },
        )
        .await;
    assert!(client
        .deleted_messages()
        .iter()
        .any(|d| d.message_id == "m-edit-bad"));

    // Bypass exemption on channel
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                "bypass",
                vec![subcmd(
                    "add",
                    vec![
                        opt_str("scope", "link_filter"),
                        opt_ch("channel", GENERAL_CH),
                    ],
                )],
            ),
        )
        .await;
    let deleted_before = client.deleted_messages().len();
    app.router
        .handle_message_create(
            client.clone(),
            msg_event(
                "m-bypassed",
                GENERAL_CH,
                USER_ID,
                "https://discord-nitro.com/claim",
            ),
        )
        .await;
    assert_eq!(client.deleted_messages().len(), deleted_before);
    assert!(all_embeds(&client).iter().any(
        |(ch, emb)| ch == SEC_LOG_CH && emb.fields.iter().any(|f| f.value == "bot_link_filter")
    ));
}

// ============================================================================
// 3. File Extension Allowlist + Panel UI + Pipeline Short-Circuit Tests
// ============================================================================

#[tokio::test]
async fn file_filter_defaults_ui_modal_validation_bypass_and_pipeline_order() {
    let (app, client) = setup_app_with_logs().await;

    // Check default allowlist
    let defaults = app.security_repo.get_settings(GUILD_ID).await.unwrap();
    assert_eq!(
        defaults.allowed_extensions,
        DEFAULT_ALLOWED_EXTENSIONS
            .iter()
            .map(|s| (*s).to_string())
            .collect::<Vec<_>>()
    );

    // Open /security panel and toggle file filter ON via UI button
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                "security",
                vec![subcmd("panel", vec![])],
            ),
        )
        .await;
    let panel_resp = client.responses().pop().unwrap();
    assert_eq!(
        panel_resp.resp.kind,
        InteractionResponseType::ChannelMessageWithSource
    );

    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{SECURITY_UI_PREFIX}toggle_file"),
            ),
        )
        .await;
    assert!(
        app.security_repo
            .get_settings(GUILD_ID)
            .await
            .unwrap()
            .file_filter_enabled
    );

    // Allowed extensions pass
    for (idx, ext) in [".png", ".jpg", ".jpeg", ".webp", ".gif"]
        .iter()
        .enumerate()
    {
        let mut ev = msg_event(&format!("ok-f-{idx}"), GENERAL_CH, USER_ID, "");
        ev.attachments.push(AttachmentInfo {
            id: format!("a-{idx}"),
            filename: format!("photo{ext}"),
            ..Default::default()
        });
        app.router.handle_message_create(client.clone(), ev).await;
    }
    assert!(client.deleted_messages().is_empty());

    // Blocked extensions: .exe, .zip, .txt, .png.exe, .exe.png, no-extension
    for (idx, fname) in [
        "malware.exe",
        "bundle.zip",
        "notes.txt",
        "fake.png.exe",
        "trap.exe.png",
        "Makefile",
    ]
    .iter()
    .enumerate()
    {
        let mid = format!("bad-f-{idx}");
        let mut ev = msg_event(&mid, GENERAL_CH, USER_ID, "");
        ev.attachments.push(AttachmentInfo {
            id: format!("b-{idx}"),
            filename: (*fname).to_string(),
            ..Default::default()
        });
        app.router.handle_message_create(client.clone(), ev).await;
        assert!(
            client
                .deleted_messages()
                .iter()
                .any(|d| d.message_id == mid),
            "expected file {fname} to be blocked"
        );
    }

    // Open modal & validate invalid extension input vs valid modal submit
    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{SECURITY_UI_PREFIX}file_exts_modal"),
            ),
        )
        .await;
    let modal_resp = client.responses().pop().unwrap();
    assert_eq!(modal_resp.resp.kind, InteractionResponseType::Modal);

    // Invalid modal input (path traversal)
    app.router
        .handle_interaction(
            client.clone(),
            modal_submit(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{SECURITY_MODAL_PREFIX}file_exts"),
                "extensions",
                "../exe",
            ),
        )
        .await;
    assert!(last_response_text(&client).contains("invalid path"));

    // Valid modal input adds .pdf
    app.router
        .handle_interaction(
            client.clone(),
            modal_submit(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{SECURITY_MODAL_PREFIX}file_exts"),
                "extensions",
                "png, .PDF",
            ),
        )
        .await;
    let sec = app.security_repo.get_settings(GUILD_ID).await.unwrap();
    assert_eq!(sec.allowed_extensions, vec![".png", ".pdf"]);

    // Now .pdf is allowed, .jpg is blocked until /security file-filter allow-ext / remove-ext
    let mut pdf_ev = msg_event("ok-pdf", GENERAL_CH, USER_ID, "");
    pdf_ev.attachments.push(AttachmentInfo {
        id: "apdf".to_string(),
        filename: "manual.pdf".to_string(),
        ..Default::default()
    });
    let del_before = client.deleted_messages().len();
    app.router
        .handle_message_create(client.clone(), pdf_ev)
        .await;
    assert_eq!(client.deleted_messages().len(), del_before);

    app.router
        .handle_interaction(
            client.clone(),
            slash(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                "security",
                vec![subgrp(
                    "file-filter",
                    subcmd("remove-ext", vec![opt_str("extension", "pdf")]),
                )],
            ),
        )
        .await;
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                "security",
                vec![subgrp(
                    "file-filter",
                    subcmd("allow-ext", vec![opt_str("extension", ".webp")]),
                )],
            ),
        )
        .await;
    let sec = app.security_repo.get_settings(GUILD_ID).await.unwrap();
    assert_eq!(sec.allowed_extensions, vec![".png", ".webp"]);

    // Pipeline order: FileFilter short-circuits before LinkFilter on message_create
    let mut s = app.security_repo.get_settings(GUILD_ID).await.unwrap();
    s.link_filter_enabled = true;
    app.security_repo.upsert_settings(s).await.unwrap();

    let embeds_before = all_embeds(&client).len();
    let mut combo_ev = msg_event(
        "combo-1",
        GENERAL_CH,
        USER_ID,
        "https://discord-nitro.com/free",
    );
    combo_ev.attachments.push(AttachmentInfo {
        id: "bad-att".to_string(),
        filename: "bad.exe".to_string(),
        ..Default::default()
    });
    app.router
        .handle_message_create(client.clone(), combo_ev)
        .await;
    let embeds_after = all_embeds(&client);
    let new_embeds = &embeds_after[embeds_before..];
    assert!(new_embeds
        .iter()
        .any(|(_, emb)| emb.fields.iter().any(|f| f.value == "bot_file_filter")));
    assert!(!new_embeds
        .iter()
        .any(|(_, emb)| emb.fields.iter().any(|f| f.value == "bot_link_filter")));

    // Role bypass exemption
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                "bypass",
                vec![subcmd(
                    "add",
                    vec![opt_str("scope", "file_filter"), opt_str("role", "Trusted")],
                )],
            ),
        )
        .await;
    let mut bypassed_ev = msg_event("file-bypassed", GENERAL_CH, USER_ID, "");
    bypassed_ev.member_roles = vec!["300000000000000001".to_string()];
    bypassed_ev.attachments.push(AttachmentInfo {
        id: "b-att".to_string(),
        filename: "installer.exe".to_string(),
        ..Default::default()
    });
    let del_before = client.deleted_messages().len();
    app.router
        .handle_message_create(client.clone(), bypassed_ev)
        .await;
    assert_eq!(client.deleted_messages().len(), del_before);
}

// ============================================================================
// 4. Anti-Raid + Lockdown/Unlock + Central Bypass Permission Tests
// ============================================================================

#[tokio::test]
async fn antiraid_default_off_account_age_join_rate_lockdown_unlock_and_bypass_perms() {
    let db = open_memory_db();
    let client = setup_client();

    // Add normal public channel, pre-existing private channel, and pre-existing read-only channel
    {
        let mut st = client.state.lock().unwrap();
        let chs = st.channels.get_mut(GUILD_ID).unwrap();
        chs.push(ChannelInfo {
            id: "200000000000000010".to_string(),
            guild_id: GUILD_ID.to_string(),
            name: "staff-private".to_string(),
            kind: ChannelType::GuildText,
            permission_overwrites: vec![PermissionOverwriteData {
                id: GUILD_ID.to_string(),
                kind: 0,
                allow: 0,
                deny: Permissions::VIEW_CHANNEL,
            }],
            ..Default::default()
        });
        chs.push(ChannelInfo {
            id: "200000000000000011".to_string(),
            guild_id: GUILD_ID.to_string(),
            name: "announcements".to_string(),
            kind: ChannelType::GuildText,
            permission_overwrites: vec![PermissionOverwriteData {
                id: GUILD_ID.to_string(),
                kind: 0,
                allow: Permissions::VIEW_CHANNEL,
                deny: Permissions::SEND_MESSAGES,
            }],
            ..Default::default()
        });
    }

    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let rules = Arc::new(RuleRepo::new(db.clone()));
    let warnings = Arc::new(WarningRepo::new(db.clone()));
    let logs = Arc::new(LogRepo::new(db.clone()));
    let security_repo = Arc::new(SecurityRepo::new(db.clone()));
    let api_queue = Arc::new(ApiQueue::for_tests());
    let log_svc = Arc::new(LoggingService::new(logs, guilds.clone(), None));
    log_svc.set_security_repo(security_repo.clone());
    let quarantine = Arc::new(QuarantineService::new(
        security_repo.clone(),
        Some(rules.clone()),
        api_queue.clone(),
        None,
        Some(log_svc.clone()),
    ));

    let fixed_now = Utc.with_ymd_and_hms(2026, 12, 16, 12, 0, 0).unwrap();
    let clock_ms = Arc::new(AtomicI64::new(fixed_now.timestamp_millis()));
    let clock_c = Arc::clone(&clock_ms);
    let sec_svc = SecurityService::with_clock(
        security_repo.clone(),
        guilds.clone(),
        rules,
        Some(warnings),
        api_queue,
        Some(quarantine),
        None,
        Some(log_svc),
        Arc::new(move || {
            Utc.timestamp_millis_opt(clock_c.load(Ordering::SeqCst))
                .unwrap()
        }),
    );

    guilds
        .upsert(GuildSettings {
            guild_id: GUILD_ID.to_string(),
            modlog_channel_id: LOG_CH.to_string(),
            ..Default::default()
        })
        .await
        .unwrap();

    // Default MUST be OFF
    let init = security_repo.get_settings(GUILD_ID).await.unwrap();
    assert!(!init.anti_raid_enabled);
    assert_eq!(init.min_account_age_days, 14);

    // Young account does NOT trigger while disabled
    let young_id = snowflake_for_timestamp(fixed_now - ChronoDuration::days(3));
    sec_svc
        .on_member_add(
            client.clone(),
            GuildMemberAdd {
                guild_id: GUILD_ID.to_string(),
                member: Member {
                    guild_id: GUILD_ID.to_string(),
                    user: Some(User {
                        id: young_id.clone(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            },
        )
        .await;
    assert!(security_repo
        .get_restricted(GUILD_ID, &young_id, "quarantine")
        .await
        .unwrap()
        .is_none());

    // Non-admin (MANAGE_GUILD only) CANNOT configure anti-raid or `all` bypass
    sec_svc
        .handle_security(
            client.clone(),
            slash(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                "security",
                vec![subgrp(
                    "antiraid",
                    subcmd("config", vec![opt_bool("enabled", true)]),
                )],
            ),
        )
        .await;
    assert!(last_response_text(&client).contains("Administrator"));
    assert!(
        !security_repo
            .get_settings(GUILD_ID)
            .await
            .unwrap()
            .anti_raid_enabled
    );

    sec_svc
        .handle_bypass(
            client.clone(),
            slash(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                "bypass",
                vec![subcmd(
                    "add",
                    vec![opt_str("scope", "all"), opt_user("user", USER_ID)],
                )],
            ),
        )
        .await;
    assert!(last_response_text(&client).contains("Administrator"));

    // Admin enables anti-raid (14d min age, 3 joins in 60s, action=quarantine)
    sec_svc
        .handle_security(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "security",
                vec![subgrp(
                    "antiraid",
                    subcmd(
                        "config",
                        vec![
                            opt_bool("enabled", true),
                            opt_int("min_account_age_days", 14),
                            opt_int("join_rate_limit", 3),
                            opt_int("join_rate_window_secs", 60),
                            opt_str("action", "quarantine"),
                        ],
                    ),
                )],
            ),
        )
        .await;

    // Bypassed young account is exempt
    let bypassed_young = snowflake_for_timestamp(fixed_now - ChronoDuration::days(2));
    sec_svc
        .bypass()
        .add_entry(
            GUILD_ID,
            BypassTargetKind::User,
            &bypassed_young,
            BypassScope::AntiRaid,
            ADMIN_ID,
        )
        .await
        .unwrap();
    sec_svc
        .on_member_add(
            client.clone(),
            GuildMemberAdd {
                guild_id: GUILD_ID.to_string(),
                member: Member {
                    guild_id: GUILD_ID.to_string(),
                    user: Some(User {
                        id: bypassed_young.clone(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            },
        )
        .await;
    assert!(security_repo
        .get_restricted(GUILD_ID, &bypassed_young, "quarantine")
        .await
        .unwrap()
        .is_none());

    // Non-bypassed young account IS quarantined
    sec_svc
        .on_member_add(
            client.clone(),
            GuildMemberAdd {
                guild_id: GUILD_ID.to_string(),
                member: Member {
                    guild_id: GUILD_ID.to_string(),
                    user: Some(User {
                        id: young_id.clone(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            },
        )
        .await;
    assert!(security_repo
        .get_restricted(GUILD_ID, &young_id, "quarantine")
        .await
        .unwrap()
        .is_some());

    // Test timeout & kick actions on old accounts hitting join rate limit (3 in 60s)
    clock_ms.fetch_add(70_000, Ordering::SeqCst);
    let mut s = security_repo.get_settings(GUILD_ID).await.unwrap();
    s.min_account_age_days = 0;
    s.anti_raid_action = "timeout".to_string();
    s.anti_raid_timeout_secs = 600;
    security_repo.upsert_settings(s).await.unwrap();

    let old1 = snowflake_for_timestamp(fixed_now - ChronoDuration::days(100));
    let old2 = snowflake_for_timestamp(fixed_now - ChronoDuration::days(101));
    let old3 = snowflake_for_timestamp(fixed_now - ChronoDuration::days(102));
    for (idx, uid) in [old1.clone(), old2.clone(), old3.clone()]
        .iter()
        .enumerate()
    {
        clock_ms.fetch_add(1_000 * (idx as i64 + 1), Ordering::SeqCst);
        sec_svc
            .on_member_add(
                client.clone(),
                GuildMemberAdd {
                    guild_id: GUILD_ID.to_string(),
                    member: Member {
                        guild_id: GUILD_ID.to_string(),
                        user: Some(User {
                            id: uid.clone(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                },
            )
            .await;
    }
    assert_eq!(client.timeouts().len(), 1);
    assert_eq!(client.timeouts()[0].user_id, old3);

    // Advance past 60s window -> kick action triggers on 3rd join in new window
    let mut s = security_repo.get_settings(GUILD_ID).await.unwrap();
    s.anti_raid_action = "kick".to_string();
    security_repo.upsert_settings(s).await.unwrap();
    clock_ms.fetch_add(70_000, Ordering::SeqCst);
    for (idx, uid) in [
        snowflake_for_timestamp(fixed_now - ChronoDuration::days(110)),
        snowflake_for_timestamp(fixed_now - ChronoDuration::days(111)),
        snowflake_for_timestamp(fixed_now - ChronoDuration::days(112)),
    ]
    .iter()
    .enumerate()
    {
        clock_ms.fetch_add(1_000, Ordering::SeqCst);
        sec_svc
            .on_member_add(
                client.clone(),
                GuildMemberAdd {
                    guild_id: GUILD_ID.to_string(),
                    member: Member {
                        guild_id: GUILD_ID.to_string(),
                        user: Some(User {
                            id: uid.clone(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                },
            )
            .await;
        if idx == 2 {
            assert_eq!(client.kicks().len(), 1);
            assert_eq!(client.kicks()[0].user_id, *uid);
        }
    }

    // Lockdown action + persisted states + unlock preserving private & read-only channels
    let mut s = security_repo.get_settings(GUILD_ID).await.unwrap();
    s.anti_raid_action = "lockdown".to_string();
    security_repo.upsert_settings(s).await.unwrap();
    clock_ms.fetch_add(70_000, Ordering::SeqCst);
    for uid in [
        snowflake_for_timestamp(fixed_now - ChronoDuration::days(120)),
        snowflake_for_timestamp(fixed_now - ChronoDuration::days(121)),
        snowflake_for_timestamp(fixed_now - ChronoDuration::days(122)),
    ] {
        clock_ms.fetch_add(1_000, Ordering::SeqCst);
        sec_svc
            .on_member_add(
                client.clone(),
                GuildMemberAdd {
                    guild_id: GUILD_ID.to_string(),
                    member: Member {
                        guild_id: GUILD_ID.to_string(),
                        user: Some(User {
                            id: uid,
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                },
            )
            .await;
    }

    let locked_state = security_repo.get_settings(GUILD_ID).await.unwrap();
    assert!(locked_state.lockdown_active);
    // Only public channels (general, mod-log) should be in saved states; staff-private & announcements preserved!
    assert_eq!(locked_state.lockdown_channel_states.len(), 2);
    assert!(!locked_state
        .lockdown_channel_states
        .iter()
        .any(|c| c.channel_id == "200000000000000010" || c.channel_id == "200000000000000011"));

    // Unlock via /security antiraid unlock
    sec_svc
        .handle_security(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "security",
                vec![subgrp("antiraid", subcmd("unlock", vec![]))],
            ),
        )
        .await;
    let unlocked = security_repo.get_settings(GUILD_ID).await.unwrap();
    assert!(!unlocked.lockdown_active);
    assert!(unlocked.lockdown_channel_states.is_empty());

    // Private & read-only channels STILL have their exact original overwrites intact
    let chs = client.guild_channels_list(GUILD_ID).await.unwrap();
    let priv_ch = chs.iter().find(|c| c.id == "200000000000000010").unwrap();
    assert_eq!(
        priv_ch.permission_overwrites[0].deny,
        Permissions::VIEW_CHANNEL
    );
    let ro_ch = chs.iter().find(|c| c.id == "200000000000000011").unwrap();
    assert_eq!(
        ro_ch.permission_overwrites[0].deny,
        Permissions::SEND_MESSAGES
    );
}
