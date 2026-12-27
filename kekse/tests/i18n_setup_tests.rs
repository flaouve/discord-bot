mod common;

use std::sync::Arc;

use common::{open_memory_db, FakeClient};
use kekse_bot::bot::router::Router;
use kekse_bot::bot::types::{
    ActionRow, ApplicationCommandData, ButtonStyle, CommandOption, CommandOptionValue, Component,
    Embed, Interaction, InteractionData, InteractionResponse, InteractionResponseType,
    InteractionType, Member, Message, MessageComponentData, ModalSubmitData, Permissions, RoleInfo,
    User,
};
use kekse_bot::feedback::FeedbackService;
use kekse_bot::onboarding;
use kekse_bot::rules;
use kekse_bot::setup;
use kekse_bot::store::{FeedbackRepo, GuildRepo, LogRepo, RuleRepo};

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
        st.member_positions.insert(
            ("guild-1".to_string(), "admin-1".to_string()),
            Ok((90, true)),
        );
        st.roles.insert(
            ("guild-1".to_string(), "123456789012345678".to_string()),
            Ok(RoleInfo {
                id: "123456789012345678".to_string(),
                name: "Gamer".to_string(),
                position: 10,
                permissions: 0,
                managed: false,
            }),
        );
    }
    Arc::new(client)
}

fn cmd_interaction(locale: &str, perm: u64, name: &str, opts: Vec<CommandOption>) -> Interaction {
    Interaction {
        id: "int-cmd-1".to_string(),
        token: "tok-1".to_string(),
        kind: InteractionType::ApplicationCommand,
        guild_id: "guild-1".to_string(),
        channel_id: "ch-1".to_string(),
        locale: locale.to_string(),
        member: Some(Member {
            guild_id: "guild-1".to_string(),
            user: Some(User {
                id: "admin-1".to_string(),
                username: "alice".to_string(),
                ..Default::default()
            }),
            permissions: perm,
            ..Default::default()
        }),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            id: "cmd-1".to_string(),
            name: name.to_string(),
            options: opts,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn comp_interaction(
    locale: &str,
    perm: u64,
    custom_id: &str,
    values: &[&str],
    message: Option<Message>,
) -> Interaction {
    Interaction {
        id: "int-comp-1".to_string(),
        token: "tok-1".to_string(),
        kind: InteractionType::MessageComponent,
        guild_id: "guild-1".to_string(),
        channel_id: "ch-1".to_string(),
        locale: locale.to_string(),
        member: Some(Member {
            guild_id: "guild-1".to_string(),
            user: Some(User {
                id: "admin-1".to_string(),
                username: "alice".to_string(),
                ..Default::default()
            }),
            permissions: perm,
            ..Default::default()
        }),
        message,
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: custom_id.to_string(),
            values: values.iter().map(|s| s.to_string()).collect(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn modal_interaction(locale: &str, perm: u64, custom_id: &str) -> Interaction {
    Interaction {
        id: "int-mod-1".to_string(),
        token: "tok-1".to_string(),
        kind: InteractionType::ModalSubmit,
        guild_id: "guild-1".to_string(),
        channel_id: "ch-1".to_string(),
        locale: locale.to_string(),
        member: Some(Member {
            guild_id: "guild-1".to_string(),
            user: Some(User {
                id: "admin-1".to_string(),
                username: "alice".to_string(),
                ..Default::default()
            }),
            permissions: perm,
            ..Default::default()
        }),
        data: InteractionData::ModalSubmit(ModalSubmitData {
            custom_id: custom_id.to_string(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn str_opt(name: &str, value: &str) -> CommandOption {
    CommandOption {
        name: name.to_string(),
        value: CommandOptionValue::String(value.to_string()),
    }
}

fn last_response(client: &FakeClient) -> InteractionResponse {
    client
        .state
        .lock()
        .unwrap()
        .responses
        .last()
        .map(|r| r.resp.clone())
        .expect("expected an interaction response")
}

fn last_embed(client: &FakeClient) -> Embed {
    last_response(client)
        .data
        .expect("response data")
        .embeds
        .into_iter()
        .next()
        .expect("expected an embed")
}

fn last_content(client: &FakeClient) -> String {
    last_response(client).data.expect("response data").content
}

fn assert_component_bounds(resp: &InteractionResponse) {
    let Some(data) = resp.data.as_ref() else {
        return;
    };
    if resp.kind == InteractionResponseType::Modal {
        assert!(
            data.title.chars().count() <= 45,
            "modal title too long ({}): {}",
            data.title.chars().count(),
            data.title
        );
    }
    for embed in &data.embeds {
        assert!(
            embed.title.chars().count() <= 256,
            "embed title too long: {}",
            embed.title
        );
        for f in &embed.fields {
            assert!(
                f.name.chars().count() <= 256,
                "field name too long: {}",
                f.name
            );
        }
    }
    for row in &data.components {
        for comp in &row.components {
            match comp {
                Component::Button { label, .. } => {
                    assert!(
                        label.chars().count() <= 80,
                        "button label too long ({}): {}",
                        label.chars().count(),
                        label
                    );
                }
                Component::SelectMenu {
                    placeholder,
                    options,
                    ..
                } => {
                    assert!(
                        placeholder.chars().count() <= 100,
                        "placeholder too long: {}",
                        placeholder
                    );
                    for opt in options {
                        assert!(
                            opt.label.chars().count() <= 100,
                            "option label too long: {}",
                            opt.label
                        );
                    }
                }
                Component::TextInput { label, .. } => {
                    assert!(
                        label.chars().count() <= 45,
                        "text input label too long ({}): {}",
                        label.chars().count(),
                        label
                    );
                }
            }
        }
    }
}

#[tokio::test]
async fn i18n_rules_manage_panel_modals_and_view_refresh() {
    let db = open_memory_db();
    let rules_repo = Arc::new(RuleRepo::new(db.clone()));
    let guilds = Arc::new(GuildRepo::new(db));
    let _ = rules_repo.add_auto("guild-1", "Be kind").await.unwrap();

    let router = Router::new();
    rules::register(&router, rules_repo, guilds);
    let client = make_fake_client();

    // EN fallback
    router
        .handle_interaction(
            client.clone(),
            cmd_interaction("", Permissions::MANAGE_GUILD, "rules-manage", vec![]),
        )
        .await;
    assert_eq!(last_embed(&client).title, "Server Rules — Manager");
    assert_component_bounds(&last_response(&client));

    // TR
    router
        .handle_interaction(
            client.clone(),
            cmd_interaction("tr", Permissions::MANAGE_GUILD, "rules-manage", vec![]),
        )
        .await;
    let tr_embed = last_embed(&client);
    assert!(
        tr_embed.title.contains("Yönetici") || tr_embed.title.contains("Sunucu Kuralları"),
        "expected TR title, got: {}",
        tr_embed.title
    );
    assert_component_bounds(&last_response(&client));

    // DE-AT
    router
        .handle_interaction(
            client.clone(),
            cmd_interaction("de-AT", Permissions::MANAGE_GUILD, "rules-manage", vec![]),
        )
        .await;
    let de_embed = last_embed(&client);
    assert!(
        de_embed.title.contains("Serverregeln") || de_embed.title.contains("Verwaltung"),
        "expected DE title, got: {}",
        de_embed.title
    );
    assert_component_bounds(&last_response(&client));

    // DE-AT user clicking "view" button on rules manager returns German view panel (not hardcoded EN)
    router
        .handle_interaction(
            client.clone(),
            comp_interaction(
                "de-AT",
                Permissions::MANAGE_GUILD,
                "rules_ui:view",
                &[],
                None,
            ),
        )
        .await;
    let de_view = last_embed(&client);
    assert_eq!(de_view.title, "Serverregeln");
    assert!(
        de_view
            .footer
            .as_ref()
            .is_some_and(|f| f.text.contains("Regel")),
        "expected DE rule count footer, got: {:?}",
        de_view.footer
    );
    assert_component_bounds(&last_response(&client));

    // TR add modal
    router
        .handle_interaction(
            client.clone(),
            comp_interaction(
                "tr",
                Permissions::MANAGE_GUILD,
                "rules_ui:add_modal",
                &[],
                None,
            ),
        )
        .await;
    let tr_modal = last_response(&client);
    assert_eq!(tr_modal.kind, InteractionResponseType::Modal);
    assert!(
        tr_modal.data.as_ref().unwrap().title.contains("Kural"),
        "expected TR modal title, got: {}",
        tr_modal.data.as_ref().unwrap().title
    );
    assert_component_bounds(&tr_modal);

    // Permission denied in TR & DE
    router
        .handle_interaction(
            client.clone(),
            cmd_interaction("tr", 0, "rules-manage", vec![]),
        )
        .await;
    assert!(
        last_content(&client).contains("yetkiniz") || last_content(&client).contains("izniniz"),
        "expected TR perm error, got: {}",
        last_content(&client)
    );
    router
        .handle_interaction(
            client.clone(),
            cmd_interaction("de-AT", 0, "rules-manage", vec![]),
        )
        .await;
    assert!(
        last_content(&client).contains("Berechtigung"),
        "expected DE perm error, got: {}",
        last_content(&client)
    );

    // Empty modal submit error in DE-AT
    router
        .handle_interaction(
            client.clone(),
            modal_interaction("de-AT", Permissions::MANAGE_GUILD, "rules_modal:add"),
        )
        .await;
    assert!(
        last_content(&client).contains("Regeltext") || last_content(&client).contains("leer"),
        "expected DE empty rule error, got: {}",
        last_content(&client)
    );
}

#[tokio::test]
async fn i18n_rolemenu_and_toggle_responses() {
    let db = open_memory_db();
    let guilds = Arc::new(GuildRepo::new(db));
    let router = Router::new();
    onboarding::register(&router, guilds);
    let client = make_fake_client();

    // EN fallback
    router
        .handle_interaction(
            client.clone(),
            cmd_interaction(
                "",
                Permissions::MANAGE_ROLES,
                "rolemenu",
                vec![str_opt("roles", "123456789012345678")],
            ),
        )
        .await;
    assert_eq!(last_content(&client), "Role menu posted.");

    // TR success
    router
        .handle_interaction(
            client.clone(),
            cmd_interaction(
                "tr",
                Permissions::MANAGE_ROLES,
                "rolemenu",
                vec![str_opt("roles", "123456789012345678")],
            ),
        )
        .await;
    assert!(
        last_content(&client).contains("Rol menüsü"),
        "expected TR rolemenu posted, got: {}",
        last_content(&client)
    );

    // DE-AT success
    router
        .handle_interaction(
            client.clone(),
            cmd_interaction(
                "de-AT",
                Permissions::MANAGE_ROLES,
                "rolemenu",
                vec![str_opt("roles", "123456789012345678")],
            ),
        )
        .await;
    assert!(
        last_content(&client).contains("Rollenmenü"),
        "expected DE rolemenu posted, got: {}",
        last_content(&client)
    );

    // Role toggle button add in TR & DE-AT
    let msg = Message {
        id: "msg-1".to_string(),
        components: vec![ActionRow {
            components: vec![Component::Button {
                custom_id: "role_toggle:123456789012345678".to_string(),
                label: "Gamer".to_string(),
                style: ButtonStyle::Primary,
                disabled: false,
                url: None,
            }],
        }],
        ..Default::default()
    };

    router
        .handle_interaction(
            client.clone(),
            comp_interaction(
                "tr",
                0,
                "role_toggle:123456789012345678",
                &[],
                Some(msg.clone()),
            ),
        )
        .await;
    assert!(
        last_content(&client).contains("eklendi"),
        "expected TR role added, got: {}",
        last_content(&client)
    );

    router
        .handle_interaction(
            client.clone(),
            comp_interaction("de-AT", 0, "role_toggle:123456789012345678", &[], Some(msg)),
        )
        .await;
    assert!(
        last_content(&client).contains("entfernt") || last_content(&client).contains("hinzugefügt"),
        "expected DE role toggle message, got: {}",
        last_content(&client)
    );

    // Invalid button in TR
    router
        .handle_interaction(
            client.clone(),
            comp_interaction("tr", 0, "role_toggle:not-a-snowflake", &[], None),
        )
        .await;
    assert!(
        last_content(&client).contains("Geçersiz") || last_content(&client).contains("geçerli"),
        "expected TR invalid button error, got: {}",
        last_content(&client)
    );
}

#[tokio::test]
async fn i18n_setup_wizard_and_settings_panels() {
    let db = open_memory_db();
    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let logs = Arc::new(LogRepo::new(db));
    let router = Router::new();
    setup::register_with_logs(&router, guilds, Some(logs), "Kekse");
    let client = make_fake_client();

    // /setup EN fallback
    router
        .handle_interaction(
            client.clone(),
            cmd_interaction("", Permissions::MANAGE_GUILD, "setup", vec![]),
        )
        .await;
    assert!(last_embed(&client).title.contains("Setup Wizard [1/4]"));
    assert_component_bounds(&last_response(&client));

    // /setup TR
    router
        .handle_interaction(
            client.clone(),
            cmd_interaction("tr", Permissions::MANAGE_GUILD, "setup", vec![]),
        )
        .await;
    assert!(
        last_embed(&client).title.contains("Kurulum Sihirbazı"),
        "expected TR setup title, got: {}",
        last_embed(&client).title
    );
    assert_component_bounds(&last_response(&client));

    // /setup DE-AT
    router
        .handle_interaction(
            client.clone(),
            cmd_interaction("de-AT", Permissions::MANAGE_GUILD, "setup", vec![]),
        )
        .await;
    assert!(
        last_embed(&client).title.contains("Einrichtungsassistent"),
        "expected DE setup title, got: {}",
        last_embed(&client).title
    );
    assert_component_bounds(&last_response(&client));

    // /settings overview EN / TR / DE-AT
    router
        .handle_interaction(
            client.clone(),
            cmd_interaction("", Permissions::MANAGE_GUILD, "settings", vec![]),
        )
        .await;
    assert_eq!(last_embed(&client).title, "Kekse Settings — Overview");

    router
        .handle_interaction(
            client.clone(),
            cmd_interaction("tr", Permissions::MANAGE_GUILD, "settings", vec![]),
        )
        .await;
    assert!(
        last_embed(&client).title.contains("Ayarlar")
            && last_embed(&client).title.contains("Genel Bakış"),
        "expected TR settings overview title, got: {}",
        last_embed(&client).title
    );
    assert_component_bounds(&last_response(&client));

    router
        .handle_interaction(
            client.clone(),
            cmd_interaction("de-AT", Permissions::MANAGE_GUILD, "settings", vec![]),
        )
        .await;
    assert!(
        last_embed(&client).title.contains("Einstellungen")
            && last_embed(&client).title.contains("Übersicht"),
        "expected DE settings overview title, got: {}",
        last_embed(&client).title
    );
    assert_component_bounds(&last_response(&client));

    // /settings section=logging in TR & DE-AT
    router
        .handle_interaction(
            client.clone(),
            cmd_interaction(
                "tr",
                Permissions::MANAGE_GUILD,
                "settings",
                vec![str_opt("section", "logging")],
            ),
        )
        .await;
    assert!(
        last_embed(&client).title.contains("Kayıt") || last_embed(&client).title.contains("Günlük"),
        "expected TR logging title, got: {}",
        last_embed(&client).title
    );
    assert_component_bounds(&last_response(&client));

    router
        .handle_interaction(
            client.clone(),
            cmd_interaction(
                "de-AT",
                Permissions::MANAGE_GUILD,
                "settings",
                vec![str_opt("section", "logging")],
            ),
        )
        .await;
    assert!(
        last_embed(&client).title.contains("Protokollierung")
            || last_embed(&client).title.contains("Ereignis"),
        "expected DE logging title, got: {}",
        last_embed(&client).title
    );
    assert_component_bounds(&last_response(&client));

    // /settings section=profile in TR & DE-AT
    router
        .handle_interaction(
            client.clone(),
            cmd_interaction(
                "tr",
                Permissions::MANAGE_GUILD,
                "settings",
                vec![str_opt("section", "profile")],
            ),
        )
        .await;
    assert!(
        last_embed(&client).title.contains("Profil"),
        "expected TR profile title, got: {}",
        last_embed(&client).title
    );

    router
        .handle_interaction(
            client.clone(),
            cmd_interaction(
                "de-AT",
                Permissions::MANAGE_GUILD,
                "settings",
                vec![str_opt("section", "profile")],
            ),
        )
        .await;
    assert!(
        last_embed(&client).title.contains("Bot-Profil"),
        "expected DE profile title, got: {}",
        last_embed(&client).title
    );

    // /embed in EN, TR, DE-AT
    router
        .handle_interaction(
            client.clone(),
            cmd_interaction(
                "",
                Permissions::MANAGE_GUILD,
                "embed",
                vec![str_opt("title", "Hi"), str_opt("description", "Body")],
            ),
        )
        .await;
    assert_eq!(last_content(&client), "Announcement embed sent to <#ch-1>.");

    router
        .handle_interaction(
            client.clone(),
            cmd_interaction(
                "tr",
                Permissions::MANAGE_GUILD,
                "embed",
                vec![
                    str_opt("title", "Merhaba"),
                    str_opt("description", "İçerik"),
                ],
            ),
        )
        .await;
    assert!(
        last_content(&client).contains("gönderildi"),
        "expected TR embed sent, got: {}",
        last_content(&client)
    );

    router
        .handle_interaction(
            client.clone(),
            cmd_interaction(
                "de-AT",
                Permissions::MANAGE_GUILD,
                "embed",
                vec![str_opt("title", "Hallo"), str_opt("description", "Inhalt")],
            ),
        )
        .await;
    assert!(
        last_content(&client).contains("gesendet"),
        "expected DE embed sent, got: {}",
        last_content(&client)
    );
}

#[tokio::test]
async fn i18n_feedback_manager_panel() {
    let db = open_memory_db();
    let fb_repo = Arc::new(FeedbackRepo::new(db.clone()));
    let guilds = Arc::new(GuildRepo::new(db));
    let svc = FeedbackService::new(fb_repo, guilds, "Kekse");
    let client = make_fake_client();

    // EN
    let en_int = cmd_interaction("", Permissions::MANAGE_GUILD, "settings", vec![]);
    svc.open_manage_panel(client.as_ref(), &en_int, false, "")
        .await;
    assert_eq!(last_embed(&client).title, "Feedback — Manager");
    assert_component_bounds(&last_response(&client));

    // TR
    let tr_int = cmd_interaction("tr", Permissions::MANAGE_GUILD, "settings", vec![]);
    svc.open_manage_panel(client.as_ref(), &tr_int, false, "")
        .await;
    let tr_embed = last_embed(&client);
    assert!(
        tr_embed.title.contains("Geri Bildirim"),
        "expected TR feedback manager title, got: {}",
        tr_embed.title
    );
    assert_component_bounds(&last_response(&client));

    // DE-AT
    let de_int = cmd_interaction("de-AT", Permissions::MANAGE_GUILD, "settings", vec![]);
    svc.open_manage_panel(client.as_ref(), &de_int, false, "")
        .await;
    let de_embed = last_embed(&client);
    assert!(
        de_embed.title.contains("Feedback") && de_embed.title.contains("Verwaltung"),
        "expected DE feedback manager title, got: {}",
        de_embed.title
    );
    assert_component_bounds(&last_response(&client));

    // Permission denied in TR
    let no_perm = cmd_interaction("tr", 0, "settings", vec![]);
    svc.open_manage_panel(client.as_ref(), &no_perm, false, "")
        .await;
    assert!(
        last_content(&client).contains("iznine") || last_content(&client).contains("yetkiniz"),
        "expected TR feedback perm error, got: {}",
        last_content(&client)
    );
}
