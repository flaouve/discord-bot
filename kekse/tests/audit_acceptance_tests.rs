mod common;

use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use common::{open_memory_db, FakeClient};
use kekse_bot::bot::serenity_adapter::{to_serenity_action_row, try_to_serenity_action_row};
use kekse_bot::bot::{
    ActionRow, ApplicationCommandData, AuditLogEntryInfo, ButtonStyle, ChannelInfo,
    ChannelMessageInfo, CommandOption, CommandOptionValue, Component, CreateChannelSpec,
    DiscordClient, DiscordError, Embed, EscalationTrigger, GuildRoleDetails, GuildRoleSpec,
    Interaction, InteractionData, InteractionResponse, InteractionType, Member,
    MessageComponentData, MessageSend, PermissionOverwriteData, Permissions, RoleInfo,
    RolePositionUpdate, SerenityAdapter, User, WebhookInfo,
};
use kekse_bot::build_app;
use kekse_bot::build_app_from_config;
use kekse_bot::config::{load, load_async, Config, LogLevel};
use kekse_bot::moderation::{validate_moderation_target_with_options, ModerationService};
use kekse_bot::onboarding::OnboardingService;
use kekse_bot::security::bypass::{parse_target_id, BypassService};
use kekse_bot::security::link_filter::{check_content_links, LinkViolationKind};
use kekse_bot::store::{
    BypassScope, BypassTargetKind, GuildRepo, GuildSettings, LogCategory, LogRepo,
    NewTicketCategory, RestrictedMember, RuleRepo, SecurityRepo, SecuritySettings, SnapshotQuota,
    SqliteDb, StoreError, TicketRepo, WarningRepo, WhitelistEntry,
};
use serenity::all::CreateActionRow;
use serenity::cache::Cache;
use serenity::http::HttpBuilder;
use serenity::model::id::{ChannelId, GuildId, MessageId, UserId};
use tempfile::TempDir;

static ENV_LOCK: Mutex<()> = Mutex::new(());

const ALL_CONFIG_ENV_VARS: &[&str] = &[
    "DISCORD_TOKEN",
    "BOT_NAME",
    "DB_PATH",
    "ENV_FILE",
    "LOG_LEVEL",
    "BAN_EXPIRY_INTERVAL",
    "SESSION_MAX_MESSAGES",
    "SNAPSHOT_INTERVAL",
    "DB_BUSY_TIMEOUT_MS",
    "DB_SYNCHRONOUS",
    "GLOBAL_SNAPSHOT_LIMIT",
    "DEFAULT_EMBED_COLOR",
    "DISCORD_API_STEP_DELAY",
    "DISCORD_API_MAX_RETRIES",
    "DISCORD_API_MAX_BACKOFF",
    "DISCORD_DEFAULT_RETRY_AFTER_MS",
    "CONFIRMATION_TTL",
    "LOG_MAX_CACHED_MESSAGES_PER_GUILD",
    "LOG_MOD_ACTION_DEDUP_TTL",
    "LOG_DISPATCHER_QUEUE_SIZE",
    "LOG_MOD_DISPATCHER_QUEUE_SIZE",
    "LOG_CHANNEL_BACKOFF_THRESHOLD",
    "LOG_CHANNEL_BACKOFF_DURATION",
    "LOG_MAX_BULK_DELETE_SNIPPETS",
    "LOG_MAX_BULK_DELETE_SNIPPET_CHARS",
    "MOD_RECENT_WARNINGS_LIMIT",
    "ONBOARDING_DEFAULT_WELCOME_MESSAGE",
    "ONBOARDING_DEFAULT_ROLE_MENU_TITLE",
    "SECURITY_QUARANTINE_ROLE_NAME",
    "SECURITY_JAIL_ROLE_NAME",
    "SECURITY_RESTRICTION_ROLE_COLOR",
    "SECURITY_FILTER_TIMEOUT_DURATION",
    "SECURITY_HONEYPOT_CHANNEL_NAME",
    "SECURITY_HONEYPOT_DELETE_DAYS",
    "SECURITY_ANTIRAID_MAX_GUILDS",
    "ANTINUKE_MAX_SEEN_AUDIT_IDS",
    "ANTINUKE_MAX_AUDIT_AGE",
    "ANTINUKE_MAX_TRACKED_WINDOWS",
    "ANTINUKE_WEBHOOK_FETCH_LIMIT",
    "ANTINUKE_AUDIT_FETCH_LIMIT",
    "SECURITY_EXTRA_DANGEROUS_EXTENSIONS",
    "SECURITY_EXTRA_PHISHING_DOMAINS",
    "SECURITY_EXTRA_PROTECTED_BRANDS",
    "TICKETS_MAX_OPEN_PER_USER",
    "TICKETS_TRANSCRIPT_FETCH_LIMIT",
    "SNAPSHOT_LIST_DISPLAY_LIMIT",
    "SNAPSHOT_TEMPLATE_VOICE_BITRATE",
];

struct EnvSandbox {
    _guard: MutexGuard<'static, ()>,
    orig_dir: PathBuf,
    saved_vars: Vec<(&'static str, Option<String>)>,
    _temp_dir: TempDir,
}

impl EnvSandbox {
    fn new() -> Self {
        let guard = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let orig_dir = std::env::current_dir().expect("get current_dir");
        let temp_dir = TempDir::new().expect("create tempdir");

        let mut saved_vars = Vec::with_capacity(ALL_CONFIG_ENV_VARS.len());
        for &key in ALL_CONFIG_ENV_VARS {
            saved_vars.push((key, std::env::var(key).ok()));
            std::env::remove_var(key);
        }

        std::env::set_current_dir(temp_dir.path()).expect("chdir to tempdir");

        Self {
            _guard: guard,
            orig_dir,
            saved_vars,
            _temp_dir: temp_dir,
        }
    }

    fn dir(&self) -> &std::path::Path {
        self._temp_dir.path()
    }
}

impl Drop for EnvSandbox {
    fn drop(&mut self) {
        let _ = std::env::set_current_dir(&self.orig_dir);
        for (key, orig) in &self.saved_vars {
            match orig {
                Some(val) => std::env::set_var(key, val),
                None => std::env::remove_var(key),
            }
        }
    }
}

fn new_slash_interaction(
    guild_id: &str,
    channel_id: &str,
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
    channel_id: &str,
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

fn spawn_one_shot_http_server(status_line: &str, json_body: &str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind loopback");
    let addr = listener.local_addr().expect("local_addr");
    let status = status_line.to_string();
    let body = json_body.to_string();

    std::thread::spawn(move || {
        if let Ok((mut stream, _)) = listener.accept() {
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let response = format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
            let _ = stream.flush();
        }
    });

    format!("http://{addr}")
}

#[test]
fn r2_config_defaults_and_minimal_token_load() {
    let default_cfg = Config::default();
    assert_eq!(default_cfg.bot_name, "Kekse");
    assert_eq!(
        default_cfg.workers.snapshot_interval,
        Duration::from_secs(300)
    );
    assert_eq!(default_cfg.database.busy_timeout_ms, 5_000);
    assert_eq!(default_cfg.database.synchronous_mode, "NORMAL");
    assert_eq!(default_cfg.database.global_snapshot_limit, 40);
    assert_eq!(default_cfg.discord.default_embed_color, 0x5865F2);
    assert_eq!(
        default_cfg.discord.api_step_delay,
        Duration::from_millis(350)
    );
    assert_eq!(default_cfg.discord.api_max_retries, 4);
    assert_eq!(default_cfg.discord.api_max_backoff, Duration::from_secs(30));
    assert_eq!(default_cfg.discord.api_default_retry_after_ms, 1_000);
    assert_eq!(
        default_cfg.discord.confirmation_ttl,
        Duration::from_secs(120)
    );
    assert_eq!(default_cfg.logging.max_cached_messages_per_guild, 500);
    assert_eq!(
        default_cfg.logging.mod_action_dedup_ttl,
        Duration::from_secs(15)
    );
    assert_eq!(default_cfg.logging.dispatcher_queue_size, 256);
    assert_eq!(default_cfg.logging.mod_dispatcher_queue_size, 128);
    assert_eq!(default_cfg.logging.channel_backoff_threshold, 3);
    assert_eq!(
        default_cfg.logging.channel_backoff_duration,
        Duration::from_secs(30)
    );
    assert_eq!(default_cfg.logging.max_bulk_delete_snippets, 10);
    assert_eq!(default_cfg.logging.max_bulk_delete_snippet_chars, 120);
    assert_eq!(default_cfg.moderation.recent_warnings_limit, 10);
    assert_eq!(
        default_cfg.moderation.default_welcome_message,
        "Welcome {user} to {server}!"
    );
    assert_eq!(default_cfg.moderation.default_role_menu_title, "Role Menu");
    assert_eq!(default_cfg.security.quarantine_role_name, "Quarantined");
    assert_eq!(default_cfg.security.jail_role_name, "Jailed");
    assert_eq!(default_cfg.security.restriction_role_color, 0x992D22);
    assert_eq!(
        default_cfg.security.filter_timeout_duration,
        Duration::from_secs(600)
    );
    assert_eq!(default_cfg.security.honeypot_channel_name, "honeypot");
    assert_eq!(default_cfg.security.honeypot_ban_delete_days, 1);
    assert_eq!(default_cfg.security.antiraid_max_tracked_guilds, 1024);
    assert_eq!(default_cfg.security.antinuke_max_seen_audit_ids, 500);
    assert_eq!(
        default_cfg.security.antinuke_max_audit_age,
        Duration::from_secs(30)
    );
    assert_eq!(default_cfg.security.antinuke_max_tracked_windows, 2048);
    assert_eq!(default_cfg.security.antinuke_webhook_fetch_limit, 50);
    assert_eq!(default_cfg.security.antinuke_audit_fetch_limit, 10);
    assert!(default_cfg.security.extra_dangerous_extensions.is_empty());
    assert!(default_cfg.security.extra_phishing_domains.is_empty());
    assert!(default_cfg.security.extra_protected_brands.is_empty());
    assert_eq!(default_cfg.tickets.max_open_per_user, 3);
    assert_eq!(default_cfg.tickets.transcript_fetch_limit, 100);
    assert_eq!(default_cfg.snapshots.list_display_limit, 25);
    assert_eq!(default_cfg.snapshots.template_voice_bitrate, 64_000);

    let _sb = EnvSandbox::new();
    std::env::set_var("DISCORD_TOKEN", "test-token-only");

    let loaded = load().expect("load with only DISCORD_TOKEN set");
    assert_eq!(loaded.token, "test-token-only");
    assert_eq!(loaded.workers, default_cfg.workers);
    assert_eq!(loaded.database, default_cfg.database);
    assert_eq!(loaded.discord, default_cfg.discord);
    assert_eq!(loaded.logging, default_cfg.logging);
    assert_eq!(loaded.moderation, default_cfg.moderation);
    assert_eq!(loaded.security, default_cfg.security);
    assert_eq!(loaded.tickets, default_cfg.tickets);
    assert_eq!(loaded.snapshots, default_cfg.snapshots);
}

#[tokio::test]
async fn r2_load_async_parses_overrides_from_temp_env_file() {
    let sb = EnvSandbox::new();
    let env_path = sb.dir().join("audit_override.env");
    let content = r#"
DISCORD_TOKEN=async-tok-777
BOT_NAME=AuditBot
DB_PATH=/tmp/audit.db
LOG_LEVEL=warn
BAN_EXPIRY_INTERVAL=45s
SESSION_MAX_MESSAGES=320

SNAPSHOT_INTERVAL=120s
DB_BUSY_TIMEOUT_MS=9000
DB_SYNCHRONOUS=full
GLOBAL_SNAPSHOT_LIMIT=60

DEFAULT_EMBED_COLOR=#1A2B3C
DISCORD_API_STEP_DELAY=150ms
DISCORD_API_MAX_RETRIES=7
DISCORD_API_MAX_BACKOFF=12s
DISCORD_DEFAULT_RETRY_AFTER_MS=2500
CONFIRMATION_TTL=90s

LOG_MAX_CACHED_MESSAGES_PER_GUILD=800
LOG_MOD_ACTION_DEDUP_TTL=25s
LOG_DISPATCHER_QUEUE_SIZE=512
LOG_MOD_DISPATCHER_QUEUE_SIZE=256
LOG_CHANNEL_BACKOFF_THRESHOLD=5
LOG_CHANNEL_BACKOFF_DURATION=45s
LOG_MAX_BULK_DELETE_SNIPPETS=15
LOG_MAX_BULK_DELETE_SNIPPET_CHARS=200

MOD_RECENT_WARNINGS_LIMIT=20
ONBOARDING_DEFAULT_WELCOME_MESSAGE=Hello {user} at {server}
ONBOARDING_DEFAULT_ROLE_MENU_TITLE=Pick Your Roles

SECURITY_QUARANTINE_ROLE_NAME=Isolated
SECURITY_JAIL_ROLE_NAME=TimeoutRoom
SECURITY_RESTRICTION_ROLE_COLOR=0x445566
SECURITY_FILTER_TIMEOUT_DURATION=15m
SECURITY_HONEYPOT_CHANNEL_NAME=trap-room
SECURITY_HONEYPOT_DELETE_DAYS=4
SECURITY_ANTIRAID_MAX_GUILDS=512
ANTINUKE_MAX_SEEN_AUDIT_IDS=750
ANTINUKE_MAX_AUDIT_AGE=45s
ANTINUKE_MAX_TRACKED_WINDOWS=4096
ANTINUKE_WEBHOOK_FETCH_LIMIT=75
ANTINUKE_AUDIT_FETCH_LIMIT=25
SECURITY_EXTRA_DANGEROUS_EXTENSIONS=.iso,.dmg
SECURITY_EXTRA_PHISHING_DOMAINS=evil-example.test,bad-login.test
SECURITY_EXTRA_PROTECTED_BRANDS=mybrand,otherbrand

TICKETS_MAX_OPEN_PER_USER=5
TICKETS_TRANSCRIPT_FETCH_LIMIT=250

SNAPSHOT_LIST_DISPLAY_LIMIT=12
SNAPSHOT_TEMPLATE_VOICE_BITRATE=96000
"#;
    fs::write(&env_path, content).expect("write temp env file");
    std::env::set_var("ENV_FILE", &env_path);

    let cfg = load_async().await.expect("load_async should succeed");
    assert_eq!(cfg.token, "async-tok-777");
    assert_eq!(cfg.bot_name, "AuditBot");
    assert_eq!(cfg.db_path, "/tmp/audit.db");
    assert_eq!(cfg.log_level, LogLevel::Warn);
    assert_eq!(cfg.ban_expiry_interval, Duration::from_secs(45));
    assert_eq!(cfg.session_max_messages, 320);

    assert_eq!(cfg.workers.snapshot_interval, Duration::from_secs(120));
    assert_eq!(cfg.database.busy_timeout_ms, 9000);
    assert_eq!(cfg.database.synchronous_mode, "FULL");
    assert_eq!(cfg.database.global_snapshot_limit, 60);

    assert_eq!(cfg.discord.default_embed_color, 0x1A2B3C);
    assert_eq!(cfg.discord.api_step_delay, Duration::from_millis(150));
    assert_eq!(cfg.discord.api_max_retries, 7);
    assert_eq!(cfg.discord.api_max_backoff, Duration::from_secs(12));
    assert_eq!(cfg.discord.api_default_retry_after_ms, 2500);
    assert_eq!(cfg.discord.confirmation_ttl, Duration::from_secs(90));

    assert_eq!(cfg.logging.max_cached_messages_per_guild, 800);
    assert_eq!(cfg.logging.mod_action_dedup_ttl, Duration::from_secs(25));
    assert_eq!(cfg.logging.dispatcher_queue_size, 512);
    assert_eq!(cfg.logging.mod_dispatcher_queue_size, 256);
    assert_eq!(cfg.logging.channel_backoff_threshold, 5);
    assert_eq!(
        cfg.logging.channel_backoff_duration,
        Duration::from_secs(45)
    );
    assert_eq!(cfg.logging.max_bulk_delete_snippets, 15);
    assert_eq!(cfg.logging.max_bulk_delete_snippet_chars, 200);

    assert_eq!(cfg.moderation.recent_warnings_limit, 20);
    assert_eq!(
        cfg.moderation.default_welcome_message,
        "Hello {user} at {server}"
    );
    assert_eq!(cfg.moderation.default_role_menu_title, "Pick Your Roles");

    assert_eq!(cfg.security.quarantine_role_name, "Isolated");
    assert_eq!(cfg.security.jail_role_name, "TimeoutRoom");
    assert_eq!(cfg.security.restriction_role_color, 0x445566);
    assert_eq!(
        cfg.security.filter_timeout_duration,
        Duration::from_secs(900)
    );
    assert_eq!(cfg.security.honeypot_channel_name, "trap-room");
    assert_eq!(cfg.security.honeypot_ban_delete_days, 4);
    assert_eq!(cfg.security.antiraid_max_tracked_guilds, 512);
    assert_eq!(cfg.security.antinuke_max_seen_audit_ids, 750);
    assert_eq!(cfg.security.antinuke_max_audit_age, Duration::from_secs(45));
    assert_eq!(cfg.security.antinuke_max_tracked_windows, 4096);
    assert_eq!(cfg.security.antinuke_webhook_fetch_limit, 75);
    assert_eq!(cfg.security.antinuke_audit_fetch_limit, 25);
    assert_eq!(
        cfg.security.extra_dangerous_extensions,
        vec![".iso", ".dmg"]
    );
    assert_eq!(
        cfg.security.extra_phishing_domains,
        vec!["evil-example.test", "bad-login.test"]
    );
    assert_eq!(
        cfg.security.extra_protected_brands,
        vec!["mybrand", "otherbrand"]
    );

    assert_eq!(cfg.tickets.max_open_per_user, 5);
    assert_eq!(cfg.tickets.transcript_fetch_limit, 250);

    assert_eq!(cfg.snapshots.list_display_limit, 12);
    assert_eq!(cfg.snapshots.template_voice_bitrate, 96_000);
}

#[tokio::test]
async fn r2_build_app_from_config_wires_operational_settings() {
    let db = open_memory_db();
    let cfg = Config {
        bot_name: "ConfiguredBot".to_string(),
        database: kekse_bot::config::DatabaseConfig {
            global_snapshot_limit: 5,
            ..Default::default()
        },
        discord: kekse_bot::config::DiscordRuntimeConfig {
            default_embed_color: 0x123456,
            ..Default::default()
        },
        tickets: kekse_bot::config::TicketsConfig {
            max_open_per_user: 1,
            ..Default::default()
        },
        snapshots: kekse_bot::config::SnapshotsConfig {
            list_display_limit: 2,
            ..Default::default()
        },
        ..Default::default()
    };

    let app = build_app_from_config(db, &cfg);
    let client = Arc::new(FakeClient::new("bot-1"));
    {
        let mut st = client.state.lock().unwrap();
        st.guild_names
            .insert("guild-1".to_string(), "Config Guild".to_string());
        st.guild_owners
            .insert("guild-1".to_string(), "admin-1".to_string());
        st.member_permissions.insert(
            ("guild-1".to_string(), "bot-1".to_string()),
            Ok(Permissions::ADMINISTRATOR),
        );
    }

    // 1. database.global_snapshot_limit is wired into SnapshotRepo
    assert_eq!(app.snapshots_repo.global_limit(), 5);
    let quota_err = app
        .snapshots_repo
        .set_quotas(SnapshotQuota {
            guild_id: "guild-1".to_string(),
            hourly_quota: 2,
            daily_quota: 2,
            weekly_quota: 2,
            yearly_quota: 0,
        })
        .await
        .expect_err("quotas totaling 6 should exceed global_snapshot_limit=5");
    assert!(quota_err.to_string().contains("5"));

    // 2. default_embed_color is wired into handlers (check /rules view embed color)
    app.router
        .handle_interaction(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "ch-1",
                "user-1",
                "rules",
                0,
                vec![CommandOption {
                    name: "view".to_string(),
                    value: CommandOptionValue::SubCommand(Vec::new()),
                }],
            ),
        )
        .await;
    let rules_resp = client.responses();
    assert_eq!(rules_resp.len(), 1);
    let rules_embed = &rules_resp[0]
        .resp
        .data
        .as_ref()
        .expect("response data")
        .embeds[0];
    assert_eq!(rules_embed.color, Some(0x123456));

    // 3. tickets.max_open_per_user = 1 enforced via ticket_ui:open:<slug>
    app.tickets_repo
        .upsert_category(
            NewTicketCategory {
                guild_id: "guild-1".to_string(),
                slug: "support".to_string(),
                name: "Support".to_string(),
                description: "Help".to_string(),
                enabled: true,
                ..Default::default()
            },
            1000,
        )
        .await
        .expect("upsert ticket category");

    app.router
        .handle_interaction(
            client.clone(),
            new_component_interaction(
                "int-ticket-1",
                "guild-1",
                "ch-1",
                "user-10",
                0,
                "ticket_ui:open:support",
                Vec::new(),
            ),
        )
        .await;
    assert_eq!(
        app.tickets_repo
            .count_open_tickets_by_opener("guild-1", "user-10")
            .await
            .expect("count_open"),
        1
    );

    let before_resps = client.responses().len();
    app.router
        .handle_interaction(
            client.clone(),
            new_component_interaction(
                "int-ticket-2",
                "guild-1",
                "ch-1",
                "user-10",
                0,
                "ticket_ui:open:support",
                Vec::new(),
            ),
        )
        .await;
    let all_resps = client.responses();
    assert_eq!(all_resps.len(), before_resps + 1);
    let limit_msg = &all_resps[before_resps].resp.data.as_ref().unwrap().content;
    assert!(
        limit_msg.contains("maximum 1"),
        "expected max_open_per_user=1 message, got: {limit_msg}"
    );

    // 4. snapshots.list_display_limit = 2 limits rendered entries in /snapshot list
    for i in 1..=3 {
        app.router
            .handle_interaction(
                client.clone(),
                new_slash_interaction(
                    "guild-1",
                    "ch-1",
                    "admin-1",
                    "snapshot",
                    Permissions::ADMINISTRATOR,
                    vec![CommandOption {
                        name: "create".to_string(),
                        value: CommandOptionValue::SubCommand(vec![CommandOption {
                            name: "label".to_string(),
                            value: CommandOptionValue::String(format!("snap-{i}")),
                        }]),
                    }],
                ),
            )
            .await;
    }

    let before_list = client.responses().len();
    app.router
        .handle_interaction(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "ch-1",
                "admin-1",
                "snapshot",
                Permissions::ADMINISTRATOR,
                vec![CommandOption {
                    name: "list".to_string(),
                    value: CommandOptionValue::SubCommand(Vec::new()),
                }],
            ),
        )
        .await;

    let resps = client.responses();
    let list_embed = &resps[before_list]
        .resp
        .data
        .as_ref()
        .expect("list response data")
        .embeds[0];
    assert_eq!(list_embed.color, Some(0x123456));
    assert!(
        list_embed.title.contains("(3/5)"),
        "title={}",
        list_embed.title
    );
    assert_eq!(
        list_embed.description.lines().count(),
        2,
        "expected list_display_limit=2 lines, got:\n{}",
        list_embed.description
    );
}

#[test]
fn r2_env_example_documents_all_new_config_vars_without_secrets() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let env_example =
        fs::read_to_string(manifest_dir.join(".env.example")).expect("read .env.example");

    // Ensure DISCORD_TOKEN in .env.example has an empty value (no secret committed).
    let token_line = env_example
        .lines()
        .find(|l| l.trim_start().starts_with("DISCORD_TOKEN="))
        .expect("DISCORD_TOKEN= line in .env.example");
    assert_eq!(token_line.trim(), "DISCORD_TOKEN=");

    for key in ALL_CONFIG_ENV_VARS {
        assert!(
            env_example.contains(key),
            ".env.example missing documented env var {key}"
        );
    }
}

#[tokio::test]
async fn r3_sqlite_open_with_config_and_concurrent_call_call_mut_without_deadlock() {
    let temp_dir = TempDir::new().expect("create tempdir");
    let db_path = temp_dir.path().join("concurrent.db");
    let db = SqliteDb::open_with_config(db_path.to_str().unwrap(), 5000, "NORMAL")
        .expect("open_with_config");
    db.migrate().expect("migrate");

    let mut handles = Vec::new();
    for i in 0..24_usize {
        let db = db.clone();
        handles.push(tokio::spawn(async move {
            let gid = format!("guild-{i}");
            db.call_mut(move |conn| {
                conn.execute(
                    "INSERT INTO guild_settings (guild_id, bot_nickname) VALUES (?1, 'ok')",
                    [&gid],
                )?;
                Ok(())
            })
            .await?;

            let gid_read = format!("guild-{i}");
            let nick: String = db
                .call(move |conn| {
                    let n: String = conn.query_row(
                        "SELECT bot_nickname FROM guild_settings WHERE guild_id = ?1",
                        [&gid_read],
                        |r| r.get(0),
                    )?;
                    Ok(n)
                })
                .await?;
            assert_eq!(nick, "ok");
            Ok::<_, StoreError>(())
        }));
    }

    tokio::time::timeout(Duration::from_secs(10), async {
        for h in handles {
            h.await.expect("join").expect("db op");
        }
    })
    .await
    .expect("concurrent sqlite call/call_mut should not deadlock");

    let total: i64 = db
        .call(|conn| {
            let c: i64 = conn.query_row("SELECT COUNT(*) FROM guild_settings", [], |r| r.get(0))?;
            Ok(c)
        })
        .await
        .expect("count rows");
    assert_eq!(total, 24);
}

#[tokio::test]
async fn r3_repo_cache_coherence_under_concurrent_cold_reads_and_writes() {
    let temp_dir = TempDir::new().expect("create tempdir");
    let db_path = temp_dir.path().join("cache_coherence.db");
    let db = SqliteDb::open_with_config(db_path.to_str().unwrap(), 5000, "NORMAL")
        .expect("open_with_config");
    db.migrate().expect("migrate");

    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let logs = Arc::new(LogRepo::new(db.clone()));
    let security = Arc::new(SecurityRepo::new(db.clone()));

    for round in 0..10_u32 {
        let gid = format!("coh-guild-{round}");
        let mut tasks = Vec::new();

        for reader_idx in 0..4 {
            let g_repo = guilds.clone();
            let l_repo = logs.clone();
            let s_repo = security.clone();
            let gid = gid.clone();
            tasks.push(tokio::spawn(async move {
                if reader_idx % 2 == 0 {
                    tokio::task::yield_now().await;
                }
                let _ = g_repo.get(&gid).await.expect("guild cold get");
                let _ = l_repo.get(&gid).await.expect("log cold get");
                let _ = s_repo.get_settings(&gid).await.expect("sec cold get");
            }));
        }

        {
            let g_repo = guilds.clone();
            let l_repo = logs.clone();
            let s_repo = security.clone();
            let gid = gid.clone();
            tasks.push(tokio::spawn(async move {
                g_repo
                    .upsert(GuildSettings {
                        guild_id: gid.clone(),
                        modlog_channel_id: format!("mod-ch-{round}"),
                        ..Default::default()
                    })
                    .await
                    .expect("guild upsert");

                l_repo
                    .set_single_channel(&gid, &format!("log-ch-{round}"))
                    .await
                    .expect("log set_single_channel");
                l_repo
                    .set_category_enabled(&gid, LogCategory::Moderation, false)
                    .await
                    .expect("log set_category_enabled");

                let mut sec = SecuritySettings::default_for(gid);
                sec.link_filter_enabled = true;
                sec.security_log_channel_id = format!("sec-ch-{round}");
                s_repo
                    .upsert_settings(sec)
                    .await
                    .expect("security upsert_settings");
            }));
        }

        for t in tasks {
            t.await.expect("task join");
        }

        // Fresh uncached repos read authoritative SQLite state; cached repos must match exactly.
        let fresh_guilds = GuildRepo::new(db.clone());
        let fresh_logs = LogRepo::new(db.clone());
        let fresh_security = SecurityRepo::new(db.clone());

        assert_eq!(
            guilds.get(&gid).await.unwrap(),
            fresh_guilds.get(&gid).await.unwrap(),
            "GuildRepo cache diverged for {gid}"
        );
        assert_eq!(
            logs.get(&gid).await.unwrap(),
            fresh_logs.get(&gid).await.unwrap(),
            "LogRepo cache diverged for {gid}"
        );
        assert_eq!(
            security.get_settings(&gid).await.unwrap(),
            fresh_security.get_settings(&gid).await.unwrap(),
            "SecurityRepo cache diverged for {gid}"
        );
    }
}

#[tokio::test]
async fn r1_discord_error_from_serenity_vs_ban_op_404_scoping() {
    // 1. Non-ban 404 (code 10008 Unknown Message) via HTTP must map to NotFound, not UnknownBan.
    let proxy_msg = spawn_one_shot_http_server(
        "404 Not Found",
        r#"{"code":10008,"message":"Unknown Message"}"#,
    );
    let http_msg = Arc::new(
        HttpBuilder::new("Bot test-token")
            .proxy(&proxy_msg)
            .ratelimiter_disabled(true)
            .build(),
    );
    let raw_msg_err = http_msg
        .delete_message(ChannelId::new(100), MessageId::new(200), None)
        .await
        .expect_err("expected 404 error from mock server");

    let mapped_general = DiscordError::from_serenity(raw_msg_err);
    assert!(
        matches!(mapped_general, DiscordError::NotFound { code: 10008, .. }),
        "expected DiscordError::NotFound(10008), got {mapped_general:?}"
    );
    assert!(!mapped_general.is_unknown_ban());
    assert!(mapped_general.is_not_found());

    // Same via SerenityAdapter::message_delete
    let proxy_adapter_msg = spawn_one_shot_http_server(
        "404 Not Found",
        r#"{"code":10008,"message":"Unknown Message"}"#,
    );
    let adapter_msg = SerenityAdapter::new(
        Arc::new(Cache::default()),
        Arc::new(
            HttpBuilder::new("Bot test-token")
                .proxy(&proxy_adapter_msg)
                .ratelimiter_disabled(true)
                .build(),
        ),
    );
    let adapter_msg_err = adapter_msg
        .message_delete("100", "200")
        .await
        .expect_err("expected 404 error");
    assert!(matches!(
        adapter_msg_err,
        DiscordError::NotFound { code: 10008, .. }
    ));
    assert!(!adapter_msg_err.is_unknown_ban());

    // 2. Ban delete 404 (even without 10026 code, or with 10026) maps to UnknownBan via from_serenity_ban_op.
    let proxy_ban =
        spawn_one_shot_http_server("404 Not Found", r#"{"code":0,"message":"404: Not Found"}"#);
    let http_ban = Arc::new(
        HttpBuilder::new("Bot test-token")
            .proxy(&proxy_ban)
            .ratelimiter_disabled(true)
            .build(),
    );
    let raw_ban_err = http_ban
        .remove_ban(GuildId::new(10), UserId::new(20), None)
        .await
        .expect_err("expected 404 error from mock server");
    let mapped_ban = DiscordError::from_serenity_ban_op(raw_ban_err);
    assert_eq!(mapped_ban, DiscordError::UnknownBan);

    // Same via SerenityAdapter::guild_ban_delete
    let proxy_adapter_ban =
        spawn_one_shot_http_server("404 Not Found", r#"{"code":10026,"message":"Unknown Ban"}"#);
    let adapter_ban = SerenityAdapter::new(
        Arc::new(Cache::default()),
        Arc::new(
            HttpBuilder::new("Bot test-token")
                .proxy(&proxy_adapter_ban)
                .ratelimiter_disabled(true)
                .build(),
        ),
    );
    let adapter_ban_err = adapter_ban
        .guild_ban_delete("10", "20")
        .await
        .expect_err("expected UnknownBan");
    assert_eq!(adapter_ban_err, DiscordError::UnknownBan);
}

#[tokio::test]
async fn r1_validate_moderation_target_with_options_fails_closed_and_allows_system_invoker() {
    let client = Arc::new(FakeClient::new("bot-1"));
    {
        let mut st = client.state.lock().unwrap();
        st.guild_owners
            .insert("guild-1".to_string(), "owner-1".to_string());
        st.member_permissions.insert(
            ("guild-1".to_string(), "bot-1".to_string()),
            Ok(Permissions::BAN_MEMBERS
                | Permissions::KICK_MEMBERS
                | Permissions::MODERATE_MEMBERS),
        );
        st.member_positions.insert(
            ("guild-1".to_string(), "bot-1".to_string()),
            Ok((50, false)),
        );
        st.member_positions.insert(
            ("guild-1".to_string(), "mod-1".to_string()),
            Ok((20, false)),
        );
        st.member_positions.insert(
            ("guild-1".to_string(), "target-ok".to_string()),
            Ok((5, false)),
        );
        st.member_positions.insert(
            ("guild-1".to_string(), "target-transient".to_string()),
            Err(DiscordError::Api("upstream timeout".to_string())),
        );
        st.member_positions.insert(
            ("guild-1".to_string(), "target-left".to_string()),
            Err(DiscordError::NotFound {
                code: 10007,
                message: "Unknown Member".to_string(),
            }),
        );
        st.member_positions.insert(
            ("guild-1".to_string(), "target-above-bot".to_string()),
            Ok((90, false)),
        );
    }

    // 1. Transient lookup failure MUST fail closed regardless of allow_non_member.
    assert!(validate_moderation_target_with_options(
        client.as_ref(),
        "guild-1",
        "mod-1",
        "target-transient",
        Permissions::BAN_MEMBERS,
        false,
        true,
    )
    .await
    .is_err());

    assert!(validate_moderation_target_with_options(
        client.as_ref(),
        "guild-1",
        "mod-1",
        "target-transient",
        Permissions::KICK_MEMBERS,
        false,
        false,
    )
    .await
    .is_err());

    // 2. Non-member is allowed when allow_non_member=true (ban/unban) and rejected when false (kick/warn).
    assert!(validate_moderation_target_with_options(
        client.as_ref(),
        "guild-1",
        "mod-1",
        "target-left",
        Permissions::BAN_MEMBERS,
        false,
        true,
    )
    .await
    .is_ok());

    assert!(validate_moderation_target_with_options(
        client.as_ref(),
        "guild-1",
        "mod-1",
        "target-left",
        Permissions::KICK_MEMBERS,
        false,
        false,
    )
    .await
    .is_err());

    // 3. "system" invoker is allowed without invoker role lookup, while still enforcing bot hierarchy.
    assert!(validate_moderation_target_with_options(
        client.as_ref(),
        "guild-1",
        "system",
        "target-ok",
        Permissions::MODERATE_MEMBERS,
        true,
        false,
    )
    .await
    .is_ok());

    assert!(validate_moderation_target_with_options(
        client.as_ref(),
        "guild-1",
        "system",
        "target-above-bot",
        Permissions::MODERATE_MEMBERS,
        true,
        false,
    )
    .await
    .is_err());
}

#[tokio::test]
async fn r1_ticket_repo_create_ticket_atomic_with_limit_enforces_cap_concurrently() {
    let temp_dir = TempDir::new().expect("create tempdir");
    let db_path = temp_dir.path().join("tickets_concurrent.db");
    let db = SqliteDb::open_with_config(db_path.to_str().unwrap(), 5000, "NORMAL")
        .expect("open_with_config");
    db.migrate().expect("migrate");

    let repo = Arc::new(TicketRepo::new(db));
    let cat = repo
        .upsert_category(
            NewTicketCategory {
                guild_id: "g1".to_string(),
                slug: "support".to_string(),
                name: "Support".to_string(),
                enabled: true,
                ..Default::default()
            },
            1000,
        )
        .await
        .expect("upsert category");

    let mut handles = Vec::new();
    for i in 0..10_usize {
        let repo = repo.clone();
        let cat_id = cat.id;
        handles.push(tokio::spawn(async move {
            repo.create_ticket_atomic_with_limit(
                "g1",
                cat_id,
                &format!("ch-t-{i}"),
                "opener-1",
                &[],
                2000 + i as i64,
                3,
            )
            .await
        }));
    }

    let mut successes = 0_usize;
    let mut validation_failures = 0_usize;
    for h in handles {
        match h.await.expect("join") {
            Ok(_) => successes += 1,
            Err(StoreError::Validation(msg)) if msg.contains("maximum 3") => {
                validation_failures += 1;
            }
            Err(other) => panic!("unexpected error: {other:?}"),
        }
    }

    assert_eq!(successes, 3, "expected exactly 3 tickets created");
    assert_eq!(validation_failures, 7, "expected 7 cap rejections");
    assert_eq!(
        repo.count_open_tickets_by_opener("g1", "opener-1")
            .await
            .expect("count_open"),
        3
    );
}

#[tokio::test]
async fn r1_link_filter_cyrillic_homograph_and_bypass_snowflake_validation() {
    // 1. Pure-Cyrillic homograph domains must be blocked (no mixed-script label needed).
    let settings = SecuritySettings {
        guild_id: "g1".to_string(),
        link_filter_enabled: true,
        phishing_block_enabled: true,
        ..Default::default()
    };

    for url in [
        "https://ԁіѕсогԁ.xyz/claim",
        "https://ѕтеамроԝегеԁ.ru/free",
        "https://ԁіѕсогԁ.соm/login",
    ] {
        let outcome = check_content_links(url, &settings);
        assert!(
            outcome.blocked,
            "expected pure-Cyrillic homograph {url} to be blocked, got {outcome:?}"
        );
        assert_eq!(outcome.category, LinkViolationKind::PunycodeOrHomograph);
    }

    // Sanity: legitimate ASCII URL still allowed
    assert!(!check_content_links("https://discord.com/channels/1/2", &settings).blocked);

    // 2. Bypass target validation rejects non-snowflake IDs directly and via /bypass add.
    assert!(parse_target_id("123456789012345678").is_ok());
    assert!(parse_target_id("<@&123456789012345678>").is_ok());
    assert!(parse_target_id("not-a-snowflake").is_err());
    assert!(parse_target_id("everyone").is_err());
    assert!(parse_target_id("0").is_err());
    assert!(parse_target_id("123abc").is_err());

    let db = open_memory_db();
    let sec_repo = Arc::new(SecurityRepo::new(db.clone()));
    let guild_repo = Arc::new(GuildRepo::new(db));
    let bypass_svc = BypassService::with_deps(sec_repo.clone(), Some(guild_repo), None);
    let client = Arc::new(FakeClient::new("bot-1"));
    {
        let mut st = client.state.lock().unwrap();
        st.guild_roles.insert("guild-1".to_string(), Vec::new());
    }

    bypass_svc
        .handle_bypass_command(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "ch-1",
                "admin-1",
                "bypass",
                Permissions::ADMINISTRATOR,
                vec![CommandOption {
                    name: "add".to_string(),
                    value: CommandOptionValue::SubCommand(vec![
                        CommandOption {
                            name: "scope".to_string(),
                            value: CommandOptionValue::String("link_filter".to_string()),
                        },
                        CommandOption {
                            name: "role".to_string(),
                            value: CommandOptionValue::String("not-a-snowflake".to_string()),
                        },
                    ]),
                }],
            ),
        )
        .await;

    let resps = client.responses();
    assert_eq!(resps.len(), 1);
    let msg = &resps[0].resp.data.as_ref().unwrap().content;
    assert!(
        msg.contains("not found") || msg.contains("snowflake") || msg.contains("valid role"),
        "expected rejection for non-snowflake role, got: {msg}"
    );
    assert!(
        sec_repo
            .list_whitelist("guild-1")
            .await
            .expect("list_whitelist")
            .is_empty(),
        "non-snowflake bypass target must not be persisted"
    );
}

#[tokio::test]
async fn r1_bot_transport_action_row_and_retry_after_regressions() {
    // 1. try_to_serenity_action_row returns None when row has only Link buttons missing url and custom_id.
    let invalid_link_row = ActionRow {
        components: vec![
            Component::Button {
                custom_id: String::new(),
                label: "Missing both".to_string(),
                style: ButtonStyle::Link,
                disabled: false,
                url: None,
            },
            Component::Button {
                custom_id: String::new(),
                label: "Blank url".to_string(),
                style: ButtonStyle::Link,
                disabled: false,
                url: Some("   ".to_string()),
            },
        ],
    };
    assert!(try_to_serenity_action_row(invalid_link_row.clone()).is_none());

    // 2. to_serenity_action_row never produces an empty components: [] array.
    match to_serenity_action_row(invalid_link_row) {
        CreateActionRow::Buttons(btns) => {
            assert_eq!(btns.len(), 1);
            let json = serde_json::to_value(&btns[0]).expect("serialize placeholder button");
            assert_eq!(json["style"], 2);
            assert_eq!(json["disabled"], true);
        }
        other => panic!("expected CreateActionRow::Buttons, got {other:?}"),
    }

    // Mixed invalid link + valid primary button drops only the invalid link button.
    let mixed_row = ActionRow {
        components: vec![
            Component::Button {
                custom_id: String::new(),
                label: "Broken".to_string(),
                style: ButtonStyle::Link,
                disabled: false,
                url: None,
            },
            Component::Button {
                custom_id: "valid_btn".to_string(),
                label: "Valid".to_string(),
                style: ButtonStyle::Primary,
                disabled: false,
                url: None,
            },
        ],
    };
    match try_to_serenity_action_row(mixed_row) {
        Some(CreateActionRow::Buttons(btns)) => assert_eq!(btns.len(), 1),
        other => panic!("expected Some(Buttons(1)), got {other:?}"),
    }

    // 3. DiscordError::from_serenity / from_serenity_with_default_retry parses .5 (500ms) and -1 (fallback).
    let proxy_dot5 = spawn_one_shot_http_server(
        "429 Too Many Requests",
        r#"{"code":0,"message":"You are being rate limited. retry_after: .5"}"#,
    );
    let http_dot5 = HttpBuilder::new("Bot test-token")
        .proxy(&proxy_dot5)
        .ratelimiter_disabled(true)
        .build();
    let err_dot5 = http_dot5
        .delete_message(ChannelId::new(100), MessageId::new(200), None)
        .await
        .expect_err("expected 429 from mock server");
    let mapped_dot5 = DiscordError::from_serenity(err_dot5);
    assert!(
        matches!(
            mapped_dot5,
            DiscordError::RateLimited {
                retry_after_ms: 500,
                ..
            }
        ),
        "expected 500ms for retry_after .5, got {mapped_dot5:?}"
    );
    assert_eq!(
        mapped_dot5.rate_limit_retry_after(),
        Some(Duration::from_millis(500))
    );

    let proxy_neg1 = spawn_one_shot_http_server(
        "429 Too Many Requests",
        r#"{"code":0,"message":"retry_after: -1"}"#,
    );
    let http_neg1 = HttpBuilder::new("Bot test-token")
        .proxy(&proxy_neg1)
        .ratelimiter_disabled(true)
        .build();
    let err_neg1 = http_neg1
        .delete_message(ChannelId::new(100), MessageId::new(201), None)
        .await
        .expect_err("expected 429 from mock server");
    let mapped_neg1 = DiscordError::from_serenity_with_default_retry(err_neg1, 1350);
    assert!(
        matches!(
            mapped_neg1,
            DiscordError::RateLimited {
                retry_after_ms: 1350,
                ..
            }
        ),
        "expected fallback 1350ms for retry_after -1, got {mapped_neg1:?}"
    );
}

struct NilSessionBotClient;

#[async_trait]
impl DiscordClient for NilSessionBotClient {
    fn bot_user_id(&self) -> String {
        "999000111222333444".to_string()
    }
    fn guild_name(&self, _guild_id: &str) -> String {
        String::new()
    }
    fn channel_name(&self, _channel_id: &str) -> String {
        String::new()
    }
    fn role_name(&self, _guild_id: &str, _role_id: &str) -> String {
        String::new()
    }
    async fn interaction_respond(
        &self,
        _: &Interaction,
        _: InteractionResponse,
    ) -> Result<(), DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn interaction_response_edit(
        &self,
        _: &Interaction,
        _: &str,
    ) -> Result<(), DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn followup_message_create(
        &self,
        _: &Interaction,
        _: bool,
        _: &str,
    ) -> Result<(), DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn channel_message_send(&self, _: &str, _: &str) -> Result<(), DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn channel_message_send_embed(&self, _: &str, _: Embed) -> Result<(), DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn channel_message_send_complex(
        &self,
        _: &str,
        _: MessageSend,
    ) -> Result<(), DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn guild_ban_create_with_reason(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: u8,
    ) -> Result<(), DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn guild_ban_delete(&self, _: &str, _: &str) -> Result<(), DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn guild_member_delete_with_reason(
        &self,
        _: &str,
        _: &str,
        _: &str,
    ) -> Result<(), DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn guild_member_timeout(
        &self,
        _: &str,
        _: &str,
        _: Option<DateTime<Utc>>,
    ) -> Result<(), DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn guild_member_role_add(&self, _: &str, _: &str, _: &str) -> Result<(), DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn guild_member_role_remove(
        &self,
        _: &str,
        _: &str,
        _: &str,
    ) -> Result<(), DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn member_has_role(&self, _: &str, _: &str, _: &str) -> Result<bool, DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn guild_member_nickname(&self, _: &str, _: &str, _: &str) -> Result<(), DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn guild_owner_id(&self, _: &str) -> Result<String, DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn member_highest_role_position(
        &self,
        _: &str,
        _: &str,
    ) -> Result<(i64, bool), DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn guild_member_permissions(&self, _: &str, _: &str) -> Result<u64, DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn role_info(&self, _: &str, _: &str) -> Result<RoleInfo, DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn channel_guild_id(&self, _: &str) -> Result<String, DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn user_channel_permissions(&self, _: &str, _: &str) -> Result<u64, DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn message_delete(&self, _: &str, _: &str) -> Result<(), DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn messages_bulk_delete(&self, _: &str, _: &[String]) -> Result<(), DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn channel_messages_list(
        &self,
        _: &str,
        _: u16,
    ) -> Result<Vec<ChannelMessageInfo>, DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn channel_message_send_with_attachment(
        &self,
        _: &str,
        _: MessageSend,
        _: &str,
        _: Vec<u8>,
    ) -> Result<(), DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn guild_channels_list(&self, _: &str) -> Result<Vec<ChannelInfo>, DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn guild_channel_create(
        &self,
        _: &str,
        _: CreateChannelSpec,
    ) -> Result<ChannelInfo, DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn guild_channel_delete(&self, _: &str) -> Result<(), DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn channel_permission_overwrite_set(
        &self,
        _: &str,
        _: PermissionOverwriteData,
    ) -> Result<(), DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn channel_permission_overwrite_delete(
        &self,
        _: &str,
        _: &str,
        _: u8,
    ) -> Result<(), DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn guild_roles_list(&self, _: &str) -> Result<Vec<GuildRoleDetails>, DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn guild_role_create(
        &self,
        _: &str,
        _: GuildRoleSpec,
    ) -> Result<GuildRoleDetails, DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn guild_role_edit(
        &self,
        _: &str,
        _: &str,
        _: GuildRoleSpec,
    ) -> Result<GuildRoleDetails, DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn guild_roles_reorder(
        &self,
        _: &str,
        _: &[RolePositionUpdate],
    ) -> Result<(), DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn guild_role_delete(&self, _: &str, _: &str) -> Result<(), DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn guild_member_roles_list(&self, _: &str, _: &str) -> Result<Vec<String>, DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn channel_webhooks_list(&self, _: &str) -> Result<Vec<WebhookInfo>, DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn webhook_delete(&self, _: &str) -> Result<(), DiscordError> {
        Err(DiscordError::NilSession)
    }
    async fn guild_audit_logs_list(
        &self,
        _: &str,
        _: Option<u8>,
        _: u8,
    ) -> Result<Vec<AuditLogEntryInfo>, DiscordError> {
        Err(DiscordError::NilSession)
    }
}

#[tokio::test]
async fn r1_escalation_infract_non_member_and_system_actor_nilsession_regressions() {
    let db = open_memory_db();
    let app = build_app(db, "Kekse");

    app.rules
        .set("guild-1", 1, "No spam")
        .await
        .expect("rules.set");
    app.security_repo
        .upsert_settings(SecuritySettings {
            guild_id: "guild-1".to_string(),
            escalation_enabled: true,
            ..Default::default()
        })
        .await
        .expect("upsert security settings");
    app.escalation_repo
        .set_rule_points("guild-1", 1, 50)
        .await
        .expect("set_rule_points");
    app.escalation_repo
        .upsert_tier("guild-1", 50, "warn", 0, None)
        .await
        .expect("upsert_tier");

    // 1. /infract rejects non-member (allow_non_member = false) without incrementing SQLite points.
    let client = Arc::new(FakeClient::new("bot-1"));
    {
        let mut st = client.state.lock().unwrap();
        st.guild_owners
            .insert("guild-1".to_string(), "owner-1".to_string());
        st.member_permissions.insert(
            ("guild-1".to_string(), "bot-1".to_string()),
            Ok(Permissions::MODERATE_MEMBERS),
        );
        st.member_positions.insert(
            ("guild-1".to_string(), "bot-1".to_string()),
            Ok((100, false)),
        );
        st.member_positions.insert(
            ("guild-1".to_string(), "mod-1".to_string()),
            Ok((20, false)),
        );
        st.member_positions.insert(
            ("guild-1".to_string(), "target-nonmember".to_string()),
            Err(DiscordError::NotFound {
                code: 10007,
                message: "Unknown Member".to_string(),
            }),
        );
    }

    app.router
        .handle_interaction(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "ch-1",
                "mod-1",
                "infract",
                Permissions::MODERATE_MEMBERS,
                vec![
                    CommandOption {
                        name: "user".to_string(),
                        value: CommandOptionValue::User("target-nonmember".to_string()),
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

    let edits = client.edits();
    assert!(!edits.is_empty(), "expected deferred reply edit");
    assert!(
        edits.last().unwrap().content.contains("not a member"),
        "expected non-member rejection, got: {}",
        edits.last().unwrap().content
    );
    assert_eq!(
        app.escalation_repo
            .get_user_points_decayed(
                "guild-1",
                "target-nonmember",
                0,
                Utc::now().timestamp_millis()
            )
            .await
            .expect("get_user_points_decayed"),
        0,
        "non-member /infract must NOT increment escalation points"
    );

    // 2. process_violation(..., "system", ...) succeeds under NilSession even when bot_user_id() is non-empty.
    let nil_client: Arc<dyn DiscordClient> = Arc::new(NilSessionBotClient);
    let outcome = app
        .escalation_svc
        .record_rule_violation(
            nil_client,
            "guild-1",
            "target-sys",
            "system",
            1,
            "automated filter violation",
        )
        .await
        .expect("process_violation with system actor under NilSession should succeed");
    assert!(
        outcome.is_some(),
        "expected warn tier summary from escalation under NilSession"
    );
    assert_eq!(
        app.escalation_repo
            .get_user_points_decayed("guild-1", "target-sys", 0, Utc::now().timestamp_millis())
            .await
            .expect("get_user_points_decayed"),
        50
    );
    assert_eq!(
        app.warnings
            .list_recent("guild-1", "target-sys", 10)
            .await
            .expect("warnings.list_recent")
            .len(),
        1
    );
}

#[tokio::test]
async fn r1_quarantine_release_fails_closed_and_preserves_failed_channels() {
    // 1. Transient member_has_role error fails closed without deleting restricted_members DB backup.
    let db = open_memory_db();
    let app = build_app(db, "Kekse");

    app.security_repo
        .upsert_settings(SecuritySettings {
            guild_id: "guild-1".to_string(),
            quarantine_role_id: "q-role-1".to_string(),
            ..Default::default()
        })
        .await
        .expect("upsert_settings");
    app.security_repo
        .upsert_restricted(RestrictedMember {
            guild_id: "guild-1".to_string(),
            user_id: "u-q1".to_string(),
            kind: "quarantine".to_string(),
            saved_roles: vec!["r-1".to_string()],
            overwritten_channel_ids: vec!["ch-1".to_string(), "ch-2".to_string()],
            moderator_id: "mod-1".to_string(),
            reason: "test".to_string(),
            created_at_ms: 1000,
        })
        .await
        .expect("upsert_restricted");

    let client = Arc::new(FakeClient::new("bot-1"));
    {
        let mut st = client.state.lock().unwrap();
        st.guild_owners
            .insert("guild-1".to_string(), "owner-1".to_string());
        st.member_permissions.insert(
            ("guild-1".to_string(), "bot-1".to_string()),
            Ok(Permissions::MANAGE_ROLES | Permissions::MANAGE_CHANNELS),
        );
        st.member_has_role_error = Some(DiscordError::Api("transient 503".to_string()));
    }

    app.router
        .handle_interaction(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "ch-1",
                "mod-1",
                "unquarantine",
                Permissions::MODERATE_MEMBERS,
                vec![CommandOption {
                    name: "user".to_string(),
                    value: CommandOptionValue::User("u-q1".to_string()),
                }],
            ),
        )
        .await;

    let edit1 = client.edits().last().expect("edit").content.clone();
    assert!(
        edit1.contains("Failed to verify quarantine role membership"),
        "expected member_has_role failure message, got: {edit1}"
    );
    let rec_after_role_err = app
        .security_repo
        .get_restricted("guild-1", "u-q1", "quarantine")
        .await
        .expect("get_restricted")
        .expect("restricted_members backup must be preserved on transient member_has_role error");
    assert_eq!(rec_after_role_err.saved_roles, vec!["r-1"]);
    assert_eq!(
        rec_after_role_err.overwritten_channel_ids,
        vec!["ch-1", "ch-2"]
    );

    // 2. Transient channel_permission_overwrite_delete error preserves only failed overwritten_channel_ids.
    {
        let mut st = client.state.lock().unwrap();
        st.member_has_role_error = None;
        st.member_roles.insert(
            ("guild-1".to_string(), "u-q1".to_string()),
            Default::default(),
        );
        st.guild_roles.insert(
            "guild-1".to_string(),
            vec![GuildRoleDetails {
                id: "r-1".to_string(),
                name: "Member".to_string(),
                position: 1,
                ..Default::default()
            }],
        );
        st.member_positions.insert(
            ("guild-1".to_string(), "bot-1".to_string()),
            Ok((50, false)),
        );
        // ch-1 succeeds, ch-2 fails transiently.
        st.overwrite_errors.push_back(Ok(()));
        st.overwrite_errors.push_back(Err(DiscordError::Api(
            "503 overwrite delete failed".to_string(),
        )));
    }

    app.router
        .handle_interaction(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "ch-1",
                "mod-1",
                "unquarantine",
                Permissions::MODERATE_MEMBERS,
                vec![CommandOption {
                    name: "user".to_string(),
                    value: CommandOptionValue::User("u-q1".to_string()),
                }],
            ),
        )
        .await;

    let edit2 = client.edits().last().expect("edit2").content.clone();
    assert!(
        edit2.contains("Failed to remove 1 channel overwrite"),
        "expected partial overwrite failure message, got: {edit2}"
    );
    let rec_after_ch_err = app
        .security_repo
        .get_restricted("guild-1", "u-q1", "quarantine")
        .await
        .expect("get_restricted")
        .expect("restricted_members backup must preserve failed overwritten_channel_ids");
    assert_eq!(rec_after_ch_err.overwritten_channel_ids, vec!["ch-2"]);
}

fn total_embed_chars(e: &Embed) -> usize {
    e.title.chars().count()
        + e.description.chars().count()
        + e.fields
            .iter()
            .map(|f| f.name.chars().count() + f.value.chars().count())
            .sum::<usize>()
        + e.footer.as_ref().map_or(0, |ft| ft.text.chars().count())
}

fn assert_embed_within_discord_bounds(label: &str, e: &Embed) {
    assert!(
        e.fields.len() <= 25,
        "{label}: fields.len()={} > 25",
        e.fields.len()
    );
    assert!(
        e.title.chars().count() <= 256,
        "{label}: title len={} > 256",
        e.title.chars().count()
    );
    assert!(
        e.description.chars().count() <= 4096,
        "{label}: description len={} > 4096",
        e.description.chars().count()
    );
    for (idx, f) in e.fields.iter().enumerate() {
        assert!(
            f.name.chars().count() <= 256,
            "{label}: field[{idx}].name len={} > 256",
            f.name.chars().count()
        );
        assert!(
            f.value.chars().count() <= 1024,
            "{label}: field[{idx}].value len={} > 1024",
            f.value.chars().count()
        );
    }
    if let Some(ft) = &e.footer {
        assert!(
            ft.text.chars().count() <= 2048,
            "{label}: footer len={} > 2048",
            ft.text.chars().count()
        );
    }
    let total = total_embed_chars(e);
    assert!(total <= 6000, "{label}: total_chars={total} > 6000");
}

#[tokio::test]
async fn r1_embed_bounds_across_moderation_onboarding_security_bypass_and_setup() {
    let db = open_memory_db();
    let app = build_app(db.clone(), "Kekse");

    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let warnings = Arc::new(WarningRepo::new(db.clone()));
    let rules = Arc::new(RuleRepo::new(db.clone()));
    rules.set("guild-1", 1, "Be respectful").await.unwrap();

    // Configure huge footer + titles exceeding 6000 combined chars across surfaces.
    let huge_footer = "ф".repeat(2048);
    let huge_title = "Ж".repeat(256);
    guilds
        .upsert(GuildSettings {
            guild_id: "guild-1".to_string(),
            modlog_channel_id: "modlog-1".to_string(),
            embed_footer: huge_footer.clone(),
            modlog_title: huge_title.clone(),
            ..Default::default()
        })
        .await
        .unwrap();

    let client = Arc::new(FakeClient::new("bot-1"));
    {
        let mut st = client.state.lock().unwrap();
        st.guild_owners
            .insert("guild-1".to_string(), "owner-1".to_string());
        st.member_permissions.insert(
            ("guild-1".to_string(), "bot-1".to_string()),
            Ok(Permissions::ALL),
        );
        st.member_positions.insert(
            ("guild-1".to_string(), "bot-1".to_string()),
            Ok((100, true)),
        );
        st.member_positions.insert(
            ("guild-1".to_string(), "mod-1".to_string()),
            Ok((50, false)),
        );
        st.member_positions.insert(
            ("guild-1".to_string(), "target-1".to_string()),
            Ok((5, false)),
        );
        for i in 1..=25_u64 {
            let rid = format!("1000000000000000{:02}", i);
            st.roles.insert(
                ("guild-1".to_string(), rid.clone()),
                Ok(RoleInfo {
                    id: rid,
                    name: format!("Role-{i}"),
                    position: 1,
                    managed: false,
                    permissions: 0,
                }),
            );
        }
    }

    // 1. ModerationService::log_mod_action fallback (audit = None) with huge reason + footer + title.
    let mod_no_audit = ModerationService::new(
        Some(guilds.clone()),
        Some(warnings.clone()),
        Some(rules.clone()),
    );
    let huge_reason = "R".repeat(3000);
    mod_no_audit
        .warn(
            client.clone(),
            "guild-1",
            "system",
            "target-1",
            1,
            &huge_reason,
        )
        .await
        .expect("mod_no_audit.warn");
    let mod_embeds = client.embeds();
    assert_eq!(mod_embeds.len(), 1);
    assert_embed_within_discord_bounds("ModerationService::log_mod_action", &mod_embeds[0].embed);
    assert!(
        mod_embeds[0]
            .embed
            .fields
            .iter()
            .any(|f| f.name == "Moderator" && f.value == "System"),
        "system moderator must render as System"
    );

    // 2. OnboardingService role menu with 25 roles + 256-char title + 2048-char footer.
    let onboarding_svc = OnboardingService::new(guilds.clone());
    let role_ids_csv = (1..=25_u64)
        .map(|i| format!("1000000000000000{:02}", i))
        .collect::<Vec<_>>()
        .join(",");
    onboarding_svc
        .create_role_menu_for_guild_with_invoker(
            client.as_ref(),
            "guild-1",
            "mod-1",
            "ch-1",
            &huge_title,
            &role_ids_csv,
        )
        .await
        .expect("create_role_menu_for_guild_with_invoker");
    let complex_msgs = client.complex_messages();
    assert_eq!(complex_msgs.len(), 1);
    assert_embed_within_discord_bounds(
        "OnboardingService::role_menu",
        &complex_msgs[0].data.embeds[0],
    );

    // 3. SecurityService::build_panel_embed via /security status with huge allowed_extensions + footer.
    app.security_repo
        .upsert_settings(SecuritySettings {
            guild_id: "guild-1".to_string(),
            allowed_extensions: (0..200).map(|i| format!(".ext{i:03}")).collect(),
            ..Default::default()
        })
        .await
        .unwrap();
    let before_sec = client.responses().len();
    app.router
        .handle_interaction(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "ch-1",
                "owner-1",
                "security",
                Permissions::ADMINISTRATOR,
                vec![CommandOption {
                    name: "status".to_string(),
                    value: CommandOptionValue::SubCommand(Vec::new()),
                }],
            ),
        )
        .await;
    let sec_resp = &client.responses()[before_sec];
    let sec_embed = &sec_resp.resp.data.as_ref().unwrap().embeds[0];
    assert_embed_within_discord_bounds("SecurityService::build_panel_embed", sec_embed);

    // 4. BypassService::build_list_embed via /bypass list with many entries + 2048-char footer.
    for i in 0..80_u64 {
        app.security_repo
            .add_whitelist(WhitelistEntry {
                guild_id: "guild-1".to_string(),
                target_kind: BypassTargetKind::User.as_str().to_string(),
                target_id: format!("900000000000000{:03}", i),
                scope: BypassScope::LinkFilter.as_str().to_string(),
                added_by: "owner-1".to_string(),
                created_at_ms: 1000,
            })
            .await
            .unwrap();
    }
    let before_bypass = client.responses().len();
    app.router
        .handle_interaction(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "ch-1",
                "owner-1",
                "bypass",
                Permissions::ADMINISTRATOR,
                vec![CommandOption {
                    name: "list".to_string(),
                    value: CommandOptionValue::SubCommand(Vec::new()),
                }],
            ),
        )
        .await;
    let bypass_resp = &client.responses()[before_bypass];
    let bypass_embed = &bypass_resp.resp.data.as_ref().unwrap().embeds[0];
    assert_embed_within_discord_bounds("BypassService::build_list_embed", bypass_embed);

    // 5. SetupService /embed enforces <= 6000 total chars and <= 25 fields.
    let before_setup_complex = client.complex_messages().len();
    app.router
        .handle_interaction(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "ch-1",
                "owner-1",
                "embed",
                Permissions::MANAGE_GUILD,
                vec![
                    CommandOption {
                        name: "title".to_string(),
                        value: CommandOptionValue::String(huge_title),
                    },
                    CommandOption {
                        name: "description".to_string(),
                        value: CommandOptionValue::String("D".repeat(4096)),
                    },
                ],
            ),
        )
        .await;
    let setup_msgs = client.complex_messages();
    assert_eq!(setup_msgs.len(), before_setup_complex + 1);
    assert_embed_within_discord_bounds(
        "SetupService::send_announcement_embed",
        &setup_msgs[before_setup_complex].data.embeds[0],
    );
}
