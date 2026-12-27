mod common;

use std::sync::Arc;

use common::{open_memory_db, FakeClient};
use kekse_bot::bot::{
    Component, Interaction, InteractionData, InteractionType, Member, MessageComponentData,
    ModalInputValue, ModalSubmitData, Permissions, RoleInfo, User,
};
use kekse_bot::button_roles::{
    ButtonRoleService, ROLE_BTN_TOGGLE_PREFIX, ROLE_MGR_MODAL_PREFIX, ROLE_MGR_UI_PREFIX,
};
use kekse_bot::store::{
    ButtonRoleRepo, ButtonRoleStyle, GuildRepo, NewButtonRoleItem, NewButtonRolePanel,
};

const GUILD_ID: &str = "100000000000000001";
const OTHER_GUILD_ID: &str = "100000000000000002";
const OWNER_ID: &str = "200000000000000001";
const ADMIN_ID: &str = "200000000000000002";
const BOT_ID: &str = "900000000000000001";
const CHANNEL_ID: &str = "400000000000000001";
const OTHER_CHANNEL_ID: &str = "400000000000000002";

const ROLE_A: &str = "300000000000000001";
const ROLE_B: &str = "300000000000000002";
const ROLE_C: &str = "300000000000000003";
const ROLE_D: &str = "300000000000000004";
const ROLE_E: &str = "300000000000000005";
const ROLE_F: &str = "300000000000000006";
const ROLE_G: &str = "300000000000000007";
const ROLE_DANGEROUS: &str = "300000000000000011";

fn setup_client() -> Arc<FakeClient> {
    let client = Arc::new(FakeClient::new(BOT_ID));
    let mut st = client.state.lock().unwrap();
    st.guild_owners
        .insert(GUILD_ID.to_string(), OWNER_ID.to_string());
    st.guild_owners
        .insert(OTHER_GUILD_ID.to_string(), OWNER_ID.to_string());

    st.channel_guilds
        .insert(CHANNEL_ID.to_string(), Ok(GUILD_ID.to_string()));
    st.channel_guilds
        .insert(OTHER_CHANNEL_ID.to_string(), Ok(OTHER_GUILD_ID.to_string()));

    st.member_permissions.insert(
        (GUILD_ID.to_string(), BOT_ID.to_string()),
        Ok(Permissions::MANAGE_ROLES),
    );
    st.member_positions
        .insert((GUILD_ID.to_string(), BOT_ID.to_string()), Ok((10, false)));

    for (rid, name, pos, perms, managed) in [
        (ROLE_A, "Role A", 3, 0, false),
        (ROLE_B, "Role B", 2, 0, false),
        (ROLE_C, "Role C", 1, 0, false),
        (ROLE_D, "Role D", 1, 0, false),
        (ROLE_E, "Role E", 1, 0, false),
        (ROLE_F, "Role F", 1, 0, false),
        (ROLE_G, "Role G", 1, 0, false),
        (
            ROLE_DANGEROUS,
            "Admin Role",
            1,
            Permissions::ADMINISTRATOR,
            false,
        ),
        (GUILD_ID, "@everyone", 0, 0, false),
    ] {
        st.roles.insert(
            (GUILD_ID.to_string(), rid.to_string()),
            Ok(RoleInfo {
                id: rid.to_string(),
                name: name.to_string(),
                position: pos,
                permissions: perms,
                managed,
            }),
        );
    }
    drop(st);
    client
}

fn setup_service() -> (Arc<ButtonRoleService>, Arc<ButtonRoleRepo>) {
    let db = open_memory_db();
    let repo = Arc::new(ButtonRoleRepo::new(db.clone()));
    let guilds = Arc::new(GuildRepo::new(db));
    let svc = Arc::new(ButtonRoleService::new(repo.clone(), guilds, None, 0x5865F2));
    (svc, repo)
}

fn component_ix(user_id: &str, perms: u64, custom_id: &str, values: &[&str]) -> Interaction {
    Interaction {
        id: "700000000000000001".to_string(),
        token: "tok".to_string(),
        guild_id: GUILD_ID.to_string(),
        channel_id: CHANNEL_ID.to_string(),
        locale: "en-US".to_string(),
        kind: InteractionType::MessageComponent,
        member: Some(Member {
            user: Some(User {
                id: user_id.to_string(),
                username: "tester".to_string(),
                bot: false,
                ..Default::default()
            }),
            permissions: perms,
            ..Default::default()
        }),
        user: None,
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: custom_id.to_string(),
            values: values.iter().map(|v| (*v).to_string()).collect(),
            ..Default::default()
        }),
        message: None,
    }
}

fn modal_ix(user_id: &str, perms: u64, custom_id: &str, fields: &[(&str, &str)]) -> Interaction {
    Interaction {
        id: "700000000000000002".to_string(),
        token: "tok".to_string(),
        guild_id: GUILD_ID.to_string(),
        channel_id: CHANNEL_ID.to_string(),
        locale: "en-US".to_string(),
        kind: InteractionType::ModalSubmit,
        member: Some(Member {
            user: Some(User {
                id: user_id.to_string(),
                username: "tester".to_string(),
                bot: false,
                ..Default::default()
            }),
            permissions: perms,
            ..Default::default()
        }),
        user: None,
        data: InteractionData::ModalSubmit(ModalSubmitData {
            custom_id: custom_id.to_string(),
            components: fields
                .iter()
                .map(|(id, val)| {
                    vec![ModalInputValue {
                        custom_id: (*id).to_string(),
                        value: (*val).to_string(),
                    }]
                })
                .collect(),
        }),
        message: None,
    }
}

#[tokio::test]
async fn owner_only_gate_blocks_non_owner_admins_on_all_manager_entries() {
    let client = setup_client();
    let (svc, repo) = setup_service();
    let admin_perms = Permissions::ADMINISTRATOR | Permissions::MANAGE_GUILD;

    let open_ix = component_ix(
        ADMIN_ID,
        admin_perms,
        &format!("{ROLE_MGR_UI_PREFIX}nav:overview"),
        &[],
    );
    svc.open_manage_panel(client.as_ref(), &open_ix, false, "")
        .await;
    svc.handle_manager_component(client.clone(), open_ix).await;

    let create_ix = modal_ix(
        ADMIN_ID,
        admin_perms,
        &format!("{ROLE_MGR_MODAL_PREFIX}panel:create"),
        &[
            ("slug", "colors"),
            ("title", "Pick a Color"),
            ("description", "desc"),
            ("color", "#5865F2"),
        ],
    );
    svc.handle_manager_modal(client.clone(), create_ix).await;

    let panels = repo.list_panels(GUILD_ID).await.unwrap();
    assert!(panels.is_empty(), "non-owner admin must not create panels");

    let responses = client.responses();
    assert_eq!(responses.len(), 3);
    for resp in responses {
        let data = resp.resp.data.as_ref().unwrap();
        assert!(
            data.content.to_lowercase().contains("owner"),
            "expected owner-only error, got: {}",
            data.content
        );
    }
}

#[tokio::test]
async fn overview_renders_empty_and_populated_panels() {
    let client = setup_client();
    let (svc, repo) = setup_service();

    let ix = component_ix(
        OWNER_ID,
        0,
        &format!("{ROLE_MGR_UI_PREFIX}nav:overview"),
        &[],
    );
    svc.open_manage_panel(client.as_ref(), &ix, false, "").await;

    let first = client.responses().pop().unwrap();
    let embed = &first.resp.data.as_ref().unwrap().embeds[0];
    assert!(embed.title.contains("Button Roles"));
    assert!(embed.description.contains("No panels"));

    repo.create_panel(NewButtonRolePanel {
        guild_id: GUILD_ID.to_string(),
        slug: "games".to_string(),
        title: "Game Roles".to_string(),
        description: "Choose your games".to_string(),
        color_hex: "#5865F2".to_string(),
        created_by: OWNER_ID.to_string(),
    })
    .await
    .unwrap();

    svc.open_manage_panel(client.as_ref(), &ix, true, "Saved")
        .await;
    let second = client.responses().pop().unwrap();
    let embed = &second.resp.data.as_ref().unwrap().embeds[0];
    assert!(embed.description.contains("Saved"));
    assert!(embed.description.contains("1 panel"));
    assert_eq!(embed.fields.len(), 1);
    assert!(embed.fields[0].name.contains("Game Roles"));
}

#[tokio::test]
async fn create_panel_via_modal_and_delete_panel() {
    let client = setup_client();
    let (svc, repo) = setup_service();

    let create_ix = modal_ix(
        OWNER_ID,
        0,
        &format!("{ROLE_MGR_MODAL_PREFIX}panel:create"),
        &[
            ("slug", "notifications"),
            ("title", "Notification Roles"),
            ("description", "Stay informed"),
            ("color", "#00FF00"),
        ],
    );
    svc.handle_manager_modal(client.clone(), create_ix).await;

    let panels = repo.list_panels(GUILD_ID).await.unwrap();
    assert_eq!(panels.len(), 1);
    assert_eq!(panels[0].slug, "notifications");
    assert_eq!(panels[0].title, "Notification Roles");
    let panel_id = panels[0].id;

    let delete_ix = component_ix(
        OWNER_ID,
        0,
        &format!("{ROLE_MGR_UI_PREFIX}panel:delete:{panel_id}"),
        &[],
    );
    svc.handle_manager_component(client.clone(), delete_ix)
        .await;
    assert!(repo.list_panels(GUILD_ID).await.unwrap().is_empty());
}

#[tokio::test]
async fn add_edit_delete_button_flow_and_danger_role_rejection() {
    let client = setup_client();
    let (svc, repo) = setup_service();

    let panel = repo
        .create_panel(NewButtonRolePanel {
            guild_id: GUILD_ID.to_string(),
            slug: "team".to_string(),
            title: "Team Roles".to_string(),
            description: "Pick a team".to_string(),
            color_hex: "#5865F2".to_string(),
            created_by: OWNER_ID.to_string(),
        })
        .await
        .unwrap();

    // Dangerous role rejected on role select
    let bad_pick = component_ix(
        OWNER_ID,
        0,
        &format!("{ROLE_MGR_UI_PREFIX}btn:add_role:{}", panel.id),
        &[ROLE_DANGEROUS],
    );
    svc.handle_manager_component(client.clone(), bad_pick).await;
    let resp = client.responses().pop().unwrap();
    let data = resp.resp.data.as_ref().unwrap();
    assert!(
        data.content.contains("privileged"),
        "expected privileged error, got {}",
        data.content
    );

    // Safe role opens modal
    let good_pick = component_ix(
        OWNER_ID,
        0,
        &format!("{ROLE_MGR_UI_PREFIX}btn:add_role:{}", panel.id),
        &[ROLE_A],
    );
    svc.handle_manager_component(client.clone(), good_pick)
        .await;
    let resp = client.responses().pop().unwrap();
    let data = resp.resp.data.as_ref().unwrap();
    assert_eq!(
        data.custom_id,
        format!("{ROLE_MGR_MODAL_PREFIX}btn:add:{}:{ROLE_A}", panel.id)
    );

    // Submit add button modal
    let add_modal = modal_ix(
        OWNER_ID,
        0,
        &format!("{ROLE_MGR_MODAL_PREFIX}btn:add:{}:{ROLE_A}", panel.id),
        &[("label", "Alpha"), ("style", "success")],
    );
    svc.handle_manager_modal(client.clone(), add_modal).await;

    let items = repo.list_items(GUILD_ID, panel.id).await.unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].label, "Alpha");
    assert_eq!(items[0].style, ButtonRoleStyle::Success);

    // Edit button modal
    let edit_modal = modal_ix(
        OWNER_ID,
        0,
        &format!(
            "{ROLE_MGR_MODAL_PREFIX}btn:edit:{}:{}",
            panel.id, items[0].id
        ),
        &[("label", "Alpha Squad"), ("style", "danger")],
    );
    svc.handle_manager_modal(client.clone(), edit_modal).await;
    let items = repo.list_items(GUILD_ID, panel.id).await.unwrap();
    assert_eq!(items[0].label, "Alpha Squad");
    assert_eq!(items[0].style, ButtonRoleStyle::Danger);

    // Delete button
    let del_btn = component_ix(
        OWNER_ID,
        0,
        &format!(
            "{ROLE_MGR_UI_PREFIX}btn:delete:{}:{}",
            panel.id, items[0].id
        ),
        &[],
    );
    svc.handle_manager_component(client.clone(), del_btn).await;
    assert!(repo
        .list_items(GUILD_ID, panel.id)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn publish_rejects_foreign_channel_and_edits_existing_message_on_republish() {
    let client = setup_client();
    let (svc, repo) = setup_service();

    let panel = repo
        .create_panel(NewButtonRolePanel {
            guild_id: GUILD_ID.to_string(),
            slug: "pub".to_string(),
            title: "Publish Test".to_string(),
            description: "Select roles".to_string(),
            color_hex: "#5865F2".to_string(),
            created_by: OWNER_ID.to_string(),
        })
        .await
        .unwrap();
    repo.add_item(NewButtonRoleItem {
        panel_id: panel.id,
        guild_id: GUILD_ID.to_string(),
        role_id: ROLE_A.to_string(),
        label: "Role A".to_string(),
        style: ButtonRoleStyle::Primary,
    })
    .await
    .unwrap();

    // Foreign channel rejected
    let foreign_ix = component_ix(
        OWNER_ID,
        0,
        &format!("{ROLE_MGR_UI_PREFIX}panel:publish_ch:{}", panel.id),
        &[OTHER_CHANNEL_ID],
    );
    svc.handle_manager_component(client.clone(), foreign_ix)
        .await;
    assert!(client.complex_messages().is_empty());

    // Valid publish sends new message and persists message_id
    let pub_ix = component_ix(
        OWNER_ID,
        0,
        &format!("{ROLE_MGR_UI_PREFIX}panel:publish_ch:{}", panel.id),
        &[CHANNEL_ID],
    );
    svc.handle_manager_component(client.clone(), pub_ix.clone())
        .await;
    assert_eq!(client.complex_messages().len(), 1);
    let updated = repo
        .get_panel_by_id(GUILD_ID, panel.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(updated.channel_id, CHANNEL_ID);
    assert!(!updated.message_id.is_empty());
    let first_msg_id = updated.message_id.clone();

    // Re-publish to same channel edits existing message instead of sending a new one
    svc.handle_manager_component(client.clone(), pub_ix).await;
    assert_eq!(client.complex_messages().len(), 1);
    let edited = client.edited_messages();
    assert_eq!(edited.len(), 1);
    assert_eq!(edited[0].channel_id, CHANNEL_ID);
    assert_eq!(edited[0].message_id, first_msg_id);
}

#[tokio::test]
async fn linked_roles_add_cycle_reject_toggle_sync_and_delete() {
    let client = setup_client();
    let (svc, repo) = setup_service();

    // Add A -> B
    let add_ix = component_ix(
        OWNER_ID,
        0,
        &format!("{ROLE_MGR_UI_PREFIX}link:tgt_role:{ROLE_A}"),
        &[ROLE_B],
    );
    svc.handle_manager_component(client.clone(), add_ix).await;
    let links = repo.list_links(GUILD_ID).await.unwrap();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].source_role_id, ROLE_A);
    assert_eq!(links[0].target_role_id, ROLE_B);
    assert!(!links[0].sync_remove);

    // Cycle B -> A rejected
    let cycle_ix = component_ix(
        OWNER_ID,
        0,
        &format!("{ROLE_MGR_UI_PREFIX}link:tgt_role:{ROLE_B}"),
        &[ROLE_A],
    );
    svc.handle_manager_component(client.clone(), cycle_ix).await;
    let resp = client.responses().pop().unwrap();
    let data = resp.resp.data.as_ref().unwrap();
    assert!(
        data.embeds.is_empty() && data.content.to_lowercase().contains("cycle")
            || data
                .embeds
                .first()
                .map(|e| e.description.to_lowercase().contains("cycle"))
                .unwrap_or(false),
        "expected cycle error in response: {:?}",
        data
    );
    assert_eq!(repo.list_links(GUILD_ID).await.unwrap().len(), 1);

    // Toggle sync_remove on
    let link_id = links[0].id;
    let toggle_ix = component_ix(
        OWNER_ID,
        0,
        &format!("{ROLE_MGR_UI_PREFIX}link:toggle_sync:{link_id}"),
        &[],
    );
    svc.handle_manager_component(client.clone(), toggle_ix)
        .await;
    let link = repo.get_link(GUILD_ID, link_id).await.unwrap().unwrap();
    assert!(link.sync_remove);

    // Delete link
    let del_ix = component_ix(
        OWNER_ID,
        0,
        &format!("{ROLE_MGR_UI_PREFIX}link:delete:{link_id}"),
        &[],
    );
    svc.handle_manager_component(client.clone(), del_ix).await;
    assert!(repo.list_links(GUILD_ID).await.unwrap().is_empty());
}

#[tokio::test]
async fn public_panel_message_chunks_seven_buttons_into_five_and_two() {
    let (_client, _) = (setup_client(), 0);
    let (svc, repo) = setup_service();

    let panel = repo
        .create_panel(NewButtonRolePanel {
            guild_id: GUILD_ID.to_string(),
            slug: "seven".to_string(),
            title: "Seven Roles".to_string(),
            description: "Choose from seven".to_string(),
            color_hex: "#112233".to_string(),
            created_by: OWNER_ID.to_string(),
        })
        .await
        .unwrap();

    for (rid, label) in [
        (ROLE_A, "A"),
        (ROLE_B, "B"),
        (ROLE_C, "C"),
        (ROLE_D, "D"),
        (ROLE_E, "E"),
        (ROLE_F, "F"),
        (ROLE_G, "G"),
    ] {
        repo.add_item(NewButtonRoleItem {
            panel_id: panel.id,
            guild_id: GUILD_ID.to_string(),
            role_id: rid.to_string(),
            label: label.to_string(),
            style: ButtonRoleStyle::Primary,
        })
        .await
        .unwrap();
    }
    repo.add_link(GUILD_ID, ROLE_A, ROLE_B, false)
        .await
        .unwrap();

    let items = repo.list_items(GUILD_ID, panel.id).await.unwrap();
    let links = repo.list_links(GUILD_ID).await.unwrap();
    let msg = svc
        .build_public_panel_message(GUILD_ID, &panel, &items, &links)
        .await
        .unwrap();

    assert_eq!(msg.embeds.len(), 1);
    assert_eq!(msg.embeds[0].color, Some(0x112233));
    assert!(
        msg.embeds[0]
            .description
            .contains(&format!("↳ <@&{ROLE_B}>")),
        "expected linked role hint in description, got: {}",
        msg.embeds[0].description
    );

    assert_eq!(msg.components.len(), 2);
    assert_eq!(msg.components[0].components.len(), 5);
    assert_eq!(msg.components[1].components.len(), 2);

    match &msg.components[0].components[0] {
        Component::Button {
            custom_id, label, ..
        } => {
            assert_eq!(
                custom_id,
                &format!("{ROLE_BTN_TOGGLE_PREFIX}{}:{}", panel.id, items[0].id)
            );
            assert_eq!(label, "A");
        }
        other => panic!("expected button, got {other:?}"),
    }
}

#[tokio::test]
async fn linked_roles_view_paginates_beyond_25_and_clamps_page() {
    let client = setup_client();
    let (svc, repo) = setup_service();

    for i in 0..27 {
        repo.add_link(GUILD_ID, &format!("src-{i}"), &format!("tgt-{i}"), false)
            .await
            .unwrap();
    }

    // Page 0 via nav:links
    let page0_ix = component_ix(OWNER_ID, 0, &format!("{ROLE_MGR_UI_PREFIX}nav:links"), &[]);
    svc.handle_manager_component(client.clone(), page0_ix).await;
    let resp0 = client.responses().pop().unwrap();
    let data0 = resp0.resp.data.as_ref().unwrap();
    let embed0 = &data0.embeds[0];
    assert_eq!(embed0.fields.len(), 25);
    assert!(
        embed0.description.contains("Page 1/2"),
        "got: {}",
        embed0.description
    );

    // Verify Previous disabled and Next enabled on page 0
    let nav_row0 = &data0.components[1].components;
    match (&nav_row0[0], &nav_row0[1]) {
        (
            Component::Button {
                custom_id: prev_id,
                disabled: prev_dis,
                ..
            },
            Component::Button {
                custom_id: next_id,
                disabled: next_dis,
                ..
            },
        ) => {
            assert_eq!(prev_id, &format!("{ROLE_MGR_UI_PREFIX}link:page:0"));
            assert!(*prev_dis);
            assert_eq!(next_id, &format!("{ROLE_MGR_UI_PREFIX}link:page:1"));
            assert!(!*next_dis);
        }
        other => panic!("expected pagination buttons, got {other:?}"),
    }

    // Page 1 shows links #26 and #27
    let page1_ix = component_ix(
        OWNER_ID,
        0,
        &format!("{ROLE_MGR_UI_PREFIX}link:page:1"),
        &[],
    );
    svc.handle_manager_component(client.clone(), page1_ix).await;
    let resp1 = client.responses().pop().unwrap();
    let data1 = resp1.resp.data.as_ref().unwrap();
    let embed1 = &data1.embeds[0];
    assert_eq!(embed1.fields.len(), 2);
    assert!(
        embed1.description.contains("Page 2/2"),
        "got: {}",
        embed1.description
    );
    assert!(embed1.fields[0].value.contains("src-25"));
    assert!(embed1.fields[1].value.contains("src-26"));

    // Verify Previous enabled and Next disabled on page 1
    let nav_row1 = &data1.components[1].components;
    match (&nav_row1[0], &nav_row1[1]) {
        (
            Component::Button {
                custom_id: prev_id,
                disabled: prev_dis,
                ..
            },
            Component::Button {
                disabled: next_dis, ..
            },
        ) => {
            assert_eq!(prev_id, &format!("{ROLE_MGR_UI_PREFIX}link:page:0"));
            assert!(!*prev_dis);
            assert!(*next_dis);
        }
        other => panic!("expected pagination buttons, got {other:?}"),
    }

    // Out-of-range page clamps to last valid page (page 2)
    let clamp_ix = component_ix(
        OWNER_ID,
        0,
        &format!("{ROLE_MGR_UI_PREFIX}link:page:99"),
        &[],
    );
    svc.handle_manager_component(client.clone(), clamp_ix).await;
    let resp_c = client.responses().pop().unwrap();
    let embed_c = &resp_c.resp.data.as_ref().unwrap().embeds[0];
    assert!(embed_c.description.contains("Page 2/2"));
    assert_eq!(embed_c.fields.len(), 2);
}

#[tokio::test]
async fn seed_color_roles_creates_panel_roles_and_is_idempotent() {
    let client = setup_client();
    let (svc, repo) = setup_service();

    // Non-owner admin must be blocked from seeding color roles.
    let admin_ix = component_ix(
        ADMIN_ID,
        Permissions::ADMINISTRATOR | Permissions::MANAGE_GUILD,
        &format!("{ROLE_MGR_UI_PREFIX}preset:colors"),
        &[],
    );
    svc.handle_manager_component(client.clone(), admin_ix).await;
    assert!(repo.list_panels(GUILD_ID).await.unwrap().is_empty());
    assert!(client.state.lock().unwrap().created_roles.is_empty());

    // Overview includes the Color Roles preset button.
    let open_ix = component_ix(
        OWNER_ID,
        0,
        &format!("{ROLE_MGR_UI_PREFIX}nav:overview"),
        &[],
    );
    svc.open_manage_panel(client.as_ref(), &open_ix, false, "")
        .await;
    let ov = client.responses().pop().unwrap();
    let ov_buttons = &ov.resp.data.as_ref().unwrap().components[0].components;
    assert!(
        ov_buttons.iter().any(|c| matches!(
            c,
            Component::Button { custom_id, .. }
                if custom_id == &format!("{ROLE_MGR_UI_PREFIX}preset:colors")
        )),
        "expected preset:colors button on overview, got {ov_buttons:?}"
    );

    // Owner clicks Color Roles -> creates 10 zero-perm roles and "colors" panel with 10 buttons.
    let seed_ix = component_ix(
        OWNER_ID,
        0,
        &format!("{ROLE_MGR_UI_PREFIX}preset:colors"),
        &[],
    );
    svc.handle_manager_component(client.clone(), seed_ix.clone())
        .await;
    let panel = repo
        .get_panel_by_slug(GUILD_ID, "colors")
        .await
        .unwrap()
        .expect("colors panel should be created");
    let items = repo.list_items(GUILD_ID, panel.id).await.unwrap();
    assert_eq!(items.len(), 10);

    let created = client.state.lock().unwrap().created_roles.clone();
    assert_eq!(created.len(), 10);
    for (_, role) in &created {
        assert_eq!(role.permissions, 0);
        assert_ne!(role.color, 0);
    }

    // Running it a second time is idempotent (reuses existing panel & roles, creates 0 new roles).
    svc.handle_manager_component(client.clone(), seed_ix).await;
    let created_after = client.state.lock().unwrap().created_roles.len();
    assert_eq!(created_after, 10);
    let items_after = repo.list_items(GUILD_ID, panel.id).await.unwrap();
    assert_eq!(items_after.len(), 10);
}
