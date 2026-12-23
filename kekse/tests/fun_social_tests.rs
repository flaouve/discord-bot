mod common;

use std::collections::HashMap;
use std::sync::Arc;

use common::FakeClient;
use kekse_bot::bot::client::DiscordClient;
use kekse_bot::bot::router::Router;
use kekse_bot::bot::types::{
    ApplicationCommandData, CommandOption, CommandOptionValue, Component, Embed, Interaction,
    InteractionContextType, InteractionData, InteractionResponseType, InteractionType, Member,
    MessageComponentData, ModalInputValue, ModalSubmitData, Permissions, ResolvedUser, User,
    EPHEMERAL_FLAG,
};
use kekse_bot::fun::confess::{
    register_confess, ConfessService, CONFESS_MODAL_PREFIX, CONFESS_MOD_PREFIX, CONFESS_PUB_PREFIX,
    CONFESS_REPLY_MODAL_PREFIX,
};
use kekse_bot::fun::social::{compute_daily_vibe, register_social, SocialService, MARRY_UI_PREFIX};
use kekse_bot::store::{ConfessionSettings, FunRepo, GameOutcome};

fn setup_social() -> (Router, Arc<FunRepo>, Arc<FakeClient>) {
    let db = common::open_memory_db();
    let repo = Arc::new(FunRepo::new(db));
    let router = Router::new();
    let svc = Arc::new(SocialService::new(repo.clone(), 0x5865F2));
    register_social(&router, svc);
    let client = Arc::new(FakeClient::new("bot-999"));
    (router, repo, client)
}

fn setup_confess() -> (Router, Arc<FunRepo>, Arc<FakeClient>) {
    let db = common::open_memory_db();
    let repo = Arc::new(FunRepo::new(db));
    let router = Router::new();
    let svc = Arc::new(ConfessService::new(repo.clone(), 0x7B61FF));
    register_confess(&router, svc);
    let client = Arc::new(FakeClient::new("bot-999"));
    (router, repo, client)
}

fn dm_command(
    user_id: &str,
    username: &str,
    name: &str,
    options: Vec<CommandOption>,
    resolved_users: HashMap<String, ResolvedUser>,
) -> Interaction {
    Interaction {
        id: "int-1".to_string(),
        token: "tok-1".to_string(),
        kind: InteractionType::ApplicationCommand,
        guild_id: String::new(),
        channel_id: "dm-1".to_string(),
        member: None,
        user: Some(User {
            id: user_id.to_string(),
            username: username.to_string(),
            global_name: username.to_string(),
            avatar_url: format!("https://cdn.example/{user_id}.png"),
            bot: false,
            ..Default::default()
        }),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: name.to_string(),
            options,
            resolved_users,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn guild_command(
    guild_id: &str,
    channel_id: &str,
    user_id: &str,
    perms: u64,
    name: &str,
    options: Vec<CommandOption>,
    resolved_users: HashMap<String, ResolvedUser>,
) -> Interaction {
    Interaction {
        id: "int-g".to_string(),
        token: "tok-g".to_string(),
        kind: InteractionType::ApplicationCommand,
        guild_id: guild_id.to_string(),
        channel_id: channel_id.to_string(),
        member: Some(Member {
            guild_id: guild_id.to_string(),
            permissions: perms,
            user: Some(User {
                id: user_id.to_string(),
                username: format!("user_{user_id}"),
                global_name: format!("User {user_id}"),
                avatar_url: format!("https://cdn.example/{user_id}.png"),
                bot: false,
                ..Default::default()
            }),
            ..Default::default()
        }),
        user: None,
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: name.to_string(),
            options,
            resolved_users,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn dm_button(user_id: &str, custom_id: &str) -> Interaction {
    Interaction {
        id: "int-btn".to_string(),
        token: "tok-btn".to_string(),
        kind: InteractionType::MessageComponent,
        guild_id: String::new(),
        channel_id: "dm-1".to_string(),
        member: None,
        user: Some(User {
            id: user_id.to_string(),
            username: format!("user_{user_id}"),
            ..Default::default()
        }),
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: custom_id.to_string(),
            component_type: 2,
            values: vec![],
        }),
        ..Default::default()
    }
}

fn guild_button(
    guild_id: &str,
    channel_id: &str,
    user_id: &str,
    perms: u64,
    custom_id: &str,
) -> Interaction {
    Interaction {
        id: "int-gbtn".to_string(),
        token: "tok-gbtn".to_string(),
        kind: InteractionType::MessageComponent,
        guild_id: guild_id.to_string(),
        channel_id: channel_id.to_string(),
        member: Some(Member {
            guild_id: guild_id.to_string(),
            permissions: perms,
            user: Some(User {
                id: user_id.to_string(),
                username: format!("user_{user_id}"),
                ..Default::default()
            }),
            ..Default::default()
        }),
        user: None,
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: custom_id.to_string(),
            component_type: 2,
            values: vec![],
        }),
        ..Default::default()
    }
}

fn guild_modal(
    guild_id: &str,
    channel_id: &str,
    user_id: &str,
    custom_id: &str,
    field_id: &str,
    value: &str,
) -> Interaction {
    Interaction {
        id: "int-mod".to_string(),
        token: "tok-mod".to_string(),
        kind: InteractionType::ModalSubmit,
        guild_id: guild_id.to_string(),
        channel_id: channel_id.to_string(),
        member: Some(Member {
            guild_id: guild_id.to_string(),
            permissions: 0,
            user: Some(User {
                id: user_id.to_string(),
                username: format!("user_{user_id}"),
                ..Default::default()
            }),
            ..Default::default()
        }),
        user: None,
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

fn dm_modal(user_id: &str, custom_id: &str, field_id: &str, value: &str) -> Interaction {
    Interaction {
        id: "int-dmod".to_string(),
        token: "tok-dmod".to_string(),
        kind: InteractionType::ModalSubmit,
        guild_id: String::new(),
        channel_id: "dm-1".to_string(),
        member: None,
        user: Some(User {
            id: user_id.to_string(),
            username: format!("user_{user_id}"),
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

fn embed_all_text(embed: &Embed) -> String {
    let mut parts = vec![embed.title.clone(), embed.description.clone()];
    if let Some(a) = &embed.author {
        parts.push(a.name.clone());
        parts.push(a.icon_url.clone());
    }
    if let Some(f) = &embed.footer {
        parts.push(f.text.clone());
        parts.push(f.icon_url.clone());
    }
    for field in &embed.fields {
        parts.push(field.name.clone());
        parts.push(field.value.clone());
    }
    parts.join("\n")
}

fn collect_button_ids(rows: &[kekse_bot::bot::types::ActionRow]) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    for row in rows {
        for c in &row.components {
            if let Component::Button {
                custom_id,
                disabled,
                ..
            } = c
            {
                out.push((custom_id.clone(), *disabled));
            }
        }
    }
    out
}

#[tokio::test]
async fn marriage_full_lifecycle_in_group_dm() {
    let (router, repo, client) = setup_social();
    let dc: Arc<dyn DiscordClient> = client.clone();

    // Command supports all contexts and installations.
    let marriage_def = router
        .commands()
        .into_iter()
        .find(|c| c.name == "marriage")
        .expect("marriage command registered");
    assert!(marriage_def
        .contexts
        .as_ref()
        .unwrap()
        .contains(&InteractionContextType::PrivateChannel));
    assert!(marriage_def
        .contexts
        .as_ref()
        .unwrap()
        .contains(&InteractionContextType::BotDm));

    // Reject self proposal
    let self_prop = dm_command(
        "u1",
        "alice",
        "marriage",
        vec![CommandOption {
            name: "propose".to_string(),
            value: CommandOptionValue::SubCommand(vec![CommandOption {
                name: "user".to_string(),
                value: CommandOptionValue::User("u1".to_string()),
            }]),
        }],
        HashMap::new(),
    );
    router.handle_interaction(dc.clone(), self_prop).await;
    let r = client.responses().pop().unwrap();
    assert_eq!(r.resp.data.unwrap().flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);

    // Reject bot proposal
    let mut resolved = HashMap::new();
    resolved.insert(
        "b1".to_string(),
        ResolvedUser {
            id: "b1".to_string(),
            username: "bot".to_string(),
            bot: true,
            ..Default::default()
        },
    );
    let bot_prop = dm_command(
        "u1",
        "alice",
        "marriage",
        vec![CommandOption {
            name: "propose".to_string(),
            value: CommandOptionValue::SubCommand(vec![CommandOption {
                name: "user".to_string(),
                value: CommandOptionValue::User("b1".to_string()),
            }]),
        }],
        resolved,
    );
    router.handle_interaction(dc.clone(), bot_prop).await;
    let r = client.responses().pop().unwrap();
    assert_eq!(r.resp.data.unwrap().flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);

    // Reject bot_user_id even if not in resolved_users
    let self_bot_prop = dm_command(
        "u1",
        "alice",
        "marriage",
        vec![CommandOption {
            name: "propose".to_string(),
            value: CommandOptionValue::SubCommand(vec![CommandOption {
                name: "user".to_string(),
                value: CommandOptionValue::User("bot-999".to_string()),
            }]),
        }],
        HashMap::new(),
    );
    router.handle_interaction(dc.clone(), self_bot_prop).await;
    let r = client.responses().pop().unwrap();
    assert_eq!(r.resp.data.unwrap().flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);

    // Valid proposal in Group DM with explicit ring
    let propose = dm_command(
        "u1",
        "alice",
        "marriage",
        vec![CommandOption {
            name: "propose".to_string(),
            value: CommandOptionValue::SubCommand(vec![
                CommandOption {
                    name: "user".to_string(),
                    value: CommandOptionValue::User("u2".to_string()),
                },
                CommandOption {
                    name: "ring".to_string(),
                    value: CommandOptionValue::String("Cookie Ring".to_string()),
                },
            ]),
        }],
        HashMap::new(),
    );
    router.handle_interaction(dc.clone(), propose).await;
    let prop_resp = client.responses().pop().unwrap();
    let prop_data = prop_resp.resp.data.unwrap();
    assert_eq!(prop_data.flags & EPHEMERAL_FLAG, 0);
    assert_eq!(prop_data.embeds[0].color, Some(0xF5B731));
    assert!(embed_all_text(&prop_data.embeds[0]).contains("Cookie Ring"));
    let btns = collect_button_ids(&prop_data.components);
    assert_eq!(btns.len(), 2);
    let acc_id = btns[0].0.clone();
    let dec_id = btns[1].0.clone();
    assert!(acc_id.starts_with(&format!("{MARRY_UI_PREFIX}acc:")));
    assert!(dec_id.starts_with(&format!("{MARRY_UI_PREFIX}dec:")));

    // Non-target (proposer and stranger) cannot accept
    router
        .handle_interaction(dc.clone(), dm_button("u1", &acc_id))
        .await;
    let err_r = client.responses().pop().unwrap();
    assert_eq!(
        err_r.resp.data.unwrap().flags & EPHEMERAL_FLAG,
        EPHEMERAL_FLAG
    );
    assert!(repo.get_marriage("u1").await.unwrap().is_none());

    router
        .handle_interaction(dc.clone(), dm_button("u3", &acc_id))
        .await;
    let err_r = client.responses().pop().unwrap();
    assert_eq!(
        err_r.resp.data.unwrap().flags & EPHEMERAL_FLAG,
        EPHEMERAL_FLAG
    );
    assert!(repo.get_marriage("u1").await.unwrap().is_none());

    // Target accepts
    router
        .handle_interaction(dc.clone(), dm_button("u2", &acc_id))
        .await;
    let acc_r = client.responses().pop().unwrap();
    assert_eq!(acc_r.resp.kind, InteractionResponseType::UpdateMessage);
    let acc_data = acc_r.resp.data.unwrap();
    assert_eq!(acc_data.embeds[0].color, Some(0xF5B731));
    assert!(collect_button_ids(&acc_data.components)
        .iter()
        .all(|(_, d)| *d));
    assert!(repo.get_marriage("u1").await.unwrap().is_some());

    // Already married rejected on new proposal
    let already = dm_command(
        "u1",
        "alice",
        "marriage",
        vec![CommandOption {
            name: "propose".to_string(),
            value: CommandOptionValue::SubCommand(vec![CommandOption {
                name: "user".to_string(),
                value: CommandOptionValue::User("u3".to_string()),
            }]),
        }],
        HashMap::new(),
    );
    router.handle_interaction(dc.clone(), already).await;
    let already_r = client.responses().pop().unwrap();
    assert_eq!(
        already_r.resp.data.unwrap().flags & EPHEMERAL_FLAG,
        EPHEMERAL_FLAG
    );

    // Status shows spouse, ring, and duration
    let status = dm_command(
        "u1",
        "alice",
        "marriage",
        vec![CommandOption {
            name: "status".to_string(),
            value: CommandOptionValue::SubCommand(vec![]),
        }],
        HashMap::new(),
    );
    router.handle_interaction(dc.clone(), status).await;
    let st_text = embed_all_text(&client.responses().pop().unwrap().resp.data.unwrap().embeds[0]);
    assert!(st_text.contains("<@u2>"));
    assert!(st_text.contains("Cookie Ring"));
    assert!(st_text.contains("day"));
    assert!(st_text.contains("hour"));

    // Decline flow
    let prop2 = dm_command(
        "u3",
        "carol",
        "marriage",
        vec![CommandOption {
            name: "propose".to_string(),
            value: CommandOptionValue::SubCommand(vec![CommandOption {
                name: "user".to_string(),
                value: CommandOptionValue::User("u4".to_string()),
            }]),
        }],
        HashMap::new(),
    );
    router.handle_interaction(dc.clone(), prop2).await;
    let prop2_data = client.responses().pop().unwrap().resp.data.unwrap();
    assert!(embed_all_text(&prop2_data.embeds[0]).contains("Gold Ring"));
    let dec2_id = collect_button_ids(&prop2_data.components)[1].0.clone();

    // Unrelated user cannot decline
    router
        .handle_interaction(dc.clone(), dm_button("u9", &dec2_id))
        .await;
    assert_eq!(
        client.responses().pop().unwrap().resp.data.unwrap().flags & EPHEMERAL_FLAG,
        EPHEMERAL_FLAG
    );
    // Target declines
    router
        .handle_interaction(dc.clone(), dm_button("u4", &dec2_id))
        .await;
    let dec2_r = client.responses().pop().unwrap();
    assert_eq!(dec2_r.resp.kind, InteractionResponseType::UpdateMessage);
    assert!(embed_all_text(&dec2_r.resp.data.unwrap().embeds[0])
        .to_lowercase()
        .contains("declined"));

    // Divorce confirmation flow
    let div = dm_command(
        "u1",
        "alice",
        "marriage",
        vec![CommandOption {
            name: "divorce".to_string(),
            value: CommandOptionValue::SubCommand(vec![]),
        }],
        HashMap::new(),
    );
    router.handle_interaction(dc.clone(), div).await;
    let div_data = client.responses().pop().unwrap().resp.data.unwrap();
    let div_btns = collect_button_ids(&div_data.components);
    let div_yes = div_btns[0].0.clone();
    let div_no = div_btns[1].0.clone();
    assert_eq!(div_yes, format!("{MARRY_UI_PREFIX}div_yes:u1"));
    assert_eq!(div_no, format!("{MARRY_UI_PREFIX}div_no:u1"));

    // Spouse/stranger cannot click u1's divorce confirm/cancel
    router
        .handle_interaction(dc.clone(), dm_button("u2", &div_yes))
        .await;
    assert_eq!(
        client.responses().pop().unwrap().resp.data.unwrap().flags & EPHEMERAL_FLAG,
        EPHEMERAL_FLAG
    );
    assert!(repo.get_marriage("u1").await.unwrap().is_some());

    router
        .handle_interaction(dc.clone(), dm_button("u2", &div_no))
        .await;
    assert_eq!(
        client.responses().pop().unwrap().resp.data.unwrap().flags & EPHEMERAL_FLAG,
        EPHEMERAL_FLAG
    );

    // Cancel keeps marriage intact
    router
        .handle_interaction(dc.clone(), dm_button("u1", &div_no))
        .await;
    assert_eq!(
        client.responses().pop().unwrap().resp.kind,
        InteractionResponseType::UpdateMessage
    );
    assert!(repo.get_marriage("u1").await.unwrap().is_some());

    // Confirm divorces
    router
        .handle_interaction(dc.clone(), dm_button("u1", &div_yes))
        .await;
    assert_eq!(
        client.responses().pop().unwrap().resp.kind,
        InteractionResponseType::UpdateMessage
    );
    assert!(repo.get_marriage("u1").await.unwrap().is_none());

    // Status now shows Currently single
    let single_status = dm_command(
        "u1",
        "alice",
        "marriage",
        vec![CommandOption {
            name: "status".to_string(),
            value: CommandOptionValue::SubCommand(vec![]),
        }],
        HashMap::new(),
    );
    router.handle_interaction(dc.clone(), single_status).await;
    assert!(
        embed_all_text(&client.responses().pop().unwrap().resp.data.unwrap().embeds[0])
            .contains("Currently single")
    );

    // Never uses channel_message_send
    assert!(client.state.lock().unwrap().messages.is_empty());
    assert!(client.state.lock().unwrap().complex_messages.is_empty());
}

#[tokio::test]
async fn profile_aggregates_stats_and_all_badges_in_group_dm() {
    let (router, repo, client) = setup_social();
    let dc: Arc<dyn DiscordClient> = client.clone();

    // Empty profile has no badges.
    router
        .handle_interaction(
            dc.clone(),
            dm_command("empty", "nobody", "profile", vec![], HashMap::new()),
        )
        .await;
    let empty_text =
        embed_all_text(&client.responses().pop().unwrap().resp.data.unwrap().embeds[0]);
    assert!(empty_text.contains("Currently single"));
    assert!(!empty_text.contains("Heartwarmer"));
    assert!(!empty_text.contains("Chaos Agent"));
    assert!(!empty_text.contains("Soulbound"));
    assert!(!empty_text.contains("Family Tree"));
    assert!(!empty_text.contains("High Roller"));
    assert!(!empty_text.contains("Game Master"));
    assert!(!empty_text.contains("Social Butterfly"));

    // Populate data to earn all 7 badges.
    for _ in 0..5 {
        repo.increment_interaction("u1", "u2", "hug").await.unwrap();
    }
    for _ in 0..5 {
        repo.increment_interaction("u1", "u3", "bonk")
            .await
            .unwrap();
    }
    for _ in 0..10 {
        repo.increment_interaction("u2", "u1", "pat").await.unwrap();
    }
    let prop = repo
        .create_proposal("u1", "u2", "Diamond Ring")
        .await
        .unwrap();
    repo.accept_proposal(prop.id, "u2").await.unwrap();
    repo.adopt("u1", "kid1").await.unwrap();
    repo.adopt("mom1", "u1").await.unwrap();
    for _ in 0..5 {
        repo.record_game_outcome("u1", "trivia", GameOutcome::Win)
            .await
            .unwrap();
    }
    repo.record_game_outcome("u1", "trivia", GameOutcome::Loss)
        .await
        .unwrap();
    repo.record_game_outcome("u1", "trivia", GameOutcome::Draw)
        .await
        .unwrap();
    repo.update_roulette_result("u1", 120, true).await.unwrap(); // 100 + 120 = 220 pts

    router
        .handle_interaction(
            dc.clone(),
            dm_command("u1", "alice", "profile", vec![], HashMap::new()),
        )
        .await;
    let text = embed_all_text(&client.responses().pop().unwrap().resp.data.unwrap().embeds[0]);

    assert!(text.contains("<@u2>"));
    assert!(text.contains("Diamond Ring"));
    assert!(text.contains("<@mom1>"));
    assert!(text.contains("<@kid1>"));
    assert!(text.contains("220"));
    for badge in [
        "Heartwarmer",
        "Chaos Agent",
        "Soulbound",
        "Family Tree",
        "High Roller",
        "Game Master",
        "Social Butterfly",
    ] {
        assert!(text.contains(badge), "expected badge {badge} in:\n{text}");
    }
    assert!(client.state.lock().unwrap().messages.is_empty());
}

#[tokio::test]
async fn vibe_is_deterministic_and_varies_in_group_dm() {
    let v1 = compute_daily_vibe("u1", "2026-12-22");
    let v1_again = compute_daily_vibe("u1", "2026-12-22");
    assert_eq!(v1, v1_again);
    assert!(v1.score <= 100);

    let v_other_day = compute_daily_vibe("u1", "2026-12-23");
    let v_other_user = compute_daily_vibe("u2", "2026-12-22");
    assert!(v1.score != v_other_day.score || v1.color_hex != v_other_day.color_hex);
    assert!(v1.score != v_other_user.score || v1.color_hex != v_other_user.color_hex);

    let (router, _repo, client) = setup_social();
    let dc: Arc<dyn DiscordClient> = client.clone();
    router
        .handle_interaction(
            dc,
            dm_command("u1", "alice", "vibe", vec![], HashMap::new()),
        )
        .await;
    let resp = client.responses().pop().unwrap();
    let embed = &resp.resp.data.unwrap().embeds[0];
    let today = chrono::Utc::now().format("%Y-%m-%d").to_string();
    let expected = compute_daily_vibe("u1", &today);
    assert_eq!(embed.color, Some(expected.color_hex));
    assert!(embed_all_text(embed).contains(&expected.bar));
    assert!(client.state.lock().unwrap().messages.is_empty());
}

#[tokio::test]
async fn confess_guild_only_and_permissions_enforced() {
    let (router, _repo, client) = setup_confess();
    let dc: Arc<dyn DiscordClient> = client.clone();

    // /confess rejected in DM
    router
        .handle_interaction(
            dc.clone(),
            dm_command("u1", "alice", "confess", vec![], HashMap::new()),
        )
        .await;
    assert_eq!(
        client.responses().pop().unwrap().resp.data.unwrap().flags & EPHEMERAL_FLAG,
        EPHEMERAL_FLAG
    );

    // /confess-config rejected in DM
    router
        .handle_interaction(
            dc.clone(),
            dm_command("u1", "alice", "confess-config", vec![], HashMap::new()),
        )
        .await;
    assert_eq!(
        client.responses().pop().unwrap().resp.data.unwrap().flags & EPHEMERAL_FLAG,
        EPHEMERAL_FLAG
    );

    // /confess-config rejected without MANAGE_GUILD
    router
        .handle_interaction(
            dc.clone(),
            guild_command(
                "g1",
                "ch-1",
                "u1",
                Permissions::MODERATE_MEMBERS,
                "confess-config",
                vec![CommandOption {
                    name: "channel".to_string(),
                    value: CommandOptionValue::Channel("ch-confess".to_string()),
                }],
                HashMap::new(),
            ),
        )
        .await;
    assert_eq!(
        client.responses().pop().unwrap().resp.data.unwrap().flags & EPHEMERAL_FLAG,
        EPHEMERAL_FLAG
    );

    // /confess-config succeeds with MANAGE_GUILD
    router
        .handle_interaction(
            dc.clone(),
            guild_command(
                "g1",
                "ch-1",
                "admin1",
                Permissions::MANAGE_GUILD,
                "confess-config",
                vec![
                    CommandOption {
                        name: "channel".to_string(),
                        value: CommandOptionValue::Channel("ch-confess".to_string()),
                    },
                    CommandOption {
                        name: "approval_channel".to_string(),
                        value: CommandOptionValue::Channel("ch-mod".to_string()),
                    },
                    CommandOption {
                        name: "require_approval".to_string(),
                        value: CommandOptionValue::Boolean(true),
                    },
                    CommandOption {
                        name: "allow_replies".to_string(),
                        value: CommandOptionValue::Boolean(true),
                    },
                ],
                HashMap::new(),
            ),
        )
        .await;
    assert_eq!(
        client.responses().pop().unwrap().resp.data.unwrap().flags & EPHEMERAL_FLAG,
        EPHEMERAL_FLAG
    );

    // Modal submit rejected in DM
    router
        .handle_interaction(
            dc.clone(),
            dm_modal(
                "u1",
                &format!("{CONFESS_MODAL_PREFIX}submit"),
                "content",
                "Secret in DM",
            ),
        )
        .await;
    assert_eq!(
        client.responses().pop().unwrap().resp.data.unwrap().flags & EPHEMERAL_FLAG,
        EPHEMERAL_FLAG
    );
    assert!(client.state.lock().unwrap().complex_messages.is_empty());

    // /confess in guild opens modal
    router
        .handle_interaction(
            dc.clone(),
            guild_command("g1", "ch-1", "u1", 0, "confess", vec![], HashMap::new()),
        )
        .await;
    let modal_r = client.responses().pop().unwrap();
    assert_eq!(modal_r.resp.kind, InteractionResponseType::Modal);
    assert_eq!(
        modal_r.resp.data.unwrap().custom_id,
        format!("{CONFESS_MODAL_PREFIX}submit")
    );
}

#[tokio::test]
async fn confess_direct_publish_is_anonymous_and_supports_thread_and_reply() {
    let (router, repo, client) = setup_confess();
    let dc: Arc<dyn DiscordClient> = client.clone();

    repo.upsert_confession_settings(ConfessionSettings {
        guild_id: "g1".to_string(),
        channel_id: "ch-confess".to_string(),
        approval_channel_id: String::new(),
        require_approval: false,
        allow_replies: true,
        next_number: 1,
    })
    .await
    .unwrap();

    let author_id = "secret-author-777";
    router
        .handle_interaction(
            dc.clone(),
            guild_modal(
                "g1",
                "ch-any",
                author_id,
                &format!("{CONFESS_MODAL_PREFIX}submit"),
                "content",
                "I stole the last cookie.",
            ),
        )
        .await;

    let eph = client.responses().pop().unwrap();
    assert_eq!(
        eph.resp.data.unwrap().flags & EPHEMERAL_FLAG,
        EPHEMERAL_FLAG
    );

    let sent = client.state.lock().unwrap().complex_messages.clone();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].channel_id, "ch-confess");
    let pub_embed = &sent[0].data.embeds[0];
    assert_eq!(pub_embed.color, Some(0x7B61FF));
    let pub_text = embed_all_text(pub_embed);
    assert!(pub_text.contains("I stole the last cookie."));
    assert!(!pub_text.contains(author_id));
    assert!(!sent[0].data.content.contains(author_id));

    let btns = collect_button_ids(&sent[0].data.components);
    assert_eq!(btns.len(), 2);
    let rep_id = btns[0].0.clone();
    let thr_id = btns[1].0.clone();
    assert!(rep_id.starts_with(&format!("{CONFESS_PUB_PREFIX}rep:")));
    assert!(thr_id.starts_with(&format!("{CONFESS_PUB_PREFIX}thr:")));

    let conf_id: i64 = thr_id
        .strip_prefix(&format!("{CONFESS_PUB_PREFIX}thr:"))
        .unwrap()
        .parse()
        .unwrap();

    // Cross-guild rejected on open thread, reply button, and reply modal
    router
        .handle_interaction(dc.clone(), guild_button("g2", "ch-other", "u2", 0, &thr_id))
        .await;
    assert_eq!(
        client.responses().pop().unwrap().resp.data.unwrap().flags & EPHEMERAL_FLAG,
        EPHEMERAL_FLAG
    );
    assert!(client.state.lock().unwrap().created_threads.is_empty());

    router
        .handle_interaction(dc.clone(), guild_button("g2", "ch-other", "u2", 0, &rep_id))
        .await;
    assert_eq!(
        client.responses().pop().unwrap().resp.kind,
        InteractionResponseType::ChannelMessageWithSource
    );

    router
        .handle_interaction(
            dc.clone(),
            guild_modal(
                "g2",
                "ch-other",
                "replier-888",
                &format!("{CONFESS_REPLY_MODAL_PREFIX}{conf_id}"),
                "reply",
                "Cross-guild attack",
            ),
        )
        .await;
    assert!(client.state.lock().unwrap().created_threads.is_empty());
    assert_eq!(client.state.lock().unwrap().complex_messages.len(), 1);

    // Same-guild reply modal submit creates thread and posts anonymous reply
    let replier_id = "secret-replier-888";
    router
        .handle_interaction(
            dc.clone(),
            guild_button("g1", "ch-confess", replier_id, 0, &rep_id),
        )
        .await;
    let rep_modal = client.responses().pop().unwrap();
    assert_eq!(rep_modal.resp.kind, InteractionResponseType::Modal);
    assert_eq!(
        rep_modal.resp.data.unwrap().custom_id,
        format!("{CONFESS_REPLY_MODAL_PREFIX}{conf_id}")
    );

    router
        .handle_interaction(
            dc.clone(),
            guild_modal(
                "g1",
                "ch-confess",
                replier_id,
                &format!("{CONFESS_REPLY_MODAL_PREFIX}{conf_id}"),
                "reply",
                "It was me too!",
            ),
        )
        .await;
    let threads = client.state.lock().unwrap().created_threads.clone();
    assert_eq!(threads.len(), 1);
    assert_eq!(threads[0].name, "Confession #1");

    let all_msgs = client.state.lock().unwrap().complex_messages.clone();
    assert_eq!(all_msgs.len(), 2);
    assert_eq!(all_msgs[1].channel_id, threads[0].thread_id);
    let reply_text = embed_all_text(&all_msgs[1].data.embeds[0]);
    assert!(reply_text.contains("It was me too!"));
    assert!(!reply_text.contains(replier_id));
    assert!(!reply_text.contains(author_id));

    // Open Thread reuses existing thread
    router
        .handle_interaction(
            dc.clone(),
            guild_button("g1", "ch-confess", "u3", 0, &thr_id),
        )
        .await;
    assert_eq!(client.state.lock().unwrap().created_threads.len(), 1);
    let reuse_msg = client.responses().pop().unwrap().resp.data.unwrap().content;
    assert!(reuse_msg.contains(&threads[0].thread_id));
}

#[tokio::test]
async fn confess_mod_queue_approve_reject_and_cross_guild_isolation() {
    let (router, repo, client) = setup_confess();
    let dc: Arc<dyn DiscordClient> = client.clone();

    repo.upsert_confession_settings(ConfessionSettings {
        guild_id: "g1".to_string(),
        channel_id: "ch-confess".to_string(),
        approval_channel_id: "ch-mod".to_string(),
        require_approval: true,
        allow_replies: true,
        next_number: 1,
    })
    .await
    .unwrap();

    // Submit confession #1
    let author_1 = "hidden-author-111";
    router
        .handle_interaction(
            dc.clone(),
            guild_modal(
                "g1",
                "ch-any",
                author_1,
                &format!("{CONFESS_MODAL_PREFIX}submit"),
                "content",
                "Confession one",
            ),
        )
        .await;

    let queue_msgs = client.state.lock().unwrap().complex_messages.clone();
    assert_eq!(queue_msgs.len(), 1);
    assert_eq!(queue_msgs[0].channel_id, "ch-mod");
    let q_text = embed_all_text(&queue_msgs[0].data.embeds[0]);
    assert!(q_text.contains("Confession one"));
    assert!(!q_text.contains(author_1));
    let q_btns = collect_button_ids(&queue_msgs[0].data.components);
    let app_1 = q_btns[0].0.clone();
    let rej_1 = q_btns[1].0.clone();
    assert!(app_1.starts_with(&format!("{CONFESS_MOD_PREFIX}app:")));
    assert!(rej_1.starts_with(&format!("{CONFESS_MOD_PREFIX}rej:")));

    // Non-mod rejected
    router
        .handle_interaction(
            dc.clone(),
            guild_button("g1", "ch-mod", "normie", 0, &app_1),
        )
        .await;
    assert_eq!(
        client.responses().pop().unwrap().resp.data.unwrap().flags & EPHEMERAL_FLAG,
        EPHEMERAL_FLAG
    );
    assert_eq!(client.state.lock().unwrap().complex_messages.len(), 1);

    // Cross-guild mod rejected even with ADMINISTRATOR
    router
        .handle_interaction(
            dc.clone(),
            guild_button(
                "g2",
                "ch-mod-g2",
                "evil-admin",
                Permissions::ADMINISTRATOR,
                &app_1,
            ),
        )
        .await;
    assert_eq!(
        client.responses().pop().unwrap().resp.data.unwrap().flags & EPHEMERAL_FLAG,
        EPHEMERAL_FLAG
    );
    assert_eq!(client.state.lock().unwrap().complex_messages.len(), 1);

    router
        .handle_interaction(
            dc.clone(),
            guild_button(
                "g2",
                "ch-mod-g2",
                "evil-admin",
                Permissions::ADMINISTRATOR,
                &rej_1,
            ),
        )
        .await;
    assert_eq!(
        client.responses().pop().unwrap().resp.data.unwrap().flags & EPHEMERAL_FLAG,
        EPHEMERAL_FLAG
    );

    // Same-guild MODERATE_MEMBERS approves -> publishes anonymously & disables buttons
    router
        .handle_interaction(
            dc.clone(),
            guild_button(
                "g1",
                "ch-mod",
                "mod-1",
                Permissions::MODERATE_MEMBERS,
                &app_1,
            ),
        )
        .await;
    let mod_update = client.responses().pop().unwrap();
    assert_eq!(mod_update.resp.kind, InteractionResponseType::UpdateMessage);
    let mod_data = mod_update.resp.data.unwrap();
    assert!(collect_button_ids(&mod_data.components)
        .iter()
        .all(|(_, d)| *d));
    assert!(!embed_all_text(&mod_data.embeds[0]).contains(author_1));

    let after_approve = client.state.lock().unwrap().complex_messages.clone();
    assert_eq!(after_approve.len(), 2);
    assert_eq!(after_approve[1].channel_id, "ch-confess");
    assert!(!embed_all_text(&after_approve[1].data.embeds[0]).contains(author_1));

    // Submit confession #2 and reject with MANAGE_GUILD -> does not publish
    let author_2 = "hidden-author-222";
    router
        .handle_interaction(
            dc.clone(),
            guild_modal(
                "g1",
                "ch-any",
                author_2,
                &format!("{CONFESS_MODAL_PREFIX}submit"),
                "content",
                "Confession two",
            ),
        )
        .await;
    let q2 = client.state.lock().unwrap().complex_messages[2].clone();
    let rej_2 = collect_button_ids(&q2.data.components)[1].0.clone();

    router
        .handle_interaction(
            dc.clone(),
            guild_button("g1", "ch-mod", "mgr-1", Permissions::MANAGE_GUILD, &rej_2),
        )
        .await;
    let rej_update = client.responses().pop().unwrap();
    assert_eq!(rej_update.resp.kind, InteractionResponseType::UpdateMessage);
    let rej_data = rej_update.resp.data.unwrap();
    assert!(collect_button_ids(&rej_data.components)
        .iter()
        .all(|(_, d)| *d));
    assert!(!embed_all_text(&rej_data.embeds[0]).contains(author_2));
    // Still only 3 complex messages (q1, pub1, q2) — no pub2!
    assert_eq!(client.state.lock().unwrap().complex_messages.len(), 3);
}

#[tokio::test]
async fn confess_require_approval_without_channel_fails_closed() {
    let (router, repo, client) = setup_confess();
    let dc: Arc<dyn DiscordClient> = client.clone();

    // /confess-config rejects require_approval=true without approval_channel.
    router
        .handle_interaction(
            dc.clone(),
            guild_command(
                "g1",
                "ch-1",
                "admin1",
                Permissions::MANAGE_GUILD,
                "confess-config",
                vec![
                    CommandOption {
                        name: "channel".to_string(),
                        value: CommandOptionValue::Channel("ch-confess".to_string()),
                    },
                    CommandOption {
                        name: "require_approval".to_string(),
                        value: CommandOptionValue::Boolean(true),
                    },
                ],
                HashMap::new(),
            ),
        )
        .await;
    let r = client.responses().pop().unwrap();
    let data = r.resp.data.unwrap();
    assert_eq!(data.flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);
    assert!(data.content.to_lowercase().contains("approval_channel"));
    // Settings were NOT saved.
    assert!(
        !repo
            .get_confession_settings("g1")
            .await
            .unwrap()
            .require_approval
    );

    // Even if misconfigured row already exists in DB, modal submit MUST fail closed.
    repo.upsert_confession_settings(ConfessionSettings {
        guild_id: "g1".to_string(),
        channel_id: "ch-confess".to_string(),
        approval_channel_id: String::new(),
        require_approval: true,
        allow_replies: true,
        next_number: 1,
    })
    .await
    .unwrap();

    router
        .handle_interaction(
            dc.clone(),
            guild_modal(
                "g1",
                "ch-confess",
                "author-1",
                &format!("{CONFESS_MODAL_PREFIX}submit"),
                "content",
                "This must NOT publish directly!",
            ),
        )
        .await;
    let r = client.responses().pop().unwrap();
    let data = r.resp.data.unwrap();
    assert_eq!(data.flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);
    assert!(data.content.to_lowercase().contains("paused"));
    assert!(client.state.lock().unwrap().complex_messages.is_empty());
}

#[tokio::test]
async fn confess_atomic_review_prevents_double_approve_and_reverts_on_send_failure() {
    let (router, repo, client) = setup_confess();
    let dc: Arc<dyn DiscordClient> = client.clone();

    repo.upsert_confession_settings(ConfessionSettings {
        guild_id: "g1".to_string(),
        channel_id: "ch-confess".to_string(),
        approval_channel_id: "ch-mod".to_string(),
        require_approval: true,
        allow_replies: true,
        next_number: 1,
    })
    .await
    .unwrap();

    // Create confession #1 and verify concurrent double-approve only publishes once.
    let c1 = repo
        .create_confession("g1", "a1", "First pending confession", "pending")
        .await
        .unwrap();
    let app_1 = format!("{CONFESS_MOD_PREFIX}app:{}", c1.id);
    let rej_1 = format!("{CONFESS_MOD_PREFIX}rej:{}", c1.id);

    let f1 = router.handle_interaction(
        dc.clone(),
        guild_button(
            "g1",
            "ch-mod",
            "mod-a",
            Permissions::MODERATE_MEMBERS,
            &app_1,
        ),
    );
    let f2 = router.handle_interaction(
        dc.clone(),
        guild_button(
            "g1",
            "ch-mod",
            "mod-b",
            Permissions::MODERATE_MEMBERS,
            &app_1,
        ),
    );
    tokio::join!(f1, f2);

    assert_eq!(client.state.lock().unwrap().complex_messages.len(), 1);
    assert_eq!(
        repo.get_confession(c1.id).await.unwrap().unwrap().status,
        "approved"
    );

    // Reject after approve fails cleanly.
    router
        .handle_interaction(
            dc.clone(),
            guild_button("g1", "ch-mod", "mod-c", Permissions::MANAGE_GUILD, &rej_1),
        )
        .await;
    assert_eq!(
        client.responses().pop().unwrap().resp.data.unwrap().flags & EPHEMERAL_FLAG,
        EPHEMERAL_FLAG
    );
    assert_eq!(
        repo.get_confession(c1.id).await.unwrap().unwrap().status,
        "approved"
    );

    // Create confession #2, reject it, then verify approve-after-reject fails cleanly.
    let c2 = repo
        .create_confession("g1", "a2", "Second pending confession", "pending")
        .await
        .unwrap();
    let app_2 = format!("{CONFESS_MOD_PREFIX}app:{}", c2.id);
    let rej_2 = format!("{CONFESS_MOD_PREFIX}rej:{}", c2.id);

    router
        .handle_interaction(
            dc.clone(),
            guild_button(
                "g1",
                "ch-mod",
                "mod-a",
                Permissions::MODERATE_MEMBERS,
                &rej_2,
            ),
        )
        .await;
    assert_eq!(
        repo.get_confession(c2.id).await.unwrap().unwrap().status,
        "rejected"
    );

    router
        .handle_interaction(
            dc.clone(),
            guild_button(
                "g1",
                "ch-mod",
                "mod-b",
                Permissions::MODERATE_MEMBERS,
                &app_2,
            ),
        )
        .await;
    assert_eq!(
        client.responses().pop().unwrap().resp.data.unwrap().flags & EPHEMERAL_FLAG,
        EPHEMERAL_FLAG
    );
    assert_eq!(client.state.lock().unwrap().complex_messages.len(), 1);

    // Create confession #3, fail publish once -> reverts to pending -> retry succeeds.
    let c3 = repo
        .create_confession("g1", "a3", "Third pending confession", "pending")
        .await
        .unwrap();
    let app_3 = format!("{CONFESS_MOD_PREFIX}app:{}", c3.id);

    client
        .state
        .lock()
        .unwrap()
        .send_errors
        .entry("ch-confess".to_string())
        .or_default()
        .push_back(Err(kekse_bot::bot::client::DiscordError::Api(
            "simulated outage".to_string(),
        )));

    router
        .handle_interaction(
            dc.clone(),
            guild_button(
                "g1",
                "ch-mod",
                "mod-a",
                Permissions::MODERATE_MEMBERS,
                &app_3,
            ),
        )
        .await;
    assert_eq!(
        client.responses().pop().unwrap().resp.data.unwrap().flags & EPHEMERAL_FLAG,
        EPHEMERAL_FLAG
    );
    assert_eq!(
        repo.get_confession(c3.id).await.unwrap().unwrap().status,
        "pending"
    );
    assert_eq!(client.state.lock().unwrap().complex_messages.len(), 1);

    // Retry succeeds.
    router
        .handle_interaction(
            dc.clone(),
            guild_button(
                "g1",
                "ch-mod",
                "mod-a",
                Permissions::MODERATE_MEMBERS,
                &app_3,
            ),
        )
        .await;
    assert_eq!(
        repo.get_confession(c3.id).await.unwrap().unwrap().status,
        "approved"
    );
    assert_eq!(client.state.lock().unwrap().complex_messages.len(), 2);
}

#[tokio::test]
async fn confess_blocks_forged_replies_when_disabled_and_rejects_short_content() {
    let (router, repo, client) = setup_confess();
    let dc: Arc<dyn DiscordClient> = client.clone();

    repo.upsert_confession_settings(ConfessionSettings {
        guild_id: "g1".to_string(),
        channel_id: "ch-confess".to_string(),
        approval_channel_id: String::new(),
        require_approval: false,
        allow_replies: false,
        next_number: 1,
    })
    .await
    .unwrap();

    // Empty and < 3 char submissions rejected.
    for short in ["", "   ", "ab"] {
        router
            .handle_interaction(
                dc.clone(),
                guild_modal(
                    "g1",
                    "ch-confess",
                    "u1",
                    &format!("{CONFESS_MODAL_PREFIX}submit"),
                    "content",
                    short,
                ),
            )
            .await;
        assert_eq!(
            client.responses().pop().unwrap().resp.data.unwrap().flags & EPHEMERAL_FLAG,
            EPHEMERAL_FLAG
        );
    }
    assert!(client.state.lock().unwrap().complex_messages.is_empty());

    // Valid confession publishes without reply/thread buttons.
    router
        .handle_interaction(
            dc.clone(),
            guild_modal(
                "g1",
                "ch-confess",
                "u1",
                &format!("{CONFESS_MODAL_PREFIX}submit"),
                "content",
                "Replies are off here.",
            ),
        )
        .await;
    let pub_msg = client.state.lock().unwrap().complex_messages[0].clone();
    assert!(pub_msg.data.components.is_empty());

    let conf = repo.get_confession(1).await.unwrap().unwrap();
    // Forged reply button, open-thread button, and reply modal submit are all blocked.
    router
        .handle_interaction(
            dc.clone(),
            guild_button(
                "g1",
                "ch-confess",
                "u2",
                0,
                &format!("{CONFESS_PUB_PREFIX}rep:{}", conf.id),
            ),
        )
        .await;
    assert_eq!(
        client.responses().pop().unwrap().resp.data.unwrap().flags & EPHEMERAL_FLAG,
        EPHEMERAL_FLAG
    );

    router
        .handle_interaction(
            dc.clone(),
            guild_button(
                "g1",
                "ch-confess",
                "u2",
                0,
                &format!("{CONFESS_PUB_PREFIX}thr:{}", conf.id),
            ),
        )
        .await;
    assert_eq!(
        client.responses().pop().unwrap().resp.data.unwrap().flags & EPHEMERAL_FLAG,
        EPHEMERAL_FLAG
    );

    router
        .handle_interaction(
            dc.clone(),
            guild_modal(
                "g1",
                "ch-confess",
                "u2",
                &format!("{CONFESS_REPLY_MODAL_PREFIX}{}", conf.id),
                "reply",
                "Forged reply!",
            ),
        )
        .await;
    assert_eq!(
        client.responses().pop().unwrap().resp.data.unwrap().flags & EPHEMERAL_FLAG,
        EPHEMERAL_FLAG
    );
    assert!(client.state.lock().unwrap().created_threads.is_empty());
    assert_eq!(client.state.lock().unwrap().complex_messages.len(), 1);
}

#[tokio::test]
async fn profile_family_field_caps_at_discord_limit() {
    let (router, repo, client) = setup_social();
    let dc: Arc<dyn DiscordClient> = client.clone();

    for i in 0..50 {
        repo.adopt(&format!("1000000000000000{:02}", i), "u_big")
            .await
            .unwrap();
        repo.adopt("u_big", &format!("2000000000000000{:02}", i))
            .await
            .unwrap();
    }

    router
        .handle_interaction(
            dc,
            dm_command("u_big", "bigfam", "profile", vec![], HashMap::new()),
        )
        .await;
    let embed = client.responses().pop().unwrap().resp.data.unwrap().embeds[0].clone();
    let family_field = embed
        .fields
        .iter()
        .find(|f| f.name == "Family")
        .expect("family field");
    assert!(
        family_field.value.len() <= 1024,
        "family field too long: {} chars",
        family_field.value.len()
    );
    assert!(family_field.value.contains("...and "));
    assert!(family_field.value.contains(" more"));
}
