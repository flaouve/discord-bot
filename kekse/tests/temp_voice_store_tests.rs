use kekse_bot::store::{
    SqliteDb, TempVoiceChannel, TempVoiceRepo, TempVoiceSettings, DEFAULT_BITRATE_KBPS,
    DEFAULT_NAME_TEMPLATE, DEFAULT_USER_LIMIT,
};

fn setup_test_db() -> SqliteDb {
    let db = SqliteDb::open(":memory:").expect("open :memory:");
    db.migrate().expect("migrate");
    db
}

fn sample_channel(guild_id: &str, channel_id: &str, owner_id: &str) -> TempVoiceChannel {
    TempVoiceChannel {
        channel_id: channel_id.to_string(),
        guild_id: guild_id.to_string(),
        owner_id: owner_id.to_string(),
        locked: false,
        hidden: false,
        user_limit: 0,
        bitrate_kbps: DEFAULT_BITRATE_KBPS,
        created_at_ms: 1_700_000_000_000,
    }
}

#[tokio::test]
async fn get_settings_returns_defaults_when_missing() {
    let db = setup_test_db();
    let repo = TempVoiceRepo::new(db);

    let cfg = repo
        .get_settings("guild-missing")
        .await
        .expect("get_settings");
    assert_eq!(cfg.guild_id, "guild-missing");
    assert!(!cfg.enabled);
    assert!(cfg.creator_channel_id.is_empty());
    assert!(cfg.category_id.is_empty());
    assert!(cfg.interface_channel_id.is_empty());
    assert!(cfg.interface_message_id.is_empty());
    assert_eq!(cfg.name_template, DEFAULT_NAME_TEMPLATE);
    assert_eq!(cfg.name_template, "{user}'s Room");
    assert_eq!(cfg.default_user_limit, DEFAULT_USER_LIMIT);
    assert_eq!(cfg.default_user_limit, 0);
    assert_eq!(cfg.default_bitrate_kbps, DEFAULT_BITRATE_KBPS);
    assert_eq!(cfg.default_bitrate_kbps, 64);
}

#[tokio::test]
async fn upsert_get_and_delete_settings_roundtrip() {
    let db = setup_test_db();
    let repo = TempVoiceRepo::new(db);

    let initial = TempVoiceSettings {
        guild_id: "g1".to_string(),
        enabled: true,
        creator_channel_id: "vc-creator-1".to_string(),
        category_id: "cat-1".to_string(),
        interface_channel_id: "ch-panel-1".to_string(),
        interface_message_id: "msg-panel-1".to_string(),
        name_template: "Room of {display}".to_string(),
        default_user_limit: 5,
        default_bitrate_kbps: 96,
    };
    repo.upsert_settings(&initial)
        .await
        .expect("upsert initial");

    let fetched = repo.get_settings("g1").await.expect("get initial");
    assert_eq!(fetched, initial);

    let other_guild = repo.get_settings("g2").await.expect("get g2 default");
    assert!(!other_guild.enabled);
    assert_eq!(other_guild.name_template, DEFAULT_NAME_TEMPLATE);

    let updated = TempVoiceSettings {
        enabled: false,
        creator_channel_id: "vc-creator-2".to_string(),
        name_template: "{user}'s Lounge".to_string(),
        default_user_limit: 12,
        default_bitrate_kbps: 48,
        ..initial.clone()
    };
    repo.upsert_settings(&updated)
        .await
        .expect("upsert updated");

    let fetched_updated = repo.get_settings("g1").await.expect("get updated");
    assert_eq!(fetched_updated, updated);

    repo.delete_settings("g1").await.expect("delete settings");
    let after_delete = repo.get_settings("g1").await.expect("get after delete");
    assert!(!after_delete.enabled);
    assert!(after_delete.creator_channel_id.is_empty());
    assert_eq!(after_delete.name_template, DEFAULT_NAME_TEMPLATE);
    assert_eq!(after_delete.default_user_limit, DEFAULT_USER_LIMIT);
    assert_eq!(after_delete.default_bitrate_kbps, DEFAULT_BITRATE_KBPS);
}

#[tokio::test]
async fn channel_crud_and_owner_lookup() {
    let db = setup_test_db();
    let repo = TempVoiceRepo::new(db);

    let mut ch1 = sample_channel("g1", "ch-1", "u1");
    ch1.created_at_ms = 100;
    let mut ch2 = sample_channel("g1", "ch-2", "u2");
    ch2.locked = true;
    ch2.hidden = true;
    ch2.user_limit = 8;
    ch2.bitrate_kbps = 96;
    ch2.created_at_ms = 200;

    repo.create_channel(&ch1).await.expect("create ch1");
    repo.create_channel(&ch2).await.expect("create ch2");

    assert_eq!(
        repo.get_channel("g1", "ch-1").await.unwrap(),
        Some(ch1.clone())
    );
    assert_eq!(
        repo.get_channel_by_id("ch-2").await.unwrap(),
        Some(ch2.clone())
    );
    assert_eq!(repo.get_channel_by_id("ch-missing").await.unwrap(), None);

    let listed = repo.list_channels("g1").await.expect("list channels");
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].channel_id, "ch-1");
    assert_eq!(listed[1].channel_id, "ch-2");

    assert_eq!(
        repo.find_owner_channel("g1", "u1").await.unwrap(),
        Some(ch1.clone())
    );
    assert_eq!(
        repo.find_owner_channel("g1", "u-missing").await.unwrap(),
        None
    );
}

#[tokio::test]
async fn guild_isolation_is_strictly_enforced() {
    let db = setup_test_db();
    let repo = TempVoiceRepo::new(db);

    let g1_ch = sample_channel("g1", "ch-g1", "u1");
    let g2_ch = sample_channel("g2", "ch-g2", "u1");
    repo.create_channel(&g1_ch).await.expect("create g1_ch");
    repo.create_channel(&g2_ch).await.expect("create g2_ch");

    assert_eq!(repo.get_channel("g2", "ch-g1").await.unwrap(), None);
    assert_eq!(repo.get_channel("g1", "ch-g2").await.unwrap(), None);

    let g1_list = repo.list_channels("g1").await.unwrap();
    assert_eq!(g1_list, vec![g1_ch.clone()]);

    let g2_list = repo.list_channels("g2").await.unwrap();
    assert_eq!(g2_list, vec![g2_ch.clone()]);

    assert_eq!(
        repo.find_owner_channel("g1", "u1").await.unwrap(),
        Some(g1_ch.clone())
    );
    assert_eq!(
        repo.find_owner_channel("g2", "u1").await.unwrap(),
        Some(g2_ch.clone())
    );

    // Cross-guild update must return false and leave g1 untouched.
    assert!(!repo
        .update_channel_state("g2", "ch-g1", "u-evil", true, true, 1, 8)
        .await
        .unwrap());
    assert_eq!(
        repo.get_channel("g1", "ch-g1").await.unwrap(),
        Some(g1_ch.clone())
    );

    // Cross-guild delete must return false and leave g1 untouched.
    assert!(!repo.delete_channel("g2", "ch-g1").await.unwrap());
    assert_eq!(repo.get_channel("g1", "ch-g1").await.unwrap(), Some(g1_ch));
}

#[tokio::test]
async fn update_channel_state_and_delete_return_booleans() {
    let db = setup_test_db();
    let repo = TempVoiceRepo::new(db);

    let ch = sample_channel("g1", "ch-1", "u1");
    repo.create_channel(&ch).await.expect("create ch");

    let updated = repo
        .update_channel_state("g1", "ch-1", "u2", true, true, 10, 80)
        .await
        .expect("update state");
    assert!(updated);

    let fetched = repo
        .get_channel("g1", "ch-1")
        .await
        .expect("get after update")
        .expect("row exists");
    assert_eq!(fetched.owner_id, "u2");
    assert!(fetched.locked);
    assert!(fetched.hidden);
    assert_eq!(fetched.user_limit, 10);
    assert_eq!(fetched.bitrate_kbps, 80);
    assert_eq!(fetched.created_at_ms, ch.created_at_ms);

    let updated_missing = repo
        .update_channel_state("g1", "ch-missing", "u2", false, false, 0, 64)
        .await
        .expect("update missing");
    assert!(!updated_missing);

    assert!(repo
        .delete_channel("g1", "ch-1")
        .await
        .expect("delete ch-1"));
    assert!(!repo
        .delete_channel("g1", "ch-1")
        .await
        .expect("delete ch-1 again"));
    assert_eq!(repo.get_channel_by_id("ch-1").await.unwrap(), None);

    let ch2 = sample_channel("g1", "ch-2", "u3");
    repo.create_channel(&ch2).await.expect("create ch2");
    assert!(repo
        .delete_channel_by_id("ch-2")
        .await
        .expect("delete by id"));
    assert!(!repo
        .delete_channel_by_id("ch-2")
        .await
        .expect("delete by id again"));
    assert_eq!(repo.get_channel_by_id("ch-2").await.unwrap(), None);
}
