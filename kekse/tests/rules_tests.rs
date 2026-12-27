mod common;

use std::sync::Arc;

use chrono::{TimeZone, Utc};
use common::{open_memory_db, FakeClient};
use kekse_bot::bot::router::Router;
use kekse_bot::bot::types::{
    ApplicationCommandData, ChannelMessageInfo, ChannelType, CommandOption, CommandOptionType,
    CommandOptionValue, Component, Interaction, InteractionData, InteractionResponseType,
    InteractionType, Member, MessageComponentData, ModalInputValue, ModalSubmitData, Permissions,
    SelectMenuKind, User, EPHEMERAL_FLAG,
};
use kekse_bot::rules;
use kekse_bot::store::{GuildRepo, GuildSettings, RuleRepo};

fn setup_test_env() -> (Router, Arc<RuleRepo>, Arc<GuildRepo>, Arc<FakeClient>) {
    let db = open_memory_db();
    let repo = Arc::new(RuleRepo::new(db.clone()));
    let guilds = Arc::new(GuildRepo::new(db));
    let router = Router::new();
    rules::register(&router, repo.clone(), guilds.clone());
    let client = Arc::new(FakeClient::new("bot-1"));
    client
        .state
        .lock()
        .unwrap()
        .guild_names
        .insert("guild-1".to_string(), "Test Server".to_string());
    (router, repo, guilds, client)
}

fn rules_interaction(perms: u64, sub: &str, opts: Vec<CommandOption>) -> Interaction {
    Interaction {
        kind: InteractionType::ApplicationCommand,
        guild_id: "guild-1".to_string(),
        member: Some(Member {
            user: Some(User {
                id: "user-1".to_string(),
                ..Default::default()
            }),
            permissions: perms,
            ..Default::default()
        }),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: "rules".to_string(),
            options: vec![CommandOption {
                name: sub.to_string(),
                value: CommandOptionValue::SubCommand(opts),
            }],
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn rules_component_interaction(perms: u64, custom_id: &str, values: Vec<&str>) -> Interaction {
    Interaction {
        kind: InteractionType::MessageComponent,
        guild_id: "guild-1".to_string(),
        member: Some(Member {
            user: Some(User {
                id: "user-1".to_string(),
                ..Default::default()
            }),
            permissions: perms,
            ..Default::default()
        }),
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: custom_id.to_string(),
            values: values.into_iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn rules_modal_interaction(perms: u64, custom_id: &str, fields: Vec<(&str, &str)>) -> Interaction {
    let components = fields
        .into_iter()
        .map(|(k, v)| {
            vec![ModalInputValue {
                custom_id: k.to_string(),
                value: v.to_string(),
            }]
        })
        .collect();
    Interaction {
        kind: InteractionType::ModalSubmit,
        guild_id: "guild-1".to_string(),
        member: Some(Member {
            user: Some(User {
                id: "user-1".to_string(),
                ..Default::default()
            }),
            permissions: perms,
            ..Default::default()
        }),
        data: InteractionData::ModalSubmit(ModalSubmitData {
            custom_id: custom_id.to_string(),
            components,
        }),
        ..Default::default()
    }
}

fn rules_manage_interaction(perms: u64) -> Interaction {
    Interaction {
        kind: InteractionType::ApplicationCommand,
        guild_id: "guild-1".to_string(),
        member: Some(Member {
            user: Some(User {
                id: "user-1".to_string(),
                ..Default::default()
            }),
            permissions: perms,
            ..Default::default()
        }),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: "rules-manage".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

#[tokio::test]
async fn rules_view_allowed_for_everyone() {
    let (router, repo, _, client) = setup_test_env();
    repo.set("guild-1", 2, "No spam").await.unwrap();
    repo.set("guild-1", 43, "test43").await.unwrap();

    router
        .handle_interaction(client.clone(), rules_interaction(0, "view", vec![]))
        .await;

    let responses = client.responses();
    assert_eq!(responses.len(), 1);
    let resp = responses[0].resp.data.as_ref().unwrap();
    assert_eq!(resp.embeds.len(), 1);
    assert_eq!(resp.flags, EPHEMERAL_FLAG);
    assert_eq!(resp.embeds[0].title, "Server Rules");
    assert!(resp.embeds[0].description.contains("**43.** test43"));
}

#[tokio::test]
async fn rules_view_specific_number_public_and_missing() {
    let (router, repo, _, client) = setup_test_env();
    repo.set("guild-1", 43, "test43").await.unwrap();

    // Specific existing rule with public=true
    router
        .handle_interaction(
            client.clone(),
            rules_interaction(
                0,
                "view",
                vec![
                    CommandOption {
                        name: "number".to_string(),
                        value: CommandOptionValue::Integer(43),
                    },
                    CommandOption {
                        name: "public".to_string(),
                        value: CommandOptionValue::Boolean(true),
                    },
                ],
            ),
        )
        .await;

    let responses = client.responses();
    assert_eq!(responses.len(), 1);
    let pub_data = responses[0].resp.data.as_ref().unwrap();
    assert_eq!(pub_data.flags, 0);
    assert_eq!(pub_data.embeds.len(), 1);
    assert_eq!(pub_data.embeds[0].title, "Rule #43");
    assert_eq!(pub_data.embeds[0].description, "test43");

    // Non-existent rule number
    router
        .handle_interaction(
            client.clone(),
            rules_interaction(
                0,
                "view",
                vec![CommandOption {
                    name: "number".to_string(),
                    value: CommandOptionValue::Integer(999),
                }],
            ),
        )
        .await;

    let responses = client.responses();
    assert_eq!(responses.len(), 2);
    assert!(responses[1]
        .resp
        .data
        .as_ref()
        .unwrap()
        .content
        .contains("Rule #999 does not exist."));
}

#[tokio::test]
async fn rules_and_rules_manage_permissions() {
    let (router, _, _, _) = setup_test_env();
    let cmds = router.commands();
    let rules_cmd = cmds
        .iter()
        .find(|c| c.name == "rules")
        .expect("expected /rules command to be registered");
    let manage_cmd = cmds
        .iter()
        .find(|c| c.name == "rules-manage")
        .expect("expected /rules-manage command to be registered");

    assert_eq!(rules_cmd.default_member_permissions, None);
    assert_eq!(rules_cmd.options.len(), 1);
    assert_eq!(rules_cmd.options[0].name, "view");
    assert_eq!(
        manage_cmd.default_member_permissions,
        Some(Permissions::MANAGE_GUILD)
    );
}

#[tokio::test]
async fn rules_manage_requires_manage_guild_or_admin() {
    let (router, repo, _, client) = setup_test_env();

    router
        .handle_interaction(client.clone(), rules_manage_interaction(0))
        .await;
    router
        .handle_interaction(
            client.clone(),
            rules_component_interaction(0, "rules_ui:add_modal", vec![]),
        )
        .await;
    router
        .handle_interaction(
            client.clone(),
            rules_modal_interaction(0, "rules_modal:add", vec![("text", "No spam")]),
        )
        .await;

    let list = repo.list("guild-1").await.unwrap();
    assert!(list.is_empty(), "expected no rules added by regular user");

    let responses = client.responses();
    assert_eq!(responses.len(), 3);
    for r in &responses {
        let content = &r.resp.data.as_ref().unwrap().content;
        assert!(
            content.to_lowercase().contains("permission"),
            "expected permission denial, got {content:?}"
        );
    }
}

#[tokio::test]
async fn rules_manage_interactive_add_edit_and_remove() {
    let (router, repo, guilds, client) = setup_test_env();

    guilds
        .upsert(GuildSettings {
            guild_id: "guild-1".to_string(),
            embed_color: "#224466".to_string(),
            embed_footer: "Manage Footer".to_string(),
            rules_title: "Server Guidelines".to_string(),
            ..Default::default()
        })
        .await
        .expect("guilds.upsert");

    // 1. Open /rules-manage
    router
        .handle_interaction(
            client.clone(),
            rules_manage_interaction(Permissions::MANAGE_GUILD),
        )
        .await;

    let responses = client.responses();
    assert_eq!(responses.len(), 1);
    let resp0 = responses[0].resp.data.as_ref().unwrap();
    assert_eq!(resp0.flags, EPHEMERAL_FLAG);
    assert_eq!(resp0.embeds.len(), 1);
    assert_eq!(resp0.embeds[0].color, Some(0x224466));
    assert!(!resp0.components.is_empty());

    // 2. Click Add / Edit Rule -> opens modal
    router
        .handle_interaction(
            client.clone(),
            rules_component_interaction(Permissions::MANAGE_GUILD, "rules_ui:add_modal", vec![]),
        )
        .await;
    let responses = client.responses();
    assert_eq!(responses.len(), 2);
    assert_eq!(responses[1].resp.kind, InteractionResponseType::Modal);
    assert_eq!(
        responses[1].resp.data.as_ref().unwrap().custom_id,
        "rules_modal:add"
    );

    // 3. Submit modal: auto-add #1 and #2, then remove #1 via select, then auto-add #3, then overwrite #2
    router
        .handle_interaction(
            client.clone(),
            rules_modal_interaction(
                Permissions::MANAGE_GUILD,
                "rules_modal:add",
                vec![("text", "No spam")],
            ),
        )
        .await;
    router
        .handle_interaction(
            client.clone(),
            rules_modal_interaction(
                Permissions::ADMINISTRATOR,
                "rules_modal:add",
                vec![("text", "Be respectful")],
            ),
        )
        .await;
    router
        .handle_interaction(
            client.clone(),
            rules_component_interaction(
                Permissions::MANAGE_GUILD,
                "rules_ui:remove_select",
                vec!["1"],
            ),
        )
        .await;
    router
        .handle_interaction(
            client.clone(),
            rules_modal_interaction(
                Permissions::MANAGE_GUILD,
                "rules_modal:add",
                vec![("text", "No NSFW")],
            ),
        )
        .await;
    router
        .handle_interaction(
            client.clone(),
            rules_modal_interaction(
                Permissions::MANAGE_GUILD,
                "rules_modal:add",
                vec![("number", "2"), ("text", "Be kind")],
            ),
        )
        .await;

    let list = repo.list("guild-1").await.unwrap();
    assert_eq!(list.len(), 2);
    assert_eq!(list[0].number, 2);
    assert_eq!(list[0].text, "Be kind");
    assert_eq!(list[1].number, 3);
    assert_eq!(list[1].text, "No NSFW");
}

#[tokio::test]
async fn rules_view_empty_returns_themed_embed() {
    let (router, _, guilds, client) = setup_test_env();

    guilds
        .upsert(GuildSettings {
            guild_id: "guild-1".to_string(),
            embed_color: "#123456".to_string(),
            embed_footer: "Rules Footer".to_string(),
            rules_title: "House Rules".to_string(),
            ..Default::default()
        })
        .await
        .expect("guilds.upsert");

    router
        .handle_interaction(client.clone(), rules_interaction(0, "view", vec![]))
        .await;

    let responses = client.responses();
    assert_eq!(responses.len(), 1);
    let resp = responses[0].resp.data.as_ref().unwrap();
    assert_eq!(resp.flags, EPHEMERAL_FLAG);
    assert_eq!(resp.embeds.len(), 1);
    let emb = &resp.embeds[0];
    assert_eq!(emb.title, "House Rules");
    assert_eq!(emb.color, Some(0x123456));
    assert_eq!(
        emb.footer.as_ref().map(|f| f.text.as_str()),
        Some("Rules Footer")
    );
    assert!(emb.description.contains("/rules-manage"));
}

#[tokio::test]
async fn rules_view_includes_rule_count_and_preserves_custom_footer() {
    let (router, repo, guilds, client) = setup_test_env();

    repo.set("guild-1", 1, "Be kind").await.unwrap();
    router
        .handle_interaction(client.clone(), rules_interaction(0, "view", vec![]))
        .await;
    let responses = client.responses();
    assert_eq!(responses.len(), 1);
    assert_eq!(
        responses[0].resp.data.as_ref().unwrap().embeds[0]
            .footer
            .as_ref()
            .map(|f| f.text.as_str()),
        Some("1 rule")
    );

    repo.set("guild-1", 2, "No spam").await.unwrap();
    router
        .handle_interaction(client.clone(), rules_interaction(0, "view", vec![]))
        .await;
    let responses = client.responses();
    assert_eq!(responses.len(), 2);
    let emb1 = &responses[1].resp.data.as_ref().unwrap().embeds[0];
    assert!(emb1
        .footer
        .as_ref()
        .is_some_and(|f| f.text.contains("2 rules")));

    guilds
        .upsert(GuildSettings {
            guild_id: "guild-1".to_string(),
            embed_color: "#112233".to_string(),
            embed_footer: "Custom Footer".to_string(),
            ..Default::default()
        })
        .await
        .expect("guilds.upsert");

    router
        .handle_interaction(client.clone(), rules_interaction(0, "view", vec![]))
        .await;
    let responses = client.responses();
    assert_eq!(responses.len(), 3);
    let emb2 = &responses[2].resp.data.as_ref().unwrap().embeds[0];
    let footer_text = emb2.footer.as_ref().map(|f| f.text.as_str()).unwrap_or("");
    assert!(footer_text.contains("2 rules"));
    assert!(footer_text.contains("Custom Footer"));
}

#[tokio::test]
async fn rules_view_has_no_manage_shortcut_button() {
    let (router, repo, _, client) = setup_test_env();

    // Empty rules with MANAGE_GUILD permission -> no Manage Rules button
    router
        .handle_interaction(
            client.clone(),
            rules_interaction(Permissions::MANAGE_GUILD, "view", vec![]),
        )
        .await;
    // Empty rules with no permissions -> no Manage Rules button
    router
        .handle_interaction(client.clone(), rules_interaction(0, "view", vec![]))
        .await;

    repo.set("guild-1", 1, "Be kind").await.unwrap();

    // Non-empty rules with MANAGE_GUILD permission -> no Manage Rules button
    router
        .handle_interaction(
            client.clone(),
            rules_interaction(Permissions::MANAGE_GUILD, "view", vec![]),
        )
        .await;
    // Non-empty rules with no permissions -> no Manage Rules button
    router
        .handle_interaction(client.clone(), rules_interaction(0, "view", vec![]))
        .await;

    let responses = client.responses();
    assert_eq!(responses.len(), 4);
    for (idx, r) in responses.iter().enumerate() {
        let data = r.resp.data.as_ref().unwrap();
        assert!(
            data.components.is_empty(),
            "expected no components in /rules view response #{idx}"
        );
    }
}

fn rules_manage_sub_interaction(
    perms: u64,
    sub: &str,
    opts: Vec<CommandOption>,
    locale: &str,
) -> Interaction {
    Interaction {
        kind: InteractionType::ApplicationCommand,
        guild_id: "guild-1".to_string(),
        locale: locale.to_string(),
        member: Some(Member {
            user: Some(User {
                id: "user-1".to_string(),
                ..Default::default()
            }),
            permissions: perms,
            ..Default::default()
        }),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: "rules-manage".to_string(),
            options: vec![CommandOption {
                name: sub.to_string(),
                value: CommandOptionValue::SubCommand(opts),
            }],
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn rules_component_interaction_locale(
    perms: u64,
    custom_id: &str,
    values: Vec<&str>,
    locale: &str,
) -> Interaction {
    let mut i = rules_component_interaction(perms, custom_id, values);
    i.locale = locale.to_string();
    i
}

#[tokio::test]
async fn rules_manage_registers_manage_and_sync_subcommands() {
    let (router, _, _, _) = setup_test_env();
    let cmds = router.commands();
    let manage_cmd = cmds
        .iter()
        .find(|c| c.name == "rules-manage")
        .expect("expected /rules-manage command to be registered");

    assert_eq!(
        manage_cmd.default_member_permissions,
        Some(Permissions::MANAGE_GUILD)
    );
    assert_eq!(manage_cmd.options.len(), 2);

    let manage_sub = manage_cmd
        .options
        .iter()
        .find(|o| o.name == "manage")
        .expect("expected manage subcommand");
    assert_eq!(manage_sub.kind, CommandOptionType::SubCommand);

    let sync_sub = manage_cmd
        .options
        .iter()
        .find(|o| o.name == "sync")
        .expect("expected sync subcommand");
    assert_eq!(sync_sub.kind, CommandOptionType::SubCommand);
    assert_eq!(sync_sub.options.len(), 1);

    let chan_opt = &sync_sub.options[0];
    assert_eq!(chan_opt.name, "channel");
    assert_eq!(chan_opt.kind, CommandOptionType::Channel);
    assert!(!chan_opt.required);
    assert!(chan_opt.channel_types.contains(&ChannelType::GuildText));
    assert!(chan_opt.channel_types.contains(&ChannelType::GuildNews));
}

#[tokio::test]
async fn rules_manage_sync_community_server_sorts_and_replaces() {
    let (router, repo, _, client) = setup_test_env();

    // Pre-existing rule should be atomically replaced by synced rules
    repo.set("guild-1", 99, "Old obsolete rule").await.unwrap();

    // Discord API returns messages newest-first; pass them in reverse chronological order
    let t1 = Utc.with_ymd_and_hms(2026, 1, 1, 10, 0, 0).unwrap();
    let t2 = Utc.with_ymd_and_hms(2026, 1, 1, 10, 5, 0).unwrap();
    {
        let mut st = client.state.lock().unwrap();
        st.guild_rules_channels
            .insert("guild-1".to_string(), Some("chan-rules".to_string()));
        st.channel_guilds
            .insert("chan-rules".to_string(), Ok("guild-1".to_string()));
        st.channel_messages.insert(
            "chan-rules".to_string(),
            vec![
                ChannelMessageInfo {
                    id: "200".to_string(),
                    content: "2. No spam\n- Do not flood chat\n-# Last updated 2026".to_string(),
                    timestamp: t2,
                    ..Default::default()
                },
                ChannelMessageInfo {
                    id: "100".to_string(),
                    content: "## Server Rules\n1. Be respectful".to_string(),
                    timestamp: t1,
                    ..Default::default()
                },
            ],
        );
    }

    router
        .handle_interaction(
            client.clone(),
            rules_manage_sub_interaction(Permissions::MANAGE_GUILD, "sync", vec![], "en-US"),
        )
        .await;

    let saved = repo.list("guild-1").await.unwrap();
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[0].number, 1);
    assert_eq!(saved[0].text, "Be respectful");
    assert_eq!(saved[1].number, 2);
    assert_eq!(saved[1].text, "No spam\n- Do not flood chat");

    let responses = client.responses();
    assert_eq!(responses.len(), 1);
    let data = responses[0].resp.data.as_ref().unwrap();
    assert_eq!(data.flags, EPHEMERAL_FLAG);
    let desc = &data.embeds[0].description;
    assert!(
        desc.contains("<#chan-rules>"),
        "expected <#chan-rules> in notice, got {desc:?}"
    );
    assert!(
        desc.contains("2 rules"),
        "expected '2 rules' in notice, got {desc:?}"
    );
}

#[tokio::test]
async fn rules_manage_sync_non_community_prompts_then_select_syncs() {
    let (router, repo, _, client) = setup_test_env();
    let t1 = Utc.with_ymd_and_hms(2026, 2, 1, 12, 0, 0).unwrap();
    {
        let mut st = client.state.lock().unwrap();
        st.guild_rules_channels.insert("guild-1".to_string(), None);
        st.channel_guilds
            .insert("chan-manual".to_string(), Ok("guild-1".to_string()));
        st.channel_messages.insert(
            "chan-manual".to_string(),
            vec![ChannelMessageInfo {
                id: "101".to_string(),
                content: "1. First rule\n2. Second rule".to_string(),
                timestamp: t1,
                ..Default::default()
            }],
        );
    }

    // 1. /rules-manage sync without configured rules channel -> channel select prompt
    router
        .handle_interaction(
            client.clone(),
            rules_manage_sub_interaction(Permissions::MANAGE_GUILD, "sync", vec![], "en-US"),
        )
        .await;

    let responses = client.responses();
    assert_eq!(responses.len(), 1);
    let data = responses[0].resp.data.as_ref().unwrap();
    assert_eq!(data.flags, EPHEMERAL_FLAG);
    let has_channel_select = data.components.iter().any(|row| {
        row.components.iter().any(|c| {
            matches!(
                c,
                Component::SelectMenu {
                    kind: SelectMenuKind::Channel,
                    custom_id,
                    ..
                } if custom_id == "rules_ui:sync_channel"
            )
        })
    });
    assert!(
        has_channel_select,
        "expected Channel select menu with custom_id rules_ui:sync_channel"
    );

    // 2. User selects chan-manual -> updates message and saves rules
    router
        .handle_interaction(
            client.clone(),
            rules_component_interaction(
                Permissions::MANAGE_GUILD,
                "rules_ui:sync_channel",
                vec!["chan-manual"],
            ),
        )
        .await;

    let saved = repo.list("guild-1").await.unwrap();
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[0].text, "First rule");
    assert_eq!(saved[1].text, "Second rule");

    let responses = client.responses();
    assert_eq!(responses.len(), 2);
    assert_eq!(
        responses[1].resp.kind,
        InteractionResponseType::UpdateMessage
    );
    let desc = &responses[1].resp.data.as_ref().unwrap().embeds[0].description;
    assert!(desc.contains("<#chan-manual>"));
}

#[tokio::test]
async fn rules_manage_sync_explicit_channel_overrides_community_channel() {
    let (router, repo, _, client) = setup_test_env();
    let t1 = Utc.with_ymd_and_hms(2026, 3, 1, 10, 0, 0).unwrap();
    {
        let mut st = client.state.lock().unwrap();
        st.guild_rules_channels
            .insert("guild-1".to_string(), Some("chan-community".to_string()));
        st.channel_guilds
            .insert("chan-community".to_string(), Ok("guild-1".to_string()));
        st.channel_guilds
            .insert("chan-override".to_string(), Ok("guild-1".to_string()));
        st.channel_messages.insert(
            "chan-community".to_string(),
            vec![ChannelMessageInfo {
                id: "1".to_string(),
                content: "1. Wrong channel rule".to_string(),
                timestamp: t1,
                ..Default::default()
            }],
        );
        st.channel_messages.insert(
            "chan-override".to_string(),
            vec![ChannelMessageInfo {
                id: "2".to_string(),
                content: "1. Override rule".to_string(),
                timestamp: t1,
                ..Default::default()
            }],
        );
    }

    router
        .handle_interaction(
            client.clone(),
            rules_manage_sub_interaction(
                Permissions::MANAGE_GUILD,
                "sync",
                vec![CommandOption {
                    name: "channel".to_string(),
                    value: CommandOptionValue::Channel("chan-override".to_string()),
                }],
                "en-US",
            ),
        )
        .await;

    let saved = repo.list("guild-1").await.unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].text, "Override rule");
}

#[tokio::test]
async fn rules_manage_panel_sync_button_triggers_sync() {
    let (router, repo, _, client) = setup_test_env();
    let t1 = Utc.with_ymd_and_hms(2026, 4, 1, 10, 0, 0).unwrap();
    {
        let mut st = client.state.lock().unwrap();
        st.guild_rules_channels
            .insert("guild-1".to_string(), Some("chan-rules".to_string()));
        st.channel_guilds
            .insert("chan-rules".to_string(), Ok("guild-1".to_string()));
        st.channel_messages.insert(
            "chan-rules".to_string(),
            vec![ChannelMessageInfo {
                id: "10".to_string(),
                content: "1. Button synced rule".to_string(),
                timestamp: t1,
                ..Default::default()
            }],
        );
    }

    // Open manage panel and confirm Sync Rules button exists
    router
        .handle_interaction(
            client.clone(),
            rules_manage_interaction(Permissions::MANAGE_GUILD),
        )
        .await;
    let resp0 = client.responses()[0].resp.data.clone().unwrap();
    let has_sync_btn = resp0.components.iter().any(|row| {
        row.components.iter().any(|c| {
            matches!(
                c,
                Component::Button { custom_id, .. } if custom_id == "rules_ui:sync"
            )
        })
    });
    assert!(
        has_sync_btn,
        "expected rules_ui:sync button in manage panel"
    );

    // Click rules_ui:sync
    router
        .handle_interaction(
            client.clone(),
            rules_component_interaction(Permissions::MANAGE_GUILD, "rules_ui:sync", vec![]),
        )
        .await;

    let saved = repo.list("guild-1").await.unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].text, "Button synced rule");

    let responses = client.responses();
    assert_eq!(responses.len(), 2);
    assert_eq!(
        responses[1].resp.kind,
        InteractionResponseType::UpdateMessage
    );
}

#[tokio::test]
async fn rules_manage_sync_unparseable_channel_keeps_existing_rules() {
    let (router, repo, _, client) = setup_test_env();
    repo.set("guild-1", 1, "Keep me").await.unwrap();
    let t1 = Utc.with_ymd_and_hms(2026, 5, 1, 10, 0, 0).unwrap();
    {
        let mut st = client.state.lock().unwrap();
        st.guild_rules_channels
            .insert("guild-1".to_string(), Some("chan-empty".to_string()));
        st.channel_guilds
            .insert("chan-empty".to_string(), Ok("guild-1".to_string()));
        st.channel_messages.insert(
            "chan-empty".to_string(),
            vec![ChannelMessageInfo {
                id: "50".to_string(),
                content: "Welcome everyone, have fun!".to_string(),
                timestamp: t1,
                ..Default::default()
            }],
        );
    }

    router
        .handle_interaction(
            client.clone(),
            rules_manage_sub_interaction(Permissions::MANAGE_GUILD, "sync", vec![], "en-US"),
        )
        .await;

    let saved = repo.list("guild-1").await.unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].text, "Keep me");

    let responses = client.responses();
    let desc = &responses[0].resp.data.as_ref().unwrap().embeds[0].description;
    assert!(
        desc.contains("<#chan-empty>"),
        "expected channel mention in notice, got {desc:?}"
    );
    assert!(
        desc.to_lowercase().contains("no rules"),
        "expected 'no rules' explanation in notice, got {desc:?}"
    );
}

#[tokio::test]
async fn rules_manage_sync_requires_manage_guild() {
    let (router, repo, _, client) = setup_test_env();
    let t1 = Utc.with_ymd_and_hms(2026, 6, 1, 10, 0, 0).unwrap();
    {
        let mut st = client.state.lock().unwrap();
        st.guild_rules_channels
            .insert("guild-1".to_string(), Some("chan-rules".to_string()));
        st.channel_guilds
            .insert("chan-rules".to_string(), Ok("guild-1".to_string()));
        st.channel_messages.insert(
            "chan-rules".to_string(),
            vec![ChannelMessageInfo {
                id: "1".to_string(),
                content: "1. Secret rule".to_string(),
                timestamp: t1,
                ..Default::default()
            }],
        );
    }

    router
        .handle_interaction(
            client.clone(),
            rules_manage_sub_interaction(0, "sync", vec![], "en-US"),
        )
        .await;
    router
        .handle_interaction(
            client.clone(),
            rules_component_interaction(0, "rules_ui:sync", vec![]),
        )
        .await;
    router
        .handle_interaction(
            client.clone(),
            rules_component_interaction(0, "rules_ui:sync_channel", vec!["chan-rules"]),
        )
        .await;

    assert!(repo.list("guild-1").await.unwrap().is_empty());
    let responses = client.responses();
    assert_eq!(responses.len(), 3);
    for r in &responses {
        let content = &r.resp.data.as_ref().unwrap().content;
        assert!(
            content.to_lowercase().contains("permission"),
            "expected permission denial, got {content:?}"
        );
    }
}

#[tokio::test]
async fn rules_manage_sync_turkish_localization() {
    let (router, repo, _, client) = setup_test_env();
    let t1 = Utc.with_ymd_and_hms(2026, 7, 1, 10, 0, 0).unwrap();
    {
        let mut st = client.state.lock().unwrap();
        st.guild_rules_channels.insert("guild-1".to_string(), None);
        st.channel_guilds
            .insert("chan-tr".to_string(), Ok("guild-1".to_string()));
        st.channel_messages.insert(
            "chan-tr".to_string(),
            vec![ChannelMessageInfo {
                id: "1".to_string(),
                content: "1. Saygılı olun\n2. Spam yapmayın".to_string(),
                timestamp: t1,
                ..Default::default()
            }],
        );
    }

    // 1. Prompt in Turkish
    router
        .handle_interaction(
            client.clone(),
            rules_manage_sub_interaction(Permissions::MANAGE_GUILD, "sync", vec![], "tr"),
        )
        .await;
    let responses = client.responses();
    let prompt_desc = &responses[0].resp.data.as_ref().unwrap().embeds[0].description;
    assert!(
        prompt_desc.contains("Topluluk kurallar kanalı"),
        "expected Turkish prompt, got {prompt_desc:?}"
    );

    // 2. Select channel in Turkish
    router
        .handle_interaction(
            client.clone(),
            rules_component_interaction_locale(
                Permissions::MANAGE_GUILD,
                "rules_ui:sync_channel",
                vec!["chan-tr"],
                "tr",
            ),
        )
        .await;
    assert_eq!(repo.list("guild-1").await.unwrap().len(), 2);
    let responses = client.responses();
    let notice_desc = &responses[1].resp.data.as_ref().unwrap().embeds[0].description;
    assert!(
        notice_desc.contains("<#chan-tr>") && notice_desc.contains("eşitlendi"),
        "expected Turkish sync notice, got {notice_desc:?}"
    );
}

#[tokio::test]
async fn rules_manage_sync_rejects_foreign_guild_channel_and_unverified_channel() {
    let (router, repo, _, client) = setup_test_env();
    repo.set("guild-1", 1, "Existing guild-1 rule")
        .await
        .unwrap();
    let t1 = Utc.with_ymd_and_hms(2026, 8, 1, 10, 0, 0).unwrap();
    {
        let mut st = client.state.lock().unwrap();
        st.channel_guilds
            .insert("chan-foreign".to_string(), Ok("guild-2".to_string()));
        st.channel_messages.insert(
            "chan-foreign".to_string(),
            vec![ChannelMessageInfo {
                id: "1".to_string(),
                content: "1. Foreign server rule".to_string(),
                timestamp: t1,
                ..Default::default()
            }],
        );
        st.channel_guilds.insert(
            "chan-unverified".to_string(),
            Err(kekse_bot::bot::client::DiscordError::Api(
                "Missing Access".to_string(),
            )),
        );
        st.channel_messages.insert(
            "chan-unverified".to_string(),
            vec![ChannelMessageInfo {
                id: "2".to_string(),
                content: "1. Secret server rule".to_string(),
                timestamp: t1,
                ..Default::default()
            }],
        );
    }

    // 1. Foreign guild via /rules-manage sync channel:chan-foreign
    router
        .handle_interaction(
            client.clone(),
            rules_manage_sub_interaction(
                Permissions::MANAGE_GUILD,
                "sync",
                vec![CommandOption {
                    name: "channel".to_string(),
                    value: CommandOptionValue::Channel("chan-foreign".to_string()),
                }],
                "en-US",
            ),
        )
        .await;

    // 2. Foreign guild via component select rules_ui:sync_channel
    router
        .handle_interaction(
            client.clone(),
            rules_component_interaction(
                Permissions::MANAGE_GUILD,
                "rules_ui:sync_channel",
                vec!["chan-foreign"],
            ),
        )
        .await;

    // 3. Unverified channel (Err from channel_guild_id)
    router
        .handle_interaction(
            client.clone(),
            rules_manage_sub_interaction(
                Permissions::MANAGE_GUILD,
                "sync",
                vec![CommandOption {
                    name: "channel".to_string(),
                    value: CommandOptionValue::Channel("chan-unverified".to_string()),
                }],
                "en-US",
            ),
        )
        .await;

    let saved = repo.list("guild-1").await.unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].text, "Existing guild-1 rule");

    let responses = client.responses();
    assert_eq!(responses.len(), 3);
    for (idx, r) in responses.iter().enumerate() {
        let data = r.resp.data.as_ref().unwrap();
        let text = if !data.content.is_empty() {
            data.content.clone()
        } else {
            data.embeds
                .first()
                .map(|e| e.description.clone())
                .unwrap_or_default()
        };
        assert!(
            !text.is_empty(),
            "expected error message in response #{idx}"
        );
    }
    let foreign_desc = &responses[0].resp.data.as_ref().unwrap().embeds[0].description;
    assert!(
        foreign_desc.to_lowercase().contains("belong")
            || foreign_desc.to_lowercase().contains("server"),
        "expected foreign guild rejection notice, got {foreign_desc:?}"
    );
    let err_desc = &responses[2].resp.data.as_ref().unwrap().embeds[0].description;
    assert!(
        err_desc.to_lowercase().contains("verify") || err_desc.to_lowercase().contains("access"),
        "expected verification failure notice, got {err_desc:?}"
    );
}
