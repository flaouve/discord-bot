mod common;

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, TimeZone, Utc};
use kekse_bot::bot::{
    ApplicationCommandData, CommandOption, CommandOptionValue, DiscordClient, DiscordError, Embed,
    Interaction, InteractionData, InteractionType, Member, ModAuditEntry, ModAuditLogger, User,
};
use kekse_bot::logging::{
    embed_total_chars, extract_guild_create_server_tags, extract_guild_members_chunk_server_tags,
    extract_member_event_server_tag, extract_presence_profile_patch, extract_reaction_remove_emoji,
    extract_stage_instance_json, extract_user_update_server_tag, format_bulk_delete_snippets,
    render_embed, render_plain_text, AutoModActionExecutionEvent, AutoModRuleEvent, ChannelEvent,
    ChannelPinsUpdateEvent, ChannelUpdateEvent, GuildAuditLogEntryEvent, GuildBanEvent,
    GuildCreateEvent, GuildEmojisUpdateEvent, GuildIntegrationsUpdateEvent, GuildMemberAddEvent,
    GuildMemberRemoveEvent, GuildMemberUpdateEvent, GuildMembersChunkEvent, GuildRoleDeleteEvent,
    GuildRoleEvent, GuildScheduledEvent, GuildScheduledEventUserEvent, GuildStickersUpdateEvent,
    GuildUpdateEvent, IntegrationDeleteEvent, IntegrationEvent, InviteCreateEvent,
    InviteDeleteEvent, LogActivity, LogActivityType, LogAutoModActionType, LogAutoModTriggerType,
    LogClientStatus, LogEmoji, LogEntry, LogField, LogGuild, LogMember, LogMessage, LogPresence,
    LogRole, LogScheduledEventEntityType, LogScheduledEventStatus, LogStagePrivacyLevel,
    LogSticker, LogUser, LoggingService, MessageCreateEvent, MessageDeleteBulkEvent,
    MessageDeleteEvent, MessagePollVoteEvent, MessageReactionAddEvent,
    MessageReactionRemoveAllEvent, MessageReactionRemoveEvent, MessageUpdateEvent,
    PresenceUpdateEvent, ReactionRemoveEmojiEvent, ServerTag, StageInstanceEvent, StateCache,
    ThreadListSyncEvent, ThreadMemberUpdateEvent, ThreadMembersUpdateEvent, ThreadUpdateEvent,
    TypingStartEvent, UserUpdateEvent, VoiceStateUpdateEvent, WebhooksUpdateEvent,
    MAX_CACHED_MESSAGES_PER_GUILD,
};
use kekse_bot::store::{
    GuildRepo, GuildSettings, LogCategory, LogEventType, LogRepo, RoutingMode, TimedBan,
    TimedBanRepo,
};
use tokio_util::sync::CancellationToken;

use common::{open_memory_db, FakeClient};

struct TestEnv {
    logs: Arc<LogRepo>,
    guilds: Arc<GuildRepo>,
    timed_bans: Option<Arc<TimedBanRepo>>,
    svc: Arc<LoggingService>,
    client: Arc<FakeClient>,
}

fn setup_env(with_timed_bans: bool) -> TestEnv {
    let db = open_memory_db();
    let logs = Arc::new(LogRepo::new(db.clone()));
    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let timed_bans = with_timed_bans.then(|| Arc::new(TimedBanRepo::new(db)));
    let svc = Arc::new(LoggingService::new(
        logs.clone(),
        guilds.clone(),
        timed_bans.clone(),
    ));

    let client = Arc::new(FakeClient::new("bot-1"));
    {
        let mut st = client.state.lock().unwrap();
        st.guild_names
            .insert("g1".to_string(), "Test Guild".to_string());
        st.channel_names
            .insert("ch-1".to_string(), "general".to_string());
        st.channel_names
            .insert("vc-1".to_string(), "Lounge".to_string());
        st.channel_names
            .insert("vc-2".to_string(), "Gaming".to_string());
        st.role_names
            .insert(("g1".to_string(), "r1".to_string()), "Member".to_string());
        st.role_names
            .insert(("g1".to_string(), "r2".to_string()), "VIP".to_string());
    }

    TestEnv {
        logs,
        guilds,
        timed_bans,
        svc,
        client,
    }
}

async fn enable_all_categories(env: &TestEnv, guild_id: &str, channel_id: &str) {
    env.logs
        .set_single_channel(guild_id, channel_id)
        .await
        .expect("set_single_channel");
    for &cat in LogCategory::all() {
        env.logs
            .set_category_enabled(guild_id, cat, true)
            .await
            .expect("set_category_enabled");
    }
}

fn sent_embeds(client: &FakeClient) -> Vec<(String, Embed)> {
    let mut out = Vec::new();
    for msg in client.complex_messages() {
        for emb in msg.data.embeds {
            out.push((msg.channel_id.clone(), emb));
        }
    }
    out
}

fn sent_messages(client: &FakeClient) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for msg in client.complex_messages() {
        if !msg.data.content.is_empty() {
            out.push((msg.channel_id.clone(), msg.data.content));
        }
    }
    out
}

fn reset_client(client: &FakeClient) {
    let mut st = client.state.lock().unwrap();
    st.complex_messages.clear();
    st.embeds.clear();
    st.messages.clear();
}

fn user(id: &str, username: &str) -> LogUser {
    LogUser {
        id: id.to_string(),
        username: username.to_string(),
        discriminator: "0".to_string(),
        ..Default::default()
    }
}

#[tokio::test]
async fn default_enabled_moderation_only_and_disabled_categories_produce_zero_calls() {
    let env = setup_env(false);
    env.logs
        .set_single_channel("g1", "log-ch")
        .await
        .expect("set_single_channel");

    // Moderation IS enabled by default.
    env.svc
        .log_moderation(
            env.client.clone(),
            ModAuditEntry {
                guild_id: "g1".to_string(),
                event_type: LogEventType::ModWarn.as_str().to_string(),
                action: "Warn".to_string(),
                target_id: "u1".to_string(),
                moderator_id: "m1".to_string(),
                reason: "Rule #1".to_string(),
                details: String::new(),
            },
        )
        .await;
    let embeds = sent_embeds(&env.client);
    assert_eq!(embeds.len(), 1);
    assert_eq!(embeds[0].0, "log-ch");
    reset_client(&env.client);

    // Seed baselines for non-moderation categories.
    env.svc
        .on_guild_create(
            &GuildCreateEvent {
                guild: LogGuild {
                    id: "g1".to_string(),
                    name: "Kekse".to_string(),
                    roles: vec![LogRole {
                        id: "r1".to_string(),
                        name: "Member".to_string(),
                        ..Default::default()
                    }],
                    channels: vec![ChannelEvent {
                        id: "ch-1".to_string(),
                        guild_id: "g1".to_string(),
                        name: "general".to_string(),
                        ..Default::default()
                    }],
                    emojis: vec![LogEmoji {
                        id: "e1".to_string(),
                        name: "wave".to_string(),
                        animated: false,
                    }],
                    members: vec![LogMember {
                        guild_id: "g1".to_string(),
                        user: user("u1", "alice"),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            },
            None,
        )
        .await;

    let client_dyn: Arc<dyn DiscordClient> = env.client.clone();
    // Trigger events across disabled categories.
    env.svc
        .on_message_create(
            &client_dyn,
            &MessageCreateEvent {
                message: LogMessage {
                    id: "msg1".to_string(),
                    guild_id: "g1".to_string(),
                    channel_id: "ch-1".to_string(),
                    author: Some(user("u1", "alice")),
                    content: "hi".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
    env.svc
        .on_message_update(
            &client_dyn,
            &MessageUpdateEvent {
                message: LogMessage {
                    id: "msg1".to_string(),
                    guild_id: "g1".to_string(),
                    channel_id: "ch-1".to_string(),
                    author: Some(user("u1", "alice")),
                    content: "edited".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
    env.svc
        .on_message_delete(
            &client_dyn,
            &MessageDeleteEvent {
                id: "msg1".to_string(),
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
                before_delete: None,
            },
        )
        .await;
    env.svc
        .on_guild_member_add(
            &client_dyn,
            &GuildMemberAddEvent {
                member: LogMember {
                    guild_id: "g1".to_string(),
                    user: user("u2", "bob"),
                    ..Default::default()
                },
            },
            None,
        )
        .await;
    env.svc
        .on_presence_update(
            &client_dyn,
            &PresenceUpdateEvent {
                guild_id: "g1".to_string(),
                presence: LogPresence {
                    user: user("u1", "alice"),
                    status: "online".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
    env.svc
        .on_typing_start(
            &client_dyn,
            &TypingStartEvent {
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
                user_id: "u1".to_string(),
                timestamp: 0,
            },
        )
        .await;
    env.svc
        .on_voice_state_update(
            &client_dyn,
            &VoiceStateUpdateEvent {
                guild_id: "g1".to_string(),
                user_id: "u1".to_string(),
                channel_id: "vc-1".to_string(),
                before_update: None,
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_channel_create(
            &client_dyn,
            &ChannelEvent {
                id: "ch-2".to_string(),
                guild_id: "g1".to_string(),
                name: "chat".to_string(),
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_invite_create(
            &client_dyn,
            &InviteCreateEvent {
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
                code: "abc123".to_string(),
                ..Default::default()
            },
        )
        .await;

    assert!(sent_embeds(&env.client).is_empty());
    assert!(sent_messages(&env.client).is_empty());
}

#[tokio::test]
async fn moderation_events_and_ban_dedup_with_timed_ban_cleanup() {
    let env = setup_env(true);
    env.guilds
        .upsert(GuildSettings {
            guild_id: "g1".to_string(),
            modlog_channel_id: "legacy-modlog".to_string(),
            embed_color: "#FF0000".to_string(),
            embed_footer: "Kekse Mod".to_string(),
            modlog_title: "Audit ({action})".to_string(),
            ..Default::default()
        })
        .await
        .expect("guilds.upsert");

    for (ev, action) in [
        (LogEventType::ModBan, "Ban"),
        (LogEventType::ModUnban, "Unban"),
        (LogEventType::ModKick, "Kick"),
        (LogEventType::ModTimeout, "Timeout"),
        (LogEventType::ModUntimeout, "Untimeout"),
        (LogEventType::ModWarn, "Warn"),
    ] {
        env.svc
            .log_moderation(
                env.client.clone(),
                ModAuditEntry {
                    guild_id: "g1".to_string(),
                    event_type: ev.as_str().to_string(),
                    action: action.to_string(),
                    target_id: "u1".to_string(),
                    moderator_id: "mod1".to_string(),
                    reason: "test reason".to_string(),
                    details: "extra".to_string(),
                },
            )
            .await;
    }

    let embeds = sent_embeds(&env.client);
    assert_eq!(embeds.len(), 6);
    assert_eq!(embeds[0].0, "legacy-modlog");
    assert_eq!(embeds[0].1.title, "Audit (Ban)");
    assert_eq!(embeds[0].1.color, Some(0xFF0000));
    reset_client(&env.client);

    let client_dyn: Arc<dyn DiscordClient> = env.client.clone();

    // Bot-initiated ban dedup suppresses on_guild_ban_add.
    env.svc.mark_mod_action("g1", "u1", "ban");
    env.svc
        .on_guild_ban_add(
            &client_dyn,
            &GuildBanEvent {
                guild_id: "g1".to_string(),
                user: user("u1", "alice"),
            },
        )
        .await;
    assert!(sent_embeds(&env.client).is_empty());

    // clear_mod_action allows subsequent on_guild_ban_add to log as external Discord UI action.
    env.svc.mark_mod_action("g1", "u2", "ban");
    env.svc.clear_mod_action("g1", "u2", "ban");
    env.svc
        .on_guild_ban_add(
            &client_dyn,
            &GuildBanEvent {
                guild_id: "g1".to_string(),
                user: user("u2", "bob"),
            },
        )
        .await;
    let embeds = sent_embeds(&env.client);
    assert_eq!(embeds.len(), 1);
    assert!(embeds[0].1.fields[2].value.contains("Unknown (Discord UI)"));
    reset_client(&env.client);

    // Seed pending timed ban row and verify on_guild_ban_remove cleans it up and deduplicates when marked.
    env.timed_bans
        .as_ref()
        .unwrap()
        .upsert(TimedBan {
            guild_id: "g1".to_string(),
            user_id: "u1".to_string(),
            moderator_id: "mod1".to_string(),
            reason: "spam".to_string(),
            expires_at: Some(Utc::now() + chrono::Duration::hours(1)),
            created_at: None,
        })
        .await
        .expect("timed_bans.upsert");

    env.svc.mark_mod_action("g1", "u1", "unban");
    env.svc
        .on_guild_ban_remove(
            &client_dyn,
            &GuildBanEvent {
                guild_id: "g1".to_string(),
                user: user("u1", "alice"),
            },
        )
        .await;
    assert!(sent_embeds(&env.client).is_empty());
    let found = env
        .timed_bans
        .as_ref()
        .unwrap()
        .get("g1", "u1")
        .await
        .expect("timed_bans.get");
    assert!(found.is_none());

    // External unban without mark_mod_action emits mod_unban.
    env.svc
        .on_guild_ban_remove(
            &client_dyn,
            &GuildBanEvent {
                guild_id: "g1".to_string(),
                user: user("u3", "charlie"),
            },
        )
        .await;
    let embeds = sent_embeds(&env.client);
    assert_eq!(embeds.len(), 1);
    assert_eq!(embeds[0].1.fields[0].value, "Unban");
}

#[tokio::test]
async fn message_events_guards_and_fifo_cache_eviction() {
    let env = setup_env(false);
    enable_all_categories(&env, "g1", "msg-ch").await;
    env.logs
        .set_event_enabled("g1", LogEventType::MessageCreate, false)
        .await
        .expect("set_event_enabled");

    let client_dyn: Arc<dyn DiscordClient> = env.client.clone();

    // 1. Uncached MessageUpdate with edited_timestamp == None must NOT log.
    env.svc
        .on_message_update(
            &client_dyn,
            &MessageUpdateEvent {
                message: LogMessage {
                    id: "uncached-1".to_string(),
                    guild_id: "g1".to_string(),
                    channel_id: "ch-1".to_string(),
                    author: Some(user("u1", "alice")),
                    content: "https://example.com".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
    assert!(sent_embeds(&env.client).is_empty());

    // 2. Uncached MessageUpdate with edited_timestamp != None DOES log with Before="(not cached)".
    let edited_at = Utc::now();
    env.svc
        .on_message_update(
            &client_dyn,
            &MessageUpdateEvent {
                message: LogMessage {
                    id: "uncached-2".to_string(),
                    guild_id: "g1".to_string(),
                    channel_id: "ch-1".to_string(),
                    author: Some(user("u1", "alice")),
                    content: "edited uncached".to_string(),
                    edited_timestamp: Some(edited_at),
                    ..Default::default()
                },
            },
        )
        .await;
    let embeds = sent_embeds(&env.client);
    assert_eq!(embeds.len(), 1);
    assert_eq!(embeds[0].1.fields[3].value, "(not cached)");
    assert_eq!(embeds[0].1.fields[4].value, "edited uncached");
    reset_client(&env.client);

    // 3. Cached message: unfurl-only update ignored; real edit logged.
    env.svc
        .on_message_create(
            &client_dyn,
            &MessageCreateEvent {
                message: LogMessage {
                    id: "m1".to_string(),
                    guild_id: "g1".to_string(),
                    channel_id: "ch-1".to_string(),
                    author: Some(user("u1", "alice")),
                    content: "hello world".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
    env.svc
        .on_message_update(
            &client_dyn,
            &MessageUpdateEvent {
                message: LogMessage {
                    id: "m1".to_string(),
                    guild_id: "g1".to_string(),
                    channel_id: "ch-1".to_string(),
                    author: Some(user("u1", "alice")),
                    content: "hello world".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
    assert!(sent_embeds(&env.client).is_empty());

    env.svc
        .on_message_update(
            &client_dyn,
            &MessageUpdateEvent {
                message: LogMessage {
                    id: "m1".to_string(),
                    guild_id: "g1".to_string(),
                    channel_id: "ch-1".to_string(),
                    author: Some(user("u1", "alice")),
                    content: "hello edited".to_string(),
                    edited_timestamp: Some(edited_at),
                    ..Default::default()
                },
            },
        )
        .await;
    let embeds = sent_embeds(&env.client);
    assert_eq!(embeds.len(), 1);
    assert_eq!(embeds[0].1.fields[3].value, "hello world");
    assert_eq!(embeds[0].1.fields[4].value, "hello edited");
    reset_client(&env.client);

    // 4. Bot-self messages are ignored on update and delete.
    env.svc
        .on_message_create(
            &client_dyn,
            &MessageCreateEvent {
                message: LogMessage {
                    id: "bot-msg".to_string(),
                    guild_id: "g1".to_string(),
                    channel_id: "ch-1".to_string(),
                    author: Some(user("bot-1", "bot")),
                    content: "bot log".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
    env.svc
        .on_message_update(
            &client_dyn,
            &MessageUpdateEvent {
                message: LogMessage {
                    id: "bot-msg".to_string(),
                    guild_id: "g1".to_string(),
                    channel_id: "ch-1".to_string(),
                    author: Some(user("bot-1", "bot")),
                    content: "bot edited".to_string(),
                    edited_timestamp: Some(edited_at),
                    ..Default::default()
                },
            },
        )
        .await;
    env.svc
        .on_message_delete(
            &client_dyn,
            &MessageDeleteEvent {
                id: "bot-msg".to_string(),
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
                before_delete: None,
            },
        )
        .await;
    assert!(sent_embeds(&env.client).is_empty());

    // 5. Message delete (cached) + bulk delete (bounded preview).
    env.svc
        .on_message_delete(
            &client_dyn,
            &MessageDeleteEvent {
                id: "m1".to_string(),
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
                before_delete: None,
            },
        )
        .await;
    let embeds = sent_embeds(&env.client);
    assert_eq!(embeds.len(), 1);
    assert_eq!(embeds[0].1.title, "Message Deleted");
    assert_eq!(embeds[0].1.fields[3].value, "hello edited");
    reset_client(&env.client);

    // Bulk delete with 15 short messages -> capped at 10 snippets + "...and 5 more".
    let mut short_ids = Vec::with_capacity(15);
    for i in 0..15 {
        let id = format!("short-bulk-{i}");
        short_ids.push(id.clone());
        env.svc
            .on_message_create(
                &client_dyn,
                &MessageCreateEvent {
                    message: LogMessage {
                        id,
                        guild_id: "g1".to_string(),
                        channel_id: "ch-1".to_string(),
                        author: Some(user("u1", "alice")),
                        content: format!("msg {i}"),
                        ..Default::default()
                    },
                },
            )
            .await;
    }
    env.svc
        .on_message_delete_bulk(
            &client_dyn,
            &MessageDeleteBulkEvent {
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
                messages: short_ids,
            },
        )
        .await;
    let embeds = sent_embeds(&env.client);
    assert_eq!(embeds.len(), 1);
    assert_eq!(embeds[0].1.title, "Bulk Message Delete");
    assert!(embeds[0].1.fields[2].value.contains("...and 5 more"));
    reset_client(&env.client);

    // Bulk delete with 15 long messages (>120 chars each) stays bounded <= 1024 chars total.
    let mut ids = Vec::with_capacity(15);
    let long_body = "x".repeat(200);
    for i in 0..15 {
        let id = format!("bulk-{i}");
        ids.push(id.clone());
        env.svc
            .on_message_create(
                &client_dyn,
                &MessageCreateEvent {
                    message: LogMessage {
                        id,
                        guild_id: "g1".to_string(),
                        channel_id: "ch-1".to_string(),
                        author: Some(user("u1", "alice")),
                        content: long_body.clone(),
                        ..Default::default()
                    },
                },
            )
            .await;
    }
    env.svc
        .on_message_delete_bulk(
            &client_dyn,
            &MessageDeleteBulkEvent {
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
                messages: ids,
            },
        )
        .await;
    let embeds = sent_embeds(&env.client);
    assert_eq!(embeds.len(), 1);
    assert_eq!(embeds[0].1.title, "Bulk Message Delete");
    let preview = &embeds[0].1.fields[2].value;
    assert!(preview.len() <= 1024);
    assert!(preview.contains("...and "));

    // 6. FIFO eviction at 500 messages per guild.
    for i in 0..(MAX_CACHED_MESSAGES_PER_GUILD + 10) {
        env.svc
            .on_message_create(
                &client_dyn,
                &MessageCreateEvent {
                    message: LogMessage {
                        id: format!("fifo-{i}"),
                        guild_id: "g1".to_string(),
                        channel_id: "ch-1".to_string(),
                        author: Some(user("u1", "alice")),
                        content: "msg".to_string(),
                        ..Default::default()
                    },
                },
            )
            .await;
    }
    assert!(env.svc.cache().get_message("g1", "fifo-0").is_none());
    assert!(env
        .svc
        .cache()
        .get_message("g1", &format!("fifo-{}", MAX_CACHED_MESSAGES_PER_GUILD + 9))
        .is_some());
}

#[tokio::test]
async fn member_events_three_json_shapes_user_update_and_cache_miss_guard() {
    let env = setup_env(false);
    enable_all_categories(&env, "g1", "mem-ch").await;
    enable_all_categories(&env, "g2", "mem-ch-2").await;
    let client_dyn: Arc<dyn DiscordClient> = env.client.clone();

    // 1. Cache-miss guard on on_guild_member_update without cache or before_update: seed silently.
    env.svc
        .on_guild_member_update(
            &client_dyn,
            &GuildMemberUpdateEvent {
                member: LogMember {
                    guild_id: "g1".to_string(),
                    nick: "FirstNick".to_string(),
                    roles: vec!["r1".to_string()],
                    user: user("u-miss", "miss"),
                    ..Default::default()
                },
                before_update: None,
            },
            None,
        )
        .await;
    assert!(sent_embeds(&env.client).is_empty());

    // 2. Shape 3: GUILD_CREATE and GUILD_MEMBERS_CHUNK raw JSON extraction (primary_guild + legacy clan).
    let gc_raw = r#"{
		"id": "g1",
		"members": [
			{"user": {"id": "u1", "username": "alice", "primary_guild": {"identity_guild_id": "sg1", "identity_enabled": true, "tag": "ALPH", "badge": "b1"}}}
		],
		"presences": [
			{"user": {"id": "u2", "clan": {"identity_guild_id": "sg2", "identity_enabled": false, "tag": "OFF", "badge": "b2"}}}
		]
	}"#;
    let gc_tags = extract_guild_create_server_tags(gc_raw);
    assert_eq!(gc_tags["u1"].tag, "ALPH");
    assert!(gc_tags["u1"].identity_enabled);
    assert!(gc_tags["u2"].is_zero());

    let chunk_raw = r#"{
		"guild_id": "g2",
		"members": [
			{"user": {"id": "u1", "username": "alice", "primary_guild": {"identity_guild_id": "sg1", "identity_enabled": true, "tag": "ALPH", "badge": "b1"}}}
		]
	}"#;
    let chunk_tags = extract_guild_members_chunk_server_tags(chunk_raw);

    env.svc
        .on_guild_create(
            &GuildCreateEvent {
                guild: LogGuild {
                    id: "g1".to_string(),
                    members: vec![LogMember {
                        guild_id: "g1".to_string(),
                        user: LogUser {
                            id: "u1".to_string(),
                            username: "alice".to_string(),
                            global_name: "Alice".to_string(),
                            avatar: "av1".to_string(),
                            discriminator: "0".to_string(),
                        },
                        roles: vec!["r1".to_string()],
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            },
            Some(&gc_tags),
        )
        .await;
    env.svc
        .on_guild_members_chunk(
            &GuildMembersChunkEvent {
                guild_id: "g2".to_string(),
                members: vec![LogMember {
                    guild_id: "g2".to_string(),
                    user: LogUser {
                        id: "u1".to_string(),
                        username: "alice".to_string(),
                        global_name: "Alice".to_string(),
                        avatar: "av1".to_string(),
                        discriminator: "0".to_string(),
                    },
                    roles: vec!["r1".to_string()],
                    ..Default::default()
                }],
                presences: Vec::new(),
            },
            Some(&chunk_tags),
        )
        .await;
    assert!(sent_embeds(&env.client).is_empty());

    // 3. Shape 2: GUILD_MEMBER_ADD + GUILD_MEMBER_UPDATE (nick, guild avatar, roles, server tag removal).
    let add_raw = r#"{"guild_id":"g1","user":{"id":"u3","username":"carol","primary_guild":{"identity_guild_id":"sg3","identity_enabled":true,"tag":"CARL"}}}"#;
    let add_tag = extract_member_event_server_tag(add_raw).expect("add_tag");
    assert_eq!(add_tag.tag, "CARL");

    env.svc
        .on_guild_member_add(
            &client_dyn,
            &GuildMemberAddEvent {
                member: LogMember {
                    guild_id: "g1".to_string(),
                    user: user("u3", "carol"),
                    ..Default::default()
                },
            },
            Some(&add_tag),
        )
        .await;
    let embeds = sent_embeds(&env.client);
    assert_eq!(embeds.len(), 1);
    assert_eq!(embeds[0].1.title, "Member Joined");
    reset_client(&env.client);

    let upd_raw = r#"{"guild_id":"g1","user":{"id":"u3","username":"carol","primary_guild":null}}"#;
    let upd_tag = extract_member_event_server_tag(upd_raw).expect("explicit null primary_guild");
    assert!(upd_tag.is_zero());

    env.svc
        .on_guild_member_update(
            &client_dyn,
            &GuildMemberUpdateEvent {
                member: LogMember {
                    guild_id: "g1".to_string(),
                    nick: "CarolNick".to_string(),
                    avatar: "gav1".to_string(),
                    roles: vec!["r1".to_string(), "r2".to_string()],
                    user: user("u3", "carol"),
                    ..Default::default()
                },
                before_update: None,
            },
            Some(&upd_tag),
        )
        .await;
    let embeds = sent_embeds(&env.client);
    assert_eq!(embeds.len(), 4);
    reset_client(&env.client);

    // 4. Shape 1: USER_UPDATE fans out to both g1 and g2, updating cache so subsequent GUILD_MEMBER_UPDATE does not double-log.
    let user_upd_raw = r#"{"id":"u1","username":"alice2","global_name":"Alice Two","avatar":"av2","primary_guild":{"identity_guild_id":"sg9","identity_enabled":true,"tag":"NEW"}}"#;
    let u_tag = extract_user_update_server_tag(user_upd_raw).expect("u_tag");
    assert_eq!(u_tag.tag, "NEW");

    env.svc
        .on_user_update(
            &client_dyn,
            &UserUpdateEvent {
                user: LogUser {
                    id: "u1".to_string(),
                    username: "alice2".to_string(),
                    global_name: "Alice Two".to_string(),
                    avatar: "av2".to_string(),
                    discriminator: "0".to_string(),
                },
            },
            Some(&u_tag),
        )
        .await;
    // 2 guilds x 3 changes (username, avatar, server_tag) = 6 embeds.
    assert_eq!(sent_embeds(&env.client).len(), 6);
    reset_client(&env.client);

    // Subsequent GUILD_MEMBER_UPDATE with same user fields must NOT double-log.
    env.svc
        .on_guild_member_update(
            &client_dyn,
            &GuildMemberUpdateEvent {
                member: LogMember {
                    guild_id: "g1".to_string(),
                    roles: vec!["r1".to_string()],
                    user: LogUser {
                        id: "u1".to_string(),
                        username: "alice2".to_string(),
                        global_name: "Alice Two".to_string(),
                        avatar: "av2".to_string(),
                        discriminator: "0".to_string(),
                    },
                    ..Default::default()
                },
                before_update: None,
            },
            Some(&u_tag),
        )
        .await;
    assert!(sent_embeds(&env.client).is_empty());

    // 5. Member leave cleans up reverse index and logs cached roles.
    env.svc
        .on_guild_member_remove(
            &client_dyn,
            &GuildMemberRemoveEvent {
                guild_id: "g1".to_string(),
                user: user("u1", "alice2"),
                roles: Vec::new(),
            },
        )
        .await;
    let embeds = sent_embeds(&env.client);
    assert_eq!(embeds.len(), 1);
    assert_eq!(embeds[0].1.title, "Member Left");
    assert!(embeds[0].1.fields[2].value.contains("Member"));
    assert_eq!(
        env.svc.cache().guilds_for_user("u1"),
        vec!["g2".to_string()]
    );
}

#[tokio::test]
async fn presence_typing_and_voice_events() {
    let env = setup_env(false);
    enable_all_categories(&env, "g1", "all-ch").await;
    let client_dyn: Arc<dyn DiscordClient> = env.client.clone();

    // Seed member u1.
    env.svc
        .on_guild_create(
            &GuildCreateEvent {
                guild: LogGuild {
                    id: "g1".to_string(),
                    members: vec![LogMember {
                        guild_id: "g1".to_string(),
                        user: LogUser {
                            id: "u1".to_string(),
                            username: "alice".to_string(),
                            avatar: "av1".to_string(),
                            discriminator: "0".to_string(),
                            ..Default::default()
                        },
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            },
            None,
        )
        .await;

    let pres_raw = r#"{
		"guild_id": "g1",
		"status": "online",
		"user": {
			"id": "u1",
			"avatar": "av2",
			"primary_guild": {"identity_guild_id": "sg1", "identity_enabled": true, "tag": "SPOT"}
		}
	}"#;
    let patch = extract_presence_profile_patch(pres_raw).expect("patch");
    assert!(patch.has_avatar);
    assert!(!patch.has_username);
    assert!(patch.has_server_tag);
    assert_eq!(patch.server_tag.tag, "SPOT");

    env.svc
        .on_presence_update_with_profile(
            &client_dyn,
            &PresenceUpdateEvent {
                guild_id: "g1".to_string(),
                presence: LogPresence {
                    user: LogUser {
                        id: "u1".to_string(),
                        avatar: "av2".to_string(),
                        discriminator: "0".to_string(),
                        ..Default::default()
                    },
                    status: "online".to_string(),
                    activities: vec![
                        LogActivity {
                            kind: LogActivityType::Game,
                            name: "Elden Ring".to_string(),
                            ..Default::default()
                        },
                        LogActivity {
                            kind: LogActivityType::Listening,
                            name: "Spotify".to_string(),
                            details: "Time".to_string(),
                            state: "Pink Floyd".to_string(),
                            large_text: "DSOTM".to_string(),
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                },
            },
            Some(&patch),
        )
        .await;
    // avatar + server_tag + status + game + music = 5 embeds.
    assert_eq!(sent_embeds(&env.client).len(), 5);
    reset_client(&env.client);

    // TypingStart (bot self and DMs ignored, normal guild typing logged).
    env.svc
        .on_typing_start(
            &client_dyn,
            &TypingStartEvent {
                guild_id: String::new(),
                channel_id: "dm".to_string(),
                user_id: "u1".to_string(),
                timestamp: 0,
            },
        )
        .await;
    env.svc
        .on_typing_start(
            &client_dyn,
            &TypingStartEvent {
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
                user_id: "bot-1".to_string(),
                timestamp: 0,
            },
        )
        .await;
    env.svc
        .on_typing_start(
            &client_dyn,
            &TypingStartEvent {
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
                user_id: "u1".to_string(),
                timestamp: 1_700_000_000,
            },
        )
        .await;
    let embeds = sent_embeds(&env.client);
    assert_eq!(embeds.len(), 1);
    assert_eq!(embeds[0].1.title, "Typing Started");
    reset_client(&env.client);

    // Voice: join -> move -> mute -> deafen -> leave.
    env.svc
        .on_voice_state_update(
            &client_dyn,
            &VoiceStateUpdateEvent {
                guild_id: "g1".to_string(),
                user_id: "u1".to_string(),
                channel_id: "vc-1".to_string(),
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_voice_state_update(
            &client_dyn,
            &VoiceStateUpdateEvent {
                guild_id: "g1".to_string(),
                user_id: "u1".to_string(),
                channel_id: "vc-2".to_string(),
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_voice_state_update(
            &client_dyn,
            &VoiceStateUpdateEvent {
                guild_id: "g1".to_string(),
                user_id: "u1".to_string(),
                channel_id: "vc-2".to_string(),
                self_mute: true,
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_voice_state_update(
            &client_dyn,
            &VoiceStateUpdateEvent {
                guild_id: "g1".to_string(),
                user_id: "u1".to_string(),
                channel_id: "vc-2".to_string(),
                self_mute: true,
                deaf: true,
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_voice_state_update(
            &client_dyn,
            &VoiceStateUpdateEvent {
                guild_id: "g1".to_string(),
                user_id: "u1".to_string(),
                channel_id: String::new(),
                self_mute: true,
                deaf: true,
                ..Default::default()
            },
        )
        .await;

    let embeds = sent_embeds(&env.client);
    let want_titles = [
        "Voice Channel Joined",
        "Voice Channel Moved",
        "Voice Mute Updated",
        "Voice Deafen Updated",
        "Voice Channel Left",
    ];
    assert_eq!(embeds.len(), want_titles.len());
    for (i, want) in want_titles.iter().enumerate() {
        assert_eq!(embeds[i].1.title, *want);
    }
}

#[tokio::test]
async fn server_channel_role_invite_emoji_and_cache_miss_guards() {
    let env = setup_env(false);
    enable_all_categories(&env, "g1", "srv-ch").await;
    let client_dyn: Arc<dyn DiscordClient> = env.client.clone();

    // Cache-miss guards on GuildUpdate, ChannelUpdate, RoleUpdate, EmojisUpdate.
    env.svc
        .on_guild_update(
            &client_dyn,
            &GuildUpdateEvent {
                guild: LogGuild {
                    id: "g1".to_string(),
                    name: "Kekse".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
    env.svc
        .on_channel_update(
            &client_dyn,
            &ChannelUpdateEvent {
                channel: ChannelEvent {
                    id: "ch-1".to_string(),
                    guild_id: "g1".to_string(),
                    name: "general".to_string(),
                    topic: "old".to_string(),
                    ..Default::default()
                },
                before_update: None,
            },
        )
        .await;
    env.svc
        .on_guild_role_update(
            &client_dyn,
            &GuildRoleEvent {
                guild_id: "g1".to_string(),
                role: LogRole {
                    id: "r1".to_string(),
                    name: "Member".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
    env.svc
        .on_guild_emojis_update(
            &client_dyn,
            &GuildEmojisUpdateEvent {
                guild_id: "g1".to_string(),
                emojis: vec![LogEmoji {
                    id: "e1".to_string(),
                    name: "wave".to_string(),
                    animated: false,
                }],
            },
        )
        .await;
    assert!(sent_embeds(&env.client).is_empty());

    // Actual updates fire properly.
    env.svc
        .on_guild_update(
            &client_dyn,
            &GuildUpdateEvent {
                guild: LogGuild {
                    id: "g1".to_string(),
                    name: "Beta".to_string(),
                    verification_level: 3,
                    ..Default::default()
                },
            },
        )
        .await;
    env.svc
        .on_channel_create(
            &client_dyn,
            &ChannelEvent {
                id: "ch-2".to_string(),
                guild_id: "g1".to_string(),
                name: "announcements".to_string(),
                channel_type: 5,
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_channel_update(
            &client_dyn,
            &ChannelUpdateEvent {
                channel: ChannelEvent {
                    id: "ch-1".to_string(),
                    guild_id: "g1".to_string(),
                    name: "general-chat".to_string(),
                    topic: "new topic".to_string(),
                    rate_limit_per_user: 5,
                    ..Default::default()
                },
                before_update: None,
            },
        )
        .await;
    env.svc
        .on_channel_delete(
            &client_dyn,
            &ChannelEvent {
                id: "ch-2".to_string(),
                guild_id: "g1".to_string(),
                name: "announcements".to_string(),
                channel_type: 5,
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_guild_role_create(
            &client_dyn,
            &GuildRoleEvent {
                guild_id: "g1".to_string(),
                role: LogRole {
                    id: "r2".to_string(),
                    name: "VIP".to_string(),
                    color: 0x00FF00,
                    ..Default::default()
                },
            },
        )
        .await;
    env.svc
        .on_guild_role_update(
            &client_dyn,
            &GuildRoleEvent {
                guild_id: "g1".to_string(),
                role: LogRole {
                    id: "r1".to_string(),
                    name: "Citizens".to_string(),
                    hoist: true,
                    ..Default::default()
                },
            },
        )
        .await;
    env.svc
        .on_guild_role_delete(
            &client_dyn,
            &GuildRoleDeleteEvent {
                guild_id: "g1".to_string(),
                role_id: "r2".to_string(),
            },
        )
        .await;
    env.svc
        .on_invite_create(
            &client_dyn,
            &InviteCreateEvent {
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
                code: "inv1".to_string(),
                inviter: Some(user("u1", "alice")),
                max_uses: 5,
                max_age: 3600,
                temporary: false,
            },
        )
        .await;
    env.svc
        .on_invite_delete(
            &client_dyn,
            &InviteDeleteEvent {
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
                code: "inv1".to_string(),
            },
        )
        .await;
    env.svc
        .on_guild_emojis_update(
            &client_dyn,
            &GuildEmojisUpdateEvent {
                guild_id: "g1".to_string(),
                emojis: vec![
                    LogEmoji {
                        id: "e1".to_string(),
                        name: "hello".to_string(),
                        animated: false,
                    },
                    LogEmoji {
                        id: "e2".to_string(),
                        name: "party".to_string(),
                        animated: false,
                    },
                ],
            },
        )
        .await;

    let embeds = sent_embeds(&env.client);
    let want = [
        "Server Updated",
        "Channel Created",
        "Channel Updated",
        "Channel Deleted",
        "Role Created",
        "Role Updated",
        "Role Deleted",
        "Invite Created",
        "Invite Deleted",
        "Server Emojis Updated",
    ];
    assert_eq!(embeds.len(), want.len());
    for (i, title) in want.iter().enumerate() {
        assert_eq!(embeds[i].1.title, *title);
    }
}

#[tokio::test]
async fn per_category_routing_plain_text_and_formatting_bounds() {
    let env = setup_env(false);
    env.logs
        .set_routing_mode("g1", RoutingMode::PerCategory)
        .await
        .unwrap();
    env.logs
        .set_category_channel("g1", LogCategory::Typing, "typing-ch")
        .await
        .unwrap();
    env.logs
        .set_category_enabled("g1", LogCategory::Typing, true)
        .await
        .unwrap();
    env.logs.set_global_embed("g1", false).await.unwrap();

    let client_dyn: Arc<dyn DiscordClient> = env.client.clone();
    env.svc
        .on_typing_start(
            &client_dyn,
            &TypingStartEvent {
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
                user_id: "u1".to_string(),
                timestamp: 0,
            },
        )
        .await;
    assert!(sent_embeds(&env.client).is_empty());
    let msgs = sent_messages(&env.client);
    assert_eq!(msgs.len(), 1);
    assert_eq!(msgs[0].0, "typing-ch");
    assert!(msgs[0].1.contains("Typing Started"));

    // Formatting safety bounds.
    let huge = "a".repeat(1500);
    let mut fields = Vec::with_capacity(8);
    fields.push(LogField {
        name: "Empty".to_string(),
        value: "   ".to_string(),
        inline: false,
    });
    for i in 0..7 {
        fields.push(LogField {
            name: format!("F{i}"),
            value: huge.clone(),
            inline: false,
        });
    }
    let entry = LogEntry {
        guild_id: "g1".to_string(),
        event_type: LogEventType::MessageEdit,
        title: "Huge Entry".to_string(),
        description: "d".repeat(1500),
        fields,
        thumbnail_url: String::new(),
        timestamp: None,
    };

    let embed = render_embed(
        &entry,
        &GuildSettings {
            embed_footer: "Footer".to_string(),
            ..Default::default()
        },
    );
    assert_eq!(embed.fields[0].value, "-");
    for f in &embed.fields {
        assert!(f.value.len() <= 1024);
    }
    assert!(embed_total_chars(&embed) <= 6000);

    let plain = render_plain_text(&entry);
    assert!(plain.len() <= 2000);
    assert!(plain.ends_with("..."));
}

#[tokio::test]
async fn start_dispatcher_drains_on_cancel_and_bind_session_raw_events() {
    let env = setup_env(false);
    enable_all_categories(&env, "g1", "disp-ch").await;
    let client_dyn: Arc<dyn DiscordClient> = env.client.clone();

    let cancel = CancellationToken::new();
    let done = env.svc.start_dispatcher(cancel.clone());

    for i in 0..10 {
        env.svc
            .on_typing_start(
                &client_dyn,
                &TypingStartEvent {
                    guild_id: "g1".to_string(),
                    channel_id: "ch-1".to_string(),
                    user_id: format!("u-{i}"),
                    timestamp: 0,
                },
            )
            .await;
    }

    cancel.cancel();
    tokio::time::timeout(Duration::from_secs(3), done)
        .await
        .expect("timed out waiting for start_dispatcher to drain")
        .expect("dispatcher task panicked");

    assert_eq!(sent_embeds(&env.client).len(), 10);
}

#[tokio::test]
async fn regression_uncached_offline_presence_and_partial_cached_message_update() {
    let env = setup_env(false);
    enable_all_categories(&env, "g1", "reg-ch").await;
    env.logs
        .set_event_enabled("g1", LogEventType::MessageCreate, false)
        .await
        .unwrap();
    let client_dyn: Arc<dyn DiscordClient> = env.client.clone();

    // Bug 1 regression: uncached user receiving offline must NOT emit offline -> offline.
    env.svc
        .on_presence_update(
            &client_dyn,
            &PresenceUpdateEvent {
                guild_id: "g1".to_string(),
                presence: LogPresence {
                    user: user("u-off", "offlineuser"),
                    status: "offline".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
    assert!(sent_embeds(&env.client).is_empty());
    let snap = env
        .svc
        .cache()
        .get_presence("g1", "u-off")
        .expect("cached offline presence");
    assert_eq!(snap.status, "offline");

    // Transitioning offline -> online emits 1 Status Updated embed.
    env.svc
        .on_presence_update(
            &client_dyn,
            &PresenceUpdateEvent {
                guild_id: "g1".to_string(),
                presence: LogPresence {
                    user: user("u-off", "offlineuser"),
                    status: "online".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
    let embeds = sent_embeds(&env.client);
    assert_eq!(embeds.len(), 1);
    assert_eq!(embeds[0].1.title, "Status Updated");
    reset_client(&env.client);

    // Bug 2 regression: cached message receiving partial unedited MESSAGE_UPDATE must NOT emit or overwrite.
    env.svc
        .on_message_create(
            &client_dyn,
            &MessageCreateEvent {
                message: LogMessage {
                    id: "msg-pin-1".to_string(),
                    guild_id: "g1".to_string(),
                    channel_id: "ch-1".to_string(),
                    author: Some(user("u1", "alice")),
                    content: "important pinned message".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
    env.svc
        .on_message_update(
            &client_dyn,
            &MessageUpdateEvent {
                message: LogMessage {
                    id: "msg-pin-1".to_string(),
                    guild_id: "g1".to_string(),
                    channel_id: "ch-1".to_string(),
                    pinned: true,
                    ..Default::default()
                },
            },
        )
        .await;
    assert!(sent_embeds(&env.client).is_empty());
    let cached_msg = env
        .svc
        .cache()
        .get_message("g1", "msg-pin-1")
        .expect("cached message");
    assert_eq!(cached_msg.content, "important pinned message");
}

#[tokio::test]
async fn per_event_channel_routing_dispatch() {
    let env = setup_env(false);
    env.guilds
        .upsert(GuildSettings {
            guild_id: "g1".to_string(),
            modlog_channel_id: "legacy-mod-ch".to_string(),
            ..Default::default()
        })
        .await
        .unwrap();
    env.logs
        .set_routing_mode("g1", RoutingMode::PerEvent)
        .await
        .unwrap();
    env.logs
        .set_category_channel("g1", LogCategory::Voice, "voice-cat-ch")
        .await
        .unwrap();
    env.logs
        .set_event_channel("g1", LogEventType::VoiceJoin, "voice-join-ch")
        .await
        .unwrap();
    env.logs
        .set_category_enabled("g1", LogCategory::Voice, true)
        .await
        .unwrap();
    env.logs
        .set_category_enabled("g1", LogCategory::Reactions, true)
        .await
        .unwrap();

    let client_dyn: Arc<dyn DiscordClient> = env.client.clone();

    // 1. voice_join -> voice-join-ch
    env.svc
        .on_voice_state_update(
            &client_dyn,
            &VoiceStateUpdateEvent {
                guild_id: "g1".to_string(),
                user_id: "u1".to_string(),
                channel_id: "vc-1".to_string(),
                ..Default::default()
            },
        )
        .await;
    // 2. voice_leave -> voice-cat-ch
    env.svc
        .on_voice_state_update(
            &client_dyn,
            &VoiceStateUpdateEvent {
                guild_id: "g1".to_string(),
                user_id: "u1".to_string(),
                channel_id: String::new(),
                ..Default::default()
            },
        )
        .await;
    // 3. message_reaction_add has neither event nor category channel -> 0 sends
    env.svc
        .on_message_reaction_add(
            &client_dyn,
            &MessageReactionAddEvent {
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
                message_id: "m1".to_string(),
                user_id: "u1".to_string(),
                emoji: LogEmoji {
                    name: "👍".to_string(),
                    ..Default::default()
                },
                member_user: None,
            },
        )
        .await;
    // 4. mod_warn falls back to legacy modlog_channel_id
    env.svc
        .log_moderation(
            env.client.clone(),
            ModAuditEntry {
                guild_id: "g1".to_string(),
                event_type: LogEventType::ModWarn.as_str().to_string(),
                action: "Warn".to_string(),
                target_id: "u1".to_string(),
                moderator_id: "mod1".to_string(),
                reason: "rule check".to_string(),
                details: String::new(),
            },
        )
        .await;

    let embeds = sent_embeds(&env.client);
    assert_eq!(embeds.len(), 3);
    assert_eq!(embeds[0].0, "voice-join-ch");
    assert_eq!(embeds[0].1.title, "Voice Channel Joined");
    assert_eq!(embeds[1].0, "voice-cat-ch");
    assert_eq!(embeds[1].1.title, "Voice Channel Left");
    assert_eq!(embeds[2].0, "legacy-mod-ch");
    assert_eq!(embeds[2].1.title, "Moderation: Warn");
}

#[tokio::test]
async fn new_message_reaction_poll_pin_and_interaction_events() {
    let env = setup_env(false);
    env.logs.set_single_channel("g1", "msg-ch").await.unwrap();
    let client_dyn: Arc<dyn DiscordClient> = env.client.clone();

    // 1. on_message_create ALWAYS caches guild messages even when message_create is disabled.
    env.svc
        .on_message_create(
            &client_dyn,
            &MessageCreateEvent {
                message: LogMessage {
                    id: "cached-disabled-1".to_string(),
                    guild_id: "g1".to_string(),
                    channel_id: "ch-1".to_string(),
                    author: Some(user("u1", "alice")),
                    content: "cached while disabled".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
    assert!(sent_embeds(&env.client).is_empty());
    let cached = env
        .svc
        .cache()
        .get_message("g1", "cached-disabled-1")
        .expect("cached while disabled");
    assert_eq!(cached.content, "cached while disabled");

    enable_all_categories(&env, "g1", "msg-ch").await;

    env.svc
        .on_message_create(
            &client_dyn,
            &MessageCreateEvent {
                message: LogMessage {
                    id: "bot-send-1".to_string(),
                    guild_id: "g1".to_string(),
                    channel_id: "ch-1".to_string(),
                    author: Some(user("bot-1", "bot")),
                    content: "bot says hi".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
    env.svc
        .on_message_create(
            &client_dyn,
            &MessageCreateEvent {
                message: LogMessage {
                    id: "user-send-1".to_string(),
                    guild_id: "g1".to_string(),
                    channel_id: "ch-1".to_string(),
                    author: Some(user("u1", "alice")),
                    content: "user says hi".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
    let embeds = sent_embeds(&env.client);
    assert_eq!(embeds.len(), 1);
    assert_eq!(embeds[0].1.title, "Message Sent");
    reset_client(&env.client);

    // 2. Reactions
    env.svc
        .on_message_reaction_add(
            &client_dyn,
            &MessageReactionAddEvent {
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
                message_id: "m1".to_string(),
                user_id: "bot-1".to_string(),
                emoji: LogEmoji {
                    name: "🔥".to_string(),
                    ..Default::default()
                },
                member_user: None,
            },
        )
        .await;
    env.svc
        .on_message_reaction_add(
            &client_dyn,
            &MessageReactionAddEvent {
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
                message_id: "m1".to_string(),
                user_id: "u1".to_string(),
                emoji: LogEmoji {
                    id: "99".to_string(),
                    name: "pog".to_string(),
                    animated: false,
                },
                member_user: None,
            },
        )
        .await;
    env.svc
        .on_message_reaction_remove(
            &client_dyn,
            &MessageReactionRemoveEvent {
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
                message_id: "m1".to_string(),
                user_id: "bot-1".to_string(),
                emoji: LogEmoji {
                    name: "🔥".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
    env.svc
        .on_message_reaction_remove(
            &client_dyn,
            &MessageReactionRemoveEvent {
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
                message_id: "m1".to_string(),
                user_id: "u1".to_string(),
                emoji: LogEmoji {
                    name: "👍".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
    env.svc
        .on_message_reaction_remove_all(
            &client_dyn,
            &MessageReactionRemoveAllEvent {
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
                message_id: "m1".to_string(),
            },
        )
        .await;
    let rem_emoji_ev = extract_reaction_remove_emoji(
        r#"{"guild_id":"g1","channel_id":"ch-1","message_id":"m1","emoji":{"id":"55","name":"kek","animated":true}}"#,
    )
    .expect("extract_reaction_remove_emoji");
    assert_eq!(rem_emoji_ev.emoji.name, "kek");
    assert_eq!(rem_emoji_ev.emoji.id, "55");
    env.svc
        .on_message_reaction_remove_emoji(&client_dyn, &rem_emoji_ev)
        .await;

    // 3. Poll votes + ChannelPinsUpdate
    env.svc
        .on_message_poll_vote_add(
            &client_dyn,
            &MessagePollVoteEvent {
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
                message_id: "poll-1".to_string(),
                user_id: "bot-1".to_string(),
                answer_id: 1,
            },
        )
        .await;
    env.svc
        .on_message_poll_vote_add(
            &client_dyn,
            &MessagePollVoteEvent {
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
                message_id: "poll-1".to_string(),
                user_id: "u1".to_string(),
                answer_id: 2,
            },
        )
        .await;
    env.svc
        .on_message_poll_vote_remove(
            &client_dyn,
            &MessagePollVoteEvent {
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
                message_id: "poll-1".to_string(),
                user_id: "bot-1".to_string(),
                answer_id: 1,
            },
        )
        .await;
    env.svc
        .on_message_poll_vote_remove(
            &client_dyn,
            &MessagePollVoteEvent {
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
                message_id: "poll-1".to_string(),
                user_id: "u1".to_string(),
                answer_id: 2,
            },
        )
        .await;
    env.svc
        .on_channel_pins_update(
            &client_dyn,
            &ChannelPinsUpdateEvent {
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
                last_pin_timestamp: "2026-12-14T16:00:00Z".to_string(),
            },
        )
        .await;

    // 4. InteractionCreate
    env.svc
        .on_interaction_create(
            &client_dyn,
            &Interaction {
                id: "int-comp".to_string(),
                guild_id: "g1".to_string(),
                kind: InteractionType::MessageComponent,
                member: Some(Member {
                    user: Some(User {
                        id: "u1".to_string(),
                        username: "alice".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_interaction_create(
            &client_dyn,
            &Interaction {
                id: "int-modal".to_string(),
                guild_id: "g1".to_string(),
                kind: InteractionType::ModalSubmit,
                member: Some(Member {
                    user: Some(User {
                        id: "u1".to_string(),
                        username: "alice".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_interaction_create(
            &client_dyn,
            &Interaction {
                id: "int-auto".to_string(),
                guild_id: "g1".to_string(),
                kind: InteractionType::Autocomplete,
                data: InteractionData::Autocomplete(ApplicationCommandData {
                    name: "settings".to_string(),
                    ..Default::default()
                }),
                member: Some(Member {
                    user: Some(User {
                        id: "u1".to_string(),
                        username: "alice".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_interaction_create(
            &client_dyn,
            &Interaction {
                id: "int-dm".to_string(),
                guild_id: String::new(),
                kind: InteractionType::ApplicationCommand,
                data: InteractionData::ApplicationCommand(ApplicationCommandData {
                    name: "ping".to_string(),
                    ..Default::default()
                }),
                user: Some(User {
                    id: "u1".to_string(),
                    username: "alice".to_string(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_interaction_create(
            &client_dyn,
            &Interaction {
                id: "int-bot".to_string(),
                guild_id: "g1".to_string(),
                kind: InteractionType::ApplicationCommand,
                data: InteractionData::ApplicationCommand(ApplicationCommandData {
                    name: "ping".to_string(),
                    ..Default::default()
                }),
                member: Some(Member {
                    user: Some(User {
                        id: "bot-1".to_string(),
                        username: "bot".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_interaction_create(
            &client_dyn,
            &Interaction {
                id: "int-cmd".to_string(),
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
                kind: InteractionType::ApplicationCommand,
                data: InteractionData::ApplicationCommand(ApplicationCommandData {
                    name: "warn".to_string(),
                    ..Default::default()
                }),
                member: Some(Member {
                    user: Some(User {
                        id: "u1".to_string(),
                        username: "alice".to_string(),
                        discriminator: "0".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;

    let embeds = sent_embeds(&env.client);
    let want_titles = [
        "Reaction Added",
        "Reaction Removed",
        "Reactions Cleared",
        "Reaction Emoji Cleared",
        "Poll Vote Added",
        "Poll Vote Removed",
        "Channel Pins Updated",
        "Slash Command Used",
    ];
    assert_eq!(embeds.len(), want_titles.len());
    for (i, want) in want_titles.iter().enumerate() {
        assert_eq!(embeds[i].1.title, *want);
    }
}

#[tokio::test]
async fn new_member_presence_voice_and_stage_events() {
    let env = setup_env(false);
    enable_all_categories(&env, "g1", "mem-ch").await;
    let client_dyn: Arc<dyn DiscordClient> = env.client.clone();

    let past = Utc::now() - chrono::Duration::minutes(10);
    let future = Utc::now() + chrono::Duration::minutes(30);
    let boost_time = Utc::now() - chrono::Duration::hours(1);

    env.svc
        .on_guild_create(
            &GuildCreateEvent {
                guild: LogGuild {
                    id: "g1".to_string(),
                    members: vec![LogMember {
                        guild_id: "g1".to_string(),
                        user: user("u1", "alice"),
                        pending: true,
                        communication_disabled_until: Some(past),
                        ..Default::default()
                    }],
                    stage_instances: vec![StageInstanceEvent {
                        id: "st-seed".to_string(),
                        guild_id: "g1".to_string(),
                        channel_id: "st-ch".to_string(),
                        topic: "Seeded Stage".to_string(),
                        privacy_level: LogStagePrivacyLevel::GuildOnly as u8,
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            },
            None,
        )
        .await;

    // 1. Expired timeout cleared on unrelated Nick update -> ONLY Nickname Changed.
    env.svc
        .on_guild_member_update(
            &client_dyn,
            &GuildMemberUpdateEvent {
                member: LogMember {
                    guild_id: "g1".to_string(),
                    user: user("u1", "alice"),
                    nick: "Ali".to_string(),
                    pending: true,
                    communication_disabled_until: None,
                    ..Default::default()
                },
                before_update: None,
            },
            None,
        )
        .await;
    let embeds = sent_embeds(&env.client);
    assert_eq!(embeds.len(), 1);
    assert_eq!(embeds[0].1.title, "Nickname Changed");
    reset_client(&env.client);

    // 2. member_boost + member_pending + external active member_timeout.
    env.svc
        .on_guild_member_update(
            &client_dyn,
            &GuildMemberUpdateEvent {
                member: LogMember {
                    guild_id: "g1".to_string(),
                    user: user("u1", "alice"),
                    nick: "Ali".to_string(),
                    pending: false,
                    premium_since: Some(boost_time),
                    communication_disabled_until: Some(future),
                    ..Default::default()
                },
                before_update: None,
            },
            None,
        )
        .await;
    assert_eq!(sent_embeds(&env.client).len(), 3);
    reset_client(&env.client);

    // 3. Bot-initiated timeout and untimeout suppress duplicate member_timeout events.
    let future2 = Utc::now() + chrono::Duration::minutes(45);
    env.svc.mark_mod_action("g1", "u1", "timeout");
    env.svc
        .on_guild_member_update(
            &client_dyn,
            &GuildMemberUpdateEvent {
                member: LogMember {
                    guild_id: "g1".to_string(),
                    user: user("u1", "alice"),
                    nick: "Ali".to_string(),
                    pending: false,
                    premium_since: Some(boost_time),
                    communication_disabled_until: Some(future2),
                    ..Default::default()
                },
                before_update: None,
            },
            None,
        )
        .await;
    env.svc.mark_mod_action("g1", "u1", "untimeout");
    env.svc
        .on_guild_member_update(
            &client_dyn,
            &GuildMemberUpdateEvent {
                member: LogMember {
                    guild_id: "g1".to_string(),
                    user: user("u1", "alice"),
                    nick: "Ali".to_string(),
                    pending: false,
                    premium_since: Some(boost_time),
                    communication_disabled_until: None,
                    ..Default::default()
                },
                before_update: None,
            },
            None,
        )
        .await;
    assert!(sent_embeds(&env.client).is_empty());

    // 4. Presence: uncached offline + empty client status -> 0 logs.
    env.svc
        .on_presence_update(
            &client_dyn,
            &PresenceUpdateEvent {
                guild_id: "g1".to_string(),
                presence: LogPresence {
                    user: user("u-off-2", "off"),
                    status: "offline".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
    assert!(sent_embeds(&env.client).is_empty());

    env.svc
        .on_presence_update(
            &client_dyn,
            &PresenceUpdateEvent {
                guild_id: "g1".to_string(),
                presence: LogPresence {
                    user: user("u1", "alice"),
                    status: "online".to_string(),
                    client_status: LogClientStatus {
                        desktop: "online".to_string(),
                        ..Default::default()
                    },
                    activities: vec![LogActivity {
                        kind: LogActivityType::Custom,
                        state: "Coding Rust".to_string(),
                        emoji: LogEmoji {
                            name: "🚀".to_string(),
                            ..Default::default()
                        },
                        ..Default::default()
                    }],
                },
            },
        )
        .await;
    assert_eq!(sent_embeds(&env.client).len(), 3);
    reset_client(&env.client);

    // Partial PresenceUpdate preserves ClientStatus.
    env.svc
        .on_presence_update(
            &client_dyn,
            &PresenceUpdateEvent {
                guild_id: "g1".to_string(),
                presence: LogPresence {
                    user: user("u1", "alice"),
                    status: String::new(),
                    client_status: LogClientStatus::default(),
                    activities: vec![LogActivity {
                        kind: LogActivityType::Custom,
                        state: "Testing".to_string(),
                        emoji: LogEmoji {
                            name: "🚀".to_string(),
                            ..Default::default()
                        },
                        ..Default::default()
                    }],
                },
            },
        )
        .await;
    let embeds = sent_embeds(&env.client);
    assert_eq!(embeds.len(), 1);
    assert_eq!(embeds[0].1.title, "Custom Status Updated");
    reset_client(&env.client);

    // 5. Voice: stream, video, suppress.
    env.svc
        .on_voice_state_update(
            &client_dyn,
            &VoiceStateUpdateEvent {
                guild_id: "g1".to_string(),
                user_id: "u1".to_string(),
                channel_id: "vc-1".to_string(),
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_voice_state_update(
            &client_dyn,
            &VoiceStateUpdateEvent {
                guild_id: "g1".to_string(),
                user_id: "u1".to_string(),
                channel_id: "vc-1".to_string(),
                self_stream: true,
                self_video: true,
                suppress: true,
                ..Default::default()
            },
        )
        .await;
    assert_eq!(sent_embeds(&env.client).len(), 4);
    reset_client(&env.client);

    // 6. Stage: cache-miss silent seed, then create/update/delete + seeded update.
    env.svc
        .on_stage_instance_update(
            &client_dyn,
            &StageInstanceEvent {
                id: "st-miss".to_string(),
                guild_id: "g1".to_string(),
                channel_id: "st-ch".to_string(),
                topic: "Silent Seed".to_string(),
                ..Default::default()
            },
        )
        .await;
    assert!(sent_embeds(&env.client).is_empty());

    env.svc
        .on_stage_instance_create(
            &client_dyn,
            &StageInstanceEvent {
                id: "st-1".to_string(),
                guild_id: "g1".to_string(),
                channel_id: "st-ch".to_string(),
                topic: "Town Hall".to_string(),
                privacy_level: LogStagePrivacyLevel::GuildOnly as u8,
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_stage_instance_update(
            &client_dyn,
            &StageInstanceEvent {
                id: "st-1".to_string(),
                guild_id: "g1".to_string(),
                channel_id: "st-ch".to_string(),
                topic: "Q&A Session".to_string(),
                privacy_level: LogStagePrivacyLevel::GuildOnly as u8,
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_stage_instance_delete(
            &client_dyn,
            &StageInstanceEvent {
                id: "st-1".to_string(),
                guild_id: "g1".to_string(),
                channel_id: "st-ch".to_string(),
                topic: "Q&A Session".to_string(),
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_stage_instance_update(
            &client_dyn,
            &StageInstanceEvent {
                id: "st-seed".to_string(),
                guild_id: "g1".to_string(),
                channel_id: "st-ch".to_string(),
                topic: "Updated Seeded Stage".to_string(),
                privacy_level: LogStagePrivacyLevel::GuildOnly as u8,
                ..Default::default()
            },
        )
        .await;
    assert_eq!(sent_embeds(&env.client).len(), 4);
}

#[tokio::test]
async fn threads_stickers_scheduled_events_auto_mod_integrations_and_audit_log() {
    let env = setup_env(false);
    enable_all_categories(&env, "g1", "srv-ch").await;
    let client_dyn: Arc<dyn DiscordClient> = env.client.clone();

    env.svc
        .on_guild_create(
            &GuildCreateEvent {
                guild: LogGuild {
                    id: "g1".to_string(),
                    stickers: vec![LogSticker {
                        id: "stk-1".to_string(),
                        name: "wave".to_string(),
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            },
            None,
        )
        .await;
    env.svc
        .on_thread_list_sync(&ThreadListSyncEvent {
            guild_id: "g1".to_string(),
            threads: vec![ChannelEvent {
                id: "th-sync".to_string(),
                guild_id: "g1".to_string(),
                name: "synced-thread".to_string(),
                parent_id: "ch-1".to_string(),
                channel_type: 11,
                ..Default::default()
            }],
        })
        .await;
    assert!(sent_embeds(&env.client).is_empty());

    // Cache-miss silent seeding.
    env.svc
        .on_thread_update(
            &client_dyn,
            &ThreadUpdateEvent {
                channel: ChannelEvent {
                    id: "th-miss".to_string(),
                    guild_id: "g1".to_string(),
                    name: "miss".to_string(),
                    channel_type: 11,
                    ..Default::default()
                },
                before_update: None,
            },
        )
        .await;
    env.svc
        .on_guild_stickers_update(
            &client_dyn,
            &GuildStickersUpdateEvent {
                guild_id: "g2".to_string(),
                stickers: vec![LogSticker {
                    id: "stk-g2".to_string(),
                    name: "g2-sticker".to_string(),
                    ..Default::default()
                }],
            },
        )
        .await;
    env.svc
        .on_guild_scheduled_event_update(
            &client_dyn,
            &GuildScheduledEvent {
                id: "se-miss".to_string(),
                guild_id: "g1".to_string(),
                name: "miss".to_string(),
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_automod_rule_update(
            &client_dyn,
            &AutoModRuleEvent {
                id: "am-miss".to_string(),
                guild_id: "g1".to_string(),
                name: "miss".to_string(),
                ..Default::default()
            },
        )
        .await;
    assert!(sent_embeds(&env.client).is_empty());

    // 1. Threads.
    env.svc
        .on_thread_create(
            &client_dyn,
            &ChannelEvent {
                id: "th-1".to_string(),
                guild_id: "g1".to_string(),
                parent_id: "ch-1".to_string(),
                name: "bug-report".to_string(),
                channel_type: 11,
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_thread_update(
            &client_dyn,
            &ThreadUpdateEvent {
                channel: ChannelEvent {
                    id: "th-1".to_string(),
                    guild_id: "g1".to_string(),
                    parent_id: "ch-1".to_string(),
                    name: "bug-report-v2".to_string(),
                    channel_type: 11,
                    archived: true,
                    locked: true,
                    ..Default::default()
                },
                before_update: None,
            },
        )
        .await;
    env.svc
        .on_thread_members_update(
            &client_dyn,
            &ThreadMembersUpdateEvent {
                id: "th-1".to_string(),
                guild_id: "g1".to_string(),
                member_count: 2,
                added_members: vec!["u1".to_string()],
                removed_members: vec!["u2".to_string()],
            },
        )
        .await;
    env.svc
        .on_thread_member_update(
            &client_dyn,
            &ThreadMemberUpdateEvent {
                id: "th-1".to_string(),
                guild_id: "g1".to_string(),
                user_id: "u1".to_string(),
                flags: 1,
            },
        )
        .await;
    env.svc
        .on_thread_delete(
            &client_dyn,
            &ChannelEvent {
                id: "th-1".to_string(),
                guild_id: "g1".to_string(),
                parent_id: "ch-1".to_string(),
                ..Default::default()
            },
        )
        .await;

    // 2. Stickers.
    env.svc
        .on_guild_stickers_update(
            &client_dyn,
            &GuildStickersUpdateEvent {
                guild_id: "g1".to_string(),
                stickers: vec![
                    LogSticker {
                        id: "stk-1".to_string(),
                        name: "wave-v2".to_string(),
                        ..Default::default()
                    },
                    LogSticker {
                        id: "stk-2".to_string(),
                        name: "hype".to_string(),
                        ..Default::default()
                    },
                ],
            },
        )
        .await;

    // 3. Scheduled Events.
    let start = Utc::now() + chrono::Duration::hours(1);
    env.svc
        .on_guild_scheduled_event_create(
            &client_dyn,
            &GuildScheduledEvent {
                id: "se-1".to_string(),
                guild_id: "g1".to_string(),
                channel_id: "vc-1".to_string(),
                name: "Game Night".to_string(),
                scheduled_start_time: Some(start),
                status: LogScheduledEventStatus::Scheduled,
                entity_type: LogScheduledEventEntityType::Voice,
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_guild_scheduled_event_update(
            &client_dyn,
            &GuildScheduledEvent {
                id: "se-1".to_string(),
                guild_id: "g1".to_string(),
                channel_id: "vc-1".to_string(),
                name: "Game Night LIVE".to_string(),
                scheduled_start_time: Some(start),
                status: LogScheduledEventStatus::Active,
                entity_type: LogScheduledEventEntityType::Voice,
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_guild_scheduled_event_user_add(
            &client_dyn,
            &GuildScheduledEventUserEvent {
                guild_id: "g1".to_string(),
                guild_scheduled_event_id: "se-1".to_string(),
                user_id: "u1".to_string(),
            },
        )
        .await;
    env.svc
        .on_guild_scheduled_event_user_remove(
            &client_dyn,
            &GuildScheduledEventUserEvent {
                guild_id: "g1".to_string(),
                guild_scheduled_event_id: "se-1".to_string(),
                user_id: "u1".to_string(),
            },
        )
        .await;
    env.svc
        .on_guild_scheduled_event_delete(
            &client_dyn,
            &GuildScheduledEvent {
                id: "se-1".to_string(),
                guild_id: "g1".to_string(),
                name: "Game Night LIVE".to_string(),
                ..Default::default()
            },
        )
        .await;

    // 4. AutoMod.
    env.svc
        .on_automod_rule_create(
            &client_dyn,
            &AutoModRuleEvent {
                id: "am-1".to_string(),
                guild_id: "g1".to_string(),
                name: "Block Bad Words".to_string(),
                enabled: true,
                trigger_type: LogAutoModTriggerType::Keyword,
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_automod_rule_update(
            &client_dyn,
            &AutoModRuleEvent {
                id: "am-1".to_string(),
                guild_id: "g1".to_string(),
                name: "Block Bad Words Strict".to_string(),
                enabled: false,
                trigger_type: LogAutoModTriggerType::Keyword,
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_automod_action_execution(
            &client_dyn,
            &AutoModActionExecutionEvent {
                guild_id: "g1".to_string(),
                rule_id: "am-1".to_string(),
                user_id: "u1".to_string(),
                channel_id: "ch-1".to_string(),
                matched_keyword: "badword".to_string(),
                content: "badword message".to_string(),
                action_type: LogAutoModActionType::BlockMessage,
            },
        )
        .await;
    env.svc
        .on_automod_rule_delete(
            &client_dyn,
            &AutoModRuleEvent {
                id: "am-1".to_string(),
                guild_id: "g1".to_string(),
                name: "Block Bad Words Strict".to_string(),
                ..Default::default()
            },
        )
        .await;

    // 5. Webhooks, Integrations, AuditLog, CommandPermissions.
    env.svc
        .on_webhooks_update(
            &client_dyn,
            &WebhooksUpdateEvent {
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
            },
        )
        .await;
    env.svc
        .on_guild_integrations_update(
            &client_dyn,
            &GuildIntegrationsUpdateEvent {
                guild_id: "g1".to_string(),
            },
        )
        .await;
    env.svc
        .on_integration_create(
            &client_dyn,
            &IntegrationEvent {
                guild_id: "g1".to_string(),
                id: "int-1".to_string(),
                name: "Twitch".to_string(),
                kind: "twitch".to_string(),
                enabled: true,
            },
        )
        .await;
    env.svc
        .on_integration_update(
            &client_dyn,
            &IntegrationEvent {
                guild_id: "g1".to_string(),
                id: "int-1".to_string(),
                name: "Twitch".to_string(),
                kind: "twitch".to_string(),
                enabled: false,
            },
        )
        .await;
    env.svc
        .on_integration_delete(
            &client_dyn,
            &IntegrationDeleteEvent {
                guild_id: "g1".to_string(),
                id: "int-1".to_string(),
                application_id: "app-1".to_string(),
            },
        )
        .await;
    env.svc
        .on_guild_audit_log_entry_create(
            &client_dyn,
            &GuildAuditLogEntryEvent {
                guild_id: "g1".to_string(),
                id: "al-1".to_string(),
                user_id: "mod-1".to_string(),
                target_id: "u2".to_string(),
                action_type: Some(20),
                reason: "spam".to_string(),
            },
        )
        .await;
    env.svc
        .on_application_command_permissions_update(
            &client_dyn,
            &kekse_bot::logging::CommandPermissionsUpdateEvent {
                guild_id: "g1".to_string(),
                id: "cmd-1".to_string(),
                application_id: "app-1".to_string(),
                permission_count: 1,
            },
        )
        .await;

    let embeds = sent_embeds(&env.client);
    // 5 thread + 1 sticker + 5 scheduled + 4 automod + 7 integrations/audit = 22 embeds.
    assert_eq!(embeds.len(), 22);
    assert!(embeds[4].1.fields[0].value.contains("bug-report-v2"));
}

#[tokio::test]
async fn bind_session_dispatches_raw_reaction_remove_emoji_and_stage_events() {
    let env = setup_env(false);
    enable_all_categories(&env, "g1", "bind-ch").await;
    let client_dyn: Arc<dyn DiscordClient> = env.client.clone();

    let reaction_ev = extract_reaction_remove_emoji(
        r#"{
			"guild_id": "g1",
			"channel_id": "ch-1",
			"message_id": "m-raw-1",
			"emoji": {"id": "77", "name": "party"}
		}"#,
    )
    .expect("reaction_remove_emoji");
    env.svc
        .on_message_reaction_remove_emoji(&client_dyn, &reaction_ev)
        .await;

    let stage_ev = extract_stage_instance_json(
        r#"{
			"id": "st-raw-1",
			"guild_id": "g1",
			"channel_id": "st-ch",
			"topic": "Live Stage",
			"privacy_level": 2
		}"#,
    )
    .expect("stage_instance");
    env.svc
        .on_stage_instance_create(&client_dyn, &stage_ev)
        .await;

    let embeds = sent_embeds(&env.client);
    assert_eq!(embeds.len(), 2);
    assert_eq!(embeds[0].1.title, "Reaction Emoji Cleared");
    assert_eq!(embeds[0].0, "bind-ch");
    assert_eq!(embeds[1].1.title, "Stage Started");
    assert_eq!(embeds[1].0, "bind-ch");
}

#[tokio::test]
async fn on_interaction_create_nil_data_and_nil_option_guards() {
    let env = setup_env(false);
    enable_all_categories(&env, "g1", "int-ch").await;
    let client_dyn: Arc<dyn DiscordClient> = env.client.clone();

    // 1. InteractionApplicationCommand with InteractionData::None must not panic and emits 0 embeds.
    env.svc
        .on_interaction_create(
            &client_dyn,
            &Interaction {
                id: "int-nil-data".to_string(),
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
                kind: InteractionType::ApplicationCommand,
                data: InteractionData::None,
                member: Some(Member {
                    user: Some(User {
                        id: "u1".to_string(),
                        username: "alice".to_string(),
                        discriminator: "0".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    assert!(sent_embeds(&env.client).is_empty());

    // 2. InteractionApplicationCommand with empty option name is handled safely without panicking.
    env.svc
        .on_interaction_create(
            &client_dyn,
            &Interaction {
                id: "int-empty-opt".to_string(),
                guild_id: "g1".to_string(),
                channel_id: "ch-1".to_string(),
                kind: InteractionType::ApplicationCommand,
                data: InteractionData::ApplicationCommand(ApplicationCommandData {
                    name: "settings".to_string(),
                    options: vec![CommandOption {
                        name: String::new(),
                        value: CommandOptionValue::String("x".to_string()),
                    }],
                    ..Default::default()
                }),
                member: Some(Member {
                    user: Some(User {
                        id: "u1".to_string(),
                        username: "alice".to_string(),
                        discriminator: "0".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    let embeds = sent_embeds(&env.client);
    assert_eq!(embeds.len(), 1);
    assert_eq!(embeds[0].1.title, "Slash Command Used");
}

async fn emit_all_77_events(env: &TestEnv, guild_id: &str) {
    let client_dyn: Arc<dyn DiscordClient> = env.client.clone();
    let edited_at = Utc::now();

    // Seed baselines silently via on_guild_create.
    env.svc
        .on_guild_create(
            &GuildCreateEvent {
                guild: LogGuild {
                    id: guild_id.to_string(),
                    name: "Kekse".to_string(),
                    roles: vec![LogRole {
                        id: "r-seed".to_string(),
                        name: "Member".to_string(),
                        ..Default::default()
                    }],
                    channels: vec![ChannelEvent {
                        id: "ch-seed".to_string(),
                        guild_id: guild_id.to_string(),
                        name: "general".to_string(),
                        ..Default::default()
                    }],
                    emojis: vec![LogEmoji {
                        id: "e-seed".to_string(),
                        name: "wave".to_string(),
                        animated: false,
                    }],
                    stickers: vec![LogSticker {
                        id: "stk-seed".to_string(),
                        name: "wave".to_string(),
                        ..Default::default()
                    }],
                    members: vec![LogMember {
                        guild_id: guild_id.to_string(),
                        user: LogUser {
                            id: "u-seed".to_string(),
                            username: "alice".to_string(),
                            avatar: "av1".to_string(),
                            discriminator: "0".to_string(),
                            ..Default::default()
                        },
                        pending: true,
                        ..Default::default()
                    }],
                    ..Default::default()
                },
            },
            None,
        )
        .await;

    // 1-6: Moderation (6)
    for (ev, action) in [
        (LogEventType::ModBan, "Ban"),
        (LogEventType::ModUnban, "Unban"),
        (LogEventType::ModKick, "Kick"),
        (LogEventType::ModTimeout, "Timeout"),
        (LogEventType::ModUntimeout, "Untimeout"),
        (LogEventType::ModWarn, "Warn"),
    ] {
        env.svc
            .log_moderation(
                env.client.clone(),
                ModAuditEntry {
                    guild_id: guild_id.to_string(),
                    event_type: ev.as_str().to_string(),
                    action: action.to_string(),
                    target_id: "u-seed".to_string(),
                    moderator_id: "mod-1".to_string(),
                    reason: "test".to_string(),
                    details: String::new(),
                },
            )
            .await;
    }

    // 7-13: Messages (7)
    env.svc
        .on_message_create(
            &client_dyn,
            &MessageCreateEvent {
                message: LogMessage {
                    id: "m-1".to_string(),
                    guild_id: guild_id.to_string(),
                    channel_id: "ch-seed".to_string(),
                    author: Some(user("u-seed", "alice")),
                    content: "hi".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
    env.svc
        .on_message_update(
            &client_dyn,
            &MessageUpdateEvent {
                message: LogMessage {
                    id: "m-1".to_string(),
                    guild_id: guild_id.to_string(),
                    channel_id: "ch-seed".to_string(),
                    author: Some(user("u-seed", "alice")),
                    content: "hi edited".to_string(),
                    edited_timestamp: Some(edited_at),
                    ..Default::default()
                },
            },
        )
        .await;
    env.svc
        .on_message_delete(
            &client_dyn,
            &MessageDeleteEvent {
                id: "m-1".to_string(),
                guild_id: guild_id.to_string(),
                channel_id: "ch-seed".to_string(),
                before_delete: None,
            },
        )
        .await;
    env.svc
        .on_message_delete_bulk(
            &client_dyn,
            &MessageDeleteBulkEvent {
                guild_id: guild_id.to_string(),
                channel_id: "ch-seed".to_string(),
                messages: vec!["m-2".to_string(), "m-3".to_string()],
            },
        )
        .await;
    env.svc
        .on_channel_pins_update(
            &client_dyn,
            &ChannelPinsUpdateEvent {
                guild_id: guild_id.to_string(),
                channel_id: "ch-seed".to_string(),
                last_pin_timestamp: "2026-12-14T16:00:00Z".to_string(),
            },
        )
        .await;
    env.svc
        .on_message_poll_vote_add(
            &client_dyn,
            &MessagePollVoteEvent {
                guild_id: guild_id.to_string(),
                channel_id: "ch-seed".to_string(),
                message_id: "m-poll".to_string(),
                user_id: "u-seed".to_string(),
                answer_id: 1,
            },
        )
        .await;
    env.svc
        .on_message_poll_vote_remove(
            &client_dyn,
            &MessagePollVoteEvent {
                guild_id: guild_id.to_string(),
                channel_id: "ch-seed".to_string(),
                message_id: "m-poll".to_string(),
                user_id: "u-seed".to_string(),
                answer_id: 1,
            },
        )
        .await;

    // 14-17: Reactions (4)
    env.svc
        .on_message_reaction_add(
            &client_dyn,
            &MessageReactionAddEvent {
                guild_id: guild_id.to_string(),
                channel_id: "ch-seed".to_string(),
                message_id: "m-r".to_string(),
                user_id: "u-seed".to_string(),
                emoji: LogEmoji {
                    name: "👍".to_string(),
                    ..Default::default()
                },
                member_user: None,
            },
        )
        .await;
    env.svc
        .on_message_reaction_remove(
            &client_dyn,
            &MessageReactionRemoveEvent {
                guild_id: guild_id.to_string(),
                channel_id: "ch-seed".to_string(),
                message_id: "m-r".to_string(),
                user_id: "u-seed".to_string(),
                emoji: LogEmoji {
                    name: "👍".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
    env.svc
        .on_message_reaction_remove_all(
            &client_dyn,
            &MessageReactionRemoveAllEvent {
                guild_id: guild_id.to_string(),
                channel_id: "ch-seed".to_string(),
                message_id: "m-r".to_string(),
            },
        )
        .await;
    env.svc
        .on_message_reaction_remove_emoji(
            &client_dyn,
            &ReactionRemoveEmojiEvent {
                guild_id: guild_id.to_string(),
                channel_id: "ch-seed".to_string(),
                message_id: "m-r".to_string(),
                emoji: LogEmoji {
                    name: "🔥".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;

    // 18-22: Threads (5)
    env.svc
        .on_thread_create(
            &client_dyn,
            &ChannelEvent {
                id: "th-1".to_string(),
                guild_id: guild_id.to_string(),
                parent_id: "ch-seed".to_string(),
                name: "thread-1".to_string(),
                channel_type: 11,
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_thread_update(
            &client_dyn,
            &ThreadUpdateEvent {
                channel: ChannelEvent {
                    id: "th-1".to_string(),
                    guild_id: guild_id.to_string(),
                    parent_id: "ch-seed".to_string(),
                    name: "thread-1-upd".to_string(),
                    channel_type: 11,
                    ..Default::default()
                },
                before_update: None,
            },
        )
        .await;
    env.svc
        .on_thread_members_update(
            &client_dyn,
            &ThreadMembersUpdateEvent {
                id: "th-1".to_string(),
                guild_id: guild_id.to_string(),
                member_count: 1,
                added_members: vec!["u-seed".to_string()],
                removed_members: Vec::new(),
            },
        )
        .await;
    env.svc
        .on_thread_member_update(
            &client_dyn,
            &ThreadMemberUpdateEvent {
                id: "th-1".to_string(),
                guild_id: guild_id.to_string(),
                user_id: "u-seed".to_string(),
                flags: 1,
            },
        )
        .await;
    env.svc
        .on_thread_delete(
            &client_dyn,
            &ChannelEvent {
                id: "th-1".to_string(),
                guild_id: guild_id.to_string(),
                parent_id: "ch-seed".to_string(),
                ..Default::default()
            },
        )
        .await;

    // 23-32: Member & Profile (10)
    env.svc
        .on_guild_member_add(
            &client_dyn,
            &GuildMemberAddEvent {
                member: LogMember {
                    guild_id: guild_id.to_string(),
                    user: user("u-new", "bob"),
                    ..Default::default()
                },
            },
            None,
        )
        .await;
    let boost_time = Utc::now();
    let timeout_until = Utc::now() + chrono::Duration::hours(1);
    let new_tag = ServerTag {
        identity_guild_id: "sg1".to_string(),
        identity_enabled: true,
        tag: "TAG".to_string(),
        badge: String::new(),
    };
    env.svc
        .on_guild_member_update(
            &client_dyn,
            &GuildMemberUpdateEvent {
                member: LogMember {
                    guild_id: guild_id.to_string(),
                    nick: "AliceNick".to_string(),
                    avatar: "gav-new".to_string(),
                    roles: vec!["r-seed".to_string()],
                    pending: false,
                    premium_since: Some(boost_time),
                    communication_disabled_until: Some(timeout_until),
                    user: LogUser {
                        id: "u-seed".to_string(),
                        username: "alice2".to_string(),
                        global_name: "Alice Two".to_string(),
                        avatar: "av1".to_string(),
                        discriminator: "0".to_string(),
                    },
                },
                before_update: None,
            },
            Some(&new_tag),
        )
        .await;
    env.svc
        .on_guild_member_remove(
            &client_dyn,
            &GuildMemberRemoveEvent {
                guild_id: guild_id.to_string(),
                user: user("u-new", "bob"),
                roles: Vec::new(),
            },
        )
        .await;

    // 33-37: Presence & Activity (5)
    env.svc
        .on_presence_update(
            &client_dyn,
            &PresenceUpdateEvent {
                guild_id: guild_id.to_string(),
                presence: LogPresence {
                    user: user("u-seed", "alice2"),
                    status: "online".to_string(),
                    client_status: LogClientStatus {
                        desktop: "online".to_string(),
                        ..Default::default()
                    },
                    activities: vec![
                        LogActivity {
                            kind: LogActivityType::Game,
                            name: "Chess".to_string(),
                            ..Default::default()
                        },
                        LogActivity {
                            kind: LogActivityType::Listening,
                            name: "Spotify".to_string(),
                            details: "Track".to_string(),
                            state: "Artist".to_string(),
                            ..Default::default()
                        },
                        LogActivity {
                            kind: LogActivityType::Custom,
                            state: "Busy".to_string(),
                            emoji: LogEmoji {
                                name: "💻".to_string(),
                                ..Default::default()
                            },
                            ..Default::default()
                        },
                    ],
                },
            },
        )
        .await;

    // 38: Typing (1)
    env.svc
        .on_typing_start(
            &client_dyn,
            &TypingStartEvent {
                guild_id: guild_id.to_string(),
                channel_id: "ch-seed".to_string(),
                user_id: "u-seed".to_string(),
                timestamp: 0,
            },
        )
        .await;

    // 39-49: Voice & Stage (11)
    env.svc
        .on_voice_state_update(
            &client_dyn,
            &VoiceStateUpdateEvent {
                guild_id: guild_id.to_string(),
                user_id: "u-seed".to_string(),
                channel_id: "vc-1".to_string(),
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_voice_state_update(
            &client_dyn,
            &VoiceStateUpdateEvent {
                guild_id: guild_id.to_string(),
                user_id: "u-seed".to_string(),
                channel_id: "vc-2".to_string(),
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_voice_state_update(
            &client_dyn,
            &VoiceStateUpdateEvent {
                guild_id: guild_id.to_string(),
                user_id: "u-seed".to_string(),
                channel_id: "vc-2".to_string(),
                self_mute: true,
                self_deaf: true,
                self_stream: true,
                self_video: true,
                suppress: true,
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_voice_state_update(
            &client_dyn,
            &VoiceStateUpdateEvent {
                guild_id: guild_id.to_string(),
                user_id: "u-seed".to_string(),
                channel_id: String::new(),
                self_mute: true,
                self_deaf: true,
                self_stream: true,
                self_video: true,
                suppress: true,
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_stage_instance_create(
            &client_dyn,
            &StageInstanceEvent {
                id: "st-1".to_string(),
                guild_id: guild_id.to_string(),
                channel_id: "vc-1".to_string(),
                topic: "Topic 1".to_string(),
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_stage_instance_update(
            &client_dyn,
            &StageInstanceEvent {
                id: "st-1".to_string(),
                guild_id: guild_id.to_string(),
                channel_id: "vc-1".to_string(),
                topic: "Topic 2".to_string(),
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_stage_instance_delete(
            &client_dyn,
            &StageInstanceEvent {
                id: "st-1".to_string(),
                guild_id: guild_id.to_string(),
                channel_id: "vc-1".to_string(),
                topic: "Topic 2".to_string(),
                ..Default::default()
            },
        )
        .await;

    // 50-60: Server & Expressions (11)
    env.svc
        .on_guild_update(
            &client_dyn,
            &GuildUpdateEvent {
                guild: LogGuild {
                    id: guild_id.to_string(),
                    name: "Beta".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
    env.svc
        .on_channel_create(
            &client_dyn,
            &ChannelEvent {
                id: "ch-2".to_string(),
                guild_id: guild_id.to_string(),
                name: "news".to_string(),
                channel_type: 0,
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_channel_update(
            &client_dyn,
            &ChannelUpdateEvent {
                channel: ChannelEvent {
                    id: "ch-2".to_string(),
                    guild_id: guild_id.to_string(),
                    name: "news-upd".to_string(),
                    channel_type: 0,
                    ..Default::default()
                },
                before_update: None,
            },
        )
        .await;
    env.svc
        .on_channel_delete(
            &client_dyn,
            &ChannelEvent {
                id: "ch-2".to_string(),
                guild_id: guild_id.to_string(),
                name: "news-upd".to_string(),
                channel_type: 0,
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_guild_role_create(
            &client_dyn,
            &GuildRoleEvent {
                guild_id: guild_id.to_string(),
                role: LogRole {
                    id: "r-new".to_string(),
                    name: "Mod".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
    env.svc
        .on_guild_role_update(
            &client_dyn,
            &GuildRoleEvent {
                guild_id: guild_id.to_string(),
                role: LogRole {
                    id: "r-new".to_string(),
                    name: "Moderator".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
    env.svc
        .on_guild_role_delete(
            &client_dyn,
            &GuildRoleDeleteEvent {
                guild_id: guild_id.to_string(),
                role_id: "r-new".to_string(),
            },
        )
        .await;
    env.svc
        .on_invite_create(
            &client_dyn,
            &InviteCreateEvent {
                guild_id: guild_id.to_string(),
                channel_id: "ch-seed".to_string(),
                code: "inv-1".to_string(),
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_invite_delete(
            &client_dyn,
            &InviteDeleteEvent {
                guild_id: guild_id.to_string(),
                channel_id: "ch-seed".to_string(),
                code: "inv-1".to_string(),
            },
        )
        .await;
    env.svc
        .on_guild_emojis_update(
            &client_dyn,
            &GuildEmojisUpdateEvent {
                guild_id: guild_id.to_string(),
                emojis: vec![LogEmoji {
                    id: "e-seed".to_string(),
                    name: "wave2".to_string(),
                    animated: false,
                }],
            },
        )
        .await;
    env.svc
        .on_guild_stickers_update(
            &client_dyn,
            &GuildStickersUpdateEvent {
                guild_id: guild_id.to_string(),
                stickers: vec![LogSticker {
                    id: "stk-seed".to_string(),
                    name: "wave2".to_string(),
                    ..Default::default()
                }],
            },
        )
        .await;

    // 61-65: Scheduled Events (5)
    env.svc
        .on_guild_scheduled_event_create(
            &client_dyn,
            &GuildScheduledEvent {
                id: "se-1".to_string(),
                guild_id: guild_id.to_string(),
                name: "Party".to_string(),
                scheduled_start_time: Some(edited_at),
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_guild_scheduled_event_update(
            &client_dyn,
            &GuildScheduledEvent {
                id: "se-1".to_string(),
                guild_id: guild_id.to_string(),
                name: "Party v2".to_string(),
                scheduled_start_time: Some(edited_at),
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_guild_scheduled_event_user_add(
            &client_dyn,
            &GuildScheduledEventUserEvent {
                guild_id: guild_id.to_string(),
                guild_scheduled_event_id: "se-1".to_string(),
                user_id: "u-seed".to_string(),
            },
        )
        .await;
    env.svc
        .on_guild_scheduled_event_user_remove(
            &client_dyn,
            &GuildScheduledEventUserEvent {
                guild_id: guild_id.to_string(),
                guild_scheduled_event_id: "se-1".to_string(),
                user_id: "u-seed".to_string(),
            },
        )
        .await;
    env.svc
        .on_guild_scheduled_event_delete(
            &client_dyn,
            &GuildScheduledEvent {
                id: "se-1".to_string(),
                guild_id: guild_id.to_string(),
                name: "Party v2".to_string(),
                ..Default::default()
            },
        )
        .await;

    // 66-69: AutoMod (4)
    env.svc
        .on_automod_rule_create(
            &client_dyn,
            &AutoModRuleEvent {
                id: "am-1".to_string(),
                guild_id: guild_id.to_string(),
                name: "Rule1".to_string(),
                enabled: true,
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_automod_rule_update(
            &client_dyn,
            &AutoModRuleEvent {
                id: "am-1".to_string(),
                guild_id: guild_id.to_string(),
                name: "Rule2".to_string(),
                enabled: true,
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_automod_action_execution(
            &client_dyn,
            &AutoModActionExecutionEvent {
                guild_id: guild_id.to_string(),
                rule_id: "am-1".to_string(),
                user_id: "u-seed".to_string(),
                channel_id: "ch-seed".to_string(),
                ..Default::default()
            },
        )
        .await;
    env.svc
        .on_automod_rule_delete(
            &client_dyn,
            &AutoModRuleEvent {
                id: "am-1".to_string(),
                guild_id: guild_id.to_string(),
                name: "Rule2".to_string(),
                ..Default::default()
            },
        )
        .await;

    // 70-77: Webhooks & Integrations (8)
    env.svc
        .on_webhooks_update(
            &client_dyn,
            &WebhooksUpdateEvent {
                guild_id: guild_id.to_string(),
                channel_id: "ch-seed".to_string(),
            },
        )
        .await;
    env.svc
        .on_guild_integrations_update(
            &client_dyn,
            &GuildIntegrationsUpdateEvent {
                guild_id: guild_id.to_string(),
            },
        )
        .await;
    env.svc
        .on_integration_create(
            &client_dyn,
            &IntegrationEvent {
                guild_id: guild_id.to_string(),
                id: "i-1".to_string(),
                name: "Int".to_string(),
                kind: "twitch".to_string(),
                enabled: false,
            },
        )
        .await;
    env.svc
        .on_integration_update(
            &client_dyn,
            &IntegrationEvent {
                guild_id: guild_id.to_string(),
                id: "i-1".to_string(),
                name: "Int".to_string(),
                kind: "twitch".to_string(),
                enabled: true,
            },
        )
        .await;
    env.svc
        .on_integration_delete(
            &client_dyn,
            &IntegrationDeleteEvent {
                guild_id: guild_id.to_string(),
                id: "i-1".to_string(),
                application_id: String::new(),
            },
        )
        .await;
    env.svc
        .on_guild_audit_log_entry_create(
            &client_dyn,
            &GuildAuditLogEntryEvent {
                guild_id: guild_id.to_string(),
                id: "al-1".to_string(),
                user_id: "mod-1".to_string(),
                target_id: String::new(),
                action_type: Some(20),
                reason: String::new(),
            },
        )
        .await;
    env.svc
        .on_application_command_permissions_update(
            &client_dyn,
            &kekse_bot::logging::CommandPermissionsUpdateEvent {
                guild_id: guild_id.to_string(),
                id: "cmd-1".to_string(),
                application_id: "app-1".to_string(),
                permission_count: 0,
            },
        )
        .await;
    env.svc
        .on_interaction_create(
            &client_dyn,
            &Interaction {
                id: "int-1".to_string(),
                guild_id: guild_id.to_string(),
                channel_id: "ch-seed".to_string(),
                kind: InteractionType::ApplicationCommand,
                data: InteractionData::ApplicationCommand(ApplicationCommandData {
                    name: "ping".to_string(),
                    ..Default::default()
                }),
                member: Some(Member {
                    user: Some(User {
                        id: "u-seed".to_string(),
                        username: "alice2".to_string(),
                        discriminator: "0".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
}

#[tokio::test]
async fn all_77_events_77_channels_per_event_routing_and_mode_switch() {
    let all_events = LogEventType::all();
    assert_eq!(all_events.len(), 77);
    let all_cats = LogCategory::all();
    assert_eq!(all_cats.len(), 12);

    let mut env = setup_env(false);
    env.logs
        .set_routing_mode("g1", RoutingMode::PerEvent)
        .await
        .unwrap();
    env.logs
        .set_single_channel("g1", "single-ch")
        .await
        .unwrap();

    for (i, &cat) in all_cats.iter().enumerate() {
        env.logs
            .set_category_enabled("g1", cat, true)
            .await
            .unwrap();
        env.logs
            .set_category_channel("g1", cat, &format!("cat-{i:02}"))
            .await
            .unwrap();
    }
    for (i, &ev) in all_events.iter().enumerate() {
        env.logs.set_event_enabled("g1", ev, true).await.unwrap();
        env.logs
            .set_event_channel("g1", ev, &format!("ch-{i:02}"))
            .await
            .unwrap();
    }

    emit_all_77_events(&env, "g1").await;
    let embeds = sent_embeds(&env.client);
    assert_eq!(embeds.len(), 77);
    let mut unique_channels: HashMap<String, usize> = HashMap::new();
    for (ch, _) in &embeds {
        *unique_channels.entry(ch.clone()).or_default() += 1;
    }
    assert_eq!(unique_channels.len(), 77);

    // 2. Switch same guild to per_category mode.
    env.logs
        .set_routing_mode("g1", RoutingMode::PerCategory)
        .await
        .unwrap();
    reset_client(&env.client);
    env.svc = Arc::new(LoggingService::new(
        env.logs.clone(),
        env.guilds.clone(),
        None,
    ));
    emit_all_77_events(&env, "g1").await;
    let embeds2 = sent_embeds(&env.client);
    assert_eq!(embeds2.len(), 77);
    let mut unique_cats: HashMap<String, usize> = HashMap::new();
    for (ch, _) in &embeds2 {
        assert!(ch.starts_with("cat-"));
        *unique_cats.entry(ch.clone()).or_default() += 1;
    }
    assert_eq!(unique_cats.len(), 12);

    // 3. Switch same guild to single mode.
    env.logs
        .set_routing_mode("g1", RoutingMode::Single)
        .await
        .unwrap();
    reset_client(&env.client);
    env.svc = Arc::new(LoggingService::new(
        env.logs.clone(),
        env.guilds.clone(),
        None,
    ));
    emit_all_77_events(&env, "g1").await;
    let embeds3 = sent_embeds(&env.client);
    assert_eq!(embeds3.len(), 77);
    for (ch, _) in &embeds3 {
        assert_eq!(ch, "single-ch");
    }
}

#[tokio::test]
async fn plain_text_sanitizes_mass_mentions_and_cache_clear_guild() {
    let rendered = render_plain_text(&LogEntry {
        guild_id: String::new(),
        event_type: LogEventType::MessageEdit,
        title: "Message Edited".to_string(),
        description: String::new(),
        fields: vec![LogField {
            name: "After".to_string(),
            value: "hello @everyone and @here".to_string(),
            inline: false,
        }],
        thumbnail_url: String::new(),
        timestamp: None,
    });
    assert!(!rendered.contains("@everyone"));
    assert!(!rendered.contains("@here"));

    let cache = StateCache::new();
    cache.set_guild(
        "g-clear",
        kekse_bot::logging::GuildSnapshot {
            name: "Temp".to_string(),
            ..Default::default()
        },
    );
    cache.set_presence(
        "g-clear",
        "u-1",
        kekse_bot::logging::PresenceSnapshot {
            status: "online".to_string(),
            ..Default::default()
        },
    );
    cache.clear_guild("g-clear");
    assert!(cache.get_guild("g-clear").is_none());
    assert!(cache.get_presence("g-clear", "u-1").is_none());
}

#[test]
fn mod_action_dedup_ttl_respects_injectable_clock() {
    let now_secs = Arc::new(AtomicI64::new(1_700_000_000));
    let clock_ref = now_secs.clone();
    let clock = Arc::new(move || -> DateTime<Utc> {
        Utc.timestamp_opt(clock_ref.load(Ordering::SeqCst), 0)
            .single()
            .unwrap()
    });
    let cache = StateCache::with_clock(clock);

    cache.mark_mod_action("g1", "u1", "Ban");
    now_secs.fetch_add(14, Ordering::SeqCst);
    assert!(cache.consume_mod_action("g1", "u1", "ban"));
    // Consumed once -> false on second call.
    assert!(!cache.consume_mod_action("g1", "u1", "ban"));

    cache.mark_mod_action("g1", "u1", "ban");
    now_secs.fetch_add(15, Ordering::SeqCst);
    // At exactly +15s, TTL expired -> false.
    assert!(!cache.consume_mod_action("g1", "u1", "ban"));
}

#[tokio::test]
async fn channel_backoff_triggers_after_three_failures_and_recovers() {
    let now_secs = Arc::new(AtomicI64::new(1_700_000_000));
    let clock_ref = now_secs.clone();
    let clock = Arc::new(move || -> DateTime<Utc> {
        Utc.timestamp_opt(clock_ref.load(Ordering::SeqCst), 0)
            .single()
            .unwrap()
    });

    let db = open_memory_db();
    let logs = Arc::new(LogRepo::new(db.clone()));
    let guilds = Arc::new(GuildRepo::new(db));
    let svc = Arc::new(LoggingService::with_clock(
        logs.clone(),
        guilds,
        None,
        clock,
    ));
    logs.set_single_channel("g1", "bad-ch").await.unwrap();

    let client = Arc::new(FakeClient::new("bot-1"));
    {
        let mut st = client.state.lock().unwrap();
        let q = st.send_errors.entry("bad-ch".to_string()).or_default();
        q.push_back(Err(DiscordError::Api("fail 1".to_string())));
        q.push_back(Err(DiscordError::Api("fail 2".to_string())));
        q.push_back(Err(DiscordError::Api("fail 3".to_string())));
    }

    // First 3 failures hit DiscordClient and trigger 30s backoff.
    for _ in 0..3 {
        svc.log_moderation(
            client.clone(),
            ModAuditEntry {
                guild_id: "g1".to_string(),
                event_type: LogEventType::ModWarn.as_str().to_string(),
                action: "Warn".to_string(),
                target_id: "u1".to_string(),
                moderator_id: "m1".to_string(),
                reason: "test".to_string(),
                details: String::new(),
            },
        )
        .await;
    }
    assert!(sent_embeds(&client).is_empty());

    // 4th attempt within 30s is skipped due to backoff (does not consume Ok from FakeClient).
    now_secs.fetch_add(10, Ordering::SeqCst);
    svc.log_moderation(
        client.clone(),
        ModAuditEntry {
            guild_id: "g1".to_string(),
            event_type: LogEventType::ModWarn.as_str().to_string(),
            action: "Warn".to_string(),
            target_id: "u1".to_string(),
            moderator_id: "m1".to_string(),
            reason: "during backoff".to_string(),
            details: String::new(),
        },
    )
    .await;
    assert!(sent_embeds(&client).is_empty());

    // After 30s passes, delivery resumes and resets backoff.
    now_secs.fetch_add(20, Ordering::SeqCst);
    svc.log_moderation(
        client.clone(),
        ModAuditEntry {
            guild_id: "g1".to_string(),
            event_type: LogEventType::ModWarn.as_str().to_string(),
            action: "Warn".to_string(),
            target_id: "u1".to_string(),
            moderator_id: "m1".to_string(),
            reason: "after backoff".to_string(),
            details: String::new(),
        },
    )
    .await;
    assert_eq!(sent_embeds(&client).len(), 1);
}

#[test]
fn formatter_utf8_byte_boundary_truncation_is_safe() {
    let emoji_text = "🚀".repeat(40); // 160 bytes
    let msg = kekse_bot::logging::CachedMessage {
        id: "1".to_string(),
        guild_id: "g1".to_string(),
        channel_id: "ch1".to_string(),
        author_id: "u1".to_string(),
        author_tag: "alice".to_string(),
        content: emoji_text,
        attachment_urls: Vec::new(),
    };
    let preview = format_bulk_delete_snippets(&[msg], 1);
    assert!(preview.is_char_boundary(preview.len()));
    assert!(preview.len() <= 1024);

    let entry = LogEntry {
        guild_id: "g1".to_string(),
        event_type: LogEventType::MessageEdit,
        title: "🎉".repeat(80), // 320 bytes > 256
        description: "🔥".repeat(1200),
        fields: vec![LogField {
            name: "Field".to_string(),
            value: "😀".repeat(400),
            inline: false,
        }],
        thumbnail_url: String::new(),
        timestamp: None,
    };
    let emb = render_embed(&entry, &GuildSettings::default());
    assert!(emb.title.len() <= 256);
    assert!(emb.description.len() <= 4096);
    assert!(emb.fields[0].value.len() <= 1024);
    assert!(embed_total_chars(&emb) <= 6000);
}
