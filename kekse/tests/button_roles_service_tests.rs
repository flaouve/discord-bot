mod common;

use std::collections::HashSet;
use std::sync::Arc;

use common::{open_memory_db, FakeClient};
use kekse_bot::bot::{
    ApplicationCommandData, Interaction, InteractionData, InteractionType, Member,
    MessageComponentData, Permissions, RoleInfo, Router, User,
};
use kekse_bot::button_roles::{
    self, ButtonRoleService, ROLE_BTN_TOGGLE_PREFIX, ROLE_MGR_MODAL_PREFIX, ROLE_MGR_UI_PREFIX,
};
use kekse_bot::store::{
    ButtonRoleRepo, ButtonRoleStyle, GuildRepo, NewButtonRoleItem, NewButtonRolePanel,
};

const GUILD_ID: &str = "100000000000000001";
const OTHER_GUILD_ID: &str = "100000000000000002";
const OWNER_ID: &str = "200000000000000001";
const ADMIN_ID: &str = "200000000000000002";
const MEMBER_ID: &str = "200000000000000003";
const BOT_ID: &str = "900000000000000001";

const ROLE_A: &str = "300000000000000001";
const ROLE_B: &str = "300000000000000002";
const ROLE_C: &str = "300000000000000003";
const ROLE_D: &str = "300000000000000004";
const ROLE_MANAGED: &str = "300000000000000010";
const ROLE_DANGEROUS: &str = "300000000000000011";
const ROLE_ABOVE_BOT: &str = "300000000000000012";

fn setup_client() -> Arc<FakeClient> {
    let client = Arc::new(FakeClient::new(BOT_ID));
    let mut st = client.state.lock().unwrap();
    st.guild_owners
        .insert(GUILD_ID.to_string(), OWNER_ID.to_string());
    st.guild_owners
        .insert(OTHER_GUILD_ID.to_string(), OWNER_ID.to_string());

    st.member_permissions.insert(
        (GUILD_ID.to_string(), BOT_ID.to_string()),
        Ok(Permissions::MANAGE_ROLES),
    );
    st.member_positions
        .insert((GUILD_ID.to_string(), BOT_ID.to_string()), Ok((10, false)));

    st.member_permissions.insert(
        (GUILD_ID.to_string(), ADMIN_ID.to_string()),
        Ok(Permissions::ADMINISTRATOR | Permissions::MANAGE_GUILD),
    );
    st.member_permissions
        .insert((GUILD_ID.to_string(), MEMBER_ID.to_string()), Ok(0));

    for (rid, name, pos, perms, managed) in [
        (ROLE_A, "Role A", 3, 0, false),
        (ROLE_B, "Role B", 2, 0, false),
        (ROLE_C, "Role C", 1, 0, false),
        (ROLE_D, "Role D", 1, 0, false),
        (ROLE_MANAGED, "Bot Managed", 1, 0, true),
        (
            ROLE_DANGEROUS,
            "Admin Role",
            1,
            Permissions::ADMINISTRATOR,
            false,
        ),
        (ROLE_ABOVE_BOT, "High Role", 10, 0, false),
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

fn setup_service() -> (Arc<ButtonRoleService>, Arc<ButtonRoleRepo>, Arc<Router>) {
    let db = open_memory_db();
    let repo = Arc::new(ButtonRoleRepo::new(db.clone()));
    let guilds = Arc::new(GuildRepo::new(db));
    let router = Arc::new(Router::new());
    let svc = button_roles::register_with_cooldown(
        &router,
        repo.clone(),
        guilds,
        None,
        0x5865F2,
        std::time::Duration::ZERO,
    );
    (svc, repo, router)
}

fn button_interaction(
    guild_id: &str,
    user_id: &str,
    custom_id: &str,
    roles: &[&str],
    perms: u64,
) -> Interaction {
    Interaction {
        id: "700000000000000001".to_string(),
        token: "tok".to_string(),
        guild_id: guild_id.to_string(),
        channel_id: "500000000000000001".to_string(),
        locale: "en-US".to_string(),
        kind: InteractionType::MessageComponent,
        member: Some(Member {
            user: Some(User {
                id: user_id.to_string(),
                username: "tester".to_string(),
                bot: false,
                ..Default::default()
            }),
            roles: roles.iter().map(|r| (*r).to_string()).collect(),
            permissions: perms,
            ..Default::default()
        }),
        user: None,
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: custom_id.to_string(),
            values: Vec::new(),
            ..Default::default()
        }),
        message: None,
    }
}

fn command_interaction(guild_id: &str, user_id: &str, name: &str, perms: u64) -> Interaction {
    Interaction {
        id: "700000000000000002".to_string(),
        token: "tok".to_string(),
        guild_id: guild_id.to_string(),
        channel_id: "500000000000000001".to_string(),
        locale: "en-US".to_string(),
        kind: InteractionType::ApplicationCommand,
        member: Some(Member {
            user: Some(User {
                id: user_id.to_string(),
                username: "tester".to_string(),
                bot: false,
                ..Default::default()
            }),
            roles: Vec::new(),
            permissions: perms,
            ..Default::default()
        }),
        user: None,
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: name.to_string(),
            options: Vec::new(),
            ..Default::default()
        }),
        message: None,
    }
}

fn first_response_content(client: &FakeClient) -> String {
    let responses = client.responses();
    assert!(!responses.is_empty(), "expected at least one response");
    responses[0]
        .resp
        .data
        .as_ref()
        .map(|d| d.content.clone())
        .unwrap_or_default()
}

#[tokio::test]
async fn check_guild_owner_only_allows_owner_and_rejects_non_owner_admin() {
    let (svc, _, _) = setup_service();
    let client = setup_client();

    assert!(svc
        .check_guild_owner_only(client.as_ref(), GUILD_ID, OWNER_ID)
        .await
        .is_ok());

    let err = svc
        .check_guild_owner_only(client.as_ref(), GUILD_ID, ADMIN_ID)
        .await
        .expect_err("non-owner admin must be rejected");
    assert!(
        err.to_ascii_lowercase().contains("owner"),
        "expected owner-only error, got: {err}"
    );

    let err_missing = svc
        .check_guild_owner_only(client.as_ref(), "999999999999999999", OWNER_ID)
        .await
        .expect_err("unknown guild owner must fail closed");
    assert!(!err_missing.is_empty());
}

#[tokio::test]
async fn validate_role_safe_rejects_everyone_managed_dangerous_and_above_bot() {
    let (svc, _, _) = setup_service();
    let client = setup_client();

    assert!(svc
        .validate_role_safe(client.as_ref(), GUILD_ID, ROLE_A)
        .await
        .is_ok());

    assert!(svc
        .validate_role_safe(client.as_ref(), GUILD_ID, "not-a-snowflake")
        .await
        .is_err());
    assert!(svc
        .validate_role_safe(client.as_ref(), GUILD_ID, GUILD_ID)
        .await
        .is_err());
    assert!(svc
        .validate_role_safe(client.as_ref(), GUILD_ID, ROLE_MANAGED)
        .await
        .is_err());
    assert!(svc
        .validate_role_safe(client.as_ref(), GUILD_ID, ROLE_DANGEROUS)
        .await
        .is_err());
    assert!(svc
        .validate_role_safe(client.as_ref(), GUILD_ID, ROLE_ABOVE_BOT)
        .await
        .is_err());
}

#[tokio::test]
async fn public_button_toggle_on_grants_primary_and_transitive_linked_roles() {
    let (svc, repo, _) = setup_service();
    let client = setup_client();

    let panel = repo
        .create_panel(NewButtonRolePanel {
            guild_id: GUILD_ID.to_string(),
            slug: "main".to_string(),
            title: "Main Roles".to_string(),
            description: "Pick roles".to_string(),
            color_hex: String::new(),
            created_by: OWNER_ID.to_string(),
        })
        .await
        .unwrap();
    let item = repo
        .add_item(NewButtonRoleItem {
            panel_id: panel.id,
            guild_id: GUILD_ID.to_string(),
            role_id: ROLE_A.to_string(),
            label: "Role A".to_string(),
            style: ButtonRoleStyle::Primary,
        })
        .await
        .unwrap();

    repo.add_link(GUILD_ID, ROLE_A, ROLE_B, true).await.unwrap();
    repo.add_link(GUILD_ID, ROLE_B, ROLE_C, true).await.unwrap();

    let custom_id = format!("{ROLE_BTN_TOGGLE_PREFIX}{}:{}", panel.id, item.id);
    let ix = button_interaction(GUILD_ID, MEMBER_ID, &custom_id, &[], 0);
    svc.handle_public_button(client.clone(), ix).await;

    let added: HashSet<String> = client.role_adds().into_iter().map(|c| c.role_id).collect();
    assert!(added.contains(ROLE_A));
    assert!(added.contains(ROLE_B));
    assert!(added.contains(ROLE_C));
    assert!(client.role_removes().is_empty());

    let msg = first_response_content(&client);
    assert!(msg.contains(ROLE_A), "expected mention of ROLE_A in: {msg}");
    assert!(msg.contains(ROLE_B), "expected mention of ROLE_B in: {msg}");
    assert!(msg.contains(ROLE_C), "expected mention of ROLE_C in: {msg}");
}

#[tokio::test]
async fn public_button_runtime_recheck_refuses_role_that_became_dangerous() {
    let (svc, repo, _) = setup_service();
    let client = setup_client();

    let panel = repo
        .create_panel(NewButtonRolePanel {
            guild_id: GUILD_ID.to_string(),
            slug: "safe".to_string(),
            title: "Safe Roles".to_string(),
            description: String::new(),
            color_hex: String::new(),
            created_by: OWNER_ID.to_string(),
        })
        .await
        .unwrap();
    let item = repo
        .add_item(NewButtonRoleItem {
            panel_id: panel.id,
            guild_id: GUILD_ID.to_string(),
            role_id: ROLE_A.to_string(),
            label: "Role A".to_string(),
            style: ButtonRoleStyle::Primary,
        })
        .await
        .unwrap();
    repo.add_link(GUILD_ID, ROLE_A, ROLE_B, true).await.unwrap();

    // Case 1: primary role becomes dangerous after configuration
    {
        let mut st = client.state.lock().unwrap();
        st.roles.insert(
            (GUILD_ID.to_string(), ROLE_A.to_string()),
            Ok(RoleInfo {
                id: ROLE_A.to_string(),
                name: "Role A".to_string(),
                position: 3,
                permissions: Permissions::ADMINISTRATOR,
                managed: false,
            }),
        );
    }
    let custom_id = format!("{ROLE_BTN_TOGGLE_PREFIX}{}:{}", panel.id, item.id);
    svc.handle_public_button(
        client.clone(),
        button_interaction(GUILD_ID, MEMBER_ID, &custom_id, &[], 0),
    )
    .await;
    assert!(
        client.role_adds().is_empty(),
        "dangerous primary role must not be granted"
    );

    // Case 2: primary role is safe again, linked role B becomes dangerous
    {
        let mut st = client.state.lock().unwrap();
        st.roles.insert(
            (GUILD_ID.to_string(), ROLE_A.to_string()),
            Ok(RoleInfo {
                id: ROLE_A.to_string(),
                name: "Role A".to_string(),
                position: 3,
                permissions: 0,
                managed: false,
            }),
        );
        st.roles.insert(
            (GUILD_ID.to_string(), ROLE_B.to_string()),
            Ok(RoleInfo {
                id: ROLE_B.to_string(),
                name: "Role B".to_string(),
                position: 2,
                permissions: Permissions::MANAGE_ROLES,
                managed: false,
            }),
        );
        st.responses.clear();
    }
    svc.handle_public_button(
        client.clone(),
        button_interaction(GUILD_ID, MEMBER_ID, &custom_id, &[], 0),
    )
    .await;
    let added: HashSet<String> = client.role_adds().into_iter().map(|c| c.role_id).collect();
    assert!(
        added.contains(ROLE_A),
        "safe primary role should be granted"
    );
    assert!(
        !added.contains(ROLE_B),
        "linked role that became dangerous must be skipped"
    );
}

#[tokio::test]
async fn public_button_toggle_off_removes_primary_and_respects_sync_remove_and_shared_holder() {
    let (svc, repo, _) = setup_service();
    let client = setup_client();

    let panel = repo
        .create_panel(NewButtonRolePanel {
            guild_id: GUILD_ID.to_string(),
            slug: "sync".to_string(),
            title: "Sync Roles".to_string(),
            description: String::new(),
            color_hex: String::new(),
            created_by: OWNER_ID.to_string(),
        })
        .await
        .unwrap();
    let item = repo
        .add_item(NewButtonRoleItem {
            panel_id: panel.id,
            guild_id: GUILD_ID.to_string(),
            role_id: ROLE_A.to_string(),
            label: "Role A".to_string(),
            style: ButtonRoleStyle::Primary,
        })
        .await
        .unwrap();

    // A -> C (sync_remove = true), B -> C (sync_remove = true), A -> D (sync_remove = false)
    repo.add_link(GUILD_ID, ROLE_A, ROLE_C, true).await.unwrap();
    repo.add_link(GUILD_ID, ROLE_B, ROLE_C, true).await.unwrap();
    repo.add_link(GUILD_ID, ROLE_A, ROLE_D, false)
        .await
        .unwrap();

    let custom_id = format!("{ROLE_BTN_TOGGLE_PREFIX}{}:{}", panel.id, item.id);

    // User holds A, B, C, D -> removing A must keep C (held by B) and keep D (sync_remove=false)
    {
        let mut st = client.state.lock().unwrap();
        st.member_roles.insert(
            (GUILD_ID.to_string(), MEMBER_ID.to_string()),
            [ROLE_A, ROLE_B, ROLE_C, ROLE_D]
                .into_iter()
                .map(String::from)
                .collect(),
        );
    }
    svc.handle_public_button(
        client.clone(),
        button_interaction(
            GUILD_ID,
            MEMBER_ID,
            &custom_id,
            &[ROLE_A, ROLE_B, ROLE_C, ROLE_D],
            0,
        ),
    )
    .await;
    let removed: HashSet<String> = client
        .role_removes()
        .into_iter()
        .map(|c| c.role_id)
        .collect();
    assert!(removed.contains(ROLE_A));
    assert!(!removed.contains(ROLE_C), "C must be kept alive by B");
    assert!(!removed.contains(ROLE_D), "D has sync_remove = false");

    // Now user only holds A, C, D (no B) -> removing A should also remove C, still keep D
    {
        let mut st = client.state.lock().unwrap();
        st.role_removes.clear();
        st.responses.clear();
        st.member_roles.insert(
            (GUILD_ID.to_string(), MEMBER_ID.to_string()),
            [ROLE_A, ROLE_C, ROLE_D]
                .into_iter()
                .map(String::from)
                .collect(),
        );
    }
    svc.handle_public_button(
        client.clone(),
        button_interaction(
            GUILD_ID,
            MEMBER_ID,
            &custom_id,
            &[ROLE_A, ROLE_C, ROLE_D],
            0,
        ),
    )
    .await;
    let removed2: HashSet<String> = client
        .role_removes()
        .into_iter()
        .map(|c| c.role_id)
        .collect();
    assert!(removed2.contains(ROLE_A));
    assert!(
        removed2.contains(ROLE_C),
        "C should be removed when no other source held"
    );
    assert!(!removed2.contains(ROLE_D), "D has sync_remove = false");
}

#[tokio::test]
async fn public_button_rejects_cross_guild_and_cross_panel_custom_id_tampering() {
    let (svc, repo, _) = setup_service();
    let client = setup_client();

    let panel1 = repo
        .create_panel(NewButtonRolePanel {
            guild_id: GUILD_ID.to_string(),
            slug: "p1".to_string(),
            title: "Panel 1".to_string(),
            description: String::new(),
            color_hex: String::new(),
            created_by: OWNER_ID.to_string(),
        })
        .await
        .unwrap();
    let panel2 = repo
        .create_panel(NewButtonRolePanel {
            guild_id: GUILD_ID.to_string(),
            slug: "p2".to_string(),
            title: "Panel 2".to_string(),
            description: String::new(),
            color_hex: String::new(),
            created_by: OWNER_ID.to_string(),
        })
        .await
        .unwrap();
    let item1 = repo
        .add_item(NewButtonRoleItem {
            panel_id: panel1.id,
            guild_id: GUILD_ID.to_string(),
            role_id: ROLE_A.to_string(),
            label: "Role A".to_string(),
            style: ButtonRoleStyle::Primary,
        })
        .await
        .unwrap();

    // Cross-guild attempt
    let cross_guild_id = format!("{ROLE_BTN_TOGGLE_PREFIX}{}:{}", panel1.id, item1.id);
    svc.handle_public_button(
        client.clone(),
        button_interaction(OTHER_GUILD_ID, MEMBER_ID, &cross_guild_id, &[], 0),
    )
    .await;
    assert!(client.role_adds().is_empty());

    // Cross-panel attempt within same guild
    let cross_panel_id = format!("{ROLE_BTN_TOGGLE_PREFIX}{}:{}", panel2.id, item1.id);
    svc.handle_public_button(
        client.clone(),
        button_interaction(GUILD_ID, MEMBER_ID, &cross_panel_id, &[], 0),
    )
    .await;
    assert!(client.role_adds().is_empty());
}

#[tokio::test]
async fn router_allows_member_role_button_and_blocks_non_owner_roles_command() {
    let (_svc, repo, router) = setup_service();
    let client = setup_client();

    let panel = repo
        .create_panel(NewButtonRolePanel {
            guild_id: GUILD_ID.to_string(),
            slug: "r1".to_string(),
            title: "Roles".to_string(),
            description: String::new(),
            color_hex: String::new(),
            created_by: OWNER_ID.to_string(),
        })
        .await
        .unwrap();
    let item = repo
        .add_item(NewButtonRoleItem {
            panel_id: panel.id,
            guild_id: GUILD_ID.to_string(),
            role_id: ROLE_A.to_string(),
            label: "Role A".to_string(),
            style: ButtonRoleStyle::Primary,
        })
        .await
        .unwrap();

    let custom_id = format!("{ROLE_BTN_TOGGLE_PREFIX}{}:{}", panel.id, item.id);
    router
        .handle_interaction(
            client.clone(),
            button_interaction(GUILD_ID, MEMBER_ID, &custom_id, &[], 0),
        )
        .await;
    assert_eq!(client.role_adds().len(), 1);
    assert_eq!(client.role_adds()[0].role_id, ROLE_A);

    // Non-owner admin calling /roles must be rejected
    client.state.lock().unwrap().responses.clear();
    router
        .handle_interaction(
            client.clone(),
            command_interaction(
                GUILD_ID,
                ADMIN_ID,
                "roles",
                Permissions::ADMINISTRATOR | Permissions::MANAGE_GUILD,
            ),
        )
        .await;
    let msg = first_response_content(&client);
    assert!(
        msg.to_ascii_lowercase().contains("owner"),
        "expected owner-only denial for /roles, got: {msg}"
    );

    // Ensure manager prefixes are registered cleanly
    assert_eq!(ROLE_MGR_UI_PREFIX, "role_mgr:ui:");
    assert_eq!(ROLE_MGR_MODAL_PREFIX, "role_mgr:modal:");
}

#[tokio::test]
async fn discord_api_errors_are_sanitized_and_never_leaked_in_replies() {
    use kekse_bot::bot::DiscordError;

    let (svc, repo, _) = setup_service();
    let client = setup_client();
    let secret = "internal secret token xyz";

    let panel = repo
        .create_panel(NewButtonRolePanel {
            guild_id: GUILD_ID.to_string(),
            slug: "sec".to_string(),
            title: "Secret Test".to_string(),
            description: String::new(),
            color_hex: String::new(),
            created_by: OWNER_ID.to_string(),
        })
        .await
        .unwrap();
    let item = repo
        .add_item(NewButtonRoleItem {
            panel_id: panel.id,
            guild_id: GUILD_ID.to_string(),
            role_id: ROLE_A.to_string(),
            label: "Role A".to_string(),
            style: ButtonRoleStyle::Primary,
        })
        .await
        .unwrap();
    let custom_id = format!("{ROLE_BTN_TOGGLE_PREFIX}{}:{}", panel.id, item.id);

    // 1. Primary role_add error must not leak raw DiscordError::Api text.
    client.state.lock().unwrap().role_add_error = Some(DiscordError::Api(secret.to_string()));
    svc.handle_public_button(
        client.clone(),
        button_interaction(GUILD_ID, MEMBER_ID, &custom_id, &[], 0),
    )
    .await;
    let reply = first_response_content(&client);
    assert!(
        !reply.contains(secret),
        "raw DiscordError::Api must not leak in toggle-on reply: {reply}"
    );

    // 2. validate_role_safe error on bot permissions must not leak raw DiscordError::Api text.
    {
        let mut st = client.state.lock().unwrap();
        st.role_add_error = None;
        st.member_permissions.insert(
            (GUILD_ID.to_string(), BOT_ID.to_string()),
            Err(DiscordError::Api(secret.to_string())),
        );
    }
    let err = svc
        .validate_role_safe(client.as_ref(), GUILD_ID, ROLE_A)
        .await
        .expect_err("expected error on bot permissions failure");
    assert!(
        !err.contains(secret),
        "raw DiscordError::Api must not leak in validate_role_safe error: {err}"
    );
}

#[tokio::test]
async fn validate_role_safe_fails_closed_when_bot_user_id_is_empty() {
    let (svc, _, _) = setup_service();
    let client = Arc::new(FakeClient::new(""));
    {
        let mut st = client.state.lock().unwrap();
        st.guild_owners
            .insert(GUILD_ID.to_string(), OWNER_ID.to_string());
        st.roles.insert(
            (GUILD_ID.to_string(), ROLE_A.to_string()),
            Ok(RoleInfo {
                id: ROLE_A.to_string(),
                name: "Role A".to_string(),
                position: 3,
                permissions: 0,
                managed: false,
            }),
        );
    }
    let err = svc
        .validate_role_safe(client.as_ref(), GUILD_ID, ROLE_A)
        .await
        .expect_err("empty bot_user_id must fail closed");
    assert!(!err.is_empty());
}

#[tokio::test]
async fn linked_role_add_and_remove_skip_roles_already_present_or_absent() {
    let (svc, repo, _) = setup_service();
    let client = setup_client();

    let panel = repo
        .create_panel(NewButtonRolePanel {
            guild_id: GUILD_ID.to_string(),
            slug: "skip".to_string(),
            title: "Skip Test".to_string(),
            description: String::new(),
            color_hex: String::new(),
            created_by: OWNER_ID.to_string(),
        })
        .await
        .unwrap();
    let item = repo
        .add_item(NewButtonRoleItem {
            panel_id: panel.id,
            guild_id: GUILD_ID.to_string(),
            role_id: ROLE_A.to_string(),
            label: "Role A".to_string(),
            style: ButtonRoleStyle::Primary,
        })
        .await
        .unwrap();
    repo.add_link(GUILD_ID, ROLE_A, ROLE_B, true).await.unwrap();
    repo.add_link(GUILD_ID, ROLE_A, ROLE_C, true).await.unwrap();
    let custom_id = format!("{ROLE_BTN_TOGGLE_PREFIX}{}:{}", panel.id, item.id);

    // Toggle ON when member already holds ROLE_B (but not ROLE_A or ROLE_C).
    {
        let mut st = client.state.lock().unwrap();
        st.member_roles.insert(
            (GUILD_ID.to_string(), MEMBER_ID.to_string()),
            [ROLE_B].into_iter().map(String::from).collect(),
        );
    }
    svc.handle_public_button(
        client.clone(),
        button_interaction(GUILD_ID, MEMBER_ID, &custom_id, &[ROLE_B], 0),
    )
    .await;
    let added: HashSet<String> = client.role_adds().into_iter().map(|c| c.role_id).collect();
    assert!(added.contains(ROLE_A));
    assert!(
        !added.contains(ROLE_B),
        "must not redundantly re-add ROLE_B"
    );
    assert!(added.contains(ROLE_C));

    // Toggle OFF when member holds ROLE_A and ROLE_C (but not ROLE_B).
    {
        let mut st = client.state.lock().unwrap();
        st.role_removes.clear();
        st.responses.clear();
        st.member_roles.insert(
            (GUILD_ID.to_string(), MEMBER_ID.to_string()),
            [ROLE_A, ROLE_C].into_iter().map(String::from).collect(),
        );
    }
    svc.handle_public_button(
        client.clone(),
        button_interaction(GUILD_ID, MEMBER_ID, &custom_id, &[ROLE_A, ROLE_C], 0),
    )
    .await;
    let removed: HashSet<String> = client
        .role_removes()
        .into_iter()
        .map(|c| c.role_id)
        .collect();
    assert!(removed.contains(ROLE_A));
    assert!(
        !removed.contains(ROLE_B),
        "must not redundantly remove absent ROLE_B"
    );
    assert!(removed.contains(ROLE_C));
}
