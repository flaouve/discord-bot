mod common;

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;

use async_trait::async_trait;
use chrono::{Duration, Utc};
use common::{open_memory_db, FakeClient};
use kekse_bot::bot::{
    ApplicationCommandData, CommandOption, CommandOptionValue, DiscordClient, DiscordError,
    Interaction, InteractionData, InteractionResponseType, InteractionType, Member, ModAuditEntry,
    ModAuditLogger, Permissions, Router, User, EPHEMERAL_FLAG,
};
use kekse_bot::moderation::{
    format_duration, parse_duration, register, register_with_deps, ModerationService,
};
use kekse_bot::store::{
    GuildRepo, GuildSettings, LogEventType, RuleRepo, TimedBan, TimedBanRepo, WarningRepo,
};
use tokio_util::sync::CancellationToken;

#[derive(Default)]
struct FakeAuditLogger {
    inner: Mutex<FakeAuditState>,
}

#[derive(Default)]
struct FakeAuditState {
    entries: Vec<ModAuditEntry>,
    marked: Vec<String>,
    cleared: Vec<String>,
}

impl FakeAuditLogger {
    fn snapshot_entries(&self) -> Vec<ModAuditEntry> {
        self.inner.lock().unwrap().entries.clone()
    }

    fn marked(&self) -> Vec<String> {
        self.inner.lock().unwrap().marked.clone()
    }

    fn cleared(&self) -> Vec<String> {
        self.inner.lock().unwrap().cleared.clone()
    }
}

#[async_trait]
impl ModAuditLogger for FakeAuditLogger {
    async fn log_moderation(&self, _client: Arc<dyn DiscordClient>, entry: ModAuditEntry) {
        self.inner.lock().unwrap().entries.push(entry);
    }

    fn mark_mod_action(&self, guild_id: &str, user_id: &str, action: &str) {
        self.inner
            .lock()
            .unwrap()
            .marked
            .push(format!("{guild_id}:{user_id}:{action}"));
    }

    fn clear_mod_action(&self, guild_id: &str, user_id: &str, action: &str) {
        self.inner
            .lock()
            .unwrap()
            .cleared
            .push(format!("{guild_id}:{user_id}:{action}"));
    }
}

fn new_mod_fake_client() -> Arc<FakeClient> {
    let client = Arc::new(FakeClient::new("bot-1"));
    {
        let mut st = client.state.lock().unwrap();
        st.guild_names
            .insert("guild-1".to_string(), "Test Guild".to_string());
        st.guild_owners
            .insert("guild-1".to_string(), "owner-1".to_string());
        st.member_positions.insert(
            ("guild-1".to_string(), "bot-1".to_string()),
            Ok((100, true)),
        );
        for uid in [
            "target-1",
            "target-2",
            "target-404",
            "non-member-1",
            "worker-target",
        ] {
            st.member_positions
                .insert(("guild-1".to_string(), uid.to_string()), Ok((1, false)));
        }
    }
    client
}

async fn setup_test_env() -> (Router, Arc<GuildRepo>, Arc<WarningRepo>, Arc<FakeClient>) {
    let db = open_memory_db();
    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let warnings = Arc::new(WarningRepo::new(db.clone()));
    let rules = Arc::new(RuleRepo::new(db));
    rules
        .set("guild-1", 1, "No spam")
        .await
        .expect("seed rule failed");

    let router = Router::new();
    register(&router, guilds.clone(), warnings.clone(), rules);

    (router, guilds, warnings, new_mod_fake_client())
}

async fn setup_test_env_with_deps() -> (
    Router,
    Arc<GuildRepo>,
    Arc<WarningRepo>,
    Arc<TimedBanRepo>,
    Arc<FakeAuditLogger>,
    Arc<ModerationService>,
    Arc<FakeClient>,
) {
    let db = open_memory_db();
    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let warnings = Arc::new(WarningRepo::new(db.clone()));
    let rules = Arc::new(RuleRepo::new(db.clone()));
    let timed_bans = Arc::new(TimedBanRepo::new(db));
    rules
        .set("guild-1", 1, "No spam")
        .await
        .expect("seed rule failed");

    let router = Router::new();
    let audit = Arc::new(FakeAuditLogger::default());
    let svc = register_with_deps(
        &router,
        guilds.clone(),
        warnings.clone(),
        rules,
        Some(timed_bans.clone()),
        Some(audit.clone()),
    );

    (
        router,
        guilds,
        warnings,
        timed_bans,
        audit,
        svc,
        new_mod_fake_client(),
    )
}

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
        channel_id: String::new(),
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

fn opt_user(name: &str, id: &str) -> CommandOption {
    CommandOption {
        name: name.to_string(),
        value: CommandOptionValue::User(id.to_string()),
    }
}

fn opt_int(name: &str, v: i64) -> CommandOption {
    CommandOption {
        name: name.to_string(),
        value: CommandOptionValue::Integer(v),
    }
}

fn opt_str(name: &str, v: &str) -> CommandOption {
    CommandOption {
        name: name.to_string(),
        value: CommandOptionValue::String(v.to_string()),
    }
}

fn assert_ephemeral_response(client: &FakeClient, idx: usize, substr: &str) {
    let responses = client.responses();
    assert!(
        responses.len() > idx,
        "expected at least {} responses, got {}",
        idx + 1,
        responses.len()
    );
    let resp = &responses[idx].resp;
    let data = resp
        .data
        .as_ref()
        .unwrap_or_else(|| panic!("expected non-nil response data at index {idx}"));
    assert_ne!(
        data.flags & EPHEMERAL_FLAG,
        0,
        "expected ephemeral response flag at index {idx}, got {}",
        data.flags
    );

    let content = match resp.kind {
        InteractionResponseType::DeferredChannelMessageWithSource => {
            let deferred_rank = responses[..=idx]
                .iter()
                .filter(|r| {
                    r.resp.kind == InteractionResponseType::DeferredChannelMessageWithSource
                })
                .count()
                - 1;
            let edits = client.edits();
            assert!(
                edits.len() > deferred_rank,
                "expected edit for deferred response at index {idx} (rank {deferred_rank}), got {} edits",
                edits.len()
            );
            edits[deferred_rank].content.clone()
        }
        _ => data.content.clone(),
    };

    if !substr.is_empty() {
        assert!(
            content.to_lowercase().contains(&substr.to_lowercase()),
            "expected response {content:?} to contain {substr:?}"
        );
    }
}

#[tokio::test]
async fn ban_rejects_self_and_bot() {
    let (router, _, _, client) = setup_test_env().await;

    let self_int = new_slash_interaction(
        "guild-1",
        "mod-1",
        "ban",
        Permissions::BAN_MEMBERS,
        vec![opt_user("user", "mod-1")],
    );
    router.handle_interaction(client.clone(), self_int).await;
    assert_ephemeral_response(&client, 0, "");
    assert_eq!(client.bans().len(), 0, "expected 0 bans on self-target");

    let bot_int = new_slash_interaction(
        "guild-1",
        "mod-1",
        "ban",
        Permissions::BAN_MEMBERS,
        vec![opt_user("user", &client.bot_user_id())],
    );
    router.handle_interaction(client.clone(), bot_int).await;
    assert_ephemeral_response(&client, 1, "");
    assert_eq!(client.bans().len(), 0, "expected 0 bans on bot-target");
}

#[tokio::test]
async fn ban_logs_to_modlog_channel() {
    let (router, guilds, _, client) = setup_test_env().await;

    guilds
        .upsert(GuildSettings {
            guild_id: "guild-1".to_string(),
            modlog_channel_id: "modlog-ch-1".to_string(),
            ..Default::default()
        })
        .await
        .expect("guilds.upsert failed");

    let ban_int = new_slash_interaction(
        "guild-1",
        "mod-1",
        "ban",
        Permissions::BAN_MEMBERS,
        vec![
            opt_user("user", "target-1"),
            opt_int("rule_number", 1),
            opt_str("reason", "spam"),
        ],
    );
    router.handle_interaction(client.clone(), ban_int).await;

    let bans = client.bans();
    assert_eq!(bans.len(), 1);
    assert_eq!(bans[0].user_id, "target-1");
    assert_eq!(bans[0].reason, "Rule #1 (No spam): spam");

    let embeds = client.embeds();
    assert_eq!(embeds.len(), 1);
    assert_eq!(embeds[0].channel_id, "modlog-ch-1");
    assert_ephemeral_response(&client, 0, "banned");
}

#[tokio::test]
async fn timeout_rejects_invalid_or_out_of_bounds_duration() {
    let (router, guilds, _, client) = setup_test_env().await;

    guilds
        .upsert(GuildSettings {
            guild_id: "guild-1".to_string(),
            modlog_channel_id: "modlog-ch-1".to_string(),
            ..Default::default()
        })
        .await
        .expect("guilds.upsert failed");

    let invalid_durations = ["0s", "-5m", "700h", "abc"];
    for (idx, dur) in invalid_durations.iter().enumerate() {
        let timeout_int = new_slash_interaction(
            "guild-1",
            "mod-1",
            "timeout",
            Permissions::MODERATE_MEMBERS,
            vec![opt_user("user", "target-1"), opt_str("duration", dur)],
        );
        router.handle_interaction(client.clone(), timeout_int).await;
        assert_ephemeral_response(&client, idx, "");
    }

    assert_eq!(
        client.timeouts().len(),
        0,
        "expected 0 guild_member_timeout calls"
    );
    assert_eq!(
        client.embeds().len(),
        0,
        "expected 0 modlog embeds for invalid durations"
    );
}

#[tokio::test]
async fn timeout_valid_duration() {
    let (router, _, _, client) = setup_test_env().await;

    let before = Utc::now();
    let timeout_int = new_slash_interaction(
        "guild-1",
        "mod-1",
        "timeout",
        Permissions::MODERATE_MEMBERS,
        vec![
            opt_user("user", "target-1"),
            opt_str("duration", "10m"),
            opt_int("rule_number", 1),
        ],
    );
    router.handle_interaction(client.clone(), timeout_int).await;

    let timeouts = client.timeouts();
    assert_eq!(timeouts.len(), 1);
    let until = timeouts[0].until.expect("non-nil timeout until timestamp");
    let diff = until - before;
    assert!(
        diff >= Duration::minutes(9) + Duration::seconds(50)
            && diff <= Duration::minutes(10) + Duration::seconds(10),
        "expected timeout ~10m in future, got {diff}"
    );
    assert_ephemeral_response(&client, 0, "timed out");
}

#[tokio::test]
async fn warn_persists_and_warnings_lists() {
    let (router, guilds, warnings, client) = setup_test_env().await;

    guilds
        .upsert(GuildSettings {
            guild_id: "guild-1".to_string(),
            modlog_channel_id: "modlog-ch-1".to_string(),
            ..Default::default()
        })
        .await
        .expect("guilds.upsert failed");

    let warn_int = new_slash_interaction(
        "guild-1",
        "mod-1",
        "warn",
        Permissions::MODERATE_MEMBERS,
        vec![
            opt_user("user", "target-1"),
            opt_int("rule_number", 1),
            opt_str("reason", "rude behavior"),
        ],
    );
    router.handle_interaction(client.clone(), warn_int).await;

    assert_eq!(client.embeds().len(), 1);
    assert_ephemeral_response(&client, 0, "warned");

    let saved = warnings
        .list_recent("guild-1", "target-1", 10)
        .await
        .expect("warnings.list_recent failed");
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].reason, "Rule #1 (No spam): rude behavior");

    let list_int = new_slash_interaction(
        "guild-1",
        "mod-1",
        "warnings",
        Permissions::MODERATE_MEMBERS,
        vec![opt_user("user", "target-1")],
    );
    router.handle_interaction(client.clone(), list_int).await;
    assert_ephemeral_response(&client, 1, "rude behavior");
}

#[tokio::test]
async fn kick_default_reason_and_set_modlog() {
    let (router, guilds, warnings, client) = setup_test_env().await;
    let svc = ModerationService::new(Some(guilds.clone()), Some(warnings), None);

    let msg = svc
        .set_modlog("guild-1", "modlog-ch-2")
        .await
        .expect("svc.set_modlog failed");
    assert!(msg.contains("modlog-ch-2"));

    let settings = guilds.get("guild-1").await.expect("guilds.get failed");
    assert_eq!(settings.modlog_channel_id, "modlog-ch-2");

    let kick_int = new_slash_interaction(
        "guild-1",
        "mod-1",
        "kick",
        Permissions::KICK_MEMBERS,
        vec![opt_user("user", "target-2"), opt_int("rule_number", 1)],
    );
    router.handle_interaction(client.clone(), kick_int).await;

    let kicks = client.kicks();
    assert_eq!(kicks.len(), 1);
    assert_eq!(kicks[0].reason, "Rule #1: No spam");

    let embeds = client.embeds();
    assert_eq!(embeds.len(), 1);
    assert_eq!(embeds[0].channel_id, "modlog-ch-2");

    svc.set_modlog("guild-1", "")
        .await
        .expect("svc.set_modlog clear failed");
    let settings = guilds
        .get("guild-1")
        .await
        .expect("guilds.get after clear failed");
    assert_eq!(settings.modlog_channel_id, "");
}

#[tokio::test]
async fn moderation_rejects_missing_or_unknown_rule() {
    let (router, _, warnings, client) = setup_test_env().await;

    router
        .handle_interaction(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "mod-1",
                "ban",
                Permissions::BAN_MEMBERS,
                vec![opt_user("user", "target-1"), opt_int("rule_number", 99)],
            ),
        )
        .await;
    assert_ephemeral_response(&client, 0, "rule #99 does not exist");
    assert_eq!(client.bans().len(), 0);

    router
        .handle_interaction(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "mod-1",
                "warn",
                Permissions::MODERATE_MEMBERS,
                vec![opt_user("user", "target-1")],
            ),
        )
        .await;
    assert_ephemeral_response(&client, 1, "rule_number is required");
    let saved = warnings
        .list_recent("guild-1", "target-1", 10)
        .await
        .unwrap();
    assert_eq!(saved.len(), 0);
}

#[test]
fn parse_and_format_duration() {
    let valid = [
        ("4d", Duration::days(4), "4d"),
        ("5h", Duration::hours(5), "5h"),
        ("30m", Duration::minutes(30), "30m"),
        ("45s", Duration::seconds(45), "45s"),
        ("1w2d", Duration::days(9), "1w2d"),
        ("2h15m", Duration::hours(2) + Duration::minutes(15), "2h15m"),
        (
            " 1W2D3H4M5S ",
            Duration::days(9) + Duration::hours(3) + Duration::minutes(4) + Duration::seconds(5),
            "1w2d3h4m5s",
        ),
    ];

    for (raw, want, want_fmt) in valid {
        let got = parse_duration(raw)
            .unwrap_or_else(|e| panic!("parse_duration({raw:?}) returned error: {e}"));
        assert_eq!(got, want, "parse_duration({raw:?})");
        assert_eq!(format_duration(got), want_fmt, "format_duration({got:?})");
    }

    assert_eq!(format_duration(Duration::zero()), "0s");

    let invalid = [
        "",
        "   ",
        "0s",
        "0w0d",
        "-5m",
        "+5m",
        "10x",
        "abc",
        "1d-2h",
        "1d 2h",
        "1.5h",
        "5",
        "d",
        "99999999w",
        "10000000000000000000s",
    ];
    for raw in invalid {
        if let Ok(got) = parse_duration(raw) {
            panic!("parse_duration({raw:?}) unexpectedly succeeded with {got:?}");
        }
    }
}

#[tokio::test]
async fn timeout_supports_days_and_weeks_up_to_28_days() {
    let (router, _, _, client) = setup_test_env().await;

    router
        .handle_interaction(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "mod-1",
                "timeout",
                Permissions::MODERATE_MEMBERS,
                vec![
                    opt_user("user", "target-1"),
                    opt_str("duration", "4d"),
                    opt_int("rule_number", 1),
                ],
            ),
        )
        .await;
    assert_ephemeral_response(&client, 0, "4d");

    router
        .handle_interaction(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "mod-1",
                "timeout",
                Permissions::MODERATE_MEMBERS,
                vec![
                    opt_user("user", "target-1"),
                    opt_str("duration", "4w"),
                    opt_int("rule_number", 1),
                ],
            ),
        )
        .await;
    assert_ephemeral_response(&client, 1, "4w");

    router
        .handle_interaction(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "mod-1",
                "timeout",
                Permissions::MODERATE_MEMBERS,
                vec![
                    opt_user("user", "target-1"),
                    opt_str("duration", "29d"),
                    opt_int("rule_number", 1),
                ],
            ),
        )
        .await;
    assert_ephemeral_response(&client, 2, "28 days");

    assert_eq!(client.timeouts().len(), 2);
}

#[tokio::test]
async fn timed_ban_persists_and_auto_expires() {
    let (router, _, _, timed_bans, audit, svc, client) = setup_test_env_with_deps().await;

    let before = Utc::now();
    router
        .handle_interaction(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "mod-1",
                "ban",
                Permissions::BAN_MEMBERS,
                vec![
                    opt_user("user", "target-1"),
                    opt_int("rule_number", 1),
                    opt_str("reason", "cooldown"),
                    opt_str("duration", "4d"),
                ],
            ),
        )
        .await;
    assert_ephemeral_response(&client, 0, "4d");

    assert_eq!(client.bans().len(), 1);
    assert_eq!(audit.marked(), vec!["guild-1:target-1:ban"]);
    let entries = audit.snapshot_entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].event_type, LogEventType::ModBan.as_str());
    assert!(entries[0].details.contains("4d"));

    let tb = timed_bans
        .get("guild-1", "target-1")
        .await
        .expect("timed_bans.get failed")
        .expect("expected timed ban row to be persisted");
    let expires_at = tb.expires_at.expect("expires_at");
    let diff = expires_at - before;
    assert!(
        diff >= Duration::days(4) - Duration::seconds(5)
            && diff <= Duration::days(4) + Duration::seconds(5),
        "expected expires_at ~4d from now, got {diff}"
    );

    let n = svc
        .process_expired_bans(client.clone(), before + Duration::days(3))
        .await
        .expect("process_expired_bans 3d");
    assert_eq!(n, 0);
    assert_eq!(client.unbans().len(), 0);

    let n = svc
        .process_expired_bans(
            client.clone(),
            before + Duration::days(4) + Duration::minutes(1),
        )
        .await
        .expect("process_expired_bans 4d1m");
    assert_eq!(n, 1);
    assert_eq!(client.unbans().len(), 1);
    assert_eq!(
        audit.marked(),
        vec!["guild-1:target-1:ban", "guild-1:target-1:unban"]
    );

    assert!(
        timed_bans
            .get("guild-1", "target-1")
            .await
            .expect("get after expiry")
            .is_none(),
        "expected timed ban row deleted after expiry"
    );

    let entries = audit.snapshot_entries();
    assert_eq!(entries.len(), 2);
    let unban_entry = &entries[1];
    assert_eq!(unban_entry.event_type, LogEventType::ModUnban.as_str());
    assert_eq!(unban_entry.moderator_id, "bot-1");
    assert!(unban_entry.reason.contains("Timed ban expired"));
}

#[tokio::test]
async fn permanent_ban_clears_stale_timed_ban() {
    let (router, _, _, timed_bans, _, _, client) = setup_test_env_with_deps().await;

    router
        .handle_interaction(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "mod-1",
                "ban",
                Permissions::BAN_MEMBERS,
                vec![
                    opt_user("user", "target-1"),
                    opt_int("rule_number", 1),
                    opt_str("duration", "5h"),
                ],
            ),
        )
        .await;
    assert!(timed_bans
        .get("guild-1", "target-1")
        .await
        .unwrap()
        .is_some());

    router
        .handle_interaction(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "mod-1",
                "ban",
                Permissions::BAN_MEMBERS,
                vec![opt_user("user", "target-1"), opt_int("rule_number", 1)],
            ),
        )
        .await;
    assert_ephemeral_response(&client, 1, "banned");

    assert!(timed_bans
        .get("guild-1", "target-1")
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn ban_failure_clears_mod_action_and_requires_timed_ban_repo() {
    let (router, _, _, timed_bans, audit, _, client) = setup_test_env_with_deps().await;
    client.state.lock().unwrap().ban_error =
        Some(DiscordError::Api("discord unavailable".to_string()));

    router
        .handle_interaction(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "mod-1",
                "ban",
                Permissions::BAN_MEMBERS,
                vec![
                    opt_user("user", "target-1"),
                    opt_int("rule_number", 1),
                    opt_str("duration", "4d"),
                ],
            ),
        )
        .await;
    assert_ephemeral_response(&client, 0, "failed to ban user");

    assert_eq!(audit.marked().len(), 1);
    assert_eq!(audit.cleared(), vec!["guild-1:target-1:ban"]);
    assert!(timed_bans
        .get("guild-1", "target-1")
        .await
        .unwrap()
        .is_none());
    assert_eq!(audit.snapshot_entries().len(), 0);

    let (legacy_router, _, _, legacy_client) = setup_test_env().await;
    legacy_router
        .handle_interaction(
            legacy_client.clone(),
            new_slash_interaction(
                "guild-1",
                "mod-1",
                "ban",
                Permissions::BAN_MEMBERS,
                vec![
                    opt_user("user", "target-1"),
                    opt_int("rule_number", 1),
                    opt_str("duration", "4d"),
                ],
            ),
        )
        .await;
    assert_ephemeral_response(&legacy_client, 0, "timed bans repository");
    assert_eq!(legacy_client.bans().len(), 0);
}

#[tokio::test]
async fn unban_command_success_and_permission_and_unknown_ban() {
    let (router, _, _, timed_bans, audit, _, client) = setup_test_env_with_deps().await;

    timed_bans
        .upsert(TimedBan {
            guild_id: "guild-1".to_string(),
            user_id: "non-member-1".to_string(),
            moderator_id: "mod-1".to_string(),
            reason: "Rule #1: No spam".to_string(),
            expires_at: Some(Utc::now() + Duration::days(4)),
            created_at: None,
        })
        .await
        .expect("timed_bans.upsert failed");

    router
        .handle_interaction(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "user-1",
                "unban",
                0,
                vec![opt_user("user", "non-member-1")],
            ),
        )
        .await;
    assert_ephemeral_response(&client, 0, "permission");
    assert_eq!(client.unbans().len(), 0);

    router
        .handle_interaction(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "mod-1",
                "unban",
                Permissions::BAN_MEMBERS,
                vec![
                    opt_user("user", "non-member-1"),
                    opt_str("reason", "appealed"),
                ],
            ),
        )
        .await;
    assert_ephemeral_response(&client, 1, "unbanned <@non-member-1>");

    let unbans = client.unbans();
    assert_eq!(unbans.len(), 1);
    assert_eq!(unbans[0].user_id, "non-member-1");
    assert!(timed_bans
        .get("guild-1", "non-member-1")
        .await
        .unwrap()
        .is_none());
    assert_eq!(audit.marked(), vec!["guild-1:non-member-1:unban"]);
    let entries = audit.snapshot_entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].event_type, LogEventType::ModUnban.as_str());
    assert_eq!(entries[0].reason, "appealed");

    timed_bans
        .upsert(TimedBan {
            guild_id: "guild-1".to_string(),
            user_id: "target-404".to_string(),
            moderator_id: "mod-1".to_string(),
            reason: "stale".to_string(),
            expires_at: Some(Utc::now() + Duration::hours(1)),
            created_at: None,
        })
        .await
        .expect("timed_bans.upsert failed");
    client.state.lock().unwrap().default_unban_error = Some(DiscordError::UnknownBan);

    router
        .handle_interaction(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "mod-1",
                "unban",
                Permissions::BAN_MEMBERS,
                vec![opt_user("user", "target-404")],
            ),
        )
        .await;
    assert_ephemeral_response(&client, 2, "not currently banned");

    assert_eq!(audit.cleared(), vec!["guild-1:target-404:unban"]);
    assert!(timed_bans
        .get("guild-1", "target-404")
        .await
        .unwrap()
        .is_none());
    assert_eq!(audit.snapshot_entries().len(), 1);
}

#[tokio::test]
async fn process_expired_bans_handles_unknown_ban_and_transient_error() {
    let (_, _, _, timed_bans, audit, svc, client) = setup_test_env_with_deps().await;

    let now = Utc::now();
    for uid in ["u-gone", "u-err"] {
        timed_bans
            .upsert(TimedBan {
                guild_id: "guild-1".to_string(),
                user_id: uid.to_string(),
                moderator_id: "mod-1".to_string(),
                reason: "test".to_string(),
                expires_at: Some(now - Duration::minutes(1)),
                created_at: Some(now - Duration::hours(1)),
            })
            .await
            .expect("upsert failed");
    }

    {
        let mut st = client.state.lock().unwrap();
        st.unban_results.insert(
            ("guild-1".to_string(), "u-gone".to_string()),
            VecDeque::from([Err(DiscordError::UnknownBan)]),
        );
        st.unban_results.insert(
            ("guild-1".to_string(), "u-err".to_string()),
            VecDeque::from([Err(DiscordError::Api("temporary 503".to_string()))]),
        );
    }

    let n = svc
        .process_expired_bans(client.clone(), now)
        .await
        .expect("process_expired_bans failed");
    assert_eq!(n, 0);

    assert!(timed_bans.get("guild-1", "u-gone").await.unwrap().is_none());
    assert!(timed_bans.get("guild-1", "u-err").await.unwrap().is_some());
    assert_eq!(audit.cleared().len(), 2);
    assert_eq!(audit.snapshot_entries().len(), 0);
}

#[tokio::test]
async fn untimeout_command() {
    let (router, _, _, _, audit, _, client) = setup_test_env_with_deps().await;

    router
        .handle_interaction(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "user-1",
                "untimeout",
                0,
                vec![opt_user("user", "target-1")],
            ),
        )
        .await;
    assert_ephemeral_response(&client, 0, "permission");
    assert_eq!(client.timeouts().len(), 0);

    router
        .handle_interaction(
            client.clone(),
            new_slash_interaction(
                "guild-1",
                "mod-1",
                "untimeout",
                Permissions::MODERATE_MEMBERS,
                vec![opt_user("user", "target-1"), opt_str("reason", "mistake")],
            ),
        )
        .await;
    assert_ephemeral_response(&client, 1, "removed timeout");

    let timeouts = client.timeouts();
    assert_eq!(timeouts.len(), 1);
    assert_eq!(timeouts[0].user_id, "target-1");
    assert!(timeouts[0].until.is_none());

    let entries = audit.snapshot_entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].event_type, LogEventType::ModUntimeout.as_str());
    assert_eq!(entries[0].reason, "mistake");
}

#[tokio::test]
async fn ban_expiry_worker_stops_cleanly() {
    let (_, _, _, timed_bans, _, svc, client) = setup_test_env_with_deps().await;

    let now = Utc::now();
    timed_bans
        .upsert(TimedBan {
            guild_id: "guild-1".to_string(),
            user_id: "worker-target".to_string(),
            moderator_id: "mod-1".to_string(),
            reason: "expired".to_string(),
            expires_at: Some(now - Duration::seconds(1)),
            created_at: Some(now - Duration::hours(1)),
        })
        .await
        .expect("upsert failed");

    let cancel = CancellationToken::new();
    let handle =
        svc.start_ban_expiry_worker(cancel.clone(), client.clone(), StdDuration::from_millis(20));

    let deadline = tokio::time::Instant::now() + StdDuration::from_secs(2);
    while tokio::time::Instant::now() < deadline {
        if client.unbans().len() == 1 {
            break;
        }
        tokio::time::sleep(StdDuration::from_millis(10)).await;
    }

    if client.unbans().len() != 1 {
        cancel.cancel();
        let _ = handle.await;
        panic!(
            "expected worker immediate sweep to unban expired ban, got {} unbans",
            client.unbans().len()
        );
    }

    cancel.cancel();
    tokio::time::timeout(StdDuration::from_secs(2), handle)
        .await
        .expect("start_ban_expiry_worker did not exit after cancellation")
        .expect("worker task panicked");
}

#[tokio::test]
async fn no_mute_command_registered() {
    fn check_router(name: &str, router: &Router) {
        let seen: std::collections::HashSet<String> =
            router.commands().into_iter().map(|c| c.name).collect();
        assert!(
            !seen.contains("mute"),
            "{name}: /mute MUST NOT be registered"
        );
        assert!(
            !seen.contains("modlog"),
            "{name}: /modlog MUST NOT be registered"
        );
        for required in [
            "ban",
            "unban",
            "kick",
            "timeout",
            "untimeout",
            "warn",
            "warnings",
        ] {
            assert!(
                seen.contains(required),
                "{name}: expected /{required} command to be registered"
            );
        }
    }

    let (legacy_router, _, _, _) = setup_test_env().await;
    check_router("register", &legacy_router);

    let (deps_router, _, _, _, _, _, _) = setup_test_env_with_deps().await;
    check_router("register_with_deps", &deps_router);
}

#[tokio::test]
async fn timeout_and_untimeout_mark_and_clear_mod_action() {
    let (_, _, _, _, audit, svc, client) = setup_test_env_with_deps().await;

    svc.timeout(
        client.clone(),
        "guild-1",
        "mod-1",
        "target-1",
        "10m",
        1,
        "cooling off",
    )
    .await
    .expect("svc.timeout failed");
    svc.untimeout(client.clone(), "guild-1", "mod-1", "target-1", "appealed")
        .await
        .expect("svc.untimeout failed");

    assert_eq!(
        audit.marked(),
        vec!["guild-1:target-1:timeout", "guild-1:target-1:untimeout",]
    );
    assert!(audit.cleared().is_empty());

    client.state.lock().unwrap().timeout_error = Some(DiscordError::Api("api error".to_string()));
    assert!(svc
        .timeout(
            client.clone(),
            "guild-1",
            "mod-1",
            "target-1",
            "10m",
            1,
            "cooling off",
        )
        .await
        .is_err());
    assert!(svc
        .untimeout(client.clone(), "guild-1", "mod-1", "target-1", "appealed")
        .await
        .is_err());

    assert_eq!(
        audit.cleared(),
        vec!["guild-1:target-1:timeout", "guild-1:target-1:untimeout",]
    );
}

#[tokio::test]
async fn moderation_hierarchy_owner_and_delete_days_validation() {
    let (_, _, _, client) = setup_test_env().await;
    let db = open_memory_db();
    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let warnings = Arc::new(WarningRepo::new(db.clone()));
    let rules = Arc::new(RuleRepo::new(db.clone()));
    let timed_bans = Arc::new(TimedBanRepo::new(db));
    rules.set("guild-1", 1, "No spam").await.unwrap();

    let svc = ModerationService::with_deps(
        Some(guilds),
        Some(warnings),
        Some(rules),
        Some(timed_bans),
        None,
    );

    let err = svc
        .warn(client.clone(), "guild-1", "mod-1", "owner-1", 1, "test")
        .await
        .expect_err("expected owner protection error on warn");
    assert!(err.to_string().contains("owner"), "got: {err}");

    let err = svc
        .ban(
            client.clone(),
            "guild-1",
            "mod-1",
            "owner-1",
            1,
            "test",
            0,
            "",
        )
        .await
        .expect_err("expected owner protection error on ban");
    assert!(err.to_string().contains("owner"), "got: {err}");

    let err = svc
        .kick(client.clone(), "guild-1", "mod-1", "mod-2", 1, "test")
        .await
        .expect_err("expected hierarchy error on kick");
    assert!(err.to_string().contains("higher role"), "got: {err}");

    let err = svc
        .ban(
            client.clone(),
            "guild-1",
            "mod-1",
            "target-1",
            1,
            "test",
            8,
            "",
        )
        .await
        .expect_err("expected delete_days validation error");
    assert!(err.to_string().contains("delete_days"), "got: {err}");

    let err = svc
        .ban(
            client.clone(),
            "guild-1",
            "mod-1",
            "target-1",
            1,
            "test",
            -1,
            "",
        )
        .await
        .expect_err("expected delete_days validation error for -1");
    assert!(err.to_string().contains("delete_days"), "got: {err}");
}

fn seed_channel_messages(client: &FakeClient, channel_id: &str, count: usize) {
    let mut st = client.state.lock().unwrap();
    let msgs = (1..=count)
        .map(|i| kekse_bot::bot::ChannelMessageInfo {
            id: format!("msg-{i}"),
            channel_id: channel_id.to_string(),
            author_id: "user-1".to_string(),
            content: format!("hello {i}"),
            timestamp: Utc::now(),
            ..Default::default()
        })
        .collect();
    st.channel_messages.insert(channel_id.to_string(), msgs);
}

fn make_clear_interaction(perms: u64, number: Option<i64>) -> Interaction {
    let mut options = Vec::new();
    if let Some(n) = number {
        options.push(CommandOption {
            name: "number".to_string(),
            value: CommandOptionValue::Integer(n),
        });
    }
    Interaction {
        id: "int-clear".to_string(),
        token: "tok-clear".to_string(),
        kind: InteractionType::ApplicationCommand,
        guild_id: "guild-1".to_string(),
        channel_id: "chan-1".to_string(),
        member: Some(Member {
            guild_id: "guild-1".to_string(),
            user: Some(User {
                id: "mod-1".to_string(),
                username: "mod".to_string(),
                ..Default::default()
            }),
            permissions: perms,
            ..Default::default()
        }),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: "clear".to_string(),
            options,
            ..Default::default()
        }),
        ..Default::default()
    }
}

#[tokio::test]
async fn clear_requires_manage_messages_permission() {
    let (router, _, _, client) = setup_test_env().await;
    seed_channel_messages(&client, "chan-1", 15);

    router
        .handle_interaction(client.clone(), make_clear_interaction(0, Some(5)))
        .await;

    assert!(client.bulk_deleted_messages().is_empty());
    let responses = client.state.lock().unwrap().responses.clone();
    assert_eq!(responses.len(), 1);
    assert_eq!(
        responses[0].resp.kind,
        InteractionResponseType::ChannelMessageWithSource
    );
    let data = responses[0].resp.data.as_ref().unwrap();
    assert_eq!(data.flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);
    assert!(data.content.contains("permission"));
}

#[tokio::test]
async fn clear_defaults_to_10_and_replies_with_themed_embed() {
    let (router, guilds, _, client) = setup_test_env().await;
    guilds
        .upsert(GuildSettings {
            guild_id: "guild-1".to_string(),
            embed_color: "#123456".to_string(),
            embed_footer: "Kekse Mod".to_string(),
            ..Default::default()
        })
        .await
        .expect("seed guild settings");
    seed_channel_messages(&client, "chan-1", 20);

    router
        .handle_interaction(
            client.clone(),
            make_clear_interaction(Permissions::MANAGE_MESSAGES, None),
        )
        .await;

    let deleted = client.bulk_deleted_messages();
    assert_eq!(deleted.len(), 1);
    assert_eq!(deleted[0].channel_id, "chan-1");
    assert_eq!(deleted[0].message_ids.len(), 10);

    let edits = client.state.lock().unwrap().complex_edits.clone();
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].data.embeds.len(), 1);
    let embed = &edits[0].data.embeds[0];
    assert_eq!(embed.title, "Messages Cleared");
    assert!(embed.description.contains("10"));
    assert_eq!(embed.color, Some(0x123456));
    assert_eq!(
        embed.footer.as_ref().map(|f| f.text.as_str()),
        Some("Kekse Mod")
    );
}

#[tokio::test]
async fn clear_deletes_requested_number() {
    let (router, _, _, client) = setup_test_env().await;
    seed_channel_messages(&client, "chan-1", 15);

    router
        .handle_interaction(
            client.clone(),
            make_clear_interaction(Permissions::MANAGE_MESSAGES, Some(5)),
        )
        .await;

    let deleted = client.bulk_deleted_messages();
    assert_eq!(deleted.len(), 1);
    assert_eq!(deleted[0].message_ids.len(), 5);

    let edits = client.state.lock().unwrap().complex_edits.clone();
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].data.embeds.len(), 1);
    assert!(edits[0].data.embeds[0].description.contains("5"));
}

#[tokio::test]
async fn clear_rejects_out_of_range_number_with_error_embed() {
    let (router, _, _, client) = setup_test_env().await;
    seed_channel_messages(&client, "chan-1", 5);

    router
        .handle_interaction(
            client.clone(),
            make_clear_interaction(Permissions::MANAGE_MESSAGES, Some(101)),
        )
        .await;

    assert!(client.bulk_deleted_messages().is_empty());
    let edits = client.state.lock().unwrap().complex_edits.clone();
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].data.embeds[0].title, "Clear Failed");
    assert!(edits[0].data.embeds[0].description.contains("1 and 100"));
}

#[tokio::test]
async fn clear_checks_bot_channel_permission() {
    let (router, _, _, client) = setup_test_env().await;
    seed_channel_messages(&client, "chan-1", 5);
    client
        .state
        .lock()
        .unwrap()
        .user_channel_permissions
        .insert(("bot-1".to_string(), "chan-1".to_string()), Ok(0));

    router
        .handle_interaction(
            client.clone(),
            make_clear_interaction(Permissions::MANAGE_MESSAGES, Some(3)),
        )
        .await;

    assert!(client.bulk_deleted_messages().is_empty());
    let edits = client.state.lock().unwrap().complex_edits.clone();
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].data.embeds[0].title, "Clear Failed");
    assert!(edits[0].data.embeds[0]
        .description
        .contains("Manage Messages"));
}

#[tokio::test]
async fn clear_handles_empty_channel_with_embed() {
    let (router, _, _, client) = setup_test_env().await;

    router
        .handle_interaction(
            client.clone(),
            make_clear_interaction(Permissions::MANAGE_MESSAGES, None),
        )
        .await;

    assert!(client.bulk_deleted_messages().is_empty());
    let edits = client.state.lock().unwrap().complex_edits.clone();
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].data.embeds[0].title, "Messages Cleared");
    assert!(edits[0].data.embeds[0].description.contains("No messages"));
}

#[tokio::test]
async fn clear_rejects_zero_and_negative_number() {
    for bad in [0, -5] {
        let (router, _, _, client) = setup_test_env().await;
        seed_channel_messages(&client, "chan-1", 5);

        router
            .handle_interaction(
                client.clone(),
                make_clear_interaction(Permissions::MANAGE_MESSAGES, Some(bad)),
            )
            .await;

        assert!(
            client.bulk_deleted_messages().is_empty(),
            "must not delete messages for number={bad}"
        );
        let edits = client.state.lock().unwrap().complex_edits.clone();
        assert_eq!(edits.len(), 1);
        assert_eq!(edits[0].data.embeds[0].title, "Clear Failed");
        assert!(edits[0].data.embeds[0].description.contains("1 and 100"));
    }
}

#[tokio::test]
async fn clear_rejects_empty_guild_context() {
    let (_, _, _, _, _, svc, client) = setup_test_env_with_deps().await;
    seed_channel_messages(&client, "chan-1", 5);

    let err = svc
        .clear_messages(client.clone(), "   ", "chan-1", "mod-1", Some(3))
        .await
        .expect_err("clear_messages must reject empty guild_id");
    assert!(
        err.to_string().to_lowercase().contains("server"),
        "unexpected error: {err}"
    );
    assert!(client.bulk_deleted_messages().is_empty());
}

#[tokio::test]
async fn clear_deletes_available_when_fewer_than_requested() {
    let (router, _, _, client) = setup_test_env().await;
    seed_channel_messages(&client, "chan-1", 3);

    router
        .handle_interaction(
            client.clone(),
            make_clear_interaction(Permissions::MANAGE_MESSAGES, Some(10)),
        )
        .await;

    let deleted = client.bulk_deleted_messages();
    assert_eq!(deleted.len(), 1);
    assert_eq!(deleted[0].message_ids.len(), 3);
    let edits = client.state.lock().unwrap().complex_edits.clone();
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].data.embeds[0].title, "Messages Cleared");
    assert!(edits[0].data.embeds[0].description.contains("3"));
}

#[tokio::test]
async fn clear_emits_audit_event_on_success() {
    let (router, _, _, _, audit, _, client) = setup_test_env_with_deps().await;
    seed_channel_messages(&client, "chan-1", 4);

    router
        .handle_interaction(
            client.clone(),
            make_clear_interaction(Permissions::MANAGE_MESSAGES, Some(4)),
        )
        .await;

    let entries = audit.snapshot_entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].guild_id, "guild-1");
    assert_eq!(
        entries[0].event_type,
        LogEventType::MessageBulkDelete.as_str()
    );
    assert_eq!(entries[0].action, "Clear");
    assert_eq!(entries[0].moderator_id, "mod-1");
    assert!(entries[0].details.contains("4"));
}

#[tokio::test]
async fn clear_propagates_bulk_delete_error_without_audit() {
    let (router, _, _, _, audit, _, client) = setup_test_env_with_deps().await;
    seed_channel_messages(&client, "chan-1", 4);
    client.state.lock().unwrap().bulk_delete_error =
        Some(DiscordError::Api("missing access".to_string()));

    router
        .handle_interaction(
            client.clone(),
            make_clear_interaction(Permissions::MANAGE_MESSAGES, Some(4)),
        )
        .await;

    assert!(audit.snapshot_entries().is_empty());
    let edits = client.state.lock().unwrap().complex_edits.clone();
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].data.embeds[0].title, "Clear Failed");
    assert!(edits[0].data.embeds[0]
        .description
        .contains("missing access"));
}
