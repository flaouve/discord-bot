mod common;

use std::sync::Arc;

use common::{open_memory_db, FakeClient};
use kekse_bot::bot::{
    ActionRow, ApplicationCommandData, CommandOption, CommandOptionValue, Component, Interaction,
    InteractionData, InteractionResponse, InteractionResponseType, InteractionType, Member,
    MessageComponentData, ModalInputValue, ModalSubmitData, Permissions, User,
};
use kekse_bot::build_app_from_config;
use kekse_bot::config::{Config, FeedbackConfig};
use kekse_bot::feedback::FEEDBACK_MODAL_PREFIX;

const GUILD_ID: &str = "100000000000000070";
const BOT_ID: &str = "100000000000000071";
const ADMIN_ID: &str = "100000000000000072";
const OWNER_ID: &str = "100000000000000099";
const BOT_FB_CHANNEL: &str = "200000000000000071";

fn slash_cmd(name: &str, options: Vec<CommandOption>) -> Interaction {
    Interaction {
        id: format!("cmd-{name}"),
        token: "tok".to_string(),
        kind: InteractionType::ApplicationCommand,
        guild_id: GUILD_ID.to_string(),
        channel_id: "ch-1".to_string(),
        member: Some(Member {
            guild_id: GUILD_ID.to_string(),
            permissions: Permissions::MANAGE_GUILD,
            user: Some(User {
                id: ADMIN_ID.to_string(),
                username: "admin-user".to_string(),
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

fn component_click(custom_id: &str, values: Vec<String>) -> Interaction {
    Interaction {
        id: format!("comp-{custom_id}"),
        token: "tok".to_string(),
        kind: InteractionType::MessageComponent,
        guild_id: GUILD_ID.to_string(),
        channel_id: "ch-1".to_string(),
        member: Some(Member {
            guild_id: GUILD_ID.to_string(),
            permissions: Permissions::MANAGE_GUILD,
            user: Some(User {
                id: ADMIN_ID.to_string(),
                username: "admin-user".to_string(),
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

fn bot_feedback_modal_submit(subject: &str, message: &str) -> Interaction {
    Interaction {
        id: "modal-bot-fb".to_string(),
        token: "tok".to_string(),
        kind: InteractionType::ModalSubmit,
        guild_id: GUILD_ID.to_string(),
        channel_id: "ch-1".to_string(),
        member: Some(Member {
            guild_id: GUILD_ID.to_string(),
            permissions: 0,
            user: Some(User {
                id: "user-1".to_string(),
                username: "reporter".to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        data: InteractionData::ModalSubmit(ModalSubmitData {
            custom_id: format!("{FEEDBACK_MODAL_PREFIX}submit:bot"),
            components: vec![
                vec![ModalInputValue {
                    custom_id: "subject".to_string(),
                    value: subject.to_string(),
                }],
                vec![ModalInputValue {
                    custom_id: "message".to_string(),
                    value: message.to_string(),
                }],
            ],
        }),
        ..Default::default()
    }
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

fn test_config(bot_feedback_channel_id: &str) -> Config {
    Config {
        bot_name: "Kekse".to_string(),
        feedback: FeedbackConfig {
            bot_feedback_channel_id: bot_feedback_channel_id.to_string(),
            bot_owner_id: String::new(),
        },
        ..Default::default()
    }
}

#[tokio::test]
async fn build_app_from_config_registers_feedback_and_wires_repo_and_svc() {
    let db = open_memory_db();
    let cfg = test_config(BOT_FB_CHANNEL);
    let app = build_app_from_config(db, &cfg);

    let has_feedback_cmd = app.router.commands().iter().any(|c| c.name == "feedback");
    assert!(
        has_feedback_cmd,
        "expected /feedback to be registered in router"
    );

    assert_eq!(app.feedback_repo.count_by_guild(GUILD_ID).await.unwrap(), 0);
    let _svc = app.feedback_svc.clone();
}

#[tokio::test]
async fn build_app_from_config_forwards_bot_feedback_channel_id() {
    let db = open_memory_db();
    let cfg = test_config(BOT_FB_CHANNEL);
    let app = build_app_from_config(db, &cfg);
    let client = Arc::new(FakeClient::new(BOT_ID));

    app.router
        .handle_interaction(
            client.clone(),
            bot_feedback_modal_submit("Crash report", "Steps to reproduce"),
        )
        .await;

    let embeds = client.embeds();
    assert_eq!(
        embeds.len(),
        1,
        "expected embed posted to bot feedback channel"
    );
    assert_eq!(embeds[0].channel_id, BOT_FB_CHANNEL);
    assert!(embeds[0].embed.description.contains("Steps to reproduce"));
}

#[tokio::test]
async fn build_app_from_config_forwards_bot_owner_id() {
    let db = open_memory_db();
    let mut cfg = test_config("");
    cfg.feedback.bot_owner_id = OWNER_ID.to_string();
    let app = build_app_from_config(db, &cfg);
    let client = Arc::new(FakeClient::new(BOT_ID));

    app.router
        .handle_interaction(
            client.clone(),
            bot_feedback_modal_submit("Owner DM", "Forwarded via config"),
        )
        .await;

    let dms = client.user_dms();
    assert_eq!(
        dms.len(),
        1,
        "expected DM embed sent to configured bot_owner_id"
    );
    assert_eq!(dms[0].user_id, OWNER_ID);
    assert!(dms[0].embed.description.contains("Forwarded via config"));
}

#[tokio::test]
async fn help_includes_feedback_under_utility() {
    let db = open_memory_db();
    let cfg = test_config("");
    let app = build_app_from_config(db, &cfg);
    let client = Arc::new(FakeClient::new(BOT_ID));

    app.router
        .handle_interaction(client.clone(), slash_cmd("help", vec![]))
        .await;

    let resp = last_response(&client);
    let data = resp.data.expect("help response data");
    let utility = data.embeds[0]
        .fields
        .iter()
        .find(|f| f.name == "Utility")
        .expect("Utility field in /help");
    assert!(
        utility.value.contains("/feedback"),
        "expected /feedback in Utility field, got: {}",
        utility.value
    );
}

#[tokio::test]
async fn settings_section_feedback_and_nav_select_round_trip() {
    let db = open_memory_db();
    let cfg = test_config("");
    let app = build_app_from_config(db, &cfg);
    let client = Arc::new(FakeClient::new(BOT_ID));

    // 1. /settings section:feedback opens Feedback — Manager
    app.router
        .handle_interaction(
            client.clone(),
            slash_cmd(
                "settings",
                vec![CommandOption {
                    name: "section".to_string(),
                    value: CommandOptionValue::String("feedback".to_string()),
                }],
            ),
        )
        .await;

    let direct_resp = last_response(&client);
    assert_eq!(
        direct_resp.kind,
        InteractionResponseType::ChannelMessageWithSource
    );
    let direct_data = direct_resp.data.expect("feedback section data");
    assert_eq!(direct_data.embeds[0].title, "Feedback — Manager");
    assert!(
        has_button(&direct_data.components, "settings_ui:nav:overview"),
        "expected Back to Settings button on Feedback — Manager"
    );

    // 2. /settings overview nav_select contains "feedback"
    app.router
        .handle_interaction(client.clone(), slash_cmd("settings", vec![]))
        .await;

    let overview_data = last_response(&client).data.expect("overview data");
    let options = find_select_option_values(&overview_data.components, "settings_ui:nav_select")
        .expect("nav_select dropdown on overview");
    assert!(
        options.iter().any(|v| v == "feedback"),
        "expected feedback option in nav_select, got: {options:?}"
    );

    // 3. Selecting feedback via settings_ui:nav_select updates message to Feedback — Manager
    app.router
        .handle_interaction(
            client.clone(),
            component_click("settings_ui:nav_select", vec!["feedback".to_string()]),
        )
        .await;

    let select_resp = last_response(&client);
    assert_eq!(select_resp.kind, InteractionResponseType::UpdateMessage);
    let select_data = select_resp.data.expect("select feedback data");
    assert_eq!(select_data.embeds[0].title, "Feedback — Manager");

    // 4. Clicking Back to Settings returns to settings overview
    app.router
        .handle_interaction(
            client.clone(),
            component_click("settings_ui:nav:overview", vec![]),
        )
        .await;

    let back_resp = last_response(&client);
    assert_eq!(back_resp.kind, InteractionResponseType::UpdateMessage);
    let back_data = back_resp.data.expect("back to overview data");
    assert!(
        back_data.embeds[0].title.contains("Settings — Overview"),
        "expected overview title, got: {}",
        back_data.embeds[0].title
    );
}
