use std::sync::Arc;

use tracing::{error, warn};

use super::audit::{ModAuditEntry, ModAuditLogger};
use super::client::{DiscordClient, DiscordError};
use super::router::{has_permission, reply_ephemeral};
use super::types::{
    Interaction, InteractionResponse, InteractionResponseData, InteractionResponseType,
    Permissions, EPHEMERAL_FLAG,
};

pub const DANGEROUS_ROLE_PERMISSIONS: u64 = Permissions::ADMINISTRATOR
    | Permissions::MANAGE_GUILD
    | Permissions::MANAGE_ROLES
    | Permissions::BAN_MEMBERS
    | Permissions::KICK_MEMBERS
    | Permissions::MANAGE_CHANNELS
    | Permissions::MANAGE_WEBHOOKS
    | Permissions::MENTION_EVERYONE
    | Permissions::MODERATE_MEMBERS;

pub fn is_valid_snowflake(id: &str) -> bool {
    if id.is_empty() || id.len() > 20 || !id.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    matches!(id.parse::<u64>(), Ok(v) if v > 0)
}

pub fn is_dangerous_role_permission(perms: u64) -> bool {
    (perms & DANGEROUS_ROLE_PERMISSIONS) != 0
}

pub async fn validate_assignable_role(
    client: &dyn DiscordClient,
    guild_id: &str,
    invoker_id: &str,
    role_id: &str,
) -> Result<(), String> {
    if !is_valid_snowflake(role_id) {
        return Err("invalid role ID".to_string());
    }
    if guild_id.is_empty() || invoker_id.is_empty() {
        return Err("guild and user context are required".to_string());
    }
    if role_id == guild_id {
        return Err("cannot assign the @everyone role".to_string());
    }

    let invoker_perms = client
        .guild_member_permissions(guild_id, invoker_id)
        .await
        .map_err(|e| format!("failed to verify your server permissions: {e}"))?;
    if (invoker_perms & Permissions::MANAGE_ROLES) != Permissions::MANAGE_ROLES
        && (invoker_perms & Permissions::ADMINISTRATOR) != Permissions::ADMINISTRATOR
    {
        return Err("you need server-wide Manage Roles permission to configure roles".to_string());
    }

    let role = client
        .role_info(guild_id, role_id)
        .await
        .map_err(|_| format!("role <@&{role_id}> was not found in this server"))?;

    if role.id == guild_id {
        return Err("cannot assign the @everyone role".to_string());
    }
    if role.managed {
        return Err(format!(
            "role <@&{role_id}> is managed by an integration and cannot be assigned"
        ));
    }
    if is_dangerous_role_permission(role.permissions) {
        return Err(format!(
            "role <@&{role_id}> has privileged permissions and cannot be self-assigned or auto-assigned"
        ));
    }

    let owner_id = client
        .guild_owner_id(guild_id)
        .await
        .map_err(|e| format!("failed to verify server owner: {e}"))?;

    if invoker_id != owner_id {
        let (invoker_pos, _) = client
            .member_highest_role_position(guild_id, invoker_id)
            .await
            .map_err(|e| format!("failed to verify your role hierarchy: {e}"))?;
        if invoker_pos <= role.position {
            return Err(format!("your highest role must be above <@&{role_id}>"));
        }
    }

    let bot_id = client.bot_user_id();
    if !bot_id.is_empty() {
        let bot_perms = client
            .guild_member_permissions(guild_id, &bot_id)
            .await
            .map_err(|e| format!("failed to verify bot permissions: {e}"))?;
        if (bot_perms & Permissions::MANAGE_ROLES) != Permissions::MANAGE_ROLES
            && (bot_perms & Permissions::ADMINISTRATOR) != Permissions::ADMINISTRATOR
        {
            return Err("bot lacks Manage Roles permission".to_string());
        }
        if bot_id != owner_id {
            let (bot_pos, _) = client
                .member_highest_role_position(guild_id, &bot_id)
                .await
                .map_err(|e| format!("failed to verify bot role hierarchy: {e}"))?;
            if bot_pos <= role.position {
                return Err(format!("bot's highest role must be above <@&{role_id}>"));
            }
        }
    }

    Ok(())
}

pub fn invoker_id(interaction: &Interaction) -> String {
    if let Some(member) = &interaction.member {
        if let Some(user) = &member.user {
            return user.id.clone();
        }
    }
    if let Some(user) = &interaction.user {
        return user.id.clone();
    }
    String::new()
}

pub async fn defer_ephemeral(client: &Arc<dyn DiscordClient>, interaction: &Interaction) -> bool {
    let resp = InteractionResponse {
        kind: InteractionResponseType::DeferredChannelMessageWithSource,
        data: Some(InteractionResponseData {
            flags: EPHEMERAL_FLAG,
            ..Default::default()
        }),
    };
    if let Err(err) = client.interaction_respond(interaction, resp).await {
        error!(error = %err, "failed to defer ephemeral interaction response");
        return false;
    }
    true
}

pub async fn edit_reply(client: &Arc<dyn DiscordClient>, interaction: &Interaction, content: &str) {
    if let Err(err) = client.interaction_response_edit(interaction, content).await {
        error!(error = %err, "failed to edit interaction response");
    }
}

pub async fn reply_or_edit(
    client: &Arc<dyn DiscordClient>,
    interaction: &Interaction,
    deferred: bool,
    content: &str,
) {
    if deferred {
        edit_reply(client, interaction, content).await;
    } else {
        reply_ephemeral(client.as_ref(), interaction, content).await;
    }
}

pub async fn check_invoker_admin_or_owner(
    client: &dyn DiscordClient,
    guild_id: &str,
    user_id: &str,
) -> Result<(), String> {
    if guild_id.is_empty() || user_id.is_empty() {
        return Err("Guild and user context are required.".to_string());
    }
    match client.guild_owner_id(guild_id).await {
        Ok(owner_id) => {
            if !owner_id.is_empty() && user_id == owner_id {
                return Ok(());
            }
        }
        Err(DiscordError::NilSession) => {}
        Err(err) => {
            warn!(guild_id, user_id, error = %err, "failed to verify guild owner during admin check");
        }
    }
    let perms = client
        .guild_member_permissions(guild_id, user_id)
        .await
        .map_err(|e| format!("Failed to verify server permissions: {e}"))?;
    if (perms & Permissions::ADMINISTRATOR) == Permissions::ADMINISTRATOR {
        return Ok(());
    }
    Err("Administrator or server owner permission is required.".to_string())
}

pub async fn check_interaction_member_or_client_perm(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    actor_id: &str,
    required_perm: u64,
) -> bool {
    if interaction.guild_id.is_empty() || actor_id.is_empty() {
        return false;
    }
    match client.guild_owner_id(&interaction.guild_id).await {
        Ok(owner_id) if !owner_id.is_empty() && actor_id == owner_id => return true,
        Ok(_) | Err(DiscordError::NilSession) => {}
        Err(err) => {
            warn!(
                guild_id = %interaction.guild_id,
                actor_id,
                error = %err,
                "failed to verify guild owner during permission check"
            );
        }
    }
    if let Some(member) = interaction.member.as_ref() {
        return has_permission(Some(member), required_perm);
    }
    if let Ok(perms) = client
        .guild_member_permissions(&interaction.guild_id, actor_id)
        .await
    {
        return (perms & required_perm) == required_perm
            || (perms & Permissions::ADMINISTRATOR) == Permissions::ADMINISTRATOR;
    }
    false
}

pub async fn check_bot_guild_permissions(
    client: &dyn DiscordClient,
    guild_id: &str,
    required: u64,
) -> Result<(), String> {
    if guild_id.is_empty() {
        return Err("Guild context is required.".to_string());
    }
    if required == 0 {
        return Ok(());
    }
    let bot_id = client.bot_user_id();
    if bot_id.is_empty() {
        return Err("Bot user ID is unavailable.".to_string());
    }
    let perms = client
        .guild_member_permissions(guild_id, &bot_id)
        .await
        .map_err(|e| format!("Failed to verify bot permissions: {e}"))?;
    if (perms & Permissions::ADMINISTRATOR) == Permissions::ADMINISTRATOR
        || (perms & required) == required
    {
        return Ok(());
    }
    Err(format!(
        "Bot lacks required guild permissions (missing mask: {:#x}).",
        required & !perms
    ))
}

pub async fn check_bot_hierarchy_over_member(
    client: &dyn DiscordClient,
    guild_id: &str,
    target_user_id: &str,
) -> Result<(), String> {
    if guild_id.is_empty() || target_user_id.is_empty() {
        return Err("Guild and target user ID are required.".to_string());
    }
    let owner_id = client
        .guild_owner_id(guild_id)
        .await
        .map_err(|e| format!("Failed to verify server owner: {e}"))?;
    if target_user_id == owner_id {
        return Err("Cannot act on the server owner.".to_string());
    }
    let bot_id = client.bot_user_id();
    if bot_id.is_empty() {
        return Err("Bot user ID is unavailable.".to_string());
    }
    if target_user_id == bot_id {
        return Err("Cannot act on the bot itself.".to_string());
    }
    if bot_id == owner_id {
        return Ok(());
    }
    let (bot_pos, _) = client
        .member_highest_role_position(guild_id, &bot_id)
        .await
        .map_err(|e| format!("Failed to verify bot role hierarchy: {e}"))?;
    let (target_pos, _) = client
        .member_highest_role_position(guild_id, target_user_id)
        .await
        .map_err(|e| format!("Failed to verify target role hierarchy: {e}"))?;
    if bot_pos <= target_pos {
        return Err(
            "Bot's highest role must be strictly above the target member's highest role."
                .to_string(),
        );
    }
    Ok(())
}

pub async fn check_bot_hierarchy_over_role(
    client: &dyn DiscordClient,
    guild_id: &str,
    role_id: &str,
) -> Result<(), String> {
    if guild_id.is_empty() || role_id.is_empty() {
        return Err("Guild and role ID are required.".to_string());
    }
    if role_id == guild_id {
        return Err("Cannot modify the @everyone role.".to_string());
    }
    let role = client
        .role_info(guild_id, role_id)
        .await
        .map_err(|e| format!("Failed to load role <@&{role_id}>: {e}"))?;
    if role.id == guild_id {
        return Err("Cannot modify the @everyone role.".to_string());
    }
    if role.managed {
        return Err(format!(
            "Role <@&{role_id}> is managed by an integration and cannot be modified."
        ));
    }
    let owner_id = client
        .guild_owner_id(guild_id)
        .await
        .map_err(|e| format!("Failed to verify server owner: {e}"))?;
    let bot_id = client.bot_user_id();
    if bot_id.is_empty() {
        return Err("Bot user ID is unavailable.".to_string());
    }
    if bot_id == owner_id {
        return Ok(());
    }
    let (bot_pos, _) = client
        .member_highest_role_position(guild_id, &bot_id)
        .await
        .map_err(|e| format!("Failed to verify bot role hierarchy: {e}"))?;
    if bot_pos <= role.position {
        return Err(format!(
            "Bot's highest role must be strictly above role <@&{role_id}>."
        ));
    }
    Ok(())
}

pub async fn log_enforcement_error(
    audit: Option<&Arc<dyn ModAuditLogger>>,
    client: Arc<dyn DiscordClient>,
    guild_id: &str,
    event_type: &str,
    action: &str,
    target_id: &str,
    reason: &str,
) {
    let Some(logger) = audit else {
        return;
    };
    logger
        .log_bot_action(
            client,
            ModAuditEntry {
                guild_id: guild_id.to_string(),
                event_type: event_type.to_string(),
                action: action.to_string(),
                target_id: target_id.to_string(),
                moderator_id: "system".to_string(),
                reason: reason.to_string(),
                details: String::new(),
            },
        )
        .await;
}
