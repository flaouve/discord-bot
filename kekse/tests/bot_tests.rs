mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::FakeClient;
use kekse_bot::bot::client::DiscordClient;
use kekse_bot::bot::embed::{parse_hex_color, truncate_runes, DEFAULT_EMBED_COLOR};
use kekse_bot::bot::router::{has_permission, Router};
use kekse_bot::bot::serenity_adapter::{to_serenity_command, to_serenity_embed, SerenityAdapter};
use kekse_bot::bot::types::{
    ApplicationCommandData, AttachmentInfo, ChannelMessageInfo, CommandDef, CommandKind,
    CommandOption, CommandOptionValue, Embed, EmbedAuthor, EmbedImage, GuildMemberAdd,
    InstallationContextType, Interaction, InteractionContextType, InteractionData,
    InteractionResponseData, InteractionResponseType, InteractionType, Member,
    MessageComponentData, MessageSend, ModalSubmitData, Permissions, ResolvedUser, User,
    EPHEMERAL_FLAG,
};
use serenity::all::{
    Channel, ChannelId, ChannelType as SerenityChannelType, Guild, GuildChannel, GuildCreateEvent,
    GuildId, ReadyEvent, Role, RoleId,
};
use serenity::cache::{Cache, CacheUpdate};

fn new_command_interaction(name: &str, perms: u64) -> Interaction {
    Interaction {
        id: "int-1".to_string(),
        token: String::new(),
        kind: InteractionType::ApplicationCommand,
        guild_id: "guild-1".to_string(),
        channel_id: "ch-1".to_string(),
        member: Some(Member {
            guild_id: "guild-1".to_string(),
            permissions: perms,
            user: Some(User {
                id: "user-1".to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        user: None,
        message: None,
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            id: "cmd-1".to_string(),
            name: name.to_string(),
            options: Vec::new(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn new_modal_submit_interaction(custom_id: &str) -> Interaction {
    Interaction {
        id: "int-modal-1".to_string(),
        token: String::new(),
        kind: InteractionType::ModalSubmit,
        guild_id: "guild-1".to_string(),
        channel_id: String::new(),
        member: Some(Member {
            user: Some(User {
                id: "user-1".to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        user: None,
        message: None,
        data: InteractionData::ModalSubmit(ModalSubmitData {
            custom_id: custom_id.to_string(),
            components: Vec::new(),
        }),
        ..Default::default()
    }
}

#[tokio::test]
async fn router_dispatches_command_and_checks_permissions() {
    let router = Router::new();
    let client = Arc::new(FakeClient::new("bot-1"));
    let called = Arc::new(AtomicUsize::new(0));

    let called_clone = called.clone();
    router.register_command(
        CommandDef {
            name: "ban".to_string(),
            description: "Ban a user".to_string(),
            ..Default::default()
        },
        Permissions::BAN_MEMBERS,
        move |_client, _interaction| {
            let called = called_clone.clone();
            Box::pin(async move {
                called.fetch_add(1, Ordering::SeqCst);
            })
        },
    );

    router
        .handle_interaction(
            client.clone(),
            new_command_interaction("ban", Permissions::SEND_MESSAGES),
        )
        .await;

    assert_eq!(called.load(Ordering::SeqCst), 0);
    let responses = client.responses();
    assert_eq!(responses.len(), 1);
    assert_eq!(
        responses[0].resp.kind,
        InteractionResponseType::ChannelMessageWithSource
    );
    let data = responses[0].resp.data.as_ref().expect("response data");
    assert_eq!(data.flags, EPHEMERAL_FLAG);
    assert_eq!(
        data.content,
        "You do not have permission to use this command."
    );

    router
        .handle_interaction(
            client.clone(),
            new_command_interaction("ban", Permissions::BAN_MEMBERS),
        )
        .await;
    assert_eq!(called.load(Ordering::SeqCst), 1);

    router
        .handle_interaction(
            client.clone(),
            new_command_interaction("ban", Permissions::ADMINISTRATOR),
        )
        .await;
    assert_eq!(called.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn router_dispatches_component_by_prefix() {
    let router = Router::new();
    let client = Arc::new(FakeClient::new("bot-1"));
    let got_custom_id = Arc::new(Mutex::new(String::new()));

    let got_clone = got_custom_id.clone();
    router.register_component("role_toggle:", move |_client, interaction| {
        let got = got_clone.clone();
        Box::pin(async move {
            if let Some(data) = interaction.message_component_data() {
                *got.lock().unwrap() = data.custom_id.clone();
            }
        })
    });

    let interaction = Interaction {
        id: "int-2".to_string(),
        token: String::new(),
        kind: InteractionType::MessageComponent,
        guild_id: "guild-1".to_string(),
        channel_id: String::new(),
        member: Some(Member {
            user: Some(User {
                id: "user-2".to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        user: None,
        message: None,
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: "role_toggle:123".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    };

    router.handle_interaction(client, interaction).await;
    assert_eq!(*got_custom_id.lock().unwrap(), "role_toggle:123");
}

#[tokio::test]
async fn router_commands_and_member_add() {
    let router = Router::new();
    let client = Arc::new(FakeClient::new("bot-1"));

    router.register_command(
        CommandDef {
            name: "ban".to_string(),
            description: "Ban".to_string(),
            ..Default::default()
        },
        Permissions::BAN_MEMBERS,
        |_, _| Box::pin(async {}),
    );
    router.register_command(
        CommandDef {
            name: "kick".to_string(),
            description: "Kick".to_string(),
            ..Default::default()
        },
        Permissions::KICK_MEMBERS,
        |_, _| Box::pin(async {}),
    );

    let cmds = router.commands();
    assert_eq!(cmds.len(), 2);
    assert_eq!(cmds[0].name, "ban");
    assert_eq!(cmds[1].name, "kick");

    let joined_user_id = Arc::new(Mutex::new(String::new()));
    let joined_clone = joined_user_id.clone();
    router.register_member_add(move |_client, ev| {
        let joined = joined_clone.clone();
        Box::pin(async move {
            if let Some(u) = &ev.member.user {
                *joined.lock().unwrap() = u.id.clone();
            }
        })
    });

    router
        .handle_member_add(
            client.clone(),
            GuildMemberAdd {
                guild_id: "guild-1".to_string(),
                member: Member {
                    guild_id: "guild-1".to_string(),
                    user: Some(User {
                        id: "new-user".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            },
        )
        .await;

    assert_eq!(*joined_user_id.lock().unwrap(), "new-user");

    router
        .handle_interaction(client, new_command_interaction("does_not_exist", 0))
        .await;
}

#[test]
fn test_has_permission() {
    assert!(!has_permission(None, Permissions::BAN_MEMBERS));
    let m1 = Member {
        permissions: Permissions::KICK_MEMBERS,
        ..Default::default()
    };
    assert!(!has_permission(Some(&m1), Permissions::BAN_MEMBERS));
    let m2 = Member {
        permissions: Permissions::BAN_MEMBERS,
        ..Default::default()
    };
    assert!(has_permission(Some(&m2), Permissions::BAN_MEMBERS));
    let m3 = Member {
        permissions: Permissions::ADMINISTRATOR,
        ..Default::default()
    };
    assert!(has_permission(Some(&m3), Permissions::BAN_MEMBERS));
}

#[tokio::test]
async fn session_adapter_state_and_nil_guards() {
    let empty_adapter = SerenityAdapter::empty();
    assert_eq!(empty_adapter.bot_user_id(), "");
    assert_eq!(empty_adapter.guild_name("g-1"), "");
    assert_eq!(empty_adapter.channel_name("ch-1"), "");
    assert_eq!(empty_adapter.role_name("g-1", "r-1"), "");

    assert!(empty_adapter
        .interaction_respond(
            &Interaction::default(),
            kekse_bot::bot::types::InteractionResponse {
                kind: InteractionResponseType::ChannelMessageWithSource,
                data: None,
            }
        )
        .await
        .is_err());
    assert!(empty_adapter
        .channel_message_send("ch-1", "hello")
        .await
        .is_err());
    assert!(empty_adapter.guild_ban_delete("g-1", "u-1").await.is_err());
    assert!(empty_adapter
        .member_has_role("g-1", "u-1", "r-1")
        .await
        .is_err());

    let cache = Arc::new(Cache::default());
    let mut guild = Guild::default();
    guild.id = GuildId::new(42);
    guild.name = "Kekse Server".to_string();

    let mut ch = GuildChannel::default();
    ch.id = ChannelId::new(142);
    ch.guild_id = GuildId::new(42);
    ch.name = "mod-log".to_string();
    ch.kind = SerenityChannelType::Text;
    guild.channels.insert(ch.id, ch);

    let mut role = Role::default();
    role.id = RoleId::new(242);
    role.guild_id = GuildId::new(42);
    role.name = "Moderator".to_string();
    guild.roles.insert(role.id, role);

    let mut guild_ev: GuildCreateEvent =
        serde_json::from_value(serde_json::to_value(&guild).expect("serialize guild"))
            .expect("deserialize GuildCreateEvent");
    guild_ev.update(&cache);

    let mut ready_ev: ReadyEvent = serde_json::from_value(serde_json::json!({
        "v": 10,
        "user": {
            "id": "99",
            "username": "kekse",
            "discriminator": "0",
            "bot": true
        },
        "guilds": [],
        "session_id": "s",
        "resume_gateway_url": "wss://example.com",
        "application": {
            "id": "99",
            "flags": 0
        }
    }))
    .expect("deserialize ReadyEvent");
    ready_ev.update(&cache);

    let adapter = SerenityAdapter::from_cache(cache);
    assert_eq!(adapter.bot_user_id(), "99");
    assert_eq!(adapter.guild_name("42"), "Kekse Server");
    assert_eq!(adapter.guild_name("999"), "");
    assert_eq!(adapter.channel_name("142"), "mod-log");
    assert_eq!(adapter.channel_name("999"), "");
    assert_eq!(adapter.channel_name(""), "");
    assert_eq!(adapter.role_name("42", "242"), "Moderator");
    assert_eq!(adapter.role_name("42", "999"), "");
    assert_eq!(adapter.role_name("", "242"), "");

    // Verify Channel::Guild compatibility isn't unused
    let _ = std::mem::size_of::<Channel>();
}

#[tokio::test]
async fn router_dispatches_autocomplete() {
    let router = Router::new();
    let client = Arc::new(FakeClient::new("bot-1"));
    let got_name = Arc::new(Mutex::new(String::new()));
    let calls = Arc::new(AtomicUsize::new(0));

    let got_clone = got_name.clone();
    let calls_clone = calls.clone();
    router.register_autocomplete("settings", move |_client, interaction| {
        let got = got_clone.clone();
        let calls = calls_clone.clone();
        Box::pin(async move {
            calls.fetch_add(1, Ordering::SeqCst);
            if let Some(data) = interaction.application_command_data() {
                *got.lock().unwrap() = data.name.clone();
            }
        })
    });

    router.register_autocomplete("", |_, _| Box::pin(async {}));

    let make_ac = |name: &str| Interaction {
        id: "int-ac-1".to_string(),
        token: String::new(),
        kind: InteractionType::Autocomplete,
        guild_id: "guild-1".to_string(),
        channel_id: String::new(),
        member: Some(Member {
            user: Some(User {
                id: "user-1".to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        user: None,
        message: None,
        data: InteractionData::Autocomplete(ApplicationCommandData {
            id: "cmd-ac-1".to_string(),
            name: name.to_string(),
            options: Vec::new(),
            ..Default::default()
        }),
        ..Default::default()
    };

    router
        .handle_interaction(client.clone(), make_ac("settings"))
        .await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(*got_name.lock().unwrap(), "settings");

    router
        .handle_interaction(client.clone(), make_ac("unknown"))
        .await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(client.responses().is_empty());
}

#[tokio::test]
async fn router_nil_interaction_data_guards() {
    let router = Router::new();
    let client = Arc::new(FakeClient::new("bot-1"));

    for kind in [
        InteractionType::ApplicationCommand,
        InteractionType::MessageComponent,
        InteractionType::Autocomplete,
        InteractionType::ModalSubmit,
    ] {
        router
            .handle_interaction(
                client.clone(),
                Interaction {
                    id: "int-nil-data".to_string(),
                    kind,
                    data: InteractionData::None,
                    ..Default::default()
                },
            )
            .await;
    }
    assert!(client.responses().is_empty());
}

#[tokio::test]
async fn router_dispatches_modal_submit_by_prefix() {
    let router = Router::new();
    let client = Arc::new(FakeClient::new("bot-1"));
    let got_custom_id = Arc::new(Mutex::new(String::new()));
    let calls = Arc::new(AtomicUsize::new(0));

    let got_clone = got_custom_id.clone();
    let calls_clone = calls.clone();
    router.register_modal("settings_modal:", move |_client, interaction| {
        let got = got_clone.clone();
        let calls = calls_clone.clone();
        Box::pin(async move {
            calls.fetch_add(1, Ordering::SeqCst);
            if let Some(data) = interaction.modal_submit_data() {
                *got.lock().unwrap() = data.custom_id.clone();
            }
        })
    });

    router.register_modal("", |_, _| Box::pin(async {}));

    router
        .handle_interaction(
            client.clone(),
            new_modal_submit_interaction("settings_modal:theme"),
        )
        .await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(*got_custom_id.lock().unwrap(), "settings_modal:theme");

    let replaced_calls = Arc::new(AtomicUsize::new(0));
    let replaced_clone = replaced_calls.clone();
    router.register_modal("settings_modal:", move |_client, _interaction| {
        let replaced = replaced_clone.clone();
        Box::pin(async move {
            replaced.fetch_add(1, Ordering::SeqCst);
        })
    });
    router
        .handle_interaction(client, new_modal_submit_interaction("settings_modal:theme"))
        .await;
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(replaced_calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn router_ignores_unknown_modal_submit() {
    let router = Router::new();
    let client = Arc::new(FakeClient::new("bot-1"));
    let calls = Arc::new(AtomicUsize::new(0));

    let calls_clone = calls.clone();
    router.register_modal("settings_modal:", move |_, _| {
        let calls = calls_clone.clone();
        Box::pin(async move {
            calls.fetch_add(1, Ordering::SeqCst);
        })
    });

    router
        .handle_interaction(
            client.clone(),
            new_modal_submit_interaction("unknown_modal:foo"),
        )
        .await;
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    let responses = client.responses();
    assert_eq!(responses.len(), 1);
    assert_eq!(
        responses[0].resp.kind,
        InteractionResponseType::ChannelMessageWithSource
    );
    let data = responses[0].resp.data.as_ref().expect("data");
    assert_eq!(data.flags, EPHEMERAL_FLAG);
    assert_eq!(data.content, "Unknown modal.");
}

#[tokio::test]
async fn router_enforces_guild_only_and_panic_recovery_and_embed_helpers() {
    let router = Router::new();
    let client = Arc::new(FakeClient::new(""));
    let ban_calls = Arc::new(AtomicUsize::new(0));

    let ban_clone = ban_calls.clone();
    router.register_command(
        CommandDef {
            name: "ban".to_string(),
            ..Default::default()
        },
        Permissions::BAN_MEMBERS,
        move |_, _| {
            let ban_calls = ban_clone.clone();
            Box::pin(async move {
                ban_calls.fetch_add(1, Ordering::SeqCst);
            })
        },
    );
    router.register_command(
        CommandDef {
            name: "help".to_string(),
            ..Default::default()
        },
        0,
        |_, _| Box::pin(async {}),
    );
    router.register_command(
        CommandDef {
            name: "panic".to_string(),
            ..Default::default()
        },
        0,
        |_, _| {
            Box::pin(async {
                panic!("boom");
            })
        },
    );

    for cmd in router.commands() {
        if cmd.name == "ban" {
            assert_eq!(cmd.dm_permission, Some(false));
        }
        if cmd.name == "help" {
            assert_ne!(cmd.dm_permission, Some(false));
        }
    }

    let dm_int = Interaction {
        kind: InteractionType::ApplicationCommand,
        user: Some(User {
            id: "u-1".to_string(),
            ..Default::default()
        }),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: "ban".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    };
    router.handle_interaction(client.clone(), dm_int).await;
    assert_eq!(ban_calls.load(Ordering::SeqCst), 0);
    let responses = client.responses();
    assert_eq!(responses.len(), 1);
    assert!(responses[0]
        .resp
        .data
        .as_ref()
        .unwrap()
        .content
        .contains("inside a server"));

    // Panic recovery must prevent crash.
    router
        .handle_interaction(client, new_command_interaction("panic", 0))
        .await;

    // Strict hex check and UTF-8 rune-safe truncation.
    assert!(parse_hex_color("+12345", DEFAULT_EMBED_COLOR).is_err());
    assert_eq!(truncate_runes("şğıöçü", 5), "şğ...");
}

#[tokio::test]
async fn bot_core_multi_context_embed_media_context_menu_and_fake_client() {
    // 1. Embed image + author serialization
    let embed = Embed {
        title: "Fun Card".to_string(),
        author: Some(EmbedAuthor {
            name: "Kekse".to_string(),
            icon_url: "https://cdn.discordapp.com/embed/avatars/0.png".to_string(),
        }),
        image: Some(EmbedImage {
            url: "attachment://card.png".to_string(),
        }),
        ..Default::default()
    };
    let embed_json = serde_json::to_value(to_serenity_embed(embed)).expect("serialize embed");
    assert_eq!(embed_json["image"]["url"], "attachment://card.png");
    assert_eq!(embed_json["author"]["name"], "Kekse");
    assert_eq!(
        embed_json["author"]["icon_url"],
        "https://cdn.discordapp.com/embed/avatars/0.png"
    );

    // 2. Message context menu omits description and includes contexts + integration_types
    let ctx_cmd = CommandDef {
        name: "Quote Message".to_string(),
        description: "must be omitted".to_string(),
        kind: CommandKind::Message,
        contexts: Some(vec![
            InteractionContextType::Guild,
            InteractionContextType::BotDm,
            InteractionContextType::PrivateChannel,
        ]),
        integration_types: Some(vec![
            InstallationContextType::Guild,
            InstallationContextType::User,
        ]),
        ..Default::default()
    };
    let cmd_json = serde_json::to_value(to_serenity_command(&ctx_cmd)).expect("serialize cmd");
    assert_eq!(cmd_json["type"], 3);
    assert!(
        cmd_json.get("description").is_none(),
        "Message context menu must not serialize description, got {cmd_json}"
    );
    assert_eq!(cmd_json["contexts"], serde_json::json!([0, 1, 2]));
    assert_eq!(cmd_json["integration_types"], serde_json::json!([0, 1]));

    // 3. Router permits BotDm / PrivateChannel commands and guild_only=false components/modals
    let router = Router::new();
    let client = Arc::new(FakeClient::new("bot-1"));
    let hit_cmd = Arc::new(AtomicUsize::new(0));
    let hit_comp = Arc::new(AtomicUsize::new(0));
    let hit_modal = Arc::new(AtomicUsize::new(0));

    let hc = hit_cmd.clone();
    router.register_command(
        CommandDef {
            name: "coin".to_string(),
            description: "Flip a coin".to_string(),
            contexts: Some(vec![
                InteractionContextType::Guild,
                InteractionContextType::BotDm,
                InteractionContextType::PrivateChannel,
            ]),
            integration_types: Some(vec![
                InstallationContextType::Guild,
                InstallationContextType::User,
            ]),
            ..Default::default()
        },
        0,
        move |_, _| {
            let hc = hc.clone();
            Box::pin(async move {
                hc.fetch_add(1, Ordering::SeqCst);
            })
        },
    );
    let hcomp = hit_comp.clone();
    router.register_component_with_perm("fun_coin:", 0, false, move |_, _| {
        let hcomp = hcomp.clone();
        Box::pin(async move {
            hcomp.fetch_add(1, Ordering::SeqCst);
        })
    });
    let hm = hit_modal.clone();
    router.register_modal_with_perm("fun_guess_modal:", 0, false, move |_, _| {
        let hm = hm.clone();
        Box::pin(async move {
            hm.fetch_add(1, Ordering::SeqCst);
        })
    });

    let group_dm_cmd = Interaction {
        kind: InteractionType::ApplicationCommand,
        guild_id: String::new(),
        member: None,
        user: Some(User {
            id: "u-dm".to_string(),
            avatar_url: "https://cdn.discordapp.com/embed/avatars/1.png".to_string(),
            ..Default::default()
        }),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: "coin".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    };
    router
        .handle_interaction(client.clone(), group_dm_cmd.clone())
        .await;
    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::MessageComponent,
                guild_id: String::new(),
                member: None,
                data: InteractionData::MessageComponent(MessageComponentData {
                    custom_id: "fun_coin:flip".to_string(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::ModalSubmit,
                guild_id: String::new(),
                member: None,
                data: InteractionData::ModalSubmit(ModalSubmitData {
                    custom_id: "fun_guess_modal:1".to_string(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    assert_eq!(hit_cmd.load(Ordering::SeqCst), 1);
    assert_eq!(hit_comp.load(Ordering::SeqCst), 1);
    assert_eq!(hit_modal.load(Ordering::SeqCst), 1);

    // 4. ApplicationCommandData resolved maps + subcommand helpers
    let mut cmd_data = ApplicationCommandData {
        target_id: Some("msg-1".to_string()),
        options: vec![CommandOption {
            name: "hug".to_string(),
            value: CommandOptionValue::SubCommand(vec![
                CommandOption {
                    name: "user".to_string(),
                    value: CommandOptionValue::User("u-2".to_string()),
                },
                CommandOption {
                    name: "note".to_string(),
                    value: CommandOptionValue::String("tight".to_string()),
                },
                CommandOption {
                    name: "count".to_string(),
                    value: CommandOptionValue::Integer(3),
                },
                CommandOption {
                    name: "public".to_string(),
                    value: CommandOptionValue::Boolean(true),
                },
            ]),
        }],
        ..Default::default()
    };
    cmd_data.resolved_users.insert(
        "u-2".to_string(),
        ResolvedUser {
            id: "u-2".to_string(),
            username: "bob".to_string(),
            ..Default::default()
        },
    );
    cmd_data.resolved_attachments.insert(
        "att-1".to_string(),
        AttachmentInfo {
            id: "att-1".to_string(),
            filename: "pic.png".to_string(),
            url: "https://cdn.discordapp.com/pic.png".to_string(),
            ..Default::default()
        },
    );
    cmd_data.resolved_messages.insert(
        "msg-1".to_string(),
        ChannelMessageInfo {
            id: "msg-1".to_string(),
            content: "hello quote".to_string(),
            ..Default::default()
        },
    );
    let (sub, opts) = cmd_data.subcommand().expect("subcommand");
    assert_eq!(sub, "hug");
    assert_eq!(
        ApplicationCommandData::get_sub_user_id(opts, "user"),
        Some("u-2")
    );
    assert_eq!(
        ApplicationCommandData::get_sub_string(opts, "note"),
        Some("tight")
    );
    assert_eq!(ApplicationCommandData::get_sub_int(opts, "count"), Some(3));
    assert_eq!(
        ApplicationCommandData::get_sub_bool(opts, "public"),
        Some(true)
    );
    assert_eq!(cmd_data.get_resolved_user("u-2").unwrap().username, "bob");
    assert_eq!(
        cmd_data.get_resolved_attachment("att-1").unwrap().filename,
        "pic.png"
    );
    assert_eq!(
        cmd_data.get_target_message().unwrap().content,
        "hello quote"
    );

    // 5. FakeClient records complex edits, followups, message edits, and threads
    client
        .interaction_response_edit_complex(
            &group_dm_cmd,
            InteractionResponseData {
                content: "edited".to_string(),
                files: vec![("card.png".to_string(), vec![1, 2, 3])],
                ..Default::default()
            },
        )
        .await
        .unwrap();
    client
        .followup_message_create_complex(
            &group_dm_cmd,
            InteractionResponseData {
                content: "followup".to_string(),
                ..Default::default()
            },
        )
        .await
        .unwrap();
    let mid = client
        .channel_message_send_returning_id("ch-1", MessageSend::default())
        .await
        .unwrap();
    assert!(!mid.is_empty());
    let tid = client
        .thread_create_from_message("ch-1", &mid, "Replies")
        .await
        .unwrap();
    assert!(!tid.is_empty());
    assert_eq!(client.complex_edits().len(), 1);
    assert_eq!(client.complex_edits()[0].data.files[0].0, "card.png");
    assert_eq!(client.complex_followups().len(), 1);
    assert_eq!(client.created_threads().len(), 1);
}
