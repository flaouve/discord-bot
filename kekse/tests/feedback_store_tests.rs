use kekse_bot::config::{Config, FeedbackConfig};
use kekse_bot::store::{
    FeedbackRecord, FeedbackRepo, FeedbackTarget, GuildRepo, GuildSettings, NewFeedback, SqliteDb,
    StoreError,
};

fn setup_test_db() -> SqliteDb {
    let db = SqliteDb::open(":memory:").expect("open :memory:");
    db.migrate().expect("migrate");
    db
}

#[test]
fn config_default_includes_empty_feedback_config() {
    let cfg = Config::default();
    assert_eq!(cfg.feedback, FeedbackConfig::default());
    assert!(cfg.feedback.bot_feedback_channel_id.is_empty());
}

#[test]
fn feedback_target_round_trip() {
    assert_eq!(FeedbackTarget::Server.as_str(), "server");
    assert_eq!(FeedbackTarget::Bot.as_str(), "bot");
    assert_eq!(
        FeedbackTarget::parse("server"),
        Some(FeedbackTarget::Server)
    );
    assert_eq!(FeedbackTarget::parse("bot"), Some(FeedbackTarget::Bot));
    assert_eq!(FeedbackTarget::parse("unknown"), None);
}

#[tokio::test]
async fn create_persists_trimmed_server_and_bot_feedback() {
    let db = setup_test_db();
    let repo = FeedbackRepo::new(db);

    let server_rec: FeedbackRecord = repo
        .create(NewFeedback {
            target: FeedbackTarget::Server,
            guild_id: "  guild-1  ".to_string(),
            user_id: "  user-1  ".to_string(),
            username: "  alice  ".to_string(),
            subject: "  Events  ".to_string(),
            content: "  More game nights please  ".to_string(),
        })
        .await
        .expect("create server feedback");

    assert!(server_rec.id > 0);
    assert_eq!(server_rec.target, FeedbackTarget::Server);
    assert_eq!(server_rec.guild_id, "guild-1");
    assert_eq!(server_rec.user_id, "user-1");
    assert_eq!(server_rec.username, "alice");
    assert_eq!(server_rec.subject, "Events");
    assert_eq!(server_rec.content, "More game nights please");

    let bot_rec = repo
        .create(NewFeedback {
            target: FeedbackTarget::Bot,
            guild_id: "   ".to_string(),
            user_id: "  user-2  ".to_string(),
            username: "  bob  ".to_string(),
            subject: "  Idea  ".to_string(),
            content: "  Add dark mode  ".to_string(),
        })
        .await
        .expect("create bot feedback from DM");

    assert!(bot_rec.id > server_rec.id);
    assert_eq!(bot_rec.target, FeedbackTarget::Bot);
    assert_eq!(bot_rec.guild_id, "");
    assert_eq!(bot_rec.user_id, "user-2");
    assert_eq!(bot_rec.username, "bob");
    assert_eq!(bot_rec.subject, "Idea");
    assert_eq!(bot_rec.content, "Add dark mode");
}

#[tokio::test]
async fn create_rejects_empty_content_and_server_without_guild_id() {
    let db = setup_test_db();
    let repo = FeedbackRepo::new(db);

    let err_empty = repo
        .create(NewFeedback {
            target: FeedbackTarget::Bot,
            guild_id: String::new(),
            user_id: "u1".to_string(),
            username: "alice".to_string(),
            subject: "subj".to_string(),
            content: "   \n\t  ".to_string(),
        })
        .await
        .expect_err("empty content should fail");
    assert!(matches!(err_empty, StoreError::Validation(_)));

    let err_no_guild = repo
        .create(NewFeedback {
            target: FeedbackTarget::Server,
            guild_id: "   ".to_string(),
            user_id: "u1".to_string(),
            username: "alice".to_string(),
            subject: "subj".to_string(),
            content: "Great server".to_string(),
        })
        .await
        .expect_err("server feedback without guild_id should fail");
    assert!(matches!(err_no_guild, StoreError::Validation(_)));
}

#[tokio::test]
async fn list_by_guild_is_newest_first_limited_and_isolated() {
    let db = setup_test_db();
    let repo = FeedbackRepo::new(db);

    let g1_a = repo
        .create(NewFeedback {
            target: FeedbackTarget::Server,
            guild_id: "g1".to_string(),
            user_id: "u1".to_string(),
            username: "a".to_string(),
            subject: "s1".to_string(),
            content: "first".to_string(),
        })
        .await
        .unwrap();
    let _g2 = repo
        .create(NewFeedback {
            target: FeedbackTarget::Server,
            guild_id: "g2".to_string(),
            user_id: "u2".to_string(),
            username: "b".to_string(),
            subject: "s2".to_string(),
            content: "other guild".to_string(),
        })
        .await
        .unwrap();
    let _bot = repo
        .create(NewFeedback {
            target: FeedbackTarget::Bot,
            guild_id: "g1".to_string(),
            user_id: "u1".to_string(),
            username: "a".to_string(),
            subject: "bot".to_string(),
            content: "bot msg".to_string(),
        })
        .await
        .unwrap();
    let g1_b = repo
        .create(NewFeedback {
            target: FeedbackTarget::Server,
            guild_id: "g1".to_string(),
            user_id: "u3".to_string(),
            username: "c".to_string(),
            subject: "s3".to_string(),
            content: "second".to_string(),
        })
        .await
        .unwrap();
    let g1_c = repo
        .create(NewFeedback {
            target: FeedbackTarget::Server,
            guild_id: "g1".to_string(),
            user_id: "u4".to_string(),
            username: "d".to_string(),
            subject: "s4".to_string(),
            content: "third".to_string(),
        })
        .await
        .unwrap();

    let all = repo.list_by_guild("g1", 10).await.unwrap();
    let ids: Vec<i64> = all.iter().map(|r| r.id).collect();
    assert_eq!(ids, vec![g1_c.id, g1_b.id, g1_a.id]);

    let limited = repo.list_by_guild("g1", 2).await.unwrap();
    let limited_ids: Vec<i64> = limited.iter().map(|r| r.id).collect();
    assert_eq!(limited_ids, vec![g1_c.id, g1_b.id]);

    assert_eq!(repo.count_by_guild("g1").await.unwrap(), 3);
    assert_eq!(repo.count_by_guild("g2").await.unwrap(), 1);
    assert_eq!(repo.count_by_guild("g-none").await.unwrap(), 0);
}

#[tokio::test]
async fn list_bot_returns_only_bot_feedback_newest_first_with_limit() {
    let db = setup_test_db();
    let repo = FeedbackRepo::new(db);

    let b1 = repo
        .create(NewFeedback {
            target: FeedbackTarget::Bot,
            guild_id: "g1".to_string(),
            user_id: "u1".to_string(),
            username: "alice".to_string(),
            subject: "s1".to_string(),
            content: "bot 1".to_string(),
        })
        .await
        .unwrap();
    let _s1 = repo
        .create(NewFeedback {
            target: FeedbackTarget::Server,
            guild_id: "g1".to_string(),
            user_id: "u1".to_string(),
            username: "alice".to_string(),
            subject: "srv".to_string(),
            content: "server 1".to_string(),
        })
        .await
        .unwrap();
    let b2 = repo
        .create(NewFeedback {
            target: FeedbackTarget::Bot,
            guild_id: String::new(),
            user_id: "u2".to_string(),
            username: "bob".to_string(),
            subject: "s2".to_string(),
            content: "bot 2".to_string(),
        })
        .await
        .unwrap();
    let b3 = repo
        .create(NewFeedback {
            target: FeedbackTarget::Bot,
            guild_id: "g2".to_string(),
            user_id: "u3".to_string(),
            username: "carol".to_string(),
            subject: "s3".to_string(),
            content: "bot 3".to_string(),
        })
        .await
        .unwrap();

    let all = repo.list_bot(10).await.unwrap();
    let ids: Vec<i64> = all.iter().map(|r| r.id).collect();
    assert_eq!(ids, vec![b3.id, b2.id, b1.id]);
    assert!(all.iter().all(|r| r.target == FeedbackTarget::Bot));

    let limited = repo.list_bot(2).await.unwrap();
    let limited_ids: Vec<i64> = limited.iter().map(|r| r.id).collect();
    assert_eq!(limited_ids, vec![b3.id, b2.id]);

    assert_eq!(repo.count_bot().await.unwrap(), 3);
}

#[tokio::test]
async fn guild_repo_round_trips_feedback_channel_id_and_migrate_is_idempotent() {
    let db = SqliteDb::open(":memory:").expect("open :memory:");
    // Simulate a legacy guild_settings table without feedback_channel_id.
    db.with_conn_mut(|conn| {
        conn.execute_batch(
            r#"CREATE TABLE guild_settings (
                guild_id TEXT PRIMARY KEY,
                modlog_channel_id TEXT NOT NULL DEFAULT '',
                welcome_channel_id TEXT NOT NULL DEFAULT '',
                welcome_message TEXT NOT NULL DEFAULT '',
                autorole_id TEXT NOT NULL DEFAULT ''
            );"#,
        )?;
        Ok(())
    })
    .expect("create legacy table");

    db.migrate().expect("first migrate");
    db.migrate().expect("second migrate");

    let repo = GuildRepo::new(db);
    let initial = repo.get("g-feedback").await.expect("get default");
    assert_eq!(initial.feedback_channel_id, "");

    let updated = GuildSettings {
        guild_id: "g-feedback".to_string(),
        feedback_channel_id: "ch-fb-123".to_string(),
        ..Default::default()
    };
    repo.upsert(updated.clone()).await.expect("upsert");

    let fetched = repo.get("g-feedback").await.expect("get after upsert");
    assert_eq!(fetched.feedback_channel_id, "ch-fb-123");
}
