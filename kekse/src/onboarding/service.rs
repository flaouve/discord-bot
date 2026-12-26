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
use crate::i18n::{pick, Locale};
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
        self.create_role_menu_for_guild_with_invoker_locale(
            client,
            guild_id,
            invoker,
            channel_id,
            title,
            raw_roles,
            Locale::En,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_role_menu_for_guild_with_invoker_locale(
        &self,
        client: &dyn DiscordClient,
        guild_id: &str,
        invoker: &str,
        channel_id: &str,
        title: &str,
        raw_roles: &str,
        locale: Locale,
    ) -> Result<String, String> {
        let role_ids = parse_role_list_localized(raw_roles, locale)?;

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
                            return Err(pick(
                                locale,
                                "bot lacks View Channel, Send Messages, or Embed Links permission in this channel",
                                "botun bu kanalda Kanalı Görüntüle, Mesaj Gönder veya Bağlantı Yerleştir izni yok",
                                "dem Bot fehlen die Berechtigungen Kanal ansehen, Nachrichten senden oder Links einbetten in diesem Kanal",
                            )
                            .to_string());
                        }
                    }
                    Err(DiscordError::NilSession) => {}
                    Err(err) => {
                        return Err(match locale {
                            Locale::En => {
                                format!("failed to verify bot permissions in channel: {err}")
                            }
                            Locale::Tr => {
                                format!("kanaldaki bot izinleri doğrulanamadı: {err}")
                            }
                            Locale::De => {
                                format!(
                                    "Bot-Berechtigungen im Kanal konnten nicht geprüft werden: {err}"
                                )
                            }
                        });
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

        let mut desc = String::from(pick(
            locale,
            "Click a button below to add or remove a role.\n",
            "Bir rol eklemek veya kaldırmak için aşağıdan bir düğmeye tıklayın.\n",
            "Klicke unten auf eine Schaltfläche, um eine Rolle hinzuzufügen oder zu entfernen.\n",
        ));
        let mut rows = Vec::new();
        for chunk in role_ids.chunks(MAX_BUTTONS_PER_ROW) {
            let mut buttons = Vec::with_capacity(chunk.len());
            for role_id in chunk {
                desc.push_str(&format!("\n• <@&{role_id}>"));
                let rname = client.role_name(guild_id, role_id);
                let label = if rname.trim().is_empty() {
                    format!("{} {role_id}", pick(locale, "Role", "Rol", "Rolle"))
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
            .map_err(|e| match locale {
                Locale::En => format!("failed to post role menu: {e}"),
                Locale::Tr => format!("rol menüsü gönderilemedi: {e}"),
                Locale::De => format!("Rollenmenü konnte nicht gepostet werden: {e}"),
            })?;

        Ok(pick(
            locale,
            "Role menu posted.",
            "Rol menüsü paylaşıldı.",
            "Rollenmenü gepostet.",
        )
        .to_string())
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
            let role_unsafe = match client
                .role_info(&event.guild_id, &settings.autorole_id)
                .await
            {
                Ok(role) => {
                    role.id == event.guild_id
                        || role.managed
                        || is_dangerous_role_permission(role.permissions)
                }
                Err(_) => false,
            };
            if role_unsafe {
                tracing::warn!(
                    guild_id = %event.guild_id,
                    user_id = %user.id,
                    role_id = %settings.autorole_id,
                    "skipping unsafe autorole assignment"
                );
            } else if let Err(err) = client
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
        let locale = Locale::from_interaction(interaction);
        let user_id = invoker_id(interaction);
        if interaction.guild_id.is_empty() || user_id.is_empty() {
            reply_ephemeral(
                client,
                interaction,
                pick(
                    locale,
                    "unable to identify guild or user",
                    "sunucu veya kullanıcı tanımlanamadı",
                    "Server oder Benutzer konnte nicht identifiziert werden",
                ),
            )
            .await;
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
            reply_ephemeral(
                client,
                interaction,
                pick(
                    locale,
                    "invalid role button",
                    "Geçersiz rol düğmesi.",
                    "Ungültige Rollen-Schaltfläche.",
                ),
            )
            .await;
            return;
        }
        let Some(msg) = interaction.message.as_ref() else {
            reply_ephemeral(
                client,
                interaction,
                pick(
                    locale,
                    "This role button is no longer valid.",
                    "Bu rol düğmesi artık geçerli değil.",
                    "Diese Rollen-Schaltfläche ist nicht mehr gültig.",
                ),
            )
            .await;
            return;
        };
        if !message_has_button_custom_id(msg, custom_id) {
            reply_ephemeral(
                client,
                interaction,
                pick(
                    locale,
                    "This role button is no longer valid.",
                    "Bu rol düğmesi artık geçerli değil.",
                    "Diese Rollen-Schaltfläche ist nicht mehr gültig.",
                ),
            )
            .await;
            return;
        }
        if validate_role_safety(client, &interaction.guild_id, role_id)
            .await
            .is_err()
        {
            reply_ephemeral(
                client,
                interaction,
                pick(
                    locale,
                    "This role cannot be self-assigned.",
                    "Bu rol kendi kendine alınamaz.",
                    "Diese Rolle kann nicht selbst zugewiesen werden.",
                ),
            )
            .await;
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
                    pick(
                        locale,
                        "Failed to verify your roles. Please try again.",
                        "Rolleriniz doğrulanamadı. Lütfen tekrar deneyin.",
                        "Deine Rollen konnten nicht geprüft werden. Bitte versuche es erneut.",
                    ),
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
                    pick(
                        locale,
                        "Failed to remove role. Please check bot permissions.",
                        "Rol kaldırılamadı. Lütfen bot izinlerini kontrol edin.",
                        "Rolle konnte nicht entfernt werden. Bitte prüfe die Bot-Berechtigungen.",
                    ),
                )
                .await;
                return;
            }
            let msg = match locale {
                Locale::En => format!("Removed role <@&{role_id}>."),
                Locale::Tr => format!("<@&{role_id}> rolü kaldırıldı."),
                Locale::De => format!("Rolle <@&{role_id}> entfernt."),
            };
            reply_ephemeral(client, interaction, &msg).await;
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
                pick(
                    locale,
                    "Failed to add role. Please check bot permissions.",
                    "Rol eklenemedi. Lütfen bot izinlerini kontrol edin.",
                    "Rolle konnte nicht hinzugefügt werden. Bitte prüfe die Bot-Berechtigungen.",
                ),
            )
            .await;
            return;
        }
        let msg = match locale {
            Locale::En => format!("Added role <@&{role_id}>."),
            Locale::Tr => format!("<@&{role_id}> rolü eklendi."),
            Locale::De => format!("Rolle <@&{role_id}> hinzugefügt."),
        };
        reply_ephemeral(client, interaction, &msg).await;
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

fn parse_role_list_localized(raw: &str, locale: Locale) -> Result<Vec<String>, String> {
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
            return Err(match locale {
                Locale::En => format!("invalid role ID {id:?}"),
                Locale::Tr => format!("geçersiz rol kimliği {id:?}"),
                Locale::De => format!("ungültige Rollen-ID {id:?}"),
            });
        }
        if seen.insert(id.to_string()) {
            roles.push(id.to_string());
        }
    }

    if roles.is_empty() {
        return Err(pick(
            locale,
            "at least one role ID or mention is required",
            "en az bir rol kimliği veya etiketi gereklidir",
            "mindestens eine Rollen-ID oder Erwähnung ist erforderlich",
        )
        .to_string());
    }
    if roles.len() > MAX_ROLE_MENU_BUTTONS {
        return Err(pick(
            locale,
            "a role menu supports at most 25 roles",
            "bir rol menüsü en fazla 25 rol destekler",
            "ein Rollenmenü unterstützt höchstens 25 Rollen",
        )
        .to_string());
    }
    Ok(roles)
}

fn enforce_onboarding_embed_bounds(embed: &mut Embed) {
    crate::bot::embed::sanitize_embed_bounds_with_order(
        embed,
        crate::bot::embed::EmbedTrimOrder::DescriptionFirst,
    );
}
