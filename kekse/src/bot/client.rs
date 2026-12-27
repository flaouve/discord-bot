use async_trait::async_trait;
use chrono::{DateTime, Utc};
use thiserror::Error;

use super::types::{
    snowflake_created_at, AuditLogEntryInfo, ChannelInfo, ChannelMessageInfo, CreateChannelSpec,
    Embed, GuildMemberProfile, GuildRoleDetails, GuildRoleSpec, Interaction, InteractionResponse,
    MessageSend, PermissionOverwriteData, RoleInfo, RolePositionUpdate, WebhookInfo,
};

pub const DEFAULT_RETRY_AFTER_MS: u64 = 1000;

#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum DiscordError {
    #[error("discord session is nil")]
    NilSession,
    #[error("unknown ban")]
    UnknownBan,
    #[error("discord resource not found (code {code}): {message}")]
    NotFound { code: isize, message: String },
    #[error("invalid snowflake {0:?}")]
    InvalidSnowflake(String),
    #[error("rate limited (retry after {retry_after_ms}ms): {message}")]
    RateLimited {
        retry_after_ms: u64,
        message: String,
    },
    #[error("discord api error: {0}")]
    Api(String),
}

impl DiscordError {
    pub fn is_unknown_ban(&self) -> bool {
        matches!(self, Self::UnknownBan)
    }

    pub fn is_not_found(&self) -> bool {
        matches!(self, Self::NotFound { .. } | Self::UnknownBan)
    }

    pub fn rate_limit_retry_after(&self) -> Option<std::time::Duration> {
        match self {
            Self::RateLimited { retry_after_ms, .. } => {
                Some(std::time::Duration::from_millis(*retry_after_ms))
            }
            _ => None,
        }
    }

    pub fn from_serenity(err: serenity::Error) -> Self {
        Self::from_serenity_with_default_retry(err, DEFAULT_RETRY_AFTER_MS)
    }

    pub fn from_serenity_with_default_retry(
        err: serenity::Error,
        default_retry_after_ms: u64,
    ) -> Self {
        let fallback_ms = default_retry_after_ms.max(1);
        match &err {
            serenity::Error::Http(serenity::http::HttpError::UnsuccessfulRequest(resp)) => {
                if resp.status_code.as_u16() == 429 {
                    let retry_after_ms = parse_retry_after_ms(&resp.error.message, fallback_ms);
                    return Self::RateLimited {
                        retry_after_ms,
                        message: err.to_string(),
                    };
                }
                if resp.error.code == 10026 {
                    return Self::UnknownBan;
                }
                if resp.status_code.as_u16() == 404 {
                    return Self::NotFound {
                        code: resp.error.code,
                        message: err.to_string(),
                    };
                }
            }
            serenity::Error::Http(
                serenity::http::HttpError::RateLimitI64F64
                | serenity::http::HttpError::RateLimitUtf8,
            ) => {
                return Self::RateLimited {
                    retry_after_ms: fallback_ms,
                    message: err.to_string(),
                };
            }
            _ => {}
        }
        Self::Api(err.to_string())
    }

    pub fn from_serenity_ban_op(err: serenity::Error) -> Self {
        Self::from_serenity_ban_op_with_default_retry(err, DEFAULT_RETRY_AFTER_MS)
    }

    pub fn from_serenity_ban_op_with_default_retry(
        err: serenity::Error,
        default_retry_after_ms: u64,
    ) -> Self {
        if let serenity::Error::Http(serenity::http::HttpError::UnsuccessfulRequest(resp)) = &err {
            if resp.status_code.as_u16() == 404 || resp.error.code == 10026 {
                return Self::UnknownBan;
            }
        }
        Self::from_serenity_with_default_retry(err, default_retry_after_ms)
    }
}

fn parse_retry_after_ms(message: &str, default_ms: u64) -> u64 {
    let lower = message.to_ascii_lowercase();
    let idx = lower
        .find("retry_after")
        .map(|i| i + "retry_after".len())
        .or_else(|| lower.find("retry after").map(|i| i + "retry after".len()));
    let Some(start) = idx else {
        return default_ms;
    };

    let tail = &lower[start..];
    let bytes = tail.as_bytes();
    let mut num_start = None;
    for (i, ch) in tail.char_indices() {
        if ch == '-' {
            let after = &bytes[i + 1..];
            if after.first().is_some_and(u8::is_ascii_digit)
                || (after.first() == Some(&b'.') && after.get(1).is_some_and(u8::is_ascii_digit))
            {
                return default_ms;
            }
        } else if ch.is_ascii_digit()
            || (ch == '.' && bytes.get(i + 1).is_some_and(u8::is_ascii_digit))
        {
            num_start = Some(i);
            break;
        }
    }
    let Some(ns) = num_start else {
        return default_ms;
    };
    let num_slice = &tail[ns..];
    let mut end = 0usize;
    let mut seen_dot = false;
    for (i, ch) in num_slice.char_indices() {
        if ch.is_ascii_digit() {
            end = i + ch.len_utf8();
        } else if ch == '.' && !seen_dot {
            seen_dot = true;
            end = i + 1;
        } else {
            break;
        }
    }
    if end == 0 {
        return default_ms;
    }
    let Ok(val) = num_slice[..end].parse::<f64>() else {
        return default_ms;
    };
    if !val.is_finite() || val <= 0.0 {
        return default_ms;
    }
    let unit_tail = num_slice[end..].trim_start();
    let ms = if unit_tail.starts_with("ms") {
        val
    } else {
        val * 1000.0
    };
    if !ms.is_finite() || ms <= 0.0 {
        return default_ms;
    }
    (ms.ceil() as u64).max(1)
}

#[async_trait]
pub trait DiscordClient: Send + Sync {
    fn bot_user_id(&self) -> String;
    fn guild_name(&self, guild_id: &str) -> String;
    fn channel_name(&self, channel_id: &str) -> String;
    fn role_name(&self, guild_id: &str, role_id: &str) -> String;

    fn cached_guild_ids(&self) -> Vec<String> {
        Vec::new()
    }

    fn user_created_at(&self, user_id: &str) -> Option<DateTime<Utc>> {
        snowflake_created_at(user_id)
    }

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

    async fn interaction_response_edit_complex(
        &self,
        interaction: &Interaction,
        data: super::types::InteractionResponseData,
    ) -> Result<(), DiscordError> {
        self.interaction_response_edit(interaction, &data.content)
            .await
    }

    async fn followup_message_create_complex(
        &self,
        interaction: &Interaction,
        data: super::types::InteractionResponseData,
    ) -> Result<(), DiscordError> {
        let ephemeral = (data.flags & super::types::EPHEMERAL_FLAG) != 0;
        self.followup_message_create(interaction, ephemeral, &data.content)
            .await
    }

    async fn channel_message_send_returning_id(
        &self,
        channel_id: &str,
        data: MessageSend,
    ) -> Result<String, DiscordError> {
        self.channel_message_send_complex(channel_id, data).await?;
        Ok(String::new())
    }

    async fn channel_message_edit(
        &self,
        _channel_id: &str,
        _message_id: &str,
        _data: MessageSend,
    ) -> Result<(), DiscordError> {
        Err(DiscordError::Api(
            "channel_message_edit not implemented".to_string(),
        ))
    }

    async fn thread_create_from_message(
        &self,
        _channel_id: &str,
        _message_id: &str,
        _name: &str,
    ) -> Result<String, DiscordError> {
        Err(DiscordError::Api(
            "thread_create_from_message not implemented".to_string(),
        ))
    }

    async fn user_avatar_url(&self, _user_id: &str) -> Result<String, DiscordError> {
        Err(DiscordError::Api(
            "user_avatar_url not implemented".to_string(),
        ))
    }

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

    async fn message_delete(&self, channel_id: &str, message_id: &str) -> Result<(), DiscordError>;

    async fn messages_bulk_delete(
        &self,
        channel_id: &str,
        message_ids: &[String],
    ) -> Result<(), DiscordError>;

    async fn channel_messages_list(
        &self,
        channel_id: &str,
        limit: u16,
    ) -> Result<Vec<ChannelMessageInfo>, DiscordError>;

    async fn channel_message_send_with_attachment(
        &self,
        channel_id: &str,
        data: MessageSend,
        filename: &str,
        bytes: Vec<u8>,
    ) -> Result<(), DiscordError>;

    async fn channel_message_send_with_attachments(
        &self,
        channel_id: &str,
        data: MessageSend,
        files: Vec<(String, Vec<u8>)>,
    ) -> Result<(), DiscordError> {
        let mut iter = files.into_iter();
        let Some((first_name, first_bytes)) = iter.next() else {
            return self.channel_message_send_complex(channel_id, data).await;
        };
        self.channel_message_send_with_attachment(channel_id, data, &first_name, first_bytes)
            .await?;
        for (name, bytes) in iter {
            self.channel_message_send_with_attachment(
                channel_id,
                MessageSend::default(),
                &name,
                bytes,
            )
            .await?;
        }
        Ok(())
    }

    async fn guild_channels_list(&self, guild_id: &str) -> Result<Vec<ChannelInfo>, DiscordError>;

    async fn guild_channel_create(
        &self,
        guild_id: &str,
        spec: CreateChannelSpec,
    ) -> Result<ChannelInfo, DiscordError>;

    async fn guild_channel_delete(&self, channel_id: &str) -> Result<(), DiscordError>;

    async fn guild_channel_edit_voice(
        &self,
        _channel_id: &str,
        _name: Option<&str>,
        _user_limit: Option<u16>,
        _bitrate: Option<u32>,
    ) -> Result<(), DiscordError> {
        Err(DiscordError::Api(
            "guild_channel_edit_voice not implemented".to_string(),
        ))
    }

    async fn guild_member_move_voice(
        &self,
        _guild_id: &str,
        _user_id: &str,
        _channel_id: Option<&str>,
    ) -> Result<(), DiscordError> {
        Err(DiscordError::Api(
            "guild_member_move_voice not implemented".to_string(),
        ))
    }

    async fn voice_channel_members(
        &self,
        _guild_id: &str,
        _channel_id: &str,
    ) -> Result<Vec<String>, DiscordError> {
        Ok(Vec::new())
    }

    async fn member_voice_channel_id(
        &self,
        _guild_id: &str,
        _user_id: &str,
    ) -> Result<Option<String>, DiscordError> {
        Ok(None)
    }

    async fn channel_permission_overwrite_set(
        &self,
        channel_id: &str,
        overwrite: PermissionOverwriteData,
    ) -> Result<(), DiscordError>;

    async fn channel_permission_overwrite_delete(
        &self,
        channel_id: &str,
        target_id: &str,
        kind: u8,
    ) -> Result<(), DiscordError>;

    async fn guild_roles_list(&self, guild_id: &str)
        -> Result<Vec<GuildRoleDetails>, DiscordError>;

    async fn guild_role_create(
        &self,
        guild_id: &str,
        spec: GuildRoleSpec,
    ) -> Result<GuildRoleDetails, DiscordError>;

    async fn guild_role_edit(
        &self,
        guild_id: &str,
        role_id: &str,
        spec: GuildRoleSpec,
    ) -> Result<GuildRoleDetails, DiscordError>;

    async fn guild_roles_reorder(
        &self,
        guild_id: &str,
        positions: &[RolePositionUpdate],
    ) -> Result<(), DiscordError>;

    async fn guild_role_delete(&self, guild_id: &str, role_id: &str) -> Result<(), DiscordError>;

    async fn guild_member_roles_list(
        &self,
        guild_id: &str,
        user_id: &str,
    ) -> Result<Vec<String>, DiscordError>;

    async fn guild_member_profile(
        &self,
        _guild_id: &str,
        _user_id: &str,
    ) -> Result<GuildMemberProfile, DiscordError> {
        Err(DiscordError::NilSession)
    }

    async fn channel_webhooks_list(
        &self,
        channel_id: &str,
    ) -> Result<Vec<WebhookInfo>, DiscordError>;

    async fn webhook_delete(&self, webhook_id: &str) -> Result<(), DiscordError>;

    async fn guild_audit_logs_list(
        &self,
        guild_id: &str,
        action_type: Option<u8>,
        limit: u8,
    ) -> Result<Vec<AuditLogEntryInfo>, DiscordError>;

    async fn fetch_discord_template(
        &self,
        _code: &str,
    ) -> Result<crate::snapshot::DiscordTemplateData, DiscordError> {
        Err(DiscordError::NilSession)
    }

    async fn bot_owner_id(&self) -> Result<Option<String>, DiscordError> {
        Ok(None)
    }

    async fn user_dm_send_embed(&self, _user_id: &str, _embed: Embed) -> Result<(), DiscordError> {
        Err(DiscordError::Api(
            "user_dm_send_embed not implemented".to_string(),
        ))
    }

    async fn set_guild_rules_channel(
        &self,
        _guild_id: &str,
        _channel_id: &str,
    ) -> Result<(), DiscordError> {
        Err(DiscordError::Api(
            "set_guild_rules_channel not implemented".to_string(),
        ))
    }

    async fn guild_rules_channel_id(
        &self,
        _guild_id: &str,
    ) -> Result<Option<String>, DiscordError> {
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_retry_after_ms_parses_seconds_and_ms_with_fallback() {
        assert_eq!(parse_retry_after_ms("retry_after: 1.5", 1000), 1500);
        assert_eq!(parse_retry_after_ms("retry_after: .5", 1000), 500);
        assert_eq!(parse_retry_after_ms("retry_after: .25", 1000), 250);
        assert_eq!(parse_retry_after_ms("Please retry after 250ms", 1000), 250);
        assert_eq!(parse_retry_after_ms("retry_after: -1", 750), 750);
        assert_eq!(parse_retry_after_ms("retry_after: -.5", 750), 750);
        assert_eq!(parse_retry_after_ms("retry_after: -0.25", 750), 750);
        assert_eq!(
            parse_retry_after_ms("You are being rate limited.", 750),
            750
        );
    }

    #[test]
    fn serenity_404_scoping_separates_non_ban_404_from_unknown_ban() {
        let non_ban_404 = serde_json::json!({
            "code": 10008,
            "message": "Unknown Message"
        });
        let ban_code_10026 = serde_json::json!({
            "code": 10026,
            "message": "Unknown Ban"
        });
        assert_eq!(
            serde_json::from_value::<serenity::http::DiscordJsonError>(non_ban_404)
                .unwrap()
                .code,
            10008
        );
        assert_eq!(
            serde_json::from_value::<serenity::http::DiscordJsonError>(ban_code_10026)
                .unwrap()
                .code,
            10026
        );
        assert!(DiscordError::UnknownBan.is_unknown_ban());
        assert!(DiscordError::UnknownBan.is_not_found());
        let nf = DiscordError::NotFound {
            code: 10008,
            message: "Unknown Message".to_string(),
        };
        assert!(!nf.is_unknown_ban());
        assert!(nf.is_not_found());
    }
}
