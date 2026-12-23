mod common;

use std::sync::Arc;

use common::{open_memory_db, FakeClient};
use kekse_bot::bot::client::DiscordError;
use kekse_bot::bot::embed::DEFAULT_EMBED_COLOR;
use kekse_bot::bot::router::Router;
use kekse_bot::bot::types::{
    ActionRow, ApplicationCommandData, CommandOption, CommandOptionValue, Component,
    GuildMemberAdd, Interaction, InteractionData, InteractionType, Member, Message,
    MessageComponentData, Permissions, RoleInfo, User, EPHEMERAL_FLAG,
};
use kekse_bot::onboarding::{self, OnboardingService};
use kekse_bot::store::{GuildRepo, GuildSettings};

fn setup_test_env() -> (Router, Arc<GuildRepo>, Arc<FakeClient>) {
    let db = open_memory_db();
    let guilds = Arc::new(GuildRepo::new(db));
    let router = Router::new();
    onboarding::register(&router, guilds.clone());

    let client = Arc::new(FakeClient::new("bot-1"));
    {
        let mut st = client.state.lock().unwrap();
        st.guild_names
            .insert("guild-1".to_string(), "Kekse Server".to_string());
        st.member_positions.insert(
            ("guild-1".to_string(), "bot-1".to_string()),
            Ok((100, true)),
        );
    }
    (router, guilds, client)
}

#[tokio::test]
async fn member_add_sends_welcome_and_assigns_autorole() {
    let (router, guilds, client) = setup_test_env();

    guilds
        .upsert(GuildSettings {
            guild_id: "guild-1".to_string(),
            welcome_channel_id: "welcome-ch".to_string(),
            welcome_message: "Welcome {user} to {server}!".to_string(),
            autorole_id: "role-member".to_string(),
            ..Default::default()
        })
        .await
        .expect("guilds.upsert");

    router
        .handle_member_add(
            client.clone(),
            GuildMemberAdd {
                guild_id: "guild-1".to_string(),
                member: Member {
                    guild_id: "guild-1".to_string(),
                    user: Some(User {
                        id: "user-42".to_string(),
                        username: "alice".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            },
        )
        .await;

    let embeds = client.embeds();
    assert_eq!(embeds.len(), 1, "expected 1 welcome embed");
    let embed = &embeds[0];
    assert_eq!(embed.channel_id, "welcome-ch");
    assert!(
        embed.embed.description.contains("<@user-42>"),
        "expected embed description {:?} to contain <@user-42>",
        embed.embed.description
    );
    assert!(
        embed.embed.description.contains("Kekse Server"),
        "expected embed description {:?} to contain guild name Kekse Server",
        embed.embed.description
    );
    assert_eq!(embed.embed.title, "Welcome!");
    assert_eq!(embed.embed.color, Some(DEFAULT_EMBED_COLOR));

    let added = client.role_adds();
    assert_eq!(added.len(), 1, "expected 1 autorole call");
    assert_eq!(added[0].guild_id, "guild-1");
    assert_eq!(added[0].user_id, "user-42");
    assert_eq!(added[0].role_id, "role-member");
}

#[tokio::test]
async fn member_add_unconfigured_is_noop_and_falls_back_to_guild_id() {
    let (router, guilds, client) = setup_test_env();

    // Unconfigured guild must be a safe no-op.
    router
        .handle_member_add(
            client.clone(),
            GuildMemberAdd {
                guild_id: "unconfigured-guild".to_string(),
                member: Member {
                    guild_id: "unconfigured-guild".to_string(),
                    user: Some(User {
                        id: "user-1".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            },
        )
        .await;

    assert!(client.embeds().is_empty());
    assert!(client.role_adds().is_empty());

    // Configured welcome with unavailable guild name falls back to guild_id.
    guilds
        .upsert(GuildSettings {
            guild_id: "guild-no-name".to_string(),
            welcome_channel_id: "welcome-ch".to_string(),
            welcome_message: "Hello {user} at {server}".to_string(),
            ..Default::default()
        })
        .await
        .expect("guilds.upsert");

    router
        .handle_member_add(
            client.clone(),
            GuildMemberAdd {
                guild_id: "guild-no-name".to_string(),
                member: Member {
                    guild_id: "guild-no-name".to_string(),
                    user: Some(User {
                        id: "user-2".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            },
        )
        .await;

    let embeds = client.embeds();
    assert_eq!(embeds.len(), 1);
    assert!(
        embeds[0].embed.description.contains("guild-no-name"),
        "expected fallback to guild ID in description {:?}",
        embeds[0].embed.description
    );
    assert!(client.role_adds().is_empty());
}

#[tokio::test]
async fn role_toggle_adds_and_removes_role() {
    let (router, _, client) = setup_test_env();

    let interaction = Interaction {
        kind: InteractionType::MessageComponent,
        guild_id: "guild-1".to_string(),
        member: Some(Member {
            user: Some(User {
                id: "user-99".to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        message: Some(Message {
            components: vec![ActionRow {
                components: vec![Component::Button {
                    label: "Role".to_string(),
                    style: kekse_bot::bot::ButtonStyle::Primary,
                    custom_id: "role_toggle:1001".to_string(),
                    url: None,
                    disabled: false,
                }],
            }],
            ..Default::default()
        }),
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: "role_toggle:1001".to_string(),
            component_type: 2,
            ..Default::default()
        }),
        ..Default::default()
    };

    // First click: member lacks role -> add role.
    router
        .handle_interaction(client.clone(), interaction.clone())
        .await;

    let added = client.role_adds();
    assert_eq!(added.len(), 1);
    assert_eq!(added[0].role_id, "1001");
    assert_eq!(added[0].user_id, "user-99");
    let responses = client.responses();
    assert_eq!(responses.len(), 1);
    assert_eq!(
        responses[0].resp.data.as_ref().unwrap().flags,
        EPHEMERAL_FLAG
    );

    // Second click: member has role -> remove role.
    router.handle_interaction(client.clone(), interaction).await;

    let removed = client.role_removes();
    assert_eq!(removed.len(), 1);
    assert_eq!(removed[0].role_id, "1001");
    assert_eq!(removed[0].user_id, "user-99");
    let responses = client.responses();
    assert_eq!(responses.len(), 2);
    assert_eq!(
        responses[1].resp.data.as_ref().unwrap().flags,
        EPHEMERAL_FLAG
    );
}

#[tokio::test]
async fn role_toggle_handles_discord_error_gracefully() {
    let (router, _, client) = setup_test_env();
    client.state.lock().unwrap().role_add_error =
        Some(DiscordError::Api("missing permissions".to_string()));

    let interaction = Interaction {
        kind: InteractionType::MessageComponent,
        guild_id: "guild-1".to_string(),
        member: Some(Member {
            user: Some(User {
                id: "user-99".to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        message: Some(Message {
            components: vec![ActionRow {
                components: vec![Component::Button {
                    label: "Role".to_string(),
                    style: kekse_bot::bot::ButtonStyle::Primary,
                    custom_id: "role_toggle:1001".to_string(),
                    url: None,
                    disabled: false,
                }],
            }],
            ..Default::default()
        }),
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: "role_toggle:1001".to_string(),
            component_type: 2,
            ..Default::default()
        }),
        ..Default::default()
    };

    router.handle_interaction(client.clone(), interaction).await;

    let responses = client.responses();
    assert_eq!(responses.len(), 1);
    let data = responses[0].resp.data.as_ref().unwrap();
    assert_eq!(data.flags, EPHEMERAL_FLAG);
    let lower = data.content.to_lowercase();
    assert!(
        lower.contains("failed") || lower.contains("error"),
        "expected error message in response, got {:?}",
        data.content
    );
}

#[tokio::test]
async fn role_toggle_without_message_is_rejected_fail_closed() {
    let (router, _, client) = setup_test_env();

    let interaction = Interaction {
        kind: InteractionType::MessageComponent,
        guild_id: "guild-1".to_string(),
        member: Some(Member {
            user: Some(User {
                id: "user-99".to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        message: None,
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: "role_toggle:1001".to_string(),
            component_type: 2,
            ..Default::default()
        }),
        ..Default::default()
    };

    router.handle_interaction(client.clone(), interaction).await;

    assert!(
        client.role_adds().is_empty(),
        "must not add role without panel message"
    );
    let responses = client.responses();
    assert_eq!(responses.len(), 1);
    let data = responses[0].resp.data.as_ref().unwrap();
    assert_eq!(data.flags, EPHEMERAL_FLAG);
    assert!(data.content.to_lowercase().contains("no longer valid"));
}

#[tokio::test]
async fn welcome_and_autorole_service_preserve_existing_settings_and_not_registered_as_commands() {
    let (router, guilds, _) = setup_test_env();

    let cmds = router.commands();
    assert!(!cmds.iter().any(|c| c.name == "welcome"));
    assert!(!cmds.iter().any(|c| c.name == "autorole"));
    assert!(cmds.iter().any(|c| c.name == "rolemenu"));

    guilds
        .upsert(GuildSettings {
            guild_id: "guild-1".to_string(),
            modlog_channel_id: "modlog-ch".to_string(),
            ..Default::default()
        })
        .await
        .expect("guilds.upsert");

    let svc = OnboardingService::new(guilds.clone());
    svc.set_welcome("guild-1", "welcome-ch", "Hi {user}!")
        .await
        .expect("set_welcome");
    svc.set_autorole("guild-1", "role-auto")
        .await
        .expect("set_autorole");

    let got = guilds.get("guild-1").await.expect("guilds.get");
    assert_eq!(got.modlog_channel_id, "modlog-ch");
    assert_eq!(got.welcome_channel_id, "welcome-ch");
    assert_eq!(got.welcome_message, "Hi {user}!");
    assert_eq!(got.autorole_id, "role-auto");
}

#[tokio::test]
async fn role_menu_command_splits_rows_and_parses_mentions() {
    let (router, _, client) = setup_test_env();

    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::ApplicationCommand,
                guild_id: "guild-1".to_string(),
                channel_id: "roles-ch".to_string(),
                member: Some(Member {
                    permissions: Permissions::MANAGE_ROLES,
                    user: Some(User {
                        id: "admin-1".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                data: InteractionData::ApplicationCommand(ApplicationCommandData {
                    name: "rolemenu".to_string(),
                    options: vec![
                        CommandOption {
                            name: "title".to_string(),
                            value: CommandOptionValue::String("Pick Roles".to_string()),
                        },
                        CommandOption {
                            name: "roles".to_string(),
                            value: CommandOptionValue::String(
                                "<@&1001>, 1002, 1003, 1004, 1005, <@&1006>, 1002".to_string(),
                            ),
                        },
                    ],
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;

    let complexes = client.complex_messages();
    assert_eq!(complexes.len(), 1);
    let sent = &complexes[0];
    assert_eq!(sent.channel_id, "roles-ch");
    assert_eq!(sent.data.components.len(), 2);
    assert_eq!(sent.data.components[0].components.len(), 5);
    assert_eq!(sent.data.components[1].components.len(), 1);
    match &sent.data.components[1].components[0] {
        Component::Button { custom_id, .. } => assert_eq!(custom_id, "role_toggle:1006"),
        other => panic!("expected button, got {other:?}"),
    }
}

#[tokio::test]
async fn role_menu_applies_guild_theme_and_lists_role_mentions() {
    let (router, guilds, client) = setup_test_env();

    guilds
        .upsert(GuildSettings {
            guild_id: "guild-1".to_string(),
            embed_color: "#ABCDEF".to_string(),
            embed_footer: "Role Footer".to_string(),
            ..Default::default()
        })
        .await
        .expect("guilds.upsert");

    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::ApplicationCommand,
                guild_id: "guild-1".to_string(),
                channel_id: "roles-ch".to_string(),
                member: Some(Member {
                    permissions: Permissions::MANAGE_ROLES,
                    user: Some(User {
                        id: "admin-1".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                data: InteractionData::ApplicationCommand(ApplicationCommandData {
                    name: "rolemenu".to_string(),
                    options: vec![
                        CommandOption {
                            name: "title".to_string(),
                            value: CommandOptionValue::String("Pick Your Roles".to_string()),
                        },
                        CommandOption {
                            name: "roles".to_string(),
                            value: CommandOptionValue::String("<@&1001>, 1002".to_string()),
                        },
                    ],
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;

    let complexes = client.complex_messages();
    assert_eq!(complexes.len(), 1);
    assert_eq!(complexes[0].data.embeds.len(), 1);
    let emb = &complexes[0].data.embeds[0];
    assert_eq!(emb.color, Some(0xABCDEF));
    assert_eq!(
        emb.footer.as_ref().map(|f| f.text.as_str()),
        Some("Role Footer")
    );
    assert!(emb.description.contains("<@&1001>"));
    assert!(emb.description.contains("<@&1002>"));
}

#[tokio::test]
async fn role_menu_and_toggle_reject_unsafe_roles_and_forged_buttons() {
    let (router, _, client) = setup_test_env();

    // Invalid snowflake must be rejected.
    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::ApplicationCommand,
                guild_id: "guild-1".to_string(),
                channel_id: "roles-ch".to_string(),
                member: Some(Member {
                    permissions: Permissions::MANAGE_ROLES,
                    user: Some(User {
                        id: "admin-1".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                data: InteractionData::ApplicationCommand(ApplicationCommandData {
                    name: "rolemenu".to_string(),
                    options: vec![CommandOption {
                        name: "roles".to_string(),
                        value: CommandOptionValue::String("not-a-snowflake".to_string()),
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    assert!(client.complex_messages().is_empty());

    // Dangerous role permissions must be rejected.
    client.state.lock().unwrap().roles.insert(
        ("guild-1".to_string(), "2002".to_string()),
        Ok(RoleInfo {
            id: "2002".to_string(),
            name: "Admin".to_string(),
            position: 1,
            managed: false,
            permissions: Permissions::ADMINISTRATOR,
        }),
    );
    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::ApplicationCommand,
                guild_id: "guild-1".to_string(),
                channel_id: "roles-ch".to_string(),
                member: Some(Member {
                    permissions: Permissions::MANAGE_ROLES,
                    user: Some(User {
                        id: "admin-1".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                data: InteractionData::ApplicationCommand(ApplicationCommandData {
                    name: "rolemenu".to_string(),
                    options: vec![CommandOption {
                        name: "roles".to_string(),
                        value: CommandOptionValue::String("2002".to_string()),
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    assert!(client.complex_messages().is_empty());

    // Forged role_toggle button not present on message must be rejected.
    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::MessageComponent,
                guild_id: "guild-1".to_string(),
                member: Some(Member {
                    user: Some(User {
                        id: "user-99".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                message: Some(Message {
                    components: vec![ActionRow {
                        components: vec![Component::Button {
                            custom_id: "role_toggle:1001".to_string(),
                            label: "Role 1001".to_string(),
                            style: Default::default(),
                            disabled: false,
                            url: None,
                        }],
                    }],
                    ..Default::default()
                }),
                data: InteractionData::MessageComponent(MessageComponentData {
                    custom_id: "role_toggle:9999".to_string(),
                    component_type: 2,
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    assert!(client.role_adds().is_empty());
}
