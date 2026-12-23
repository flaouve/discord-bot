use kekse_bot::store::{
    ConfessionRecord, ConfessionSettings, FamilyInfo, FunRepo, GameOutcome, GameStats,
    MarriageProposal, MarriageRecord, RouletteUpdate, SqliteDb, StoreError, UserInteractionSummary,
};

fn setup_test_db() -> SqliteDb {
    let db = SqliteDb::open(":memory:").expect("open :memory:");
    db.migrate().expect("migrate");
    db
}

#[tokio::test]
async fn migrate_creates_fun_tables_and_is_idempotent() {
    let db = setup_test_db();
    db.migrate().expect("second migrate");

    let expected_tables = [
        "interaction_counters",
        "marriages",
        "marriage_proposals",
        "adoptions",
        "confession_settings",
        "confessions",
        "fun_game_stats",
    ];

    for table in expected_tables {
        let name = table.to_string();
        let exists: i64 = db
            .call(move |conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = ?1",
                    [name],
                    |row| row.get(0),
                )
                .map_err(StoreError::from)
            })
            .await
            .expect("query table");
        assert_eq!(exists, 1, "expected table {table} to exist");
    }

    let expected_indexes = [
        "idx_interaction_counters_actor",
        "idx_interaction_counters_target",
        "idx_marriages_user_a",
        "idx_marriages_user_b",
        "idx_adoptions_child",
        "idx_confessions_guild_number",
    ];

    for index in expected_indexes {
        let name = index.to_string();
        let exists: i64 = db
            .call(move |conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = ?1",
                    [name],
                    |row| row.get(0),
                )
                .map_err(StoreError::from)
            })
            .await
            .expect("query index");
        assert_eq!(exists, 1, "expected index {index} to exist");
    }
}

#[tokio::test]
async fn interactions_increment_and_summarize_with_top_partner_excluding_self() {
    let db = setup_test_db();
    let repo = FunRepo::new(db);

    assert_eq!(
        repo.increment_interaction("u1", "u2", "hug").await.unwrap(),
        1
    );
    assert_eq!(
        repo.increment_interaction("u1", "u2", "HUG").await.unwrap(),
        2
    );
    assert_eq!(
        repo.increment_interaction("u1", "u3", "pat").await.unwrap(),
        1
    );
    assert_eq!(
        repo.increment_interaction("u2", "u1", "boop")
            .await
            .unwrap(),
        1
    );
    assert_eq!(
        repo.increment_interaction("u3", "u1", "hug").await.unwrap(),
        1
    );
    assert_eq!(
        repo.increment_interaction("u3", "u1", "hug").await.unwrap(),
        2
    );
    assert_eq!(
        repo.increment_interaction("u3", "u1", "hug").await.unwrap(),
        3
    );
    // Huge self-interaction count must NOT win top_partner.
    for _ in 0..10 {
        repo.increment_interaction("u1", "u1", "pat").await.unwrap();
    }

    let summary: UserInteractionSummary = repo.get_user_interaction_summary("u1").await.unwrap();
    assert_eq!(summary.total_given, 13);
    assert_eq!(summary.total_received, 14);
    assert_eq!(
        summary.given_by_action,
        vec![("pat".to_string(), 11), ("hug".to_string(), 2)]
    );
    assert_eq!(
        summary.received_by_action,
        vec![
            ("pat".to_string(), 10),
            ("hug".to_string(), 3),
            ("boop".to_string(), 1),
        ]
    );
    assert_eq!(summary.favorite_action, Some(("pat".to_string(), 11)));
    // u1 <-> u3 combined: 1 given + 3 received = 4; u1 <-> u2 combined: 2 given + 1 received = 3
    assert_eq!(summary.top_partner, Some(("u3".to_string(), 4)));

    // Empty user summary
    let empty = repo.get_user_interaction_summary("nobody").await.unwrap();
    assert_eq!(empty.total_given, 0);
    assert_eq!(empty.total_received, 0);
    assert!(empty.given_by_action.is_empty());
    assert!(empty.received_by_action.is_empty());
    assert_eq!(empty.favorite_action, None);
    assert_eq!(empty.top_partner, None);

    // Validation rejects empty arguments
    assert!(matches!(
        repo.increment_interaction(" ", "u2", "hug").await,
        Err(StoreError::Validation(_))
    ));
    assert!(matches!(
        repo.increment_interaction("u1", "", "hug").await,
        Err(StoreError::Validation(_))
    ));
    assert!(matches!(
        repo.increment_interaction("u1", "u2", "  ").await,
        Err(StoreError::Validation(_))
    ));
}

#[tokio::test]
async fn marriage_proposal_accept_decline_and_divorce_lifecycle() {
    let db = setup_test_db();
    let repo = FunRepo::new(db);

    // Reject self or empty proposal
    assert!(matches!(
        repo.create_proposal("u1", "u1", "Ring").await,
        Err(StoreError::Validation(_))
    ));
    assert!(matches!(
        repo.create_proposal("", "u2", "Ring").await,
        Err(StoreError::Validation(_))
    ));

    // Default ring when empty
    let p1: MarriageProposal = repo
        .create_proposal("u_zoe", "u_amy", "  ")
        .await
        .expect("create proposal");
    assert_eq!(p1.status, "pending");
    assert_eq!(p1.ring, "Gold Ring");
    assert_eq!(p1.proposer_id, "u_zoe");
    assert_eq!(p1.target_id, "u_amy");
    assert!(p1.created_at_ms > 0);

    assert_eq!(repo.get_proposal(p1.id).await.unwrap(), Some(p1.clone()));
    assert_eq!(repo.get_proposal(99999).await.unwrap(), None);

    // Wrong acceptor cannot accept
    assert!(matches!(
        repo.accept_proposal(p1.id, "u_zoe").await,
        Err(StoreError::Validation(_))
    ));
    assert!(matches!(
        repo.accept_proposal(p1.id, "u_stranger").await,
        Err(StoreError::Validation(_))
    ));

    // Accept creates sorted marriage pair (u_amy, u_zoe)
    let marriage: MarriageRecord = repo
        .accept_proposal(p1.id, "u_amy")
        .await
        .expect("accept proposal");
    assert_eq!(marriage.user_a, "u_amy");
    assert_eq!(marriage.user_b, "u_zoe");
    assert_eq!(marriage.ring, "Gold Ring");
    assert_eq!(marriage.partner_of("u_amy"), "u_zoe");
    assert_eq!(marriage.partner_of("u_zoe"), "u_amy");

    let accepted = repo.get_proposal(p1.id).await.unwrap().unwrap();
    assert_eq!(accepted.status, "accepted");

    // Re-accept or decline accepted proposal fails
    assert!(matches!(
        repo.accept_proposal(p1.id, "u_amy").await,
        Err(StoreError::Validation(_))
    ));
    assert!(matches!(
        repo.decline_proposal(p1.id, "u_amy").await,
        Err(StoreError::Validation(_))
    ));

    // Lookup works for both spouses
    assert_eq!(
        repo.get_marriage("u_amy").await.unwrap(),
        Some(marriage.clone())
    );
    assert_eq!(
        repo.get_marriage("u_zoe").await.unwrap(),
        Some(marriage.clone())
    );
    assert_eq!(repo.get_marriage("u_other").await.unwrap(), None);

    // Cannot create proposal when either party is already married
    assert!(matches!(
        repo.create_proposal("u_amy", "u_bob", "Silver Ring").await,
        Err(StoreError::Validation(_))
    ));
    assert!(matches!(
        repo.create_proposal("u_bob", "u_zoe", "Silver Ring").await,
        Err(StoreError::Validation(_))
    ));

    // Pending proposal invalidated if someone marries before acceptance
    let p_race = repo
        .create_proposal("u_bob", "u_carol", "Diamond Ring")
        .await
        .unwrap();
    let p_other = repo
        .create_proposal("u_dave", "u_carol", "Ruby Ring")
        .await
        .unwrap();
    repo.accept_proposal(p_race.id, "u_carol").await.unwrap();
    assert!(matches!(
        repo.accept_proposal(p_other.id, "u_carol").await,
        Err(StoreError::Validation(_))
    ));

    // Decline works for target or proposer, rejects unrelated user
    let p_dec1 = repo
        .create_proposal("u_eve", "u_frank", "Emerald Ring")
        .await
        .unwrap();
    assert!(matches!(
        repo.decline_proposal(p_dec1.id, "u_stranger").await,
        Err(StoreError::Validation(_))
    ));
    let dec1 = repo.decline_proposal(p_dec1.id, "u_frank").await.unwrap();
    assert_eq!(dec1.status, "declined");

    let p_dec2 = repo
        .create_proposal("u_eve", "u_frank", "Emerald Ring")
        .await
        .unwrap();
    let dec2 = repo.decline_proposal(p_dec2.id, "u_eve").await.unwrap();
    assert_eq!(dec2.status, "declined");

    // Divorce removes record and returns it; second divorce returns None
    let divorced = repo.divorce("u_zoe").await.unwrap();
    assert_eq!(divorced, Some(marriage));
    assert_eq!(repo.get_marriage("u_amy").await.unwrap(), None);
    assert_eq!(repo.divorce("u_amy").await.unwrap(), None);
}

#[tokio::test]
async fn adoption_validates_and_returns_family() {
    let db = setup_test_db();
    let repo = FunRepo::new(db);

    assert!(matches!(
        repo.adopt("u1", "u1").await,
        Err(StoreError::Validation(_))
    ));
    assert!(matches!(
        repo.adopt("", "u2").await,
        Err(StoreError::Validation(_))
    ));
    assert!(matches!(
        repo.adopt("u1", "  ").await,
        Err(StoreError::Validation(_))
    ));

    repo.adopt("parent_1", "child_1").await.expect("adopt 1");
    repo.adopt("parent_2", "child_1").await.expect("adopt 2");
    repo.adopt("parent_1", "child_2").await.expect("adopt 3");

    // Duplicate rejected
    assert!(matches!(
        repo.adopt("parent_1", "child_1").await,
        Err(StoreError::Validation(_))
    ));
    // Direct reverse cycle rejected
    assert!(matches!(
        repo.adopt("child_1", "parent_1").await,
        Err(StoreError::Validation(_))
    ));

    let child_family: FamilyInfo = repo.get_family("child_1").await.unwrap();
    assert!(child_family.children.is_empty());
    let parent_ids: Vec<&str> = child_family
        .parents
        .iter()
        .map(|(id, _)| id.as_str())
        .collect();
    assert_eq!(parent_ids, vec!["parent_1", "parent_2"]);

    let parent_family: FamilyInfo = repo.get_family("parent_1").await.unwrap();
    assert!(parent_family.parents.is_empty());
    let child_ids: Vec<&str> = parent_family
        .children
        .iter()
        .map(|(id, _)| id.as_str())
        .collect();
    assert_eq!(child_ids, vec!["child_1", "child_2"]);
}

#[tokio::test]
async fn confessions_settings_numbering_status_and_thread() {
    let db = setup_test_db();
    let repo = FunRepo::new(db);

    // Defaults for unconfigured guild
    let defaults: ConfessionSettings = repo.get_confession_settings("g1").await.unwrap();
    assert_eq!(defaults.guild_id, "g1");
    assert_eq!(defaults.channel_id, "");
    assert_eq!(defaults.approval_channel_id, "");
    assert!(!defaults.require_approval);
    assert!(defaults.allow_replies);
    assert_eq!(defaults.next_number, 1);

    // Upsert settings with next_number = 0 clamps to 1
    repo.upsert_confession_settings(ConfessionSettings {
        guild_id: "g1".to_string(),
        channel_id: "ch-confess".to_string(),
        approval_channel_id: "ch-mod".to_string(),
        require_approval: true,
        allow_replies: false,
        next_number: 0,
    })
    .await
    .unwrap();

    let saved = repo.get_confession_settings("g1").await.unwrap();
    assert_eq!(saved.channel_id, "ch-confess");
    assert_eq!(saved.approval_channel_id, "ch-mod");
    assert!(saved.require_approval);
    assert!(!saved.allow_replies);
    assert_eq!(saved.next_number, 1);

    // Create confessions atomically increments per guild
    let c1: ConfessionRecord = repo
        .create_confession("g1", "u1", "First secret", "pending")
        .await
        .unwrap();
    let c2: ConfessionRecord = repo
        .create_confession("g1", "u2", "Second secret", "pending")
        .await
        .unwrap();
    let c_other: ConfessionRecord = repo
        .create_confession("g2", "u3", "Other guild secret", "approved")
        .await
        .unwrap();

    assert_eq!(c1.confession_number, 1);
    assert_eq!(c2.confession_number, 2);
    assert_eq!(c_other.confession_number, 1);
    assert_eq!(
        repo.get_confession_settings("g1")
            .await
            .unwrap()
            .next_number,
        3
    );
    assert_eq!(
        repo.get_confession_settings("g2")
            .await
            .unwrap()
            .next_number,
        2
    );

    // Upserting settings preserves existing next_number
    repo.upsert_confession_settings(ConfessionSettings {
        guild_id: "g1".to_string(),
        channel_id: "ch-new".to_string(),
        approval_channel_id: "ch-mod-2".to_string(),
        require_approval: false,
        allow_replies: true,
        next_number: 1,
    })
    .await
    .unwrap();
    let after_upsert = repo.get_confession_settings("g1").await.unwrap();
    assert_eq!(after_upsert.channel_id, "ch-new");
    assert_eq!(after_upsert.next_number, 3);

    // Update status, message, reviewer and thread
    assert_eq!(
        repo.update_confession_status_and_message(99999, "approved", "m1", "mod1")
            .await
            .unwrap(),
        None
    );
    let updated = repo
        .update_confession_status_and_message(c1.id, "approved", "msg-101", "mod-9")
        .await
        .unwrap()
        .expect("confession updated");
    assert_eq!(updated.status, "approved");
    assert_eq!(updated.message_id, "msg-101");
    assert_eq!(updated.reviewer_id, "mod-9");

    repo.set_confession_thread(c1.id, "thread-202")
        .await
        .unwrap();
    let fetched = repo.get_confession(c1.id).await.unwrap().unwrap();
    assert_eq!(fetched.thread_id, "thread-202");
}

#[tokio::test]
async fn game_stats_outcomes_and_roulette_stimulus() {
    let db = setup_test_db();
    let repo = FunRepo::new(db);

    // Default stats: roulette starts at 100 pts, others at 0
    let default_ttt: GameStats = repo.get_game_stats("u1", "tictactoe").await.unwrap();
    assert_eq!(default_ttt.points, 0);
    assert_eq!(default_ttt.wins, 0);
    let default_roulette = repo.get_game_stats("u1", "roulette").await.unwrap();
    assert_eq!(default_roulette.points, 100);

    // Record outcomes: Win (+10), Win (+10, streak 2), Draw (+3, streak 0), Loss (+0, streak 0)
    let s1 = repo
        .record_game_outcome("u1", "Trivia", GameOutcome::Win)
        .await
        .unwrap();
    assert_eq!(s1.game, "trivia");
    assert_eq!(
        (
            s1.wins,
            s1.losses,
            s1.draws,
            s1.points,
            s1.streak,
            s1.best_streak
        ),
        (1, 0, 0, 10, 1, 1)
    );

    let s2 = repo
        .record_game_outcome("u1", "trivia", GameOutcome::Win)
        .await
        .unwrap();
    assert_eq!(
        (
            s2.wins,
            s2.losses,
            s2.draws,
            s2.points,
            s2.streak,
            s2.best_streak
        ),
        (2, 0, 0, 20, 2, 2)
    );

    let s3 = repo
        .record_game_outcome("u1", "trivia", GameOutcome::Draw)
        .await
        .unwrap();
    assert_eq!(
        (
            s3.wins,
            s3.losses,
            s3.draws,
            s3.points,
            s3.streak,
            s3.best_streak
        ),
        (2, 0, 1, 23, 0, 2)
    );

    let s4 = repo
        .record_game_outcome("u1", "trivia", GameOutcome::Loss)
        .await
        .unwrap();
    assert_eq!(
        (
            s4.wins,
            s4.losses,
            s4.draws,
            s4.points,
            s4.streak,
            s4.best_streak
        ),
        (2, 1, 1, 23, 0, 2)
    );

    // Roulette: starts at 100
    let r1: RouletteUpdate = repo.update_roulette_result("u1", 40, true).await.unwrap();
    assert!(!r1.stimulus_granted);
    assert_eq!(
        (
            r1.stats.points,
            r1.stats.wins,
            r1.stats.losses,
            r1.stats.streak,
            r1.stats.best_streak
        ),
        (140, 1, 0, 1, 1)
    );

    // Lose more than balance -> clamped to 0 -> +50 stimulus granted
    let r2 = repo
        .update_roulette_result("u1", -200, false)
        .await
        .unwrap();
    assert!(r2.stimulus_granted);
    assert_eq!(
        (
            r2.stats.points,
            r2.stats.wins,
            r2.stats.losses,
            r2.stats.streak,
            r2.stats.best_streak
        ),
        (50, 1, 1, 0, 1)
    );

    // Normal loss leaving positive balance -> no stimulus
    let r3 = repo.update_roulette_result("u1", -10, false).await.unwrap();
    assert!(!r3.stimulus_granted);
    assert_eq!(r3.stats.points, 40);

    // get_all_game_stats returns both games sorted by game name
    let all = repo.get_all_game_stats("u1").await.unwrap();
    let games: Vec<&str> = all.iter().map(|g| g.game.as_str()).collect();
    assert_eq!(games, vec!["roulette", "trivia"]);
}
