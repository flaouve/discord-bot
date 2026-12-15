use async_trait::async_trait;
use chrono::{DateTime, Utc};
use thiserror::Error;

use super::types::{Embed, Interaction, InteractionResponse, MessageSend, RoleInfo};

#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum DiscordError {
    #[error("discord session is nil")]
    NilSession,
    #[error("unknown ban")]
    UnknownBan,
    #[error("invalid snowflake {0:?}")]
    InvalidSnowflake(String),
    #[error("discord api error: {0}")]
    Api(String),
}

impl DiscordError {
    pub fn is_unknown_ban(&self) -> bool {
        matches!(self, Self::UnknownBan)
    }

    pub fn from_serenity(err: serenity::Error) -> Self {
        if let serenity::Error::Http(serenity::http::HttpError::UnsuccessfulRequest(ref resp)) =
            err
        {
            if resp.status_code.as_u16() == 404 || resp.error.code == 10026 {
                return Self::UnknownBan;
            }
        }
        Self::Api(err.to_string())
    }
}

#[async_trait]
pub trait DiscordClient: Send + Sync {
    fn bot_user_id(&self) -> String;
    fn guild_name(&self, guild_id: &str) -> String;
    fn channel_name(&self, channel_id: &str) -> String;
    fn role_name(&self, guild_id: &str, role_id: &str) -> String;

    async fn interaction_respond(
        &self,
        interaction: &Interaction,
        resp: InteractionResponse,
    ) -> Result<(), DiscordError>;

    async fn interaction_response_edit(
        &self,
        interaction: &Interaction,
        content: &str,
    ) -> Result<(), DiscordError>;

    async fn followup_message_create(
        &self,
        interaction: &Interaction,
        ephemeral: bool,
        content: &str,
    ) -> Result<(), DiscordError>;

    async fn channel_message_send(
        &self,
        channel_id: &str,
        content: &str,
    ) -> Result<(), DiscordError>;

    async fn channel_message_send_embed(
        &self,
        channel_id: &str,
        embed: Embed,
    ) -> Result<(), DiscordError>;

    async fn channel_message_send_complex(
        &self,
        channel_id: &str,
        data: MessageSend,
    ) -> Result<(), DiscordError>;

    async fn guild_ban_create_with_reason(
        &self,
        guild_id: &str,
        user_id: &str,
        reason: &str,
        delete_message_days: u8,
    ) -> Result<(), DiscordError>;

    async fn guild_ban_delete(&self, guild_id: &str, user_id: &str) -> Result<(), DiscordError>;

    async fn guild_member_delete_with_reason(
        &self,
        guild_id: &str,
        user_id: &str,
        reason: &str,
    ) -> Result<(), DiscordError>;

    async fn guild_member_timeout(
        &self,
        guild_id: &str,
        user_id: &str,
        until: Option<DateTime<Utc>>,
    ) -> Result<(), DiscordError>;

    async fn guild_member_role_add(
        &self,
        guild_id: &str,
        user_id: &str,
        role_id: &str,
    ) -> Result<(), DiscordError>;

    async fn guild_member_role_remove(
        &self,
        guild_id: &str,
        user_id: &str,
        role_id: &str,
    ) -> Result<(), DiscordError>;

    async fn member_has_role(
        &self,
        guild_id: &str,
        user_id: &str,
        role_id: &str,
    ) -> Result<bool, DiscordError>;

    async fn guild_member_nickname(
        &self,
        guild_id: &str,
        user_id: &str,
        nickname: &str,
    ) -> Result<(), DiscordError>;

    async fn guild_owner_id(&self, guild_id: &str) -> Result<String, DiscordError>;

    async fn member_highest_role_position(
        &self,
        guild_id: &str,
        user_id: &str,
    ) -> Result<(i64, bool), DiscordError>;

    async fn guild_member_permissions(
        &self,
        guild_id: &str,
        user_id: &str,
    ) -> Result<u64, DiscordError>;

    async fn role_info(&self, guild_id: &str, role_id: &str) -> Result<RoleInfo, DiscordError>;

    async fn channel_guild_id(&self, channel_id: &str) -> Result<String, DiscordError>;

    async fn user_channel_permissions(
        &self,
        user_id: &str,
        channel_id: &str,
    ) -> Result<u64, DiscordError>;
}
