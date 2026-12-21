mod common;

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use common::{open_memory_db, FakeClient};
use kekse_bot::bot::client::DiscordError;
use kekse_bot::bot::router::Router;
use kekse_bot::bot::types::{
    ActionRow, ApplicationCommandData, ChannelType, CommandOption, CommandOptionType,
    CommandOptionValue, Component, Embed, Interaction, InteractionData, InteractionResponse,
    InteractionResponseType, InteractionType, Member, MessageComponentData, ModalInputValue,
    ModalSubmitData, Permissions, SelectMenuKind, User, EPHEMERAL_FLAG,
};
use kekse_bot::setup::{self, SetupService};
use kekse_bot::store::{
    all_categories, all_events, events_for_category, GuildRepo, GuildSettings, LogCategory,
    LogEventType, LogRepo, RoutingMode,
};

fn make_fake_client() -> Arc<FakeClient> {
    let client = FakeClient::new("bot-1");
    {
        let mut st = client.state.lock().unwrap();
        st.guild_names
            .insert("guild-1".to_string(), "Test Server".to_string());
        st.member_positions.insert(
            ("guild-1".to_string(), "bot-1".to_string()),
            Ok((100, true)),
        );
    }
    Arc::new(client)
}

fn setup_test_env() -> (Router, Arc<GuildRepo>, Arc<FakeClient>) {
    let db = open_memory_db();
    let guilds = Arc::new(GuildRepo::new(db));
    let router = Router::new();
    setup::register(&router, guilds.clone(), "Kekse");
    (router, guilds, make_fake_client())
}

fn setup_test_env_with_logs() -> (
    Router,
    Arc<GuildRepo>,
    Arc<LogRepo>,
    Arc<SetupService>,
    Arc<FakeClient>,
) {
    let db = open_memory_db();
    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let logs = Arc::new(LogRepo::new(db));
    let router = Router::new();
    let svc = setup::register_with_logs(&router, guilds.clone(), Some(logs.clone()), "Kekse");
    (router, guilds, logs, svc, make_fake_client())
}

fn cmd_interaction(name: &str, opts: Vec<CommandOption>) -> Interaction {
    cmd_interaction_with_perm(Permissions::MANAGE_GUILD, name, opts)
}

fn cmd_interaction_with_perm(perm: u64, name: &str, opts: Vec<CommandOption>) -> Interaction {
    Interaction {
        id: "int-cmd-1".to_string(),
        token: String::new(),
        kind: InteractionType::ApplicationCommand,
        guild_id: "guild-1".to_string(),
        channel_id: "ch-current".to_string(),
        member: Some(Member {
            guild_id: "guild-1".to_string(),
            user: Some(User {
                id: "admin-1".to_string(),
                ..Default::default()
            }),
            permissions: perm,
            ..Default::default()
        }),
        user: None,
        message: None,
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            id: "cmd-1".to_string(),
            name: name.to_string(),
            options: opts,
        }),
    }
}

fn component_interaction(perm: u64, custom_id: &str, values: &[&str]) -> Interaction {
    Interaction {
        id: "int-comp-1".to_string(),
        token: String::new(),
        kind: InteractionType::MessageComponent,
        guild_id: "guild-1".to_string(),
        channel_id: "ch-current".to_string(),
        member: Some(Member {
            guild_id: "guild-1".to_string(),
            user: Some(User {
                id: "user-1".to_string(),
                ..Default::default()
            }),
            permissions: perm,
            ..Default::default()
        }),
        user: None,
        message: None,
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: custom_id.to_string(),
            component_type: 0,
            values: values.iter().map(|s| (*s).to_string()).collect(),
        }),
    }
}

fn modal_interaction(perm: u64, custom_id: &str, fields: &[(&str, &str)]) -> Interaction {
    let components = fields
        .iter()
        .map(|(id, val)| {
            vec![ModalInputValue {
                custom_id: (*id).to_string(),
                value: (*val).to_string(),
            }]
        })
        .collect();
    Interaction {
        id: "int-modal-1".to_string(),
        token: String::new(),
        kind: InteractionType::ModalSubmit,
        guild_id: "guild-1".to_string(),
        channel_id: "ch-current".to_string(),
        member: Some(Member {
            guild_id: "guild-1".to_string(),
            user: Some(User {
                id: "admin-1".to_string(),
                ..Default::default()
            }),
            permissions: perm,
            ..Default::default()
        }),
        user: None,
        message: None,
        data: InteractionData::ModalSubmit(ModalSubmitData {
            custom_id: custom_id.to_string(),
            components,
        }),
    }
}

fn find_button_by_custom_id<'a>(rows: &'a [ActionRow], custom_id: &str) -> Option<&'a Component> {
    for row in rows {
        for comp in &row.components {
            if let Component::Button { custom_id: cid, .. } = comp {
                if cid == custom_id {
                    return Some(comp);
                }
            }
        }
    }
    None
}

fn find_select_by_custom_id<'a>(rows: &'a [ActionRow], custom_id: &str) -> Option<&'a Component> {
    for row in rows {
        for comp in &row.components {
            if let Component::SelectMenu { custom_id: cid, .. } = comp {
                if cid == custom_id {
                    return Some(comp);
                }
            }
        }
    }
    None
}

fn assert_embed_bounds(label: &str, e: &Embed) {
    let footer = e
        .footer
        .as_ref()
        .unwrap_or_else(|| panic!("{label}: expected embed with footer"));
    assert!(
        footer.text.len() <= 2048 && footer.text.chars().count() <= 2048,
        "{label}: footer exceeds 2048 limit: bytes={} runes={}",
        footer.text.len(),
        footer.text.chars().count()
    );
    let mut total = e.title.len() + e.description.len() + footer.text.len();
    for f in &e.fields {
        total += f.name.len() + f.value.len();
    }
    assert!(
        total <= 6000,
        "{label}: total embed length {total} exceeds 6000"
    );
}

#[tokio::test]
async fn setup_launches_wizard_step_one() {
    let (router, _guilds, client) = setup_test_env();

    router
        .handle_interaction(client.clone(), cmd_interaction("setup", vec![]))
        .await;

    let responses = client.responses();
    assert_eq!(responses.len(), 1, "expected 1 response");
    let data = responses[0].resp.data.as_ref().expect("response data");
    assert_eq!(data.flags, EPHEMERAL_FLAG);
    assert_eq!(data.embeds.len(), 1);
    assert!(
        data.embeds[0].title.contains("Kekse") && data.embeds[0].title.contains("[1/4]"),
        "expected Kekse Step [1/4] embed title, got {:?}",
        data.embeds[0].title
    );
}

#[tokio::test]
async fn settings_command_unified_section_option() {
    let (router, _, _, _, _) = setup_test_env_with_logs();
    let cmds = router.commands();
    let settings_cmd = cmds
        .iter()
        .find(|c| c.name == "settings")
        .expect("expected /settings command to be registered");
    assert_eq!(
        settings_cmd.default_member_permissions,
        Some(Permissions::MANAGE_GUILD)
    );
    assert_eq!(settings_cmd.options.len(), 1);
    let opt = &settings_cmd.options[0];
    assert_eq!(opt.name, "section");
    assert_eq!(opt.kind, CommandOptionType::String);
    assert!(!opt.required);

    let got_choices: HashSet<&str> = opt.choices.iter().map(|c| c.value.as_str()).collect();
    for want in [
        "overview",
        "moderation",
        "onboarding",
        "appearance",
        "profile",
        "logging",
    ] {
        assert!(
            got_choices.contains(want),
            "missing /settings section choice {want:?} (got {got_choices:?})"
        );
    }
}

#[tokio::test]
async fn settings_overview_and_section_navigation() {
    let (router, guilds, _, _, client) = setup_test_env_with_logs();

    guilds
        .upsert(GuildSettings {
            guild_id: "guild-1".to_string(),
            modlog_channel_id: "ch-mod".to_string(),
            autorole_id: "role-1".to_string(),
            embed_color: "#FF5733".to_string(),
            embed_footer: "Kekse Footer".to_string(),
            ..Default::default()
        })
        .await
        .expect("guilds.upsert");

    // 1. /settings (no options) -> Overview
    router
        .handle_interaction(client.clone(), cmd_interaction("settings", vec![]))
        .await;
    let responses = client.responses();
    assert_eq!(responses.len(), 1);
    assert_eq!(
        responses[0].resp.kind,
        InteractionResponseType::ChannelMessageWithSource
    );
    let data = responses[0].resp.data.as_ref().unwrap();
    assert_eq!(data.flags, EPHEMERAL_FLAG);
    assert_eq!(data.embeds.len(), 1);
    let emb = &data.embeds[0];
    assert_eq!(emb.title, "Kekse Settings — Overview");
    assert_eq!(emb.color, Some(0xFF5733));
    assert_eq!(
        emb.footer.as_ref().map(|f| f.text.as_str()),
        Some("Kekse Footer")
    );
    assert!(!emb.fields.is_empty());

    for nav_id in [
        "settings_ui:nav:moderation",
        "settings_ui:nav:onboarding",
        "settings_ui:nav:appearance",
        "settings_ui:nav:profile",
        "settings_ui:nav:logging",
    ] {
        assert!(
            find_button_by_custom_id(&data.components, nav_id).is_some(),
            "expected navigation button {nav_id:?} on overview"
        );
    }

    // 2. /settings section:appearance -> opens Appearance & Theme directly
    router
        .handle_interaction(
            client.clone(),
            cmd_interaction(
                "settings",
                vec![CommandOption {
                    name: "section".to_string(),
                    value: CommandOptionValue::String("appearance".to_string()),
                }],
            ),
        )
        .await;
    let responses = client.responses();
    let app_resp = &responses[1].resp;
    assert_eq!(
        app_resp.kind,
        InteractionResponseType::ChannelMessageWithSource
    );
    let app_data = app_resp.data.as_ref().unwrap();
    assert_eq!(app_data.flags, EPHEMERAL_FLAG);
    assert_eq!(
        app_data.embeds[0].title,
        "Kekse Settings — Appearance & Theme"
    );
    assert!(find_button_by_custom_id(&app_data.components, "settings_ui:app_modal").is_some());
    assert!(find_button_by_custom_id(&app_data.components, "settings_ui:app_reset").is_some());
}

#[tokio::test]
async fn settings_moderation_and_onboarding_selects_and_clears() {
    let (router, guilds, _, _, client) = setup_test_env_with_logs();

    // 1. settings_ui:mod_ch updates modlog_channel_id and refreshes Moderation view
    router
        .handle_interaction(
            client.clone(),
            component_interaction(
                Permissions::MANAGE_GUILD,
                "settings_ui:mod_ch",
                &["ch-mod-99"],
            ),
        )
        .await;
    let s = guilds.get("guild-1").await.unwrap();
    assert_eq!(s.modlog_channel_id, "ch-mod-99");
    let responses = client.responses();
    assert_eq!(
        responses[0].resp.kind,
        InteractionResponseType::UpdateMessage
    );
    let d0 = responses[0].resp.data.as_ref().unwrap();
    assert_eq!(d0.embeds[0].title, "Kekse Settings — Moderation");
    assert!(find_select_by_custom_id(&d0.components, "settings_ui:mod_ch").is_some());

    // settings_ui:mod_clear clears modlog_channel_id
    router
        .handle_interaction(
            client.clone(),
            component_interaction(Permissions::MANAGE_GUILD, "settings_ui:mod_clear", &[]),
        )
        .await;
    let s = guilds.get("guild-1").await.unwrap();
    assert_eq!(s.modlog_channel_id, "");

    // 2. settings_ui:onb_ch updates welcome_channel_id
    router
        .handle_interaction(
            client.clone(),
            component_interaction(
                Permissions::MANAGE_GUILD,
                "settings_ui:onb_ch",
                &["ch-wel-42"],
            ),
        )
        .await;
    let s = guilds.get("guild-1").await.unwrap();
    assert_eq!(s.welcome_channel_id, "ch-wel-42");

    // 3. settings_ui:onb_role updates autorole_id and refreshes Onboarding view
    router
        .handle_interaction(
            client.clone(),
            component_interaction(
                Permissions::MANAGE_GUILD,
                "settings_ui:onb_role",
                &["100007"],
            ),
        )
        .await;
    let s = guilds.get("guild-1").await.unwrap();
    assert_eq!(s.autorole_id, "100007");
    let responses = client.responses();
    let onb_upd = &responses.last().unwrap().resp;
    assert_eq!(onb_upd.kind, InteractionResponseType::UpdateMessage);
    let onb_data = onb_upd.data.as_ref().unwrap();
    assert_eq!(onb_data.embeds[0].title, "Kekse Settings — Onboarding");
    assert!(find_select_by_custom_id(&onb_data.components, "settings_ui:onb_role").is_some());

    // 4. settings_ui:onb_msg_modal -> modal; settings_modal:welcome_msg -> persists welcome_message
    router
        .handle_interaction(
            client.clone(),
            component_interaction(Permissions::MANAGE_GUILD, "settings_ui:onb_msg_modal", &[]),
        )
        .await;
    let responses = client.responses();
    let modal_resp = &responses.last().unwrap().resp;
    assert_eq!(modal_resp.kind, InteractionResponseType::Modal);
    assert_eq!(
        modal_resp.data.as_ref().unwrap().custom_id,
        "settings_modal:welcome_msg"
    );

    router
        .handle_interaction(
            client.clone(),
            modal_interaction(
                Permissions::MANAGE_GUILD,
                "settings_modal:welcome_msg",
                &[("welcome_message", "Welcome {user} to {server}!")],
            ),
        )
        .await;
    let s = guilds.get("guild-1").await.unwrap();
    assert_eq!(s.welcome_message, "Welcome {user} to {server}!");

    // 5. Clear onboarding fields preserves others
    router
        .handle_interaction(
            client.clone(),
            component_interaction(Permissions::MANAGE_GUILD, "settings_ui:onb_clear_role", &[]),
        )
        .await;
    let s = guilds.get("guild-1").await.unwrap();
    assert_eq!(s.autorole_id, "");
    assert_eq!(s.welcome_channel_id, "ch-wel-42");
    assert!(!s.welcome_message.is_empty());
}

#[tokio::test]
async fn settings_appearance_modal_and_reset_and_embed_command() {
    let (router, guilds, _, _, client) = setup_test_env_with_logs();

    // 1. settings_ui:app_modal returns Modal with 5 text inputs (labels <= 45 chars)
    router
        .handle_interaction(
            client.clone(),
            component_interaction(Permissions::MANAGE_GUILD, "settings_ui:app_modal", &[]),
        )
        .await;
    let responses = client.responses();
    assert_eq!(responses.len(), 1);
    let m = &responses[0].resp;
    assert_eq!(m.kind, InteractionResponseType::Modal);
    let md = m.data.as_ref().unwrap();
    assert_eq!(md.custom_id, "settings_modal:appearance");
    assert_eq!(md.components.len(), 5);

    let mut want_inputs: HashMap<&str, bool> = [
        ("color", false),
        ("footer", false),
        ("welcome_title", false),
        ("rules_title", false),
        ("modlog_title", false),
    ]
    .into_iter()
    .collect();

    for row in &md.components {
        match &row.components[0] {
            Component::TextInput {
                custom_id, label, ..
            } => {
                assert!(
                    label.len() <= 45,
                    "modal label {label:?} exceeds 45 chars ({})",
                    label.len()
                );
                let seen = want_inputs
                    .get_mut(custom_id.as_str())
                    .unwrap_or_else(|| panic!("unexpected modal input custom_id {custom_id:?}"));
                *seen = true;
            }
            other => panic!("expected TextInput, got {other:?}"),
        }
    }
    for (id, seen) in want_inputs {
        assert!(seen, "missing modal input {id:?}");
    }

    // 2. Invalid hex color rejected ephemerally
    router
        .handle_interaction(
            client.clone(),
            modal_interaction(
                Permissions::MANAGE_GUILD,
                "settings_modal:appearance",
                &[("color", "zzzzzz")],
            ),
        )
        .await;
    let responses = client.responses();
    let err_resp = &responses.last().unwrap().resp;
    assert_eq!(
        err_resp.kind,
        InteractionResponseType::ChannelMessageWithSource
    );
    assert!(err_resp
        .data
        .as_ref()
        .unwrap()
        .content
        .contains("6-digit hex"));

    // 3. Valid appearance modal submit persists values and updates embed
    router
        .handle_interaction(
            client.clone(),
            modal_interaction(
                Permissions::MANAGE_GUILD,
                "settings_modal:appearance",
                &[
                    ("color", "#FF5733"),
                    ("footer", "Server Management"),
                    ("welcome_title", "Welcome Home!"),
                    ("rules_title", "Server Rules"),
                    ("modlog_title", "Moderation: {action}"),
                ],
            ),
        )
        .await;
    let responses = client.responses();
    let upd = &responses.last().unwrap().resp;
    assert_eq!(upd.kind, InteractionResponseType::UpdateMessage);
    let upd_data = upd.data.as_ref().unwrap();
    assert_eq!(upd_data.embeds.len(), 1);
    assert_eq!(upd_data.embeds[0].color, Some(0xFF5733));
    assert_eq!(
        upd_data.embeds[0].footer.as_ref().map(|f| f.text.as_str()),
        Some("Server Management")
    );

    let s = guilds.get("guild-1").await.unwrap();
    assert_eq!(s.embed_color, "#FF5733");
    assert_eq!(s.embed_footer, "Server Management");
    assert_eq!(s.welcome_title, "Welcome Home!");
    assert_eq!(s.rules_title, "Server Rules");
    assert_eq!(s.modlog_title, "Moderation: {action}");

    // 4. /embed uses guild theme by default and converts \n to newline
    let ann = cmd_interaction(
        "embed",
        vec![
            CommandOption {
                name: "title".to_string(),
                value: CommandOptionValue::String("Announcement".to_string()),
            },
            CommandOption {
                name: "description".to_string(),
                value: CommandOptionValue::String(r"Line 1\nLine 2".to_string()),
            },
            CommandOption {
                name: "channel".to_string(),
                value: CommandOptionValue::Channel("ch-ann".to_string()),
            },
        ],
    );
    router.handle_interaction(client.clone(), ann).await;

    let sent = client.complex_messages();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].channel_id, "ch-ann");
    assert!(sent[0].data.suppress_mentions);
    let got = &sent[0].data.embeds[0];
    assert_eq!(got.color, Some(0xFF5733));
    assert_eq!(
        got.footer.as_ref().map(|f| f.text.as_str()),
        Some("Server Management")
    );
    assert_eq!(got.description, "Line 1\nLine 2");

    // 5. settings_ui:app_reset clears theme fields
    router
        .handle_interaction(
            client.clone(),
            component_interaction(Permissions::MANAGE_GUILD, "settings_ui:app_reset", &[]),
        )
        .await;
    let s = guilds.get("guild-1").await.unwrap();
    assert_eq!(s.embed_color, "");
    assert_eq!(s.embed_footer, "");
    assert_eq!(s.welcome_title, "");
    assert_eq!(s.rules_title, "");
    assert_eq!(s.modlog_title, "");
}

#[tokio::test]
async fn settings_profile_modal_and_reset() {
    let (router, guilds, _, _, client) = setup_test_env_with_logs();

    // 1. Open profile modal
    router
        .handle_interaction(
            client.clone(),
            component_interaction(Permissions::MANAGE_GUILD, "settings_ui:prof_modal", &[]),
        )
        .await;
    let responses = client.responses();
    assert_eq!(responses[0].resp.kind, InteractionResponseType::Modal);
    assert_eq!(
        responses[0].resp.data.as_ref().unwrap().custom_id,
        "settings_modal:profile"
    );

    // 2. Submit profile modal -> updates bot_nickname and calls guild_member_nickname
    router
        .handle_interaction(
            client.clone(),
            modal_interaction(
                Permissions::MANAGE_GUILD,
                "settings_modal:profile",
                &[("nickname", "Kekse Helper")],
            ),
        )
        .await;
    let s = guilds.get("guild-1").await.unwrap();
    assert_eq!(s.bot_nickname, "Kekse Helper");
    let nicks = client.nicknames();
    assert_eq!(nicks.len(), 1);
    assert_eq!(nicks[0].user_id, "@me");
    assert_eq!(nicks[0].nickname, "Kekse Helper");

    // 3. Reset nickname via settings_ui:prof_reset
    router
        .handle_interaction(
            client.clone(),
            component_interaction(Permissions::MANAGE_GUILD, "settings_ui:prof_reset", &[]),
        )
        .await;
    let s = guilds.get("guild-1").await.unwrap();
    assert_eq!(s.bot_nickname, "");
    let nicks = client.nicknames();
    assert_eq!(nicks.len(), 2);
    assert_eq!(nicks[1].nickname, "");

    // 4. Discord error handled gracefully
    {
        let mut st = client.state.lock().unwrap();
        st.nickname_error = Some(DiscordError::Api("missing manage nicknames".to_string()));
    }
    router
        .handle_interaction(
            client.clone(),
            modal_interaction(
                Permissions::MANAGE_GUILD,
                "settings_modal:profile",
                &[("nickname", "Kekse X")],
            ),
        )
        .await;
    let responses = client.responses();
    let last = &responses.last().unwrap().resp;
    assert!(last.data.as_ref().unwrap().content.contains("Failed"));
}

#[tokio::test]
async fn settings_logs_interactive_panel_and_component_actions() {
    let (router, _, logs, _, client) = setup_test_env_with_logs();

    // 1. Open /settings section:logging
    router
        .handle_interaction(
            client.clone(),
            cmd_interaction(
                "settings",
                vec![CommandOption {
                    name: "section".to_string(),
                    value: CommandOptionValue::String("logging".to_string()),
                }],
            ),
        )
        .await;
    let responses = client.responses();
    assert_eq!(responses.len(), 1);
    let resp = &responses[0].resp;
    assert_eq!(resp.kind, InteractionResponseType::ChannelMessageWithSource);
    let data = resp.data.as_ref().unwrap();
    assert_eq!(data.flags, EPHEMERAL_FLAG);
    assert_eq!(data.embeds.len(), 1);
    assert_eq!(data.components.len(), 5);

    // Verify 5 rows structure
    match &data.components[0].components[0] {
        Component::SelectMenu {
            custom_id, options, ..
        } => {
            assert_eq!(custom_id, "settings_log:cat");
            assert_eq!(options.len(), all_categories().len());
        }
        other => panic!("expected category SelectMenu, got {other:?}"),
    }
    match &data.components[1].components[0] {
        Component::SelectMenu {
            custom_id, options, ..
        } => {
            assert_eq!(custom_id, "settings_log:ev:moderation");
            assert_eq!(options.len(), 6);
        }
        other => panic!("expected event SelectMenu, got {other:?}"),
    }
    match &data.components[2].components[0] {
        Component::SelectMenu {
            kind,
            custom_id,
            channel_types,
            ..
        } => {
            assert_eq!(custom_id, "settings_log:ch:moderation:mod_ban");
            assert_eq!(*kind, SelectMenuKind::Channel);
            assert_eq!(channel_types, &[ChannelType::GuildText]);
        }
        other => panic!("expected channel SelectMenu, got {other:?}"),
    }
    assert_eq!(data.components[3].components.len(), 5);
    assert_eq!(data.components[4].components.len(), 3);
    assert!(find_button_by_custom_id(&data.components, "settings_ui:nav:overview").is_some());

    // 2. Category select -> messages
    router
        .handle_interaction(
            client.clone(),
            component_interaction(Permissions::MANAGE_GUILD, "settings_log:cat", &["messages"]),
        )
        .await;
    let responses = client.responses();
    let upd = &responses.last().unwrap().resp;
    assert_eq!(upd.kind, InteractionResponseType::UpdateMessage);
    match &upd.data.as_ref().unwrap().components[1].components[0] {
        Component::SelectMenu {
            custom_id, options, ..
        } => {
            assert_eq!(custom_id, "settings_log:ev:messages");
            assert_eq!(
                options.len(),
                events_for_category(LogCategory::Messages).len()
            );
        }
        other => panic!("expected messages event menu, got {other:?}"),
    }

    // 3. Event select -> message_delete
    router
        .handle_interaction(
            client.clone(),
            component_interaction(
                Permissions::MANAGE_GUILD,
                "settings_log:ev:messages",
                &["message_delete"],
            ),
        )
        .await;
    let responses = client.responses();
    let upd = &responses.last().unwrap().resp;
    match &upd.data.as_ref().unwrap().components[2].components[0] {
        Component::SelectMenu { custom_id, .. } => {
            assert_eq!(custom_id, "settings_log:ch:messages:message_delete");
        }
        other => panic!("expected channel menu, got {other:?}"),
    }

    // 4. cat_toggle -> enables messages
    router
        .handle_interaction(
            client.clone(),
            component_interaction(
                Permissions::MANAGE_GUILD,
                "settings_log:cat_toggle:messages:message_delete",
                &[],
            ),
        )
        .await;
    let s = logs.get("guild-1").await.unwrap();
    assert!(s.is_event_enabled(LogEventType::MessageEdit));
    assert!(s.is_event_enabled(LogEventType::MessageDelete));

    // 5. ev_toggle -> disables message_delete
    router
        .handle_interaction(
            client.clone(),
            component_interaction(
                Permissions::MANAGE_GUILD,
                "settings_log:ev_toggle:messages:message_delete",
                &[],
            ),
        )
        .await;
    let s = logs.get("guild-1").await.unwrap();
    assert!(!s.is_event_enabled(LogEventType::MessageDelete));
    assert!(s.is_event_enabled(LogEventType::MessageEdit));

    // 6. ch select in single mode -> sets single_channel_id
    router
        .handle_interaction(
            client.clone(),
            component_interaction(
                Permissions::MANAGE_GUILD,
                "settings_log:ch:messages:message_delete",
                &["ch-single-1"],
            ),
        )
        .await;
    let s = logs.get("guild-1").await.unwrap();
    assert_eq!(s.single_channel_id, "ch-single-1");

    // 7. mode -> switches to per_category
    router
        .handle_interaction(
            client.clone(),
            component_interaction(
                Permissions::MANAGE_GUILD,
                "settings_log:mode:messages:message_delete",
                &[],
            ),
        )
        .await;
    let s = logs.get("guild-1").await.unwrap();
    assert_eq!(s.routing_mode, RoutingMode::PerCategory);

    // 8. ch select in per_category mode -> sets messages channel
    router
        .handle_interaction(
            client.clone(),
            component_interaction(
                Permissions::MANAGE_GUILD,
                "settings_log:ch:messages:message_delete",
                &["ch-msg-1"],
            ),
        )
        .await;
    let s = logs.get("guild-1").await.unwrap();
    assert_eq!(s.categories[&LogCategory::Messages].channel_id, "ch-msg-1");

    // 9. clear_ch in per_category mode -> clears messages channel
    router
        .handle_interaction(
            client.clone(),
            component_interaction(
                Permissions::MANAGE_GUILD,
                "settings_log:clear_ch:messages:message_delete",
                &[],
            ),
        )
        .await;
    let s = logs.get("guild-1").await.unwrap();
    assert_eq!(s.categories[&LogCategory::Messages].channel_id, "");

    // 10. cat_fmt: when embed_override == None and global_embed == true -> sets Some(false)
    router
        .handle_interaction(
            client.clone(),
            component_interaction(
                Permissions::MANAGE_GUILD,
                "settings_log:cat_fmt:messages:message_delete",
                &[],
            ),
        )
        .await;
    let s = logs.get("guild-1").await.unwrap();
    assert_eq!(
        s.categories[&LogCategory::Messages].embed_override,
        Some(false)
    );

    // cat_fmt again: when embed_override == Some(false) -> flips to Some(true)
    router
        .handle_interaction(
            client.clone(),
            component_interaction(
                Permissions::MANAGE_GUILD,
                "settings_log:cat_fmt:messages:message_delete",
                &[],
            ),
        )
        .await;
    let s = logs.get("guild-1").await.unwrap();
    assert_eq!(
        s.categories[&LogCategory::Messages].embed_override,
        Some(true)
    );

    // 11. global_fmt -> flips global_embed to false
    router
        .handle_interaction(
            client.clone(),
            component_interaction(
                Permissions::MANAGE_GUILD,
                "settings_log:global_fmt:messages:message_delete",
                &[],
            ),
        )
        .await;
    let s = logs.get("guild-1").await.unwrap();
    assert!(!s.global_embed);

    // 12. ev_fmt -> flips relative to use_embed(message_delete)
    router
        .handle_interaction(
            client.clone(),
            component_interaction(
                Permissions::MANAGE_GUILD,
                "settings_log:ev_fmt:messages:message_delete",
                &[],
            ),
        )
        .await;
    let s = logs.get("guild-1").await.unwrap();
    assert!(!s.use_embed(LogEventType::MessageDelete));

    // 13. Empty values guards on cat, ev, ch must not panic and must update message cleanly
    for cid in [
        "settings_log:cat",
        "settings_log:ev:messages",
        "settings_log:ch:messages:message_delete",
    ] {
        let before = client.responses().len();
        router
            .handle_interaction(
                client.clone(),
                component_interaction(Permissions::MANAGE_GUILD, cid, &[]),
            )
            .await;
        let responses = client.responses();
        assert_eq!(responses.len(), before + 1);
        assert_eq!(
            responses[before].resp.kind,
            InteractionResponseType::UpdateMessage
        );
    }

    // 14. Back to Settings button navigates back to Overview
    router
        .handle_interaction(
            client.clone(),
            component_interaction(Permissions::MANAGE_GUILD, "settings_ui:nav:overview", &[]),
        )
        .await;
    let responses = client.responses();
    let back = &responses.last().unwrap().resp;
    assert_eq!(back.kind, InteractionResponseType::UpdateMessage);
    assert_eq!(
        back.data.as_ref().unwrap().embeds[0].title,
        "Kekse Settings — Overview"
    );
}

#[tokio::test]
async fn settings_and_log_components_enforce_manage_guild_permission() {
    let (router, _, logs, svc, client) = setup_test_env_with_logs();
    let non_admin = Permissions::SEND_MESSAGES;

    // Router-dispatched non-admin command rejected
    router
        .handle_interaction(
            client.clone(),
            cmd_interaction_with_perm(non_admin, "settings", vec![]),
        )
        .await;
    let responses = client.responses();
    assert_eq!(responses.len(), 1);
    assert!(responses[0]
        .resp
        .data
        .as_ref()
        .unwrap()
        .content
        .contains("permission"));

    // Direct service call without ManageGuild also rejected
    svc.handle_settings(
        client.clone(),
        cmd_interaction_with_perm(
            non_admin,
            "settings",
            vec![CommandOption {
                name: "section".to_string(),
                value: CommandOptionValue::String("logging".to_string()),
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
        .contains("permission"));

    // Component click without ManageGuild rejected ephemerally without mutating DB
    router
        .handle_interaction(
            client.clone(),
            component_interaction(
                non_admin,
                "settings_log:cat_toggle:messages:message_edit",
                &[],
            ),
        )
        .await;
    let responses = client.responses();
    assert_eq!(responses.len(), 3);
    assert_eq!(
        responses[2].resp.kind,
        InteractionResponseType::ChannelMessageWithSource
    );
    let d2 = responses[2].resp.data.as_ref().unwrap();
    assert_eq!(d2.flags, EPHEMERAL_FLAG);
    assert!(d2.content.contains("permission"));

    // settings_ui: and settings_modal: without ManageGuild also rejected
    router
        .handle_interaction(
            client.clone(),
            component_interaction(non_admin, "settings_ui:mod_clear", &[]),
        )
        .await;
    assert_eq!(client.responses().len(), 4);
    assert!(client.responses()[3]
        .resp
        .data
        .as_ref()
        .unwrap()
        .content
        .contains("permission"));

    router
        .handle_interaction(
            client.clone(),
            modal_interaction(non_admin, "settings_modal:profile", &[("nickname", "Hack")]),
        )
        .await;
    assert_eq!(client.responses().len(), 5);
    assert!(client.responses()[4]
        .resp
        .data
        .as_ref()
        .unwrap()
        .content
        .contains("permission"));

    let s = logs.get("guild-1").await.unwrap();
    assert!(!s.is_event_enabled(LogEventType::MessageEdit));
}

#[tokio::test]
async fn settings_logs_and_announcement_embed_bound_footer_and_total_len() {
    let (router, guilds, _, _, client) = setup_test_env_with_logs();

    let long_footer = "Şğüİöç".repeat(500);
    guilds
        .upsert(GuildSettings {
            guild_id: "guild-1".to_string(),
            embed_footer: long_footer,
            ..Default::default()
        })
        .await
        .unwrap();

    // /settings section:logging initial panel
    router
        .handle_interaction(
            client.clone(),
            cmd_interaction(
                "settings",
                vec![CommandOption {
                    name: "section".to_string(),
                    value: CommandOptionValue::String("logging".to_string()),
                }],
            ),
        )
        .await;
    assert_embed_bounds(
        "/settings section:logging",
        &client.responses()[0].resp.data.as_ref().unwrap().embeds[0],
    );

    // handle_log_component update
    router
        .handle_interaction(
            client.clone(),
            component_interaction(
                Permissions::MANAGE_GUILD,
                "settings_log:cat_toggle:messages:message_edit",
                &[],
            ),
        )
        .await;
    assert_embed_bounds(
        "settings_log:cat_toggle",
        &client.responses()[1].resp.data.as_ref().unwrap().embeds[0],
    );

    // /embed with oversized title + description + footer -> total <= 6000
    router
        .handle_interaction(
            client.clone(),
            cmd_interaction(
                "embed",
                vec![
                    CommandOption {
                        name: "title".to_string(),
                        value: CommandOptionValue::String("Başlık ".repeat(60)),
                    },
                    CommandOption {
                        name: "description".to_string(),
                        value: CommandOptionValue::String("Açıklama ".repeat(600)),
                    },
                    CommandOption {
                        name: "channel".to_string(),
                        value: CommandOptionValue::Channel("ch-ann".to_string()),
                    },
                ],
            ),
        )
        .await;
    let sent = client.complex_messages();
    assert_eq!(sent.len(), 1);
    assert_embed_bounds("/embed", &sent[0].data.embeds[0]);
}

#[tokio::test]
async fn settings_logs_panel_per_event_mode_and_bounds() {
    let (router, guilds, logs, _, client) = setup_test_env_with_logs();

    guilds
        .upsert(GuildSettings {
            guild_id: "guild-1".to_string(),
            modlog_channel_id: "ch-legacy-modlog".to_string(),
            embed_footer: "Footer".to_string(),
            ..Default::default()
        })
        .await
        .unwrap();

    // 1. Cycle routing mode: single -> per_category -> per_event -> single
    router
        .handle_interaction(
            client.clone(),
            component_interaction(
                Permissions::MANAGE_GUILD,
                "settings_log:mode:voice:voice_join",
                &[],
            ),
        )
        .await;
    assert_eq!(
        logs.get("guild-1").await.unwrap().routing_mode,
        RoutingMode::PerCategory
    );

    router
        .handle_interaction(
            client.clone(),
            component_interaction(
                Permissions::MANAGE_GUILD,
                "settings_log:mode:voice:voice_join",
                &[],
            ),
        )
        .await;
    assert_eq!(
        logs.get("guild-1").await.unwrap().routing_mode,
        RoutingMode::PerEvent
    );
    let responses = client.responses();
    let mode_resp = &responses.last().unwrap().resp;
    match &mode_resp.data.as_ref().unwrap().components[3].components[2] {
        Component::Button { label, .. } => assert_eq!(label, "Routing: Per-Event"),
        other => panic!("expected mode button, got {other:?}"),
    }

    router
        .handle_interaction(
            client.clone(),
            component_interaction(
                Permissions::MANAGE_GUILD,
                "settings_log:mode:voice:voice_join",
                &[],
            ),
        )
        .await;
    assert_eq!(
        logs.get("guild-1").await.unwrap().routing_mode,
        RoutingMode::Single
    );

    // 2. Switch back to per_event and test ch + clear_ch on voice_join
    logs.set_routing_mode("guild-1", RoutingMode::PerEvent)
        .await
        .unwrap();
    logs.set_category_channel("guild-1", LogCategory::Voice, "ch-voice-cat")
        .await
        .unwrap();

    router
        .handle_interaction(
            client.clone(),
            component_interaction(
                Permissions::MANAGE_GUILD,
                "settings_log:ch:voice:voice_join",
                &["ch-vj-panel"],
            ),
        )
        .await;
    let s = logs.get("guild-1").await.unwrap();
    assert_eq!(s.events[&LogEventType::VoiceJoin].channel_id, "ch-vj-panel");
    let responses = client.responses();
    let ch_resp = &responses.last().unwrap().resp;
    let dest_field = &ch_resp.data.as_ref().unwrap().embeds[0].fields[1];
    assert!(dest_field.value.contains("<#ch-vj-panel>"));

    router
        .handle_interaction(
            client.clone(),
            component_interaction(
                Permissions::MANAGE_GUILD,
                "settings_log:clear_ch:voice:voice_join",
                &[],
            ),
        )
        .await;
    let s = logs.get("guild-1").await.unwrap();
    assert_eq!(s.events[&LogEventType::VoiceJoin].channel_id, "");
    let responses = client.responses();
    let clear_resp = &responses.last().unwrap().resp;
    let dest_after = &clear_resp.data.as_ref().unwrap().embeds[0].fields[1];
    assert!(dest_after.value.contains("<#ch-voice-cat>"));
    assert!(dest_after.value.contains("category fallback"));

    // 3. Assign channels across all 12 categories and all events, verify Discord UI bounds
    for &cat in all_categories() {
        logs.set_category_enabled("guild-1", cat, true)
            .await
            .unwrap();
        logs.set_category_channel("guild-1", cat, "123456789012345678")
            .await
            .unwrap();
    }
    for &ev in all_events() {
        logs.set_event_channel("guild-1", ev, "987654321098765432")
            .await
            .unwrap();
    }

    fn assert_panel_bounds(label: &str, resp: &InteractionResponse) {
        let data = resp.data.as_ref().unwrap();
        assert_eq!(data.embeds.len(), 1, "{label}: expected 1 embed");
        let e = &data.embeds[0];
        assert!(e.title.len() <= 256 && e.description.len() <= 4096);
        let mut total = e.title.len() + e.description.len();
        if let Some(footer) = &e.footer {
            assert!(footer.text.len() <= 2048);
            total += footer.text.len();
        }
        for f in &e.fields {
            assert!(
                f.name.len() <= 256 && f.value.len() <= 1024,
                "{label}: field {:?} exceeds bounds (name={}, val={})",
                f.name,
                f.name.len(),
                f.value.len()
            );
            total += f.name.len() + f.value.len();
        }
        assert!(total <= 6000, "{label}: total embed length {total} > 6000");

        assert!(data.components.len() <= 5, "{label}: rows > 5");
        for (r_idx, row) in data.components.iter().enumerate() {
            for c in &row.components {
                match c {
                    Component::SelectMenu {
                        custom_id,
                        placeholder,
                        options,
                        ..
                    } => {
                        assert!(
                            custom_id.len() <= 100 && placeholder.len() <= 100,
                            "{label} row {r_idx}: select menu bounds exceeded"
                        );
                        assert!(
                            options.len() <= 25,
                            "{label} row {r_idx}: select menu options {} > 25",
                            options.len()
                        );
                        for opt in options {
                            assert!(
                                opt.label.len() <= 100
                                    && opt.value.len() <= 100
                                    && opt.description.len() <= 100,
                                "{label} row {r_idx}: option {:?} bounds exceeded",
                                opt.value
                            );
                        }
                    }
                    Component::Button {
                        custom_id, label, ..
                    } => {
                        assert!(
                            custom_id.len() <= 100 && label.len() <= 80,
                            "{label} row {r_idx}: button bounds exceeded"
                        );
                    }
                    Component::TextInput { .. } => {}
                }
            }
        }
    }

    for mode in [RoutingMode::PerCategory, RoutingMode::PerEvent] {
        logs.set_routing_mode("guild-1", mode).await.unwrap();
        for &cat in all_categories() {
            router
                .handle_interaction(
                    client.clone(),
                    component_interaction(
                        Permissions::MANAGE_GUILD,
                        "settings_log:cat",
                        &[cat.as_str()],
                    ),
                )
                .await;
            let responses = client.responses();
            assert_panel_bounds(&format!("{mode}/{cat}"), &responses.last().unwrap().resp);
        }
    }
}

#[tokio::test]
async fn setup_nil_interaction_data_and_option_guards() {
    let (_, _, _, svc, client) = setup_test_env_with_logs();

    let admin_member = Member {
        guild_id: "guild-1".to_string(),
        user: Some(User {
            id: "admin-1".to_string(),
            ..Default::default()
        }),
        permissions: Permissions::MANAGE_GUILD,
        ..Default::default()
    };

    let none_data_cmd = |kind: InteractionType| Interaction {
        id: "int-1".to_string(),
        token: String::new(),
        kind,
        guild_id: "guild-1".to_string(),
        channel_id: String::new(),
        member: Some(admin_member.clone()),
        user: None,
        message: None,
        data: InteractionData::None,
    };

    svc.setup(
        client.clone(),
        none_data_cmd(InteractionType::ApplicationCommand),
    )
    .await;
    svc.handle_settings(
        client.clone(),
        none_data_cmd(InteractionType::ApplicationCommand),
    )
    .await;
    svc.handle_settings(
        client.clone(),
        Interaction {
            kind: InteractionType::ApplicationCommand,
            guild_id: "guild-1".to_string(),
            member: Some(admin_member.clone()),
            data: InteractionData::ApplicationCommand(ApplicationCommandData {
                name: "settings".to_string(),
                ..Default::default()
            }),
            ..Default::default()
        },
    )
    .await;
    svc.send_announcement_embed(
        client.clone(),
        none_data_cmd(InteractionType::ApplicationCommand),
    )
    .await;
    svc.handle_log_component(
        client.clone(),
        none_data_cmd(InteractionType::MessageComponent),
    )
    .await;
    svc.handle_settings_component(
        client.clone(),
        none_data_cmd(InteractionType::MessageComponent),
    )
    .await;
    svc.handle_settings_modal(client.clone(), none_data_cmd(InteractionType::ModalSubmit))
        .await;
    svc.handle_wizard_component(
        client.clone(),
        none_data_cmd(InteractionType::MessageComponent),
    )
    .await;
    svc.handle_wizard_modal(client.clone(), none_data_cmd(InteractionType::ModalSubmit))
        .await;

    svc.handle_settings_component(
        client.clone(),
        component_interaction(Permissions::MANAGE_GUILD, "settings_ui:unknown_action", &[]),
    )
    .await;
    svc.handle_settings_modal(
        client.clone(),
        modal_interaction(
            Permissions::MANAGE_GUILD,
            "settings_modal:unknown_modal",
            &[],
        ),
    )
    .await;
    svc.handle_wizard_component(
        client.clone(),
        component_interaction(Permissions::MANAGE_GUILD, "setup_wiz:unknown_action", &[]),
    )
    .await;
    svc.handle_wizard_modal(
        client.clone(),
        modal_interaction(
            Permissions::MANAGE_GUILD,
            "setup_wiz_modal:unknown_modal",
            &[],
        ),
    )
    .await;

    // Mismatched InteractionData variants must also not panic
    svc.handle_settings(
        client.clone(),
        Interaction {
            kind: InteractionType::ApplicationCommand,
            guild_id: "guild-1".to_string(),
            member: Some(admin_member.clone()),
            data: InteractionData::MessageComponent(MessageComponentData {
                custom_id: "settings_log:cat".to_string(),
                ..Default::default()
            }),
            ..Default::default()
        },
    )
    .await;
    svc.handle_log_component(
        client.clone(),
        Interaction {
            kind: InteractionType::MessageComponent,
            guild_id: "guild-1".to_string(),
            member: Some(admin_member),
            data: InteractionData::ApplicationCommand(ApplicationCommandData {
                name: "settings".to_string(),
                ..Default::default()
            }),
            ..Default::default()
        },
    )
    .await;

    assert!(
        client.messages().is_empty(),
        "guard-rejected interactions must not send channel messages"
    );
    assert!(
        !client.responses().is_empty(),
        "valid /settings invocation must produce an interaction response"
    );
}

#[tokio::test]
async fn setup_defaults_bot_name_to_kekse_when_empty() {
    let db = open_memory_db();
    let guilds = Arc::new(GuildRepo::new(db));
    let router = Router::new();
    setup::register(&router, guilds, "");
    let client = make_fake_client();

    router
        .handle_interaction(client.clone(), cmd_interaction("setup", vec![]))
        .await;

    let responses = client.responses();
    assert_eq!(responses.len(), 1);
    let emb = &responses[0].resp.data.as_ref().unwrap().embeds[0];
    assert!(
        emb.title.contains("Kekse"),
        "expected wizard embed title mentioning Kekse, got {:?}",
        emb.title
    );
}

#[tokio::test]
async fn setup_wizard_flow_and_finish() {
    let (router, guilds, logs, _, client) = setup_test_env_with_logs();

    // Verify /setup command registration has 0 options
    let cmds = router.commands();
    let setup_cmd = cmds.iter().find(|c| c.name == "setup").expect("setup cmd");
    assert!(setup_cmd.options.is_empty());

    // 1. /setup opens Step 1/4 ephemerally
    router
        .handle_interaction(client.clone(), cmd_interaction("setup", vec![]))
        .await;
    let responses = client.responses();
    assert_eq!(responses.len(), 1);
    let r1 = &responses[0].resp;
    assert_eq!(r1.kind, InteractionResponseType::ChannelMessageWithSource);
    let d1 = r1.data.as_ref().unwrap();
    assert_eq!(d1.flags, EPHEMERAL_FLAG);
    assert!(d1.embeds[0].title.contains("[1/4]"));
    assert!(find_select_by_custom_id(&d1.components, "setup_wiz:mod_ch").is_some());
    assert!(find_button_by_custom_id(&d1.components, "setup_wiz:step:2").is_some());

    // Select modlog channel in Step 1/4
    router
        .handle_interaction(
            client.clone(),
            component_interaction(
                Permissions::MANAGE_GUILD,
                "setup_wiz:mod_ch",
                &["ch-mod-wiz"],
            ),
        )
        .await;
    let cfg = guilds.get("guild-1").await.unwrap();
    assert_eq!(cfg.modlog_channel_id, "ch-mod-wiz");

    // 2. Click Next -> Step 2/4
    router
        .handle_interaction(
            client.clone(),
            component_interaction(Permissions::MANAGE_GUILD, "setup_wiz:step:2", &[]),
        )
        .await;
    let responses = client.responses();
    let r2 = &responses.last().unwrap().resp;
    assert_eq!(r2.kind, InteractionResponseType::UpdateMessage);
    let d2 = r2.data.as_ref().unwrap();
    assert!(d2.embeds[0].title.contains("[2/4]"));
    assert!(find_select_by_custom_id(&d2.components, "setup_wiz:onb_ch").is_some());
    assert!(find_select_by_custom_id(&d2.components, "setup_wiz:onb_role").is_some());
    assert!(find_button_by_custom_id(&d2.components, "setup_wiz:welcome_modal").is_some());

    // 3. Click Next -> Step 3/4
    router
        .handle_interaction(
            client.clone(),
            component_interaction(Permissions::MANAGE_GUILD, "setup_wiz:step:3", &[]),
        )
        .await;
    let responses = client.responses();
    let d3 = responses.last().unwrap().resp.data.as_ref().unwrap();
    assert!(d3.embeds[0].title.contains("[3/4]"));
    assert!(find_button_by_custom_id(&d3.components, "setup_wiz:app_modal").is_some());
    assert!(find_button_by_custom_id(&d3.components, "setup_wiz:prof_modal").is_some());

    // 4. Click Next -> Step 4/4
    router
        .handle_interaction(
            client.clone(),
            component_interaction(Permissions::MANAGE_GUILD, "setup_wiz:step:4", &[]),
        )
        .await;
    let responses = client.responses();
    let d4 = responses.last().unwrap().resp.data.as_ref().unwrap();
    assert!(d4.embeds[0].title.contains("[4/4]"));
    assert!(find_select_by_custom_id(&d4.components, "setup_wiz:log_ch").is_some());
    assert!(find_button_by_custom_id(&d4.components, "setup_wiz:finish").is_some());

    // Select primary logging channel in Step 4/4
    router
        .handle_interaction(
            client.clone(),
            component_interaction(
                Permissions::MANAGE_GUILD,
                "setup_wiz:log_ch",
                &["ch-log-wiz"],
            ),
        )
        .await;
    let log_cfg = logs.get("guild-1").await.unwrap();
    assert_eq!(log_cfg.single_channel_id, "ch-log-wiz");

    // 5. Click Finish -> Summary embed with Open /settings button
    router
        .handle_interaction(
            client.clone(),
            component_interaction(Permissions::MANAGE_GUILD, "setup_wiz:finish", &[]),
        )
        .await;
    let responses = client.responses();
    let d_fin = responses.last().unwrap().resp.data.as_ref().unwrap();
    assert!(d_fin.embeds[0].title.contains("Setup Complete"));
    assert!(find_button_by_custom_id(&d_fin.components, "settings_ui:nav:overview").is_some());
}

#[tokio::test]
async fn setup_wizard_modals_and_back_skip() {
    let (router, guilds, _, _, client) = setup_test_env_with_logs();

    // Welcome message modal open & submit
    router
        .handle_interaction(
            client.clone(),
            component_interaction(Permissions::MANAGE_GUILD, "setup_wiz:welcome_modal", &[]),
        )
        .await;
    let responses = client.responses();
    let m1 = &responses.last().unwrap().resp;
    assert_eq!(m1.kind, InteractionResponseType::Modal);
    assert_eq!(
        m1.data.as_ref().unwrap().custom_id,
        "setup_wiz_modal:welcome_msg"
    );

    router
        .handle_interaction(
            client.clone(),
            modal_interaction(
                Permissions::MANAGE_GUILD,
                "setup_wiz_modal:welcome_msg",
                &[("welcome_message", "Welcome {user} to {server}!")],
            ),
        )
        .await;
    let responses = client.responses();
    assert!(
        responses.last().unwrap().resp.data.as_ref().unwrap().embeds[0]
            .title
            .contains("[2/4]")
    );

    // Appearance modal open & submit
    router
        .handle_interaction(
            client.clone(),
            component_interaction(Permissions::MANAGE_GUILD, "setup_wiz:app_modal", &[]),
        )
        .await;
    let responses = client.responses();
    let m2 = &responses.last().unwrap().resp;
    assert_eq!(m2.kind, InteractionResponseType::Modal);
    assert_eq!(
        m2.data.as_ref().unwrap().custom_id,
        "setup_wiz_modal:appearance"
    );

    router
        .handle_interaction(
            client.clone(),
            modal_interaction(
                Permissions::MANAGE_GUILD,
                "setup_wiz_modal:appearance",
                &[
                    ("color", "#12AB34"),
                    ("footer", "Wizard Footer"),
                    ("welcome_title", "Hi!"),
                    ("rules_title", "Rules"),
                    ("modlog_title", "Mod {action}"),
                ],
            ),
        )
        .await;
    let responses = client.responses();
    let r_app = &responses.last().unwrap().resp.data.as_ref().unwrap().embeds[0];
    assert!(r_app.title.contains("[3/4]"));
    assert_eq!(r_app.color, Some(0x12AB34));
    assert_eq!(
        r_app.footer.as_ref().map(|f| f.text.as_str()),
        Some("Wizard Footer")
    );

    // Profile modal open & submit
    router
        .handle_interaction(
            client.clone(),
            component_interaction(Permissions::MANAGE_GUILD, "setup_wiz:prof_modal", &[]),
        )
        .await;
    let responses = client.responses();
    let m3 = &responses.last().unwrap().resp;
    assert_eq!(m3.kind, InteractionResponseType::Modal);
    assert_eq!(
        m3.data.as_ref().unwrap().custom_id,
        "setup_wiz_modal:profile"
    );

    router
        .handle_interaction(
            client.clone(),
            modal_interaction(
                Permissions::MANAGE_GUILD,
                "setup_wiz_modal:profile",
                &[("nickname", "Kekse Wiz")],
            ),
        )
        .await;
    let nicks = client.nicknames();
    assert_eq!(nicks.len(), 1);
    assert_eq!(nicks[0].nickname, "Kekse Wiz");

    let cfg = guilds.get("guild-1").await.unwrap();
    assert_eq!(cfg.welcome_message, "Welcome {user} to {server}!");
    assert_eq!(cfg.embed_color, "#12AB34");
    assert_eq!(cfg.bot_nickname, "Kekse Wiz");

    // Skip from Step 1 -> Step 2, Back from Step 2 -> Step 1
    router
        .handle_interaction(
            client.clone(),
            component_interaction(Permissions::MANAGE_GUILD, "setup_wiz:skip:2", &[]),
        )
        .await;
    assert!(client
        .responses()
        .last()
        .unwrap()
        .resp
        .data
        .as_ref()
        .unwrap()
        .embeds[0]
        .title
        .contains("[2/4]"));

    router
        .handle_interaction(
            client.clone(),
            component_interaction(Permissions::MANAGE_GUILD, "setup_wiz:step:1", &[]),
        )
        .await;
    assert!(client
        .responses()
        .last()
        .unwrap()
        .resp
        .data
        .as_ref()
        .unwrap()
        .embeds[0]
        .title
        .contains("[1/4]"));
}

#[tokio::test]
async fn setup_wizard_permissions() {
    let (router, _, _, _, client) = setup_test_env_with_logs();

    router
        .handle_interaction(
            client.clone(),
            cmd_interaction_with_perm(Permissions::SEND_MESSAGES, "setup", vec![]),
        )
        .await;
    assert_eq!(client.responses().len(), 1);
    assert!(client.responses()[0]
        .resp
        .data
        .as_ref()
        .unwrap()
        .content
        .contains("permission"));

    router
        .handle_interaction(
            client.clone(),
            component_interaction(Permissions::SEND_MESSAGES, "setup_wiz:step:2", &[]),
        )
        .await;
    assert_eq!(client.responses().len(), 2);
    assert!(client.responses()[1]
        .resp
        .data
        .as_ref()
        .unwrap()
        .content
        .contains("permission"));

    router
        .handle_interaction(
            client.clone(),
            modal_interaction(
                Permissions::SEND_MESSAGES,
                "setup_wiz_modal:profile",
                &[("nickname", "Hack")],
            ),
        )
        .await;
    assert_eq!(client.responses().len(), 3);
    assert!(client.responses()[2]
        .resp
        .data
        .as_ref()
        .unwrap()
        .content
        .contains("permission"));
}

#[tokio::test]
async fn help_command_accessible_to_all_members_and_themed() {
    let (router, guilds, _, _, client) = setup_test_env_with_logs();

    let cmds = router.commands();
    let help_cmd = cmds.iter().find(|c| c.name == "help").expect("help cmd");
    assert_eq!(help_cmd.default_member_permissions, None);

    guilds
        .upsert(GuildSettings {
            guild_id: "guild-1".to_string(),
            embed_color: "#336699".to_string(),
            embed_footer: "Kekse Footer".to_string(),
            ..Default::default()
        })
        .await
        .unwrap();

    // Regular member with zero permissions should be able to run /help.
    router
        .handle_interaction(client.clone(), cmd_interaction_with_perm(0, "help", vec![]))
        .await;

    let responses = client.responses();
    assert_eq!(responses.len(), 1);
    let data = responses[0].resp.data.as_ref().unwrap();
    assert_eq!(data.flags, EPHEMERAL_FLAG);
    assert_eq!(data.embeds.len(), 1);
    let emb = &data.embeds[0];
    assert_eq!(emb.color, Some(0x336699));
    assert_eq!(
        emb.footer.as_ref().map(|f| f.text.as_str()),
        Some("Kekse Footer")
    );
    assert!(emb.title.contains("Kekse"));

    let joined: HashMap<&str, &str> = emb
        .fields
        .iter()
        .map(|f| (f.name.as_str(), f.value.as_str()))
        .collect();
    for (cat, cmd) in [
        ("Moderation", "/ban"),
        ("Rules", "/rules-manage"),
        ("Onboarding & Roles", "/rolemenu"),
        ("Settings & Setup", "/settings"),
        ("Utility", "/help"),
    ] {
        let val = joined
            .get(cat)
            .unwrap_or_else(|| panic!("expected /help field {cat:?}"));
        assert!(
            val.contains(cmd),
            "expected /help field {cat:?} to contain {cmd:?}, got {val:?}"
        );
    }
}

#[tokio::test]
async fn settings_and_help_use_configured_bot_name() {
    let db = open_memory_db();
    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let logs = Arc::new(LogRepo::new(db));
    let router = Router::new();
    setup::register_with_logs(&router, guilds, Some(logs), "Atlas");

    for cmd in router.commands() {
        if cmd.name == "help" {
            assert!(
                cmd.description.contains("Atlas"),
                "expected /help description to use 'Atlas', got {:?}",
                cmd.description
            );
        }
    }

    let client = make_fake_client();
    router
        .handle_interaction(client.clone(), cmd_interaction("settings", vec![]))
        .await;
    let responses = client.responses();
    assert_eq!(responses.len(), 1);
    let overview = &responses[0].resp.data.as_ref().unwrap().embeds[0];
    assert_eq!(overview.title, "Atlas Settings — Overview");
    assert!(overview.description.contains("Atlas"));

    for (nav, title) in [
        ("moderation", "Atlas Settings — Moderation"),
        ("onboarding", "Atlas Settings — Onboarding"),
        ("appearance", "Atlas Settings — Appearance & Theme"),
        ("profile", "Atlas Settings — Bot Profile"),
    ] {
        client.state.lock().unwrap().responses.clear();
        router
            .handle_interaction(
                client.clone(),
                component_interaction(
                    Permissions::MANAGE_GUILD,
                    &format!("settings_ui:nav:{nav}"),
                    &[],
                ),
            )
            .await;
        let responses = client.responses();
        assert_eq!(responses.len(), 1);
        let emb = &responses[0].resp.data.as_ref().unwrap().embeds[0];
        assert_eq!(emb.title, title);
        if nav == "profile" {
            assert!(emb.description.contains("Atlas"));
        }
    }
}
