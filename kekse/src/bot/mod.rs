pub mod audit;
pub mod client;
pub mod confirmation;
pub mod embed;
pub mod permissions;
pub mod queue;
pub mod router;
pub mod serenity_adapter;
pub mod types;

use std::sync::Arc;

use async_trait::async_trait;

pub use audit::{ModAuditEntry, ModAuditLogger};
pub use client::{DiscordClient, DiscordError, DEFAULT_RETRY_AFTER_MS};
pub use confirmation::{ConfirmationService, CANCEL_PREFIX, CONFIRMATION_TTL_SECS, CONFIRM_PREFIX};
pub use embed::{
    append_footer_note, apply_guild_theme, channel_status, parse_hex_color, role_status,
    sanitize_embed_bounds, status_badge, truncate_runes, DEFAULT_EMBED_COLOR,
};
pub use permissions::{
    check_bot_guild_permissions, check_bot_hierarchy_over_member, check_bot_hierarchy_over_role,
    check_interaction_member_or_client_perm, check_invoker_admin_or_owner, defer_ephemeral,
    edit_reply, invoker_id, is_dangerous_role_permission, is_valid_snowflake,
    log_enforcement_error, reply_or_edit, validate_assignable_role, DANGEROUS_ROLE_PERMISSIONS,
};
pub use queue::{
    ActiveOperationGuard, ApiQueue, OperationSuppression, SuppressionGuard, DEFAULT_MAX_BACKOFF,
    DEFAULT_MAX_RETRIES, DEFAULT_STEP_DELAY,
};
pub use router::{has_permission, reply_ephemeral, BoxFuture, Router};
pub use serenity_adapter::{
    from_serenity_interaction, from_serenity_member, from_serenity_user, SerenityAdapter,
    SerenityEventHandler,
};
pub use types::{
    snowflake_created_at, ActionRow, ApplicationCommandData, AttachmentInfo, AuditLogEntryInfo,
    AutocompleteChoice, ButtonStyle, ChannelCreateEvent, ChannelDeleteEvent, ChannelInfo,
    ChannelMessageInfo, ChannelType, CommandChoice, CommandDef, CommandKind, CommandOption,
    CommandOptionDef, CommandOptionType, CommandOptionValue, Component, CreateChannelSpec, Embed,
    EmbedAuthor, EmbedField, EmbedFooter, EmbedImage, EmbedThumbnail, GuildBanAddEvent,
    GuildMemberAdd, GuildMemberProfile, GuildMemberRemoveEvent, GuildMessageEvent,
    GuildMessageUpdateEvent, GuildRoleDetails, GuildRoleSpec, InstallationContextType, Interaction,
    InteractionContextType, InteractionData, InteractionResponse, InteractionResponseData,
    InteractionResponseType, InteractionType, Member, Message, MessageComponentData, MessageSend,
    ModalInputValue, ModalSubmitData, PermissionOverwriteData, Permissions, ResolvedUser,
    RoleDeleteEvent, RoleInfo, RolePositionUpdate, SelectMenuKind, SelectOption, TextInputStyle,
    User, VoiceStateUpdateEvent, WebhookInfo, WebhookUpdateEvent, EPHEMERAL_FLAG,
};

#[async_trait]
pub trait QuarantineEnforcer: Send + Sync {
    async fn apply_quarantine(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        user_id: &str,
        actor_id: &str,
        reason: &str,
    ) -> Result<String, String>;

    async fn apply_jail(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        user_id: &str,
        actor_id: &str,
        reason: &str,
    ) -> Result<String, String>;
}

#[async_trait]
pub trait SnapshotRestorer: Send + Sync {
    async fn restore_latest_auto(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        trigger_reason: &str,
    ) -> Result<String, String>;
}

#[async_trait]
pub trait EscalationTrigger: Send + Sync {
    async fn record_rule_violation(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        user_id: &str,
        actor_id: &str,
        rule_number: i64,
        reason: &str,
    ) -> Result<Option<String>, String>;
}
