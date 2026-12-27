mod common;

use std::sync::Arc;

use common::{open_memory_db, FakeClient};
use kekse_bot::bot::{
    ActionRow, ApplicationCommandData, CommandOption, CommandOptionValue, Component, Interaction,
    InteractionData, InteractionResponse, InteractionResponseType, InteractionType, Member,
    MessageComponentData, Permissions, User,
};
use kekse_bot::build_app_from_config;
use kekse_bot::config::Config;
use kekse_bot::store::{ButtonRolePanel, NewButtonRolePanel};

const GUILD_ID: &str = "100000000000000080";
const BOT_ID: &str = "100000000000000081";
const OWNER_ID: &str = "100000000000000082";
const ADMIN_ID: &str = "100000000000000083";
const ROLE_A: &str = "300000000000000001";
const ROLE_B: &str = "300000000000000002";

fn slash_cmd(user_id: &str, perms: u64, name: &str, options: Vec<CommandOption>) -> Interaction {
    Interaction {
        id: format!("cmd-{name}-{user_id}"),
        token: "tok".to_string(),
        kind: InteractionType::ApplicationCommand,
        guild_id: GUILD_ID.to_string(),
        channel_id: "ch-1".to_string(),
        member: Some(Member {
            guild_id: GUILD_ID.to_string(),
            permissions: perms,
            user: Some(User {
                id: user_id.to_string(),
                username: format!("user-{user_id}"),
                ..Default::default()
            }),
            ..Default::default()
        }),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            id: "cmd-id".to_string(),
            name: name.to_string(),
            options,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn slash_cmd_locale(locale: &str, name: &str) -> Interaction {
    let mut inter = slash_cmd(OWNER_ID, Permissions::ADMINISTRATOR, name, vec![]);
    inter.locale = locale.to_string();
    inter
}

fn component_click(
    user_id: &str,
    perms: u64,
    custom_id: &str,
    values: Vec<String>,
) -> Interaction {
    Interaction {
        id: format!("comp-{custom_id}-{user_id}"),
        token: "tok".to_string(),
        kind: InteractionType::MessageComponent,
        guild_id: GUILD_ID.to_string(),
        channel_id: "ch-1".to_string(),
        member: Some(Member {
            guild_id: GUILD_ID.to_string(),
            permissions: perms,
            user: Some(User {
                id: user_id.to_string(),
                username: format!("user-{user_id}"),
                ..Default::default()
            }),
            ..Default::default()
        }),
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: custom_id.to_string(),
            component_type: if values.is_empty() { 2 } else { 3 },
            values,
        }),
        ..Default::default()
    }
}

fn fake_client() -> Arc<FakeClient> {
    let client = Arc::new(FakeClient::new(BOT_ID));
    {
        let mut st = client.state.lock().unwrap();
        st.guild_names
            .insert(GUILD_ID.to_string(), "Button Roles Test".to_string());
        st.guild_owners
            .insert(GUILD_ID.to_string(), OWNER_ID.to_string());
        st.member_permissions.insert(
            (GUILD_ID.to_string(), OWNER_ID.to_string()),
            Ok(Permissions::ADMINISTRATOR),
        );
        st.member_permissions.insert(
            (GUILD_ID.to_string(), ADMIN_ID.to_string()),
            Ok(Permissions::ADMINISTRATOR),
        );
    }
    client
}

fn last_response(client: &FakeClient) -> InteractionResponse {
    client
        .state
        .lock()
        .unwrap()
        .responses
        .last()
        .expect("expected at least one interaction response")
        .resp
        .clone()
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

#[tokio::test]
async fn build_app_from_config_registers_roles_and_wires_repo_and_svc() {
    let db = open_memory_db();
    let cfg = Config {
        bot_name: "Kekse".to_string(),
        ..Default::default()
    };
    let app = build_app_from_config(db, &cfg);

    let has_roles_cmd = app.router.commands().iter().any(|c| c.name == "roles");
    assert!(has_roles_cmd, "expected /roles to be registered in router");

    let settings_cmd = app
        .router
        .commands()
        .into_iter()
        .find(|c| c.name == "settings")
        .expect("expected /settings command");
    let section_opt = settings_cmd
        .options
        .iter()
        .find(|o| o.name == "section")
        .expect("expected section option on /settings");
    assert!(
        section_opt.choices.iter().any(|c| c.value == "roles"),
        "expected 'roles' choice in /settings section option"
    );

    assert_eq!(
        app.button_roles_repo
            .list_panels(GUILD_ID)
            .await
            .unwrap()
            .len(),
        0
    );
    let _svc = app.button_roles_svc.clone();
}

#[tokio::test]
async fn settings_section_roles_owner_allowed_and_non_owner_admin_rejected() {
    let db = open_memory_db();
    let cfg = Config {
        bot_name: "Kekse".to_string(),
        ..Default::default()
    };
    let app = build_app_from_config(db, &cfg);
    let client = fake_client();

    // Non-owner ADMINISTRATOR must be rejected
    app.router
        .handle_interaction(
            client.clone(),
            slash_cmd(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "settings",
                vec![CommandOption {
                    name: "section".to_string(),
                    value: CommandOptionValue::String("roles".to_string()),
                }],
            ),
        )
        .await;
    let denied = last_response(&client).data.expect("denied response data");
    assert!(
        denied.content.to_lowercase().contains("owner"),
        "expected owner-only error for non-owner admin, got: {}",
        denied.content
    );

    // Server owner opens Button Roles — Manager
    app.router
        .handle_interaction(
            client.clone(),
            slash_cmd(
                OWNER_ID,
                Permissions::ADMINISTRATOR,
                "settings",
                vec![CommandOption {
                    name: "section".to_string(),
                    value: CommandOptionValue::String("roles".to_string()),
                }],
            ),
        )
        .await;
    let direct_resp = last_response(&client);
    assert_eq!(
        direct_resp.kind,
        InteractionResponseType::ChannelMessageWithSource
    );
    let direct_data = direct_resp.data.expect("roles section data");
    assert_eq!(direct_data.embeds[0].title, "Button Roles — Manager");
    assert!(
        has_button(&direct_data.components, "settings_ui:nav:overview"),
        "expected Back to Settings button on Button Roles — Manager"
    );
}

#[tokio::test]
async fn settings_overview_nav_select_and_summary_include_button_roles() {
    let db = open_memory_db();
    let cfg = Config {
        bot_name: "Kekse".to_string(),
        ..Default::default()
    };
    let app = build_app_from_config(db, &cfg);
    let client = fake_client();

    let _panel: ButtonRolePanel = app
        .button_roles_repo
        .create_panel(NewButtonRolePanel {
            guild_id: GUILD_ID.to_string(),
            slug: "colors".to_string(),
            title: "Colors".to_string(),
            description: "Pick a color".to_string(),
            color_hex: String::new(),
            created_by: OWNER_ID.to_string(),
        })
        .await
        .unwrap();
    app.button_roles_repo
        .add_link(GUILD_ID, ROLE_A, ROLE_B, true)
        .await
        .unwrap();

    // Overview nav_select contains "roles"
    app.router
        .handle_interaction(
            client.clone(),
            slash_cmd(OWNER_ID, Permissions::ADMINISTRATOR, "settings", vec![]),
        )
        .await;
    let overview_data = last_response(&client).data.expect("overview data");
    let options = find_select_option_values(&overview_data.components, "settings_ui:nav_select")
        .expect("nav_select dropdown on overview");
    assert!(
        options.iter().any(|v| v == "roles"),
        "expected 'roles' option in nav_select, got: {options:?}"
    );
    let roles_field = overview_data.embeds[0]
        .fields
        .iter()
        .find(|f| f.name.contains("Button Roles"))
        .expect("expected Button Roles summary field on overview");
    assert!(
        roles_field.value.contains("**1**"),
        "expected panel/link count in summary field, got: {}",
        roles_field.value
    );

    // Selecting "roles" via nav_select rejects non-owner admin
    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "settings_ui:nav_select",
                vec!["roles".to_string()],
            ),
        )
        .await;
    let denied_select = last_response(&client).data.expect("denied select data");
    assert!(
        denied_select.content.to_lowercase().contains("owner"),
        "expected owner-only error for non-owner nav_select, got: {}",
        denied_select.content
    );

    // Selecting "roles" via nav_select updates message for owner
    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                OWNER_ID,
                Permissions::ADMINISTRATOR,
                "settings_ui:nav_select",
                vec!["roles".to_string()],
            ),
        )
        .await;
    let select_resp = last_response(&client);
    assert_eq!(select_resp.kind, InteractionResponseType::UpdateMessage);
    let select_data = select_resp.data.expect("select roles data");
    assert_eq!(select_data.embeds[0].title, "Button Roles — Manager");
}

#[tokio::test]
async fn help_documents_roles_in_en_tr_de() {
    let db = open_memory_db();
    let cfg = Config {
        bot_name: "Kekse".to_string(),
        ..Default::default()
    };
    let app = build_app_from_config(db, &cfg);
    let client = fake_client();

    for (locale, field_name) in [
        ("en-US", "Onboarding & Roles"),
        ("tr", "Karşılama ve Roller"),
        ("de", "Begrüßung & Rollen"),
    ] {
        app.router
            .handle_interaction(client.clone(), slash_cmd_locale(locale, "help"))
            .await;
        let data = last_response(&client).data.expect("help data");
        let field = data.embeds[0]
            .fields
            .iter()
            .find(|f| f.name == field_name)
            .unwrap_or_else(|| panic!("expected field '{field_name}' for locale {locale}"));
        assert!(
            field.value.contains("/roles"),
            "expected /roles in '{field_name}' for locale {locale}, got: {}",
            field.value
        );
    }
}
