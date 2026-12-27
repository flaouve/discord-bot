mod common;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use common::FakeClient;
use kekse_bot::bot::client::DiscordClient;
use kekse_bot::bot::router::Router;
use kekse_bot::bot::types::{Permissions, VoiceStateUpdateEvent};

#[test]
fn voice_permission_bits_match_discord_spec() {
    assert_eq!(Permissions::CONNECT, 1 << 20);
    assert_eq!(Permissions::SPEAK, 1 << 21);
    assert_eq!(Permissions::MOVE_MEMBERS, 1 << 24);
}

#[tokio::test]
async fn router_dispatches_voice_state_update_to_multiple_handlers() {
    let router = Router::new();
    let seen_a = Arc::new(Mutex::new(Vec::new()));
    let seen_b = Arc::new(Mutex::new(Vec::new()));

    let sa = seen_a.clone();
    router.register_voice_state_update(move |_client, ev| {
        let sa = sa.clone();
        Box::pin(async move {
            sa.lock().unwrap().push(ev);
        })
    });

    let sb = seen_b.clone();
    router.register_voice_state_update(move |_client, ev| {
        let sb = sb.clone();
        Box::pin(async move {
            sb.lock().unwrap().push(ev);
        })
    });

    let client: Arc<dyn DiscordClient> = Arc::new(FakeClient::new("bot-1"));
    let ev = VoiceStateUpdateEvent {
        guild_id: "g-1".to_string(),
        user_id: "u-1".to_string(),
        username: "alice".to_string(),
        display_name: "Alice".to_string(),
        old_channel_id: Some("vc-old".to_string()),
        new_channel_id: Some("vc-new".to_string()),
        is_bot: false,
    };

    router.handle_voice_state_update(client, ev.clone()).await;

    assert_eq!(seen_a.lock().unwrap().as_slice(), &[ev.clone()]);
    assert_eq!(seen_b.lock().unwrap().as_slice(), &[ev]);
}

#[tokio::test]
async fn router_isolates_panic_in_voice_state_handler() {
    let router = Router::new();
    let second_ran = Arc::new(AtomicBool::new(false));

    router.register_voice_state_update(|_client, _ev| {
        Box::pin(async move {
            panic!("boom in voice handler");
        })
    });

    let s2 = second_ran.clone();
    router.register_voice_state_update(move |_client, _ev| {
        let s2 = s2.clone();
        Box::pin(async move {
            s2.store(true, Ordering::SeqCst);
        })
    });

    let client: Arc<dyn DiscordClient> = Arc::new(FakeClient::new("bot-1"));
    let ev = VoiceStateUpdateEvent {
        guild_id: "g-1".to_string(),
        user_id: "u-2".to_string(),
        username: "bob".to_string(),
        display_name: "Bob".to_string(),
        old_channel_id: None,
        new_channel_id: Some("vc-1".to_string()),
        is_bot: false,
    };

    router.handle_voice_state_update(client, ev).await;

    assert!(second_ran.load(Ordering::SeqCst));
}

#[tokio::test]
async fn fake_client_tracks_voice_edits_moves_and_membership() {
    let client = FakeClient::new("bot-1");

    // Edit voice channel attributes
    client
        .guild_channel_edit_voice("vc-1", Some("My Room"), Some(5), Some(64_000))
        .await
        .expect("guild_channel_edit_voice should succeed");

    let edits = client.channel_edits();
    assert_eq!(edits.len(), 1);
    assert_eq!(edits[0].channel_id, "vc-1");
    assert_eq!(edits[0].name.as_deref(), Some("My Room"));
    assert_eq!(edits[0].user_limit, Some(5));
    assert_eq!(edits[0].bitrate, Some(64_000));

    // Initially no members in voice
    assert_eq!(
        client
            .member_voice_channel_id("g-1", "u-1")
            .await
            .unwrap(),
        None
    );
    assert!(client
        .voice_channel_members("g-1", "vc-1")
        .await
        .unwrap()
        .is_empty());

    // Move two users into vc-1
    client
        .guild_member_move_voice("g-1", "u-2", Some("vc-1"))
        .await
        .unwrap();
    client
        .guild_member_move_voice("g-1", "u-1", Some("vc-1"))
        .await
        .unwrap();

    assert_eq!(
        client
            .member_voice_channel_id("g-1", "u-1")
            .await
            .unwrap()
            .as_deref(),
        Some("vc-1")
    );
    assert_eq!(
        client.voice_channel_members("g-1", "vc-1").await.unwrap(),
        vec!["u-1".to_string(), "u-2".to_string()]
    );

    // Move u-1 to vc-2
    client
        .guild_member_move_voice("g-1", "u-1", Some("vc-2"))
        .await
        .unwrap();

    assert_eq!(
        client
            .member_voice_channel_id("g-1", "u-1")
            .await
            .unwrap()
            .as_deref(),
        Some("vc-2")
    );
    assert_eq!(
        client.voice_channel_members("g-1", "vc-1").await.unwrap(),
        vec!["u-2".to_string()]
    );
    assert_eq!(
        client.voice_channel_members("g-1", "vc-2").await.unwrap(),
        vec!["u-1".to_string()]
    );

    // Disconnect u-1
    client
        .guild_member_move_voice("g-1", "u-1", None)
        .await
        .unwrap();

    assert_eq!(
        client
            .member_voice_channel_id("g-1", "u-1")
            .await
            .unwrap(),
        None
    );
    assert!(client
        .voice_channel_members("g-1", "vc-2")
        .await
        .unwrap()
        .is_empty());

    let moves = client.member_moves();
    assert_eq!(moves.len(), 4);
    assert_eq!(moves[0].guild_id, "g-1");
    assert_eq!(moves[0].user_id, "u-2");
    assert_eq!(moves[0].channel_id.as_deref(), Some("vc-1"));
    assert_eq!(moves[3].user_id, "u-1");
    assert_eq!(moves[3].channel_id, None);
}
