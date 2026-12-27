use kekse_bot::store::{
    normalize_panel_slug, ButtonRoleRepo, ButtonRoleStyle, NewButtonRoleItem, NewButtonRolePanel,
    SqliteDb, StoreError, MAX_BUTTONS_PER_PANEL, MAX_PANELS_PER_GUILD, MAX_RESOLVED_LINKED_ROLES,
    MAX_ROLE_LINKS_PER_GUILD,
};

fn setup_repo() -> ButtonRoleRepo {
    let db = SqliteDb::open(":memory:").expect("open :memory:");
    db.migrate().expect("migrate");
    ButtonRoleRepo::new(db)
}

#[test]
fn normalize_panel_slug_validates_and_normalizes() {
    assert_eq!(normalize_panel_slug("  Games_1-2 ").unwrap(), "games_1-2");
    assert!(normalize_panel_slug("").is_err());
    assert!(normalize_panel_slug("   ").is_err());
    assert!(normalize_panel_slug("has space").is_err());
    assert!(normalize_panel_slug("bad!slug").is_err());
    assert!(normalize_panel_slug(&"a".repeat(33)).is_err());
    assert_eq!(normalize_panel_slug(&"a".repeat(32)).unwrap().len(), 32);
}

#[test]
fn button_role_style_roundtrip() {
    for style in [
        ButtonRoleStyle::Primary,
        ButtonRoleStyle::Secondary,
        ButtonRoleStyle::Success,
        ButtonRoleStyle::Danger,
    ] {
        assert_eq!(ButtonRoleStyle::parse(style.as_str()), Some(style));
    }
    assert_eq!(ButtonRoleStyle::parse("UNKNOWN"), None);
}

#[tokio::test]
async fn panel_crud_limits_and_cascade_delete() {
    let repo = setup_repo();

    let created = repo
        .create_panel(NewButtonRolePanel {
            guild_id: "g1".to_string(),
            slug: "  Games ".to_string(),
            title: "Pick Games".to_string(),
            description: "Choose your games".to_string(),
            color_hex: "#5865F2".to_string(),
            created_by: "owner-1".to_string(),
        })
        .await
        .expect("create panel");
    assert_eq!(created.slug, "games");
    assert_eq!(created.title, "Pick Games");
    assert!(created.channel_id.is_empty());
    assert!(created.message_id.is_empty());

    // Duplicate slug rejected
    let dup = repo
        .create_panel(NewButtonRolePanel {
            guild_id: "g1".to_string(),
            slug: "games".to_string(),
            title: "Duplicate".to_string(),
            description: String::new(),
            color_hex: String::new(),
            created_by: "owner-1".to_string(),
        })
        .await;
    assert!(matches!(dup, Err(StoreError::Validation(_))));

    // Lookup by id and slug
    let by_id = repo
        .get_panel_by_id("g1", created.id)
        .await
        .unwrap()
        .expect("panel by id");
    assert_eq!(by_id.id, created.id);
    assert!(repo
        .get_panel_by_id("other-guild", created.id)
        .await
        .unwrap()
        .is_none());
    let by_slug = repo
        .get_panel_by_slug("g1", "GAMES")
        .await
        .unwrap()
        .expect("panel by slug");
    assert_eq!(by_slug.id, created.id);

    // Update embed
    let updated = repo
        .update_panel_embed("g1", created.id, "New Title", "New Desc", "#FF0000")
        .await
        .unwrap();
    assert_eq!(updated.title, "New Title");
    assert_eq!(updated.description, "New Desc");
    assert_eq!(updated.color_hex, "#FF0000");

    // Set published
    repo.set_panel_published("g1", created.id, "ch-1", "msg-1")
        .await
        .unwrap();
    let pub_panel = repo
        .get_panel_by_id("g1", created.id)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(pub_panel.channel_id, "ch-1");
    assert_eq!(pub_panel.message_id, "msg-1");

    // Add item then cascade delete panel
    let item = repo
        .add_item(NewButtonRoleItem {
            panel_id: created.id,
            guild_id: "g1".to_string(),
            role_id: "r1".to_string(),
            label: "FPS".to_string(),
            style: ButtonRoleStyle::Primary,
        })
        .await
        .unwrap();
    assert!(repo
        .get_item("g1", created.id, item.id)
        .await
        .unwrap()
        .is_some());

    assert!(repo.delete_panel("g1", created.id).await.unwrap());
    assert!(!repo.delete_panel("g1", created.id).await.unwrap());
    assert!(repo
        .get_item("g1", created.id, item.id)
        .await
        .unwrap()
        .is_none());
    assert!(repo.list_items("g1", created.id).await.unwrap().is_empty());

    // Enforce MAX_PANELS_PER_GUILD
    for i in 0..MAX_PANELS_PER_GUILD {
        repo.create_panel(NewButtonRolePanel {
            guild_id: "g-limit".to_string(),
            slug: format!("p-{i}"),
            title: format!("Panel {i}"),
            description: String::new(),
            color_hex: String::new(),
            created_by: "owner-1".to_string(),
        })
        .await
        .unwrap();
    }
    let overflow = repo
        .create_panel(NewButtonRolePanel {
            guild_id: "g-limit".to_string(),
            slug: "p-overflow".to_string(),
            title: "Too many".to_string(),
            description: String::new(),
            color_hex: String::new(),
            created_by: "owner-1".to_string(),
        })
        .await;
    assert!(matches!(overflow, Err(StoreError::Validation(_))));
    assert_eq!(
        repo.list_panels("g-limit").await.unwrap().len(),
        MAX_PANELS_PER_GUILD
    );
}

#[tokio::test]
async fn item_crud_duplicate_role_scoped_lookup_and_max_limit() {
    let repo = setup_repo();

    let p1 = repo
        .create_panel(NewButtonRolePanel {
            guild_id: "g1".to_string(),
            slug: "p1".to_string(),
            title: "Panel 1".to_string(),
            description: String::new(),
            color_hex: String::new(),
            created_by: "owner".to_string(),
        })
        .await
        .unwrap();
    let p2 = repo
        .create_panel(NewButtonRolePanel {
            guild_id: "g1".to_string(),
            slug: "p2".to_string(),
            title: "Panel 2".to_string(),
            description: String::new(),
            color_hex: String::new(),
            created_by: "owner".to_string(),
        })
        .await
        .unwrap();

    let first = repo
        .add_item(NewButtonRoleItem {
            panel_id: p1.id,
            guild_id: "g1".to_string(),
            role_id: "r-0".to_string(),
            label: "Role 0".to_string(),
            style: ButtonRoleStyle::Primary,
        })
        .await
        .unwrap();

    // Duplicate role in same panel rejected
    let dup = repo
        .add_item(NewButtonRoleItem {
            panel_id: p1.id,
            guild_id: "g1".to_string(),
            role_id: "r-0".to_string(),
            label: "Role 0 Dup".to_string(),
            style: ButtonRoleStyle::Secondary,
        })
        .await;
    assert!(matches!(dup, Err(StoreError::Validation(_))));

    // Scoped lookup rejects wrong panel or wrong guild
    assert!(repo
        .get_item("g1", p2.id, first.id)
        .await
        .unwrap()
        .is_none());
    assert!(repo
        .get_item("g2", p1.id, first.id)
        .await
        .unwrap()
        .is_none());
    assert!(repo
        .get_item("g1", p1.id, first.id)
        .await
        .unwrap()
        .is_some());

    // Update item
    let updated = repo
        .update_item("g1", p1.id, first.id, "Updated 0", ButtonRoleStyle::Success)
        .await
        .unwrap();
    assert_eq!(updated.label, "Updated 0");
    assert_eq!(updated.style, ButtonRoleStyle::Success);

    // Fill up to MAX_BUTTONS_PER_PANEL
    for i in 1..MAX_BUTTONS_PER_PANEL {
        repo.add_item(NewButtonRoleItem {
            panel_id: p1.id,
            guild_id: "g1".to_string(),
            role_id: format!("r-{i}"),
            label: format!("Role {i}"),
            style: ButtonRoleStyle::Secondary,
        })
        .await
        .unwrap();
    }
    let overflow = repo
        .add_item(NewButtonRoleItem {
            panel_id: p1.id,
            guild_id: "g1".to_string(),
            role_id: "r-overflow".to_string(),
            label: "Overflow".to_string(),
            style: ButtonRoleStyle::Danger,
        })
        .await;
    assert!(matches!(overflow, Err(StoreError::Validation(_))));
    assert_eq!(
        repo.list_items("g1", p1.id).await.unwrap().len(),
        MAX_BUTTONS_PER_PANEL
    );

    // Delete item
    assert!(repo.delete_item("g1", p1.id, first.id).await.unwrap());
    assert!(!repo.delete_item("g1", p1.id, first.id).await.unwrap());
}

#[tokio::test]
async fn role_links_crud_cycle_detection_and_limit() {
    let repo = setup_repo();

    // Self-link rejected
    let self_err = repo.add_link("g1", "A", "A", true).await;
    assert!(matches!(self_err, Err(StoreError::Validation(_))));

    let ab = repo.add_link("g1", "A", "B", true).await.unwrap();
    let _bc = repo.add_link("g1", "B", "C", true).await.unwrap();

    // Direct duplicate rejected
    assert!(matches!(
        repo.add_link("g1", "A", "B", false).await,
        Err(StoreError::Validation(_))
    ));

    // Transitive cycle C -> A rejected
    let cycle_err = repo.add_link("g1", "C", "A", true).await;
    assert!(matches!(cycle_err, Err(StoreError::Validation(_))));

    // Reverse direct cycle B -> A rejected
    assert!(matches!(
        repo.add_link("g1", "B", "A", true).await,
        Err(StoreError::Validation(_))
    ));

    // Update sync_remove
    let toggled = repo.set_link_sync_remove("g1", ab.id, false).await.unwrap();
    assert!(!toggled.sync_remove);
    assert_eq!(
        repo.get_link("g1", ab.id)
            .await
            .unwrap()
            .unwrap()
            .sync_remove,
        false
    );
    assert_eq!(repo.list_links("g1").await.unwrap().len(), 2);

    assert!(repo.delete_link("g1", ab.id).await.unwrap());
    assert!(!repo.delete_link("g1", ab.id).await.unwrap());

    // Enforce MAX_ROLE_LINKS_PER_GUILD
    for i in 0..MAX_ROLE_LINKS_PER_GUILD {
        repo.add_link("g-max", &format!("s-{i}"), &format!("t-{i}"), true)
            .await
            .unwrap();
    }
    let overflow = repo.add_link("g-max", "s-over", "t-over", true).await;
    assert!(matches!(overflow, Err(StoreError::Validation(_))));
}

#[tokio::test]
async fn resolve_linked_roles_bfs_order_and_cap() {
    let repo = setup_repo();
    // Graph:
    // A -> B
    // A -> C
    // B -> D
    // C -> D (diamond, D should appear once)
    repo.add_link("g1", "A", "B", true).await.unwrap();
    repo.add_link("g1", "A", "C", true).await.unwrap();
    repo.add_link("g1", "B", "D", true).await.unwrap();
    repo.add_link("g1", "C", "D", true).await.unwrap();

    let resolved = repo.resolve_linked_roles("g1", "A").await.unwrap();
    let targets: Vec<&str> = resolved.iter().map(|l| l.target_role_id.as_str()).collect();
    assert_eq!(targets, vec!["B", "C", "D"]);

    // Verify MAX_RESOLVED_LINKED_ROLES cap
    for i in 0..(MAX_RESOLVED_LINKED_ROLES + 5) {
        repo.add_link("g-cap", "root", &format!("target-{i}"), true)
            .await
            .unwrap();
    }
    let capped = repo.resolve_linked_roles("g-cap", "root").await.unwrap();
    assert_eq!(capped.len(), MAX_RESOLVED_LINKED_ROLES);
}

#[tokio::test]
async fn linked_targets_for_removal_preserves_shared_and_non_sync_targets() {
    let repo = setup_repo();
    // A -> C (sync_remove = true)
    // B -> C (sync_remove = true)
    // A -> D (sync_remove = false)
    // A -> E (sync_remove = true)
    // E -> F (sync_remove = true)
    repo.add_link("g1", "A", "C", true).await.unwrap();
    repo.add_link("g1", "B", "C", true).await.unwrap();
    repo.add_link("g1", "A", "D", false).await.unwrap();
    repo.add_link("g1", "A", "E", true).await.unwrap();
    repo.add_link("g1", "E", "F", true).await.unwrap();

    // User holds A, B, C, D, E, F. Removes A.
    // Remaining held (besides A): B, C, D, E, F.
    // C is kept alive by B. D has sync_remove = false. E and F should be removed.
    let remaining = vec![
        "B".to_string(),
        "C".to_string(),
        "D".to_string(),
        "E".to_string(),
        "F".to_string(),
    ];
    let to_remove = repo
        .linked_targets_for_removal("g1", "A", &remaining)
        .await
        .unwrap();
    assert_eq!(to_remove, vec!["E".to_string(), "F".to_string()]);

    // When B is NOT held, C should also be removed.
    let remaining_no_b = vec![
        "C".to_string(),
        "D".to_string(),
        "E".to_string(),
        "F".to_string(),
    ];
    let to_remove_no_b = repo
        .linked_targets_for_removal("g1", "A", &remaining_no_b)
        .await
        .unwrap();
    assert_eq!(
        to_remove_no_b,
        vec!["C".to_string(), "E".to_string(), "F".to_string()]
    );
}

#[tokio::test]
async fn linked_targets_for_removal_protects_shared_target_beyond_cap() {
    let repo = setup_repo();

    // Remaining held role B links to 25 distinct targets (beyond MAX_RESOLVED_LINKED_ROLES = 20),
    // with shared target S added last so a capped BFS on B would miss S.
    for i in 0..(MAX_RESOLVED_LINKED_ROLES + 4) {
        repo.add_link("g-shared-cap", "B", &format!("T-{i}"), false)
            .await
            .unwrap();
    }
    repo.add_link("g-shared-cap", "B", "S", false)
        .await
        .unwrap();
    // Removed role A links to S with sync_remove = true.
    repo.add_link("g-shared-cap", "A", "S", true).await.unwrap();

    let remaining = vec!["B".to_string(), "S".to_string()];
    let to_remove = repo
        .linked_targets_for_removal("g-shared-cap", "A", &remaining)
        .await
        .unwrap();
    assert!(
        !to_remove.contains(&"S".to_string()),
        "shared target S beyond MAX_RESOLVED_LINKED_ROLES must stay protected by B, got: {to_remove:?}"
    );
}
