mod common;

use std::sync::Arc;

use common::{open_memory_db, FakeClient};
use kekse_bot::bot::DiscordError;
use kekse_bot::bot::{
    ApplicationCommandData, ButtonStyle, ChannelType, Component, Interaction, InteractionData,
    InteractionResponse, InteractionResponseType, InteractionType, Member, MessageComponentData,
    ModalInputValue, ModalSubmitData, Permissions, Router, SelectMenuKind, TextInputStyle, User,
    DEFAULT_EMBED_COLOR, EPHEMERAL_FLAG,
};
use kekse_bot::feedback::{
    register_service, register_with_config, FeedbackService, FEEDBACK_MGR_UI_PREFIX,
    FEEDBACK_MODAL_PREFIX, FEEDBACK_UI_PREFIX,
};
use kekse_bot::store::{FeedbackRepo, FeedbackTarget, GuildRepo, GuildSettings, NewFeedback};

const GUILD_ID: &str = "100000000000000050";
const BOT_ID: &str = "100000000000000051";
const ADMIN_ID: &str = "100000000000000052";
const USER_ID: &str = "100000000000000053";
const OWNER_ID: &str = "100000000000000099";
const CH_SERVER_FB: &str = "200000000000000050";
const CH_BOT_FB: &str = "200000000000000051";

struct TestHarness {
    client: Arc<FakeClient>,
    router: Arc<Router>,
    svc: Arc<FeedbackService>,
    feedback: Arc<FeedbackRepo>,
    guilds: Arc<GuildRepo>,
}

async fn setup_harness(server_channel: &str, bot_channel: &str) -> TestHarness {
    let db = open_memory_db();
    let feedback = Arc::new(FeedbackRepo::new(db.clone()));
    let guilds = Arc::new(GuildRepo::new(db.clone()));

    guilds
        .upsert(GuildSettings {
            guild_id: GUILD_ID.to_string(),
            feedback_channel_id: server_channel.to_string(),
            embed_color: "#FF8800".to_string(),
            embed_footer: "Custom Feedback Footer".to_string(),
            ..Default::default()
        })
        .await
        .unwrap();

    let client = Arc::new(FakeClient::new(BOT_ID));
    client
        .state
        .lock()
        .unwrap()
        .channel_guilds
        .insert(CH_SERVER_FB.to_string(), Ok(GUILD_ID.to_string()));
    let router = Arc::new(Router::new());
    let svc = register_with_config(
        &router,
        feedback.clone(),
        guilds.clone(),
        "Kekse",
        bot_channel,
        DEFAULT_EMBED_COLOR,
    );

    TestHarness {
        client,
        router,
        svc,
        feedback,
        guilds,
    }
}

fn make_member(user_id: &str, username: &str, perms: u64) -> Member {
    Member {
        guild_id: GUILD_ID.to_string(),
        user: Some(User {
            id: user_id.to_string(),
            username: username.to_string(),
            ..Default::default()
        }),
        permissions: perms,
        ..Default::default()
    }
}

fn feedback_cmd_guild(user_id: &str, perms: u64) -> Interaction {
    Interaction {
        id: "ix-fb-cmd".to_string(),
        token: "tok".to_string(),
        kind: InteractionType::ApplicationCommand,
        guild_id: GUILD_ID.to_string(),
        channel_id: CH_SERVER_FB.to_string(),
        member: Some(make_member(user_id, "member-user", perms)),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: "feedback".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn feedback_cmd_dm(user_id: &str) -> Interaction {
    Interaction {
        id: "ix-fb-dm".to_string(),
        token: "tok".to_string(),
        kind: InteractionType::ApplicationCommand,
        guild_id: String::new(),
        channel_id: "dm-1".to_string(),
        user: Some(User {
            id: user_id.to_string(),
            username: "dm-user".to_string(),
            ..Default::default()
        }),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: "feedback".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn component_ix(
    guild_id: &str,
    user_id: &str,
    perms: u64,
    custom_id: &str,
    values: Vec<String>,
) -> Interaction {
    let in_guild = !guild_id.is_empty();
    Interaction {
        id: "ix-comp".to_string(),
        token: "tok".to_string(),
        kind: InteractionType::MessageComponent,
        guild_id: guild_id.to_string(),
        channel_id: CH_SERVER_FB.to_string(),
        member: in_guild.then(|| make_member(user_id, "member-user", perms)),
        user: (!in_guild).then(|| User {
            id: user_id.to_string(),
            username: "dm-user".to_string(),
            ..Default::default()
        }),
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: custom_id.to_string(),
            values,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn modal_submit_ix(
    guild_id: &str,
    user_id: &str,
    username: &str,
    custom_id: &str,
    subject: &str,
    message: &str,
) -> Interaction {
    let in_guild = !guild_id.is_empty();
    Interaction {
        id: "ix-modal".to_string(),
        token: "tok".to_string(),
        kind: InteractionType::ModalSubmit,
        guild_id: guild_id.to_string(),
        channel_id: CH_SERVER_FB.to_string(),
        member: in_guild.then(|| make_member(user_id, username, 0)),
        user: (!in_guild).then(|| User {
            id: user_id.to_string(),
            username: username.to_string(),
            ..Default::default()
        }),
        data: InteractionData::ModalSubmit(ModalSubmitData {
            custom_id: custom_id.to_string(),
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
        .expect("expected interaction response")
        .resp
        .clone()
}

#[tokio::test]
async fn feedback_command_in_guild_shows_themed_chooser_with_enabled_buttons() {
    let h = setup_harness(CH_SERVER_FB, CH_BOT_FB).await;
    h.router
        .handle_interaction(h.client.clone(), feedback_cmd_guild(USER_ID, 0))
        .await;

    let resp = last_response(&h.client);
    assert_eq!(resp.kind, InteractionResponseType::ChannelMessageWithSource);
    let data = resp.data.expect("response data");
    assert_eq!(data.flags, EPHEMERAL_FLAG);
    assert_eq!(data.embeds.len(), 1);
    let embed = &data.embeds[0];
    assert_eq!(embed.color, Some(0xFF8800));
    assert_eq!(
        embed.footer.as_ref().map(|f| f.text.as_str()),
        Some("Custom Feedback Footer")
    );
    assert!(
        embed.description.to_lowercase().contains("server")
            && embed.description.to_lowercase().contains("bot"),
        "expected chooser description mentioning server and bot, got: {}",
        embed.description
    );

    let buttons: Vec<_> = data
        .components
        .iter()
        .flat_map(|r| r.components.iter())
        .filter_map(|c| match c {
            Component::Button {
                custom_id,
                label,
                style,
                disabled,
                ..
            } => Some((custom_id.as_str(), label.as_str(), *style, *disabled)),
            _ => None,
        })
        .collect();
    assert_eq!(buttons.len(), 2);
    assert_eq!(
        buttons[0],
        (
            "feedback_ui:choose:server",
            "Server Feedback",
            ButtonStyle::Primary,
            false
        )
    );
    assert_eq!(
        buttons[1],
        (
            "feedback_ui:choose:bot",
            "Bot Feedback",
            ButtonStyle::Secondary,
            false
        )
    );
}

#[tokio::test]
async fn feedback_command_in_dm_succeeds_and_disables_server_button() {
    let h = setup_harness(CH_SERVER_FB, CH_BOT_FB).await;
    h.router
        .handle_interaction(h.client.clone(), feedback_cmd_dm(USER_ID))
        .await;

    let resp = last_response(&h.client);
    assert_eq!(resp.kind, InteractionResponseType::ChannelMessageWithSource);
    let data = resp.data.expect("response data");
    assert_eq!(data.flags, EPHEMERAL_FLAG);
    assert_eq!(data.embeds.len(), 1);

    let buttons: Vec<_> = data
        .components
        .iter()
        .flat_map(|r| r.components.iter())
        .filter_map(|c| match c {
            Component::Button {
                custom_id,
                disabled,
                ..
            } => Some((custom_id.as_str(), *disabled)),
            _ => None,
        })
        .collect();
    assert_eq!(buttons.len(), 2);
    assert_eq!(buttons[0], ("feedback_ui:choose:server", true));
    assert_eq!(buttons[1], ("feedback_ui:choose:bot", false));
}

#[tokio::test]
async fn chooser_buttons_open_expected_modals_and_block_server_in_dm() {
    let h = setup_harness(CH_SERVER_FB, CH_BOT_FB).await;

    // Guild -> server modal
    h.router
        .handle_interaction(
            h.client.clone(),
            component_ix(
                GUILD_ID,
                USER_ID,
                0,
                &format!("{FEEDBACK_UI_PREFIX}choose:server"),
                vec![],
            ),
        )
        .await;
    let resp = last_response(&h.client);
    assert_eq!(resp.kind, InteractionResponseType::Modal);
    let data = resp.data.expect("modal data");
    assert_eq!(
        data.custom_id,
        format!("{FEEDBACK_MODAL_PREFIX}submit:server")
    );
    let inputs: Vec<_> = data
        .components
        .iter()
        .flat_map(|r| r.components.iter())
        .filter_map(|c| match c {
            Component::TextInput {
                custom_id,
                style,
                required,
                max_length,
                ..
            } => Some((custom_id.as_str(), *style, *required, *max_length)),
            _ => None,
        })
        .collect();
    assert_eq!(inputs.len(), 2);
    assert_eq!(
        inputs[0],
        ("subject", TextInputStyle::Short, false, Some(100))
    );
    assert_eq!(
        inputs[1],
        ("message", TextInputStyle::Paragraph, true, Some(1500))
    );

    // DM -> server button rejected ephemerally
    h.router
        .handle_interaction(
            h.client.clone(),
            component_ix(
                "",
                USER_ID,
                0,
                &format!("{FEEDBACK_UI_PREFIX}choose:server"),
                vec![],
            ),
        )
        .await;
    let resp = last_response(&h.client);
    assert_eq!(resp.kind, InteractionResponseType::ChannelMessageWithSource);
    let data = resp.data.expect("err data");
    assert_eq!(data.flags, EPHEMERAL_FLAG);
    assert!(data.content.to_lowercase().contains("server"));

    // Guild -> bot modal
    h.router
        .handle_interaction(
            h.client.clone(),
            component_ix(
                GUILD_ID,
                USER_ID,
                0,
                &format!("{FEEDBACK_UI_PREFIX}choose:bot"),
                vec![],
            ),
        )
        .await;
    let resp = last_response(&h.client);
    assert_eq!(resp.kind, InteractionResponseType::Modal);
    assert_eq!(
        resp.data.unwrap().custom_id,
        format!("{FEEDBACK_MODAL_PREFIX}submit:bot")
    );

    // DM -> bot modal
    h.router
        .handle_interaction(
            h.client.clone(),
            component_ix(
                "",
                USER_ID,
                0,
                &format!("{FEEDBACK_UI_PREFIX}choose:bot"),
                vec![],
            ),
        )
        .await;
    let resp = last_response(&h.client);
    assert_eq!(resp.kind, InteractionResponseType::Modal);
    assert_eq!(
        resp.data.unwrap().custom_id,
        format!("{FEEDBACK_MODAL_PREFIX}submit:bot")
    );
}

#[tokio::test]
async fn server_feedback_modal_with_channel_persists_posts_embed_and_confirms() {
    let h = setup_harness(CH_SERVER_FB, "").await;

    h.router
        .handle_interaction(
            h.client.clone(),
            modal_submit_ix(
                GUILD_ID,
                USER_ID,
                "alice",
                &format!("{FEEDBACK_MODAL_PREFIX}submit:server"),
                "Voice channels",
                "Please add a music lounge.",
            ),
        )
        .await;

    let saved = h.feedback.list_by_guild(GUILD_ID, 10).await.unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].target, FeedbackTarget::Server);
    assert_eq!(saved[0].subject, "Voice channels");
    assert_eq!(saved[0].content, "Please add a music lounge.");

    let embeds = h.client.state.lock().unwrap().embeds.clone();
    assert_eq!(embeds.len(), 1);
    assert_eq!(embeds[0].channel_id, CH_SERVER_FB);
    assert_eq!(embeds[0].embed.color, Some(0xFF8800));
    assert!(embeds[0]
        .embed
        .description
        .contains("Please add a music lounge."));

    let resp = last_response(&h.client);
    assert_eq!(
        resp.kind,
        InteractionResponseType::DeferredChannelMessageWithSource
    );
    assert_eq!(resp.data.unwrap().flags, EPHEMERAL_FLAG);
    let content = h
        .client
        .state
        .lock()
        .unwrap()
        .edits
        .last()
        .unwrap()
        .content
        .clone();
    assert!(
        content.contains("Thank you for your feedback!"),
        "expected thank-you message, got: {content}"
    );
    assert!(content.contains(&format!("#{}", saved[0].id)));
    assert!(content.contains(&format!("<#{CH_SERVER_FB}>")));
    assert!(
        h.client.user_dms().is_empty(),
        "server feedback must not DM bot owner"
    );
}

#[tokio::test]
async fn server_feedback_modal_without_channel_still_saves_and_notes_unconfigured() {
    let h = setup_harness("", "").await;
    h.client.state.lock().unwrap().bot_owner_id = Some(OWNER_ID.to_string());

    h.router
        .handle_interaction(
            h.client.clone(),
            modal_submit_ix(
                GUILD_ID,
                USER_ID,
                "bob",
                &format!("{FEEDBACK_MODAL_PREFIX}submit:server"),
                "",
                "Server rules are great.",
            ),
        )
        .await;

    let saved = h.feedback.list_by_guild(GUILD_ID, 10).await.unwrap();
    assert_eq!(saved.len(), 1);
    assert!(h.client.state.lock().unwrap().embeds.is_empty());
    assert!(
        h.client.user_dms().is_empty(),
        "server feedback must not DM bot owner"
    );

    let resp = last_response(&h.client);
    assert_eq!(
        resp.kind,
        InteractionResponseType::DeferredChannelMessageWithSource
    );
    assert_eq!(resp.data.unwrap().flags, EPHEMERAL_FLAG);
    let content = h
        .client
        .state
        .lock()
        .unwrap()
        .edits
        .last()
        .unwrap()
        .content
        .clone();
    assert!(
        content.contains("Thank you for your feedback!"),
        "expected thank-you message, got: {content}"
    );
    assert!(content.contains("saved"));
    assert!(content.to_lowercase().contains("no feedback channel"));
}

#[tokio::test]
async fn bot_feedback_modal_with_and_without_channel() {
    // With configured bot channel
    let h = setup_harness("", CH_BOT_FB).await;
    h.router
        .handle_interaction(
            h.client.clone(),
            modal_submit_ix(
                "",
                USER_ID,
                "carol",
                &format!("{FEEDBACK_MODAL_PREFIX}submit:bot"),
                "Slash UX",
                "Love the /feedback flow.",
            ),
        )
        .await;

    let saved = h.feedback.list_bot(10).await.unwrap();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].target, FeedbackTarget::Bot);

    let embeds = h.client.state.lock().unwrap().embeds.clone();
    assert_eq!(embeds.len(), 1);
    assert_eq!(embeds[0].channel_id, CH_BOT_FB);
    assert!(embeds[0]
        .embed
        .description
        .contains("Love the /feedback flow."));

    let resp = last_response(&h.client);
    assert_eq!(
        resp.kind,
        InteractionResponseType::DeferredChannelMessageWithSource
    );
    assert_eq!(resp.data.unwrap().flags, EPHEMERAL_FLAG);
    let content = h
        .client
        .state
        .lock()
        .unwrap()
        .edits
        .last()
        .unwrap()
        .content
        .clone();
    assert!(
        content.contains("Thank you for your feedback!"),
        "expected thank-you message, got: {content}"
    );
    assert!(content.to_lowercase().contains("kekse team"));

    // Without configured bot channel or owner
    let h2 = setup_harness("", "").await;
    h2.router
        .handle_interaction(
            h2.client.clone(),
            modal_submit_ix(
                GUILD_ID,
                USER_ID,
                "dave",
                &format!("{FEEDBACK_MODAL_PREFIX}submit:bot"),
                "Idea",
                "Add dark mode?",
            ),
        )
        .await;

    let saved2 = h2.feedback.list_bot(10).await.unwrap();
    assert_eq!(saved2.len(), 1);
    assert_eq!(saved2[0].target, FeedbackTarget::Bot);
    assert!(h2.client.state.lock().unwrap().embeds.is_empty());

    let resp2 = last_response(&h2.client);
    assert_eq!(
        resp2.kind,
        InteractionResponseType::DeferredChannelMessageWithSource
    );
    assert_eq!(resp2.data.unwrap().flags, EPHEMERAL_FLAG);
    let content2 = h2
        .client
        .state
        .lock()
        .unwrap()
        .edits
        .last()
        .unwrap()
        .content
        .clone();
    assert!(
        content2.contains("Thank you for your feedback!"),
        "expected thank-you message, got: {content2}"
    );
    assert!(content2.to_lowercase().contains("saved"));
}

#[tokio::test]
async fn bot_feedback_dms_resolved_owner_with_embed() {
    let h = setup_harness("", "").await;
    h.client.state.lock().unwrap().bot_owner_id = Some(OWNER_ID.to_string());
    h.client
        .state
        .lock()
        .unwrap()
        .guild_names
        .insert(GUILD_ID.to_string(), "Kekse Test Guild".to_string());

    h.router
        .handle_interaction(
            h.client.clone(),
            modal_submit_ix(
                GUILD_ID,
                USER_ID,
                "alice",
                &format!("{FEEDBACK_MODAL_PREFIX}submit:bot"),
                "Bug report",
                "Found a small bug in /help.",
            ),
        )
        .await;

    let saved = h.feedback.list_bot(10).await.unwrap();
    assert_eq!(saved.len(), 1);

    let dms = h.client.user_dms();
    assert_eq!(dms.len(), 1, "expected 1 DM embed sent to bot owner");
    assert_eq!(dms[0].user_id, OWNER_ID);
    let embed = &dms[0].embed;
    assert!(
        embed.title.contains("alice"),
        "expected owner DM embed title to identify sender, got: {}",
        embed.title
    );
    assert!(embed.description.contains("Found a small bug in /help."));
    let from_field = embed
        .fields
        .iter()
        .find(|f| f.name == "From")
        .expect("expected From field");
    assert!(from_field.value.contains(&format!("<@{USER_ID}>")));
    let topic_field = embed
        .fields
        .iter()
        .find(|f| f.name == "Topic" || f.name == "Subject")
        .expect("expected Topic/Subject field");
    assert!(topic_field.value.contains("Bug report"));
    let footer = embed
        .footer
        .as_ref()
        .expect("expected footer with feedback ID");
    assert!(footer.text.contains(&format!("#{}", saved[0].id)));

    let resp = last_response(&h.client);
    assert_eq!(
        resp.kind,
        InteractionResponseType::DeferredChannelMessageWithSource
    );
    assert_eq!(resp.data.unwrap().flags, EPHEMERAL_FLAG);
    let content = h
        .client
        .state
        .lock()
        .unwrap()
        .edits
        .last()
        .unwrap()
        .content
        .clone();
    assert!(content.contains("Thank you for your feedback!"));
    assert!(content.to_lowercase().contains("kekse team"));
}

#[tokio::test]
async fn bot_feedback_uses_explicit_bot_owner_id_override() {
    let db = open_memory_db();
    let feedback = Arc::new(FeedbackRepo::new(db.clone()));
    let guilds = Arc::new(GuildRepo::new(db));
    let client = Arc::new(FakeClient::new(BOT_ID));
    client.state.lock().unwrap().bot_owner_id_error =
        Some(DiscordError::Api("should not be called".to_string()));

    let router = Arc::new(Router::new());
    let svc = Arc::new(
        FeedbackService::new_with_config(
            feedback.clone(),
            guilds,
            "Kekse",
            "",
            DEFAULT_EMBED_COLOR,
        )
        .with_bot_owner_id(OWNER_ID),
    );
    register_service(&router, svc);

    router
        .handle_interaction(
            client.clone(),
            modal_submit_ix(
                "",
                USER_ID,
                "override-user",
                &format!("{FEEDBACK_MODAL_PREFIX}submit:bot"),
                "Suggestion",
                "Love this bot!",
            ),
        )
        .await;

    let dms = client.user_dms();
    assert_eq!(dms.len(), 1);
    assert_eq!(dms[0].user_id, OWNER_ID);
    assert!(dms[0].embed.description.contains("Love this bot!"));
}

#[tokio::test]
async fn bot_feedback_delivers_to_both_owner_dm_and_channel() {
    let h = setup_harness("", CH_BOT_FB).await;
    h.client.state.lock().unwrap().bot_owner_id = Some(OWNER_ID.to_string());

    h.router
        .handle_interaction(
            h.client.clone(),
            modal_submit_ix(
                GUILD_ID,
                USER_ID,
                "both-user",
                &format!("{FEEDBACK_MODAL_PREFIX}submit:bot"),
                "Feature",
                "Please add cookies.",
            ),
        )
        .await;

    let dms = h.client.user_dms();
    assert_eq!(dms.len(), 1);
    assert_eq!(dms[0].user_id, OWNER_ID);

    let embeds = h.client.embeds();
    assert_eq!(embeds.len(), 1);
    assert_eq!(embeds[0].channel_id, CH_BOT_FB);
}

#[tokio::test]
async fn bot_feedback_handles_owner_dm_failure_gracefully() {
    // Failure with no channel configured -> saved message with thank-you
    let h = setup_harness("", "").await;
    {
        let mut st = h.client.state.lock().unwrap();
        st.bot_owner_id = Some(OWNER_ID.to_string());
        st.fail_user_dm = Some(DiscordError::Api(
            "Cannot send messages to this user".to_string(),
        ));
    }

    h.router
        .handle_interaction(
            h.client.clone(),
            modal_submit_ix(
                GUILD_ID,
                USER_ID,
                "dm-fail-user",
                &format!("{FEEDBACK_MODAL_PREFIX}submit:bot"),
                "Issue",
                "DM disabled test.",
            ),
        )
        .await;

    assert_eq!(h.feedback.count_bot().await.unwrap(), 1);
    let resp = last_response(&h.client);
    assert_eq!(
        resp.kind,
        InteractionResponseType::DeferredChannelMessageWithSource
    );
    assert_eq!(resp.data.unwrap().flags, EPHEMERAL_FLAG);
    let content = h
        .client
        .state
        .lock()
        .unwrap()
        .edits
        .last()
        .unwrap()
        .content
        .clone();
    assert!(content.contains("Thank you for your feedback!"));
    assert!(content.to_lowercase().contains("saved"));

    // Failure with channel configured -> still mentions delivery to team
    let h2 = setup_harness("", CH_BOT_FB).await;
    {
        let mut st = h2.client.state.lock().unwrap();
        st.bot_owner_id = Some(OWNER_ID.to_string());
        st.fail_user_dm = Some(DiscordError::Api(
            "Cannot send messages to this user".to_string(),
        ));
    }

    h2.router
        .handle_interaction(
            h2.client.clone(),
            modal_submit_ix(
                GUILD_ID,
                USER_ID,
                "dm-fail-ch-user",
                &format!("{FEEDBACK_MODAL_PREFIX}submit:bot"),
                "Issue",
                "DM disabled with channel.",
            ),
        )
        .await;

    assert_eq!(h2.feedback.count_bot().await.unwrap(), 1);
    assert_eq!(h2.client.embeds().len(), 1);
    let resp2 = last_response(&h2.client);
    assert_eq!(
        resp2.kind,
        InteractionResponseType::DeferredChannelMessageWithSource
    );
    let content2 = h2
        .client
        .state
        .lock()
        .unwrap()
        .edits
        .last()
        .unwrap()
        .content
        .clone();
    assert!(content2.contains("Thank you for your feedback!"));
    assert!(content2.to_lowercase().contains("kekse team"));
}

#[tokio::test]
async fn empty_or_whitespace_message_is_rejected_without_persisting() {
    let h = setup_harness(CH_SERVER_FB, CH_BOT_FB).await;

    for target in ["server", "bot"] {
        h.router
            .handle_interaction(
                h.client.clone(),
                modal_submit_ix(
                    GUILD_ID,
                    USER_ID,
                    "eve",
                    &format!("{FEEDBACK_MODAL_PREFIX}submit:{target}"),
                    "Subject",
                    "   \n\t  ",
                ),
            )
            .await;

        let resp = last_response(&h.client);
        assert_eq!(resp.kind, InteractionResponseType::ChannelMessageWithSource);
        let data = resp.data.unwrap();
        assert_eq!(data.flags, EPHEMERAL_FLAG);
        assert!(data.content.to_lowercase().contains("empty"));
    }

    assert_eq!(h.feedback.count_by_guild(GUILD_ID).await.unwrap(), 0);
    assert_eq!(h.feedback.count_bot().await.unwrap(), 0);
    assert!(h.client.state.lock().unwrap().embeds.is_empty());
}

#[tokio::test]
async fn manager_panel_denies_non_admin_and_renders_set_clear_refresh_controls() {
    let h = setup_harness("", "").await;

    // Seed two server feedback entries
    let first = h
        .feedback
        .create(NewFeedback {
            target: FeedbackTarget::Server,
            guild_id: GUILD_ID.to_string(),
            user_id: USER_ID.to_string(),
            username: "first-user".to_string(),
            subject: "First".to_string(),
            content: "Older feedback item.".to_string(),
        })
        .await
        .unwrap();
    let second = h
        .feedback
        .create(NewFeedback {
            target: FeedbackTarget::Server,
            guild_id: GUILD_ID.to_string(),
            user_id: USER_ID.to_string(),
            username: "second-user".to_string(),
            subject: "Second".to_string(),
            content: "Newer feedback item.".to_string(),
        })
        .await
        .unwrap();

    // Non-admin denied
    h.svc
        .open_manage_panel(
            h.client.as_ref(),
            &component_ix(GUILD_ID, USER_ID, 0, "settings_ui:nav:feedback", vec![]),
            false,
            "",
        )
        .await;
    let denied = last_response(&h.client);
    assert_eq!(
        denied.kind,
        InteractionResponseType::ChannelMessageWithSource
    );
    assert_eq!(denied.data.unwrap().flags, EPHEMERAL_FLAG);

    // Admin view (unset channel)
    h.svc
        .open_manage_panel(
            h.client.as_ref(),
            &component_ix(
                GUILD_ID,
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                "settings_ui:nav:feedback",
                vec![],
            ),
            false,
            "",
        )
        .await;
    let resp = last_response(&h.client);
    assert_eq!(resp.kind, InteractionResponseType::ChannelMessageWithSource);
    let data = resp.data.unwrap();
    assert_eq!(data.flags, EPHEMERAL_FLAG);
    let embed = &data.embeds[0];
    assert_eq!(embed.title, "Feedback — Manager");
    assert!(embed.description.contains("⚪ Not configured"));
    assert!(embed.description.contains("**2**"));
    assert_eq!(embed.fields.len(), 2);
    assert!(embed.fields[0].name.contains(&format!("#{}", second.id)));
    assert!(embed.fields[1].name.contains(&format!("#{}", first.id)));

    // Select menu check
    let select = data
        .components
        .iter()
        .flat_map(|r| r.components.iter())
        .find_map(|c| match c {
            Component::SelectMenu {
                kind,
                custom_id,
                channel_types,
                ..
            } => Some((*kind, custom_id.as_str(), channel_types.clone())),
            _ => None,
        })
        .expect("expected channel select menu");
    assert_eq!(select.0, SelectMenuKind::Channel);
    assert_eq!(select.1, format!("{FEEDBACK_MGR_UI_PREFIX}set_ch"));
    assert_eq!(select.2, vec![ChannelType::GuildText]);

    // Buttons check
    let buttons: Vec<_> = data
        .components
        .iter()
        .flat_map(|r| r.components.iter())
        .filter_map(|c| match c {
            Component::Button {
                custom_id,
                label,
                style,
                disabled,
                ..
            } => Some((custom_id.as_str(), label.as_str(), *style, *disabled)),
            _ => None,
        })
        .collect();
    assert!(buttons.contains(&(
        "feedback_mgr_ui:clear_ch",
        "Clear Channel",
        ButtonStyle::Danger,
        true
    )));
    assert!(buttons.contains(&(
        "feedback_mgr_ui:refresh",
        "Refresh",
        ButtonStyle::Secondary,
        false
    )));
    assert!(buttons.contains(&(
        "settings_ui:nav:overview",
        "Back to Settings",
        ButtonStyle::Secondary,
        false
    )));

    // Select channel via feedback_mgr_ui:set_ch
    h.router
        .handle_interaction(
            h.client.clone(),
            component_ix(
                GUILD_ID,
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                &format!("{FEEDBACK_MGR_UI_PREFIX}set_ch"),
                vec![CH_SERVER_FB.to_string()],
            ),
        )
        .await;
    assert_eq!(
        h.guilds.get(GUILD_ID).await.unwrap().feedback_channel_id,
        CH_SERVER_FB
    );
    let updated = last_response(&h.client);
    assert_eq!(updated.kind, InteractionResponseType::UpdateMessage);
    let upd_data = updated.data.unwrap();
    assert!(upd_data.embeds[0]
        .description
        .contains(&format!("🟢 <#{CH_SERVER_FB}>")));
    let clear_disabled = upd_data
        .components
        .iter()
        .flat_map(|r| r.components.iter())
        .find_map(|c| match c {
            Component::Button {
                custom_id,
                disabled,
                ..
            } if custom_id == "feedback_mgr_ui:clear_ch" => Some(*disabled),
            _ => None,
        })
        .unwrap();
    assert!(!clear_disabled);

    // Clear channel via feedback_mgr_ui:clear_ch
    h.router
        .handle_interaction(
            h.client.clone(),
            component_ix(
                GUILD_ID,
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                &format!("{FEEDBACK_MGR_UI_PREFIX}clear_ch"),
                vec![],
            ),
        )
        .await;
    assert_eq!(
        h.guilds.get(GUILD_ID).await.unwrap().feedback_channel_id,
        ""
    );
    let cleared = last_response(&h.client);
    assert_eq!(cleared.kind, InteractionResponseType::UpdateMessage);
    assert!(cleared.data.unwrap().embeds[0]
        .description
        .contains("⚪ Not configured"));
}
