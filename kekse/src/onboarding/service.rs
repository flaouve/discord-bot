use std::collections::HashSet;
use std::sync::Arc;

use tracing::error;

use crate::bot::client::{DiscordClient, DiscordError};
use crate::bot::embed::{apply_guild_theme, truncate_runes, DEFAULT_EMBED_COLOR};
use crate::bot::permissions::{
    invoker_id, is_dangerous_role_permission, is_valid_snowflake, validate_assignable_role,
};
use crate::bot::router::reply_ephemeral;
use crate::bot::types::{
    ActionRow, ButtonStyle, Component, Embed, GuildMemberAdd, Interaction, Message, MessageSend,
    Permissions,
};
use crate::config::ModerationConfig;
use crate::store::{GuildRepo, GuildSettings};

pub const ROLE_TOGGLE_PREFIX: &str = "role_toggle:";
const MAX_BUTTONS_PER_ROW: usize = 5;
const MAX_ROLE_MENU_BUTTONS: usize = 25;

#[derive(Clone, Debug)]
pub struct OnboardingService {
    guilds: Arc<GuildRepo>,
    default_welcome_message: String,
    default_role_menu_title: String,
    default_embed_color: u32,
}

impl OnboardingService {
    pub fn new(guilds: Arc<GuildRepo>) -> Self {
        Self::with_config(guilds, &ModerationConfig::default(), DEFAULT_EMBED_COLOR)
    }

    pub fn with_config(
        guilds: Arc<GuildRepo>,
        cfg: &ModerationConfig,
        default_embed_color: u32,
    ) -> Self {
        let fallback = ModerationConfig::default();
        let default_welcome_message = if cfg.default_welcome_message.trim().is_empty() {
            fallback.default_welcome_message
        } else {
            cfg.default_welcome_message.clone()
        };
        let default_role_menu_title = if cfg.default_role_menu_title.trim().is_empty() {
            fallback.default_role_menu_title
        } else {
            cfg.default_role_menu_title.clone()
        };
        Self {
            guilds,
            default_welcome_message,
            default_role_menu_title,
            default_embed_color,
        }
    }

    pub async fn set_welcome(
        &self,
        guild_id: &str,
        channel_id: &str,
        message: &str,
    ) -> Result<String, String> {
        let mut settings = self
            .guilds
            .get(guild_id)
            .await
            .map_err(|e| format!("failed to load guild settings: {e}"))?;

        if channel_id.is_empty() {
            settings.welcome_channel_id.clear();
            settings.welcome_message.clear();
            self.guilds
                .upsert(settings)
                .await
                .map_err(|e| format!("failed to save welcome settings: {e}"))?;
            return Ok("Welcome messages disabled.".to_string());
        }

        let trimmed = message.trim();
        let msg = if trimmed.is_empty() {
            self.default_welcome_message.clone()
        } else {
            trimmed.to_string()
        };

        settings.welcome_channel_id = channel_id.to_string();
        settings.welcome_message = msg;
        self.guilds
            .upsert(settings)
            .await
            .map_err(|e| format!("failed to save welcome settings: {e}"))?;

        Ok(format!("Welcome channel set to <#{channel_id}>."))
    }

    pub async fn set_autorole(&self, guild_id: &str, role_id: &str) -> Result<String, String> {
        let mut settings = self
            .guilds
            .get(guild_id)
            .await
            .map_err(|e| format!("failed to load guild settings: {e}"))?;

        settings.autorole_id = role_id.to_string();
        self.guilds
            .upsert(settings)
            .await
            .map_err(|e| format!("failed to save autorole: {e}"))?;

        if role_id.is_empty() {
            return Ok("Autorole cleared.".to_string());
        }
        Ok(format!("Autorole set to <@&{role_id}>."))
    }

    pub async fn create_role_menu(
        &self,
        client: &dyn DiscordClient,
        channel_id: &str,
        title: &str,
        raw_roles: &str,
    ) -> Result<String, String> {
        self.create_role_menu_for_guild(client, "", channel_id, title, raw_roles)
            .await
    }

    pub async fn create_role_menu_for_guild(
        &self,
        client: &dyn DiscordClient,
        guild_id: &str,
        channel_id: &str,
        title: &str,
        raw_roles: &str,
    ) -> Result<String, String> {
        self.create_role_menu_for_guild_with_invoker(
            client, guild_id, "", channel_id, title, raw_roles,
        )
        .await
    }

    pub async fn create_role_menu_for_guild_with_invoker(
        &self,
        client: &dyn DiscordClient,
        guild_id: &str,
        invoker: &str,
        channel_id: &str,
        title: &str,
        raw_roles: &str,
    ) -> Result<String, String> {
        let role_ids = parse_role_list(raw_roles)?;

        if !guild_id.is_empty() {
            for role_id in &role_ids {
                if !invoker.is_empty() {
                    validate_assignable_role(client, guild_id, invoker, role_id).await?;
                } else {
                    validate_role_safety(client, guild_id, role_id).await?;
                }
            }

            let bot_id = client.bot_user_id();
            if !bot_id.is_empty() && !channel_id.is_empty() {
                match client.user_channel_permissions(&bot_id, channel_id).await {
                    Ok(perms) => {
                        let need = Permissions::VIEW_CHANNEL
                            | Permissions::SEND_MESSAGES
                            | Permissions::EMBED_LINKS;
                        if (perms & need) != need {
                            return Err(
                                "bot lacks View Channel, Send Messages, or Embed Links permission in this channel"
                                    .to_string(),
                            );
                        }
                    }
                    Err(DiscordError::NilSession) => {}
                    Err(err) => {
                        return Err(format!(
                            "failed to verify bot permissions in channel: {err}"
                        ));
                    }
                }
            }
        }

        let theme = if !guild_id.is_empty() {
            self.guilds.get(guild_id).await.unwrap_or_default()
        } else {
            GuildSettings::default()
        };

        let trimmed_title = title.trim();
        let menu_title = if trimmed_title.is_empty() {
            self.default_role_menu_title.as_str()
        } else {
            trimmed_title
        };
        let menu_title = truncate_runes(menu_title, 256);

        let mut desc = String::from("Click a button below to add or remove a role.\n");
        let mut rows = Vec::new();
        for chunk in role_ids.chunks(MAX_BUTTONS_PER_ROW) {
            let mut buttons = Vec::with_capacity(chunk.len());
            for role_id in chunk {
                desc.push_str(&format!("\n• <@&{role_id}>"));
                let rname = client.role_name(guild_id, role_id);
                let label = if rname.trim().is_empty() {
                    format!("Role {role_id}")
                } else {
                    rname
                };
                buttons.push(Component::Button {
                    custom_id: format!("{ROLE_TOGGLE_PREFIX}{role_id}"),
                    label: truncate_runes(&label, 80),
                    style: ButtonStyle::Primary,
                    disabled: false,
                    url: None,
                });
            }
            rows.push(ActionRow {
                components: buttons,
            });
        }

        let mut embed = Embed {
            title: menu_title,
            description: truncate_runes(&desc, 4096),
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &theme.embed_color,
            &theme.embed_footer,
            self.default_embed_color,
        );
        enforce_onboarding_embed_bounds(&mut embed);

        let msg = MessageSend {
            embeds: vec![embed],
            components: rows,
            ..Default::default()
        };

        client
            .channel_message_send_complex(channel_id, msg)
            .await
            .map_err(|e| format!("failed to post role menu: {e}"))?;

        Ok("Role menu posted.".to_string())
    }

    pub async fn handle_member_add(&self, client: &dyn DiscordClient, event: &GuildMemberAdd) {
        let Some(user) = event.member.user.as_ref() else {
            return;
        };
        if event.guild_id.is_empty() {
            return;
        }

        let settings = match self.guilds.get(&event.guild_id).await {
            Ok(s) => s,
            Err(err) => {
                error!(guild_id = %event.guild_id, error = %err, "failed to load guild settings on member add");
                return;
            }
        };

        if !settings.welcome_channel_id.is_empty() {
            let trimmed_tmpl = settings.welcome_message.trim();
            let tmpl = if trimmed_tmpl.is_empty() {
                self.default_welcome_message.as_str()
            } else {
                trimmed_tmpl
            };
            let mut guild_name = client.guild_name(&event.guild_id);
            if guild_name.is_empty() {
                guild_name = event.guild_id.clone();
            }
            let rendered = render_welcome_template(tmpl, &format!("<@{}>", user.id), &guild_name);

            let trimmed_title = settings.welcome_title.trim();
            let title = if trimmed_title.is_empty() {
                "Welcome!".to_string()
            } else {
                trimmed_title.to_string()
            };

            let mut embed = Embed {
                title: truncate_runes(&title, 256),
                description: truncate_runes(&rendered, 4096),
                ..Default::default()
            };
            apply_guild_theme(
                &mut embed,
                &settings.embed_color,
                &settings.embed_footer,
                self.default_embed_color,
            );
            enforce_onboarding_embed_bounds(&mut embed);
            if let Err(err) = client
                .channel_message_send_embed(&settings.welcome_channel_id, embed)
                .await
            {
                error!(
                    guild_id = %event.guild_id,
                    channel_id = %settings.welcome_channel_id,
                    error = %err,
                    "failed to send welcome embed"
                );
            }
        }

        if !settings.autorole_id.is_empty() {
            if let Err(err) = client
                .guild_member_role_add(&event.guild_id, &user.id, &settings.autorole_id)
                .await
            {
                error!(
                    guild_id = %event.guild_id,
                    user_id = %user.id,
                    role_id = %settings.autorole_id,
                    error = %err,
                    "failed to assign autorole"
                );
            }
        }
    }

    pub async fn handle_role_toggle(&self, client: &dyn DiscordClient, interaction: &Interaction) {
        let user_id = invoker_id(interaction);
        if interaction.guild_id.is_empty() || user_id.is_empty() {
            reply_ephemeral(client, interaction, "unable to identify guild or user").await;
            return;
        }

        let Some(data) = interaction.message_component_data() else {
            return;
        };
        let custom_id = &data.custom_id;
        let role_id = custom_id
            .strip_prefix(ROLE_TOGGLE_PREFIX)
            .unwrap_or(custom_id);
        if !is_valid_snowflake(role_id) || role_id == interaction.guild_id {
            reply_ephemeral(client, interaction, "invalid role button").await;
            return;
        }
        if let Some(msg) = interaction.message.as_ref() {
            if !message_has_button_custom_id(msg, custom_id) {
                reply_ephemeral(client, interaction, "This role button is no longer valid.").await;
                return;
            }
        }
        if validate_role_safety(client, &interaction.guild_id, role_id)
            .await
            .is_err()
        {
            reply_ephemeral(client, interaction, "This role cannot be self-assigned.").await;
            return;
        }

        let has_role = match client
            .member_has_role(&interaction.guild_id, &user_id, role_id)
            .await
        {
            Ok(v) => v,
            Err(err) => {
                error!(
                    guild_id = %interaction.guild_id,
                    user_id = %user_id,
                    role_id = %role_id,
                    error = %err,
                    "failed to check member role"
                );
                reply_ephemeral(
                    client,
                    interaction,
                    "Failed to verify your roles. Please try again.",
                )
                .await;
                return;
            }
        };

        if has_role {
            if let Err(err) = client
                .guild_member_role_remove(&interaction.guild_id, &user_id, role_id)
                .await
            {
                error!(
                    guild_id = %interaction.guild_id,
                    user_id = %user_id,
                    role_id = %role_id,
                    error = %err,
                    "failed to remove role"
                );
                reply_ephemeral(
                    client,
                    interaction,
                    "Failed to remove role. Please check bot permissions.",
                )
                .await;
                return;
            }
            reply_ephemeral(client, interaction, &format!("Removed role <@&{role_id}>.")).await;
            return;
        }

        if let Err(err) = client
            .guild_member_role_add(&interaction.guild_id, &user_id, role_id)
            .await
        {
            error!(
                guild_id = %interaction.guild_id,
                user_id = %user_id,
                role_id = %role_id,
                error = %err,
                "failed to add role"
            );
            reply_ephemeral(
                client,
                interaction,
                "Failed to add role. Please check bot permissions.",
            )
            .await;
            return;
        }
        reply_ephemeral(client, interaction, &format!("Added role <@&{role_id}>.")).await;
    }
}

fn render_welcome_template(tmpl: &str, user_mention: &str, server_name: &str) -> String {
    let mut out = String::with_capacity(tmpl.len());
    let mut rest = tmpl;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("{user}") {
            out.push_str(user_mention);
            rest = after;
        } else if let Some(after) = rest.strip_prefix("{server}") {
            out.push_str(server_name);
            rest = after;
        } else if let Some(ch) = rest.chars().next() {
            out.push(ch);
            rest = &rest[ch.len_utf8()..];
        }
    }
    out
}

async fn validate_role_safety(
    client: &dyn DiscordClient,
    guild_id: &str,
    role_id: &str,
) -> Result<(), String> {
    if !is_valid_snowflake(role_id) || role_id == guild_id {
        return Err("invalid role ID".to_string());
    }
    if guild_id.is_empty() {
        return Ok(());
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
            "role <@&{role_id}> has privileged permissions and cannot be self-assigned"
        ));
    }

    let bot_id = client.bot_user_id();
    if !bot_id.is_empty() {
        let owner_id_opt = match client.guild_owner_id(guild_id).await {
            Ok(owner_id) => Some(owner_id),
            Err(DiscordError::NilSession) => None,
            Err(err) => {
                return Err(format!("failed to verify server owner: {err}"));
            }
        };
        if owner_id_opt.as_deref() != Some(bot_id.as_str()) {
            match client.member_highest_role_position(guild_id, &bot_id).await {
                Ok((bot_pos, _)) => {
                    if bot_pos <= role.position {
                        return Err(format!("bot's highest role must be above <@&{role_id}>"));
                    }
                }
                Err(DiscordError::NilSession) => {}
                Err(err) => {
                    return Err(format!("failed to verify bot role hierarchy: {err}"));
                }
            }
        }
    }
    Ok(())
}

fn message_has_button_custom_id(msg: &Message, custom_id: &str) -> bool {
    if custom_id.is_empty() {
        return false;
    }
    for row in &msg.components {
        for comp in &row.components {
            if let Component::Button {
                custom_id: btn_id, ..
            } = comp
            {
                if btn_id == custom_id {
                    return true;
                }
            }
        }
    }
    false
}

fn parse_role_list(raw: &str) -> Result<Vec<String>, String> {
    let mut seen = HashSet::new();
    let mut roles = Vec::new();

    for part in raw.split(',') {
        let mut id = part.trim();
        id = id.strip_prefix("<@&").unwrap_or(id);
        id = id.strip_suffix('>').unwrap_or(id);
        let id = id.trim();
        if id.is_empty() {
            continue;
        }
        if !is_valid_snowflake(id) {
            return Err(format!("invalid role ID {id:?}"));
        }
        if seen.insert(id.to_string()) {
            roles.push(id.to_string());
        }
    }

    if roles.is_empty() {
        return Err("at least one role ID or mention is required".to_string());
    }
    if roles.len() > MAX_ROLE_MENU_BUTTONS {
        return Err("a role menu supports at most 25 roles".to_string());
    }
    Ok(roles)
}

fn enforce_onboarding_embed_bounds(embed: &mut Embed) {
    embed.title = truncate_runes(&embed.title, 256);
    embed.description = truncate_runes(&embed.description, 4096);
    embed.fields.truncate(25);
    for f in &mut embed.fields {
        f.name = truncate_runes(&f.name, 256);
        f.value = truncate_runes(&f.value, 1024);
    }
    if let Some(footer) = &mut embed.footer {
        footer.text = truncate_runes(&footer.text, 2048);
    }

    fn total_chars(embed: &Embed) -> usize {
        let mut total = embed.title.chars().count() + embed.description.chars().count();
        for f in &embed.fields {
            total += f.name.chars().count() + f.value.chars().count();
        }
        if let Some(footer) = &embed.footer {
            total += footer.text.chars().count();
        }
        total
    }

    fn trim_chars(s: &mut String, excess: &mut usize) {
        if *excess == 0 || s.is_empty() {
            return;
        }
        let before = s.chars().count();
        let target = before.saturating_sub(*excess);
        *s = truncate_runes(s, target);
        let after = s.chars().count();
        *excess = excess.saturating_sub(before - after);
    }

    let mut excess = total_chars(embed).saturating_sub(6000);
    if excess == 0 {
        return;
    }

    trim_chars(&mut embed.description, &mut excess);
    if let Some(footer) = &mut embed.footer {
        trim_chars(&mut footer.text, &mut excess);
    }
    for f in embed.fields.iter_mut().rev() {
        if excess == 0 {
            break;
        }
        trim_chars(&mut f.value, &mut excess);
        if excess == 0 {
            break;
        }
        trim_chars(&mut f.name, &mut excess);
    }
    trim_chars(&mut embed.title, &mut excess);
}
