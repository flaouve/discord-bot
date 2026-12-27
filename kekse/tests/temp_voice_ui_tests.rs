mod common;

use std::sync::Arc;

use kekse_bot::bot::types::{
    ApplicationCommandData, CommandOption, CommandOptionValue, Component, Interaction,
    InteractionData, InteractionResponseType, InteractionType, Member, MessageComponentData,
    ModalInputValue, ModalSubmitData, Permissions, SelectMenuKind, User, EPHEMERAL_FLAG,
};
use kekse_bot::bot::Router;
use kekse_bot::i18n::Locale;
use kekse_bot::store::{GuildRepo, TempVoiceChannel, TempVoiceRepo, TempVoiceSettings};
use kekse_bot::tempvoice::{
    register, TempVoiceService, TEMPVOICE_MODAL_PREFIX, TEMPVOICE_UI_PREFIX,
};

use common::{open_memory_db, FakeClient};

const GUILD_ID: &str = "100";
const CREATOR_ID: &str = "200";
const CATEGORY_ID: &str = "300";
const INTERFACE_ID: &str = "350";
const ROOM_ID: &str = "400";
const OWNER_ID: &str = "500";
const OTHER_ID: &str = "600";
const ADMIN_ID: &str = "700";

async fn setup_ui() -> (
    Arc<TempVoiceService>,
    Arc<TempVoiceRepo>,
    Arc<Router>,
    Arc<FakeClient>,
) {
    let db = open_memory_db();
    let repo = Arc::new(TempVoiceRepo::new(db.clone()));
    let guilds = Arc::new(GuildRepo::new(db));
    let router = Arc::new(Router::new());
    let client = Arc::new(FakeClient::new("999"));

    let svc = register(
        &router,
        Arc::clone(&repo),
        Arc::clone(&guilds),
        None,
        0x5865F2,
    );

    let mut settings = TempVoiceSettings::default_for(GUILD_ID);
    settings.enabled = true;
    settings.creator_channel_id = CREATOR_ID.to_string();
    settings.category_id = CATEGORY_ID.to_string();
    settings.interface_channel_id = INTERFACE_ID.to_string();
    settings.default_user_limit = 6;
    settings.default_bitrate_kbps = 64;
    repo.upsert_settings(&settings).await.unwrap();

    // Seed an active temp room with OWNER_ID inside.
    let room = TempVoiceChannel {
        channel_id: ROOM_ID.to_string(),
        guild_id: GUILD_ID.to_string(),
        owner_id: OWNER_ID.to_string(),
        locked: false,
        hidden: false,
        user_limit: 6,
        bitrate_kbps: 64,
        created_at_ms: 1_700_000_000_000,
    };
    repo.create_channel(&room).await.unwrap();
    client.state.lock().unwrap().voice_states.insert(
        (GUILD_ID.to_string(), OWNER_ID.to_string()),
        ROOM_ID.to_string(),
    );

    (svc, repo, router, client)
}

fn make_member(user_id: &str, perms: u64) -> Member {
    Member {
        guild_id: GUILD_ID.to_string(),
        user: Some(User {
            id: user_id.to_string(),
            username: format!("user_{user_id}"),
            ..Default::default()
        }),
        permissions: perms,
        ..Default::default()
    }
}

fn make_component_interaction(
    user_id: &str,
    perms: u64,
    custom_id: &str,
    values: Vec<String>,
) -> Interaction {
    Interaction {
        id: "int-1".to_string(),
        token: "tok-1".to_string(),
        kind: InteractionType::MessageComponent,
        guild_id: GUILD_ID.to_string(),
        channel_id: INTERFACE_ID.to_string(),
        locale: "en-US".to_string(),
        member: Some(make_member(user_id, perms)),
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: custom_id.to_string(),
            values,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn make_modal_interaction(
    user_id: &str,
    perms: u64,
    custom_id: &str,
    fields: Vec<(&str, &str)>,
) -> Interaction {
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
        id: "int-m".to_string(),
        token: "tok-m".to_string(),
        kind: InteractionType::ModalSubmit,
        guild_id: GUILD_ID.to_string(),
        channel_id: INTERFACE_ID.to_string(),
        locale: "en-US".to_string(),
        member: Some(make_member(user_id, perms)),
        data: InteractionData::ModalSubmit(ModalSubmitData {
            custom_id: custom_id.to_string(),
            components,
        }),
        ..Default::default()
    }
}

fn make_cmd_interaction(
    user_id: &str,
    perms: u64,
    subcommand: &str,
    sub_opts: Vec<CommandOption>,
) -> Interaction {
    Interaction {
        id: "int-c".to_string(),
        token: "tok-c".to_string(),
        kind: InteractionType::ApplicationCommand,
        guild_id: GUILD_ID.to_string(),
        channel_id: INTERFACE_ID.to_string(),
        locale: "en-US".to_string(),
        member: Some(make_member(user_id, perms)),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: "tempvoice".to_string(),
            options: vec![CommandOption {
                name: subcommand.to_string(),
                value: CommandOptionValue::SubCommand(sub_opts),
            }],
            ..Default::default()
        }),
        ..Default::default()
    }
}

#[tokio::test]
async fn control_panel_layout_and_localization() {
    let (svc, _, _, _) = setup_ui().await;

    let msg_en = svc.build_control_panel_message(GUILD_ID, Locale::En).await;
    assert_eq!(msg_en.embeds.len(), 1);
    assert_eq!(msg_en.embeds[0].title, "TempVoice");
    assert_eq!(msg_en.embeds[0].color, Some(0x5865F2));
    assert_eq!(msg_en.components.len(), 4);

    let row1_ids: Vec<&str> = msg_en.components[0]
        .components
        .iter()
        .filter_map(|c| match c {
            Component::Button { custom_id, .. } => Some(custom_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        row1_ids,
        vec![
            "tv_ui:rename",
            "tv_ui:limit",
            "tv_ui:bitrate",
            "tv_ui:lock",
            "tv_ui:hide"
        ]
    );

    let row2_ids: Vec<&str> = msg_en.components[1]
        .components
        .iter()
        .filter_map(|c| match c {
            Component::Button { custom_id, .. } => Some(custom_id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        row2_ids,
        vec![
            "tv_ui:claim",
            "tv_ui:kick",
            "tv_ui:transfer",
            "tv_ui:delete"
        ]
    );

    match &msg_en.components[2].components[0] {
        Component::SelectMenu {
            kind, custom_id, ..
        } => {
            assert_eq!(*kind, SelectMenuKind::User);
            assert_eq!(custom_id, "tv_ui:permit");
        }
        other => panic!("expected user select for row 3, got {other:?}"),
    }

    match &msg_en.components[3].components[0] {
        Component::SelectMenu {
            kind, custom_id, ..
        } => {
            assert_eq!(*kind, SelectMenuKind::User);
            assert_eq!(custom_id, "tv_ui:reject");
        }
        other => panic!("expected user select for row 4, got {other:?}"),
    }

    let msg_tr = svc.build_control_panel_message(GUILD_ID, Locale::Tr).await;
    let msg_de = svc.build_control_panel_message(GUILD_ID, Locale::De).await;
    assert_ne!(msg_en.embeds[0].description, msg_tr.embeds[0].description);
    assert_ne!(msg_en.embeds[0].description, msg_de.embeds[0].description);
    assert_ne!(msg_tr.embeds[0].description, msg_de.embeds[0].description);
}

#[tokio::test]
async fn buttons_open_expected_modals() {
    let (_svc, _, router, client) = setup_ui().await;

    for (btn, expected_modal) in [
        ("tv_ui:rename", "tv_modal:rename"),
        ("tv_ui:limit", "tv_modal:limit"),
        ("tv_ui:bitrate", "tv_modal:bitrate"),
    ] {
        let int = make_component_interaction(OWNER_ID, 0, btn, vec![]);
        router
            .handle_interaction(Arc::clone(&client) as _, int)
            .await;

        let resp = client
            .state
            .lock()
            .unwrap()
            .responses
            .last()
            .unwrap()
            .resp
            .clone();
        assert_eq!(resp.kind, InteractionResponseType::Modal);
        let data = resp.data.as_ref().unwrap();
        assert_eq!(data.custom_id, expected_modal);
    }
}

#[tokio::test]
async fn modal_submits_update_room_and_block_non_owner() {
    let (_svc, repo, router, client) = setup_ui().await;

    // Non-owner rename is rejected without API mutation
    client.state.lock().unwrap().voice_states.insert(
        (GUILD_ID.to_string(), OTHER_ID.to_string()),
        ROOM_ID.to_string(),
    );

    let bad = make_modal_interaction(
        OTHER_ID,
        0,
        &format!("{TEMPVOICE_MODAL_PREFIX}rename"),
        vec![("name", "Hacked")],
    );
    router
        .handle_interaction(Arc::clone(&client) as _, bad)
        .await;
    assert!(client.channel_edits().is_empty());
    let resp_data = client
        .state
        .lock()
        .unwrap()
        .responses
        .last()
        .unwrap()
        .resp
        .data
        .clone()
        .unwrap();
    assert_eq!(resp_data.flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);

    // Owner rename succeeds
    let rename = make_modal_interaction(
        OWNER_ID,
        0,
        &format!("{TEMPVOICE_MODAL_PREFIX}rename"),
        vec![("name", "Chill Spot")],
    );
    router
        .handle_interaction(Arc::clone(&client) as _, rename)
        .await;
    assert_eq!(
        client.channel_edits().last().unwrap().name.as_deref(),
        Some("Chill Spot")
    );

    // Owner limit succeeds
    let limit = make_modal_interaction(
        OWNER_ID,
        0,
        &format!("{TEMPVOICE_MODAL_PREFIX}limit"),
        vec![("limit", "12")],
    );
    router
        .handle_interaction(Arc::clone(&client) as _, limit)
        .await;
    assert_eq!(
        repo.get_channel(GUILD_ID, ROOM_ID)
            .await
            .unwrap()
            .unwrap()
            .user_limit,
        12
    );

    // Owner bitrate succeeds
    let bitrate = make_modal_interaction(
        OWNER_ID,
        0,
        &format!("{TEMPVOICE_MODAL_PREFIX}bitrate"),
        vec![("bitrate", "80")],
    );
    router
        .handle_interaction(Arc::clone(&client) as _, bitrate)
        .await;
    assert_eq!(
        repo.get_channel(GUILD_ID, ROOM_ID)
            .await
            .unwrap()
            .unwrap()
            .bitrate_kbps,
        80
    );
}

#[tokio::test]
async fn component_toggles_selects_claim_and_delete_work_end_to_end() {
    let (_svc, repo, router, client) = setup_ui().await;

    // Lock toggle
    router
        .handle_interaction(
            Arc::clone(&client) as _,
            make_component_interaction(OWNER_ID, 0, &format!("{TEMPVOICE_UI_PREFIX}lock"), vec![]),
        )
        .await;
    assert!(
        repo.get_channel(GUILD_ID, ROOM_ID)
            .await
            .unwrap()
            .unwrap()
            .locked
    );

    // Hide toggle
    router
        .handle_interaction(
            Arc::clone(&client) as _,
            make_component_interaction(OWNER_ID, 0, &format!("{TEMPVOICE_UI_PREFIX}hide"), vec![]),
        )
        .await;
    assert!(
        repo.get_channel(GUILD_ID, ROOM_ID)
            .await
            .unwrap()
            .unwrap()
            .hidden
    );

    // Permit user
    router
        .handle_interaction(
            Arc::clone(&client) as _,
            make_component_interaction(
                OWNER_ID,
                0,
                &format!("{TEMPVOICE_UI_PREFIX}permit"),
                vec![OTHER_ID.to_string()],
            ),
        )
        .await;
    assert!(client
        .overwrite_sets()
        .iter()
        .any(|ow| ow.channel_id == ROOM_ID
            && ow.overwrite.id == OTHER_ID
            && ow.overwrite.allow != 0));

    // Reject user (also disconnects if inside)
    client.state.lock().unwrap().voice_states.insert(
        (GUILD_ID.to_string(), OTHER_ID.to_string()),
        ROOM_ID.to_string(),
    );
    router
        .handle_interaction(
            Arc::clone(&client) as _,
            make_component_interaction(
                OWNER_ID,
                0,
                &format!("{TEMPVOICE_UI_PREFIX}reject"),
                vec![OTHER_ID.to_string()],
            ),
        )
        .await;
    assert!(client
        .member_moves()
        .iter()
        .any(|m| m.user_id == OTHER_ID && m.channel_id.is_none()));

    // Kick picker returns ephemeral user select
    router
        .handle_interaction(
            Arc::clone(&client) as _,
            make_component_interaction(OWNER_ID, 0, &format!("{TEMPVOICE_UI_PREFIX}kick"), vec![]),
        )
        .await;
    let kick_picker = client
        .state
        .lock()
        .unwrap()
        .responses
        .last()
        .unwrap()
        .resp
        .data
        .clone()
        .unwrap();
    assert_eq!(kick_picker.flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);
    assert!(matches!(
        &kick_picker.components[0].components[0],
        Component::SelectMenu { custom_id, .. } if custom_id == "tv_ui:kick_sel"
    ));

    // Kick selected user
    client.state.lock().unwrap().voice_states.insert(
        (GUILD_ID.to_string(), OTHER_ID.to_string()),
        ROOM_ID.to_string(),
    );
    router
        .handle_interaction(
            Arc::clone(&client) as _,
            make_component_interaction(
                OWNER_ID,
                0,
                &format!("{TEMPVOICE_UI_PREFIX}kick_sel"),
                vec![OTHER_ID.to_string()],
            ),
        )
        .await;

    // Transfer selected user
    router
        .handle_interaction(
            Arc::clone(&client) as _,
            make_component_interaction(
                OWNER_ID,
                0,
                &format!("{TEMPVOICE_UI_PREFIX}transfer_sel"),
                vec![OTHER_ID.to_string()],
            ),
        )
        .await;
    assert_eq!(
        repo.get_channel(GUILD_ID, ROOM_ID)
            .await
            .unwrap()
            .unwrap()
            .owner_id,
        OTHER_ID
    );

    // Owner leaves -> previous owner claims room back
    client
        .state
        .lock()
        .unwrap()
        .voice_states
        .remove(&(GUILD_ID.to_string(), OTHER_ID.to_string()));
    router
        .handle_interaction(
            Arc::clone(&client) as _,
            make_component_interaction(OWNER_ID, 0, &format!("{TEMPVOICE_UI_PREFIX}claim"), vec![]),
        )
        .await;
    assert_eq!(
        repo.get_channel(GUILD_ID, ROOM_ID)
            .await
            .unwrap()
            .unwrap()
            .owner_id,
        OWNER_ID
    );

    // Delete room
    router
        .handle_interaction(
            Arc::clone(&client) as _,
            make_component_interaction(
                OWNER_ID,
                0,
                &format!("{TEMPVOICE_UI_PREFIX}delete"),
                vec![],
            ),
        )
        .await;
    assert!(repo.get_channel(GUILD_ID, ROOM_ID).await.unwrap().is_none());
}

#[tokio::test]
async fn admin_subcommands_enforce_manage_guild_and_manage_panel() {
    let (_svc, repo, router, client) = setup_ui().await;

    // Normal user denied setup/panel/status/disable
    for sub in ["setup", "panel", "status", "disable"] {
        let opts = if sub == "setup" {
            vec![CommandOption {
                name: "creator".to_string(),
                value: CommandOptionValue::Channel("901".to_string()),
            }]
        } else {
            vec![]
        };
        router
            .handle_interaction(
                Arc::clone(&client) as _,
                make_cmd_interaction(OWNER_ID, 0, sub, opts),
            )
            .await;
        let data = client
            .state
            .lock()
            .unwrap()
            .responses
            .last()
            .unwrap()
            .resp
            .data
            .clone()
            .unwrap();
        assert_eq!(data.flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);
        assert!(data.content.to_lowercase().contains("manage server"));
    }

    // Admin setup succeeds
    {
        let mut st = client.state.lock().unwrap();
        let entry = st.channels.entry(GUILD_ID.to_string()).or_default();
        for (id, kind) in [
            ("901", kekse_bot::bot::ChannelType::GuildVoice),
            ("902", kekse_bot::bot::ChannelType::GuildCategory),
            ("903", kekse_bot::bot::ChannelType::GuildText),
        ] {
            entry.push(kekse_bot::bot::ChannelInfo {
                id: id.to_string(),
                guild_id: GUILD_ID.to_string(),
                name: format!("ch-{id}"),
                kind,
                ..Default::default()
            });
        }
    }
    router
        .handle_interaction(
            Arc::clone(&client) as _,
            make_cmd_interaction(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                "setup",
                vec![
                    CommandOption {
                        name: "creator".to_string(),
                        value: CommandOptionValue::Channel("901".to_string()),
                    },
                    CommandOption {
                        name: "category".to_string(),
                        value: CommandOptionValue::Channel("902".to_string()),
                    },
                    CommandOption {
                        name: "interface".to_string(),
                        value: CommandOptionValue::Channel("903".to_string()),
                    },
                    CommandOption {
                        name: "limit".to_string(),
                        value: CommandOptionValue::Integer(8),
                    },
                    CommandOption {
                        name: "bitrate".to_string(),
                        value: CommandOptionValue::Integer(96),
                    },
                ],
            ),
        )
        .await;
    let s = repo.get_settings(GUILD_ID).await.unwrap();
    assert!(s.enabled);
    assert_eq!(s.creator_channel_id, "901");
    assert_eq!(s.category_id, "902");
    assert_eq!(s.interface_channel_id, "903");
    assert_eq!(s.default_user_limit, 8);
    assert_eq!(s.default_bitrate_kbps, 96);
    assert!(
        !s.interface_message_id.is_empty(),
        "setup with interface channel should auto-publish the control panel"
    );
    assert_eq!(client.state.lock().unwrap().complex_messages.len(), 1);
    let saved_msg_id = s.interface_message_id.clone();

    // Admin panel refreshes (edits) the already-published message
    router
        .handle_interaction(
            Arc::clone(&client) as _,
            make_cmd_interaction(ADMIN_ID, Permissions::MANAGE_GUILD, "panel", vec![]),
        )
        .await;
    assert_eq!(client.state.lock().unwrap().complex_messages.len(), 1);
    assert_eq!(client.state.lock().unwrap().edited_messages.len(), 1);
    assert_eq!(
        client.state.lock().unwrap().edited_messages[0].message_id,
        saved_msg_id
    );

    // Admin status
    router
        .handle_interaction(
            Arc::clone(&client) as _,
            make_cmd_interaction(ADMIN_ID, Permissions::MANAGE_GUILD, "status", vec![]),
        )
        .await;
    let status_data = client
        .state
        .lock()
        .unwrap()
        .responses
        .last()
        .unwrap()
        .resp
        .data
        .clone()
        .unwrap();
    assert!(status_data.content.contains("901"));

    // Admin disable
    router
        .handle_interaction(
            Arc::clone(&client) as _,
            make_cmd_interaction(ADMIN_ID, Permissions::MANAGE_GUILD, "disable", vec![]),
        )
        .await;
    assert!(!repo.get_settings(GUILD_ID).await.unwrap().enabled);
}

#[tokio::test]
async fn slash_room_controls_work_end_to_end() {
    let (_svc, repo, router, client) = setup_ui().await;

    // rename
    router
        .handle_interaction(
            Arc::clone(&client) as _,
            make_cmd_interaction(
                OWNER_ID,
                0,
                "rename",
                vec![CommandOption {
                    name: "name".to_string(),
                    value: CommandOptionValue::String("Duo Queue".to_string()),
                }],
            ),
        )
        .await;
    assert_eq!(
        client.channel_edits().last().unwrap().name.as_deref(),
        Some("Duo Queue")
    );

    // limit
    router
        .handle_interaction(
            Arc::clone(&client) as _,
            make_cmd_interaction(
                OWNER_ID,
                0,
                "limit",
                vec![CommandOption {
                    name: "max".to_string(),
                    value: CommandOptionValue::Integer(2),
                }],
            ),
        )
        .await;
    assert_eq!(
        repo.get_channel(GUILD_ID, ROOM_ID)
            .await
            .unwrap()
            .unwrap()
            .user_limit,
        2
    );

    // lock / unlock
    router
        .handle_interaction(
            Arc::clone(&client) as _,
            make_cmd_interaction(OWNER_ID, 0, "lock", vec![]),
        )
        .await;
    assert!(
        repo.get_channel(GUILD_ID, ROOM_ID)
            .await
            .unwrap()
            .unwrap()
            .locked
    );

    router
        .handle_interaction(
            Arc::clone(&client) as _,
            make_cmd_interaction(OWNER_ID, 0, "unlock", vec![]),
        )
        .await;
    assert!(
        !repo
            .get_channel(GUILD_ID, ROOM_ID)
            .await
            .unwrap()
            .unwrap()
            .locked
    );

    // claim after owner leaves
    client
        .state
        .lock()
        .unwrap()
        .voice_states
        .remove(&(GUILD_ID.to_string(), OWNER_ID.to_string()));
    client.state.lock().unwrap().voice_states.insert(
        (GUILD_ID.to_string(), OTHER_ID.to_string()),
        ROOM_ID.to_string(),
    );
    router
        .handle_interaction(
            Arc::clone(&client) as _,
            make_cmd_interaction(OTHER_ID, 0, "claim", vec![]),
        )
        .await;
    assert_eq!(
        repo.get_channel(GUILD_ID, ROOM_ID)
            .await
            .unwrap()
            .unwrap()
            .owner_id,
        OTHER_ID
    );

    // delete by new owner
    router
        .handle_interaction(
            Arc::clone(&client) as _,
            make_cmd_interaction(OTHER_ID, 0, "delete", vec![]),
        )
        .await;
    assert!(repo.get_channel(GUILD_ID, ROOM_ID).await.unwrap().is_none());
}

#[tokio::test]
async fn invalid_modal_integers_return_ephemeral_error_without_mutation() {
    let (_svc, repo, router, client) = setup_ui().await;

    let bad_limit = make_modal_interaction(
        OWNER_ID,
        0,
        &format!("{TEMPVOICE_MODAL_PREFIX}limit"),
        vec![("limit", "abc")],
    );
    router
        .handle_interaction(Arc::clone(&client) as _, bad_limit)
        .await;
    let limit_data = client
        .state
        .lock()
        .unwrap()
        .responses
        .last()
        .unwrap()
        .resp
        .data
        .clone()
        .unwrap();
    assert_eq!(limit_data.flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);
    assert!(limit_data.content.contains("0") && limit_data.content.contains("99"));
    assert_eq!(
        repo.get_channel(GUILD_ID, ROOM_ID)
            .await
            .unwrap()
            .unwrap()
            .user_limit,
        6
    );

    let bad_bitrate = make_modal_interaction(
        OWNER_ID,
        0,
        &format!("{TEMPVOICE_MODAL_PREFIX}bitrate"),
        vec![("bitrate", "not-a-number")],
    );
    router
        .handle_interaction(Arc::clone(&client) as _, bad_bitrate)
        .await;
    let bitrate_data = client
        .state
        .lock()
        .unwrap()
        .responses
        .last()
        .unwrap()
        .resp
        .data
        .clone()
        .unwrap();
    assert_eq!(bitrate_data.flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);
    assert!(bitrate_data.content.contains("8") && bitrate_data.content.contains("96"));
    assert_eq!(
        repo.get_channel(GUILD_ID, ROOM_ID)
            .await
            .unwrap()
            .unwrap()
            .bitrate_kbps,
        64
    );
    assert!(client.channel_edits().is_empty());
}

#[tokio::test]
async fn empty_guild_id_is_rejected_cleanly() {
    let (svc, _repo, _router, client) = setup_ui().await;

    let mut cmd = make_cmd_interaction(OWNER_ID, 0, "status", vec![]);
    cmd.guild_id.clear();
    svc.handle_command(Arc::clone(&client) as _, cmd).await;
    let cmd_data = client
        .state
        .lock()
        .unwrap()
        .responses
        .last()
        .unwrap()
        .resp
        .data
        .clone()
        .unwrap();
    assert_eq!(cmd_data.flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);
    assert!(cmd_data.content.to_lowercase().contains("server"));

    let mut comp = make_component_interaction(OWNER_ID, 0, "tv_ui:lock", vec![]);
    comp.guild_id.clear();
    svc.handle_component(Arc::clone(&client) as _, comp).await;
    let comp_data = client
        .state
        .lock()
        .unwrap()
        .responses
        .last()
        .unwrap()
        .resp
        .data
        .clone()
        .unwrap();
    assert_eq!(comp_data.flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);
    assert!(comp_data.content.to_lowercase().contains("server"));

    let mut modal = make_modal_interaction(
        OWNER_ID,
        0,
        &format!("{TEMPVOICE_MODAL_PREFIX}rename"),
        vec![("name", "Nope")],
    );
    modal.guild_id.clear();
    svc.handle_modal(Arc::clone(&client) as _, modal).await;
    let modal_data = client
        .state
        .lock()
        .unwrap()
        .responses
        .last()
        .unwrap()
        .resp
        .data
        .clone()
        .unwrap();
    assert_eq!(modal_data.flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);
    assert!(modal_data.content.to_lowercase().contains("server"));
    assert!(client.channel_edits().is_empty());
}

#[test]
fn tempvoice_command_def_is_guild_only() {
    let def = kekse_bot::tempvoice::tempvoice_command_def();
    assert_eq!(def.dm_permission, Some(false));
    assert_eq!(
        def.contexts,
        Some(vec![kekse_bot::bot::InteractionContextType::Guild])
    );
}

fn seed_tempvoice_channels(client: &FakeClient, ids: &[(&str, kekse_bot::bot::ChannelType)]) {
    let mut st = client.state.lock().unwrap();
    let entry = st.channels.entry(GUILD_ID.to_string()).or_default();
    for (id, kind) in ids {
        entry.push(kekse_bot::bot::ChannelInfo {
            id: (*id).to_string(),
            guild_id: GUILD_ID.to_string(),
            name: format!("ch-{id}"),
            kind: *kind,
            ..Default::default()
        });
    }
}

#[tokio::test]
async fn setup_without_interface_does_not_publish_panel() {
    let (_svc, repo, router, client) = setup_ui().await;
    let mut initial = repo.get_settings(GUILD_ID).await.unwrap();
    initial.interface_channel_id.clear();
    initial.interface_message_id.clear();
    repo.upsert_settings(&initial).await.unwrap();
    seed_tempvoice_channels(&client, &[("901", kekse_bot::bot::ChannelType::GuildVoice)]);

    router
        .handle_interaction(
            Arc::clone(&client) as _,
            make_cmd_interaction(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                "setup",
                vec![CommandOption {
                    name: "creator".to_string(),
                    value: CommandOptionValue::Channel("901".to_string()),
                }],
            ),
        )
        .await;

    let st = client.state.lock().unwrap();
    assert!(st.complex_messages.is_empty());
    assert!(st.edited_messages.is_empty());
}

#[tokio::test]
async fn setup_defers_ephemeral_and_warns_when_auto_publish_fails() {
    let (_svc, repo, router, client) = setup_ui().await;
    seed_tempvoice_channels(
        &client,
        &[
            ("901", kekse_bot::bot::ChannelType::GuildVoice),
            ("903", kekse_bot::bot::ChannelType::GuildText),
        ],
    );
    client
        .state
        .lock()
        .unwrap()
        .send_errors
        .entry("903".to_string())
        .or_default()
        .push_back(Err(kekse_bot::bot::client::DiscordError::Api(
            "missing permissions".to_string(),
        )));

    router
        .handle_interaction(
            Arc::clone(&client) as _,
            make_cmd_interaction(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                "setup",
                vec![
                    CommandOption {
                        name: "creator".to_string(),
                        value: CommandOptionValue::Channel("901".to_string()),
                    },
                    CommandOption {
                        name: "interface".to_string(),
                        value: CommandOptionValue::Channel("903".to_string()),
                    },
                ],
            ),
        )
        .await;

    let s = repo.get_settings(GUILD_ID).await.unwrap();
    assert!(s.enabled);
    assert_eq!(s.creator_channel_id, "901");
    assert_eq!(s.interface_channel_id, "903");
    assert!(s.interface_message_id.is_empty());

    let st = client.state.lock().unwrap();
    let first = st.responses.first().expect("expected deferred response");
    assert_eq!(
        first.resp.kind,
        InteractionResponseType::DeferredChannelMessageWithSource
    );
    let flags = first.resp.data.as_ref().unwrap().flags;
    assert_eq!(flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);

    let reply = st
        .edits
        .last()
        .expect("expected edited response after defer")
        .content
        .to_lowercase();
    assert!(reply.contains("could not publish"), "got reply: {reply}");
    assert!(reply.contains("permissions"), "got reply: {reply}");
}

#[tokio::test]
async fn setup_changing_interface_channel_clears_message_id_and_sends_new_panel() {
    let (_svc, repo, router, client) = setup_ui().await;
    seed_tempvoice_channels(
        &client,
        &[
            ("901", kekse_bot::bot::ChannelType::GuildVoice),
            ("903", kekse_bot::bot::ChannelType::GuildText),
            ("904", kekse_bot::bot::ChannelType::GuildText),
        ],
    );

    router
        .handle_interaction(
            Arc::clone(&client) as _,
            make_cmd_interaction(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                "setup",
                vec![
                    CommandOption {
                        name: "creator".to_string(),
                        value: CommandOptionValue::Channel("901".to_string()),
                    },
                    CommandOption {
                        name: "interface".to_string(),
                        value: CommandOptionValue::Channel("903".to_string()),
                    },
                ],
            ),
        )
        .await;
    let first_msg_id = repo
        .get_settings(GUILD_ID)
        .await
        .unwrap()
        .interface_message_id;
    assert!(!first_msg_id.is_empty());

    router
        .handle_interaction(
            Arc::clone(&client) as _,
            make_cmd_interaction(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                "setup",
                vec![
                    CommandOption {
                        name: "creator".to_string(),
                        value: CommandOptionValue::Channel("901".to_string()),
                    },
                    CommandOption {
                        name: "interface".to_string(),
                        value: CommandOptionValue::Channel("904".to_string()),
                    },
                ],
            ),
        )
        .await;
    let second = repo.get_settings(GUILD_ID).await.unwrap();
    assert_eq!(second.interface_channel_id, "904");
    assert!(!second.interface_message_id.is_empty());
    assert_ne!(second.interface_message_id, first_msg_id);

    let st = client.state.lock().unwrap();
    assert_eq!(st.complex_messages.len(), 2);
    assert_eq!(st.complex_messages[1].channel_id, "904");
    assert!(st.edited_messages.is_empty());
}
