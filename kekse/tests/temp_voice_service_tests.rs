mod common;

use std::sync::Arc;
use std::time::Duration;

use kekse_bot::bot::types::{ChannelDeleteEvent, ChannelType, Permissions, VoiceStateUpdateEvent};
use kekse_bot::i18n::Locale;
use kekse_bot::store::{GuildRepo, TempVoiceChannel, TempVoiceRepo, TempVoiceSettings};
use kekse_bot::tempvoice::{
    render_channel_name, sanitize_channel_name, validate_bitrate_kbps, validate_user_limit,
    RoomError, TempVoiceService,
};

use common::{open_memory_db, FakeClient};

const GUILD_ID: &str = "100";
const CREATOR_ID: &str = "200";
const CATEGORY_ID: &str = "300";
const OWNER_ID: &str = "400";
const OTHER_ID: &str = "500";
const ADMIN_ID: &str = "600";

async fn setup_service() -> (Arc<TempVoiceService>, Arc<TempVoiceRepo>, Arc<FakeClient>) {
    let db = open_memory_db();
    let repo = Arc::new(TempVoiceRepo::new(db.clone()));
    let guilds = Arc::new(GuildRepo::new(db));
    let client = Arc::new(FakeClient::new("999"));

    let mut settings = TempVoiceSettings::default_for(GUILD_ID);
    settings.enabled = true;
    settings.creator_channel_id = CREATOR_ID.to_string();
    settings.category_id = CATEGORY_ID.to_string();
    settings.name_template = "{user}'s Lounge".to_string();
    settings.default_user_limit = 5;
    settings.default_bitrate_kbps = 72;
    repo.upsert_settings(&settings).await.unwrap();

    let svc = Arc::new(TempVoiceService::new(
        Arc::clone(&repo),
        guilds,
        None,
        0x5865F2,
    ));

    (svc, repo, client)
}

async fn create_temp_room(
    svc: &TempVoiceService,
    client: &Arc<FakeClient>,
    user_id: &str,
    username: &str,
    display_name: &str,
) -> String {
    let ev = VoiceStateUpdateEvent {
        guild_id: GUILD_ID.to_string(),
        user_id: user_id.to_string(),
        username: username.to_string(),
        display_name: display_name.to_string(),
        old_channel_id: None,
        new_channel_id: Some(CREATOR_ID.to_string()),
        is_bot: false,
    };
    svc.on_voice_state_update(Arc::clone(client) as _, ev).await;
    client
        .created_channels()
        .last()
        .expect("temp channel should have been created")
        .id
        .clone()
}

#[tokio::test]
async fn join_to_create_creates_channel_sets_owner_overwrite_moves_user_and_persists() {
    let (svc, repo, client) = setup_service().await;

    let ev = VoiceStateUpdateEvent {
        guild_id: GUILD_ID.to_string(),
        user_id: OWNER_ID.to_string(),
        username: "alice".to_string(),
        display_name: "Alice".to_string(),
        old_channel_id: None,
        new_channel_id: Some(CREATOR_ID.to_string()),
        is_bot: false,
    };
    svc.on_voice_state_update(Arc::clone(&client) as _, ev)
        .await;

    let created = client.created_channels();
    assert_eq!(created.len(), 1);
    let ch = &created[0];
    assert_eq!(ch.kind, ChannelType::GuildVoice);
    assert_eq!(ch.parent_id.as_deref(), Some(CATEGORY_ID));
    assert_eq!(ch.name, "Alice's Lounge");
    assert_eq!(ch.user_limit, 5);
    assert_eq!(ch.bitrate, 72_000);

    let owner_ow = ch
        .permission_overwrites
        .iter()
        .find(|ow| ow.id == OWNER_ID && ow.kind == 1)
        .expect("owner overwrite must be set");
    let expected_allow = Permissions::VIEW_CHANNEL
        | Permissions::CONNECT
        | Permissions::SPEAK
        | Permissions::MOVE_MEMBERS
        | Permissions::MANAGE_CHANNELS;
    assert_eq!(owner_ow.allow & expected_allow, expected_allow);

    let moves = client.member_moves();
    assert_eq!(moves.len(), 1);
    assert_eq!(moves[0].guild_id, GUILD_ID);
    assert_eq!(moves[0].user_id, OWNER_ID);
    assert_eq!(moves[0].channel_id.as_deref(), Some(ch.id.as_str()));

    let stored = repo
        .get_channel(GUILD_ID, &ch.id)
        .await
        .unwrap()
        .expect("persisted temp channel");
    assert_eq!(stored.owner_id, OWNER_ID);
    assert_eq!(stored.user_limit, 5);
    assert_eq!(stored.bitrate_kbps, 72);
    assert!(!stored.locked);
    assert!(!stored.hidden);
}

#[tokio::test]
async fn bot_joining_creator_channel_is_ignored() {
    let (svc, repo, client) = setup_service().await;

    let ev = VoiceStateUpdateEvent {
        guild_id: GUILD_ID.to_string(),
        user_id: "bot-1".to_string(),
        username: "musicbot".to_string(),
        display_name: "Music Bot".to_string(),
        old_channel_id: None,
        new_channel_id: Some(CREATOR_ID.to_string()),
        is_bot: true,
    };
    svc.on_voice_state_update(Arc::clone(&client) as _, ev)
        .await;

    assert!(client.created_channels().is_empty());
    assert!(repo.list_channels(GUILD_ID).await.unwrap().is_empty());
}

#[tokio::test]
async fn cooldown_blocks_rapid_duplicate_creation_by_same_user() {
    let (svc, repo, client) = setup_service().await;
    let svc = Arc::new(TempVoiceService::clone(&svc).with_create_cooldown(Duration::from_secs(30)));

    let ev = VoiceStateUpdateEvent {
        guild_id: GUILD_ID.to_string(),
        user_id: OWNER_ID.to_string(),
        username: "alice".to_string(),
        display_name: "Alice".to_string(),
        old_channel_id: None,
        new_channel_id: Some(CREATOR_ID.to_string()),
        is_bot: false,
    };
    svc.on_voice_state_update(Arc::clone(&client) as _, ev.clone())
        .await;
    svc.on_voice_state_update(Arc::clone(&client) as _, ev)
        .await;

    assert_eq!(client.created_channels().len(), 1);
    assert_eq!(repo.list_channels(GUILD_ID).await.unwrap().len(), 1);
}

#[tokio::test]
async fn leaving_empty_temp_channel_deletes_channel_and_db_record() {
    let (svc, repo, client) = setup_service().await;
    let ch_id = create_temp_room(&svc, &client, OWNER_ID, "alice", "Alice").await;

    // Simulate owner leaving (FakeClient voice_states updated)
    client
        .state
        .lock()
        .unwrap()
        .voice_states
        .remove(&(GUILD_ID.to_string(), OWNER_ID.to_string()));

    let leave_ev = VoiceStateUpdateEvent {
        guild_id: GUILD_ID.to_string(),
        user_id: OWNER_ID.to_string(),
        username: "alice".to_string(),
        display_name: "Alice".to_string(),
        old_channel_id: Some(ch_id.clone()),
        new_channel_id: None,
        is_bot: false,
    };
    svc.on_voice_state_update(Arc::clone(&client) as _, leave_ev)
        .await;

    assert!(client.deleted_channels().contains(&ch_id));
    assert!(repo.get_channel(GUILD_ID, &ch_id).await.unwrap().is_none());
}

#[tokio::test]
async fn leaving_non_empty_temp_channel_does_not_delete_it() {
    let (svc, repo, client) = setup_service().await;
    let ch_id = create_temp_room(&svc, &client, OWNER_ID, "alice", "Alice").await;

    // Another user is inside the room
    client
        .state
        .lock()
        .unwrap()
        .voice_states
        .insert((GUILD_ID.to_string(), OTHER_ID.to_string()), ch_id.clone());
    client
        .state
        .lock()
        .unwrap()
        .voice_states
        .remove(&(GUILD_ID.to_string(), OWNER_ID.to_string()));

    let leave_ev = VoiceStateUpdateEvent {
        guild_id: GUILD_ID.to_string(),
        user_id: OWNER_ID.to_string(),
        username: "alice".to_string(),
        display_name: "Alice".to_string(),
        old_channel_id: Some(ch_id.clone()),
        new_channel_id: None,
        is_bot: false,
    };
    svc.on_voice_state_update(Arc::clone(&client) as _, leave_ev)
        .await;

    assert!(client.deleted_channels().is_empty());
    assert!(repo.get_channel(GUILD_ID, &ch_id).await.unwrap().is_some());
}

#[tokio::test]
async fn external_channel_delete_cleans_up_db_record() {
    let (svc, repo, client) = setup_service().await;
    let ch_id = create_temp_room(&svc, &client, OWNER_ID, "alice", "Alice").await;

    let del_ev = ChannelDeleteEvent {
        guild_id: GUILD_ID.to_string(),
        channel_id: ch_id.clone(),
        kind: ChannelType::GuildVoice,
        name: "Alice's Lounge".to_string(),
    };
    svc.on_channel_delete(Arc::clone(&client) as _, del_ev)
        .await;

    assert!(repo.get_channel(GUILD_ID, &ch_id).await.unwrap().is_none());

    // Calling again for nonexistent channel must not panic
    let missing_ev = ChannelDeleteEvent {
        guild_id: GUILD_ID.to_string(),
        channel_id: "nonexistent".to_string(),
        kind: ChannelType::GuildVoice,
        name: "gone".to_string(),
    };
    svc.on_channel_delete(Arc::clone(&client) as _, missing_ev)
        .await;
}

#[test]
fn sanitization_rendering_and_bounds_validation() {
    assert_eq!(
        sanitize_channel_name("  Hello\n\r\tWorld\u{0007}!  "),
        Some("HelloWorld!".to_string())
    );
    assert_eq!(sanitize_channel_name("   \n\t  "), None);
    let long = "é".repeat(120);
    let sanitized = sanitize_channel_name(&long).unwrap();
    assert_eq!(sanitized.chars().count(), 100);

    assert_eq!(
        render_channel_name("{user}'s Room", "alice", "Alice"),
        "Alice's Room"
    );
    assert_eq!(
        render_channel_name("{username} / {display_name}", "alice", ""),
        "alice / alice"
    );
    assert_eq!(
        render_channel_name("{user}'s Room", "", ""),
        "Member's Room"
    );
    assert_eq!(render_channel_name("   \n  ", "", ""), "Room");

    assert_eq!(validate_user_limit(0), Ok(0));
    assert_eq!(validate_user_limit(99), Ok(99));
    assert!(validate_user_limit(-1).is_err());
    assert!(validate_user_limit(100).is_err());

    assert_eq!(validate_bitrate_kbps(8), Ok(8));
    assert_eq!(validate_bitrate_kbps(64), Ok(64));
    assert_eq!(validate_bitrate_kbps(96), Ok(96));
    assert!(validate_bitrate_kbps(7).is_err());
    assert!(validate_bitrate_kbps(97).is_err());
}

#[tokio::test]
async fn non_owner_denied_and_manage_channels_admin_allowed() {
    let (svc, _repo, client) = setup_service().await;
    let ch_id = create_temp_room(&svc, &client, OWNER_ID, "alice", "Alice").await;

    // Place OTHER_ID and ADMIN_ID in the same temp room
    {
        let mut st = client.state.lock().unwrap();
        st.voice_states
            .insert((GUILD_ID.to_string(), OTHER_ID.to_string()), ch_id.clone());
        st.voice_states
            .insert((GUILD_ID.to_string(), ADMIN_ID.to_string()), ch_id.clone());
    }

    assert_eq!(
        svc.rename_room(client.as_ref(), GUILD_ID, OTHER_ID, 0, "Hack")
            .await,
        Err(RoomError::NotOwner)
    );
    assert_eq!(
        svc.set_room_limit(client.as_ref(), GUILD_ID, OTHER_ID, 0, 10)
            .await,
        Err(RoomError::NotOwner)
    );
    assert_eq!(
        svc.set_room_bitrate(client.as_ref(), GUILD_ID, OTHER_ID, 0, 64)
            .await,
        Err(RoomError::NotOwner)
    );
    assert_eq!(
        svc.toggle_lock(client.as_ref(), GUILD_ID, OTHER_ID, 0)
            .await,
        Err(RoomError::NotOwner)
    );
    assert_eq!(
        svc.toggle_hide(client.as_ref(), GUILD_ID, OTHER_ID, 0)
            .await,
        Err(RoomError::NotOwner)
    );
    assert_eq!(
        svc.permit_user(client.as_ref(), GUILD_ID, OTHER_ID, 0, "777")
            .await,
        Err(RoomError::NotOwner)
    );
    assert_eq!(
        svc.reject_user(client.as_ref(), GUILD_ID, OTHER_ID, 0, "777")
            .await,
        Err(RoomError::NotOwner)
    );
    assert_eq!(
        svc.kick_user(client.as_ref(), GUILD_ID, OTHER_ID, 0, OWNER_ID)
            .await,
        Err(RoomError::NotOwner)
    );
    assert_eq!(
        svc.transfer_ownership(client.as_ref(), GUILD_ID, OTHER_ID, 0, OTHER_ID)
            .await,
        Err(RoomError::NotOwner)
    );
    assert_eq!(
        svc.delete_room(client.as_ref(), GUILD_ID, OTHER_ID, 0)
            .await,
        Err(RoomError::NotOwner)
    );

    // MANAGE_CHANNELS admin is allowed
    let updated = svc
        .rename_room(
            client.as_ref(),
            GUILD_ID,
            ADMIN_ID,
            Permissions::MANAGE_CHANNELS,
            "Admin Room",
        )
        .await
        .expect("admin with MANAGE_CHANNELS can rename");
    assert_eq!(updated.channel_id, ch_id);
    assert!(client
        .channel_edits()
        .iter()
        .any(|e| e.channel_id == ch_id && e.name.as_deref() == Some("Admin Room")));

    // ADMINISTRATOR is allowed
    let locked = svc
        .toggle_lock(
            client.as_ref(),
            GUILD_ID,
            ADMIN_ID,
            Permissions::ADMINISTRATOR,
        )
        .await
        .expect("admin with ADMINISTRATOR can lock");
    assert!(locked.locked);
}

#[tokio::test]
async fn claim_room_requires_owner_absence() {
    let (svc, repo, client) = setup_service().await;
    let ch_id = create_temp_room(&svc, &client, OWNER_ID, "alice", "Alice").await;

    // OTHER_ID joins too
    client
        .state
        .lock()
        .unwrap()
        .voice_states
        .insert((GUILD_ID.to_string(), OTHER_ID.to_string()), ch_id.clone());

    // Owner is still present -> denied
    assert_eq!(
        svc.claim_room(client.as_ref(), GUILD_ID, OTHER_ID, 0).await,
        Err(RoomError::OwnerStillPresent)
    );

    // Owner leaves -> claim succeeds
    client
        .state
        .lock()
        .unwrap()
        .voice_states
        .remove(&(GUILD_ID.to_string(), OWNER_ID.to_string()));

    let claimed = svc
        .claim_room(client.as_ref(), GUILD_ID, OTHER_ID, 0)
        .await
        .expect("claim succeeds when owner absent");
    assert_eq!(claimed.owner_id, OTHER_ID);
    assert_eq!(
        repo.get_channel(GUILD_ID, &ch_id)
            .await
            .unwrap()
            .unwrap()
            .owner_id,
        OTHER_ID
    );
    assert!(client.overwrite_sets().iter().any(|ow| {
        ow.channel_id == ch_id
            && ow.overwrite.id == OTHER_ID
            && ow.overwrite.kind == 1
            && (ow.overwrite.allow & Permissions::MANAGE_CHANNELS) != 0
    }));
}

#[tokio::test]
async fn reject_user_denies_perms_and_disconnects_and_rejects_self() {
    let (svc, _repo, client) = setup_service().await;
    let ch_id = create_temp_room(&svc, &client, OWNER_ID, "alice", "Alice").await;

    // Target is inside the room
    client
        .state
        .lock()
        .unwrap()
        .voice_states
        .insert((GUILD_ID.to_string(), OTHER_ID.to_string()), ch_id.clone());

    assert_eq!(
        svc.reject_user(client.as_ref(), GUILD_ID, OWNER_ID, 0, OWNER_ID)
            .await,
        Err(RoomError::SelfTarget)
    );

    svc.reject_user(client.as_ref(), GUILD_ID, OWNER_ID, 0, OTHER_ID)
        .await
        .expect("reject_user should succeed");

    let deny_ow = client
        .overwrite_sets()
        .into_iter()
        .find(|ow| ow.channel_id == ch_id && ow.overwrite.id == OTHER_ID)
        .expect("deny overwrite should be set");
    assert_eq!(deny_ow.overwrite.kind, 1);
    let expected_deny = Permissions::VIEW_CHANNEL | Permissions::CONNECT;
    assert_eq!(deny_ow.overwrite.deny & expected_deny, expected_deny);

    assert!(client
        .member_moves()
        .iter()
        .any(|m| { m.guild_id == GUILD_ID && m.user_id == OTHER_ID && m.channel_id.is_none() }));
}

#[tokio::test]
async fn kick_user_disconnects_target_and_validates_self_and_presence() {
    let (svc, _repo, client) = setup_service().await;
    let ch_id = create_temp_room(&svc, &client, OWNER_ID, "alice", "Alice").await;

    assert_eq!(
        svc.kick_user(client.as_ref(), GUILD_ID, OWNER_ID, 0, OWNER_ID)
            .await,
        Err(RoomError::SelfTarget)
    );
    assert_eq!(
        svc.kick_user(client.as_ref(), GUILD_ID, OWNER_ID, 0, OTHER_ID)
            .await,
        Err(RoomError::TargetNotInRoom)
    );

    client
        .state
        .lock()
        .unwrap()
        .voice_states
        .insert((GUILD_ID.to_string(), OTHER_ID.to_string()), ch_id);

    svc.kick_user(client.as_ref(), GUILD_ID, OWNER_ID, 0, OTHER_ID)
        .await
        .expect("kick_user should succeed");
    assert!(client
        .member_moves()
        .iter()
        .any(|m| { m.guild_id == GUILD_ID && m.user_id == OTHER_ID && m.channel_id.is_none() }));
}

#[tokio::test]
async fn transfer_ownership_updates_db_and_grants_overwrite_and_rejects_self() {
    let (svc, repo, client) = setup_service().await;
    let ch_id = create_temp_room(&svc, &client, OWNER_ID, "alice", "Alice").await;

    assert_eq!(
        svc.transfer_ownership(client.as_ref(), GUILD_ID, OWNER_ID, 0, OWNER_ID)
            .await,
        Err(RoomError::SelfTarget)
    );

    let updated: TempVoiceChannel = svc
        .transfer_ownership(client.as_ref(), GUILD_ID, OWNER_ID, 0, OTHER_ID)
        .await
        .expect("transfer succeeds");
    assert_eq!(updated.owner_id, OTHER_ID);
    assert_eq!(
        repo.get_channel(GUILD_ID, &ch_id)
            .await
            .unwrap()
            .unwrap()
            .owner_id,
        OTHER_ID
    );
    assert!(client.overwrite_sets().iter().any(|ow| {
        ow.channel_id == ch_id
            && ow.overwrite.id == OTHER_ID
            && ow.overwrite.kind == 1
            && (ow.overwrite.allow & Permissions::MANAGE_CHANNELS) != 0
    }));
    assert!(client
        .overwrite_deletes()
        .iter()
        .any(|ow| { ow.channel_id == ch_id && ow.target_id == OWNER_ID && ow.kind == 1 }));
}

#[tokio::test]
async fn claim_room_revokes_previous_owner_overwrite() {
    let (svc, _repo, client) = setup_service().await;
    let ch_id = create_temp_room(&svc, &client, OWNER_ID, "alice", "Alice").await;

    // Owner leaves, OTHER_ID is inside
    {
        let mut st = client.state.lock().unwrap();
        st.voice_states
            .remove(&(GUILD_ID.to_string(), OWNER_ID.to_string()));
        st.voice_states
            .insert((GUILD_ID.to_string(), OTHER_ID.to_string()), ch_id.clone());
    }

    svc.claim_room(client.as_ref(), GUILD_ID, OTHER_ID, 0)
        .await
        .expect("claim succeeds when owner absent");

    assert!(client
        .overwrite_deletes()
        .iter()
        .any(|ow| { ow.channel_id == ch_id && ow.target_id == OWNER_ID && ow.kind == 1 }));
}

#[tokio::test]
async fn combined_lock_and_hide_preserves_both_deny_bits_on_everyone() {
    let (svc, _repo, client) = setup_service().await;
    let ch_id = create_temp_room(&svc, &client, OWNER_ID, "alice", "Alice").await;

    let locked = svc
        .set_lock(client.as_ref(), GUILD_ID, OWNER_ID, 0, true)
        .await
        .expect("lock succeeds");
    assert!(locked.locked);
    assert!(!locked.hidden);

    let locked_and_hidden = svc
        .set_hide(client.as_ref(), GUILD_ID, OWNER_ID, 0, true)
        .await
        .expect("hide succeeds");
    assert!(locked_and_hidden.locked);
    assert!(locked_and_hidden.hidden);

    let last_ow = client
        .overwrite_sets()
        .into_iter()
        .rev()
        .find(|ow| ow.channel_id == ch_id && ow.overwrite.id == GUILD_ID && ow.overwrite.kind == 0)
        .expect("@everyone overwrite should exist");
    let expected = Permissions::CONNECT | Permissions::VIEW_CHANNEL;
    assert_eq!(last_ow.overwrite.deny & expected, expected);
}

#[tokio::test]
async fn voice_state_update_with_same_old_and_new_channel_is_noop() {
    let (svc, repo, client) = setup_service().await;
    let ch_id = create_temp_room(&svc, &client, OWNER_ID, "alice", "Alice").await;
    let initial_created = client.created_channels().len();
    let initial_deleted = client.deleted_channels().len();

    let ev = VoiceStateUpdateEvent {
        guild_id: GUILD_ID.to_string(),
        user_id: OWNER_ID.to_string(),
        username: "alice".to_string(),
        display_name: "Alice".to_string(),
        old_channel_id: Some(CREATOR_ID.to_string()),
        new_channel_id: Some(CREATOR_ID.to_string()),
        is_bot: false,
    };
    svc.on_voice_state_update(Arc::clone(&client) as _, ev)
        .await;

    // Also simulate self-mute/deafen inside existing temp room
    let ev_temp = VoiceStateUpdateEvent {
        guild_id: GUILD_ID.to_string(),
        user_id: OWNER_ID.to_string(),
        username: "alice".to_string(),
        display_name: "Alice".to_string(),
        old_channel_id: Some(ch_id.clone()),
        new_channel_id: Some(ch_id.clone()),
        is_bot: false,
    };
    svc.on_voice_state_update(Arc::clone(&client) as _, ev_temp)
        .await;

    assert_eq!(client.created_channels().len(), initial_created);
    assert_eq!(client.deleted_channels().len(), initial_deleted);
    assert!(repo.get_channel(GUILD_ID, &ch_id).await.unwrap().is_some());
}

#[test]
fn room_error_user_messages_are_localized_and_generic_for_internal_errors() {
    for locale in [Locale::En, Locale::Tr, Locale::De] {
        assert!(!RoomError::ApiError.user_message(locale).is_empty());
        assert!(!RoomError::DbError.user_message(locale).is_empty());
        assert!(!RoomError::NotOwner.user_message(locale).is_empty());
        assert!(!RoomError::OwnerStillPresent.user_message(locale).is_empty());
    }
    assert_eq!(
        RoomError::InvalidInput("custom".to_string()).user_message(Locale::En),
        "custom"
    );
}

#[test]
fn render_channel_name_does_not_expand_placeholders_in_display_name() {
    let out = kekse_bot::tempvoice::render_channel_name(
        "{display_name}'s room",
        "realuser",
        "{username}",
    );
    assert!(
        !out.contains("realuser"),
        "display_name containing placeholder must not expand username: {out}"
    );
}

#[tokio::test]
async fn cleanup_if_empty_keeps_db_record_on_transient_delete_error() {
    let (svc, repo, client) = setup_service().await;
    let ch_id = create_temp_room(&svc, &client, OWNER_ID, "alice", "Alice").await;
    client
        .state
        .lock()
        .unwrap()
        .voice_states
        .remove(&(GUILD_ID.to_string(), OWNER_ID.to_string()));
    client.state.lock().unwrap().channel_delete_error = Some(
        kekse_bot::bot::client::DiscordError::Api("500 internal server error".to_string()),
    );

    svc.on_voice_state_update(
        Arc::clone(&client) as _,
        VoiceStateUpdateEvent {
            guild_id: GUILD_ID.to_string(),
            user_id: OWNER_ID.to_string(),
            username: "alice".to_string(),
            display_name: "Alice".to_string(),
            old_channel_id: Some(ch_id.clone()),
            new_channel_id: None,
            is_bot: false,
        },
    )
    .await;

    assert!(
        repo.get_channel(GUILD_ID, &ch_id).await.unwrap().is_some(),
        "transient Discord delete error must NOT drop DB record"
    );
}
