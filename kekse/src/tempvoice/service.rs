use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use chrono::Utc;
use tracing::{error, warn};

use crate::bot::client::DiscordClient;
use crate::bot::queue::ActiveOperationGuard;
use crate::bot::types::{
    ChannelDeleteEvent, ChannelType, CreateChannelSpec, PermissionOverwriteData, Permissions,
    VoiceStateUpdateEvent,
};
use crate::i18n::{pick, Locale};
use crate::store::{GuildRepo, TempVoiceChannel, TempVoiceRepo};

pub const DEFAULT_CREATE_COOLDOWN: Duration = Duration::from_secs(10);
const MAX_CHANNEL_NAME_CHARS: usize = 100;
const COOLDOWN_MAP_PRUNE_THRESHOLD: usize = 1024;

const OWNER_OVERWRITE_ALLOW: u64 = Permissions::VIEW_CHANNEL
    | Permissions::CONNECT
    | Permissions::SPEAK
    | Permissions::MOVE_MEMBERS
    | Permissions::MANAGE_CHANNELS;

const PERMIT_OVERWRITE_ALLOW: u64 =
    Permissions::VIEW_CHANNEL | Permissions::CONNECT | Permissions::SPEAK;

const REJECT_OVERWRITE_DENY: u64 = Permissions::VIEW_CHANNEL | Permissions::CONNECT;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoomError {
    NotInTempChannel,
    NotOwner,
    OwnerStillPresent,
    InvalidInput(String),
    SelfTarget,
    TargetNotInRoom,
    ApiError,
    DbError,
}

impl RoomError {
    pub fn user_message(&self, locale: Locale) -> String {
        match self {
            Self::NotInTempChannel => pick(
                locale,
                "You must be inside a temporary voice channel.",
                "Gecici bir ses kanalinda olmalisin.",
                "Du musst dich in einem temporaeren Sprachkanal befinden.",
            )
            .to_string(),
            Self::NotOwner => pick(
                locale,
                "Only the room owner or a channel manager can do that.",
                "Bunu yalnizca oda sahibi veya kanal yoneticisi yapabilir.",
                "Nur der Raum-Besitzer oder ein Kanal-Manager kann das tun.",
            )
            .to_string(),
            Self::OwnerStillPresent => pick(
                locale,
                "You cannot claim this room while the owner is still inside.",
                "Oda sahibi hala icerideyken bu odayi devralamazsin.",
                "Du kannst diesen Raum nicht uebernehmen, solange der Besitzer noch drin ist.",
            )
            .to_string(),
            Self::InvalidInput(msg) => msg.clone(),
            Self::SelfTarget => pick(
                locale,
                "You cannot target yourself for this action.",
                "Bu islem icin kendini hedef alamazsin.",
                "Du kannst dich bei dieser Aktion nicht selbst auswaehlen.",
            )
            .to_string(),
            Self::TargetNotInRoom => pick(
                locale,
                "That user is not currently in this voice channel.",
                "Bu kullanici su anda bu ses kanalinda degil.",
                "Dieser Benutzer befindet sich derzeit nicht in diesem Sprachkanal.",
            )
            .to_string(),
            Self::ApiError => pick(
                locale,
                "A Discord API error occurred while updating the voice channel. Please try again.",
                "Ses kanali guncellenirken bir Discord API hatasi olustu. Lutfen tekrar dene.",
                "Beim Aktualisieren des Sprachkanals ist ein Discord-API-Fehler aufgetreten. Bitte versuche es erneut.",
            )
            .to_string(),
            Self::DbError => pick(
                locale,
                "A database error occurred. Please try again later.",
                "Bir veritabani hatasi olustu. Lutfen daha sonra tekrar dene.",
                "Es ist ein Datenbankfehler aufgetreten. Bitte versuche es spaeter erneut.",
            )
            .to_string(),
        }
    }
}

pub fn sanitize_channel_name(raw: &str) -> Option<String> {
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(MAX_CHANNEL_NAME_CHARS)
        .collect();
    let trimmed = cleaned.trim().to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

pub fn render_channel_name(template: &str, username: &str, display_name: &str) -> String {
    let clean_display = display_name.trim();
    let clean_user = username.trim();

    let effective_display = if !clean_display.is_empty() {
        clean_display
    } else if !clean_user.is_empty() {
        clean_user
    } else {
        "Member"
    };

    let effective_username = if !clean_user.is_empty() {
        clean_user
    } else if !clean_display.is_empty() {
        clean_display
    } else {
        "Member"
    };

    let rendered = {
        let mut out = String::with_capacity(template.len());
        let mut rest = template;
        while !rest.is_empty() {
            if let Some(after) = rest.strip_prefix("{display_name}") {
                out.push_str(effective_display);
                rest = after;
            } else if let Some(after) = rest.strip_prefix("{username}") {
                out.push_str(effective_username);
                rest = after;
            } else if let Some(after) = rest.strip_prefix("{user}") {
                out.push_str(effective_display);
                rest = after;
            } else if let Some(ch) = rest.chars().next() {
                out.push(ch);
                rest = &rest[ch.len_utf8()..];
            }
        }
        out
    };

    sanitize_channel_name(&rendered).unwrap_or_else(|| "Room".to_string())
}

pub fn validate_user_limit(raw: i64) -> Result<u16, String> {
    if (0..=99).contains(&raw) {
        Ok(raw as u16)
    } else {
        Err("User limit must be between 0 and 99.".to_string())
    }
}

pub fn validate_bitrate_kbps(raw: i64) -> Result<u16, String> {
    if (8..=96).contains(&raw) {
        Ok(raw as u16)
    } else {
        Err("Bitrate must be between 8 and 96 kbps.".to_string())
    }
}

#[derive(Clone)]
pub struct TempVoiceService {
    pub repo: Arc<TempVoiceRepo>,
    pub guilds: Arc<GuildRepo>,
    suppression: Option<Arc<ActiveOperationGuard>>,
    pub default_embed_color: u32,
    create_cooldown: Duration,
    cooldowns: Arc<StdMutex<HashMap<(String, String), Instant>>>,
}

impl TempVoiceService {
    pub fn new(
        repo: Arc<TempVoiceRepo>,
        guilds: Arc<GuildRepo>,
        suppression: Option<Arc<ActiveOperationGuard>>,
        default_embed_color: u32,
    ) -> Self {
        Self {
            repo,
            guilds,
            suppression,
            default_embed_color,
            create_cooldown: DEFAULT_CREATE_COOLDOWN,
            cooldowns: Arc::new(StdMutex::new(HashMap::new())),
        }
    }

    pub fn with_create_cooldown(mut self, cooldown: Duration) -> Self {
        self.create_cooldown = cooldown;
        self
    }

    fn check_and_record_cooldown(&self, guild_id: &str, user_id: &str) -> bool {
        if self.create_cooldown.is_zero() {
            return true;
        }
        let now = Instant::now();
        let mut map = self.cooldowns.lock().unwrap_or_else(|e| e.into_inner());
        if map.len() > COOLDOWN_MAP_PRUNE_THRESHOLD {
            let cooldown = self.create_cooldown;
            map.retain(|_, ts| now.saturating_duration_since(*ts) < cooldown);
        }
        let key = (guild_id.to_string(), user_id.to_string());
        if let Some(last) = map.get(&key) {
            if now.saturating_duration_since(*last) < self.create_cooldown {
                return false;
            }
        }
        map.insert(key, now);
        true
    }

    pub async fn on_voice_state_update(
        &self,
        client: Arc<dyn DiscordClient>,
        ev: VoiceStateUpdateEvent,
    ) {
        if ev.guild_id.is_empty() || ev.user_id.is_empty() {
            return;
        }

        // 1. Cleanup old temp channel if the user left it and it is now empty.
        if let Some(old_cid) = ev.old_channel_id.as_deref() {
            if ev.new_channel_id.as_deref() != Some(old_cid) {
                self.cleanup_if_empty(client.as_ref(), &ev.guild_id, old_cid)
                    .await;
            }
        }

        // 2. Join-to-Create when a non-bot user joins the configured creator channel.
        if ev.is_bot {
            return;
        }
        let Some(new_cid) = ev.new_channel_id.as_deref() else {
            return;
        };
        if ev.old_channel_id.as_deref() == Some(new_cid) {
            return;
        }

        let settings = match self.repo.get_settings(&ev.guild_id).await {
            Ok(s) => s,
            Err(err) => {
                warn!(guild_id = %ev.guild_id, error = %err, "tempvoice: failed to load settings");
                return;
            }
        };

        if !settings.enabled
            || settings.creator_channel_id.is_empty()
            || new_cid != settings.creator_channel_id
        {
            return;
        }

        if !self.check_and_record_cooldown(&ev.guild_id, &ev.user_id) {
            return;
        }

        // Prevent channel-limit DoS: if the user already owns an active temp room, move them back.
        if let Ok(Some(existing)) = self
            .repo
            .find_owner_channel(&ev.guild_id, &ev.user_id)
            .await
        {
            if existing.channel_id != settings.creator_channel_id {
                let _ = client
                    .guild_member_move_voice(&ev.guild_id, &ev.user_id, Some(&existing.channel_id))
                    .await;
                return;
            }
        }

        let name = render_channel_name(&settings.name_template, &ev.username, &ev.display_name);
        let spec = CreateChannelSpec {
            name,
            kind: ChannelType::GuildVoice,
            parent_id: if settings.category_id.is_empty() {
                None
            } else {
                Some(settings.category_id.clone())
            },
            user_limit: if settings.default_user_limit > 0 {
                Some(settings.default_user_limit)
            } else {
                None
            },
            bitrate: Some(u32::from(settings.default_bitrate_kbps) * 1000),
            permission_overwrites: vec![PermissionOverwriteData {
                id: ev.user_id.clone(),
                kind: 1,
                allow: OWNER_OVERWRITE_ALLOW,
                deny: 0,
            }],
            ..Default::default()
        };

        let created = match client.guild_channel_create(&ev.guild_id, spec).await {
            Ok(ch) => ch,
            Err(err) => {
                warn!(
                    guild_id = %ev.guild_id,
                    user_id = %ev.user_id,
                    error = %err,
                    "tempvoice: failed to create temporary voice channel"
                );
                return;
            }
        };

        let record = TempVoiceChannel {
            channel_id: created.id.clone(),
            guild_id: ev.guild_id.clone(),
            owner_id: ev.user_id.clone(),
            locked: false,
            hidden: false,
            user_limit: settings.default_user_limit,
            bitrate_kbps: settings.default_bitrate_kbps,
            created_at_ms: Utc::now().timestamp_millis(),
        };

        if let Err(err) = self.repo.create_channel(&record).await {
            error!(
                guild_id = %ev.guild_id,
                channel_id = %created.id,
                error = %err,
                "tempvoice: failed to persist created channel; cleaning up"
            );
            let _sup = self
                .suppression
                .as_ref()
                .and_then(|s| s.try_acquire_restore(&ev.guild_id));
            let _ = client.guild_channel_delete(&created.id).await;
            return;
        }

        if let Err(err) = client
            .guild_member_move_voice(&ev.guild_id, &ev.user_id, Some(&created.id))
            .await
        {
            warn!(
                guild_id = %ev.guild_id,
                user_id = %ev.user_id,
                channel_id = %created.id,
                error = %err,
                "tempvoice: failed to move user into created voice channel"
            );
        }
    }

    async fn cleanup_if_empty(&self, client: &dyn DiscordClient, guild_id: &str, channel_id: &str) {
        let tracked = match self.repo.get_channel(guild_id, channel_id).await {
            Ok(Some(ch)) => ch,
            Ok(None) => return,
            Err(err) => {
                warn!(guild_id, channel_id, error = %err, "tempvoice: failed to look up channel");
                return;
            }
        };

        let members = match client
            .voice_channel_members(guild_id, &tracked.channel_id)
            .await
        {
            Ok(m) => m,
            Err(err) => {
                warn!(
                    guild_id,
                    channel_id = %tracked.channel_id,
                    error = %err,
                    "tempvoice: failed to list voice channel members"
                );
                return;
            }
        };

        if !members.is_empty() {
            return;
        }

        let _sup = self
            .suppression
            .as_ref()
            .and_then(|s| s.try_acquire_restore(guild_id));

        if let Err(err) = client.guild_channel_delete(&tracked.channel_id).await {
            if !err.is_not_found() {
                warn!(
                    guild_id,
                    channel_id = %tracked.channel_id,
                    error = %err,
                    "tempvoice: failed to delete empty voice channel on Discord; keeping DB record"
                );
                return;
            }
            warn!(
                guild_id,
                channel_id = %tracked.channel_id,
                error = %err,
                "tempvoice: empty voice channel already gone on Discord; removing DB record"
            );
        }

        if let Err(err) = self
            .repo
            .delete_channel(guild_id, &tracked.channel_id)
            .await
        {
            warn!(
                guild_id,
                channel_id = %tracked.channel_id,
                error = %err,
                "tempvoice: failed to delete empty voice channel DB record"
            );
        }
    }

    pub async fn on_channel_delete(&self, _client: Arc<dyn DiscordClient>, ev: ChannelDeleteEvent) {
        if ev.channel_id.is_empty() {
            return;
        }
        let res = if !ev.guild_id.is_empty() {
            self.repo.delete_channel(&ev.guild_id, &ev.channel_id).await
        } else {
            self.repo.delete_channel_by_id(&ev.channel_id).await
        };
        if let Err(err) = res {
            warn!(
                guild_id = %ev.guild_id,
                channel_id = %ev.channel_id,
                error = %err,
                "tempvoice: failed to clean up DB record on channel_delete"
            );
        }
    }

    pub async fn resolve_controlled_channel(
        &self,
        client: &dyn DiscordClient,
        guild_id: &str,
        user_id: &str,
        member_perms: u64,
        allow_non_owner: bool,
    ) -> Result<(TempVoiceChannel, bool), RoomError> {
        let Some(channel_id) = client
            .member_voice_channel_id(guild_id, user_id)
            .await
            .map_err(|err| {
                warn!(guild_id, user_id, error = %err, "tempvoice: member_voice_channel_id failed");
                RoomError::ApiError
            })?
        else {
            return Err(RoomError::NotInTempChannel);
        };

        let ch = self
            .repo
            .get_channel(guild_id, &channel_id)
            .await
            .map_err(|err| {
                warn!(guild_id, channel_id, error = %err, "tempvoice: get_channel failed");
                RoomError::DbError
            })?
            .ok_or(RoomError::NotInTempChannel)?;

        let is_admin =
            (member_perms & (Permissions::MANAGE_CHANNELS | Permissions::ADMINISTRATOR)) != 0;
        let is_authorized = ch.owner_id == user_id || is_admin;

        if !allow_non_owner && !is_authorized {
            return Err(RoomError::NotOwner);
        }

        Ok((ch, is_authorized))
    }

    pub async fn rename_room(
        &self,
        client: &dyn DiscordClient,
        guild_id: &str,
        actor_id: &str,
        actor_perms: u64,
        new_name: &str,
    ) -> Result<TempVoiceChannel, RoomError> {
        let (ch, _) = self
            .resolve_controlled_channel(client, guild_id, actor_id, actor_perms, false)
            .await?;
        let clean = sanitize_channel_name(new_name)
            .ok_or_else(|| RoomError::InvalidInput("Channel name cannot be empty.".to_string()))?;

        client
            .guild_channel_edit_voice(&ch.channel_id, Some(&clean), None, None)
            .await
            .map_err(|err| {
                warn!(guild_id, channel_id = %ch.channel_id, error = %err, "tempvoice: rename failed");
                RoomError::ApiError
            })?;

        Ok(ch)
    }

    pub async fn set_room_limit(
        &self,
        client: &dyn DiscordClient,
        guild_id: &str,
        actor_id: &str,
        actor_perms: u64,
        raw_limit: i64,
    ) -> Result<TempVoiceChannel, RoomError> {
        let (mut ch, _) = self
            .resolve_controlled_channel(client, guild_id, actor_id, actor_perms, false)
            .await?;
        let limit = validate_user_limit(raw_limit).map_err(RoomError::InvalidInput)?;

        client
            .guild_channel_edit_voice(&ch.channel_id, None, Some(limit), None)
            .await
            .map_err(|err| {
                warn!(guild_id, channel_id = %ch.channel_id, error = %err, "tempvoice: set_limit failed");
                RoomError::ApiError
            })?;

        ch.user_limit = limit;
        self.persist_channel_state(&ch).await?;
        Ok(ch)
    }

    pub async fn set_room_bitrate(
        &self,
        client: &dyn DiscordClient,
        guild_id: &str,
        actor_id: &str,
        actor_perms: u64,
        raw_kbps: i64,
    ) -> Result<TempVoiceChannel, RoomError> {
        let (mut ch, _) = self
            .resolve_controlled_channel(client, guild_id, actor_id, actor_perms, false)
            .await?;
        let kbps = validate_bitrate_kbps(raw_kbps).map_err(RoomError::InvalidInput)?;

        client
            .guild_channel_edit_voice(&ch.channel_id, None, None, Some(u32::from(kbps) * 1000))
            .await
            .map_err(|err| {
                warn!(guild_id, channel_id = %ch.channel_id, error = %err, "tempvoice: set_bitrate failed");
                RoomError::ApiError
            })?;

        ch.bitrate_kbps = kbps;
        self.persist_channel_state(&ch).await?;
        Ok(ch)
    }

    pub async fn toggle_lock(
        &self,
        client: &dyn DiscordClient,
        guild_id: &str,
        actor_id: &str,
        actor_perms: u64,
    ) -> Result<TempVoiceChannel, RoomError> {
        let (ch, _) = self
            .resolve_controlled_channel(client, guild_id, actor_id, actor_perms, false)
            .await?;
        let (next_locked, hidden) = (!ch.locked, ch.hidden);
        self.apply_everyone_flags(client, guild_id, ch, next_locked, hidden)
            .await
    }

    pub async fn set_lock(
        &self,
        client: &dyn DiscordClient,
        guild_id: &str,
        actor_id: &str,
        actor_perms: u64,
        locked: bool,
    ) -> Result<TempVoiceChannel, RoomError> {
        let (ch, _) = self
            .resolve_controlled_channel(client, guild_id, actor_id, actor_perms, false)
            .await?;
        let hidden = ch.hidden;
        self.apply_everyone_flags(client, guild_id, ch, locked, hidden)
            .await
    }

    pub async fn toggle_hide(
        &self,
        client: &dyn DiscordClient,
        guild_id: &str,
        actor_id: &str,
        actor_perms: u64,
    ) -> Result<TempVoiceChannel, RoomError> {
        let (ch, _) = self
            .resolve_controlled_channel(client, guild_id, actor_id, actor_perms, false)
            .await?;
        let (locked, next_hidden) = (ch.locked, !ch.hidden);
        self.apply_everyone_flags(client, guild_id, ch, locked, next_hidden)
            .await
    }

    pub async fn set_hide(
        &self,
        client: &dyn DiscordClient,
        guild_id: &str,
        actor_id: &str,
        actor_perms: u64,
        hidden: bool,
    ) -> Result<TempVoiceChannel, RoomError> {
        let (ch, _) = self
            .resolve_controlled_channel(client, guild_id, actor_id, actor_perms, false)
            .await?;
        let locked = ch.locked;
        self.apply_everyone_flags(client, guild_id, ch, locked, hidden)
            .await
    }

    async fn apply_everyone_flags(
        &self,
        client: &dyn DiscordClient,
        guild_id: &str,
        mut ch: TempVoiceChannel,
        locked: bool,
        hidden: bool,
    ) -> Result<TempVoiceChannel, RoomError> {
        let mut deny = 0_u64;
        if locked {
            deny |= Permissions::CONNECT;
        }
        if hidden {
            deny |= Permissions::VIEW_CHANNEL;
        }
        let ow = PermissionOverwriteData {
            id: guild_id.to_string(),
            kind: 0,
            allow: 0,
            deny,
        };
        client
            .channel_permission_overwrite_set(&ch.channel_id, ow)
            .await
            .map_err(|err| {
                warn!(guild_id, channel_id = %ch.channel_id, error = %err, "tempvoice: update @everyone overwrite failed");
                RoomError::ApiError
            })?;

        ch.locked = locked;
        ch.hidden = hidden;
        self.persist_channel_state(&ch).await?;
        Ok(ch)
    }

    pub async fn permit_user(
        &self,
        client: &dyn DiscordClient,
        guild_id: &str,
        actor_id: &str,
        actor_perms: u64,
        target_id: &str,
    ) -> Result<TempVoiceChannel, RoomError> {
        let (ch, _) = self
            .resolve_controlled_channel(client, guild_id, actor_id, actor_perms, false)
            .await?;
        if target_id == actor_id {
            return Err(RoomError::SelfTarget);
        }

        let ow = PermissionOverwriteData {
            id: target_id.to_string(),
            kind: 1,
            allow: PERMIT_OVERWRITE_ALLOW,
            deny: 0,
        };
        client
            .channel_permission_overwrite_set(&ch.channel_id, ow)
            .await
            .map_err(|err| {
                warn!(guild_id, channel_id = %ch.channel_id, target_id, error = %err, "tempvoice: permit_user failed");
                RoomError::ApiError
            })?;

        Ok(ch)
    }

    pub async fn reject_user(
        &self,
        client: &dyn DiscordClient,
        guild_id: &str,
        actor_id: &str,
        actor_perms: u64,
        target_id: &str,
    ) -> Result<TempVoiceChannel, RoomError> {
        let (ch, _) = self
            .resolve_controlled_channel(client, guild_id, actor_id, actor_perms, false)
            .await?;
        if target_id == actor_id
            || (!client.bot_user_id().is_empty() && target_id == client.bot_user_id())
        {
            return Err(RoomError::SelfTarget);
        }

        let ow = PermissionOverwriteData {
            id: target_id.to_string(),
            kind: 1,
            allow: 0,
            deny: REJECT_OVERWRITE_DENY,
        };
        client
            .channel_permission_overwrite_set(&ch.channel_id, ow)
            .await
            .map_err(|err| {
                warn!(guild_id, channel_id = %ch.channel_id, target_id, error = %err, "tempvoice: reject_user overwrite failed");
                RoomError::ApiError
            })?;

        if let Ok(Some(target_cid)) = client.member_voice_channel_id(guild_id, target_id).await {
            if target_cid == ch.channel_id {
                if let Err(err) = client
                    .guild_member_move_voice(guild_id, target_id, None)
                    .await
                {
                    warn!(guild_id, channel_id = %ch.channel_id, target_id, error = %err, "tempvoice: reject_user disconnect failed");
                }
            }
        }

        Ok(ch)
    }

    pub async fn kick_user(
        &self,
        client: &dyn DiscordClient,
        guild_id: &str,
        actor_id: &str,
        actor_perms: u64,
        target_id: &str,
    ) -> Result<(), RoomError> {
        let (ch, _) = self
            .resolve_controlled_channel(client, guild_id, actor_id, actor_perms, false)
            .await?;
        if target_id == actor_id
            || (!client.bot_user_id().is_empty() && target_id == client.bot_user_id())
        {
            return Err(RoomError::SelfTarget);
        }

        let target_cid = client
            .member_voice_channel_id(guild_id, target_id)
            .await
            .map_err(|err| {
                warn!(guild_id, target_id, error = %err, "tempvoice: kick_user lookup failed");
                RoomError::ApiError
            })?;
        if target_cid.as_deref() != Some(ch.channel_id.as_str()) {
            return Err(RoomError::TargetNotInRoom);
        }

        client
            .guild_member_move_voice(guild_id, target_id, None)
            .await
            .map_err(|err| {
                warn!(guild_id, channel_id = %ch.channel_id, target_id, error = %err, "tempvoice: kick_user disconnect failed");
                RoomError::ApiError
            })?;

        Ok(())
    }

    pub async fn transfer_ownership(
        &self,
        client: &dyn DiscordClient,
        guild_id: &str,
        actor_id: &str,
        actor_perms: u64,
        target_id: &str,
    ) -> Result<TempVoiceChannel, RoomError> {
        let (mut ch, _) = self
            .resolve_controlled_channel(client, guild_id, actor_id, actor_perms, false)
            .await?;
        if target_id == actor_id
            || (!client.bot_user_id().is_empty() && target_id == client.bot_user_id())
        {
            return Err(RoomError::SelfTarget);
        }
        if !crate::bot::permissions::is_valid_snowflake(target_id) {
            return Err(RoomError::InvalidInput(
                "Target user ID is invalid.".to_string(),
            ));
        }

        let ow = PermissionOverwriteData {
            id: target_id.to_string(),
            kind: 1,
            allow: OWNER_OVERWRITE_ALLOW,
            deny: 0,
        };
        client
            .channel_permission_overwrite_set(&ch.channel_id, ow)
            .await
            .map_err(|err| {
                warn!(guild_id, channel_id = %ch.channel_id, target_id, error = %err, "tempvoice: transfer overwrite failed");
                RoomError::ApiError
            })?;

        let prev_owner_id = ch.owner_id.clone();
        ch.owner_id = target_id.to_string();
        self.persist_channel_state(&ch).await?;
        if prev_owner_id != target_id {
            if let Err(err) = client
                .channel_permission_overwrite_delete(&ch.channel_id, &prev_owner_id, 1)
                .await
            {
                warn!(
                    guild_id,
                    channel_id = %ch.channel_id,
                    prev_owner_id = %prev_owner_id,
                    error = %err,
                    "tempvoice: failed to revoke previous owner overwrite after transfer"
                );
            }
        }
        Ok(ch)
    }

    pub async fn claim_room(
        &self,
        client: &dyn DiscordClient,
        guild_id: &str,
        actor_id: &str,
        actor_perms: u64,
    ) -> Result<TempVoiceChannel, RoomError> {
        let (mut ch, _) = self
            .resolve_controlled_channel(client, guild_id, actor_id, actor_perms, true)
            .await?;
        if ch.owner_id == actor_id {
            return Ok(ch);
        }

        let members = client
            .voice_channel_members(guild_id, &ch.channel_id)
            .await
            .map_err(|err| {
                warn!(guild_id, channel_id = %ch.channel_id, error = %err, "tempvoice: claim_room member check failed");
                RoomError::ApiError
            })?;
        if members.iter().any(|m| m == &ch.owner_id) {
            return Err(RoomError::OwnerStillPresent);
        }

        let ow = PermissionOverwriteData {
            id: actor_id.to_string(),
            kind: 1,
            allow: OWNER_OVERWRITE_ALLOW,
            deny: 0,
        };
        client
            .channel_permission_overwrite_set(&ch.channel_id, ow)
            .await
            .map_err(|err| {
                warn!(guild_id, channel_id = %ch.channel_id, actor_id, error = %err, "tempvoice: claim_room overwrite failed");
                RoomError::ApiError
            })?;

        let prev_owner_id = ch.owner_id.clone();
        ch.owner_id = actor_id.to_string();
        self.persist_channel_state(&ch).await?;
        if prev_owner_id != actor_id {
            if let Err(err) = client
                .channel_permission_overwrite_delete(&ch.channel_id, &prev_owner_id, 1)
                .await
            {
                warn!(
                    guild_id,
                    channel_id = %ch.channel_id,
                    prev_owner_id = %prev_owner_id,
                    error = %err,
                    "tempvoice: failed to revoke previous owner overwrite after claim"
                );
            }
        }
        Ok(ch)
    }

    pub async fn delete_room(
        &self,
        client: &dyn DiscordClient,
        guild_id: &str,
        actor_id: &str,
        actor_perms: u64,
    ) -> Result<(), RoomError> {
        let (ch, _) = self
            .resolve_controlled_channel(client, guild_id, actor_id, actor_perms, false)
            .await?;

        let _sup = self
            .suppression
            .as_ref()
            .and_then(|s| s.try_acquire_restore(guild_id));

        if let Err(err) = client.guild_channel_delete(&ch.channel_id).await {
            if err.is_not_found() {
                warn!(guild_id, channel_id = %ch.channel_id, "tempvoice: channel already missing on Discord; removing DB record");
            } else {
                warn!(guild_id, channel_id = %ch.channel_id, error = %err, "tempvoice: delete_room failed");
                return Err(RoomError::ApiError);
            }
        }

        self.repo
            .delete_channel(guild_id, &ch.channel_id)
            .await
            .map_err(|err| {
                warn!(guild_id, channel_id = %ch.channel_id, error = %err, "tempvoice: delete_room DB cleanup failed");
                RoomError::DbError
            })?;

        Ok(())
    }

    async fn persist_channel_state(&self, ch: &TempVoiceChannel) -> Result<(), RoomError> {
        self.repo
            .update_channel_state(
                &ch.guild_id,
                &ch.channel_id,
                &ch.owner_id,
                ch.locked,
                ch.hidden,
                ch.user_limit,
                ch.bitrate_kbps,
            )
            .await
            .map_err(|err| {
                warn!(
                    guild_id = %ch.guild_id,
                    channel_id = %ch.channel_id,
                    error = %err,
                    "tempvoice: update_channel_state failed"
                );
                RoomError::DbError
            })?;
        Ok(())
    }
}
