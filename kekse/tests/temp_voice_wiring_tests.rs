mod common;

use std::sync::Arc;

use common::{open_memory_db, FakeClient};
use kekse_bot::bot::{
    ActionRow, ApplicationCommandData, ChannelType, CommandOption, CommandOptionValue, Component,
    Embed, Interaction, InteractionData, InteractionResponseType, InteractionType, Member,
    MessageComponentData, ModalInputValue, ModalSubmitData, Permissions, SelectMenuKind, User,
    EPHEMERAL_FLAG,
};
use kekse_bot::config::Config;
use kekse_bot::store::GuildSettings;
use kekse_bot::{build_app, build_app_from_config};

fn slash_cmd(
    guild_id: &str,
    user_id: &str,
    perms: u64,
    locale: &str,
    name: &str,
    options: Vec<CommandOption>,
) -> Interaction {
    Interaction {
        id: format!("cmd-{name}-{user_id}"),
        token: String::new(),
        kind: InteractionType::ApplicationCommand,
        guild_id: guild_id.to_string(),
        channel_id: "ch-1".to_string(),
        locale: locale.to_string(),
        member: Some(Member {
            guild_id: guild_id.to_string(),
            permissions: perms,
            user: Some(User {
                id: user_id.to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        user: None,
        message: None,
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            id: "cmd-id".to_string(),
            name: name.to_string(),
            options,
            ..Default::default()
        }),
    }
}

fn component_click(
    guild_id: &str,
    user_id: &str,
    perms: u64,
    locale: &str,
    custom_id: &str,
    values: Vec<String>,
) -> Interaction {
    Interaction {
        id: format!("comp-{custom_id}-{user_id}"),
        token: String::new(),
        kind: InteractionType::MessageComponent,
        guild_id: guild_id.to_string(),
        channel_id: "ch-1".to_string(),
        locale: locale.to_string(),
        member: Some(Member {
            guild_id: guild_id.to_string(),
            permissions: perms,
            user: Some(User {
                id: user_id.to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        user: None,
        message: None,
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: custom_id.to_string(),
            component_type: if values.is_empty() { 2 } else { 3 },
            values,
        }),
    }
}

fn modal_submit(
    guild_id: &str,
    user_id: &str,
    perms: u64,
    locale: &str,
    custom_id: &str,
    fields: Vec<(&str, &str)>,
) -> Interaction {
    let components = fields
        .into_iter()
        .map(|(id, val)| {
            vec![ModalInputValue {
                custom_id: id.to_string(),
                value: val.to_string(),
            }]
        })
        .collect();
    Interaction {
        id: format!("modal-{custom_id}-{user_id}"),
        token: String::new(),
        kind: InteractionType::ModalSubmit,
        guild_id: guild_id.to_string(),
        channel_id: "ch-1".to_string(),
        locale: locale.to_string(),
        member: Some(Member {
            guild_id: guild_id.to_string(),
            permissions: perms,
            user: Some(User {
                id: user_id.to_string(),
                ..Default::default()
            }),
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

fn fake_client() -> Arc<FakeClient> {
    let client = Arc::new(FakeClient::new("bot-1"));
    {
        let mut st = client.state.lock().unwrap();
        st.guild_names
            .insert("guild-1".to_string(), "Kekse Test Guild".to_string());
        st.guild_owners
            .insert("guild-1".to_string(), "owner-1".to_string());
        st.member_permissions.insert(
            ("guild-1".to_string(), "mod-1".to_string()),
            Ok(Permissions::MANAGE_GUILD),
        );
        st.member_permissions
            .insert(("guild-1".to_string(), "member-1".to_string()), Ok(0));
    }
    client
}

fn has_button(rows: &[ActionRow], custom_id: &str) -> bool {
    rows.iter().any(|row| {
        row.components.iter().any(|c| match c {
            Component::Button { custom_id: id, .. } => id == custom_id,
            _ => false,
        })
    })
}

fn find_select_option_values(rows: &[ActionRow], custom_id: &str) -> Option<Vec<String>> {
    for row in rows {
        for c in &row.components {
            if let Component::SelectMenu {
                custom_id: id,
                options,
                ..
            } = c
            {
                if id == custom_id {
                    return Some(options.iter().map(|o| o.value.clone()).collect());
                }
            }
        }
    }
    None
}

fn find_channel_select_types(rows: &[ActionRow], custom_id: &str) -> Option<Vec<ChannelType>> {
    for row in rows {
        for c in &row.components {
            if let Component::SelectMenu {
                kind: SelectMenuKind::Channel,
                custom_id: id,
                channel_types,
                ..
            } = c
            {
                if id == custom_id {
                    return Some(channel_types.clone());
                }
            }
        }
    }
    None
}

fn assert_themed(embed: &Embed) {
    assert_eq!(
        embed.color,
        Some(0x12AB34),
        "expected guild theme color on {:?}",
        embed.title
    );
    assert_eq!(
        embed.footer.as_ref().map(|f| f.text.as_str()),
        Some("TV Footer"),
        "expected guild theme footer on {:?}",
        embed.title
    );
}

#[tokio::test]
async fn build_app_and_build_app_from_config_wire_tempvoice() {
    let db1 = open_memory_db();
    let app = build_app(db1, "Kekse");
    let cmds = app.router.commands();
    assert!(
        cmds.iter().any(|c| c.name == "tempvoice"),
        "build_app should register /tempvoice command"
    );
    let settings_cmd = cmds.iter().find(|c| c.name == "settings").unwrap();
    let section_opt = settings_cmd
        .options
        .iter()
        .find(|o| o.name == "section")
        .unwrap();
    assert!(
        section_opt.choices.iter().any(|ch| ch.value == "tempvoice"),
        "/settings section option should include 'tempvoice' choice"
    );
    // Ensure repos/services are accessible and functional
    let s = app.temp_voice_repo.get_settings("guild-1").await.unwrap();
    assert!(!s.enabled);
    let _ = Arc::clone(&app.temp_voice_svc);

    let db2 = open_memory_db();
    let cfg = Config::default();
    let app2 = build_app_from_config(db2, &cfg);
    assert!(
        app2.router.commands().iter().any(|c| c.name == "tempvoice"),
        "build_app_from_config should register /tempvoice command"
    );
    let s2 = app2.temp_voice_repo.get_settings("guild-1").await.unwrap();
    assert!(!s2.enabled);
    let _ = Arc::clone(&app2.temp_voice_svc);
}

#[tokio::test]
async fn settings_overview_and_tempvoice_section_themed_and_localized() {
    let db = open_memory_db();
    let app = build_app(db, "Kekse");
    let client = fake_client();

    app.guilds
        .upsert(GuildSettings {
            guild_id: "guild-1".to_string(),
            embed_color: "#12AB34".to_string(),
            embed_footer: "TV Footer".to_string(),
            ..Default::default()
        })
        .await
        .unwrap();

    // Overview includes TempVoice field and nav_select includes "tempvoice"
    app.router
        .handle_interaction(
            client.clone(),
            slash_cmd(
                "guild-1",
                "mod-1",
                Permissions::MANAGE_GUILD,
                "en-US",
                "settings",
                vec![],
            ),
        )
        .await;
    {
        let resp = client.responses().pop().unwrap();
        let data = resp.resp.data.as_ref().unwrap();
        let embed = &data.embeds[0];
        assert_themed(embed);
        assert!(
            embed.fields.iter().any(|f| f.name.contains("TempVoice")),
            "overview embed should include TempVoice field, got: {:?}",
            embed.fields.iter().map(|f| &f.name).collect::<Vec<_>>()
        );
        let nav_vals = find_select_option_values(&data.components, "settings_ui:nav_select")
            .expect("nav_select should exist");
        assert!(
            nav_vals.contains(&"tempvoice".to_string()),
            "nav_select should include 'tempvoice', got: {nav_vals:?}"
        );
    }

    // /settings section:tempvoice in en, tr, de
    for (loc, expected_back) in [
        ("en-US", "Back to Overview"),
        ("tr", "Genel Bakışa Dön"),
        ("de", "Zurück zur Übersicht"),
    ] {
        app.router
            .handle_interaction(
                client.clone(),
                slash_cmd(
                    "guild-1",
                    "mod-1",
                    Permissions::MANAGE_GUILD,
                    loc,
                    "settings",
                    vec![CommandOption {
                        name: "section".to_string(),
                        value: CommandOptionValue::String("tempvoice".to_string()),
                    }],
                ),
            )
            .await;

        let resp = client.responses().pop().unwrap();
        assert_eq!(
            resp.resp.kind,
            InteractionResponseType::ChannelMessageWithSource
        );
        let data = resp.resp.data.as_ref().unwrap();
        assert_eq!(data.flags, EPHEMERAL_FLAG);
        let embed = &data.embeds[0];
        assert_themed(embed);
        assert!(embed.title.contains("TempVoice"), "title={}", embed.title);
        assert!(
            embed
                .fields
                .iter()
                .any(|f| f.value.contains("OFF") || f.value.contains("🔴")),
            "expected status_badge in section fields: {:?}",
            embed.fields
        );
        assert_eq!(
            find_channel_select_types(&data.components, "settings_ui:tv_creator"),
            Some(vec![ChannelType::GuildVoice])
        );
        assert_eq!(
            find_channel_select_types(&data.components, "settings_ui:tv_category"),
            Some(vec![ChannelType::GuildCategory])
        );
        assert_eq!(
            find_channel_select_types(&data.components, "settings_ui:tv_interface"),
            Some(vec![ChannelType::GuildText])
        );
        assert!(has_button(&data.components, "settings_ui:tv_toggle"));
        assert!(has_button(&data.components, "settings_ui:tv_defaults"));
        assert!(has_button(&data.components, "settings_ui:tv_panel"));
        assert!(has_button(&data.components, "settings_ui:nav:overview"));
        let back_label = data
            .components
            .iter()
            .flat_map(|r| r.components.iter())
            .find_map(|c| match c {
                Component::Button {
                    custom_id, label, ..
                } if custom_id == "settings_ui:nav:overview" => Some(label.as_str()),
                _ => None,
            })
            .unwrap();
        assert_eq!(back_label, expected_back, "locale={loc}");
    }
}

#[tokio::test]
async fn settings_tempvoice_controls_and_modal_end_to_end() {
    let db = open_memory_db();
    let app = build_app(db, "Kekse");
    let client = fake_client();

    // Select creator voice channel
    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                "guild-1",
                "mod-1",
                Permissions::MANAGE_GUILD,
                "en-US",
                "settings_ui:tv_creator",
                vec!["vc-create".to_string()],
            ),
        )
        .await;
    assert_eq!(
        app.temp_voice_repo
            .get_settings("guild-1")
            .await
            .unwrap()
            .creator_channel_id,
        "vc-create"
    );

    // Select target category
    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                "guild-1",
                "mod-1",
                Permissions::MANAGE_GUILD,
                "en-US",
                "settings_ui:tv_category",
                vec!["cat-tv".to_string()],
            ),
        )
        .await;
    assert_eq!(
        app.temp_voice_repo
            .get_settings("guild-1")
            .await
            .unwrap()
            .category_id,
        "cat-tv"
    );

    // Select interface channel
    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                "guild-1",
                "mod-1",
                Permissions::MANAGE_GUILD,
                "en-US",
                "settings_ui:tv_interface",
                vec!["ch-panel".to_string()],
            ),
        )
        .await;
    assert_eq!(
        app.temp_voice_repo
            .get_settings("guild-1")
            .await
            .unwrap()
            .interface_channel_id,
        "ch-panel"
    );

    // Toggle enable ON
    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                "guild-1",
                "mod-1",
                Permissions::MANAGE_GUILD,
                "en-US",
                "settings_ui:tv_toggle",
                vec![],
            ),
        )
        .await;
    assert!(
        app.temp_voice_repo
            .get_settings("guild-1")
            .await
            .unwrap()
            .enabled
    );

    // Click defaults button -> opens modal settings_modal:tv_defaults
    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                "guild-1",
                "mod-1",
                Permissions::MANAGE_GUILD,
                "en-US",
                "settings_ui:tv_defaults",
                vec![],
            ),
        )
        .await;
    {
        let resp = client.responses().pop().unwrap();
        assert_eq!(resp.resp.kind, InteractionResponseType::Modal);
        let data = resp.resp.data.as_ref().unwrap();
        assert_eq!(data.custom_id, "settings_modal:tv_defaults");
    }

    // Submit invalid limit -> rejected ephemerally, settings unchanged
    app.router
        .handle_interaction(
            client.clone(),
            modal_submit(
                "guild-1",
                "mod-1",
                Permissions::MANAGE_GUILD,
                "en-US",
                "settings_modal:tv_defaults",
                vec![
                    ("template", "{user} Hub"),
                    ("limit", "150"),
                    ("bitrate", "64"),
                ],
            ),
        )
        .await;
    {
        let resp = client.responses().pop().unwrap();
        let data = resp.resp.data.as_ref().unwrap();
        assert_eq!(data.flags, EPHEMERAL_FLAG);
        assert!(resp.resp.kind == InteractionResponseType::ChannelMessageWithSource);
    }
    assert_eq!(
        app.temp_voice_repo
            .get_settings("guild-1")
            .await
            .unwrap()
            .default_user_limit,
        0
    );

    // Submit valid defaults -> persisted
    app.router
        .handle_interaction(
            client.clone(),
            modal_submit(
                "guild-1",
                "mod-1",
                Permissions::MANAGE_GUILD,
                "en-US",
                "settings_modal:tv_defaults",
                vec![
                    ("template", "{user} Hub"),
                    ("limit", "12"),
                    ("bitrate", "96"),
                ],
            ),
        )
        .await;
    let updated = app.temp_voice_repo.get_settings("guild-1").await.unwrap();
    assert_eq!(updated.name_template, "{user} Hub");
    assert_eq!(updated.default_user_limit, 12);
    assert_eq!(updated.default_bitrate_kbps, 96);

    // Publish control panel
    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                "guild-1",
                "mod-1",
                Permissions::MANAGE_GUILD,
                "en-US",
                "settings_ui:tv_panel",
                vec![],
            ),
        )
        .await;
    let after_panel = app.temp_voice_repo.get_settings("guild-1").await.unwrap();
    assert!(
        !after_panel.interface_message_id.is_empty(),
        "publishing panel should persist interface_message_id"
    );
    {
        assert!(
            client
                .complex_messages()
                .iter()
                .any(|m| m.channel_id == "ch-panel"),
            "panel message should be sent to interface channel"
        );
    }

    // Toggle enable OFF
    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                "guild-1",
                "mod-1",
                Permissions::MANAGE_GUILD,
                "en-US",
                "settings_ui:tv_toggle",
                vec![],
            ),
        )
        .await;
    assert!(
        !app.temp_voice_repo
            .get_settings("guild-1")
            .await
            .unwrap()
            .enabled
    );
}

#[tokio::test]
async fn non_admin_rejected_on_tempvoice_settings_section_and_toggle() {
    let db = open_memory_db();
    let app = build_app(db, "Kekse");
    let client = fake_client();

    app.router
        .handle_interaction(
            client.clone(),
            slash_cmd(
                "guild-1",
                "member-1",
                0,
                "en-US",
                "settings",
                vec![CommandOption {
                    name: "section".to_string(),
                    value: CommandOptionValue::String("tempvoice".to_string()),
                }],
            ),
        )
        .await;
    {
        let resp = client.responses().pop().unwrap();
        let data = resp.resp.data.as_ref().unwrap();
        assert_eq!(data.flags, EPHEMERAL_FLAG);
        assert!(
            data.content.to_lowercase().contains("permission"),
            "expected permission denial, got: {}",
            data.content
        );
    }

    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                "guild-1",
                "member-1",
                0,
                "en-US",
                "settings_ui:tv_toggle",
                vec![],
            ),
        )
        .await;
    {
        let resp = client.responses().pop().unwrap();
        let data = resp.resp.data.as_ref().unwrap();
        assert_eq!(data.flags, EPHEMERAL_FLAG);
        assert!(
            data.content.to_lowercase().contains("permission"),
            "expected permission denial, got: {}",
            data.content
        );
    }
    assert!(
        !app.temp_voice_repo
            .get_settings("guild-1")
            .await
            .unwrap()
            .enabled
    );
}
