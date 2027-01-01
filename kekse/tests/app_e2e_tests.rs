mod common;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use common::{open_memory_db, FakeClient};
use kekse_bot::bot::{
    ApplicationCommandData, CommandOption, CommandOptionValue, DiscordClient, Embed, Interaction,
    InteractionData, InteractionType, Member, MessageComponentData, Permissions, User,
};
use kekse_bot::logging::types::{
    GuildMemberAddEvent, LogEmoji, LogMember, LogUser, MessageReactionAddEvent,
};
use kekse_bot::store::{LogCategory, LogEventType, RoutingMode};
use kekse_bot::{
    build_app, build_app_with_config, cache_settings, normalize_bot_token,
    DEFAULT_SESSION_MAX_MESSAGES, REQUIRED_GATEWAY_INTENTS,
};
use serenity::model::gateway::GatewayIntents;
use tokio_util::sync::CancellationToken;

fn new_slash_interaction(
    guild_id: &str,
    invoker_id: &str,
    cmd_name: &str,
    perms: u64,
    options: Vec<CommandOption>,
) -> Interaction {
    Interaction {
        id: "int-1".to_string(),
        token: String::new(),
        kind: InteractionType::ApplicationCommand,
        guild_id: guild_id.to_string(),
        channel_id: "ch-1".to_string(),
        member: Some(Member {
            guild_id: guild_id.to_string(),
            permissions: perms,
            user: Some(User {
                id: invoker_id.to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        user: None,
        message: None,
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            id: "cmd-1".to_string(),
            name: cmd_name.to_string(),
            options,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn new_component_interaction(
    id: &str,
    guild_id: &str,
    invoker_id: &str,
    perms: u64,
    custom_id: &str,
    values: Vec<String>,
) -> Interaction {
    Interaction {
        id: id.to_string(),
        token: String::new(),
        kind: InteractionType::MessageComponent,
        guild_id: guild_id.to_string(),
        channel_id: "ch-1".to_string(),
        member: Some(Member {
            guild_id: guild_id.to_string(),
            permissions: perms,
            user: Some(User {
                id: invoker_id.to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        user: None,
        message: None,
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: custom_id.to_string(),
            component_type: 3,
            values,
        }),
        ..Default::default()
    }
}

fn snapshot_embeds(client: &FakeClient) -> Vec<(String, Embed)> {
    let mut out = Vec::new();
    for e in client.embeds() {
        out.push((e.channel_id, e.embed));
    }
    for cm in client.complex_messages() {
        for emb in cm.data.embeds {
            out.push((cm.channel_id.clone(), emb));
        }
    }
    out
}

fn snapshot_texts(client: &FakeClient) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for m in client.messages() {
        out.push((m.channel_id, m.content));
    }
    for cm in client.complex_messages() {
        if !cm.data.content.is_empty() {
            out.push((cm.channel_id, cm.data.content));
        }
    }
    out
}

fn e2e_fake_client() -> Arc<FakeClient> {
    let client = Arc::new(FakeClient::new("bot-1"));
    {
        let mut st = client.state.lock().unwrap();
        st.guild_names
            .insert("guild-1".to_string(), "Test Guild".to_string());
        st.channel_names
            .insert("log-ch-1".to_string(), "mod-logs".to_string());
        st.member_positions.insert(
            ("guild-1".to_string(), "bot-1".to_string()),
            Ok((100, true)),
        );
        st.member_positions.insert(
            ("guild-1".to_string(), "target-1".to_string()),
            Ok((1, false)),
        );
        st.member_positions.insert(
            ("guild-1".to_string(), "target-2".to_string()),
            Ok((1, false)),
        );
        st.member_positions.insert(
            ("guild-1".to_string(), "mod-1".to_string()),
            Ok((10, false)),
        );
    }
    client
}

#[test]
fn build_app_configures_session_intents_and_sync_events() {
    let db = open_memory_db();
    let app = build_app(db, "Kekse");
    assert_eq!(app.session_max_messages, DEFAULT_SESSION_MAX_MESSAGES);
    assert_eq!(cache_settings(0).max_messages, DEFAULT_SESSION_MAX_MESSAGES);

    let required = [
        GatewayIntents::GUILDS,
        GatewayIntents::GUILD_MEMBERS,
        GatewayIntents::GUILD_MODERATION,
        GatewayIntents::GUILD_EMOJIS_AND_STICKERS,
        GatewayIntents::GUILD_INTEGRATIONS,
        GatewayIntents::GUILD_WEBHOOKS,
        GatewayIntents::GUILD_INVITES,
        GatewayIntents::GUILD_VOICE_STATES,
        GatewayIntents::GUILD_PRESENCES,
        GatewayIntents::GUILD_MESSAGES,
        GatewayIntents::GUILD_MESSAGE_REACTIONS,
        GatewayIntents::GUILD_MESSAGE_TYPING,
        GatewayIntents::MESSAGE_CONTENT,
        GatewayIntents::GUILD_SCHEDULED_EVENTS,
        GatewayIntents::AUTO_MODERATION_CONFIGURATION,
        GatewayIntents::AUTO_MODERATION_EXECUTION,
        GatewayIntents::GUILD_MESSAGE_POLLS,
    ];
    for intent in required {
        assert!(
            REQUIRED_GATEWAY_INTENTS.contains(intent),
            "missing required gateway intent: {intent:?}"
        );
    }

    assert_eq!(normalize_bot_token("Bot secret-tok"), "secret-tok");
    assert_eq!(normalize_bot_token("  secret-tok  "), "secret-tok");
}

#[test]
fn build_app_registers_expected_commands_and_no_mute() {
    let db = open_memory_db();
    let app = build_app(db, "Kekse");

    let cmds: HashMap<String, _> = app
        .router
        .commands()
        .into_iter()
        .map(|c| (c.name.clone(), c))
        .collect();

    for removed in ["mute", "modlog", "welcome", "autorole"] {
        assert!(
            !cmds.contains_key(removed),
            "expected /{removed} NOT to be registered"
        );
    }

    for required in [
        "settings",
        "ban",
        "unban",
        "untimeout",
        "kick",
        "timeout",
        "warn",
        "warnings",
        "clear",
        "setup",
        "embed",
        "rolemenu",
        "rules",
        "rules-manage",
        "help",
        "security",
        "bypass",
        "quarantine",
        "unquarantine",
        "jail",
        "unjail",
        "escalation",
        "infract",
        "ticket",
        "snapshot",
        "template",
        "feedback",
        "interactive",
        "profile",
        "marriage",
        "vibe",
        "confess",
        "confess-config",
        "pet",
        "wanted",
        "jailpic",
        "quote",
        "Quote Message",
        "trigger",
        "bonkify",
        "blur",
        "pixelate",
        "invert",
        "coin",
        "dice",
        "try",
        "8ball",
        "roulette",
        "rps",
        "tictactoe",
        "connect4",
        "truthordare",
        "wouldyourather",
        "guess",
        "tempvoice",
        "math",
        "calc",
    ] {
        assert!(
            cmds.contains_key(required),
            "expected command {required:?} to be registered"
        );
    }
    assert_eq!(cmds.len(), 58);

    let settings = &cmds["settings"];
    assert_eq!(settings.options.len(), 1);
    assert_eq!(settings.options[0].name, "section");
    let choices: HashSet<String> = settings.options[0]
        .choices
        .iter()
        .map(|c| c.value.clone())
        .collect();
    for sec in [
        "overview",
        "moderation",
        "onboarding",
        "appearance",
        "profile",
        "logging",
        "security",
        "bypass",
        "escalation",
        "tickets",
        "snapshots",
        "templates",
        "feedback",
    ] {
        assert!(choices.contains(sec), "missing /settings choice {sec:?}");
    }

    let ban_opts: HashSet<String> = cmds["ban"].options.iter().map(|o| o.name.clone()).collect();
    assert!(ban_opts.contains("duration"));
}

#[tokio::test]
async fn end_to_end_timed_ban_logging_and_auto_expiry_wiring() {
    let db = open_memory_db();
    let client = e2e_fake_client();
    let app = build_app(db, "Kekse");

    app.rules
        .set("guild-1", 1, "No spam")
        .await
        .expect("rules.set");

    // 1. Configure logging destination via interactive settings_log:ch component.
    app.router
        .handle_interaction(
            client.clone(),
            new_component_interaction(
                "int-log-ch",
                "guild-1",
                "admin-1",
                Permissions::MANAGE_GUILD,
                "settings_log:ch:moderation:mod_ban",
                vec!["log-ch-1".to_string()],
            ),
        )
        .await;

    let log_cfg = app.logs.get("guild-1").await.expect("logs.get");
    assert_eq!(log_cfg.single_channel_id, "log-ch-1");

    // 2. Run /ban with duration=4d -> Discord ban + timed_bans row + mod_ban embed log.
    app.router
        .handle_interaction(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "mod-1",
                "ban",
                Permissions::BAN_MEMBERS,
                vec![
                    CommandOption {
                        name: "user".to_string(),
                        value: CommandOptionValue::User("target-1".to_string()),
                    },
                    CommandOption {
                        name: "rule_number".to_string(),
                        value: CommandOptionValue::Integer(1),
                    },
                    CommandOption {
                        name: "reason".to_string(),
                        value: CommandOptionValue::String("flooding".to_string()),
                    },
                    CommandOption {
                        name: "duration".to_string(),
                        value: CommandOptionValue::String("4d".to_string()),
                    },
                ],
            ),
        )
        .await;

    let bans = client.bans();
    assert_eq!(bans.len(), 1);
    assert_eq!(bans[0].user_id, "target-1");

    let tb = app
        .timed_bans
        .get("guild-1", "target-1")
        .await
        .expect("timed_bans.get")
        .expect("expected timed_bans row");

    let embeds = snapshot_embeds(&client);
    assert_eq!(embeds.len(), 1);
    assert_eq!(embeds[0].0, "log-ch-1");
    assert!(embeds[0].1.title.contains("Ban"));

    // 3. Advance clock past expiry and run process_expired_bans -> auto unban + mod_unban log.
    let expired_at = tb.expires_at.unwrap() + chrono::Duration::minutes(1);
    let n = app
        .mod_svc
        .process_expired_bans(client.clone(), expired_at)
        .await
        .expect("process_expired_bans");
    assert_eq!(n, 1);

    let unbans = client.unbans();
    assert_eq!(unbans.len(), 1);
    assert_eq!(unbans[0].user_id, "target-1");
    assert!(app
        .timed_bans
        .get("guild-1", "target-1")
        .await
        .expect("timed_bans.get after expiry")
        .is_none());

    let embeds = snapshot_embeds(&client);
    assert_eq!(embeds.len(), 2);
    assert_eq!(embeds[1].0, "log-ch-1");
    assert!(embeds[1].1.title.contains("Unban"));

    // 4. Toggle moderation format to plain text via settings_log:cat_fmt and verify /untimeout logs plain text.
    app.router
        .handle_interaction(
            client.clone(),
            new_component_interaction(
                "int-log-fmt",
                "guild-1",
                "admin-1",
                Permissions::MANAGE_GUILD,
                "settings_log:cat_fmt:moderation:mod_ban",
                Vec::new(),
            ),
        )
        .await;
    app.router
        .handle_interaction(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "mod-1",
                "untimeout",
                Permissions::MODERATE_MEMBERS,
                vec![
                    CommandOption {
                        name: "user".to_string(),
                        value: CommandOptionValue::User("target-2".to_string()),
                    },
                    CommandOption {
                        name: "reason".to_string(),
                        value: CommandOptionValue::String("resolved".to_string()),
                    },
                ],
            ),
        )
        .await;

    let texts = snapshot_texts(&client);
    assert_eq!(texts.len(), 1);
    assert_eq!(texts[0].0, "log-ch-1");
    assert!(texts[0].1.contains("Untimeout"));
}

#[tokio::test]
async fn end_to_end_default_disabled_new_events_and_per_event_routing() {
    let db = open_memory_db();
    let client = e2e_fake_client();
    let app = build_app(db, "Kekse");

    app.rules
        .set("guild-1", 1, "No spam")
        .await
        .expect("rules.set");

    app.router
        .handle_interaction(
            client.clone(),
            new_component_interaction(
                "int-mod-ch",
                "guild-1",
                "admin-1",
                Permissions::MANAGE_GUILD,
                "settings_ui:mod_ch",
                vec!["legacy-modlog".to_string()],
            ),
        )
        .await;

    app.logs
        .set_routing_mode("guild-1", RoutingMode::PerEvent)
        .await
        .expect("set_routing_mode");
    app.logs
        .set_event_channel("guild-1", LogEventType::MemberJoin, "ch-joins")
        .await
        .expect("set_event_channel member_join");
    app.logs
        .set_event_channel("guild-1", LogEventType::MessageReactionAdd, "ch-reacts")
        .await
        .expect("set_event_channel message_reaction_add");

    let join_ev = |user_id: &str, username: &str| GuildMemberAddEvent {
        member: LogMember {
            guild_id: "guild-1".to_string(),
            user: LogUser {
                id: user_id.to_string(),
                username: username.to_string(),
                ..Default::default()
            },
            ..Default::default()
        },
    };
    let react_ev = |msg_id: &str, user_id: &str, emoji: &str| MessageReactionAddEvent {
        guild_id: "guild-1".to_string(),
        channel_id: "general-ch".to_string(),
        message_id: msg_id.to_string(),
        user_id: user_id.to_string(),
        emoji: LogEmoji {
            name: emoji.to_string(),
            ..Default::default()
        },
        member_user: None,
    };

    let dc: Arc<dyn DiscordClient> = client.clone();
    app.log_svc
        .on_guild_member_add(&dc, &join_ev("user-1", "alice"), None)
        .await;
    app.log_svc
        .on_message_reaction_add(&dc, &react_ev("msg-1", "user-1", "👍"))
        .await;
    assert!(snapshot_embeds(&client).is_empty());

    // Enable member_join via settings_log:ev_toggle
    app.router
        .handle_interaction(
            client.clone(),
            new_component_interaction(
                "int-ev-join",
                "guild-1",
                "admin-1",
                Permissions::MANAGE_GUILD,
                "settings_log:ev_toggle:member:member_join",
                Vec::new(),
            ),
        )
        .await;
    app.log_svc
        .on_guild_member_add(&dc, &join_ev("user-2", "bob"), None)
        .await;

    let embeds = snapshot_embeds(&client);
    assert_eq!(embeds.len(), 1);
    assert_eq!(embeds[0].0, "ch-joins");

    // Enable message_reaction_add via settings_log:ev_toggle
    app.router
        .handle_interaction(
            client.clone(),
            new_component_interaction(
                "int-ev-react",
                "guild-1",
                "admin-1",
                Permissions::MANAGE_GUILD,
                "settings_log:ev_toggle:reactions:message_reaction_add",
                Vec::new(),
            ),
        )
        .await;
    app.log_svc
        .on_message_reaction_add(&dc, &react_ev("msg-2", "user-2", "🎉"))
        .await;

    let embeds = snapshot_embeds(&client);
    assert_eq!(embeds.len(), 2);
    assert_eq!(embeds[1].0, "ch-reacts");

    // /ban falls back to legacy modlog when moderation has no per-event/per-category channel.
    app.router
        .handle_interaction(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "mod-1",
                "ban",
                Permissions::BAN_MEMBERS,
                vec![
                    CommandOption {
                        name: "user".to_string(),
                        value: CommandOptionValue::User("target-1".to_string()),
                    },
                    CommandOption {
                        name: "rule_number".to_string(),
                        value: CommandOptionValue::Integer(1),
                    },
                    CommandOption {
                        name: "reason".to_string(),
                        value: CommandOptionValue::String("spam".to_string()),
                    },
                ],
            ),
        )
        .await;

    let embeds = snapshot_embeds(&client);
    assert_eq!(embeds.len(), 3);
    assert_eq!(embeds[2].0, "legacy-modlog");

    // Configure per-event channel for mod_ban -> /ban routes to ch-bans.
    app.router
        .handle_interaction(
            client.clone(),
            new_component_interaction(
                "int-ch-ban",
                "guild-1",
                "admin-1",
                Permissions::MANAGE_GUILD,
                "settings_log:ch:moderation:mod_ban",
                vec!["ch-bans".to_string()],
            ),
        )
        .await;
    app.router
        .handle_interaction(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "mod-1",
                "ban",
                Permissions::BAN_MEMBERS,
                vec![
                    CommandOption {
                        name: "user".to_string(),
                        value: CommandOptionValue::User("target-2".to_string()),
                    },
                    CommandOption {
                        name: "rule_number".to_string(),
                        value: CommandOptionValue::Integer(1),
                    },
                    CommandOption {
                        name: "reason".to_string(),
                        value: CommandOptionValue::String("spam again".to_string()),
                    },
                ],
            ),
        )
        .await;

    let embeds = snapshot_embeds(&client);
    assert_eq!(embeds.len(), 4);
    assert_eq!(embeds[3].0, "ch-bans");
    let _ = (LogCategory::Moderation, Utc::now());
}

#[tokio::test]
async fn workers_drain_and_close_on_cancel() {
    let db = open_memory_db();
    let client = e2e_fake_client();
    let app = build_app(db, "Kekse");

    let cancel = CancellationToken::new();
    let (log_done, expiry_done) =
        app.start_workers(cancel.clone(), client, Duration::from_millis(10));

    cancel.cancel();

    tokio::time::timeout(Duration::from_secs(2), expiry_done)
        .await
        .expect("timed out waiting for expiry worker to stop")
        .expect("expiry worker join");
    tokio::time::timeout(Duration::from_secs(2), log_done)
        .await
        .expect("timed out waiting for log dispatcher to stop")
        .expect("log dispatcher join");
}

#[tokio::test]
async fn all_workers_including_snapshot_drain_and_close_on_cancel() {
    let db = open_memory_db();
    let client = e2e_fake_client();
    let app = build_app(db, "Kekse");

    let cancel = CancellationToken::new();
    let (log_done, expiry_done, snapshot_done) = app.start_all_workers(
        cancel.clone(),
        client,
        Duration::from_millis(10),
        Duration::from_millis(50),
    );

    cancel.cancel();

    tokio::time::timeout(Duration::from_secs(2), expiry_done)
        .await
        .expect("timed out waiting for expiry worker to stop")
        .expect("expiry worker join");
    tokio::time::timeout(Duration::from_secs(2), snapshot_done)
        .await
        .expect("timed out waiting for snapshot worker to stop")
        .expect("snapshot worker join");
    tokio::time::timeout(Duration::from_secs(2), log_done)
        .await
        .expect("timed out waiting for log dispatcher to stop")
        .expect("log dispatcher join");
}

#[test]
fn build_app_with_config_applies_session_max_messages() {
    let db = open_memory_db();
    let app = build_app_with_config(db, "Atlas", 250);
    assert_eq!(app.session_max_messages, 250);
    assert_eq!(cache_settings(app.session_max_messages).max_messages, 250);
}
