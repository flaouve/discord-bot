mod common;

use std::sync::Arc;

use common::{open_memory_db, FakeClient};
use kekse_bot::bot::router::Router;
use kekse_bot::bot::types::{
    ApplicationCommandData, CommandOption, CommandOptionValue, Interaction, InteractionData,
    InteractionResponseType, InteractionType, Member, MessageComponentData, ModalInputValue,
    ModalSubmitData, Permissions, User, EPHEMERAL_FLAG,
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
