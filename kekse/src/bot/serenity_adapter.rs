use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use serenity::all::{
    audit_log::Action as SAuditAction, ActionExecution, ActionRowComponent, ActivityData,
    AuditLogEntry, ButtonKind, ButtonStyle as SButtonStyle, ChannelId,
    ChannelPinsUpdateEvent as SChannelPinsUpdateEvent, ChannelType as SChannelType, Command,
    CommandDataOption, CommandDataOptionValue, CommandOptionType as SOptionType,
    CommandPermissions, CommandType as SCommandType, ComponentInteractionDataKind, Context,
    CreateActionRow, CreateAllowedMentions, CreateAttachment, CreateButton, CreateChannel,
    CreateCommand, CreateCommandOption, CreateEmbed, CreateEmbedAuthor, CreateEmbedFooter,
    CreateInputText, CreateInteractionResponse, CreateInteractionResponseFollowup,
    CreateInteractionResponseMessage, CreateMessage, CreateModal, CreateSelectMenu,
    CreateSelectMenuKind, CreateSelectMenuOption, CreateThread, CurrentUser,
    EditChannel, EditGuild, EditInteractionResponse, EditMember, EditMessage, EditRole, Emoji,
    EmojiId,
    EventHandler,
    GetMessages, Guild, GuildChannel, GuildId, GuildMemberUpdateEvent as SGuildMemberUpdateEvent,
    GuildMembersChunkEvent as SGuildMembersChunkEvent, GuildScheduledEventUserAddEvent,
    GuildScheduledEventUserRemoveEvent, InputTextStyle as SInputTextStyle, InstallationContext,
    Integration, IntegrationId, Interaction as SInteraction, InteractionContext, InteractionId,
    InviteCreateEvent as SInviteCreateEvent, InviteDeleteEvent as SInviteDeleteEvent,
    Member as SMember, Message as SMessage, MessageId,
    MessagePollVoteAddEvent as SMessagePollVoteAddEvent,
    MessagePollVoteRemoveEvent as SMessagePollVoteRemoveEvent,
    MessageUpdateEvent as SMessageUpdateEvent, PartialGuild, PartialGuildChannel,
    PermissionOverwrite, PermissionOverwriteType, Permissions as SPermissions, Presence, Reaction,
    Ready, ResumedEvent, Role, RoleId, Rule as SAutoModRule, ScheduledEvent, StageInstance,
    Sticker, StickerId, ThreadListSyncEvent as SThreadListSyncEvent, ThreadMember,
    ThreadMembersUpdateEvent as SThreadMembersUpdateEvent, Timestamp,
    TypingStartEvent as STypingStartEvent, UnavailableGuild, User as SUser, UserId, VoiceState,
    WebhookId,
};
use serenity::builder::Builder;
use serenity::cache::Cache;
use serenity::http::{Http, LightMethod, Request as HttpRequest, Route};
use tracing::{error, info, warn};

use crate::logging::{serenity_bridge, types as log_types, LoggingService};
use crate::snapshot::{parse_discord_template_json, parse_template_code, DiscordTemplateData};

use super::client::{DiscordClient, DiscordError, DEFAULT_RETRY_AFTER_MS};
use super::router::Router;
use super::types::{
    snowflake_created_at, ActionRow, ApplicationCommandData, AttachmentInfo, AuditLogEntryInfo,
    ButtonStyle, ChannelCreateEvent, ChannelDeleteEvent, ChannelInfo, ChannelMessageInfo,
    ChannelType, CommandDef, CommandKind, CommandOption, CommandOptionDef, CommandOptionType,
    CommandOptionValue, Component, CreateChannelSpec, Embed, GuildBanAddEvent, GuildMemberAdd,
    GuildMemberProfile, GuildMemberRemoveEvent, GuildMessageEvent, GuildMessageUpdateEvent,
    GuildRoleDetails, GuildRoleSpec, InstallationContextType, Interaction, InteractionContextType,
    InteractionData, InteractionResponse, InteractionResponseData, InteractionResponseType,
    InteractionType, Member, Message, MessageComponentData, MessageSend, ModalInputValue,
    ModalSubmitData, PermissionOverwriteData, Permissions, ResolvedUser, RoleDeleteEvent, RoleInfo,
    RolePositionUpdate, SelectMenuKind, TextInputStyle, User, VoiceStateUpdateEvent, WebhookInfo,
    WebhookUpdateEvent, EPHEMERAL_FLAG,
};

pub struct SerenityAdapter {
    cache: Option<Arc<Cache>>,
    http: Option<Arc<Http>>,
    template_http: reqwest::Client,
    bot_user_id: RwLock<String>,
    default_retry_after_ms: u64,
}

fn build_template_http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .redirect(reqwest::redirect::Policy::none())
        .user_agent("DiscordBot (kekse-bot, 0.1)")
        .build()
        .expect("failed to build template HTTP client")
}

const MAX_TEMPLATE_RESPONSE_BYTES: usize = 2 * 1024 * 1024;

impl SerenityAdapter {
    pub fn empty() -> Self {
        Self {
            cache: None,
            http: None,
            template_http: build_template_http_client(),
            bot_user_id: RwLock::new(String::new()),
            default_retry_after_ms: DEFAULT_RETRY_AFTER_MS,
        }
    }

    pub fn from_cache(cache: Arc<Cache>) -> Self {
        Self {
            cache: Some(cache),
            http: None,
            template_http: build_template_http_client(),
            bot_user_id: RwLock::new(String::new()),
            default_retry_after_ms: DEFAULT_RETRY_AFTER_MS,
        }
    }

    pub fn new(cache: Arc<Cache>, http: Arc<Http>) -> Self {
        Self {
            cache: Some(cache),
            http: Some(http),
            template_http: build_template_http_client(),
            bot_user_id: RwLock::new(String::new()),
            default_retry_after_ms: DEFAULT_RETRY_AFTER_MS,
        }
    }

    pub fn with_default_retry_after_ms(mut self, ms: u64) -> Self {
        self.default_retry_after_ms = ms.max(1);
        self
    }

    fn map_err(&self, err: serenity::Error) -> DiscordError {
        DiscordError::from_serenity_with_default_retry(err, self.default_retry_after_ms)
    }

    fn map_ban_err(&self, err: serenity::Error) -> DiscordError {
        DiscordError::from_serenity_ban_op_with_default_retry(err, self.default_retry_after_ms)
    }

    pub fn set_bot_user_id(&self, id: String) {
        let mut guard = self.bot_user_id.write().unwrap_or_else(|e| e.into_inner());
        *guard = id;
    }

    fn http(&self) -> Result<&Http, DiscordError> {
        self.http.as_deref().ok_or(DiscordError::NilSession)
    }

    async fn fetch_discord_template_with_base(
        &self,
        base_url: &str,
        code: &str,
    ) -> Result<DiscordTemplateData, DiscordError> {
        let normalized_code = parse_template_code(code).map_err(DiscordError::Api)?;
        let url = format!("{base_url}/guilds/templates/{normalized_code}");
        let mut resp = self
            .template_http
            .get(&url)
            .send()
            .await
            .map_err(|e| {
                warn!(code = %normalized_code, error = %e, "failed to fetch Discord template");
                DiscordError::Api("Failed to fetch Discord template. Please try again later.".to_string())
            })?;

        let status = resp.status();
        if status == reqwest::StatusCode::NOT_FOUND {
            return Err(DiscordError::Api(
                "Discord template not found or expired.".to_string(),
            ));
        }
        if !status.is_success() {
            return Err(DiscordError::Api(format!(
                "Discord template API returned HTTP {}.",
                status.as_u16()
            )));
        }

        if let Some(len) = resp.content_length() {
            if len > MAX_TEMPLATE_RESPONSE_BYTES as u64 {
                return Err(DiscordError::Api(
                    "Discord template response exceeds maximum allowed size (2 MiB).".to_string(),
                ));
            }
        }

        let mut buf = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(|e| {
            DiscordError::Api(format!("Failed to read Discord template response: {e}"))
        })? {
            if buf.len().saturating_add(chunk.len()) > MAX_TEMPLATE_RESPONSE_BYTES {
                return Err(DiscordError::Api(
                    "Discord template response exceeds maximum allowed size (2 MiB).".to_string(),
                ));
            }
            buf.extend_from_slice(&chunk);
        }
        let body = String::from_utf8(buf).map_err(|e| {
            DiscordError::Api(format!("Discord template response is not valid UTF-8: {e}"))
        })?;
        parse_discord_template_json(&body).map_err(DiscordError::Api)
    }

    async fn resolve_guild_roles_and_owner(
        &self,
        guild_id: &str,
    ) -> Result<(UserId, HashMap<RoleId, Role>, Option<SMember>), DiscordError> {
        if guild_id.is_empty() {
            return Err(DiscordError::Api("guild ID is required".to_string()));
        }
        let gid = parse_guild_id(guild_id)?;

        if let Some(cache) = &self.cache {
            if let Some(guild) = cache.guild(gid) {
                if guild.owner_id.get() != 0 && !guild.roles.is_empty() {
                    return Ok((guild.owner_id, guild.roles.clone(), None));
                }
            }
        }

        let http = self.http()?;
        let partial = http.get_guild(gid).await.map_err(|e| self.map_err(e))?;
        Ok((partial.owner_id, partial.roles, None))
    }

    async fn resolve_member(&self, guild_id: &str, user_id: &str) -> Result<SMember, DiscordError> {
        if guild_id.is_empty() || user_id.is_empty() {
            return Err(DiscordError::Api(
                "guild ID and user ID are required".to_string(),
            ));
        }
        let gid = parse_guild_id(guild_id)?;
        let uid = parse_user_id(user_id)?;

        if let Some(cache) = &self.cache {
            if let Some(guild) = cache.guild(gid) {
                if let Some(member) = guild.members.get(&uid) {
                    return Ok(member.clone());
                }
            }
        }

        let http = self.http()?;
        http.get_member(gid, uid).await.map_err(|e| self.map_err(e))
    }
}

#[async_trait]
impl DiscordClient for SerenityAdapter {
    fn bot_user_id(&self) -> String {
        {
            let guard = self.bot_user_id.read().unwrap_or_else(|e| e.into_inner());
            if !guard.is_empty() {
                return guard.clone();
            }
        }
        if let Some(cache) = &self.cache {
            let id = cache.current_user().id.get();
            if id != 0 {
                return id.to_string();
            }
        }
        String::new()
    }

    fn guild_name(&self, guild_id: &str) -> String {
        let Some(cache) = &self.cache else {
            return String::new();
        };
        let Ok(gid) = parse_guild_id(guild_id) else {
            return String::new();
        };
        cache.guild(gid).map(|g| g.name.clone()).unwrap_or_default()
    }

    fn channel_name(&self, channel_id: &str) -> String {
        let Some(cache) = &self.cache else {
            return String::new();
        };
        let Ok(cid) = parse_channel_id(channel_id) else {
            return String::new();
        };
        cache
            .guilds()
            .into_iter()
            .find_map(|gid| {
                cache.guild(gid).and_then(|g| {
                    g.channels
                        .get(&cid)
                        .or_else(|| g.threads.iter().find(|t| t.id == cid))
                        .map(|ch| ch.name.clone())
                })
            })
            .unwrap_or_default()
    }

    fn role_name(&self, guild_id: &str, role_id: &str) -> String {
        let Some(cache) = &self.cache else {
            return String::new();
        };
        let (Ok(gid), Ok(rid)) = (parse_guild_id(guild_id), parse_role_id(role_id)) else {
            return String::new();
        };
        cache
            .guild(gid)
            .and_then(|g| g.roles.get(&rid).map(|r| r.name.clone()))
            .unwrap_or_default()
    }

    fn cached_guild_ids(&self) -> Vec<String> {
        self.cache
            .as_ref()
            .map(|c| {
                c.guilds()
                    .into_iter()
                    .map(|g| g.get().to_string())
                    .collect()
            })
            .unwrap_or_default()
    }

    async fn interaction_respond(
        &self,
        interaction: &Interaction,
        resp: InteractionResponse,
    ) -> Result<(), DiscordError> {
        let http = self.http()?;
        let iid = parse_interaction_id(&interaction.id)?;
        let builder = to_serenity_interaction_response(resp);
        builder
            .execute(http, (iid, interaction.token.as_str()))
            .await
            .map_err(|e| self.map_err(e))
    }

    async fn interaction_response_edit(
        &self,
        interaction: &Interaction,
        content: &str,
    ) -> Result<(), DiscordError> {
        let http = self.http()?;
        let builder = EditInteractionResponse::new().content(content);
        http.edit_original_interaction_response(&interaction.token, &builder, Vec::new())
            .await
            .map(|_| ())
            .map_err(|e| self.map_err(e))
    }

    async fn interaction_response_edit_complex(
        &self,
        interaction: &Interaction,
        data: InteractionResponseData,
    ) -> Result<(), DiscordError> {
        let http = self.http()?;
        let mut builder = EditInteractionResponse::new();
        if !data.content.is_empty() {
            builder = builder.content(data.content);
        }
        if !data.embeds.is_empty() {
            builder = builder.embeds(data.embeds.into_iter().map(to_serenity_embed).collect());
        }
        let rows: Vec<CreateActionRow> = data
            .components
            .into_iter()
            .filter_map(try_to_serenity_action_row)
            .collect();
        builder = builder.components(rows);
        for (filename, bytes) in data.files {
            builder = builder.new_attachment(CreateAttachment::bytes(bytes, filename));
        }
        builder
            .execute(http, interaction.token.as_str())
            .await
            .map(|_| ())
            .map_err(|e| self.map_err(e))
    }

    async fn followup_message_create(
        &self,
        interaction: &Interaction,
        ephemeral: bool,
        content: &str,
    ) -> Result<(), DiscordError> {
        let http = self.http()?;
        let builder = CreateInteractionResponseFollowup::new()
            .content(content)
            .ephemeral(ephemeral);
        http.create_followup_message(&interaction.token, &builder, Vec::new())
            .await
            .map(|_| ())
            .map_err(|e| self.map_err(e))
    }

    async fn followup_message_create_complex(
        &self,
        interaction: &Interaction,
        data: InteractionResponseData,
    ) -> Result<(), DiscordError> {
        let http = self.http()?;
        let mut builder = CreateInteractionResponseFollowup::new();
        if !data.content.is_empty() {
            builder = builder.content(data.content);
        }
        if !data.embeds.is_empty() {
            builder = builder.embeds(data.embeds.into_iter().map(to_serenity_embed).collect());
        }
        let rows: Vec<CreateActionRow> = data
            .components
            .into_iter()
            .filter_map(try_to_serenity_action_row)
            .collect();
        if !rows.is_empty() {
            builder = builder.components(rows);
        }
        if (data.flags & EPHEMERAL_FLAG) == EPHEMERAL_FLAG {
            builder = builder.ephemeral(true);
        }
        for (filename, bytes) in data.files {
            builder = builder.add_file(CreateAttachment::bytes(bytes, filename));
        }
        builder
            .execute(http, (None, interaction.token.as_str()))
            .await
            .map(|_| ())
            .map_err(|e| self.map_err(e))
    }

    async fn channel_message_send(
        &self,
        channel_id: &str,
        content: &str,
    ) -> Result<(), DiscordError> {
        let http = self.http()?;
        let cid = parse_channel_id(channel_id)?;
        cid.say(http, content)
            .await
            .map(|_| ())
            .map_err(|e| self.map_err(e))
    }

    async fn channel_message_send_embed(
        &self,
        channel_id: &str,
        embed: Embed,
    ) -> Result<(), DiscordError> {
        let http = self.http()?;
        let cid = parse_channel_id(channel_id)?;
        let builder = CreateMessage::new().embed(to_serenity_embed(embed));
        cid.send_message(http, builder)
            .await
            .map(|_| ())
            .map_err(|e| self.map_err(e))
    }

    async fn channel_message_send_complex(
        &self,
        channel_id: &str,
        data: MessageSend,
    ) -> Result<(), DiscordError> {
        self.channel_message_send_returning_id(channel_id, data)
            .await
            .map(|_| ())
    }

    async fn channel_message_send_returning_id(
        &self,
        channel_id: &str,
        data: MessageSend,
    ) -> Result<String, DiscordError> {
        let http = self.http()?;
        let cid = parse_channel_id(channel_id)?;
        let builder = build_create_message(data);
        let msg = cid
            .send_message(http, builder)
            .await
            .map_err(|e| self.map_err(e))?;
        Ok(msg.id.get().to_string())
    }

    async fn channel_message_edit(
        &self,
        channel_id: &str,
        message_id: &str,
        data: MessageSend,
    ) -> Result<(), DiscordError> {
        let http = self.http()?;
        let cid = parse_channel_id(channel_id)?;
        let mid = parse_message_id(message_id)?;
        let mut builder = EditMessage::new();
        if !data.content.is_empty() {
            builder = builder.content(data.content);
        }
        if !data.embeds.is_empty() {
            builder = builder.embeds(data.embeds.into_iter().map(to_serenity_embed).collect());
        }
        let rows: Vec<CreateActionRow> = data
            .components
            .into_iter()
            .filter_map(try_to_serenity_action_row)
            .collect();
        builder = builder.components(rows);
        builder
            .execute(http, (cid, mid, None))
            .await
            .map(|_| ())
            .map_err(|e| self.map_err(e))
    }

    async fn thread_create_from_message(
        &self,
        channel_id: &str,
        message_id: &str,
        name: &str,
    ) -> Result<String, DiscordError> {
        let http = self.http()?;
        let cid = parse_channel_id(channel_id)?;
        let mid = parse_message_id(message_id)?;
        let thread = cid
            .create_thread_from_message(http, mid, CreateThread::new(name))
            .await
            .map_err(|e| self.map_err(e))?;
        Ok(thread.id.get().to_string())
    }

    async fn user_avatar_url(&self, user_id: &str) -> Result<String, DiscordError> {
        let uid = parse_user_id(user_id)?;
        if let Some(cache) = &self.cache {
            if let Some(user) = cache.user(uid) {
                return Ok(user.face());
            }
        }
        let http = self.http()?;
        let user = http.get_user(uid).await.map_err(|e| self.map_err(e))?;
        Ok(user.face())
    }

    async fn guild_ban_create_with_reason(
        &self,
        guild_id: &str,
        user_id: &str,
        reason: &str,
        delete_message_days: u8,
    ) -> Result<(), DiscordError> {
        let http = self.http()?;
        let gid = parse_guild_id(guild_id)?;
        let uid = parse_user_id(user_id)?;
        http.ban_user(gid, uid, delete_message_days, Some(reason))
            .await
            .map_err(|e| self.map_err(e))
    }

    async fn guild_ban_delete(&self, guild_id: &str, user_id: &str) -> Result<(), DiscordError> {
        let http = self.http()?;
        let gid = parse_guild_id(guild_id)?;
        let uid = parse_user_id(user_id)?;
        http.remove_ban(gid, uid, None)
            .await
            .map_err(|e| self.map_ban_err(e))
    }

    async fn guild_member_delete_with_reason(
        &self,
        guild_id: &str,
        user_id: &str,
        reason: &str,
    ) -> Result<(), DiscordError> {
        let http = self.http()?;
        let gid = parse_guild_id(guild_id)?;
        let uid = parse_user_id(user_id)?;
        http.kick_member(gid, uid, Some(reason))
            .await
            .map_err(|e| self.map_err(e))
    }

    async fn guild_member_timeout(
        &self,
        guild_id: &str,
        user_id: &str,
        until: Option<DateTime<Utc>>,
    ) -> Result<(), DiscordError> {
        let http = self.http()?;
        let gid = parse_guild_id(guild_id)?;
        let uid = parse_user_id(user_id)?;
        let edit = match until {
            Some(dt) => {
                let ts = Timestamp::from_unix_timestamp(dt.timestamp())
                    .map_err(|e| DiscordError::Api(e.to_string()))?;
                EditMember::new().disable_communication_until_datetime(ts)
            }
            None => EditMember::new().enable_communication(),
        };
        gid.edit_member(http, uid, edit)
            .await
            .map(|_| ())
            .map_err(|e| self.map_err(e))
    }

    async fn guild_member_role_add(
        &self,
        guild_id: &str,
        user_id: &str,
        role_id: &str,
    ) -> Result<(), DiscordError> {
        let http = self.http()?;
        let gid = parse_guild_id(guild_id)?;
        let uid = parse_user_id(user_id)?;
        let rid = parse_role_id(role_id)?;
        http.add_member_role(gid, uid, rid, None)
            .await
            .map_err(|e| self.map_err(e))
    }

    async fn guild_member_role_remove(
        &self,
        guild_id: &str,
        user_id: &str,
        role_id: &str,
    ) -> Result<(), DiscordError> {
        let http = self.http()?;
        let gid = parse_guild_id(guild_id)?;
        let uid = parse_user_id(user_id)?;
        let rid = parse_role_id(role_id)?;
        http.remove_member_role(gid, uid, rid, None)
            .await
            .map_err(|e| self.map_err(e))
    }

    async fn member_has_role(
        &self,
        guild_id: &str,
        user_id: &str,
        role_id: &str,
    ) -> Result<bool, DiscordError> {
        let rid = parse_role_id(role_id)?;
        let member = self.resolve_member(guild_id, user_id).await?;
        Ok(member.roles.contains(&rid))
    }

    async fn guild_member_nickname(
        &self,
        guild_id: &str,
        user_id: &str,
        nickname: &str,
    ) -> Result<(), DiscordError> {
        let http = self.http()?;
        let gid = parse_guild_id(guild_id)?;
        if user_id == "@me" {
            let nick_opt = (!nickname.is_empty()).then_some(nickname);
            http.edit_nickname(gid, nick_opt, None)
                .await
                .map_err(|e| self.map_err(e))
        } else {
            let uid = parse_user_id(user_id)?;
            gid.edit_member(http, uid, EditMember::new().nickname(nickname))
                .await
                .map(|_| ())
                .map_err(|e| self.map_err(e))
        }
    }

    async fn guild_owner_id(&self, guild_id: &str) -> Result<String, DiscordError> {
        let (owner_id, _, _) = self.resolve_guild_roles_and_owner(guild_id).await?;
        Ok(owner_id.get().to_string())
    }

    async fn member_highest_role_position(
        &self,
        guild_id: &str,
        user_id: &str,
    ) -> Result<(i64, bool), DiscordError> {
        let gid = parse_guild_id(guild_id)?;
        let uid = parse_user_id(user_id)?;
        let (owner_id, roles, _) = self.resolve_guild_roles_and_owner(guild_id).await?;
        let member = self.resolve_member(guild_id, user_id).await?;

        let mut is_admin = uid == owner_id
            || member
                .permissions
                .is_some_and(|p| p.contains(SPermissions::ADMINISTRATOR));

        let mut highest: i64 = 0;
        let everyone_id = RoleId::new(gid.get());
        if let Some(r) = roles.get(&everyone_id) {
            highest = i64::from(r.position);
            if r.permissions.contains(SPermissions::ADMINISTRATOR) {
                is_admin = true;
            }
        }
        for rid in &member.roles {
            if let Some(r) = roles.get(rid) {
                let pos = i64::from(r.position);
                if pos > highest {
                    highest = pos;
                }
                if r.permissions.contains(SPermissions::ADMINISTRATOR) {
                    is_admin = true;
                }
            }
        }
        Ok((highest, is_admin))
    }

    async fn guild_member_permissions(
        &self,
        guild_id: &str,
        user_id: &str,
    ) -> Result<u64, DiscordError> {
        let gid = parse_guild_id(guild_id)?;
        let uid = parse_user_id(user_id)?;
        let (owner_id, roles, _) = self.resolve_guild_roles_and_owner(guild_id).await?;
        if uid == owner_id {
            return Ok(Permissions::ALL);
        }
        let member = self.resolve_member(guild_id, user_id).await?;

        let mut perms = SPermissions::empty();
        let everyone_id = RoleId::new(gid.get());
        if let Some(everyone) = roles.get(&everyone_id) {
            perms |= everyone.permissions;
        }
        for rid in &member.roles {
            if let Some(r) = roles.get(rid) {
                perms |= r.permissions;
            }
        }
        if perms.contains(SPermissions::ADMINISTRATOR) {
            return Ok(Permissions::ALL);
        }
        Ok(perms.bits())
    }

    async fn role_info(&self, guild_id: &str, role_id: &str) -> Result<RoleInfo, DiscordError> {
        if guild_id.is_empty() || role_id.is_empty() {
            return Err(DiscordError::Api(
                "guild ID and role ID are required".to_string(),
            ));
        }
        let gid = parse_guild_id(guild_id)?;
        let rid = parse_role_id(role_id)?;

        if let Some(cache) = &self.cache {
            if let Some(guild) = cache.guild(gid) {
                if let Some(role) = guild.roles.get(&rid) {
                    return Ok(role_to_info(role));
                }
            }
        }

        let http = self.http()?;
        let roles = http
            .get_guild_roles(gid)
            .await
            .map_err(|e| self.map_err(e))?;
        roles
            .into_iter()
            .find(|r| r.id == rid)
            .map(|r| role_to_info(&r))
            .ok_or_else(|| DiscordError::Api("role not found".to_string()))
    }

    async fn channel_guild_id(&self, channel_id: &str) -> Result<String, DiscordError> {
        if channel_id.is_empty() {
            return Err(DiscordError::Api("channel ID is required".to_string()));
        }
        let cid = parse_channel_id(channel_id)?;

        if let Some(cache) = &self.cache {
            for gid in cache.guilds() {
                if let Some(g) = cache.guild(gid) {
                    if g.channels.contains_key(&cid) || g.threads.iter().any(|t| t.id == cid) {
                        return Ok(g.id.get().to_string());
                    }
                }
            }
        }

        let http = self.http()?;
        let ch = http.get_channel(cid).await.map_err(|e| self.map_err(e))?;
        match ch.guild() {
            Some(gc) => Ok(gc.guild_id.get().to_string()),
            None => Err(DiscordError::Api(
                "channel is not a guild channel".to_string(),
            )),
        }
    }

    async fn user_channel_permissions(
        &self,
        user_id: &str,
        channel_id: &str,
    ) -> Result<u64, DiscordError> {
        let uid = parse_user_id(user_id)?;
        let cid = parse_channel_id(channel_id)?;

        if let Some(cache) = &self.cache {
            for gid in cache.guilds() {
                if let Some(g) = cache.guild(gid) {
                    if let Some(ch) = g
                        .channels
                        .get(&cid)
                        .or_else(|| g.threads.iter().find(|t| t.id == cid))
                    {
                        if let Some(member) = g.members.get(&uid) {
                            return Ok(g.user_permissions_in(ch, member).bits());
                        }
                    }
                }
            }
        }

        let http = self.http()?;
        let ch = http
            .get_channel(cid)
            .await
            .map_err(|e| self.map_err(e))?
            .guild()
            .ok_or_else(|| DiscordError::Api("channel is not a guild channel".to_string()))?;
        let partial_guild = http
            .get_guild(ch.guild_id)
            .await
            .map_err(|e| self.map_err(e))?;
        let member = http
            .get_member(ch.guild_id, uid)
            .await
            .map_err(|e| self.map_err(e))?;
        Ok(partial_guild.user_permissions_in(&ch, &member).bits())
    }

    async fn message_delete(&self, channel_id: &str, message_id: &str) -> Result<(), DiscordError> {
        let http = self.http()?;
        let cid = parse_channel_id(channel_id)?;
        let mid = parse_message_id(message_id)?;
        http.delete_message(cid, mid, None)
            .await
            .map_err(|e| self.map_err(e))
    }

    async fn messages_bulk_delete(
        &self,
        channel_id: &str,
        message_ids: &[String],
    ) -> Result<(), DiscordError> {
        if message_ids.is_empty() {
            return Ok(());
        }
        let http = self.http()?;
        let cid = parse_channel_id(channel_id)?;
        let mut parsed = Vec::with_capacity(message_ids.len());
        for raw in message_ids {
            parsed.push(parse_message_id(raw)?);
        }

        if parsed.len() == 1 {
            return http
                .delete_message(cid, parsed[0], None)
                .await
                .map_err(|e| self.map_err(e));
        }

        for chunk in parsed.chunks(100) {
            if chunk.len() == 1 {
                http.delete_message(cid, chunk[0], None)
                    .await
                    .map_err(|e| self.map_err(e))?;
            } else if cid.delete_messages(http, chunk).await.is_err() {
                let mut last_err: Option<DiscordError> = None;
                let mut failed_count = 0usize;
                for &mid in chunk {
                    if let Err(err) = http.delete_message(cid, mid, None).await {
                        let mapped = self.map_err(err);
                        if !mapped.is_not_found() {
                            failed_count += 1;
                            warn!(
                                channel_id = %channel_id,
                                message_id = %mid,
                                error = %mapped,
                                "bulk-delete fallback failed for message"
                            );
                            last_err = Some(mapped);
                        }
                    }
                }
                if let Some(err) = last_err {
                    warn!(
                        channel_id = %channel_id,
                        failed_count,
                        "bulk-delete fallback finished with errors"
                    );
                    return Err(err);
                }
            }
        }
        Ok(())
    }

    async fn channel_messages_list(
        &self,
        channel_id: &str,
        limit: u16,
    ) -> Result<Vec<ChannelMessageInfo>, DiscordError> {
        let http = self.http()?;
        let cid = parse_channel_id(channel_id)?;
        let clamped = limit.clamp(1, 100) as u8;
        let msgs = cid
            .messages(http, GetMessages::new().limit(clamped))
            .await
            .map_err(|e| self.map_err(e))?;
        Ok(msgs
            .into_iter()
            .map(|m| {
                let author_avatar_url = m.author.avatar_url().unwrap_or_default();
                ChannelMessageInfo {
                    id: m.id.get().to_string(),
                    channel_id: m.channel_id.get().to_string(),
                    author_id: m.author.id.get().to_string(),
                    author_username: m.author.name,
                    author_global_name: m.author.global_name.unwrap_or_default(),
                    author_avatar_url,
                    author_is_bot: m.author.bot,
                    content: m.content,
                    attachment_urls: m.attachments.into_iter().map(|a| a.url).collect(),
                    timestamp: ts_to_chrono(m.timestamp),
                }
            })
            .collect())
    }

    async fn channel_message_send_with_attachment(
        &self,
        channel_id: &str,
        data: MessageSend,
        filename: &str,
        bytes: Vec<u8>,
    ) -> Result<(), DiscordError> {
        self.channel_message_send_with_attachments(
            channel_id,
            data,
            vec![(filename.to_string(), bytes)],
        )
        .await
    }

    async fn channel_message_send_with_attachments(
        &self,
        channel_id: &str,
        data: MessageSend,
        files: Vec<(String, Vec<u8>)>,
    ) -> Result<(), DiscordError> {
        let http = self.http()?;
        let cid = parse_channel_id(channel_id)?;
        let mut builder = build_create_message(data);
        for (filename, bytes) in files {
            builder = builder.add_file(CreateAttachment::bytes(bytes, filename));
        }
        cid.send_message(http, builder)
            .await
            .map(|_| ())
            .map_err(|e| self.map_err(e))
    }

    async fn guild_channels_list(&self, guild_id: &str) -> Result<Vec<ChannelInfo>, DiscordError> {
        let http = self.http()?;
        let gid = parse_guild_id(guild_id)?;
        let channels = http.get_channels(gid).await.map_err(|e| self.map_err(e))?;
        Ok(channels.iter().map(guild_channel_to_info).collect())
    }

    async fn guild_channel_create(
        &self,
        guild_id: &str,
        spec: CreateChannelSpec,
    ) -> Result<ChannelInfo, DiscordError> {
        let http = self.http()?;
        let gid = parse_guild_id(guild_id)?;
        let mut builder = CreateChannel::new(&spec.name).kind(to_serenity_channel_type(spec.kind));
        if let Some(ref parent) = spec.parent_id {
            if !parent.is_empty() {
                builder = builder.category(parse_channel_id(parent)?);
            }
        }
        if let Some(pos) = spec.position {
            if let Ok(p) = u16::try_from(pos) {
                builder = builder.position(p);
            }
        }
        if let Some(ref topic) = spec.topic {
            if !topic.is_empty()
                && matches!(
                    spec.kind,
                    ChannelType::GuildText
                        | ChannelType::GuildNews
                        | ChannelType::GuildForum
                        | ChannelType::GuildMedia
                        | ChannelType::GuildStageVoice
                )
            {
                builder = builder.topic(topic);
            }
        }
        if let Some(nsfw) = spec.nsfw {
            if matches!(
                spec.kind,
                ChannelType::GuildText
                    | ChannelType::GuildNews
                    | ChannelType::GuildForum
                    | ChannelType::GuildMedia
                    | ChannelType::GuildVoice
            ) {
                builder = builder.nsfw(nsfw);
            }
        }
        if let Some(rl) = spec.rate_limit_per_user {
            if matches!(
                spec.kind,
                ChannelType::GuildText
                    | ChannelType::GuildForum
                    | ChannelType::GuildMedia
                    | ChannelType::GuildVoice
                    | ChannelType::GuildStageVoice
            ) {
                builder = builder.rate_limit_per_user(rl);
            }
        }
        if let Some(br) = spec.bitrate {
            if br >= 8000
                && matches!(
                    spec.kind,
                    ChannelType::GuildVoice | ChannelType::GuildStageVoice
                )
            {
                builder = builder.bitrate(br);
            }
        }
        if let Some(ul) = spec.user_limit {
            if matches!(
                spec.kind,
                ChannelType::GuildVoice | ChannelType::GuildStageVoice
            ) {
                builder = builder.user_limit(u32::from(ul));
            }
        }
        if !spec.permission_overwrites.is_empty() {
            let mut ows = Vec::with_capacity(spec.permission_overwrites.len());
            for ow in &spec.permission_overwrites {
                ows.push(to_serenity_overwrite(ow)?);
            }
            builder = builder.permissions(ows);
        }

        let created = gid
            .create_channel(http, builder)
            .await
            .map_err(|e| self.map_err(e))?;
        Ok(guild_channel_to_info(&created))
    }

    async fn guild_channel_delete(&self, channel_id: &str) -> Result<(), DiscordError> {
        let http = self.http()?;
        let cid = parse_channel_id(channel_id)?;
        http.delete_channel(cid, None)
            .await
            .map(|_| ())
            .map_err(|e| self.map_err(e))
    }

    async fn guild_channel_edit_voice(
        &self,
        channel_id: &str,
        name: Option<&str>,
        user_limit: Option<u16>,
        bitrate: Option<u32>,
    ) -> Result<(), DiscordError> {
        let http = self.http()?;
        let cid = parse_channel_id(channel_id)?;
        let mut builder = EditChannel::new();
        if let Some(n) = name {
            builder = builder.name(n);
        }
        if let Some(ul) = user_limit {
            builder = builder.user_limit(u32::from(ul));
        }
        if let Some(br) = bitrate {
            builder = builder.bitrate(br);
        }
        cid.edit(http, builder)
            .await
            .map(|_| ())
            .map_err(|e| self.map_err(e))
    }

    async fn guild_member_move_voice(
        &self,
        guild_id: &str,
        user_id: &str,
        channel_id: Option<&str>,
    ) -> Result<(), DiscordError> {
        let http = self.http()?;
        let gid = parse_guild_id(guild_id)?;
        let uid = parse_user_id(user_id)?;
        let edit = match channel_id {
            Some(cid_str) => EditMember::new().voice_channel(parse_channel_id(cid_str)?),
            None => EditMember::new().disconnect_member(),
        };
        gid.edit_member(http, uid, edit)
            .await
            .map(|_| ())
            .map_err(|e| self.map_err(e))
    }

    async fn voice_channel_members(
        &self,
        guild_id: &str,
        channel_id: &str,
    ) -> Result<Vec<String>, DiscordError> {
        let gid = parse_guild_id(guild_id)?;
        let cid = parse_channel_id(channel_id)?;
        let Some(cache) = &self.cache else {
            return Err(DiscordError::NilSession);
        };
        let Some(guild) = cache.guild(gid) else {
            return Err(DiscordError::Api(format!(
                "guild {guild_id} not available in cache"
            )));
        };
        let mut members: Vec<String> = guild
            .voice_states
            .iter()
            .filter(|(_, vs)| vs.channel_id == Some(cid))
            .map(|(uid, _)| uid.get().to_string())
            .collect();
        members.sort();
        Ok(members)
    }

    async fn member_voice_channel_id(
        &self,
        guild_id: &str,
        user_id: &str,
    ) -> Result<Option<String>, DiscordError> {
        let gid = parse_guild_id(guild_id)?;
        let uid = parse_user_id(user_id)?;
        let Some(cache) = &self.cache else {
            return Ok(None);
        };
        let Some(guild) = cache.guild(gid) else {
            return Ok(None);
        };
        Ok(guild
            .voice_states
            .get(&uid)
            .and_then(|vs| vs.channel_id)
            .map(|cid| cid.get().to_string()))
    }

    async fn channel_permission_overwrite_set(
        &self,
        channel_id: &str,
        overwrite: PermissionOverwriteData,
    ) -> Result<(), DiscordError> {
        let http = self.http()?;
        let cid = parse_channel_id(channel_id)?;
        let ow = to_serenity_overwrite(&overwrite)?;
        cid.create_permission(http, ow)
            .await
            .map_err(|e| self.map_err(e))
    }

    async fn channel_permission_overwrite_delete(
        &self,
        channel_id: &str,
        target_id: &str,
        kind: u8,
    ) -> Result<(), DiscordError> {
        let http = self.http()?;
        let cid = parse_channel_id(channel_id)?;
        let target = match kind {
            0 => PermissionOverwriteType::Role(parse_role_id(target_id)?),
            1 => PermissionOverwriteType::Member(parse_user_id(target_id)?),
            _ => {
                return Err(DiscordError::Api(format!(
                    "invalid permission overwrite kind {kind}"
                )))
            }
        };
        cid.delete_permission(http, target)
            .await
            .map_err(|e| self.map_err(e))
    }

    async fn guild_roles_list(
        &self,
        guild_id: &str,
    ) -> Result<Vec<GuildRoleDetails>, DiscordError> {
        let http = self.http()?;
        let gid = parse_guild_id(guild_id)?;
        let roles = http
            .get_guild_roles(gid)
            .await
            .map_err(|e| self.map_err(e))?;
        Ok(roles.iter().map(role_to_details).collect())
    }

    async fn guild_role_create(
        &self,
        guild_id: &str,
        spec: GuildRoleSpec,
    ) -> Result<GuildRoleDetails, DiscordError> {
        let http = self.http()?;
        let gid = parse_guild_id(guild_id)?;
        let builder = EditRole::new()
            .name(&spec.name)
            .colour(spec.color)
            .hoist(spec.hoist)
            .mentionable(spec.mentionable)
            .permissions(SPermissions::from_bits_truncate(spec.permissions));
        let role = gid
            .create_role(http, builder)
            .await
            .map_err(|e| self.map_err(e))?;
        Ok(role_to_details(&role))
    }

    async fn guild_role_edit(
        &self,
        guild_id: &str,
        role_id: &str,
        spec: GuildRoleSpec,
    ) -> Result<GuildRoleDetails, DiscordError> {
        let http = self.http()?;
        let gid = parse_guild_id(guild_id)?;
        let rid = parse_role_id(role_id)?;
        let builder = EditRole::new()
            .name(&spec.name)
            .colour(spec.color)
            .hoist(spec.hoist)
            .mentionable(spec.mentionable)
            .permissions(SPermissions::from_bits_truncate(spec.permissions));
        let role = gid
            .edit_role(http, rid, builder)
            .await
            .map_err(|e| self.map_err(e))?;
        Ok(role_to_details(&role))
    }

    async fn guild_roles_reorder(
        &self,
        guild_id: &str,
        positions: &[RolePositionUpdate],
    ) -> Result<(), DiscordError> {
        let http = self.http()?;
        let gid = parse_guild_id(guild_id)?;
        if positions.is_empty() {
            return Ok(());
        }
        let mut payload = Vec::with_capacity(positions.len());
        for upd in positions {
            let rid = parse_role_id(&upd.role_id)?;
            let pos = u16::try_from(upd.position.max(0)).unwrap_or(u16::MAX);
            payload.push(serde_json::json!({
                "id": rid,
                "position": pos,
            }));
        }
        let body = serde_json::to_vec(&payload)
            .map_err(|e| DiscordError::Api(format!("failed to serialize role positions: {e}")))?;
        let req = HttpRequest::new(Route::GuildRoles { guild_id: gid }, LightMethod::Patch)
            .body(Some(body));
        http.fire::<serde_json::Value>(req)
            .await
            .map(|_| ())
            .map_err(|e| self.map_err(e))
    }

    async fn guild_role_delete(&self, guild_id: &str, role_id: &str) -> Result<(), DiscordError> {
        let http = self.http()?;
        let gid = parse_guild_id(guild_id)?;
        let rid = parse_role_id(role_id)?;
        http.delete_role(gid, rid, None)
            .await
            .map_err(|e| self.map_err(e))
    }

    async fn guild_member_roles_list(
        &self,
        guild_id: &str,
        user_id: &str,
    ) -> Result<Vec<String>, DiscordError> {
        let member = self.resolve_member(guild_id, user_id).await?;
        Ok(member.roles.iter().map(|r| r.get().to_string()).collect())
    }

    async fn guild_member_profile(
        &self,
        guild_id: &str,
        user_id: &str,
    ) -> Result<GuildMemberProfile, DiscordError> {
        let member = self.resolve_member(guild_id, user_id).await?;
        let avatar_url = member
            .avatar_url()
            .or_else(|| member.user.avatar_url())
            .unwrap_or_default();
        let role_ids = member.roles.iter().map(|r| r.get().to_string()).collect();
        Ok(GuildMemberProfile {
            user_id: member.user.id.get().to_string(),
            username: member.user.name,
            global_name: member.user.global_name.unwrap_or_default(),
            nickname: member.nick.unwrap_or_default(),
            avatar_url,
            is_bot: member.user.bot,
            role_ids,
        })
    }

    async fn channel_webhooks_list(
        &self,
        channel_id: &str,
    ) -> Result<Vec<WebhookInfo>, DiscordError> {
        let http = self.http()?;
        let cid = parse_channel_id(channel_id)?;
        let hooks = http
            .get_channel_webhooks(cid)
            .await
            .map_err(|e| self.map_err(e))?;
        Ok(hooks
            .into_iter()
            .map(|w| WebhookInfo {
                id: w.id.get().to_string(),
                guild_id: w.guild_id.map(|g| g.get().to_string()).unwrap_or_default(),
                channel_id: w
                    .channel_id
                    .map(|c| c.get().to_string())
                    .unwrap_or_default(),
                name: w.name.unwrap_or_default(),
                user_id: w.user.map(|u| u.id.get().to_string()),
            })
            .collect())
    }

    async fn webhook_delete(&self, webhook_id: &str) -> Result<(), DiscordError> {
        let http = self.http()?;
        let wid = parse_webhook_id(webhook_id)?;
        http.delete_webhook(wid, None)
            .await
            .map_err(|e| self.map_err(e))
    }

    async fn guild_audit_logs_list(
        &self,
        guild_id: &str,
        action_type: Option<u8>,
        limit: u8,
    ) -> Result<Vec<AuditLogEntryInfo>, DiscordError> {
        let http = self.http()?;
        let gid = parse_guild_id(guild_id)?;
        let action = action_type.map(SAuditAction::from_value);
        let logs = http
            .get_audit_logs(gid, action, None, None, Some(limit.clamp(1, 100)))
            .await
            .map_err(|e| self.map_err(e))?;
        Ok(logs
            .entries
            .into_iter()
            .map(|e| {
                let id_str = e.id.get().to_string();
                let created_at = snowflake_created_at(&id_str).unwrap_or_else(Utc::now);
                AuditLogEntryInfo {
                    id: id_str,
                    guild_id: guild_id.to_string(),
                    action_type: e.action.num(),
                    user_id: e.user_id.get().to_string(),
                    target_id: e.target_id.map(|t| t.get().to_string()).unwrap_or_default(),
                    reason: e.reason.unwrap_or_default(),
                    created_at,
                }
            })
            .collect())
    }

    async fn set_guild_rules_channel(
        &self,
        guild_id: &str,
        channel_id: &str,
    ) -> Result<(), DiscordError> {
        let http = self.http()?;
        let gid = parse_guild_id(guild_id)?;
        let cid = parse_channel_id(channel_id)?;
        gid.edit(http, EditGuild::new().rules_channel_id(Some(cid)))
            .await
            .map(|_| ())
            .map_err(|e| self.map_err(e))
    }

    async fn guild_rules_channel_id(
        &self,
        guild_id: &str,
    ) -> Result<Option<String>, DiscordError> {
        if guild_id.is_empty() {
            return Err(DiscordError::Api("guild ID is required".to_string()));
        }
        let gid = parse_guild_id(guild_id)?;
        if let Some(cache) = &self.cache {
            if let Some(guild) = cache.guild(gid) {
                return Ok(guild.rules_channel_id.map(|c| c.get().to_string()));
            }
        }
        let http = self.http()?;
        let partial = http.get_guild(gid).await.map_err(|e| self.map_err(e))?;
        Ok(partial.rules_channel_id.map(|c| c.get().to_string()))
    }

    async fn fetch_discord_template(
        &self,
        code: &str,
    ) -> Result<DiscordTemplateData, DiscordError> {
        self.fetch_discord_template_with_base("https://discord.com/api/v10", code)
            .await
    }

    async fn bot_owner_id(&self) -> Result<Option<String>, DiscordError> {
        let http = self.http()?;
        let info = http
            .get_current_application_info()
            .await
            .map_err(|e| self.map_err(e))?;
        if let Some(owner) = info.owner {
            return Ok(Some(owner.id.get().to_string()));
        }
        Ok(info.team.map(|t| t.owner_user_id.get().to_string()))
    }

    async fn user_dm_send_embed(&self, user_id: &str, embed: Embed) -> Result<(), DiscordError> {
        let http = self.http()?;
        let uid = parse_user_id(user_id)?;
        let dm = uid
            .create_dm_channel(http)
            .await
            .map_err(|e| self.map_err(e))?;
        let builder = CreateMessage::new().embed(to_serenity_embed(embed));
        dm.send_message(http, builder)
            .await
            .map(|_| ())
            .map_err(|e| self.map_err(e))
    }
}

fn ts_to_chrono(ts: Timestamp) -> DateTime<Utc> {
    DateTime::<Utc>::from_timestamp(ts.unix_timestamp(), 0).unwrap_or_else(Utc::now)
}

fn guild_channel_to_info(c: &GuildChannel) -> ChannelInfo {
    let permission_overwrites = c
        .permission_overwrites
        .iter()
        .filter_map(|ow| match ow.kind {
            PermissionOverwriteType::Role(rid) => Some(PermissionOverwriteData {
                id: rid.get().to_string(),
                kind: 0,
                allow: ow.allow.bits(),
                deny: ow.deny.bits(),
            }),
            PermissionOverwriteType::Member(uid) => Some(PermissionOverwriteData {
                id: uid.get().to_string(),
                kind: 1,
                allow: ow.allow.bits(),
                deny: ow.deny.bits(),
            }),
            _ => None,
        })
        .collect();
    ChannelInfo {
        id: c.id.get().to_string(),
        guild_id: c.guild_id.get().to_string(),
        name: c.name.clone(),
        kind: from_serenity_channel_type(c.kind),
        parent_id: c.parent_id.map(|p| p.get().to_string()),
        position: i64::from(c.position),
        topic: c.topic.clone().unwrap_or_default(),
        nsfw: c.nsfw,
        rate_limit_per_user: c.rate_limit_per_user.unwrap_or(0),
        bitrate: c.bitrate.unwrap_or(0),
        user_limit: u16::try_from(c.user_limit.unwrap_or(0)).unwrap_or(u16::MAX),
        permission_overwrites,
    }
}

fn to_serenity_overwrite(
    ow: &PermissionOverwriteData,
) -> Result<PermissionOverwrite, DiscordError> {
    let kind = match ow.kind {
        0 => PermissionOverwriteType::Role(parse_role_id(&ow.id)?),
        1 => PermissionOverwriteType::Member(parse_user_id(&ow.id)?),
        other => {
            return Err(DiscordError::Api(format!(
                "invalid permission overwrite kind {other}"
            )))
        }
    };
    Ok(PermissionOverwrite {
        allow: SPermissions::from_bits_truncate(ow.allow),
        deny: SPermissions::from_bits_truncate(ow.deny),
        kind,
    })
}

fn role_to_details(r: &Role) -> GuildRoleDetails {
    GuildRoleDetails {
        id: r.id.get().to_string(),
        name: r.name.clone(),
        color: r.colour.0,
        hoist: r.hoist,
        mentionable: r.mentionable,
        permissions: r.permissions.bits(),
        position: i64::from(r.position),
        managed: r.managed,
    }
}

fn from_serenity_channel_type(ct: SChannelType) -> ChannelType {
    match ct {
        SChannelType::Text => ChannelType::GuildText,
        SChannelType::Voice => ChannelType::GuildVoice,
        SChannelType::Category => ChannelType::GuildCategory,
        SChannelType::News => ChannelType::GuildNews,
        SChannelType::NewsThread => ChannelType::GuildNewsThread,
        SChannelType::PublicThread => ChannelType::GuildPublicThread,
        SChannelType::PrivateThread => ChannelType::GuildPrivateThread,
        SChannelType::Stage => ChannelType::GuildStageVoice,
        SChannelType::Forum => ChannelType::GuildForum,
        _ => {
            if u8::from(ct) == 16 {
                ChannelType::GuildMedia
            } else {
                ChannelType::GuildText
            }
        }
    }
}

fn role_to_info(r: &Role) -> RoleInfo {
    RoleInfo {
        id: r.id.get().to_string(),
        name: r.name.clone(),
        position: i64::from(r.position),
        managed: r.managed,
        permissions: r.permissions.bits(),
    }
}

fn parse_u64_id(raw: &str) -> Result<u64, DiscordError> {
    if raw.is_empty() || raw.len() > 20 || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(DiscordError::InvalidSnowflake(raw.to_string()));
    }
    let v = raw
        .parse::<u64>()
        .map_err(|_| DiscordError::InvalidSnowflake(raw.to_string()))?;
    if v == 0 {
        return Err(DiscordError::InvalidSnowflake(raw.to_string()));
    }
    Ok(v)
}

fn parse_guild_id(raw: &str) -> Result<GuildId, DiscordError> {
    parse_u64_id(raw).map(GuildId::new)
}

fn parse_channel_id(raw: &str) -> Result<ChannelId, DiscordError> {
    parse_u64_id(raw).map(ChannelId::new)
}

fn parse_user_id(raw: &str) -> Result<UserId, DiscordError> {
    parse_u64_id(raw).map(UserId::new)
}

fn parse_role_id(raw: &str) -> Result<RoleId, DiscordError> {
    parse_u64_id(raw).map(RoleId::new)
}

fn parse_interaction_id(raw: &str) -> Result<InteractionId, DiscordError> {
    parse_u64_id(raw).map(InteractionId::new)
}

fn parse_message_id(raw: &str) -> Result<MessageId, DiscordError> {
    parse_u64_id(raw).map(MessageId::new)
}

fn parse_webhook_id(raw: &str) -> Result<WebhookId, DiscordError> {
    parse_u64_id(raw).map(WebhookId::new)
}

fn build_create_message(data: MessageSend) -> CreateMessage {
    let mut builder = CreateMessage::new();
    if !data.content.is_empty() {
        builder = builder.content(data.content);
    }
    if !data.embeds.is_empty() {
        builder = builder.embeds(data.embeds.into_iter().map(to_serenity_embed).collect());
    }
    if !data.components.is_empty() {
        let rows: Vec<CreateActionRow> = data
            .components
            .into_iter()
            .filter_map(try_to_serenity_action_row)
            .collect();
        if !rows.is_empty() {
            builder = builder.components(rows);
        }
    }
    if data.suppress_mentions {
        builder =
            builder.allowed_mentions(CreateAllowedMentions::new().empty_users().empty_roles());
    }
    builder
}

pub fn to_serenity_embed(e: Embed) -> CreateEmbed {
    let mut ce = CreateEmbed::new();
    if !e.title.is_empty() {
        ce = ce.title(e.title);
    }
    if !e.description.is_empty() {
        ce = ce.description(e.description);
    }
    if let Some(color) = e.color {
        ce = ce.color(color);
    }
    if let Some(author) = e.author {
        if !author.name.is_empty() {
            let mut ca = CreateEmbedAuthor::new(author.name);
            if !author.icon_url.is_empty() {
                ca = ca.icon_url(author.icon_url);
            }
            ce = ce.author(ca);
        }
    }
    for f in e.fields {
        ce = ce.field(f.name, f.value, f.inline);
    }
    if let Some(footer) = e.footer {
        let mut cf = CreateEmbedFooter::new(footer.text);
        if !footer.icon_url.is_empty() {
            cf = cf.icon_url(footer.icon_url);
        }
        ce = ce.footer(cf);
    }
    if let Some(thumb) = e.thumbnail {
        if !thumb.url.is_empty() {
            ce = ce.thumbnail(thumb.url);
        }
    }
    if let Some(image) = e.image {
        if !image.url.is_empty() {
            ce = ce.image(image.url);
        }
    }
    if let Some(ts_str) = e.timestamp {
        if let Ok(dt) = DateTime::parse_from_rfc3339(&ts_str) {
            if let Ok(ts) = Timestamp::from_unix_timestamp(dt.timestamp()) {
                ce = ce.timestamp(ts);
            }
        }
    }
    ce
}

fn to_serenity_channel_type(ct: ChannelType) -> SChannelType {
    match ct {
        ChannelType::GuildText => SChannelType::Text,
        ChannelType::GuildVoice => SChannelType::Voice,
        ChannelType::GuildCategory => SChannelType::Category,
        ChannelType::GuildNews => SChannelType::News,
        ChannelType::GuildNewsThread => SChannelType::NewsThread,
        ChannelType::GuildPublicThread => SChannelType::PublicThread,
        ChannelType::GuildPrivateThread => SChannelType::PrivateThread,
        ChannelType::GuildStageVoice => SChannelType::Stage,
        ChannelType::GuildForum => SChannelType::Forum,
        ChannelType::GuildMedia => SChannelType::from(16),
    }
}

pub fn try_to_serenity_action_row(row: ActionRow) -> Option<CreateActionRow> {
    let row_len = row.components.len();
    let mut buttons: Vec<CreateButton> = Vec::new();
    for comp in row.components {
        match comp {
            Component::Button {
                custom_id,
                label,
                style,
                disabled,
                url,
            } => {
                let valid_url = url
                    .as_deref()
                    .map(str::trim)
                    .filter(|u| !u.is_empty())
                    .map(ToString::to_string);
                let mut btn = if style == ButtonStyle::Link {
                    if let Some(u) = valid_url {
                        CreateButton::new_link(u)
                    } else if !custom_id.is_empty() {
                        warn!(
                            custom_id = %custom_id,
                            label = %label,
                            "link button missing URL; falling back to Secondary button"
                        );
                        CreateButton::new(custom_id).style(SButtonStyle::Secondary)
                    } else {
                        warn!(
                            label = %label,
                            "link button missing both URL and custom_id; skipping invalid button"
                        );
                        continue;
                    }
                } else if let Some(u) = valid_url {
                    CreateButton::new_link(u)
                } else {
                    CreateButton::new(custom_id).style(match style {
                        ButtonStyle::Primary => SButtonStyle::Primary,
                        ButtonStyle::Secondary => SButtonStyle::Secondary,
                        ButtonStyle::Success => SButtonStyle::Success,
                        ButtonStyle::Danger => SButtonStyle::Danger,
                        ButtonStyle::Link => SButtonStyle::Secondary,
                    })
                };
                if !label.is_empty() {
                    btn = btn.label(label);
                }
                if disabled {
                    btn = btn.disabled(true);
                }
                buttons.push(btn);
            }
            Component::SelectMenu {
                kind,
                custom_id,
                placeholder,
                min_values,
                max_values,
                options,
                channel_types,
                disabled,
            } => {
                let skind = match kind {
                    SelectMenuKind::String => CreateSelectMenuKind::String {
                        options: options
                            .into_iter()
                            .map(|o| {
                                let mut so = CreateSelectMenuOption::new(o.label, o.value)
                                    .default_selection(o.default);
                                if !o.description.is_empty() {
                                    so = so.description(o.description);
                                }
                                so
                            })
                            .collect(),
                    },
                    SelectMenuKind::User => CreateSelectMenuKind::User {
                        default_users: None,
                    },
                    SelectMenuKind::Role => CreateSelectMenuKind::Role {
                        default_roles: None,
                    },
                    SelectMenuKind::Mentionable => CreateSelectMenuKind::Mentionable {
                        default_users: None,
                        default_roles: None,
                    },
                    SelectMenuKind::Channel => CreateSelectMenuKind::Channel {
                        channel_types: if channel_types.is_empty() {
                            None
                        } else {
                            Some(
                                channel_types
                                    .into_iter()
                                    .map(to_serenity_channel_type)
                                    .collect(),
                            )
                        },
                        default_channels: None,
                    },
                };
                let mut sm = CreateSelectMenu::new(custom_id, skind);
                if !placeholder.is_empty() {
                    sm = sm.placeholder(placeholder);
                }
                if let Some(min) = min_values {
                    sm = sm.min_values(min);
                }
                if let Some(max) = max_values {
                    sm = sm.max_values(max);
                }
                if disabled {
                    sm = sm.disabled(true);
                }
                if row_len > 1 {
                    warn!(
                        row_len,
                        "action row contains select menu alongside other components; dropping extra components"
                    );
                }
                return Some(CreateActionRow::SelectMenu(sm));
            }
            Component::TextInput {
                custom_id,
                label,
                style,
                placeholder,
                value,
                required,
                min_length,
                max_length,
            } => {
                let sstyle = match style {
                    TextInputStyle::Short => SInputTextStyle::Short,
                    TextInputStyle::Paragraph => SInputTextStyle::Paragraph,
                };
                let mut ti = CreateInputText::new(sstyle, label, custom_id).required(required);
                if !placeholder.is_empty() {
                    ti = ti.placeholder(placeholder);
                }
                if !value.is_empty() {
                    ti = ti.value(value);
                }
                if let Some(min) = min_length {
                    ti = ti.min_length(min);
                }
                if let Some(max) = max_length {
                    ti = ti.max_length(max);
                }
                if row_len > 1 {
                    warn!(
                        row_len,
                        "action row contains text input alongside other components; dropping extra components"
                    );
                }
                return Some(CreateActionRow::InputText(ti));
            }
        }
    }
    if buttons.is_empty() {
        warn!("action row has no valid components; omitting empty row");
        return None;
    }
    Some(CreateActionRow::Buttons(buttons))
}

pub fn to_serenity_action_row(row: ActionRow) -> CreateActionRow {
    try_to_serenity_action_row(row).unwrap_or_else(|| {
        warn!("action row produced no valid components; substituting disabled placeholder button");
        CreateActionRow::Buttons(vec![CreateButton::new("invalid_placeholder")
            .style(SButtonStyle::Secondary)
            .label("Unavailable")
            .disabled(true)])
    })
}

fn to_serenity_response_message(data: InteractionResponseData) -> CreateInteractionResponseMessage {
    let mut msg = CreateInteractionResponseMessage::new();
    if !data.content.is_empty() {
        msg = msg.content(data.content);
    }
    if !data.embeds.is_empty() {
        msg = msg.embeds(data.embeds.into_iter().map(to_serenity_embed).collect());
    }
    if !data.components.is_empty() {
        let rows: Vec<CreateActionRow> = data
            .components
            .into_iter()
            .filter_map(try_to_serenity_action_row)
            .collect();
        if !rows.is_empty() {
            msg = msg.components(rows);
        }
    }
    if (data.flags & EPHEMERAL_FLAG) == EPHEMERAL_FLAG {
        msg = msg.ephemeral(true);
    }
    for (filename, bytes) in data.files {
        msg = msg.add_file(CreateAttachment::bytes(bytes, filename));
    }
    msg
}

pub fn to_serenity_interaction_response(resp: InteractionResponse) -> CreateInteractionResponse {
    let data = resp.data.unwrap_or_default();
    match resp.kind {
        InteractionResponseType::ChannelMessageWithSource => {
            CreateInteractionResponse::Message(to_serenity_response_message(data))
        }
        InteractionResponseType::DeferredChannelMessageWithSource => {
            CreateInteractionResponse::Defer(to_serenity_response_message(data))
        }
        InteractionResponseType::UpdateMessage => {
            CreateInteractionResponse::UpdateMessage(to_serenity_response_message(data))
        }
        InteractionResponseType::DeferredUpdateMessage => CreateInteractionResponse::Acknowledge,
        InteractionResponseType::ApplicationCommandAutocompleteResult => {
            let mut ac = serenity::builder::CreateAutocompleteResponse::new();
            for ch in data.choices {
                ac = ac.add_string_choice(ch.name, ch.value);
            }
            CreateInteractionResponse::Autocomplete(ac)
        }
        InteractionResponseType::Modal => {
            let rows: Vec<CreateActionRow> = data
                .components
                .into_iter()
                .filter_map(try_to_serenity_action_row)
                .collect();
            let modal = CreateModal::new(data.custom_id, data.title).components(rows);
            CreateInteractionResponse::Modal(modal)
        }
    }
}

pub fn to_serenity_command(def: &CommandDef) -> CreateCommand {
    let mut cmd = CreateCommand::new(&def.name);
    if def.kind == CommandKind::ChatInput {
        cmd = cmd.description(&def.description);
        for (loc, text) in &def.description_localizations {
            cmd = cmd.description_localized(loc, text);
        }
    }
    cmd = cmd.kind(match def.kind {
        CommandKind::ChatInput => SCommandType::ChatInput,
        CommandKind::User => SCommandType::User,
        CommandKind::Message => SCommandType::Message,
    });
    if let Some(perms) = def.default_member_permissions {
        cmd = cmd.default_member_permissions(SPermissions::from_bits_truncate(perms));
    }
    #[allow(deprecated)]
    if let Some(dm) = def.dm_permission {
        cmd = cmd.dm_permission(dm);
    }
    if let Some(ctxs) = &def.contexts {
        let mapped: Vec<InteractionContext> = ctxs
            .iter()
            .map(|c| match c {
                InteractionContextType::Guild => InteractionContext::Guild,
                InteractionContextType::BotDm => InteractionContext::BotDm,
                InteractionContextType::PrivateChannel => InteractionContext::PrivateChannel,
            })
            .collect();
        cmd = cmd.contexts(mapped);
    }
    if let Some(itxs) = &def.integration_types {
        let mapped: Vec<InstallationContext> = itxs
            .iter()
            .map(|c| match c {
                InstallationContextType::Guild => InstallationContext::Guild,
                InstallationContextType::User => InstallationContext::User,
            })
            .collect();
        cmd = cmd.integration_types(mapped);
    }
    if def.kind == CommandKind::ChatInput {
        for opt in &def.options {
            cmd = cmd.add_option(to_serenity_command_option(opt));
        }
    }
    cmd
}

fn to_serenity_command_option(opt: &CommandOptionDef) -> CreateCommandOption {
    let kind = match opt.kind {
        CommandOptionType::SubCommand => SOptionType::SubCommand,
        CommandOptionType::SubCommandGroup => SOptionType::SubCommandGroup,
        CommandOptionType::String => SOptionType::String,
        CommandOptionType::Integer => SOptionType::Integer,
        CommandOptionType::Boolean => SOptionType::Boolean,
        CommandOptionType::User => SOptionType::User,
        CommandOptionType::Channel => SOptionType::Channel,
        CommandOptionType::Number => SOptionType::Number,
        CommandOptionType::Attachment => SOptionType::Attachment,
    };
    let mut co = CreateCommandOption::new(kind, &opt.name, &opt.description)
        .required(opt.required)
        .set_autocomplete(opt.autocomplete);
    for (loc, text) in &opt.description_localizations {
        co = co.description_localized(loc, text);
    }
    for ch in &opt.choices {
        if ch.name_localizations.is_empty() {
            co = co.add_string_choice(&ch.name, &ch.value);
        } else {
            co = co.add_string_choice_localized(
                &ch.name,
                &ch.value,
                ch.name_localizations
                    .iter()
                    .map(|(loc, text)| (loc.as_str(), text.as_str())),
            );
        }
    }
    if !opt.channel_types.is_empty() {
        co = co.channel_types(
            opt.channel_types
                .iter()
                .copied()
                .map(to_serenity_channel_type)
                .collect(),
        );
    }
    if let Some(min) = opt.min_value {
        if let Ok(min_u) = u64::try_from(min) {
            co = co.min_int_value(min_u);
        }
    }
    if let Some(max) = opt.max_value {
        if let Ok(max_u) = u64::try_from(max) {
            co = co.max_int_value(max_u);
        }
    }
    for sub in &opt.options {
        co = co.add_sub_option(to_serenity_command_option(sub));
    }
    co
}

pub fn from_serenity_user(u: &SUser) -> User {
    User {
        id: u.id.get().to_string(),
        username: u.name.clone(),
        discriminator: u
            .discriminator
            .map(|d| format!("{:04}", d.get()))
            .unwrap_or_else(|| "0".to_string()),
        global_name: u.global_name.clone().unwrap_or_default(),
        avatar_url: u.face(),
        bot: u.bot,
    }
}

pub fn from_serenity_member(m: &SMember) -> Member {
    Member {
        guild_id: m.guild_id.get().to_string(),
        user: Some(from_serenity_user(&m.user)),
        nick: m.nick.clone().unwrap_or_default(),
        roles: m.roles.iter().map(|r| r.get().to_string()).collect(),
        permissions: m.permissions.map(|p| p.bits()).unwrap_or(0),
    }
}

fn from_serenity_command_options(opts: &[CommandDataOption]) -> Vec<CommandOption> {
    opts.iter()
        .filter_map(|o| {
            let value = match &o.value {
                CommandDataOptionValue::String(s) => CommandOptionValue::String(s.clone()),
                CommandDataOptionValue::Integer(i) => CommandOptionValue::Integer(*i),
                CommandDataOptionValue::Boolean(b) => CommandOptionValue::Boolean(*b),
                CommandDataOptionValue::User(u) => CommandOptionValue::User(u.get().to_string()),
                CommandDataOptionValue::Channel(c) => {
                    CommandOptionValue::Channel(c.get().to_string())
                }
                CommandDataOptionValue::Role(r) => CommandOptionValue::String(r.get().to_string()),
                CommandDataOptionValue::Mentionable(m) => {
                    CommandOptionValue::String(m.get().to_string())
                }
                CommandDataOptionValue::Attachment(a) => {
                    CommandOptionValue::String(a.get().to_string())
                }
                CommandDataOptionValue::Number(n) => CommandOptionValue::String(n.to_string()),
                CommandDataOptionValue::Autocomplete { value, .. } => {
                    CommandOptionValue::String(value.clone())
                }
                CommandDataOptionValue::SubCommand(sub) => {
                    CommandOptionValue::SubCommand(from_serenity_command_options(sub))
                }
                CommandDataOptionValue::SubCommandGroup(sub) => {
                    CommandOptionValue::SubCommandGroup(from_serenity_command_options(sub))
                }
                _ => return None,
            };
            Some(CommandOption {
                name: o.name.clone(),
                value,
            })
        })
        .collect()
}

fn from_serenity_message_components(msg: &SMessage) -> Message {
    let components = msg
        .components
        .iter()
        .map(|row| ActionRow {
            components: row
                .components
                .iter()
                .filter_map(|c| match c {
                    ActionRowComponent::Button(b) => {
                        let (custom_id, style, url) = match &b.data {
                            ButtonKind::NonLink { custom_id, style } => {
                                let mapped = match style {
                                    SButtonStyle::Primary => ButtonStyle::Primary,
                                    SButtonStyle::Secondary => ButtonStyle::Secondary,
                                    SButtonStyle::Success => ButtonStyle::Success,
                                    SButtonStyle::Danger => ButtonStyle::Danger,
                                    _ => ButtonStyle::Primary,
                                };
                                (custom_id.clone(), mapped, None)
                            }
                            ButtonKind::Link { url } => {
                                (String::new(), ButtonStyle::Link, Some(url.clone()))
                            }
                            _ => (String::new(), ButtonStyle::Secondary, None),
                        };
                        Some(Component::Button {
                            custom_id,
                            label: b.label.clone().unwrap_or_default(),
                            style,
                            disabled: b.disabled,
                            url,
                        })
                    }
                    _ => None,
                })
                .collect(),
        })
        .collect();

    Message {
        id: msg.id.get().to_string(),
        channel_id: msg.channel_id.get().to_string(),
        content: msg.content.clone(),
        embeds: Vec::new(),
        components,
    }
}

pub fn from_serenity_interaction(i: &SInteraction) -> Option<Interaction> {
    match i {
        SInteraction::Command(cmd) => {
            let resolved_users = cmd
                .data
                .resolved
                .users
                .iter()
                .map(|(uid, u)| {
                    (
                        uid.get().to_string(),
                        ResolvedUser {
                            id: uid.get().to_string(),
                            username: u.name.clone(),
                            global_name: u.global_name.clone().unwrap_or_default(),
                            avatar_url: u.face(),
                            bot: u.bot,
                        },
                    )
                })
                .collect();
            let resolved_attachments = cmd
                .data
                .resolved
                .attachments
                .iter()
                .map(|(aid, a)| {
                    (
                        aid.get().to_string(),
                        AttachmentInfo {
                            id: aid.get().to_string(),
                            filename: a.filename.clone(),
                            url: a.url.clone(),
                            content_type: a.content_type.clone(),
                            size: u64::from(a.size),
                        },
                    )
                })
                .collect();
            let resolved_messages = cmd
                .data
                .resolved
                .messages
                .iter()
                .map(|(mid, m)| {
                    (
                        mid.get().to_string(),
                        ChannelMessageInfo {
                            id: mid.get().to_string(),
                            channel_id: m.channel_id.get().to_string(),
                            author_id: m.author.id.get().to_string(),
                            author_username: m.author.name.clone(),
                            author_global_name: m.author.global_name.clone().unwrap_or_default(),
                            author_avatar_url: m.author.face(),
                            author_is_bot: m.author.bot,
                            content: m.content.clone(),
                            attachment_urls: m.attachments.iter().map(|a| a.url.clone()).collect(),
                            timestamp: ts_to_chrono(m.timestamp),
                        },
                    )
                })
                .collect();
            Some(Interaction {
                id: cmd.id.get().to_string(),
                token: cmd.token.clone(),
                kind: InteractionType::ApplicationCommand,
                guild_id: cmd
                    .guild_id
                    .map(|g| g.get().to_string())
                    .unwrap_or_default(),
                channel_id: cmd.channel_id.get().to_string(),
                locale: cmd.locale.clone(),
                member: cmd.member.as_deref().map(from_serenity_member),
                user: Some(from_serenity_user(&cmd.user)),
                message: None,
                data: InteractionData::ApplicationCommand(ApplicationCommandData {
                    id: cmd.data.id.get().to_string(),
                    name: cmd.data.name.clone(),
                    target_id: cmd.data.target_id.map(|t| t.get().to_string()),
                    options: from_serenity_command_options(&cmd.data.options),
                    resolved_users,
                    resolved_attachments,
                    resolved_messages,
                }),
            })
        }
        SInteraction::Autocomplete(cmd) => Some(Interaction {
            id: cmd.id.get().to_string(),
            token: cmd.token.clone(),
            kind: InteractionType::Autocomplete,
            guild_id: cmd
                .guild_id
                .map(|g| g.get().to_string())
                .unwrap_or_default(),
            channel_id: cmd.channel_id.get().to_string(),
            locale: cmd.locale.clone(),
            member: cmd.member.as_deref().map(from_serenity_member),
            user: Some(from_serenity_user(&cmd.user)),
            message: None,
            data: InteractionData::Autocomplete(ApplicationCommandData {
                id: cmd.data.id.get().to_string(),
                name: cmd.data.name.clone(),
                options: from_serenity_command_options(&cmd.data.options),
                ..Default::default()
            }),
        }),
        SInteraction::Component(comp) => {
            let (component_type, values) = match &comp.data.kind {
                ComponentInteractionDataKind::Button => (2, Vec::new()),
                ComponentInteractionDataKind::StringSelect { values } => (3, values.clone()),
                ComponentInteractionDataKind::UserSelect { values } => {
                    (5, values.iter().map(|v| v.get().to_string()).collect())
                }
                ComponentInteractionDataKind::RoleSelect { values } => {
                    (6, values.iter().map(|v| v.get().to_string()).collect())
                }
                ComponentInteractionDataKind::MentionableSelect { values } => {
                    (7, values.iter().map(|v| v.get().to_string()).collect())
                }
                ComponentInteractionDataKind::ChannelSelect { values } => {
                    (8, values.iter().map(|v| v.get().to_string()).collect())
                }
                ComponentInteractionDataKind::Unknown(v) => (*v, Vec::new()),
            };
            Some(Interaction {
                id: comp.id.get().to_string(),
                token: comp.token.clone(),
                kind: InteractionType::MessageComponent,
                guild_id: comp
                    .guild_id
                    .map(|g| g.get().to_string())
                    .unwrap_or_default(),
                channel_id: comp.channel_id.get().to_string(),
                locale: comp.locale.clone(),
                member: comp.member.as_ref().map(from_serenity_member),
                user: Some(from_serenity_user(&comp.user)),
                message: Some(from_serenity_message_components(&comp.message)),
                data: InteractionData::MessageComponent(MessageComponentData {
                    custom_id: comp.data.custom_id.clone(),
                    component_type,
                    values,
                }),
            })
        }
        SInteraction::Modal(modal) => {
            let components = modal
                .data
                .components
                .iter()
                .map(|row| {
                    row.components
                        .iter()
                        .filter_map(|c| match c {
                            ActionRowComponent::InputText(ti) => Some(ModalInputValue {
                                custom_id: ti.custom_id.clone(),
                                value: ti.value.clone().unwrap_or_default(),
                            }),
                            _ => None,
                        })
                        .collect()
                })
                .collect();
            Some(Interaction {
                id: modal.id.get().to_string(),
                token: modal.token.clone(),
                kind: InteractionType::ModalSubmit,
                guild_id: modal
                    .guild_id
                    .map(|g| g.get().to_string())
                    .unwrap_or_default(),
                channel_id: modal.channel_id.get().to_string(),
                locale: modal.locale.clone(),
                member: modal.member.as_ref().map(from_serenity_member),
                user: Some(from_serenity_user(&modal.user)),
                message: modal
                    .message
                    .as_deref()
                    .map(from_serenity_message_components),
                data: InteractionData::ModalSubmit(ModalSubmitData {
                    custom_id: modal.data.custom_id.clone(),
                    components,
                }),
            })
        }
        SInteraction::Ping(_) | _ => None,
    }
}

pub struct SerenityEventHandler {
    pub router: Arc<Router>,
    pub log_svc: Arc<LoggingService>,
    pub bot_name: String,
    pub adapter: Arc<RwLock<Option<Arc<SerenityAdapter>>>>,
    pub default_retry_after_ms: u64,
}

impl SerenityEventHandler {
    pub fn new(
        router: Arc<Router>,
        log_svc: Arc<LoggingService>,
        bot_name: String,
        adapter: Arc<RwLock<Option<Arc<SerenityAdapter>>>>,
    ) -> Self {
        Self {
            router,
            log_svc,
            bot_name,
            adapter,
            default_retry_after_ms: DEFAULT_RETRY_AFTER_MS,
        }
    }

    pub fn with_default_retry_after_ms(mut self, ms: u64) -> Self {
        self.default_retry_after_ms = ms.max(1);
        self
    }

    fn client(&self, ctx: &Context) -> Arc<dyn DiscordClient> {
        {
            let guard = self.adapter.read().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = guard.as_ref() {
                return existing.clone();
            }
        }
        let created = Arc::new(
            SerenityAdapter::new(ctx.cache.clone(), ctx.http.clone())
                .with_default_retry_after_ms(self.default_retry_after_ms),
        );
        let mut guard = self.adapter.write().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = guard.as_ref() {
            return existing.clone();
        }
        *guard = Some(created.clone());
        created
    }
}

fn find_guild_id_for_channel(cache: &Cache, channel_id: ChannelId) -> String {
    for gid in cache.guilds() {
        if let Some(g) = cache.guild(gid) {
            if g.channels.contains_key(&channel_id) || g.threads.iter().any(|t| t.id == channel_id)
            {
                return gid.get().to_string();
            }
        }
    }
    String::new()
}

#[async_trait]
impl EventHandler for SerenityEventHandler {
    async fn ready(&self, ctx: Context, data_about_bot: Ready) {
        let bot_user_id = data_about_bot.user.id.get().to_string();
        {
            let guard = self.adapter.read().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = guard.as_ref() {
                existing.set_bot_user_id(bot_user_id.clone());
            }
        }

        let cmds: Vec<CreateCommand> = self
            .router
            .commands()
            .iter()
            .map(to_serenity_command)
            .collect();
        if let Err(err) = Command::set_global_commands(&ctx.http, cmds).await {
            error!(error = %err, "failed to bulk overwrite global commands");
        }

        ctx.set_activity(Some(ActivityData::playing(&self.bot_name)));
        info!(
            bot_name = %self.bot_name,
            bot_user_id = %bot_user_id,
            "bot is running"
        );
    }

    async fn resume(&self, _ctx: Context, _event: ResumedEvent) {
        info!("discord gateway session resumed");
    }

    async fn interaction_create(&self, ctx: Context, interaction: SInteraction) {
        let Some(mapped) = from_serenity_interaction(&interaction) else {
            return;
        };
        let client = self.client(&ctx);
        // Dual dispatch: command/component router AND slash command audit log.
        tokio::join!(
            self.router
                .handle_interaction(client.clone(), mapped.clone()),
            self.log_svc.on_interaction_create(&client, &mapped),
        );
    }

    async fn guild_member_addition(&self, ctx: Context, new_member: SMember) {
        let client = self.client(&ctx);
        let add_event = GuildMemberAdd {
            guild_id: new_member.guild_id.get().to_string(),
            member: from_serenity_member(&new_member),
        };
        // Dual dispatch: onboarding welcome/autorole AND member_join log.
        self.router
            .handle_member_add(client.clone(), add_event)
            .await;

        let tag = new_member
            .user
            .primary_guild
            .as_ref()
            .map(serenity_bridge::server_tag_from_primary_guild);
        let log_ev = log_types::GuildMemberAddEvent {
            member: serenity_bridge::from_member(&new_member),
        };
        self.log_svc
            .on_guild_member_add(&client, &log_ev, tag.as_ref())
            .await;
    }

    async fn guild_member_removal(
        &self,
        ctx: Context,
        guild_id: GuildId,
        user: SUser,
        member_data_if_available: Option<SMember>,
    ) {
        let client = self.client(&ctx);
        let gid_str = guild_id.get().to_string();
        let roles = member_data_if_available
            .map(|m| m.roles.iter().map(|r| r.get().to_string()).collect())
            .unwrap_or_default();
        self.log_svc
            .on_guild_member_remove(
                &client,
                &log_types::GuildMemberRemoveEvent {
                    guild_id: gid_str.clone(),
                    user: serenity_bridge::from_user(&user),
                    roles,
                },
            )
            .await;
        self.router
            .handle_member_remove(
                client,
                GuildMemberRemoveEvent {
                    guild_id: gid_str,
                    user: from_serenity_user(&user),
                },
            )
            .await;
    }

    async fn guild_member_update(
        &self,
        ctx: Context,
        old_if_available: Option<SMember>,
        new: Option<SMember>,
        event: SGuildMemberUpdateEvent,
    ) {
        let client = self.client(&ctx);
        serenity_bridge::dispatch_guild_member_update(
            &self.log_svc,
            &client,
            old_if_available.as_ref(),
            new.as_ref(),
            &event,
        )
        .await;
    }

    async fn guild_members_chunk(&self, _ctx: Context, chunk: SGuildMembersChunkEvent) {
        serenity_bridge::dispatch_guild_members_chunk(&self.log_svc, &chunk).await;
    }

    async fn user_update(&self, ctx: Context, _old_data: Option<CurrentUser>, new: CurrentUser) {
        let client = self.client(&ctx);
        let tag = new
            .primary_guild
            .as_ref()
            .map(serenity_bridge::server_tag_from_primary_guild)
            .unwrap_or_default();
        self.log_svc
            .on_user_update(
                &client,
                &log_types::UserUpdateEvent {
                    user: serenity_bridge::from_user(&new),
                },
                Some(&tag),
            )
            .await;
    }

    async fn presence_update(&self, ctx: Context, new_data: Presence) {
        let client = self.client(&ctx);
        let (ev, patch) = serenity_bridge::from_presence(&new_data);
        self.log_svc
            .on_presence_update_with_profile(&client, &ev, Some(&patch))
            .await;
    }

    async fn typing_start(&self, ctx: Context, event: STypingStartEvent) {
        let client = self.client(&ctx);
        serenity_bridge::dispatch_typing_start(&self.log_svc, &client, &event).await;
    }

    async fn voice_state_update(&self, ctx: Context, old: Option<VoiceState>, new: VoiceState) {
        let client = self.client(&ctx);
        let ev = serenity_bridge::from_voice_state(&new, old.as_ref());
        self.log_svc.on_voice_state_update(&client, &ev).await;

        let guild_id = new
            .guild_id
            .or_else(|| old.as_ref().and_then(|s| s.guild_id));
        let Some(gid) = guild_id else {
            return;
        };
        let member = new.member.clone().or_else(|| {
            ctx.cache
                .guild(gid)
                .and_then(|g| g.members.get(&new.user_id).cloned())
        });
        let (username, display_name, is_bot) = if let Some(ref m) = member {
            let disp = m
                .nick
                .clone()
                .or_else(|| m.user.global_name.clone())
                .unwrap_or_else(|| m.user.name.clone());
            (m.user.name.clone(), disp, m.user.bot)
        } else if let Some(u) = ctx.cache.user(new.user_id) {
            let disp = u.global_name.clone().unwrap_or_else(|| u.name.clone());
            (u.name.clone(), disp, u.bot)
        } else {
            (String::new(), String::new(), false)
        };
        let router_ev = VoiceStateUpdateEvent {
            guild_id: gid.get().to_string(),
            user_id: new.user_id.get().to_string(),
            username,
            display_name,
            old_channel_id: old.and_then(|s| s.channel_id).map(|c| c.get().to_string()),
            new_channel_id: new.channel_id.map(|c| c.get().to_string()),
            is_bot,
        };
        self.router
            .handle_voice_state_update(client, router_ev)
            .await;
    }

    async fn stage_instance_create(&self, ctx: Context, stage_instance: StageInstance) {
        let client = self.client(&ctx);
        let ev = serenity_bridge::from_stage_instance(&stage_instance);
        self.log_svc.on_stage_instance_create(&client, &ev).await;
    }

    async fn stage_instance_update(&self, ctx: Context, stage_instance: StageInstance) {
        let client = self.client(&ctx);
        let ev = serenity_bridge::from_stage_instance(&stage_instance);
        self.log_svc.on_stage_instance_update(&client, &ev).await;
    }

    async fn stage_instance_delete(&self, ctx: Context, stage_instance: StageInstance) {
        let client = self.client(&ctx);
        let ev = serenity_bridge::from_stage_instance(&stage_instance);
        self.log_svc.on_stage_instance_delete(&client, &ev).await;
    }

    async fn guild_ban_addition(&self, ctx: Context, guild_id: GuildId, banned_user: SUser) {
        let client = self.client(&ctx);
        let gid_str = guild_id.get().to_string();
        self.log_svc
            .on_guild_ban_add(
                &client,
                &log_types::GuildBanEvent {
                    guild_id: gid_str.clone(),
                    user: serenity_bridge::from_user(&banned_user),
                },
            )
            .await;
        self.router
            .handle_guild_ban_add(
                client,
                GuildBanAddEvent {
                    guild_id: gid_str,
                    user: from_serenity_user(&banned_user),
                },
            )
            .await;
    }

    async fn guild_ban_removal(&self, ctx: Context, guild_id: GuildId, unbanned_user: SUser) {
        let client = self.client(&ctx);
        self.log_svc
            .on_guild_ban_remove(
                &client,
                &log_types::GuildBanEvent {
                    guild_id: guild_id.get().to_string(),
                    user: serenity_bridge::from_user(&unbanned_user),
                },
            )
            .await;
    }

    async fn message(&self, ctx: Context, new_message: SMessage) {
        let client = self.client(&ctx);
        let msg = serenity_bridge::from_message(&new_message);
        self.log_svc
            .on_message_create(&client, &log_types::MessageCreateEvent { message: msg })
            .await;

        if let Some(gid) = new_message.guild_id {
            let member_roles: Vec<String> = new_message
                .member
                .as_ref()
                .map(|m| m.roles.iter().map(|r| r.get().to_string()).collect())
                .or_else(|| {
                    ctx.cache.guild(gid).and_then(|g| {
                        g.members
                            .get(&new_message.author.id)
                            .map(|m| m.roles.iter().map(|r| r.get().to_string()).collect())
                    })
                })
                .unwrap_or_default();

            let ev = GuildMessageEvent {
                id: new_message.id.get().to_string(),
                guild_id: gid.get().to_string(),
                channel_id: new_message.channel_id.get().to_string(),
                author_id: new_message.author.id.get().to_string(),
                author_username: new_message.author.name.clone(),
                author_bot: new_message.author.bot,
                webhook_id: new_message.webhook_id.map(|w| w.get().to_string()),
                member_roles,
                content: new_message.content.clone(),
                attachments: new_message
                    .attachments
                    .iter()
                    .map(|a| AttachmentInfo {
                        id: a.id.get().to_string(),
                        filename: a.filename.clone(),
                        url: a.url.clone(),
                        content_type: a.content_type.clone(),
                        size: u64::from(a.size),
                    })
                    .collect(),
                mention_everyone: new_message.mention_everyone,
                created_at: ts_to_chrono(new_message.timestamp),
            };
            self.router.handle_message_create(client, ev).await;
        }
    }

    async fn message_update(
        &self,
        ctx: Context,
        _old_if_available: Option<SMessage>,
        new: Option<SMessage>,
        event: SMessageUpdateEvent,
    ) {
        let client = self.client(&ctx);
        let msg = match new.as_ref() {
            Some(m) => serenity_bridge::from_message(m),
            None => serenity_bridge::from_message_update(&event),
        };
        self.log_svc
            .on_message_update(&client, &log_types::MessageUpdateEvent { message: msg })
            .await;

        let guild_id = event
            .guild_id
            .or_else(|| new.as_ref().and_then(|m| m.guild_id));
        if let Some(gid) = guild_id {
            let author = new.as_ref().map(|m| &m.author).or(event.author.as_ref());
            let author_id = author.map(|u| u.id);
            let member_roles: Vec<String> = new
                .as_ref()
                .and_then(|m| m.member.as_ref())
                .map(|m| m.roles.iter().map(|r| r.get().to_string()).collect())
                .or_else(|| {
                    author_id.and_then(|uid| {
                        ctx.cache.guild(gid).and_then(|g| {
                            g.members
                                .get(&uid)
                                .map(|m| m.roles.iter().map(|r| r.get().to_string()).collect())
                        })
                    })
                })
                .unwrap_or_default();

            let ev = GuildMessageUpdateEvent {
                id: event.id.get().to_string(),
                guild_id: gid.get().to_string(),
                channel_id: event.channel_id.get().to_string(),
                author_id: author_id.map(|u| u.get().to_string()).unwrap_or_default(),
                author_bot: author.is_some_and(|u| u.bot),
                webhook_id: new
                    .as_ref()
                    .and_then(|m| m.webhook_id.map(|w| w.get().to_string())),
                member_roles,
                content: new
                    .as_ref()
                    .map(|m| m.content.clone())
                    .or_else(|| event.content.clone()),
                attachments: new
                    .as_ref()
                    .map(|m| {
                        m.attachments
                            .iter()
                            .map(|a| AttachmentInfo {
                                id: a.id.get().to_string(),
                                filename: a.filename.clone(),
                                url: a.url.clone(),
                                content_type: a.content_type.clone(),
                                size: u64::from(a.size),
                            })
                            .collect()
                    })
                    .or_else(|| {
                        event.attachments.as_ref().map(|atts| {
                            atts.iter()
                                .map(|a| AttachmentInfo {
                                    id: a.id.get().to_string(),
                                    filename: a.filename.clone(),
                                    url: a.url.clone(),
                                    content_type: a.content_type.clone(),
                                    size: u64::from(a.size),
                                })
                                .collect()
                        })
                    }),
                mention_everyone: new
                    .as_ref()
                    .map(|m| m.mention_everyone)
                    .or(event.mention_everyone)
                    .unwrap_or(false),
            };
            self.router.handle_message_update(client, ev).await;
        }
    }

    async fn message_delete(
        &self,
        ctx: Context,
        channel_id: ChannelId,
        deleted_message_id: MessageId,
        guild_id: Option<GuildId>,
    ) {
        let client = self.client(&ctx);
        let gid = guild_id
            .map(|g| g.get().to_string())
            .unwrap_or_else(|| find_guild_id_for_channel(&ctx.cache, channel_id));
        self.log_svc
            .on_message_delete(
                &client,
                &log_types::MessageDeleteEvent {
                    id: deleted_message_id.get().to_string(),
                    guild_id: gid,
                    channel_id: channel_id.get().to_string(),
                    before_delete: None,
                },
            )
            .await;
    }

    async fn message_delete_bulk(
        &self,
        ctx: Context,
        channel_id: ChannelId,
        multiple_deleted_messages_ids: Vec<MessageId>,
        guild_id: Option<GuildId>,
    ) {
        let client = self.client(&ctx);
        let gid = guild_id
            .map(|g| g.get().to_string())
            .unwrap_or_else(|| find_guild_id_for_channel(&ctx.cache, channel_id));
        self.log_svc
            .on_message_delete_bulk(
                &client,
                &log_types::MessageDeleteBulkEvent {
                    guild_id: gid,
                    channel_id: channel_id.get().to_string(),
                    messages: multiple_deleted_messages_ids
                        .iter()
                        .map(|m| m.get().to_string())
                        .collect(),
                },
            )
            .await;
    }

    async fn reaction_add(&self, ctx: Context, add_reaction: Reaction) {
        let client = self.client(&ctx);
        serenity_bridge::dispatch_reaction_add(&self.log_svc, &client, &add_reaction).await;
    }

    async fn reaction_remove(&self, ctx: Context, removed_reaction: Reaction) {
        let client = self.client(&ctx);
        serenity_bridge::dispatch_reaction_remove(&self.log_svc, &client, &removed_reaction).await;
    }

    async fn reaction_remove_all(
        &self,
        ctx: Context,
        channel_id: ChannelId,
        removed_from_message_id: MessageId,
    ) {
        let client = self.client(&ctx);
        let gid = find_guild_id_for_channel(&ctx.cache, channel_id);
        self.log_svc
            .on_message_reaction_remove_all(
                &client,
                &log_types::MessageReactionRemoveAllEvent {
                    guild_id: gid,
                    channel_id: channel_id.get().to_string(),
                    message_id: removed_from_message_id.get().to_string(),
                },
            )
            .await;
    }

    async fn reaction_remove_emoji(&self, ctx: Context, removed_reactions: Reaction) {
        let client = self.client(&ctx);
        serenity_bridge::dispatch_reaction_remove_emoji(&self.log_svc, &client, &removed_reactions)
            .await;
    }

    async fn channel_pins_update(&self, ctx: Context, pin: SChannelPinsUpdateEvent) {
        let client = self.client(&ctx);
        serenity_bridge::dispatch_channel_pins_update(&self.log_svc, &client, &pin).await;
    }

    async fn poll_vote_add(&self, ctx: Context, event: SMessagePollVoteAddEvent) {
        let client = self.client(&ctx);
        serenity_bridge::dispatch_poll_vote_add(&self.log_svc, &client, &event).await;
    }

    async fn poll_vote_remove(&self, ctx: Context, event: SMessagePollVoteRemoveEvent) {
        let client = self.client(&ctx);
        serenity_bridge::dispatch_poll_vote_remove(&self.log_svc, &client, &event).await;
    }

    async fn guild_create(&self, _ctx: Context, guild: Guild, _is_new: Option<bool>) {
        let (ev, tags) = serenity_bridge::from_guild(&guild);
        self.log_svc.on_guild_create(&ev, Some(&tags)).await;
    }

    async fn guild_delete(
        &self,
        _ctx: Context,
        incomplete: UnavailableGuild,
        _full: Option<Guild>,
    ) {
        self.log_svc
            .on_guild_delete(&incomplete.id.get().to_string(), incomplete.unavailable)
            .await;
    }

    async fn guild_update(
        &self,
        ctx: Context,
        _old_data_if_available: Option<Guild>,
        new_data: PartialGuild,
    ) {
        let client = self.client(&ctx);
        let ev = serenity_bridge::from_partial_guild(&new_data);
        self.log_svc.on_guild_update(&client, &ev).await;
    }

    async fn channel_create(&self, ctx: Context, channel: GuildChannel) {
        let client = self.client(&ctx);
        let ev = serenity_bridge::from_guild_channel(&channel);
        self.log_svc.on_channel_create(&client, &ev).await;
        self.router
            .handle_channel_create(
                client,
                ChannelCreateEvent {
                    guild_id: channel.guild_id.get().to_string(),
                    channel_id: channel.id.get().to_string(),
                    kind: from_serenity_channel_type(channel.kind),
                    name: channel.name.clone(),
                },
            )
            .await;
    }

    async fn channel_update(&self, ctx: Context, old: Option<GuildChannel>, new: GuildChannel) {
        let client = self.client(&ctx);
        let ev = log_types::ChannelUpdateEvent {
            channel: serenity_bridge::from_guild_channel(&new),
            before_update: old.as_ref().map(serenity_bridge::from_guild_channel),
        };
        self.log_svc.on_channel_update(&client, &ev).await;
    }

    async fn channel_delete(
        &self,
        ctx: Context,
        channel: GuildChannel,
        _messages: Option<Vec<SMessage>>,
    ) {
        let client = self.client(&ctx);
        let ev = serenity_bridge::from_guild_channel(&channel);
        self.log_svc.on_channel_delete(&client, &ev).await;
        self.router
            .handle_channel_delete(
                client,
                ChannelDeleteEvent {
                    guild_id: channel.guild_id.get().to_string(),
                    channel_id: channel.id.get().to_string(),
                    kind: from_serenity_channel_type(channel.kind),
                    name: channel.name.clone(),
                },
            )
            .await;
    }

    async fn thread_create(&self, ctx: Context, thread: GuildChannel) {
        let client = self.client(&ctx);
        let ev = serenity_bridge::from_guild_channel(&thread);
        self.log_svc.on_thread_create(&client, &ev).await;
    }

    async fn thread_update(&self, ctx: Context, old: Option<GuildChannel>, new: GuildChannel) {
        let client = self.client(&ctx);
        let ev = log_types::ThreadUpdateEvent {
            channel: serenity_bridge::from_guild_channel(&new),
            before_update: old.as_ref().map(serenity_bridge::from_guild_channel),
        };
        self.log_svc.on_thread_update(&client, &ev).await;
    }

    async fn thread_delete(
        &self,
        ctx: Context,
        thread: PartialGuildChannel,
        full_thread_data: Option<GuildChannel>,
    ) {
        let client = self.client(&ctx);
        let ev = full_thread_data
            .as_ref()
            .map(serenity_bridge::from_guild_channel)
            .unwrap_or_else(|| serenity_bridge::from_partial_guild_channel(&thread));
        self.log_svc.on_thread_delete(&client, &ev).await;
    }

    async fn thread_list_sync(&self, _ctx: Context, thread_list_sync: SThreadListSyncEvent) {
        serenity_bridge::dispatch_thread_list_sync(&self.log_svc, &thread_list_sync).await;
    }

    async fn thread_members_update(
        &self,
        ctx: Context,
        thread_members_update: SThreadMembersUpdateEvent,
    ) {
        let client = self.client(&ctx);
        serenity_bridge::dispatch_thread_members_update(
            &self.log_svc,
            &client,
            &thread_members_update,
        )
        .await;
    }

    async fn thread_member_update(&self, ctx: Context, thread_member: ThreadMember) {
        let client = self.client(&ctx);
        serenity_bridge::dispatch_thread_member_update(&self.log_svc, &client, &thread_member)
            .await;
    }

    async fn guild_role_create(&self, ctx: Context, new: Role) {
        let client = self.client(&ctx);
        self.log_svc
            .on_guild_role_create(
                &client,
                &log_types::GuildRoleEvent {
                    guild_id: new.guild_id.get().to_string(),
                    role: serenity_bridge::from_role(&new),
                },
            )
            .await;
    }

    async fn guild_role_update(
        &self,
        ctx: Context,
        _old_data_if_available: Option<Role>,
        new: Role,
    ) {
        let client = self.client(&ctx);
        self.log_svc
            .on_guild_role_update(
                &client,
                &log_types::GuildRoleEvent {
                    guild_id: new.guild_id.get().to_string(),
                    role: serenity_bridge::from_role(&new),
                },
            )
            .await;
    }

    async fn guild_role_delete(
        &self,
        ctx: Context,
        guild_id: GuildId,
        removed_role_id: RoleId,
        _removed_role_data_if_available: Option<Role>,
    ) {
        let client = self.client(&ctx);
        let gid_str = guild_id.get().to_string();
        let rid_str = removed_role_id.get().to_string();
        self.log_svc
            .on_guild_role_delete(
                &client,
                &log_types::GuildRoleDeleteEvent {
                    guild_id: gid_str.clone(),
                    role_id: rid_str.clone(),
                },
            )
            .await;
        self.router
            .handle_role_delete(
                client,
                RoleDeleteEvent {
                    guild_id: gid_str,
                    role_id: rid_str,
                },
            )
            .await;
    }

    async fn invite_create(&self, ctx: Context, data: SInviteCreateEvent) {
        let client = self.client(&ctx);
        serenity_bridge::dispatch_invite_create(&self.log_svc, &client, &data).await;
    }

    async fn invite_delete(&self, ctx: Context, data: SInviteDeleteEvent) {
        let client = self.client(&ctx);
        serenity_bridge::dispatch_invite_delete(&self.log_svc, &client, &data).await;
    }

    async fn guild_emojis_update(
        &self,
        ctx: Context,
        guild_id: GuildId,
        current_state: HashMap<EmojiId, Emoji>,
    ) {
        let client = self.client(&ctx);
        self.log_svc
            .on_guild_emojis_update(
                &client,
                &log_types::GuildEmojisUpdateEvent {
                    guild_id: guild_id.get().to_string(),
                    emojis: current_state
                        .values()
                        .map(serenity_bridge::from_emoji)
                        .collect(),
                },
            )
            .await;
    }

    async fn guild_stickers_update(
        &self,
        ctx: Context,
        guild_id: GuildId,
        current_state: HashMap<StickerId, Sticker>,
    ) {
        let client = self.client(&ctx);
        self.log_svc
            .on_guild_stickers_update(
                &client,
                &log_types::GuildStickersUpdateEvent {
                    guild_id: guild_id.get().to_string(),
                    stickers: current_state
                        .values()
                        .map(serenity_bridge::from_sticker)
                        .collect(),
                },
            )
            .await;
    }

    async fn guild_scheduled_event_create(&self, ctx: Context, event: ScheduledEvent) {
        let client = self.client(&ctx);
        let ev = serenity_bridge::from_scheduled_event(&event);
        self.log_svc
            .on_guild_scheduled_event_create(&client, &ev)
            .await;
    }

    async fn guild_scheduled_event_update(&self, ctx: Context, event: ScheduledEvent) {
        let client = self.client(&ctx);
        let ev = serenity_bridge::from_scheduled_event(&event);
        self.log_svc
            .on_guild_scheduled_event_update(&client, &ev)
            .await;
    }

    async fn guild_scheduled_event_delete(&self, ctx: Context, event: ScheduledEvent) {
        let client = self.client(&ctx);
        let ev = serenity_bridge::from_scheduled_event(&event);
        self.log_svc
            .on_guild_scheduled_event_delete(&client, &ev)
            .await;
    }

    async fn guild_scheduled_event_user_add(
        &self,
        ctx: Context,
        subscribed: GuildScheduledEventUserAddEvent,
    ) {
        let client = self.client(&ctx);
        serenity_bridge::dispatch_scheduled_event_user_add(&self.log_svc, &client, &subscribed)
            .await;
    }

    async fn guild_scheduled_event_user_remove(
        &self,
        ctx: Context,
        unsubscribed: GuildScheduledEventUserRemoveEvent,
    ) {
        let client = self.client(&ctx);
        serenity_bridge::dispatch_scheduled_event_user_remove(
            &self.log_svc,
            &client,
            &unsubscribed,
        )
        .await;
    }

    async fn auto_moderation_rule_create(&self, ctx: Context, rule: SAutoModRule) {
        let client = self.client(&ctx);
        let ev = serenity_bridge::from_automod_rule(&rule);
        self.log_svc.on_automod_rule_create(&client, &ev).await;
    }

    async fn auto_moderation_rule_update(&self, ctx: Context, rule: SAutoModRule) {
        let client = self.client(&ctx);
        let ev = serenity_bridge::from_automod_rule(&rule);
        self.log_svc.on_automod_rule_update(&client, &ev).await;
    }

    async fn auto_moderation_rule_delete(&self, ctx: Context, rule: SAutoModRule) {
        let client = self.client(&ctx);
        let ev = serenity_bridge::from_automod_rule(&rule);
        self.log_svc.on_automod_rule_delete(&client, &ev).await;
    }

    async fn auto_moderation_action_execution(&self, ctx: Context, execution: ActionExecution) {
        let client = self.client(&ctx);
        let ev = serenity_bridge::from_automod_action(&execution);
        self.log_svc.on_automod_action_execution(&client, &ev).await;
    }

    async fn webhook_update(
        &self,
        ctx: Context,
        guild_id: GuildId,
        belongs_to_channel_id: ChannelId,
    ) {
        let client = self.client(&ctx);
        let gid_str = guild_id.get().to_string();
        let cid_str = belongs_to_channel_id.get().to_string();
        self.log_svc
            .on_webhooks_update(
                &client,
                &log_types::WebhooksUpdateEvent {
                    guild_id: gid_str.clone(),
                    channel_id: cid_str.clone(),
                },
            )
            .await;
        self.router
            .handle_webhook_update(
                client,
                WebhookUpdateEvent {
                    guild_id: gid_str,
                    channel_id: cid_str,
                },
            )
            .await;
    }

    async fn guild_integrations_update(&self, ctx: Context, guild_id: GuildId) {
        let client = self.client(&ctx);
        self.log_svc
            .on_guild_integrations_update(
                &client,
                &log_types::GuildIntegrationsUpdateEvent {
                    guild_id: guild_id.get().to_string(),
                },
            )
            .await;
    }

    async fn integration_create(&self, ctx: Context, integration: Integration) {
        let client = self.client(&ctx);
        serenity_bridge::dispatch_integration_create(&self.log_svc, &client, &integration).await;
    }

    async fn integration_update(&self, ctx: Context, integration: Integration) {
        let client = self.client(&ctx);
        serenity_bridge::dispatch_integration_update(&self.log_svc, &client, &integration).await;
    }

    async fn integration_delete(
        &self,
        ctx: Context,
        integration_id: IntegrationId,
        guild_id: GuildId,
        application_id: Option<serenity::all::ApplicationId>,
    ) {
        let client = self.client(&ctx);
        self.log_svc
            .on_integration_delete(
                &client,
                &log_types::IntegrationDeleteEvent {
                    guild_id: guild_id.get().to_string(),
                    id: integration_id.get().to_string(),
                    application_id: application_id
                        .map(|a| a.get().to_string())
                        .unwrap_or_default(),
                },
            )
            .await;
    }

    async fn guild_audit_log_entry_create(
        &self,
        ctx: Context,
        entry: AuditLogEntry,
        guild_id: GuildId,
    ) {
        let client = self.client(&ctx);
        serenity_bridge::dispatch_audit_log_entry(&self.log_svc, &client, guild_id.get(), &entry)
            .await;
        let id_str = entry.id.get().to_string();
        let created_at = snowflake_created_at(&id_str).unwrap_or_else(Utc::now);
        let ev = AuditLogEntryInfo {
            id: id_str,
            guild_id: guild_id.get().to_string(),
            action_type: entry.action.num(),
            user_id: entry.user_id.get().to_string(),
            target_id: entry
                .target_id
                .map(|t| t.get().to_string())
                .unwrap_or_default(),
            reason: entry.reason.unwrap_or_default(),
            created_at,
        };
        self.router.handle_audit_log_entry(client, ev).await;
    }

    async fn command_permissions_update(&self, ctx: Context, permission: CommandPermissions) {
        let client = self.client(&ctx);
        serenity_bridge::dispatch_command_permissions_update(&self.log_svc, &client, &permission)
            .await;
    }

    async fn category_create(&self, ctx: Context, category: GuildChannel) {
        let client = self.client(&ctx);
        self.router
            .handle_channel_create(
                client,
                ChannelCreateEvent {
                    guild_id: category.guild_id.get().to_string(),
                    channel_id: category.id.get().to_string(),
                    kind: ChannelType::GuildCategory,
                    name: category.name.clone(),
                },
            )
            .await;
    }

    async fn category_delete(&self, ctx: Context, category: GuildChannel) {
        let client = self.client(&ctx);
        self.router
            .handle_channel_delete(
                client,
                ChannelDeleteEvent {
                    guild_id: category.guild_id.get().to_string(),
                    channel_id: category.id.get().to_string(),
                    kind: ChannelType::GuildCategory,
                    name: category.name.clone(),
                },
            )
            .await;
    }

    async fn ratelimit(&self, data: serenity::http::RatelimitInfo) {
        warn!(limit = data.limit, remaining = ?data.timeout, global = data.global, "discord http ratelimit");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_row_handles_link_buttons_without_url_safely() {
        let row = ActionRow {
            components: vec![
                Component::Button {
                    custom_id: String::new(),
                    label: "Broken Link".to_string(),
                    style: ButtonStyle::Link,
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    custom_id: "fallback_id".to_string(),
                    label: "Fallback Link".to_string(),
                    style: ButtonStyle::Link,
                    disabled: false,
                    url: Some("   ".to_string()),
                },
                Component::Button {
                    custom_id: String::new(),
                    label: "Valid Link".to_string(),
                    style: ButtonStyle::Link,
                    disabled: false,
                    url: Some("https://example.com".to_string()),
                },
            ],
        };
        let converted = to_serenity_action_row(row);
        match converted {
            CreateActionRow::Buttons(btns) => {
                // First invalid button (empty url + empty custom_id) was skipped;
                // second fell back to Secondary; third stayed a link button.
                assert_eq!(btns.len(), 2);
            }
            _ => panic!("expected Buttons action row"),
        }
    }

    #[test]
    fn try_to_serenity_action_row_returns_none_for_empty_or_all_invalid_buttons() {
        let empty = ActionRow { components: vec![] };
        assert!(try_to_serenity_action_row(empty).is_none());

        let all_invalid = ActionRow {
            components: vec![Component::Button {
                custom_id: String::new(),
                label: "Broken".to_string(),
                style: ButtonStyle::Link,
                disabled: false,
                url: Some("   ".to_string()),
            }],
        };
        assert!(try_to_serenity_action_row(all_invalid).is_none());
    }

    #[test]
    fn to_serenity_action_row_returns_disabled_secondary_placeholder_when_empty() {
        let all_invalid = ActionRow {
            components: vec![Component::Button {
                custom_id: String::new(),
                label: "Broken".to_string(),
                style: ButtonStyle::Link,
                disabled: false,
                url: None,
            }],
        };
        match to_serenity_action_row(all_invalid) {
            CreateActionRow::Buttons(btns) => {
                assert_eq!(btns.len(), 1);
                let json = serde_json::to_value(&btns[0]).unwrap();
                assert_eq!(json["style"], 2);
                assert_eq!(json["disabled"], true);
            }
            _ => panic!("expected Buttons action row"),
        }
    }

    #[test]
    fn try_to_serenity_action_row_handles_mixed_select_and_text_input_rows() {
        let select_then_btn = ActionRow {
            components: vec![
                Component::SelectMenu {
                    kind: SelectMenuKind::String,
                    custom_id: "sel".to_string(),
                    placeholder: "Pick".to_string(),
                    min_values: None,
                    max_values: None,
                    options: vec![],
                    channel_types: vec![],
                    disabled: false,
                },
                Component::Button {
                    custom_id: "btn".to_string(),
                    label: "After".to_string(),
                    style: ButtonStyle::Primary,
                    disabled: false,
                    url: None,
                },
            ],
        };
        assert!(matches!(
            try_to_serenity_action_row(select_then_btn),
            Some(CreateActionRow::SelectMenu(_))
        ));

        let btn_then_input = ActionRow {
            components: vec![
                Component::Button {
                    custom_id: "btn".to_string(),
                    label: "Before".to_string(),
                    style: ButtonStyle::Primary,
                    disabled: false,
                    url: None,
                },
                Component::TextInput {
                    custom_id: "ti".to_string(),
                    label: "Input".to_string(),
                    style: TextInputStyle::Short,
                    placeholder: String::new(),
                    value: String::new(),
                    required: true,
                    min_length: None,
                    max_length: None,
                },
            ],
        };
        assert!(matches!(
            try_to_serenity_action_row(btn_then_input),
            Some(CreateActionRow::InputText(_))
        ));
    }

    fn spawn_single_response_server(
        status_line: &str,
        body: &str,
    ) -> (String, std::thread::JoinHandle<String>) {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind test listener");
        let addr = listener.local_addr().expect("local addr");
        let status_line = status_line.to_string();
        let body = body.to_string();

        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept connection");
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let resp = format!(
                "HTTP/1.1 {status_line}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
            req
        });

        (format!("http://{addr}"), handle)
    }

    #[tokio::test]
    async fn fetch_discord_template_rejects_invalid_code_before_http() {
        let adapter = SerenityAdapter::empty();
        let err = adapter
            .fetch_discord_template("https://evil.com/discord.new/8Cs5nqcZ8ytv")
            .await
            .unwrap_err();
        assert!(matches!(err, DiscordError::Api(msg) if msg.contains("Unsupported template URL")));
    }

    #[tokio::test]
    async fn fetch_discord_template_maps_404_and_other_non_2xx_statuses() {
        let adapter = SerenityAdapter::empty();

        let (base_404, handle_404) = spawn_single_response_server(
            "404 Not Found",
            r#"{"code":10057,"message":"Unknown Guild Template"}"#,
        );
        let err_404 = adapter
            .fetch_discord_template_with_base(&base_404, "8Cs5nqcZ8ytv")
            .await
            .unwrap_err();
        let req_404 = handle_404.join().unwrap();
        assert!(req_404.starts_with("GET /guilds/templates/8Cs5nqcZ8ytv "));
        assert!(req_404
            .to_ascii_lowercase()
            .contains("user-agent: discordbot (kekse-bot, 0.1)"));
        assert_eq!(
            err_404,
            DiscordError::Api("Discord template not found or expired.".to_string())
        );

        let (base_503, handle_503) = spawn_single_response_server("503 Service Unavailable", "{}");
        let err_503 = adapter
            .fetch_discord_template_with_base(&base_503, "8Cs5nqcZ8ytv")
            .await
            .unwrap_err();
        let _ = handle_503.join().unwrap();
        assert_eq!(
            err_503,
            DiscordError::Api("Discord template API returned HTTP 503.".to_string())
        );
    }

    #[tokio::test]
    async fn fetch_discord_template_parses_200_payload_from_url_or_code() {
        let adapter = SerenityAdapter::empty();
        let payload = r#"{
            "code": "8Cs5nqcZ8ytv",
            "name": "Gaming Hub",
            "description": "Community template",
            "usage_count": 42,
            "serialized_source_guild": {
                "name": "Source Server",
                "roles": [
                    { "id": 0, "name": "@everyone", "permissions": "104324673" }
                ],
                "channels": [
                    { "id": 10, "type": 0, "name": "general", "position": 0 }
                ]
            }
        }"#;
        let (base, handle) = spawn_single_response_server("200 OK", payload);
        let data = adapter
            .fetch_discord_template_with_base(&base, "https://discord.new/8Cs5nqcZ8ytv")
            .await
            .unwrap();
        let req = handle.join().unwrap();
        assert!(req.starts_with("GET /guilds/templates/8Cs5nqcZ8ytv "));
        assert_eq!(data.code, "8Cs5nqcZ8ytv");
        assert_eq!(data.name, "Gaming Hub");
        assert_eq!(data.usage_count, 42);
        assert_eq!(data.snapshot.channels.len(), 1);
    }
}
