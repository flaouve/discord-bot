mod common;

use std::sync::Arc;

use common::{open_memory_db, FakeClient};
use kekse_bot::bot::{
    ActionRow, ApplicationCommandData, ButtonStyle, CommandOption, CommandOptionValue, Component,
    Interaction, InteractionData, InteractionResponse, InteractionResponseData,
    InteractionResponseType, InteractionType, Member, MessageComponentData, ModalInputValue,
    ModalSubmitData, Permissions, SelectMenuKind, User, CANCEL_PREFIX, CONFIRM_PREFIX,
    EPHEMERAL_FLAG,
};
use kekse_bot::build_app;
use kekse_bot::snapshot::{
    parse_discord_template_json, SNAPSHOT_MODAL_PREFIX, SNAPSHOT_UI_PREFIX, TEMPLATE_MODAL_PREFIX,
    TEMPLATE_UI_PREFIX,
};
use kekse_bot::store::{GuildSettings, NewSnapshot, SnapshotPeriod};

const GUILD_ID: &str = "100000000000000050";
const ADMIN_ID: &str = "100000000000000051";
const USER_ID: &str = "100000000000000052";
const CH_GENERAL: &str = "200000000000000050";

fn setup_client() -> Arc<FakeClient> {
    let client = Arc::new(FakeClient::new("999000000000000001"));
    {
        let mut st = client.state.lock().unwrap();
        st.guild_names
            .insert(GUILD_ID.to_string(), "Test Guild".to_string());
        st.guild_owners
            .insert(GUILD_ID.to_string(), ADMIN_ID.to_string());
        st.member_permissions.insert(
            (GUILD_ID.to_string(), ADMIN_ID.to_string()),
            Ok(Permissions::ADMINISTRATOR),
        );
        st.member_permissions.insert(
            (GUILD_ID.to_string(), USER_ID.to_string()),
            Ok(Permissions::MANAGE_GUILD),
        );
    }
    client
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

fn slash(user_id: &str, perms: u64, name: &str, options: Vec<CommandOption>) -> Interaction {
    Interaction {
        id: "ix-slash".to_string(),
        kind: InteractionType::ApplicationCommand,
        guild_id: GUILD_ID.to_string(),
        channel_id: CH_GENERAL.to_string(),
        member: Some(make_member(user_id, perms)),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            id: String::new(),
            name: name.to_string(),
            options,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn subcmd(name: &str, options: Vec<CommandOption>) -> CommandOption {
    CommandOption {
        name: name.to_string(),
        value: CommandOptionValue::SubCommand(options),
    }
}

fn btn(user_id: &str, perms: u64, custom_id: &str) -> Interaction {
    Interaction {
        id: format!("ix-btn-{custom_id}"),
        kind: InteractionType::MessageComponent,
        guild_id: GUILD_ID.to_string(),
        channel_id: CH_GENERAL.to_string(),
        member: Some(make_member(user_id, perms)),
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: custom_id.to_string(),
            component_type: 2,
            values: vec![],
        }),
        ..Default::default()
    }
}

fn select(user_id: &str, perms: u64, custom_id: &str, values: Vec<&str>) -> Interaction {
    Interaction {
        id: format!("ix-sel-{custom_id}"),
        kind: InteractionType::MessageComponent,
        guild_id: GUILD_ID.to_string(),
        channel_id: CH_GENERAL.to_string(),
        member: Some(make_member(user_id, perms)),
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: custom_id.to_string(),
            component_type: 3,
            values: values.into_iter().map(str::to_string).collect(),
        }),
        ..Default::default()
    }
}

fn modal_submit(
    user_id: &str,
    perms: u64,
    custom_id: &str,
    fields: Vec<(&str, &str)>,
) -> Interaction {
    Interaction {
        id: format!("ix-modal-{custom_id}"),
        kind: InteractionType::ModalSubmit,
        guild_id: GUILD_ID.to_string(),
        channel_id: CH_GENERAL.to_string(),
        member: Some(make_member(user_id, perms)),
        data: InteractionData::ModalSubmit(ModalSubmitData {
            custom_id: custom_id.to_string(),
            components: fields
                .into_iter()
                .map(|(k, v)| {
                    vec![ModalInputValue {
                        custom_id: k.to_string(),
                        value: v.to_string(),
                    }]
                })
                .collect(),
        }),
        ..Default::default()
    }
}

fn last_response(client: &FakeClient) -> InteractionResponse {
    client
        .responses()
        .pop()
        .expect("expected interaction response")
        .resp
}

fn last_data(client: &FakeClient) -> InteractionResponseData {
    last_response(client).data.expect("expected response data")
}

fn assert_discord_bounds(data: &InteractionResponseData, is_modal: bool) {
    assert!(
        data.components.len() <= 5,
        "too many ActionRows: {}",
        data.components.len()
    );
    if is_modal {
        assert!(
            data.custom_id.chars().count() <= 100,
            "modal custom_id too long: {}",
            data.custom_id
        );
        let mut total_inputs = 0;
        for row in &data.components {
            assert_eq!(row.components.len(), 1, "modal row must have 1 TextInput");
            if let Component::TextInput {
                custom_id, label, ..
            } = &row.components[0]
            {
                total_inputs += 1;
                assert!(
                    custom_id.chars().count() <= 100,
                    "input custom_id too long: {custom_id}"
                );
                assert!(
                    label.chars().count() <= 45,
                    "modal label > 45 chars ({}): {label}",
                    label.chars().count()
                );
            } else {
                panic!("modal component must be TextInput");
            }
        }
        assert!(total_inputs <= 5, "too many modal inputs: {total_inputs}");
        return;
    }

    for row in &data.components {
        let mut buttons = 0;
        let mut selects = 0;
        for comp in &row.components {
            match comp {
                Component::Button { custom_id, .. } => {
                    buttons += 1;
                    assert!(
                        custom_id.chars().count() <= 100,
                        "button custom_id too long: {custom_id}"
                    );
                }
                Component::SelectMenu {
                    custom_id, options, ..
                } => {
                    selects += 1;
                    assert!(
                        custom_id.chars().count() <= 100,
                        "select custom_id too long: {custom_id}"
                    );
                    assert!(
                        options.len() <= 25,
                        "too many select options: {}",
                        options.len()
                    );
                }
                Component::TextInput { .. } => panic!("TextInput not allowed in message"),
            }
        }
        if selects > 0 {
            assert_eq!(
                row.components.len(),
                1,
                "SelectMenu must be sole component in row"
            );
        }
        assert!(buttons <= 5, "too many buttons in row: {buttons}");
    }

    for embed in &data.embeds {
        assert!(embed.title.chars().count() <= 256);
        assert!(embed.description.chars().count() <= 4096);
        assert!(embed.fields.len() <= 25);
        let mut total = embed.title.chars().count() + embed.description.chars().count();
        for f in &embed.fields {
            assert!(f.name.chars().count() <= 256);
            assert!(f.value.chars().count() <= 1024);
            total += f.name.chars().count() + f.value.chars().count();
        }
        if let Some(footer) = &embed.footer {
            assert!(footer.text.chars().count() <= 2048);
            total += footer.text.chars().count();
        }
        assert!(total <= 6000, "embed total > 6000 chars: {total}");
    }
}

fn collect_buttons(rows: &[ActionRow]) -> Vec<(String, String, ButtonStyle)> {
    let mut out = Vec::new();
    for row in rows {
        for comp in &row.components {
            if let Component::Button {
                custom_id,
                label,
                style,
                ..
            } = comp
            {
                out.push((custom_id.clone(), label.clone(), *style));
            }
        }
    }
    out
}

fn find_select<'a>(
    rows: &'a [ActionRow],
    id: &str,
) -> Option<(SelectMenuKind, &'a [kekse_bot::bot::SelectOption])> {
    for row in rows {
        for comp in &row.components {
            if let Component::SelectMenu {
                custom_id,
                kind,
                options,
                ..
            } = comp
            {
                if custom_id == id {
                    return Some((*kind, options.as_slice()));
                }
            }
        }
    }
    None
}

#[tokio::test]
async fn snapshot_panel_empty_create_quotas_and_restore_prompt() {
    assert_eq!(SNAPSHOT_UI_PREFIX, "snap_ui:");
    assert_eq!(SNAPSHOT_MODAL_PREFIX, "snap_modal:");

    let db = open_memory_db();
    let app = build_app(db.clone(), "Kekse");
    app.guilds
        .upsert(GuildSettings {
            guild_id: GUILD_ID.to_string(),
            embed_color: "#12AB34".to_string(),
            embed_footer: "Custom Snapshot Footer".to_string(),
            ..Default::default()
        })
        .await
        .unwrap();

    let client = setup_client();
    let c_dyn: Arc<dyn kekse_bot::bot::DiscordClient> = client.clone();

    // 1. /snapshot list renders themed interactive panel (empty state)
    app.router
        .handle_interaction(
            c_dyn.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "snapshot",
                vec![subcmd("list", vec![])],
            ),
        )
        .await;
    let data = last_data(&client);
    assert_eq!(data.flags, EPHEMERAL_FLAG);
    assert_discord_bounds(&data, false);
    assert_eq!(data.embeds[0].color, Some(0x12AB34));
    assert_eq!(
        data.embeds[0].footer.as_ref().unwrap().text,
        "Custom Snapshot Footer"
    );
    assert!(data.embeds[0].title.starts_with("Server Snapshots (0/"));
    assert!(data.embeds[0]
        .fields
        .iter()
        .any(|f| f.name == "Status" && f.value.contains("⚪")));
    assert!(!data.embeds[0].description.contains("⚪"));
    assert!(find_select(&data.components, "snap_ui:restore_select").is_none());

    let btns = collect_buttons(&data.components);
    assert!(btns.iter().any(|(id, _, _)| id == "snap_ui:create_modal"));
    assert!(btns.iter().any(|(id, _, _)| id == "snap_ui:quotas_modal"));
    assert!(btns.iter().any(|(id, _, _)| id == "snap_ui:refresh"));
    assert!(btns
        .iter()
        .any(|(id, _, _)| id == "settings_ui:nav:overview"));

    // 2. /snapshot panel subcommand works identically
    app.router
        .handle_interaction(
            c_dyn.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "snapshot",
                vec![subcmd("panel", vec![])],
            ),
        )
        .await;
    let panel_data = last_data(&client);
    assert_discord_bounds(&panel_data, false);
    assert!(panel_data.embeds[0]
        .title
        .starts_with("Server Snapshots (0/"));

    // 3. Create Snapshot modal open & submit
    app.router
        .handle_interaction(
            c_dyn.clone(),
            btn(ADMIN_ID, Permissions::ADMINISTRATOR, "snap_ui:create_modal"),
        )
        .await;
    let modal_resp = last_response(&client);
    assert_eq!(modal_resp.kind, InteractionResponseType::Modal);
    let modal_data = modal_resp.data.unwrap();
    assert_eq!(modal_data.custom_id, "snap_modal:create");
    assert_discord_bounds(&modal_data, true);

    app.router
        .handle_interaction(
            c_dyn.clone(),
            modal_submit(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "snap_modal:create",
                vec![("label", "Pre-Event")],
            ),
        )
        .await;
    let after_create = last_response(&client);
    assert_eq!(
        after_create.kind,
        InteractionResponseType::DeferredChannelMessageWithSource
    );
    let edit = client
        .edits()
        .pop()
        .expect("expected edited reply after defer");
    assert!(edit.content.contains("🟢"));
    assert!(edit.content.contains("Pre-Event"));
    assert!(edit.content.contains("Refresh"));

    // Refresh panel to confirm the created snapshot appears with Status field
    app.router
        .handle_interaction(
            c_dyn.clone(),
            btn(ADMIN_ID, Permissions::ADMINISTRATOR, "snap_ui:refresh"),
        )
        .await;
    let after_refresh = last_response(&client);
    assert_eq!(after_refresh.kind, InteractionResponseType::UpdateMessage);
    let after_create_data = after_refresh.data.unwrap();
    assert_discord_bounds(&after_create_data, false);
    assert!(after_create_data.embeds[0]
        .title
        .starts_with("Server Snapshots (1/"));
    assert!(after_create_data.embeds[0]
        .fields
        .iter()
        .any(|f| f.name == "Status" && f.value.contains("🟢")));
    assert!(after_create_data.embeds[0].description.contains("> "));
    assert!(after_create_data.embeds[0]
        .description
        .contains("Pre-Event"));
    assert!(!after_create_data.embeds[0].description.contains("🟢"));
    let (kind, opts) = find_select(&after_create_data.components, "snap_ui:restore_select")
        .expect("restore_select should appear once snapshot exists");
    assert_eq!(kind, SelectMenuKind::String);
    assert_eq!(opts.len(), 1);
    let snap_id_str = opts[0].value.clone();

    // 4. Selecting a snapshot in snap_ui:restore_select MUST open ConfirmationService prompt (never direct restore)
    app.router
        .handle_interaction(
            c_dyn.clone(),
            select(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "snap_ui:restore_select",
                vec![&snap_id_str],
            ),
        )
        .await;
    let confirm_data = last_data(&client);
    assert_discord_bounds(&confirm_data, false);
    assert_eq!(confirm_data.embeds[0].color, Some(0x12AB34));
    assert_eq!(confirm_data.embeds[0].title, "Confirm Snapshot Restore");
    let confirm_btns = collect_buttons(&confirm_data.components);
    assert!(confirm_btns
        .iter()
        .any(|(id, _, _)| id.starts_with(CONFIRM_PREFIX)));
    assert!(confirm_btns
        .iter()
        .any(|(id, _, _)| id.starts_with(CANCEL_PREFIX)));

    // 5. Edit Quotas modal open, invalid over-cap rejected, valid accepted
    app.router
        .handle_interaction(
            c_dyn.clone(),
            btn(ADMIN_ID, Permissions::ADMINISTRATOR, "snap_ui:quotas_modal"),
        )
        .await;
    let q_modal = last_response(&client);
    assert_eq!(q_modal.kind, InteractionResponseType::Modal);
    let q_modal_data = q_modal.data.unwrap();
    assert_eq!(q_modal_data.custom_id, "snap_modal:quotas");
    assert_discord_bounds(&q_modal_data, true);

    app.router
        .handle_interaction(
            c_dyn.clone(),
            modal_submit(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "snap_modal:quotas",
                vec![
                    ("hourly", "20"),
                    ("daily", "20"),
                    ("weekly", "20"),
                    ("yearly", "20"),
                ],
            ),
        )
        .await;
    let q_err_data = last_data(&client);
    assert_discord_bounds(&q_err_data, false);
    assert!(q_err_data.embeds[0].description.contains("> "));

    app.router
        .handle_interaction(
            c_dyn.clone(),
            modal_submit(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "snap_modal:quotas",
                vec![
                    ("hourly", "10"),
                    ("daily", "10"),
                    ("weekly", "10"),
                    ("yearly", "10"),
                ],
            ),
        )
        .await;
    let q_ok_data = last_data(&client);
    assert_discord_bounds(&q_ok_data, false);
    assert!(q_ok_data.embeds[0]
        .fields
        .iter()
        .any(|f| f.value.contains("40/40")));

    // 6. /snapshot quotas command returns themed embed with "40/40"
    app.router
        .handle_interaction(
            c_dyn.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "snapshot",
                vec![subcmd("quotas", vec![])],
            ),
        )
        .await;
    let quotas_cmd_data = last_data(&client);
    assert_discord_bounds(&quotas_cmd_data, false);
    assert_eq!(quotas_cmd_data.embeds[0].color, Some(0x12AB34));
    assert!(quotas_cmd_data.embeds[0].description.contains(
        "Hourly: **10**, Daily: **10**, Weekly: **10**, Yearly: **10** (allocated: 40/40"
    ));

    // 7. Refresh button updates in place
    app.router
        .handle_interaction(
            c_dyn.clone(),
            btn(ADMIN_ID, Permissions::ADMINISTRATOR, "snap_ui:refresh"),
        )
        .await;
    let refresh_resp = last_response(&client);
    assert_eq!(refresh_resp.kind, InteractionResponseType::UpdateMessage);
    assert_discord_bounds(&refresh_resp.data.unwrap(), false);
}

#[tokio::test]
async fn template_gallery_list_preview_apply_and_bounds() {
    assert_eq!(TEMPLATE_UI_PREFIX, "tpl_ui:");

    let db = open_memory_db();
    let app = build_app(db.clone(), "Kekse");
    app.guilds
        .upsert(GuildSettings {
            guild_id: GUILD_ID.to_string(),
            embed_color: "#ABCDEF".to_string(),
            embed_footer: "Template Footer".to_string(),
            ..Default::default()
        })
        .await
        .unwrap();

    let client = setup_client();
    let c_dyn: Arc<dyn kekse_bot::bot::DiscordClient> = client.clone();

    // 1. /template list preserves 11 fields and adds tpl_ui:select + Back to Settings
    app.router
        .handle_interaction(
            c_dyn.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "template",
                vec![subcmd("list", vec![])],
            ),
        )
        .await;
    let list_data = last_data(&client);
    assert_eq!(list_data.flags, EPHEMERAL_FLAG);
    assert_discord_bounds(&list_data, false);
    assert_eq!(list_data.embeds[0].fields.len(), 11);
    assert_eq!(list_data.embeds[0].color, Some(0xABCDEF));
    assert_eq!(
        list_data.embeds[0].footer.as_ref().unwrap().text,
        "Template Footer"
    );

    let (kind, opts) =
        find_select(&list_data.components, "tpl_ui:select").expect("tpl_ui:select must be present");
    assert_eq!(kind, SelectMenuKind::String);
    assert_eq!(opts.len(), 11);
    let list_btns = collect_buttons(&list_data.components);
    assert!(list_btns
        .iter()
        .any(|(id, _, _)| id == "settings_ui:nav:overview"));

    // 2. Selecting a template renders Template Preview card
    app.router
        .handle_interaction(
            c_dyn.clone(),
            select(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "tpl_ui:select",
                vec!["community"],
            ),
        )
        .await;
    let preview_resp = last_response(&client);
    assert_eq!(preview_resp.kind, InteractionResponseType::UpdateMessage);
    let preview_data = preview_resp.data.unwrap();
    assert_discord_bounds(&preview_data, false);
    assert_eq!(preview_data.embeds[0].color, Some(0xABCDEF));
    assert!(preview_data.embeds[0]
        .title
        .starts_with("Template Preview — "));
    let preview_btns = collect_buttons(&preview_data.components);
    assert!(preview_btns
        .iter()
        .any(|(id, _, style)| id == "tpl_ui:apply:community" && *style == ButtonStyle::Danger));
    assert!(preview_btns.iter().any(|(id, _, _)| id == "tpl_ui:list"));
    assert!(preview_btns
        .iter()
        .any(|(id, _, _)| id == "settings_ui:nav:overview"));

    // 3. Clicking Apply Template triggers ConfirmationService prompt (never direct apply)
    app.router
        .handle_interaction(
            c_dyn.clone(),
            btn(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "tpl_ui:apply:community",
            ),
        )
        .await;
    let confirm_data = last_data(&client);
    assert_discord_bounds(&confirm_data, false);
    assert_eq!(confirm_data.embeds[0].color, Some(0xABCDEF));
    assert_eq!(
        confirm_data.embeds[0].title,
        "Confirm Server Template Apply"
    );
    let confirm_btns = collect_buttons(&confirm_data.components);
    assert!(confirm_btns
        .iter()
        .any(|(id, _, _)| id.starts_with(CONFIRM_PREFIX)));
    assert!(confirm_btns
        .iter()
        .any(|(id, _, _)| id.starts_with(CANCEL_PREFIX)));

    // 4. All Templates button returns to 11-field list
    app.router
        .handle_interaction(
            c_dyn.clone(),
            btn(ADMIN_ID, Permissions::ADMINISTRATOR, "tpl_ui:list"),
        )
        .await;
    let back_list = last_response(&client);
    assert_eq!(back_list.kind, InteractionResponseType::UpdateMessage);
    let back_list_data = back_list.data.unwrap();
    assert_discord_bounds(&back_list_data, false);
    assert_eq!(back_list_data.embeds[0].fields.len(), 11);
}

#[tokio::test]
async fn snapshot_and_template_ui_reject_non_admins() {
    let db = open_memory_db();
    let app = build_app(db.clone(), "Kekse");
    // Seed a snapshot so restore_select has a valid target
    app.snapshots_repo
        .save_snapshot_with_retention(
            NewSnapshot {
                guild_id: GUILD_ID.to_string(),
                period: SnapshotPeriod::Manual,
                label: "seed".to_string(),
                created_by: ADMIN_ID.to_string(),
                data_json: "{}".to_string(),
                role_count: 1,
                channel_count: 1,
            },
            1_700_000_000_000,
        )
        .await
        .unwrap();

    let client = setup_client();
    let c_dyn: Arc<dyn kekse_bot::bot::DiscordClient> = client.clone();

    let interactions = vec![
        btn(USER_ID, Permissions::MANAGE_GUILD, "snap_ui:refresh"),
        btn(USER_ID, Permissions::MANAGE_GUILD, "snap_ui:create_modal"),
        btn(USER_ID, Permissions::MANAGE_GUILD, "snap_ui:quotas_modal"),
        select(
            USER_ID,
            Permissions::MANAGE_GUILD,
            "snap_ui:restore_select",
            vec!["1"],
        ),
        modal_submit(
            USER_ID,
            Permissions::MANAGE_GUILD,
            "snap_modal:create",
            vec![("label", "x")],
        ),
        modal_submit(
            USER_ID,
            Permissions::MANAGE_GUILD,
            "snap_modal:quotas",
            vec![
                ("hourly", "1"),
                ("daily", "1"),
                ("weekly", "1"),
                ("yearly", "1"),
            ],
        ),
        select(
            USER_ID,
            Permissions::MANAGE_GUILD,
            "tpl_ui:select",
            vec!["community"],
        ),
        btn(USER_ID, Permissions::MANAGE_GUILD, "tpl_ui:apply:community"),
        btn(USER_ID, Permissions::MANAGE_GUILD, "tpl_ui:list"),
        btn(USER_ID, Permissions::MANAGE_GUILD, "tpl_ui:custom_modal"),
        btn(
            USER_ID,
            Permissions::MANAGE_GUILD,
            "tpl_ui:custom_apply:8Cs5nqcZ8ytv",
        ),
        modal_submit(
            USER_ID,
            Permissions::MANAGE_GUILD,
            "tpl_modal:custom",
            vec![("template_link", "https://discord.new/8Cs5nqcZ8ytv")],
        ),
    ];

    for ix in interactions {
        let id = ix.id.clone();
        app.router.handle_interaction(c_dyn.clone(), ix).await;
        let data = last_data(&client);
        assert!(
            data.embeds.is_empty() && !data.content.is_empty(),
            "non-admin interaction {id} must be rejected with ephemeral error"
        );
    }

    // Direct open_panel calls must also enforce check_invoker_admin_or_owner
    let non_admin_ix = btn(
        USER_ID,
        Permissions::MANAGE_GUILD,
        "settings_ui:nav:snapshots",
    );
    app.snapshot_svc
        .open_panel(c_dyn.as_ref(), &non_admin_ix, true, "")
        .await;
    let d1 = last_data(&client);
    assert!(d1.embeds.is_empty() && !d1.content.is_empty());

    let non_admin_tpl_ix = btn(
        USER_ID,
        Permissions::MANAGE_GUILD,
        "settings_ui:nav:templates",
    );
    app.template_svc
        .open_panel(c_dyn.as_ref(), &non_admin_tpl_ix, true, "")
        .await;
    let d2 = last_data(&client);
    assert!(d2.embeds.is_empty() && !d2.content.is_empty());
}

fn sample_custom_template_json() -> &'static str {
    r#"{
        "code": "8Cs5nqcZ8ytv",
        "name": "UI Custom Community",
        "description": "Custom template for UI tests",
        "usage_count": 5,
        "serialized_source_guild": {
            "name": "Source UI Guild",
            "roles": [
                { "id": 0, "name": "@everyone", "color": 0, "hoist": false, "mentionable": false, "permissions": "104324673" },
                { "id": 1, "name": "Member", "color": 3447003, "hoist": false, "mentionable": false, "permissions": "104324673" },
                { "id": 2, "name": "Moderator", "color": 15158332, "hoist": true, "mentionable": true, "permissions": "268435462" }
            ],
            "channels": [
                {
                    "id": 10,
                    "type": 4,
                    "name": "Community",
                    "position": 0,
                    "parent_id": null,
                    "permission_overwrites": []
                },
                {
                    "id": 11,
                    "type": 0,
                    "name": "general",
                    "position": 1,
                    "parent_id": 10,
                    "topic": "General chat",
                    "permission_overwrites": []
                },
                {
                    "id": 12,
                    "type": 2,
                    "name": "Lobby",
                    "position": 2,
                    "parent_id": 10,
                    "bitrate": 64000,
                    "user_limit": 0,
                    "permission_overwrites": []
                }
            ]
        }
    }"#
}

#[tokio::test]
async fn template_panel_includes_custom_template_button() {
    assert_eq!(TEMPLATE_MODAL_PREFIX, "tpl_modal:");

    let db = open_memory_db();
    let app = build_app(db.clone(), "Kekse");
    let client = setup_client();
    let c_dyn: Arc<dyn kekse_bot::bot::DiscordClient> = client.clone();

    app.router
        .handle_interaction(
            c_dyn,
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "template",
                vec![subcmd("list", vec![])],
            ),
        )
        .await;

    let data = last_data(&client);
    assert_discord_bounds(&data, false);
    let btns = collect_buttons(&data.components);
    assert!(btns.iter().any(|(id, label, style)| {
        id == &format!("{TEMPLATE_UI_PREFIX}custom_modal")
            && label == "Custom Template (Link)"
            && *style == ButtonStyle::Primary
    }));
}

#[tokio::test]
async fn template_custom_modal_and_preview_flow() {
    let db = open_memory_db();
    let app = build_app(db.clone(), "Kekse");
    app.guilds
        .upsert(GuildSettings {
            guild_id: GUILD_ID.to_string(),
            embed_color: "#ABCDEF".to_string(),
            embed_footer: "Custom Preview Footer".to_string(),
            ..Default::default()
        })
        .await
        .unwrap();

    let client = setup_client();
    let tpl = parse_discord_template_json(sample_custom_template_json()).unwrap();
    client
        .state
        .lock()
        .unwrap()
        .discord_templates
        .insert("8Cs5nqcZ8ytv".to_string(), Ok(tpl));
    let c_dyn: Arc<dyn kekse_bot::bot::DiscordClient> = client.clone();

    // 1. Clicking Custom Template button opens modal
    app.router
        .handle_interaction(
            c_dyn.clone(),
            btn(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                &format!("{TEMPLATE_UI_PREFIX}custom_modal"),
            ),
        )
        .await;
    let modal_resp = last_response(&client);
    assert_eq!(modal_resp.kind, InteractionResponseType::Modal);
    let modal_data = modal_resp.data.unwrap();
    assert_eq!(
        modal_data.custom_id,
        format!("{TEMPLATE_MODAL_PREFIX}custom")
    );
    assert_discord_bounds(&modal_data, true);
    assert!(matches!(
        &modal_data.components[0].components[0],
        Component::TextInput { custom_id, required: true, .. } if custom_id == "template_link"
    ));

    // 2. Submitting valid link renders preview embed with Apply Custom Template button
    app.router
        .handle_interaction(
            c_dyn,
            modal_submit(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                &format!("{TEMPLATE_MODAL_PREFIX}custom"),
                vec![("template_link", "https://discord.new/8Cs5nqcZ8ytv")],
            ),
        )
        .await;
    let preview_data = last_data(&client);
    assert_eq!(preview_data.flags, EPHEMERAL_FLAG);
    assert_discord_bounds(&preview_data, false);
    assert_eq!(preview_data.embeds[0].color, Some(0xABCDEF));
    assert!(preview_data.embeds[0].title.contains("UI Custom Community"));
    let roles_field = preview_data.embeds[0]
        .fields
        .iter()
        .find(|f| f.name.starts_with("Roles"))
        .expect("Roles field expected");
    assert!(roles_field.value.contains("Moderator"));
    assert!(roles_field.value.contains("Member"));
    let channels_field = preview_data.embeds[0]
        .fields
        .iter()
        .find(|f| f.name == "Channels")
        .expect("Channels field expected");
    assert!(channels_field.value.contains('3'));

    let btns = collect_buttons(&preview_data.components);
    assert!(btns.iter().any(|(id, label, style)| {
        id == &format!("{TEMPLATE_UI_PREFIX}custom_apply:8Cs5nqcZ8ytv")
            && label == "Apply Custom Template"
            && *style == ButtonStyle::Danger
    }));
    assert!(btns
        .iter()
        .any(|(id, _, _)| id == &format!("{TEMPLATE_UI_PREFIX}list")));
    assert!(btns
        .iter()
        .any(|(id, _, _)| id == "settings_ui:nav:overview"));
}

#[tokio::test]
async fn template_custom_modal_rejects_invalid_link() {
    let db = open_memory_db();
    let app = build_app(db.clone(), "Kekse");
    let client = setup_client();
    let c_dyn: Arc<dyn kekse_bot::bot::DiscordClient> = client.clone();

    app.router
        .handle_interaction(
            c_dyn,
            modal_submit(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                &format!("{TEMPLATE_MODAL_PREFIX}custom"),
                vec![("template_link", "https://discord.gg/notatemplate")],
            ),
        )
        .await;

    let data = last_data(&client);
    assert_eq!(data.flags, EPHEMERAL_FLAG);
    assert!(data.embeds.is_empty());
    assert!(data.content.contains("Unsupported template URL"));
    assert!(data.content.contains("link"));
}

#[tokio::test]
async fn template_custom_apply_confirmation_executes_template() {
    let db = open_memory_db();
    let app = build_app(db.clone(), "Kekse");
    let client = setup_client();
    let tpl = parse_discord_template_json(sample_custom_template_json()).unwrap();
    {
        let mut st = client.state.lock().unwrap();
        st.member_permissions.insert(
            (GUILD_ID.to_string(), "999000000000000001".to_string()),
            Ok(Permissions::ALL),
        );
        st.member_positions.insert(
            (GUILD_ID.to_string(), "999000000000000001".to_string()),
            Ok((50, true)),
        );
        st.discord_templates
            .insert("8Cs5nqcZ8ytv".to_string(), Ok(tpl));
    }
    let c_dyn: Arc<dyn kekse_bot::bot::DiscordClient> = client.clone();

    // 1. Click Apply Custom Template -> ConfirmationService prompt
    app.router
        .handle_interaction(
            c_dyn.clone(),
            btn(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                &format!("{TEMPLATE_UI_PREFIX}custom_apply:8Cs5nqcZ8ytv"),
            ),
        )
        .await;
    let prompt_data = last_data(&client);
    assert_discord_bounds(&prompt_data, false);
    assert_eq!(prompt_data.embeds[0].title, "Confirm Custom Template Apply");
    let btns = collect_buttons(&prompt_data.components);
    let confirm_id = btns
        .iter()
        .find(|(id, _, _)| id.starts_with(CONFIRM_PREFIX))
        .map(|(id, _, _)| id.clone())
        .expect("confirm button expected");

    // 2. Confirm -> executes custom template apply with safety snapshot
    app.router
        .handle_interaction(
            c_dyn,
            btn(ADMIN_ID, Permissions::ADMINISTRATOR, &confirm_id),
        )
        .await;

    let snaps = app.snapshots_repo.list(GUILD_ID).await.unwrap();
    assert!(snaps
        .iter()
        .any(|s| s.label == "pre-custom-template-8Cs5nqcZ8ytv"));

    let st = client.state.lock().unwrap();
    let roles = st.guild_roles.get(GUILD_ID).cloned().unwrap_or_default();
    assert!(roles.iter().any(|r| r.name == "Member"));
    assert!(roles.iter().any(|r| r.name == "Moderator"));
    let channels = st.channels.get(GUILD_ID).cloned().unwrap_or_default();
    assert!(channels.iter().any(|c| c.name == "Community"));
    assert!(channels.iter().any(|c| c.name == "general"));
    assert!(channels.iter().any(|c| c.name == "Lobby"));
}

#[tokio::test]
async fn custom_template_modal_surfaces_fetch_error_cleanly() {
    let db = open_memory_db();
    let app = build_app(db.clone(), "Kekse");
    let client = setup_client();
    client.state.lock().unwrap().discord_templates.insert(
        "8Cs5nqcZ8ytv".to_string(),
        Err(kekse_bot::bot::DiscordError::NotFound {
            code: 10057,
            message: "Unknown Guild Template".to_string(),
        }),
    );
    let c_dyn: Arc<dyn kekse_bot::bot::DiscordClient> = client.clone();

    app.router
        .handle_interaction(
            c_dyn,
            modal_submit(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                &format!("{TEMPLATE_MODAL_PREFIX}custom"),
                vec![("template_link", "https://discord.new/8Cs5nqcZ8ytv")],
            ),
        )
        .await;

    let data = last_data(&client);
    assert_eq!(data.flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);
    assert!(data.embeds.is_empty());
    assert!(
        data.content.contains("Failed to load Discord template")
            && data.content.contains("8Cs5nqcZ8ytv"),
        "expected template fetch error message, got: {}",
        data.content
    );
}
