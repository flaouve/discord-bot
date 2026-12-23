mod common;

use std::sync::Arc;

use common::{open_memory_db, FakeClient};
use kekse_bot::bot::{
    ActionRow, ApplicationCommandData, ButtonStyle, ChannelType, Component, Embed, Interaction,
    InteractionData, InteractionResponse, InteractionResponseData, InteractionResponseType,
    InteractionType, Member, MessageComponentData, ModalInputValue, ModalSubmitData, Permissions,
    RoleInfo, Router, SelectMenuKind, User, EPHEMERAL_FLAG,
};
use kekse_bot::store::{GuildRepo, GuildSettings, SecurityRepo, TicketRepo};
use kekse_bot::tickets::{
    register, TicketService, TICKET_MGR_MODAL_PREFIX, TICKET_MGR_UI_PREFIX, TICKET_MODAL_PREFIX,
    TICKET_UI_PREFIX,
};

const GUILD_ID: &str = "100000000000000040";
const FOREIGN_GUILD_ID: &str = "999000000000000040";
const BOT_ID: &str = "100000000000000041";
const ADMIN_ID: &str = "100000000000000042";
const USER_ID: &str = "100000000000000043";
const CH_PANEL: &str = "200000000000000040";
const CH_LOG: &str = "200000000000000041";
const CH_PARENT: &str = "200000000000000042";
const CH_FOREIGN: &str = "200000000000000099";
const ROLE_STAFF: &str = "300000000000000040";
const ROLE_MOD: &str = "300000000000000041";

struct TestHarness {
    client: Arc<FakeClient>,
    router: Arc<Router>,
    svc: Arc<TicketService>,
    tickets: Arc<TicketRepo>,
}

async fn setup_harness() -> TestHarness {
    let db = open_memory_db();
    let tickets = Arc::new(TicketRepo::new(db.clone()));
    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let security = Arc::new(SecurityRepo::new(db.clone()));

    guilds
        .upsert(GuildSettings {
            guild_id: GUILD_ID.to_string(),
            embed_color: "#FF8800".to_string(),
            embed_footer: "Custom Ticket Footer".to_string(),
            ..Default::default()
        })
        .await
        .unwrap();

    let client = Arc::new(FakeClient::new(BOT_ID));
    {
        let mut st = client.state.lock().unwrap();
        st.channel_guilds
            .insert(CH_PANEL.to_string(), Ok(GUILD_ID.to_string()));
        st.channel_guilds
            .insert(CH_LOG.to_string(), Ok(GUILD_ID.to_string()));
        st.channel_guilds
            .insert(CH_PARENT.to_string(), Ok(GUILD_ID.to_string()));
        st.channel_guilds
            .insert(CH_FOREIGN.to_string(), Ok(FOREIGN_GUILD_ID.to_string()));
        st.roles.insert(
            (GUILD_ID.to_string(), ROLE_STAFF.to_string()),
            Ok(RoleInfo {
                id: ROLE_STAFF.to_string(),
                name: "Support Staff".to_string(),
                position: 5,
                managed: false,
                permissions: 0,
            }),
        );
        st.roles.insert(
            (GUILD_ID.to_string(), ROLE_MOD.to_string()),
            Ok(RoleInfo {
                id: ROLE_MOD.to_string(),
                name: "Moderator".to_string(),
                position: 8,
                managed: false,
                permissions: 0,
            }),
        );
    }

    let router = Arc::new(Router::new());
    let svc = register(&router, tickets.clone(), guilds, security, None);

    TestHarness {
        client,
        router,
        svc,
        tickets,
    }
}

fn make_member(user_id: &str, perms: u64) -> Member {
    Member {
        guild_id: GUILD_ID.to_string(),
        user: Some(User {
            id: user_id.to_string(),
            username: format!("user-{user_id}"),
            ..Default::default()
        }),
        permissions: perms,
        ..Default::default()
    }
}

fn ticket_cmd(sub: Option<&str>, user_id: &str, perms: u64) -> Interaction {
    let options = match sub {
        Some(name) => vec![kekse_bot::bot::CommandOption {
            name: name.to_string(),
            value: kekse_bot::bot::CommandOptionValue::SubCommand(Vec::new()),
        }],
        None => Vec::new(),
    };
    Interaction {
        id: "ix-cmd".to_string(),
        token: "tok".to_string(),
        kind: InteractionType::ApplicationCommand,
        guild_id: GUILD_ID.to_string(),
        channel_id: CH_PANEL.to_string(),
        member: Some(make_member(user_id, perms)),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: "ticket".to_string(),
            options,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn comp_ix(custom_id: &str, values: Vec<&str>, user_id: &str, perms: u64) -> Interaction {
    Interaction {
        id: "ix-comp".to_string(),
        token: "tok".to_string(),
        kind: InteractionType::MessageComponent,
        guild_id: GUILD_ID.to_string(),
        channel_id: CH_PANEL.to_string(),
        member: Some(make_member(user_id, perms)),
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: custom_id.to_string(),
            values: values.into_iter().map(str::to_string).collect(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn modal_ix(custom_id: &str, inputs: Vec<(&str, &str)>, user_id: &str, perms: u64) -> Interaction {
    Interaction {
        id: "ix-modal".to_string(),
        token: "tok".to_string(),
        kind: InteractionType::ModalSubmit,
        guild_id: GUILD_ID.to_string(),
        channel_id: CH_PANEL.to_string(),
        member: Some(make_member(user_id, perms)),
        data: InteractionData::ModalSubmit(ModalSubmitData {
            custom_id: custom_id.to_string(),
            components: inputs
                .into_iter()
                .map(|(id, val)| {
                    vec![ModalInputValue {
                        custom_id: id.to_string(),
                        value: val.to_string(),
                    }]
                })
                .collect(),
        }),
        ..Default::default()
    }
}

fn embed_char_total(e: &Embed) -> usize {
    let mut t = e.title.chars().count() + e.description.chars().count();
    for f in &e.fields {
        t += f.name.chars().count() + f.value.chars().count();
    }
    if let Some(footer) = &e.footer {
        t += footer.text.chars().count();
    }
    t
}

fn assert_message_bounds(data: &InteractionResponseData) {
    assert!(
        data.components.len() <= 5,
        "too many ActionRows: {}",
        data.components.len()
    );
    for (i, row) in data.components.iter().enumerate() {
        assert!(!row.components.is_empty(), "empty ActionRow {i}");
        let has_select = row
            .components
            .iter()
            .any(|c| matches!(c, Component::SelectMenu { .. }));
        if has_select {
            assert_eq!(
                row.components.len(),
                1,
                "SelectMenu must be sole component in ActionRow {i}"
            );
            if let Component::SelectMenu {
                custom_id, options, ..
            } = &row.components[0]
            {
                assert!(custom_id.len() <= 100, "custom_id too long: {custom_id}");
                assert!(
                    options.len() <= 25,
                    "too many select options: {}",
                    options.len()
                );
            }
        } else {
            assert!(
                row.components.len() <= 5,
                "too many buttons in ActionRow {i}: {}",
                row.components.len()
            );
            for comp in &row.components {
                if let Component::Button { custom_id, .. } = comp {
                    assert!(custom_id.len() <= 100, "custom_id too long: {custom_id}");
                }
            }
        }
    }
    for embed in &data.embeds {
        assert!(
            embed_char_total(embed) <= 6000,
            "embed exceeds 6000 chars: {}",
            embed_char_total(embed)
        );
    }
}

fn assert_modal_bounds(data: &InteractionResponseData) {
    assert!(data.custom_id.len() <= 100, "modal custom_id too long");
    assert!(
        data.components.len() <= 5,
        "too many modal rows: {}",
        data.components.len()
    );
    for row in &data.components {
        assert_eq!(
            row.components.len(),
            1,
            "expected 1 TextInput per modal row"
        );
        if let Component::TextInput {
            custom_id, label, ..
        } = &row.components[0]
        {
            assert!(custom_id.len() <= 100, "input custom_id too long");
            assert!(
                label.chars().count() <= 45,
                "modal label exceeds 45 chars ({}): {}",
                label.chars().count(),
                label
            );
        } else {
            panic!("expected TextInput in modal row");
        }
    }
}

fn find_button<'a>(rows: &'a [ActionRow], id: &str) -> Option<(&'a str, ButtonStyle)> {
    for row in rows {
        for c in &row.components {
            if let Component::Button {
                custom_id,
                label,
                style,
                ..
            } = c
            {
                if custom_id == id {
                    return Some((label.as_str(), *style));
                }
            }
        }
    }
    None
}

fn find_select<'a>(
    rows: &'a [ActionRow],
    id: &str,
) -> Option<(SelectMenuKind, &'a [ChannelType], usize)> {
    for row in rows {
        for c in &row.components {
            if let Component::SelectMenu {
                kind,
                custom_id,
                channel_types,
                options,
                ..
            } = c
            {
                if custom_id == id {
                    return Some((*kind, channel_types.as_slice(), options.len()));
                }
            }
        }
    }
    None
}

fn last_response(client: &FakeClient) -> InteractionResponse {
    client
        .responses()
        .last()
        .expect("expected interaction response")
        .resp
        .clone()
}

#[tokio::test]
async fn ticket_manage_cmd_and_no_subcommand_open_themed_overview() {
    let h = setup_harness().await;

    // 1. /ticket manage
    h.router
        .handle_interaction(
            h.client.clone(),
            ticket_cmd(Some("manage"), ADMIN_ID, Permissions::MANAGE_GUILD),
        )
        .await;
    let resp = last_response(&h.client);
    assert_eq!(resp.kind, InteractionResponseType::ChannelMessageWithSource);
    let data = resp.data.unwrap();
    assert_eq!(data.flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);
    assert_message_bounds(&data);
    let embed = &data.embeds[0];
    assert_eq!(embed.title, "Support Tickets — Manager");
    assert!(embed.description.contains("⚪ No categories configured"));
    assert_eq!(embed.color, Some(0xFF8800));
    assert_eq!(
        embed.footer.as_ref().map(|f| f.text.as_str()),
        Some("Custom Ticket Footer")
    );
    assert!(find_button(&data.components, "settings_ui:nav:overview").is_some());
    assert_eq!(
        find_button(&data.components, "settings_ui:nav:overview")
            .unwrap()
            .1,
        ButtonStyle::Secondary
    );
    assert!(find_button(&data.components, "ticket_ui:mgr:add_modal").is_some());
    assert!(find_button(&data.components, "ticket_ui:mgr:seed_defaults").is_some());
    assert!(find_button(&data.components, "ticket_ui:mgr:refresh").is_some());
    let (kind, ch_types, _) =
        find_select(&data.components, "ticket_ui:mgr:post_panel_ch").expect("post panel select");
    assert_eq!(kind, SelectMenuKind::Channel);
    assert_eq!(ch_types, &[ChannelType::GuildText]);
    // No categories yet -> no select_cat menu
    assert!(find_select(&data.components, "ticket_ui:mgr:select_cat").is_none());

    // 2. /ticket with no subcommand
    h.svc
        .handle_ticket_cmd(
            h.client.clone(),
            ticket_cmd(None, ADMIN_ID, Permissions::MANAGE_GUILD),
        )
        .await;
    let resp2 = last_response(&h.client);
    assert_eq!(
        resp2.kind,
        InteractionResponseType::ChannelMessageWithSource
    );
    assert_eq!(
        resp2.data.unwrap().embeds[0].title,
        "Support Tickets — Manager"
    );
}

#[tokio::test]
async fn seed_defaults_and_add_category_modal_work_end_to_end() {
    let h = setup_harness().await;

    // Seed Defaults
    h.router
        .handle_interaction(
            h.client.clone(),
            comp_ix(
                &format!("{TICKET_MGR_UI_PREFIX}seed_defaults"),
                vec![],
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
            ),
        )
        .await;
    let resp = last_response(&h.client);
    assert_eq!(resp.kind, InteractionResponseType::UpdateMessage);
    let data = resp.data.unwrap();
    assert_message_bounds(&data);
    let embed = &data.embeds[0];
    assert!(embed.description.starts_with("> "));
    assert!(embed.description.contains("🟢 4 categories configured"));
    let (kind, _, opt_count) =
        find_select(&data.components, "ticket_ui:mgr:select_cat").expect("select_cat menu");
    assert_eq!(kind, SelectMenuKind::String);
    assert_eq!(opt_count, 4);

    // Open Add Category Modal
    h.router
        .handle_interaction(
            h.client.clone(),
            comp_ix(
                "ticket_ui:mgr:add_modal",
                vec![],
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
            ),
        )
        .await;
    let modal_resp = last_response(&h.client);
    assert_eq!(modal_resp.kind, InteractionResponseType::Modal);
    let modal_data = modal_resp.data.unwrap();
    assert_eq!(
        modal_data.custom_id,
        format!("{TICKET_MGR_MODAL_PREFIX}add")
    );
    assert_modal_bounds(&modal_data);
    assert_eq!(modal_data.components.len(), 4);

    // Submit Add Category Modal
    h.router
        .handle_interaction(
            h.client.clone(),
            modal_ix(
                "ticket_modal:mgr:add",
                vec![
                    ("slug", "VIP Support!"),
                    ("name", "VIP Support"),
                    ("description", "Priority help for VIPs"),
                    ("questions", "Order ID | What do you need?"),
                ],
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
            ),
        )
        .await;
    let after_add = last_response(&h.client);
    assert_eq!(after_add.kind, InteractionResponseType::UpdateMessage);
    let data = after_add.data.unwrap();
    assert_message_bounds(&data);
    assert!(data.embeds[0].description.starts_with("> "));
    assert!(data.embeds[0]
        .description
        .contains("🟢 5 categories configured"));

    let cat = h
        .tickets
        .get_category_by_slug(GUILD_ID, "vip-support")
        .await
        .unwrap()
        .expect("vip-support category should exist");
    assert_eq!(cat.name, "VIP Support");
    assert_eq!(cat.description, "Priority help for VIPs");
    assert_eq!(cat.questions, vec!["Order ID", "What do you need?"]);
    assert!(cat.enabled);
}

#[tokio::test]
async fn category_editor_toggles_staff_channels_enabled_edit_and_delete() {
    let h = setup_harness().await;

    // Seed defaults first
    h.router
        .handle_interaction(
            h.client.clone(),
            comp_ix(
                "ticket_ui:mgr:seed_defaults",
                vec![],
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
            ),
        )
        .await;

    // Select category "appeal"
    h.router
        .handle_interaction(
            h.client.clone(),
            comp_ix(
                "ticket_ui:mgr:select_cat",
                vec!["appeal"],
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
            ),
        )
        .await;
    let ed_resp = last_response(&h.client);
    assert_eq!(ed_resp.kind, InteractionResponseType::UpdateMessage);
    let ed_data = ed_resp.data.unwrap();
    assert_message_bounds(&ed_data);
    assert!(ed_data.embeds[0].title.contains("Punishment Appeal"));

    let (staff_kind, _, _) =
        find_select(&ed_data.components, "ticket_ui:mgr:cat_staff:appeal").expect("staff select");
    assert_eq!(staff_kind, SelectMenuKind::Role);

    let (log_kind, log_types, _) =
        find_select(&ed_data.components, "ticket_ui:mgr:cat_log:appeal").expect("log select");
    assert_eq!(log_kind, SelectMenuKind::Channel);
    assert_eq!(log_types, &[ChannelType::GuildText]);

    let (parent_kind, parent_types, _) =
        find_select(&ed_data.components, "ticket_ui:mgr:cat_parent:appeal").expect("parent select");
    assert_eq!(parent_kind, SelectMenuKind::Channel);
    assert_eq!(parent_types, &[ChannelType::GuildCategory]);

    assert_eq!(
        find_button(&ed_data.components, "ticket_ui:mgr:cat_toggle:appeal")
            .unwrap()
            .0,
        "Enabled: ON"
    );
    assert!(find_button(&ed_data.components, "ticket_ui:mgr:edit_modal:appeal").is_some());
    assert_eq!(
        find_button(&ed_data.components, "ticket_ui:mgr:cat_delete:appeal")
            .unwrap()
            .1,
        ButtonStyle::Danger
    );
    assert!(find_button(&ed_data.components, "ticket_ui:mgr:overview").is_some());
    assert!(find_button(&ed_data.components, "settings_ui:nav:overview").is_some());

    // Toggle staff role ON
    h.router
        .handle_interaction(
            h.client.clone(),
            comp_ix(
                "ticket_ui:mgr:cat_staff:appeal",
                vec![ROLE_STAFF],
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
            ),
        )
        .await;
    let cat = h
        .tickets
        .get_category_by_slug(GUILD_ID, "appeal")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(cat.staff_role_ids, vec![ROLE_STAFF]);

    // Toggle same staff role OFF
    h.router
        .handle_interaction(
            h.client.clone(),
            comp_ix(
                "ticket_ui:mgr:cat_staff:appeal",
                vec![ROLE_STAFF],
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
            ),
        )
        .await;
    let cat = h
        .tickets
        .get_category_by_slug(GUILD_ID, "appeal")
        .await
        .unwrap()
        .unwrap();
    assert!(cat.staff_role_ids.is_empty());

    // Re-add ROLE_MOD so we verify edit modal preserves it
    h.router
        .handle_interaction(
            h.client.clone(),
            comp_ix(
                "ticket_ui:mgr:cat_staff:appeal",
                vec![ROLE_MOD],
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
            ),
        )
        .await;

    // Set foreign log channel -> rejected
    h.router
        .handle_interaction(
            h.client.clone(),
            comp_ix(
                "ticket_ui:mgr:cat_log:appeal",
                vec![CH_FOREIGN],
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
            ),
        )
        .await;
    let foreign_resp = last_response(&h.client);
    assert!(foreign_resp.data.unwrap().embeds[0]
        .description
        .contains("does not belong to this server"));

    // Set valid log channel
    h.router
        .handle_interaction(
            h.client.clone(),
            comp_ix(
                "ticket_ui:mgr:cat_log:appeal",
                vec![CH_LOG],
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
            ),
        )
        .await;
    let cat = h
        .tickets
        .get_category_by_slug(GUILD_ID, "appeal")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(cat.log_channel_id, CH_LOG);

    // Set valid parent category
    h.router
        .handle_interaction(
            h.client.clone(),
            comp_ix(
                "ticket_ui:mgr:cat_parent:appeal",
                vec![CH_PARENT],
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
            ),
        )
        .await;
    let cat = h
        .tickets
        .get_category_by_slug(GUILD_ID, "appeal")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(cat.parent_category_id, CH_PARENT);

    // Toggle enabled OFF
    h.router
        .handle_interaction(
            h.client.clone(),
            comp_ix(
                "ticket_ui:mgr:cat_toggle:appeal",
                vec![],
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
            ),
        )
        .await;
    let toggle_resp = last_response(&h.client).data.unwrap();
    assert_eq!(
        find_button(&toggle_resp.components, "ticket_ui:mgr:cat_toggle:appeal")
            .unwrap()
            .0,
        "Enabled: OFF"
    );
    assert!(
        !h.tickets
            .get_category_by_slug(GUILD_ID, "appeal")
            .await
            .unwrap()
            .unwrap()
            .enabled
    );

    // Open Edit Details modal (pre-filled)
    h.router
        .handle_interaction(
            h.client.clone(),
            comp_ix(
                "ticket_ui:mgr:edit_modal:appeal",
                vec![],
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
            ),
        )
        .await;
    let edit_modal = last_response(&h.client);
    assert_eq!(edit_modal.kind, InteractionResponseType::Modal);
    let edit_data = edit_modal.data.unwrap();
    assert_eq!(edit_data.custom_id, "ticket_modal:mgr:edit:appeal");
    assert_modal_bounds(&edit_data);

    // Submit Edit Details modal
    h.router
        .handle_interaction(
            h.client.clone(),
            modal_ix(
                "ticket_modal:mgr:edit:appeal",
                vec![
                    ("name", "Ban Appeals"),
                    ("description", "Appeal a server ban."),
                    ("questions", "Ban reason | Why unban?"),
                ],
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
            ),
        )
        .await;
    let cat = h
        .tickets
        .get_category_by_slug(GUILD_ID, "appeal")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(cat.name, "Ban Appeals");
    assert_eq!(cat.description, "Appeal a server ban.");
    assert_eq!(cat.questions, vec!["Ban reason", "Why unban?"]);
    assert_eq!(cat.staff_role_ids, vec![ROLE_MOD]);
    assert_eq!(cat.log_channel_id, CH_LOG);
    assert_eq!(cat.parent_category_id, CH_PARENT);
    assert!(!cat.enabled);

    // Delete Category
    h.router
        .handle_interaction(
            h.client.clone(),
            comp_ix(
                "ticket_ui:mgr:cat_delete:appeal",
                vec![],
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
            ),
        )
        .await;
    let del_resp = last_response(&h.client);
    assert_eq!(del_resp.kind, InteractionResponseType::UpdateMessage);
    let del_data = del_resp.data.unwrap();
    assert_eq!(del_data.embeds[0].title, "Support Tickets — Manager");
    assert!(del_data.embeds[0].description.starts_with("> "));
    assert!(h
        .tickets
        .get_category_by_slug(GUILD_ID, "appeal")
        .await
        .unwrap()
        .is_none());
}

#[tokio::test]
async fn post_panel_channel_select_posts_public_panel_and_rejects_foreign_channel() {
    let h = setup_harness().await;

    h.router
        .handle_interaction(
            h.client.clone(),
            comp_ix(
                "ticket_ui:mgr:seed_defaults",
                vec![],
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
            ),
        )
        .await;

    // Foreign channel rejected
    h.router
        .handle_interaction(
            h.client.clone(),
            comp_ix(
                "ticket_ui:mgr:post_panel_ch",
                vec![CH_FOREIGN],
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
            ),
        )
        .await;
    assert!(h.client.complex_messages().is_empty());
    assert!(last_response(&h.client).data.unwrap().embeds[0]
        .description
        .contains("does not belong to this server"));

    // Valid channel posts public panel
    h.router
        .handle_interaction(
            h.client.clone(),
            comp_ix(
                "ticket_ui:mgr:post_panel_ch",
                vec![CH_PANEL],
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
            ),
        )
        .await;
    let sent = h.client.complex_messages();
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].channel_id, CH_PANEL);
    assert_eq!(sent[0].data.embeds[0].title, "Support Tickets");
    assert_eq!(sent[0].data.embeds[0].color, Some(0xFF8800));
    assert!(sent[0].data.components.len() <= 5);
    assert!(last_response(&h.client).data.unwrap().embeds[0]
        .description
        .starts_with("> "));
}

#[tokio::test]
async fn non_manager_is_rejected_on_cmd_components_and_modals() {
    let h = setup_harness().await;

    // /ticket manage
    h.router
        .handle_interaction(h.client.clone(), ticket_cmd(Some("manage"), USER_ID, 0))
        .await;
    assert_eq!(
        last_response(&h.client).data.unwrap().flags & EPHEMERAL_FLAG,
        EPHEMERAL_FLAG
    );
    assert!(last_response(&h.client)
        .data
        .unwrap()
        .content
        .to_lowercase()
        .contains("manage server"));

    // mgr: component
    h.router
        .handle_interaction(
            h.client.clone(),
            comp_ix("ticket_ui:mgr:seed_defaults", vec![], USER_ID, 0),
        )
        .await;
    assert!(h
        .tickets
        .list_categories(GUILD_ID)
        .await
        .unwrap()
        .is_empty());
    assert!(last_response(&h.client)
        .data
        .unwrap()
        .content
        .to_lowercase()
        .contains("manage server"));

    // mgr: modal
    h.router
        .handle_interaction(
            h.client.clone(),
            modal_ix(
                "ticket_modal:mgr:add",
                vec![("slug", "nope"), ("name", "Nope")],
                USER_ID,
                0,
            ),
        )
        .await;
    assert!(h
        .tickets
        .list_categories(GUILD_ID)
        .await
        .unwrap()
        .is_empty());

    // Constants preserved
    assert_eq!(TICKET_UI_PREFIX, "ticket_ui:");
    assert_eq!(TICKET_MODAL_PREFIX, "ticket_modal:submit:");
    assert_eq!(TICKET_MGR_UI_PREFIX, "ticket_ui:mgr:");
    assert_eq!(TICKET_MGR_MODAL_PREFIX, "ticket_modal:mgr:");
}

#[tokio::test]
async fn editing_missing_category_falls_back_safely() {
    let h = setup_harness().await;

    // Attempt to open edit modal for a non-existent category
    h.router
        .handle_interaction(
            h.client.clone(),
            comp_ix(
                "ticket_ui:mgr:edit_modal:missing-cat",
                vec![],
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
            ),
        )
        .await;
    let edit_resp = last_response(&h.client);
    assert!(
        matches!(
            edit_resp.kind,
            InteractionResponseType::ChannelMessageWithSource
                | InteractionResponseType::UpdateMessage
        ),
        "unexpected response kind for missing category edit: {:?}",
        edit_resp.kind
    );
    let edit_data = edit_resp.data.expect("expected response data");
    if edit_resp.kind == InteractionResponseType::ChannelMessageWithSource {
        assert_eq!(edit_data.flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);
    }
    assert!(
        !edit_data.content.is_empty() || !edit_data.embeds.is_empty(),
        "expected safe error or overview message for missing category edit"
    );

    // Attempt to toggle a non-existent category
    h.router
        .handle_interaction(
            h.client.clone(),
            comp_ix(
                "ticket_ui:mgr:cat_toggle:missing-cat",
                vec![],
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
            ),
        )
        .await;
    let toggle_resp = last_response(&h.client);
    assert!(
        matches!(
            toggle_resp.kind,
            InteractionResponseType::ChannelMessageWithSource
                | InteractionResponseType::UpdateMessage
        ),
        "unexpected response kind for missing category toggle: {:?}",
        toggle_resp.kind
    );
    let toggle_data = toggle_resp.data.expect("expected response data");
    assert!(
        !toggle_data.content.is_empty() || !toggle_data.embeds.is_empty(),
        "expected safe error or overview message for missing category toggle"
    );
}
