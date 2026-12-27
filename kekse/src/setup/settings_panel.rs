use std::collections::HashMap;
use std::sync::Arc;

use tracing::error;

use crate::bot::client::DiscordClient;
use crate::bot::embed::{apply_guild_theme, parse_hex_color, status_badge};
use crate::bot::permissions::{check_invoker_admin_or_owner, invoker_id, validate_assignable_role};
use crate::bot::router::{has_permission, reply_ephemeral};
use crate::bot::types::{
    ActionRow, ButtonStyle, ChannelType, Component, Embed, EmbedField, Interaction,
    InteractionResponse, InteractionResponseData, InteractionResponseType, ModalInputValue,
    Permissions, SelectMenuKind, SelectOption, TextInputStyle, EPHEMERAL_FLAG,
};
use crate::i18n::{pick, Locale};
use crate::snapshot::templates::all_templates;
use crate::store::{
    all_categories, ConfessionSettings, GuildSettings, LogSettings, TempVoiceSettings,
};
use crate::tempvoice::{
    sanitize_channel_name, validate_bitrate_kbps, validate_user_limit,
};

use super::service::{
    category_effective_enabled, sanitize_embed_bounds, truncate_summary, SetupService,
};

pub const SETTINGS_UI_PREFIX: &str = "settings_ui:";
pub const SETTINGS_MODAL_PREFIX: &str = "settings_modal:";

impl SetupService {
    /// Opens the interactive /settings dashboard at the requested section (default: overview).
    pub async fn handle_settings(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        if interaction.guild_id.is_empty() {
            return;
        }
        let locale = Locale::from_interaction(&interaction);
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "You do not have permission to manage server settings.",
                    "Sunucu ayarlarını yönetme yetkiniz yok.",
                    "Du hast keine Berechtigung, Servereinstellungen zu verwalten.",
                ),
            )
            .await;
            return;
        }
        let Some(data) = interaction.application_command_data() else {
            return;
        };

        let section = data
            .get_string("section")
            .map(|s| s.trim().to_lowercase())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "overview".to_string());

        if section == "logging" {
            self.open_log_panel(
                client,
                &interaction,
                InteractionResponseType::ChannelMessageWithSource,
            )
            .await;
            return;
        }
        if !is_valid_settings_section(&section) {
            let msg = match locale {
                Locale::En => format!("Unknown settings section {section:?}."),
                Locale::Tr => format!("Bilinmeyen ayarlar bölümü {section:?}."),
                Locale::De => format!("Unbekannter Einstellungsbereich {section:?}."),
            };
            reply_ephemeral(client.as_ref(), &interaction, &msg).await;
            return;
        }
        if is_feature_section(&section) {
            self.dispatch_feature_section(client.as_ref(), &interaction, &section, false)
                .await;
            return;
        }

        self.respond_settings_section(
            client,
            &interaction,
            &section,
            InteractionResponseType::ChannelMessageWithSource,
        )
        .await;
    }

    /// Handles interactive component callbacks prefixed with "settings_ui:".
    pub async fn handle_settings_component(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        if interaction.guild_id.is_empty() {
            return;
        }
        let locale = Locale::from_interaction(&interaction);
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "You do not have permission to manage server settings.",
                    "Sunucu ayarlarını yönetme yetkiniz yok.",
                    "Du hast keine Berechtigung, Servereinstellungen zu verwalten.",
                ),
            )
            .await;
            return;
        }
        let Some(data) = interaction.message_component_data() else {
            return;
        };

        let trimmed = data
            .custom_id
            .strip_prefix(SETTINGS_UI_PREFIX)
            .unwrap_or(&data.custom_id);
        let parts: Vec<&str> = trimmed.split(':').collect();
        let action = parts.first().copied().unwrap_or("");

        match action {
            "nav" => {
                let section = parts.get(1).copied().unwrap_or("");
                self.navigate_settings_section(client, &interaction, section)
                    .await;
            }
            "nav_select" => {
                let section = data
                    .values
                    .first()
                    .map(|s| s.trim().to_lowercase())
                    .unwrap_or_default();
                self.navigate_settings_section(client, &interaction, &section)
                    .await;
            }
            "mod_ch" => {
                if let Some(ch_id) = data
                    .values
                    .first()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                {
                    if !self
                        .mutate_guild_settings(client.as_ref(), &interaction, |cfg| {
                            cfg.modlog_channel_id = ch_id;
                        })
                        .await
                    {
                        return;
                    }
                }
                self.respond_settings_section(
                    client,
                    &interaction,
                    "moderation",
                    InteractionResponseType::UpdateMessage,
                )
                .await;
            }
            "mod_clear" => {
                if !self
                    .mutate_guild_settings(client.as_ref(), &interaction, |cfg| {
                        cfg.modlog_channel_id.clear();
                    })
                    .await
                {
                    return;
                }
                self.respond_settings_section(
                    client,
                    &interaction,
                    "moderation",
                    InteractionResponseType::UpdateMessage,
                )
                .await;
            }
            "onb_ch" => {
                if let Some(ch_id) = data
                    .values
                    .first()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                {
                    if !self
                        .mutate_guild_settings(client.as_ref(), &interaction, |cfg| {
                            cfg.welcome_channel_id = ch_id;
                        })
                        .await
                    {
                        return;
                    }
                }
                self.respond_settings_section(
                    client,
                    &interaction,
                    "onboarding",
                    InteractionResponseType::UpdateMessage,
                )
                .await;
            }
            "onb_role" => {
                if let Some(role_id) = data
                    .values
                    .first()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                {
                    if let Err(err) = validate_assignable_role(
                        client.as_ref(),
                        &interaction.guild_id,
                        &invoker_id(&interaction),
                        &role_id,
                    )
                    .await
                    {
                        reply_ephemeral(client.as_ref(), &interaction, &err).await;
                        return;
                    }
                    if !self
                        .mutate_guild_settings(client.as_ref(), &interaction, |cfg| {
                            cfg.autorole_id = role_id;
                        })
                        .await
                    {
                        return;
                    }
                }
                self.respond_settings_section(
                    client,
                    &interaction,
                    "onboarding",
                    InteractionResponseType::UpdateMessage,
                )
                .await;
            }
            "onb_clear_ch" => {
                if !self
                    .mutate_guild_settings(client.as_ref(), &interaction, |cfg| {
                        cfg.welcome_channel_id.clear();
                    })
                    .await
                {
                    return;
                }
                self.respond_settings_section(
                    client,
                    &interaction,
                    "onboarding",
                    InteractionResponseType::UpdateMessage,
                )
                .await;
            }
            "onb_clear_msg" => {
                if !self
                    .mutate_guild_settings(client.as_ref(), &interaction, |cfg| {
                        cfg.welcome_message.clear();
                    })
                    .await
                {
                    return;
                }
                self.respond_settings_section(
                    client,
                    &interaction,
                    "onboarding",
                    InteractionResponseType::UpdateMessage,
                )
                .await;
            }
            "onb_clear_role" => {
                if !self
                    .mutate_guild_settings(client.as_ref(), &interaction, |cfg| {
                        cfg.autorole_id.clear();
                    })
                    .await
                {
                    return;
                }
                self.respond_settings_section(
                    client,
                    &interaction,
                    "onboarding",
                    InteractionResponseType::UpdateMessage,
                )
                .await;
            }
            "onb_msg_modal" => {
                self.open_welcome_msg_modal(
                    client.as_ref(),
                    &interaction,
                    &format!("{SETTINGS_MODAL_PREFIX}welcome_msg"),
                )
                .await;
            }
            "app_modal" => {
                self.open_appearance_modal(
                    client.as_ref(),
                    &interaction,
                    &format!("{SETTINGS_MODAL_PREFIX}appearance"),
                )
                .await;
            }
            "app_reset" => {
                if !self
                    .mutate_guild_settings(client.as_ref(), &interaction, |cfg| {
                        cfg.embed_color.clear();
                        cfg.embed_footer.clear();
                        cfg.welcome_title.clear();
                        cfg.rules_title.clear();
                        cfg.modlog_title.clear();
                    })
                    .await
                {
                    return;
                }
                self.respond_settings_section(
                    client,
                    &interaction,
                    "appearance",
                    InteractionResponseType::UpdateMessage,
                )
                .await;
            }
            "prof_modal" => {
                self.open_profile_modal(
                    client.as_ref(),
                    &interaction,
                    &format!("{SETTINGS_MODAL_PREFIX}profile"),
                )
                .await;
            }
            "prof_reset" => {
                if let Err(err) = client
                    .guild_member_nickname(&interaction.guild_id, "@me", "")
                    .await
                {
                    let msg = match locale {
                        Locale::En => format!("Failed to reset bot server nickname: {err}"),
                        Locale::Tr => format!("Bot sunucu takma adı sıfırlanamadı: {err}"),
                        Locale::De => {
                            format!("Bot-Server-Nickname konnte nicht zurückgesetzt werden: {err}")
                        }
                    };
                    reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                    return;
                }
                if !self
                    .mutate_guild_settings(client.as_ref(), &interaction, |cfg| {
                        cfg.bot_nickname.clear();
                    })
                    .await
                {
                    return;
                }
                self.respond_settings_section(
                    client,
                    &interaction,
                    "profile",
                    InteractionResponseType::UpdateMessage,
                )
                .await;
            }
            "tv_creator" | "tv_category" | "tv_interface" => {
                let Some(tv_repo) = self.features().and_then(|d| d.temp_voice_repo.clone()) else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "TempVoice module is not configured.",
                            "TempVoice modülü yapılandırılmamış.",
                            "TempVoice-Modul ist nicht eingerichtet.",
                        ),
                    )
                    .await;
                    return;
                };
                if let Some(ch_id) = data
                    .values
                    .first()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                {
                    let _guard = self.guild_lock(&interaction.guild_id);
                    let _lock = _guard.lock().await;
                    let mut tv = match tv_repo.get_settings(&interaction.guild_id).await {
                        Ok(s) => s,
                        Err(err) => {
                            error!(guild_id = %interaction.guild_id, error = %err, "tempvoice: failed to load settings");
                            reply_ephemeral(
                                client.as_ref(),
                                &interaction,
                                pick(
                                    locale,
                                    "Failed to update TempVoice settings.",
                                    "TempVoice ayarları güncellenemedi.",
                                    "TempVoice-Einstellungen konnten nicht aktualisiert werden.",
                                ),
                            )
                            .await;
                            return;
                        }
                    };
                    match client.channel_guild_id(&ch_id).await {
                        Ok(owner_guild) if owner_guild == interaction.guild_id => {}
                        Err(crate::bot::client::DiscordError::NilSession) => {}
                        _ => {
                            reply_ephemeral(
                                client.as_ref(),
                                &interaction,
                                pick(
                                    locale,
                                    "Selected channel does not belong to this server.",
                                    "Seçilen kanal bu sunucuya ait değil.",
                                    "Der ausgewählte Kanal gehört nicht zu diesem Server.",
                                ),
                            )
                            .await;
                            return;
                        }
                    }
                    match action {
                        "tv_creator" => tv.creator_channel_id = ch_id,
                        "tv_category" => tv.category_id = ch_id,
                        "tv_interface" => {
                            if tv.interface_channel_id != ch_id {
                                tv.interface_channel_id = ch_id;
                                tv.interface_message_id.clear();
                            }
                        }
                        _ => {}
                    }
                    if let Err(err) = tv_repo.upsert_settings(&tv).await {
                        error!(guild_id = %interaction.guild_id, error = %err, "tempvoice: failed to save settings");
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            pick(
                                locale,
                                "Failed to save TempVoice settings.",
                                "TempVoice ayarları kaydedilemedi.",
                                "TempVoice-Einstellungen konnten nicht gespeichert werden.",
                            ),
                        )
                        .await;
                        return;
                    }
                }
                self.respond_settings_section(
                    client,
                    &interaction,
                    "tempvoice",
                    InteractionResponseType::UpdateMessage,
                )
                .await;
            }
            "tv_toggle" => {
                let Some(tv_repo) = self.features().and_then(|d| d.temp_voice_repo.clone()) else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "TempVoice module is not configured.",
                            "TempVoice modülü yapılandırılmamış.",
                            "TempVoice-Modul ist nicht eingerichtet.",
                        ),
                    )
                    .await;
                    return;
                };
                {
                    let _guard = self.guild_lock(&interaction.guild_id);
                    let _lock = _guard.lock().await;
                    let mut tv = match tv_repo.get_settings(&interaction.guild_id).await {
                        Ok(s) => s,
                        Err(err) => {
                            error!(guild_id = %interaction.guild_id, error = %err, "tempvoice: failed to load settings for toggle");
                            reply_ephemeral(
                                client.as_ref(),
                                &interaction,
                                pick(
                                    locale,
                                    "Failed to update TempVoice settings.",
                                    "TempVoice ayarları güncellenemedi.",
                                    "TempVoice-Einstellungen konnten nicht aktualisiert werden.",
                                ),
                            )
                            .await;
                            return;
                        }
                    };
                    tv.enabled = !tv.enabled;
                    if let Err(err) = tv_repo.upsert_settings(&tv).await {
                        error!(guild_id = %interaction.guild_id, error = %err, "tempvoice: failed to save toggled settings");
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            pick(
                                locale,
                                "Failed to save TempVoice settings.",
                                "TempVoice ayarları kaydedilemedi.",
                                "TempVoice-Einstellungen konnten nicht gespeichert werden.",
                            ),
                        )
                        .await;
                        return;
                    }
                }
                self.respond_settings_section(
                    client,
                    &interaction,
                    "tempvoice",
                    InteractionResponseType::UpdateMessage,
                )
                .await;
            }
            "tv_defaults" => {
                self.open_tempvoice_defaults_modal(
                    client.as_ref(),
                    &interaction,
                    &format!("{SETTINGS_MODAL_PREFIX}tv_defaults"),
                )
                .await;
            }
            "tv_panel" => {
                let Some(tv_svc) = self.features().and_then(|d| d.temp_voice_svc.clone()) else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "TempVoice module is not configured.",
                            "TempVoice modülü yapılandırılmamış.",
                            "TempVoice-Modul ist nicht eingerichtet.",
                        ),
                    )
                    .await;
                    return;
                };
                if let Err(err) = tv_svc
                    .publish_control_panel(client.as_ref(), &interaction.guild_id, locale)
                    .await
                {
                    reply_ephemeral(client.as_ref(), &interaction, &err.user_message(locale)).await;
                    return;
                }
                self.respond_settings_section(
                    client,
                    &interaction,
                    "tempvoice",
                    InteractionResponseType::UpdateMessage,
                )
                .await;
            }
            "confess_ch" | "confess_approval_ch" => {
                let Some(fun_repo) = self.features().and_then(|d| d.fun_repo.as_ref()) else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Confessions module is not configured.",
                            "İtiraf modülü yapılandırılmamış.",
                            "Geständnis-Modul ist nicht eingerichtet.",
                        ),
                    )
                    .await;
                    return;
                };
                if let Some(ch_id) = data
                    .values
                    .first()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                {
                    if let Ok(ch_guild) = client.channel_guild_id(&ch_id).await {
                        if !ch_guild.is_empty() && ch_guild != interaction.guild_id {
                            reply_ephemeral(
                                client.as_ref(),
                                &interaction,
                                pick(
                                    locale,
                                    "Selected channel must belong to this server.",
                                    "Seçilen kanal bu sunucuya ait olmalıdır.",
                                    "Der ausgewählte Kanal muss zu diesem Server gehören.",
                                ),
                            )
                            .await;
                            return;
                        }
                    }
                    let mut cfg = match fun_repo.get_confession_settings(&interaction.guild_id).await {
                        Ok(c) => c,
                        Err(err) => {
                            error!(guild_id = %interaction.guild_id, error = %err, "confess: failed to load settings");
                            reply_ephemeral(
                                client.as_ref(),
                                &interaction,
                                pick(
                                    locale,
                                    "Failed to load confession settings.",
                                    "İtiraf ayarları yüklenemedi.",
                                    "Geständniseinstellungen konnten nicht geladen werden.",
                                ),
                            )
                            .await;
                            return;
                        }
                    };
                    if action == "confess_ch" {
                        cfg.channel_id = ch_id;
                    } else {
                        cfg.approval_channel_id = ch_id;
                    }
                    if let Err(err) = fun_repo.upsert_confession_settings(cfg).await {
                        error!(guild_id = %interaction.guild_id, error = %err, "confess: failed to save settings");
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            pick(
                                locale,
                                "Failed to save confession settings.",
                                "İtiraf ayarları kaydedilemedi.",
                                "Geständniseinstellungen konnten nicht gespeichert werden.",
                            ),
                        )
                        .await;
                        return;
                    }
                }
                self.respond_settings_section(
                    client,
                    &interaction,
                    "confessions",
                    InteractionResponseType::UpdateMessage,
                )
                .await;
            }
            "confess_clear_approval" | "confess_toggle_approval" | "confess_toggle_replies" => {
                let Some(fun_repo) = self.features().and_then(|d| d.fun_repo.as_ref()) else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Confessions module is not configured.",
                            "İtiraf modülü yapılandırılmamış.",
                            "Geständnis-Modul ist nicht eingerichtet.",
                        ),
                    )
                    .await;
                    return;
                };
                let mut cfg = match fun_repo.get_confession_settings(&interaction.guild_id).await {
                    Ok(c) => c,
                    Err(err) => {
                        error!(guild_id = %interaction.guild_id, error = %err, "confess: failed to load settings");
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            pick(
                                locale,
                                "Failed to load confession settings.",
                                "İtiraf ayarları yüklenemedi.",
                                "Geständniseinstellungen konnten nicht geladen werden.",
                            ),
                        )
                        .await;
                        return;
                    }
                };
                match action {
                    "confess_clear_approval" => {
                        cfg.approval_channel_id.clear();
                        cfg.require_approval = false;
                    }
                    "confess_toggle_approval" => {
                        if !cfg.require_approval && cfg.approval_channel_id.is_empty() {
                            reply_ephemeral(
                                client.as_ref(),
                                &interaction,
                                pick(
                                    locale,
                                    "Select an approval channel before enabling approval mode.",
                                    "Onay modunu açmadan önce bir onay kanalı seçin.",
                                    "Wähle zuerst einen Freigabekanal, bevor du den Freigabemodus aktivierst.",
                                ),
                            )
                            .await;
                            return;
                        }
                        cfg.require_approval = !cfg.require_approval;
                    }
                    "confess_toggle_replies" => {
                        cfg.allow_replies = !cfg.allow_replies;
                    }
                    _ => {}
                }
                if let Err(err) = fun_repo.upsert_confession_settings(cfg).await {
                    error!(guild_id = %interaction.guild_id, error = %err, "confess: failed to save settings");
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Failed to save confession settings.",
                            "İtiraf ayarları kaydedilemedi.",
                            "Geständniseinstellungen konnten nicht gespeichert werden.",
                        ),
                    )
                    .await;
                    return;
                }
                self.respond_settings_section(
                    client,
                    &interaction,
                    "confessions",
                    InteractionResponseType::UpdateMessage,
                )
                .await;
            }
            _ => {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Unknown settings action.",
                        "Bilinmeyen ayarlar işlemi.",
                        "Unbekannte Einstellungsaktion.",
                    ),
                )
                .await;
            }
        }
    }

    /// Handles modal submissions prefixed with "settings_modal:".
    pub async fn handle_settings_modal(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        if interaction.guild_id.is_empty() {
            return;
        }
        let locale = Locale::from_interaction(&interaction);
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "You do not have permission to manage server settings.",
                    "Sunucu ayarlarını yönetme yetkiniz yok.",
                    "Du hast keine Berechtigung, Servereinstellungen zu verwalten.",
                ),
            )
            .await;
            return;
        }
        let Some(data) = interaction.modal_submit_data() else {
            return;
        };

        let fields = modal_field_values(&data.components);
        let modal_name = data
            .custom_id
            .strip_prefix(SETTINGS_MODAL_PREFIX)
            .unwrap_or(&data.custom_id);

        match modal_name {
            "welcome_msg" => {
                if !self
                    .apply_welcome_msg_modal(client.as_ref(), &interaction, &fields)
                    .await
                {
                    return;
                }
                self.respond_settings_section(
                    client,
                    &interaction,
                    "onboarding",
                    InteractionResponseType::UpdateMessage,
                )
                .await;
            }
            "appearance" => {
                if !self
                    .apply_appearance_modal(client.as_ref(), &interaction, &fields)
                    .await
                {
                    return;
                }
                self.respond_settings_section(
                    client,
                    &interaction,
                    "appearance",
                    InteractionResponseType::UpdateMessage,
                )
                .await;
            }
            "profile" => {
                if !self
                    .apply_profile_modal(client.as_ref(), &interaction, &fields)
                    .await
                {
                    return;
                }
                self.respond_settings_section(
                    client,
                    &interaction,
                    "profile",
                    InteractionResponseType::UpdateMessage,
                )
                .await;
            }
            "tv_defaults" => {
                if !self
                    .apply_tempvoice_defaults_modal(client.as_ref(), &interaction, &fields)
                    .await
                {
                    return;
                }
                self.respond_settings_section(
                    client,
                    &interaction,
                    "tempvoice",
                    InteractionResponseType::UpdateMessage,
                )
                .await;
            }
            _ => {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Unknown settings modal.",
                        "Bilinmeyen ayarlar formu.",
                        "Unbekanntes Einstellungsformular.",
                    ),
                )
                .await;
            }
        }
    }

    pub(crate) async fn open_welcome_msg_modal(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        custom_id: &str,
    ) {
        let locale = Locale::from_interaction(interaction);
        let Ok(cfg) = self.guilds.get(&interaction.guild_id).await else {
            reply_ephemeral(
                client,
                interaction,
                pick(
                    locale,
                    "Failed to load server settings.",
                    "Sunucu ayarları yüklenemedi.",
                    "Servereinstellungen konnten nicht geladen werden.",
                ),
            )
            .await;
            return;
        };
        self.respond_modal(
            client,
            interaction,
            custom_id,
            pick(
                locale,
                "Edit Welcome Message",
                "Karşılama Mesajını Düzenle",
                "Willkommensnachricht bearbeiten",
            ),
            vec![ActionRow {
                components: vec![Component::TextInput {
                    custom_id: "welcome_message".to_string(),
                    label: pick(
                        locale,
                        "Welcome Message ({user}, {server})",
                        "Karşılama Mesajı ({user}, {server})",
                        "Willkommensnachricht ({user}, {server})",
                    )
                    .to_string(),
                    style: TextInputStyle::Paragraph,
                    placeholder: pick(
                        locale,
                        "Welcome {user} to {server}!",
                        "Hoş geldin {user}, {server} sunucusuna!",
                        "Willkommen {user} auf {server}!",
                    )
                    .to_string(),
                    value: cfg.welcome_message,
                    required: false,
                    min_length: None,
                    max_length: Some(1000),
                }],
            }],
        )
        .await;
    }

    pub(crate) async fn open_appearance_modal(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        custom_id: &str,
    ) {
        let locale = Locale::from_interaction(interaction);
        let Ok(cfg) = self.guilds.get(&interaction.guild_id).await else {
            reply_ephemeral(
                client,
                interaction,
                pick(
                    locale,
                    "Failed to load server settings.",
                    "Sunucu ayarları yüklenemedi.",
                    "Servereinstellungen konnten nicht geladen werden.",
                ),
            )
            .await;
            return;
        };
        self.respond_modal(
            client,
            interaction,
            custom_id,
            pick(
                locale,
                "Edit Theme & Titles",
                "Tema ve Başlıkları Düzenle",
                "Design & Titel bearbeiten",
            ),
            vec![
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "color".to_string(),
                        label: pick(
                            locale,
                            "Embed Color (Hex, e.g. #FF5733)",
                            "Gömü Rengi (Hex, örn. #FF5733)",
                            "Embed-Farbe (Hex, z. B. #FF5733)",
                        )
                        .to_string(),
                        style: TextInputStyle::Short,
                        placeholder: format!("#{:06X}", self.default_embed_color),
                        value: cfg.embed_color,
                        required: false,
                        min_length: None,
                        max_length: Some(16),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "footer".to_string(),
                        label: pick(
                            locale,
                            "Embed Footer Text",
                            "Gömü Alt Bilgi Metni",
                            "Embed-Fußzeilentext",
                        )
                        .to_string(),
                        style: TextInputStyle::Short,
                        placeholder: pick(
                            locale,
                            "Leave empty to clear",
                            "Temizlemek için boş bırakın",
                            "Zum Leeren frei lassen",
                        )
                        .to_string(),
                        value: cfg.embed_footer,
                        required: false,
                        min_length: None,
                        max_length: Some(256),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "welcome_title".to_string(),
                        label: pick(
                            locale,
                            "Welcome Embed Title",
                            "Karşılama Gömü Başlığı",
                            "Willkommens-Embed-Titel",
                        )
                        .to_string(),
                        style: TextInputStyle::Short,
                        placeholder: pick(locale, "Welcome!", "Hoş Geldiniz!", "Willkommen!")
                            .to_string(),
                        value: cfg.welcome_title,
                        required: false,
                        min_length: None,
                        max_length: Some(128),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "rules_title".to_string(),
                        label: pick(
                            locale,
                            "Rules Embed Title",
                            "Kurallar Gömü Başlığı",
                            "Regeln-Embed-Titel",
                        )
                        .to_string(),
                        style: TextInputStyle::Short,
                        placeholder: pick(locale, "Server Rules", "Sunucu Kuralları", "Serverregeln")
                            .to_string(),
                        value: cfg.rules_title,
                        required: false,
                        min_length: None,
                        max_length: Some(128),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "modlog_title".to_string(),
                        label: pick(
                            locale,
                            "Modlog Title ({action})",
                            "Modlog Başlığı ({action})",
                            "Modlog-Titel ({action})",
                        )
                        .to_string(),
                        style: TextInputStyle::Short,
                        placeholder: pick(
                            locale,
                            "Moderation: {action}",
                            "Moderasyon: {action}",
                            "Moderation: {action}",
                        )
                        .to_string(),
                        value: cfg.modlog_title,
                        required: false,
                        min_length: None,
                        max_length: Some(128),
                    }],
                },
            ],
        )
        .await;
    }

    pub(crate) async fn open_profile_modal(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        custom_id: &str,
    ) {
        let locale = Locale::from_interaction(interaction);
        let Ok(cfg) = self.guilds.get(&interaction.guild_id).await else {
            reply_ephemeral(
                client,
                interaction,
                pick(
                    locale,
                    "Failed to load server settings.",
                    "Sunucu ayarları yüklenemedi.",
                    "Servereinstellungen konnten nicht geladen werden.",
                ),
            )
            .await;
            return;
        };
        self.respond_modal(
            client,
            interaction,
            custom_id,
            pick(
                locale,
                "Edit Bot Nickname",
                "Bot Takma Adını Düzenle",
                "Bot-Nickname bearbeiten",
            ),
            vec![ActionRow {
                components: vec![Component::TextInput {
                    custom_id: "nickname".to_string(),
                    label: pick(
                        locale,
                        "Bot Nickname (leave empty to reset)",
                        "Bot Takma Adı (sıfırlamak için boş bırakın)",
                        "Bot-Nickname (leer zum Zurücksetzen)",
                    )
                    .to_string(),
                    style: TextInputStyle::Short,
                    placeholder: self.bot_name.clone(),
                    value: cfg.bot_nickname,
                    required: false,
                    min_length: None,
                    max_length: Some(32),
                }],
            }],
        )
        .await;
    }

    pub(crate) async fn apply_welcome_msg_modal(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        fields: &HashMap<String, String>,
    ) -> bool {
        let msg = fields
            .get("welcome_message")
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        self.mutate_guild_settings(client, interaction, |cfg| {
            cfg.welcome_message = msg;
        })
        .await
    }

    pub(crate) async fn apply_appearance_modal(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        fields: &HashMap<String, String>,
    ) -> bool {
        let mut color = fields
            .get("color")
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        if !color.is_empty() {
            if let Err(err) = parse_hex_color(&color, self.default_embed_color) {
                reply_ephemeral(client, interaction, &err.to_string()).await;
                return false;
            }
            if !color.starts_with('#') {
                color = format!("#{color}");
            }
            color = color.to_uppercase();
        }
        let footer = fields
            .get("footer")
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let welcome_title = fields
            .get("welcome_title")
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let rules_title = fields
            .get("rules_title")
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let modlog_title = fields
            .get("modlog_title")
            .map(|s| s.trim().to_string())
            .unwrap_or_default();

        self.mutate_guild_settings(client, interaction, |cfg| {
            cfg.embed_color = color;
            cfg.embed_footer = footer;
            cfg.welcome_title = welcome_title;
            cfg.rules_title = rules_title;
            cfg.modlog_title = modlog_title;
        })
        .await
    }

    pub(crate) async fn apply_profile_modal(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        fields: &HashMap<String, String>,
    ) -> bool {
        let nick = fields
            .get("nickname")
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let locale = Locale::from_interaction(interaction);
        if let Err(err) = client
            .guild_member_nickname(&interaction.guild_id, "@me", &nick)
            .await
        {
            let msg = match locale {
                Locale::En => format!("Failed to update bot server profile: {err}"),
                Locale::Tr => format!("Bot sunucu profili güncellenemedi: {err}"),
                Locale::De => {
                    format!("Bot-Serverprofil konnte nicht aktualisiert werden: {err}")
                }
            };
            reply_ephemeral(client, interaction, &msg).await;
            return false;
        }
        self.mutate_guild_settings(client, interaction, |cfg| {
            cfg.bot_nickname = nick;
        })
        .await
    }

    pub(crate) async fn mutate_guild_settings<F>(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        f: F,
    ) -> bool
    where
        F: FnOnce(&mut GuildSettings),
    {
        let locale = Locale::from_interaction(interaction);
        let guild_mutex = self.guild_lock(&interaction.guild_id);
        let _guard = guild_mutex.lock().await;
        let Ok(mut cfg) = self.guilds.get(&interaction.guild_id).await else {
            reply_ephemeral(
                client,
                interaction,
                pick(
                    locale,
                    "Failed to load server settings.",
                    "Sunucu ayarları yüklenemedi.",
                    "Servereinstellungen konnten nicht geladen werden.",
                ),
            )
            .await;
            return false;
        };
        f(&mut cfg);
        if self.guilds.upsert(cfg).await.is_err() {
            reply_ephemeral(
                client,
                interaction,
                pick(
                    locale,
                    "Failed to save server settings.",
                    "Sunucu ayarları kaydedilemedi.",
                    "Servereinstellungen konnten nicht gespeichert werden.",
                ),
            )
            .await;
            return false;
        }
        true
    }

    async fn respond_modal(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        custom_id: &str,
        title: &str,
        components: Vec<ActionRow>,
    ) {
        if let Err(err) = client
            .interaction_respond(
                interaction,
                InteractionResponse {
                    kind: InteractionResponseType::Modal,
                    data: Some(InteractionResponseData {
                        custom_id: custom_id.to_string(),
                        title: title.to_string(),
                        components,
                        ..Default::default()
                    }),
                },
            )
            .await
        {
            error!(
                guild_id = %interaction.guild_id,
                custom_id = %custom_id,
                error = %err,
                "failed to send modal response"
            );
        }
    }

    async fn navigate_settings_section(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: &Interaction,
        section: &str,
    ) {
        let locale = Locale::from_interaction(interaction);
        if section == "logging" {
            self.open_log_panel(client, interaction, InteractionResponseType::UpdateMessage)
                .await;
            return;
        }
        if !is_valid_settings_section(section) {
            reply_ephemeral(
                client.as_ref(),
                interaction,
                pick(
                    locale,
                    "Unknown settings section.",
                    "Bilinmeyen ayarlar bölümü.",
                    "Unbekannter Einstellungsbereich.",
                ),
            )
            .await;
            return;
        }
        if is_feature_section(section) {
            self.dispatch_feature_section(client.as_ref(), interaction, section, true)
                .await;
            return;
        }
        self.respond_settings_section(
            client,
            interaction,
            section,
            InteractionResponseType::UpdateMessage,
        )
        .await;
    }

    async fn dispatch_feature_section(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        section: &str,
        update: bool,
    ) {
        let locale = Locale::from_interaction(interaction);
        let not_cfg = pick(
            locale,
            "That feature module is not configured.",
            "Bu özellik modülü yapılandırılmamış.",
            "Dieses Funktionsmodul ist nicht eingerichtet.",
        );
        if matches!(section, "snapshots" | "templates") {
            let actor_id = invoker_id(interaction);
            if let Err(err) =
                check_invoker_admin_or_owner(client, &interaction.guild_id, &actor_id).await
            {
                reply_ephemeral(client, interaction, &err).await;
                return;
            }
        }

        let Some(deps) = self.features() else {
            reply_ephemeral(client, interaction, not_cfg).await;
            return;
        };

        match section {
            "security" => {
                let Some(svc) = deps.security_svc.as_ref() else {
                    reply_ephemeral(client, interaction, not_cfg).await;
                    return;
                };
                svc.open_panel_at(client, interaction, "overview", update, "")
                    .await;
            }
            "bypass" => {
                let Some(svc) = deps.security_svc.as_ref() else {
                    reply_ephemeral(client, interaction, not_cfg).await;
                    return;
                };
                svc.open_bypass_panel(client, interaction, None, update, "")
                    .await;
            }
            "escalation" => {
                let Some(svc) = deps.escalation_svc.as_ref() else {
                    reply_ephemeral(client, interaction, not_cfg).await;
                    return;
                };
                svc.open_panel(client, interaction, update, "").await;
            }
            "tickets" => {
                let Some(svc) = deps.ticket_svc.as_ref() else {
                    reply_ephemeral(client, interaction, not_cfg).await;
                    return;
                };
                svc.open_manage_panel(client, interaction, update, "").await;
            }
            "snapshots" => {
                let Some(svc) = deps.snapshot_svc.as_ref() else {
                    reply_ephemeral(client, interaction, not_cfg).await;
                    return;
                };
                svc.open_panel(client, interaction, update, "").await;
            }
            "templates" => {
                let Some(svc) = deps.template_svc.as_ref() else {
                    reply_ephemeral(client, interaction, not_cfg).await;
                    return;
                };
                svc.open_panel(client, interaction, update, "").await;
            }
            "roles" => {
                let Some(svc) = deps.button_roles_svc.as_ref() else {
                    reply_ephemeral(client, interaction, not_cfg).await;
                    return;
                };
                svc.open_manage_panel(client, interaction, update, "").await;
            }
            "feedback" => {
                let Some(svc) = deps.feedback_svc.as_ref() else {
                    reply_ephemeral(client, interaction, not_cfg).await;
                    return;
                };
                svc.open_manage_panel(client, interaction, update, "").await;
            }
            _ => {
                reply_ephemeral(
                    client,
                    interaction,
                    pick(
                        locale,
                        "Unknown settings section.",
                        "Bilinmeyen ayarlar bölümü.",
                        "Unbekannter Einstellungsbereich.",
                    ),
                )
                .await;
            }
        }
    }

    async fn respond_settings_section(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: &Interaction,
        section: &str,
        resp_type: InteractionResponseType,
    ) {
        let locale = Locale::from_interaction(interaction);
        let Ok(cfg) = self.guilds.get(&interaction.guild_id).await else {
            reply_ephemeral(
                client.as_ref(),
                interaction,
                pick(
                    locale,
                    "Failed to load server settings.",
                    "Sunucu ayarları yüklenemedi.",
                    "Servereinstellungen konnten nicht geladen werden.",
                ),
            )
            .await;
            return;
        };

        let log_cfg = if let Some(logs) = &self.logs {
            logs.get(&interaction.guild_id).await.ok()
        } else {
            None
        };

        let (mut embed, components) = match section {
            "moderation" => self.build_settings_moderation(&cfg, locale),
            "onboarding" => self.build_settings_onboarding(&cfg, locale),
            "appearance" => self.build_settings_appearance(&cfg, locale),
            "profile" => self.build_settings_profile(&cfg, locale),
            "tempvoice" => {
                self.build_settings_tempvoice(&interaction.guild_id, locale)
                    .await
            }
            "confessions" => {
                self.build_settings_confessions(&interaction.guild_id, locale)
                    .await
            }
            _ => {
                self.build_settings_overview(
                    client.as_ref(),
                    &interaction.guild_id,
                    &cfg,
                    log_cfg.as_ref(),
                    locale,
                )
                .await
            }
        };

        apply_guild_theme(
            &mut embed,
            &cfg.embed_color,
            &cfg.embed_footer,
            self.default_embed_color,
        );
        sanitize_embed_bounds(&mut embed);

        if let Err(err) = client
            .interaction_respond(
                interaction,
                InteractionResponse {
                    kind: resp_type,
                    data: Some(InteractionResponseData {
                        embeds: vec![embed],
                        components,
                        flags: EPHEMERAL_FLAG,
                        ..Default::default()
                    }),
                },
            )
            .await
        {
            error!(
                guild_id = %interaction.guild_id,
                section = %section,
                error = %err,
                "failed to send settings dashboard response"
            );
        }
    }

    async fn build_settings_overview(
        &self,
        client: &dyn DiscordClient,
        guild_id: &str,
        cfg: &GuildSettings,
        log_cfg: Option<&LogSettings>,
        locale: Locale,
    ) -> (Embed, Vec<ActionRow>) {
        let not_set = pick(locale, "⚪ Not set", "⚪ Ayarlanmadı", "⚪ Nicht gesetzt");
        let default_lbl = pick(locale, "Default", "Varsayılan", "Standard");
        let guild_name = client.guild_name(guild_id);
        let mut desc = match locale {
            Locale::En => format!(
                "Select a category below to configure **{}** for this server.",
                self.bot_name
            ),
            Locale::Tr => format!(
                "Bu sunucuda **{}** ayarlarını yapılandırmak için aşağıdan bir kategori seçin.",
                self.bot_name
            ),
            Locale::De => format!(
                "Wähle unten eine Kategorie, um **{}** für diesen Server zu konfigurieren.",
                self.bot_name
            ),
        };
        if !guild_name.is_empty() {
            let server_lbl = pick(locale, "Server", "Sunucu", "Server");
            desc = format!("**{server_lbl}:** {guild_name}\n{desc}");
        }

        let mod_status = if cfg.modlog_channel_id.is_empty() {
            not_set.to_string()
        } else {
            format!("🟢 <#{}>", cfg.modlog_channel_id)
        };

        let wel_ch = if cfg.welcome_channel_id.is_empty() {
            not_set.to_string()
        } else {
            format!("🟢 <#{}>", cfg.welcome_channel_id)
        };
        let wel_msg = if cfg.welcome_message.is_empty() {
            not_set.to_string()
        } else {
            pick(
                locale,
                "🟢 Custom message set",
                "🟢 Özel mesaj ayarlandı",
                "🟢 Eigene Nachricht gesetzt",
            )
            .to_string()
        };
        let auto_role = if cfg.autorole_id.is_empty() {
            not_set.to_string()
        } else {
            format!("🟢 <@&{}>", cfg.autorole_id)
        };

        let color_status = if cfg.embed_color.is_empty() {
            format!("⚪ {default_lbl} (`#{:06X}`)", self.default_embed_color)
        } else {
            format!("🟢 `{}`", cfg.embed_color)
        };
        let footer_status = if cfg.embed_footer.is_empty() {
            not_set.to_string()
        } else {
            format!("🟢 {}", truncate_summary(&cfg.embed_footer, 60))
        };

        let nick_status = if cfg.bot_nickname.is_empty() {
            format!("⚪ {default_lbl} ({})", self.bot_name)
        } else {
            format!("🟢 **{}**", cfg.bot_nickname)
        };

        let mut fields = vec![
            EmbedField {
                name: pick(locale, "Moderation", "Moderasyon", "Moderation").to_string(),
                value: format!(
                    "{}: {mod_status}",
                    pick(locale, "Modlog Channel", "Modlog Kanalı", "Modlog-Kanal")
                ),
                inline: true,
            },
            EmbedField {
                name: pick(locale, "Bot Profile", "Bot Profili", "Bot-Profil").to_string(),
                value: format!(
                    "{}: {nick_status}",
                    pick(locale, "Nickname", "Takma Ad", "Nickname")
                ),
                inline: true,
            },
            EmbedField {
                name: pick(
                    locale,
                    "Appearance & Theme",
                    "Görünüm ve Tema",
                    "Erscheinungsbild & Design",
                )
                .to_string(),
                value: format!(
                    "{}: {color_status}\n{}: {footer_status}",
                    pick(locale, "Color", "Renk", "Farbe"),
                    pick(locale, "Footer", "Alt Bilgi", "Fußzeile")
                ),
                inline: true,
            },
            EmbedField {
                name: pick(locale, "Onboarding", "Karşılama", "Onboarding").to_string(),
                value: format!(
                    "{}: {wel_ch}\n{}: {wel_msg}\n{}: {auto_role}",
                    pick(locale, "Channel", "Kanal", "Kanal"),
                    pick(locale, "Message", "Mesaj", "Nachricht"),
                    pick(locale, "Autorole", "Otomatik Rol", "Autorolle")
                ),
                inline: false,
            },
        ];

        if let Some(lcfg) = log_cfg {
            let cats = all_categories();
            let enabled_cats = cats
                .iter()
                .filter(|&&c| category_effective_enabled(lcfg, c))
                .count();
            let log_ch = if !lcfg.single_channel_id.is_empty() {
                format!("🟢 <#{}>", lcfg.single_channel_id)
            } else if !cfg.modlog_channel_id.is_empty() {
                let fb = pick(
                    locale,
                    "modlog fallback",
                    "modlog yedeği",
                    "Modlog-Fallback",
                );
                format!("🟢 <#{}> ({fb})", cfg.modlog_channel_id)
            } else {
                not_set.to_string()
            };
            fields.push(EmbedField {
                name: pick(
                    locale,
                    "Event Logging",
                    "Olay Kayıtları",
                    "Ereignisprotokollierung",
                )
                .to_string(),
                value: format!(
                    "{}: `{}` | {}: **{}/{}** {}\n{}: {}",
                    pick(locale, "Routing", "Yönlendirme", "Weiterleitung"),
                    lcfg.routing_mode,
                    pick(locale, "Categories", "Kategoriler", "Kategorien"),
                    enabled_cats,
                    cats.len(),
                    pick(locale, "ON", "AÇIK", "AN"),
                    pick(locale, "Primary Channel", "Birincil Kanal", "Primärkanal"),
                    log_ch
                ),
                inline: false,
            });
        }

        if let Some(deps) = self.features() {
            let (mut enabled_modules, mut bypass_count, mut lockdown_active, mut esc_enabled) =
                (0usize, 0usize, false, false);
            if let Some(sec_repo) = deps.security_repo.as_ref() {
                if let Ok(sec) = sec_repo.get_settings(guild_id).await {
                    for on in [
                        sec.honeypot_enabled,
                        sec.link_filter_enabled,
                        sec.file_filter_enabled,
                        sec.anti_raid_enabled,
                        sec.anti_nuke_enabled,
                        sec.webhook_protection_enabled,
                    ] {
                        if on {
                            enabled_modules += 1;
                        }
                    }
                    lockdown_active = sec.lockdown_active;
                    esc_enabled = sec.escalation_enabled;
                }
                if let Ok(entries) = sec_repo.list_whitelist(guild_id).await {
                    bypass_count = entries.len();
                }
            }

            let tier_count = if let Some(esc_repo) = deps.escalation_repo.as_ref() {
                esc_repo
                    .list_tiers(guild_id)
                    .await
                    .map(|t| t.len())
                    .unwrap_or(0)
            } else {
                0
            };

            let ticket_cat_count = if let Some(tkt_repo) = deps.tickets_repo.as_ref() {
                tkt_repo
                    .list_categories(guild_id)
                    .await
                    .map(|c| c.len())
                    .unwrap_or(0)
            } else {
                0
            };

            let (snap_count, snap_limit) = if let Some(snap_repo) = deps.snapshots_repo.as_ref() {
                let count = snap_repo.list(guild_id).await.map(|s| s.len()).unwrap_or(0);
                (count, snap_repo.global_limit())
            } else {
                (0, 0)
            };

            let lockdown_str = if lockdown_active {
                pick(
                    locale,
                    "🔴 Lockdown ACTIVE",
                    "🔴 Kilitleme AKTİF",
                    "🔴 Lockdown AKTIV",
                )
            } else {
                pick(locale, "🟢 Normal", "🟢 Normal", "🟢 Normal")
            };
            fields.push(EmbedField {
                name: pick(
                    locale,
                    "Security & Protection",
                    "Güvenlik ve Koruma",
                    "Sicherheit & Schutz",
                )
                .to_string(),
                value: format!(
                    "{}: **{enabled_modules}/6** {} | {}: **{bypass_count}**\n{}: {lockdown_str}",
                    pick(locale, "Modules", "Modüller", "Module"),
                    pick(locale, "ON", "AÇIK", "AN"),
                    pick(locale, "Bypass", "İstisnalar", "Ausnahmen"),
                    pick(locale, "Status", "Durum", "Status")
                ),
                inline: true,
            });
            fields.push(EmbedField {
                name: pick(
                    locale,
                    "Escalation & Tickets",
                    "Kademelendirme ve Talepler",
                    "Eskalation & Tickets",
                )
                .to_string(),
                value: format!(
                    "{}: {} ({tier_count} {})\n{}: **{ticket_cat_count}**",
                    pick(locale, "Escalation", "Kademelendirme", "Eskalation"),
                    status_badge(esc_enabled),
                    pick(locale, "tiers", "seviye", "Stufen"),
                    pick(
                        locale,
                        "Ticket Categories",
                        "Talep Kategorileri",
                        "Ticket-Kategorien"
                    )
                ),
                inline: true,
            });
            fields.push(EmbedField {
                name: pick(
                    locale,
                    "Snapshots & Templates",
                    "Anlık Görüntüler ve Şablonlar",
                    "Snapshots & Vorlagen",
                )
                .to_string(),
                value: format!(
                    "{}: **{snap_count}/{snap_limit}**\n{}: **{}** {}",
                    pick(locale, "Snapshots", "Anlık Görüntüler", "Snapshots"),
                    pick(locale, "Templates", "Şablonlar", "Vorlagen"),
                    all_templates().len(),
                    pick(locale, "built-in", "yerleşik", "integriert")
                ),
                inline: true,
            });
            if let Some(tv_repo) = deps.temp_voice_repo.as_ref() {
                let tv_cfg = tv_repo
                    .get_settings(guild_id)
                    .await
                    .unwrap_or_else(|_| TempVoiceSettings::default_for(guild_id));
                let active_rooms = tv_repo
                    .list_channels(guild_id)
                    .await
                    .map(|c| c.len())
                    .unwrap_or(0);
                let creator_str = if tv_cfg.creator_channel_id.is_empty() {
                    not_set.to_string()
                } else {
                    format!("🟢 <#{}>", tv_cfg.creator_channel_id)
                };
                fields.push(EmbedField {
                    name: "TempVoice".to_string(),
                    value: format!(
                        "{}: {} | {}: **{active_rooms}**\n{}: {creator_str}",
                        pick(locale, "Status", "Durum", "Status"),
                        status_badge(tv_cfg.enabled),
                        pick(locale, "Active Rooms", "Aktif Odalar", "Aktive Räume"),
                        pick(locale, "Creator", "Oluşturma", "Ersteller")
                    ),
                    inline: true,
                });
            }
            if let Some(br_repo) = deps.button_roles_repo.as_ref() {
                let panel_count = br_repo
                    .list_panels(guild_id)
                    .await
                    .map(|p| p.len())
                    .unwrap_or(0);
                let link_count = br_repo
                    .list_links(guild_id)
                    .await
                    .map(|l| l.len())
                    .unwrap_or(0);
                fields.push(EmbedField {
                    name: pick(locale, "Button Roles", "Buton Rolleri", "Rollen-Buttons")
                        .to_string(),
                    value: format!(
                        "{}: **{panel_count}** | {}: **{link_count}**",
                        pick(locale, "Panels", "Paneller", "Panels"),
                        pick(locale, "Links", "Bağlantılar", "Verknüpfungen")
                    ),
                    inline: true,
                });
            }
            if let Some(fun_repo) = deps.fun_repo.as_ref() {
                let c_cfg = fun_repo
                    .get_confession_settings(guild_id)
                    .await
                    .unwrap_or_else(|_| ConfessionSettings {
                        guild_id: guild_id.to_string(),
                        next_number: 1,
                        ..Default::default()
                    });
                let ch_str = if c_cfg.channel_id.is_empty() {
                    not_set.to_string()
                } else {
                    format!("🟢 <#{}>", c_cfg.channel_id)
                };
                fields.push(EmbedField {
                    name: pick(locale, "Confessions", "İtiraflar", "Geständnisse").to_string(),
                    value: format!(
                        "{}: {ch_str} | {}: {}",
                        pick(locale, "Channel", "Kanal", "Kanal"),
                        pick(locale, "Approval", "Onay", "Freigabe"),
                        status_badge(c_cfg.require_approval)
                    ),
                    inline: true,
                });
            }
        }

        let embed = Embed {
            title: match locale {
                Locale::En => format!("{} Settings — Overview", self.bot_name),
                Locale::Tr => format!("{} Ayarlar — Genel Bakış", self.bot_name),
                Locale::De => format!("{} Einstellungen — Übersicht", self.bot_name),
            },
            description: desc,
            fields,
            ..Default::default()
        };

        let mut components = vec![ActionRow {
            components: vec![
                Component::Button {
                    label: pick(locale, "Moderation", "Moderasyon", "Moderation").to_string(),
                    style: ButtonStyle::Primary,
                    custom_id: format!("{SETTINGS_UI_PREFIX}nav:moderation"),
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    label: pick(locale, "Onboarding", "Karşılama", "Onboarding").to_string(),
                    style: ButtonStyle::Primary,
                    custom_id: format!("{SETTINGS_UI_PREFIX}nav:onboarding"),
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    label: pick(locale, "Appearance", "Görünüm", "Design").to_string(),
                    style: ButtonStyle::Primary,
                    custom_id: format!("{SETTINGS_UI_PREFIX}nav:appearance"),
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    label: pick(locale, "Bot Profile", "Bot Profili", "Bot-Profil").to_string(),
                    style: ButtonStyle::Primary,
                    custom_id: format!("{SETTINGS_UI_PREFIX}nav:profile"),
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    label: pick(locale, "Event Logging", "Olay Kayıtları", "Protokollierung")
                        .to_string(),
                    style: ButtonStyle::Primary,
                    custom_id: format!("{SETTINGS_UI_PREFIX}nav:logging"),
                    disabled: false,
                    url: None,
                },
            ],
        }];

        if self.features().is_some() {
            components.push(ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::String,
                    custom_id: format!("{SETTINGS_UI_PREFIX}nav_select"),
                    placeholder: pick(
                        locale,
                        "Open Protection & Management panel...",
                        "Koruma ve Yönetim panelini aç...",
                        "Schutz- & Verwaltungspanel öffnen...",
                    )
                    .to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options: vec![
                        SelectOption {
                            label: pick(
                                locale,
                                "Security & Filters",
                                "Güvenlik ve Filtreler",
                                "Sicherheit & Filter",
                            )
                            .to_string(),
                            value: "security".to_string(),
                            description: pick(
                                locale,
                                "Filters, anti-raid, anti-nuke, quarantine & jail",
                                "Filtreler, anti-raid, anti-nuke, karantina ve hapis",
                                "Filter, Anti-Raid, Anti-Nuke, Quarantäne & Jail",
                            )
                            .to_string(),
                            default: false,
                        },
                        SelectOption {
                            label: pick(
                                locale,
                                "Security Bypass",
                                "Güvenlik İstisnaları",
                                "Sicherheitsausnahmen",
                            )
                            .to_string(),
                            value: "bypass".to_string(),
                            description: pick(
                                locale,
                                "Manage role and user bypass/whitelist entries",
                                "Rol ve kullanıcı istisna/beyaz liste kayıtlarını yönet",
                                "Rollen- und Benutzer-Ausnahmen verwalten",
                            )
                            .to_string(),
                            default: false,
                        },
                        SelectOption {
                            label: pick(locale, "Escalation", "Kademelendirme", "Eskalation")
                                .to_string(),
                            value: "escalation".to_string(),
                            description: pick(
                                locale,
                                "Points, decay rate, rule weights & punishment tiers",
                                "Puanlar, düşüş oranı, kural ağırlıkları ve ceza seviyeleri",
                                "Punkte, Abbau, Regelgewichte & Strafstufen",
                            )
                            .to_string(),
                            default: false,
                        },
                        SelectOption {
                            label: pick(
                                locale,
                                "Support Tickets",
                                "Destek Talepleri",
                                "Support-Tickets",
                            )
                            .to_string(),
                            value: "tickets".to_string(),
                            description: pick(
                                locale,
                                "Categories, modal forms & ticket panel publisher",
                                "Kategoriler, form alanları ve talep paneli yayınlayıcı",
                                "Kategorien, Formulare & Ticket-Panel-Veröffentlichung",
                            )
                            .to_string(),
                            default: false,
                        },
                        SelectOption {
                            label: pick(
                                locale,
                                "Server Snapshots",
                                "Anlık Görüntüler",
                                "Server-Snapshots",
                            )
                            .to_string(),
                            value: "snapshots".to_string(),
                            description: pick(
                                locale,
                                "Create, inspect, restore & configure quotas (Admin)",
                                "Oluştur, incele, geri yükle ve kotaları ayarla (Yönetici)",
                                "Erstellen, prüfen, wiederherstellen & Quotas (Admin)",
                            )
                            .to_string(),
                            default: false,
                        },
                        SelectOption {
                            label: pick(
                                locale,
                                "Server Templates",
                                "Sunucu Şablonları",
                                "Server-Vorlagen",
                            )
                            .to_string(),
                            value: "templates".to_string(),
                            description: pick(
                                locale,
                                "Preview and apply built-in server blueprints (Admin)",
                                "Yerleşik sunucu şablonlarını önizle ve uygula (Yönetici)",
                                "Integrierte Server-Vorlagen ansehen & anwenden (Admin)",
                            )
                            .to_string(),
                            default: false,
                        },
                        SelectOption {
                            label: pick(locale, "Button Roles", "Buton Rolleri", "Rollen-Buttons")
                                .to_string(),
                            value: "roles".to_string(),
                            description: pick(
                                locale,
                                "Self-assignable button role embeds and linked roles (Owner)",
                                "Kendi kendine atanan buton rolleri ve bağlı roller (Sahip)",
                                "Selbst zuweisbare Rollen-Buttons & Verknüpfungen (Besitzer)",
                            )
                            .to_string(),
                            default: false,
                        },
                        SelectOption {
                            label: pick(locale, "Feedback", "Geri Bildirim", "Feedback")
                                .to_string(),
                            value: "feedback".to_string(),
                            description: pick(
                                locale,
                                "Configure feedback channel and review recent submissions",
                                "Geri bildirim kanalını ayarla ve son gönderimleri incele",
                                "Feedback-Kanal einrichten und Einsendungen prüfen",
                            )
                            .to_string(),
                            default: false,
                        },
                        SelectOption {
                            label: "TempVoice".to_string(),
                            value: "tempvoice".to_string(),
                            description: pick(
                                locale,
                                "Configure Join-to-Create voice channels and control panel",
                                "Katıl-Oluştur ses kanallarını ve kontrol panelini ayarla",
                                "Join-to-Create Sprachkanäle und Bedienfeld einrichten",
                            )
                            .to_string(),
                            default: false,
                        },
                        SelectOption {
                            label: pick(locale, "Confessions", "İtiraflar", "Geständnisse")
                                .to_string(),
                            value: "confessions".to_string(),
                            description: pick(
                                locale,
                                "Anonymous confession channel, approval queue & replies",
                                "Anonim itiraf kanalı, onay sırası ve yanıt ayarları",
                                "Anonymer Geständniskanal, Freigabe & Antworten",
                            )
                            .to_string(),
                            default: false,
                        },
                    ],
                    channel_types: Vec::new(),
                    disabled: false,
                }],
            });
            components.push(ActionRow {
                components: vec![
                    Component::Button {
                        label: pick(locale, "Security", "Güvenlik", "Sicherheit").to_string(),
                        style: ButtonStyle::Secondary,
                        custom_id: format!("{SETTINGS_UI_PREFIX}nav:security"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: pick(locale, "Bypass", "İstisna", "Ausnahmen").to_string(),
                        style: ButtonStyle::Secondary,
                        custom_id: format!("{SETTINGS_UI_PREFIX}nav:bypass"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: pick(locale, "Escalation", "Kademe", "Eskalation").to_string(),
                        style: ButtonStyle::Secondary,
                        custom_id: format!("{SETTINGS_UI_PREFIX}nav:escalation"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: pick(locale, "Tickets", "Talepler", "Tickets").to_string(),
                        style: ButtonStyle::Secondary,
                        custom_id: format!("{SETTINGS_UI_PREFIX}nav:tickets"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: pick(locale, "Snapshots", "Görüntüler", "Snapshots").to_string(),
                        style: ButtonStyle::Secondary,
                        custom_id: format!("{SETTINGS_UI_PREFIX}nav:snapshots"),
                        disabled: false,
                        url: None,
                    },
                ],
            });
        }

        (embed, components)
    }

    fn build_settings_moderation(
        &self,
        cfg: &GuildSettings,
        locale: Locale,
    ) -> (Embed, Vec<ActionRow>) {
        let not_set = pick(locale, "⚪ Not set", "⚪ Ayarlanmadı", "⚪ Nicht gesetzt");
        let ch_status = if cfg.modlog_channel_id.is_empty() {
            not_set.to_string()
        } else {
            format!("🟢 <#{}>", cfg.modlog_channel_id)
        };

        let embed = Embed {
            title: match locale {
                Locale::En => format!("{} Settings — Moderation", self.bot_name),
                Locale::Tr => format!("{} Ayarlar — Moderasyon", self.bot_name),
                Locale::De => format!("{} Einstellungen — Moderation", self.bot_name),
            },
            description: pick(
                locale,
                "Configure the default moderation audit-log channel. For per-event or per-category log routing, use **Event Logging**.",
                "Varsayılan moderasyon denetim kaydı kanalını ayarlayın. Olay veya kategori bazlı yönlendirme için **Olay Kayıtları** bölümünü kullanın.",
                "Konfiguriere den Standard-Moderations-Logkanal. Für Ereignis- oder Kategorie-Routing nutze **Ereignisprotokollierung**.",
            )
            .to_string(),
            fields: vec![EmbedField {
                name: pick(locale, "Modlog Channel", "Modlog Kanalı", "Modlog-Kanal").to_string(),
                value: ch_status,
                inline: false,
            }],
            ..Default::default()
        };

        let components = vec![
            ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::Channel,
                    custom_id: format!("{SETTINGS_UI_PREFIX}mod_ch"),
                    placeholder: pick(
                        locale,
                        "Select moderation log channel",
                        "Moderasyon kayıt kanalını seçin",
                        "Moderationslog-Kanal auswählen",
                    )
                    .to_string(),
                    min_values: None,
                    max_values: None,
                    options: Vec::new(),
                    channel_types: vec![ChannelType::GuildText],
                    disabled: false,
                }],
            },
            ActionRow {
                components: vec![
                    Component::Button {
                        label: pick(
                            locale,
                            "Clear Modlog Channel",
                            "Modlog Kanalını Temizle",
                            "Modlog-Kanal leeren",
                        )
                        .to_string(),
                        style: ButtonStyle::Danger,
                        custom_id: format!("{SETTINGS_UI_PREFIX}mod_clear"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: pick(
                            locale,
                            "Back to Overview",
                            "Genel Bakışa Dön",
                            "Zurück zur Übersicht",
                        )
                        .to_string(),
                        style: ButtonStyle::Secondary,
                        custom_id: format!("{SETTINGS_UI_PREFIX}nav:overview"),
                        disabled: false,
                        url: None,
                    },
                ],
            },
        ];

        (embed, components)
    }

    fn build_settings_onboarding(
        &self,
        cfg: &GuildSettings,
        locale: Locale,
    ) -> (Embed, Vec<ActionRow>) {
        let not_set = pick(locale, "⚪ Not set", "⚪ Ayarlanmadı", "⚪ Nicht gesetzt");
        let ch_status = if cfg.welcome_channel_id.is_empty() {
            not_set.to_string()
        } else {
            format!("🟢 <#{}>", cfg.welcome_channel_id)
        };
        let msg_status = if cfg.welcome_message.is_empty() {
            not_set.to_string()
        } else {
            format!("🟢 {}", truncate_summary(&cfg.welcome_message, 200))
        };
        let role_status = if cfg.autorole_id.is_empty() {
            not_set.to_string()
        } else {
            format!("🟢 <@&{}>", cfg.autorole_id)
        };

        let embed = Embed {
            title: match locale {
                Locale::En => format!("{} Settings — Onboarding", self.bot_name),
                Locale::Tr => format!("{} Ayarlar — Karşılama", self.bot_name),
                Locale::De => format!("{} Einstellungen — Onboarding", self.bot_name),
            },
            description: pick(
                locale,
                "Configure welcome messages and automatic role assignment for new members.",
                "Yeni üyeler için karşılama mesajlarını ve otomatik rol atamasını ayarlayın.",
                "Konfiguriere Willkommensnachrichten und automatische Rollenvergabe für neue Mitglieder.",
            )
            .to_string(),
            fields: vec![
                EmbedField {
                    name: pick(locale, "Welcome Channel", "Karşılama Kanalı", "Willkommenskanal")
                        .to_string(),
                    value: ch_status,
                    inline: true,
                },
                EmbedField {
                    name: pick(locale, "Autorole", "Otomatik Rol", "Autorolle").to_string(),
                    value: role_status,
                    inline: true,
                },
                EmbedField {
                    name: pick(
                        locale,
                        "Welcome Message",
                        "Karşılama Mesajı",
                        "Willkommensnachricht",
                    )
                    .to_string(),
                    value: msg_status,
                    inline: false,
                },
            ],
            ..Default::default()
        };

        let components = vec![
            ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::Channel,
                    custom_id: format!("{SETTINGS_UI_PREFIX}onb_ch"),
                    placeholder: pick(
                        locale,
                        "Select welcome channel",
                        "Karşılama kanalını seçin",
                        "Willkommenskanal auswählen",
                    )
                    .to_string(),
                    min_values: None,
                    max_values: None,
                    options: Vec::new(),
                    channel_types: vec![ChannelType::GuildText],
                    disabled: false,
                }],
            },
            ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::Role,
                    custom_id: format!("{SETTINGS_UI_PREFIX}onb_role"),
                    placeholder: pick(
                        locale,
                        "Select autorole for new members",
                        "Yeni üyeler için otomatik rol seçin",
                        "Autorolle für neue Mitglieder auswählen",
                    )
                    .to_string(),
                    min_values: None,
                    max_values: None,
                    options: Vec::new(),
                    channel_types: Vec::new(),
                    disabled: false,
                }],
            },
            ActionRow {
                components: vec![
                    Component::Button {
                        label: pick(
                            locale,
                            "Edit Welcome Message",
                            "Karşılama Mesajını Düzenle",
                            "Willkommensnachricht ändern",
                        )
                        .to_string(),
                        style: ButtonStyle::Primary,
                        custom_id: format!("{SETTINGS_UI_PREFIX}onb_msg_modal"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: pick(locale, "Clear Channel", "Kanalı Temizle", "Kanal leeren")
                            .to_string(),
                        style: ButtonStyle::Danger,
                        custom_id: format!("{SETTINGS_UI_PREFIX}onb_clear_ch"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: pick(locale, "Clear Message", "Mesajı Temizle", "Nachricht leeren")
                            .to_string(),
                        style: ButtonStyle::Danger,
                        custom_id: format!("{SETTINGS_UI_PREFIX}onb_clear_msg"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: pick(
                            locale,
                            "Clear Autorole",
                            "Otomatik Rolü Temizle",
                            "Autorolle leeren",
                        )
                        .to_string(),
                        style: ButtonStyle::Danger,
                        custom_id: format!("{SETTINGS_UI_PREFIX}onb_clear_role"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: pick(
                            locale,
                            "Back to Overview",
                            "Genel Bakışa Dön",
                            "Zurück zur Übersicht",
                        )
                        .to_string(),
                        style: ButtonStyle::Secondary,
                        custom_id: format!("{SETTINGS_UI_PREFIX}nav:overview"),
                        disabled: false,
                        url: None,
                    },
                ],
            },
        ];

        (embed, components)
    }

    fn build_settings_appearance(
        &self,
        cfg: &GuildSettings,
        locale: Locale,
    ) -> (Embed, Vec<ActionRow>) {
        let not_set = pick(locale, "Not set", "Ayarlanmadı", "Nicht gesetzt");
        let default_word = pick(locale, "default", "varsayılan", "Standard");
        let val = |v: &str, fallback: &str| {
            if v.is_empty() {
                format!("⚪ {fallback}")
            } else {
                format!("🟢 {v}")
            }
        };

        let embed = Embed {
            title: match locale {
                Locale::En => format!("{} Settings — Appearance & Theme", self.bot_name),
                Locale::Tr => format!("{} Ayarlar — Görünüm ve Tema", self.bot_name),
                Locale::De => format!(
                    "{} Einstellungen — Erscheinungsbild & Design",
                    self.bot_name
                ),
            },
            description: pick(
                locale,
                "Customize the embed color, footer, and localized titles used across bot responses.",
                "Bot yanıtlarında kullanılan gömü rengini, alt bilgiyi ve başlıkları özelleştirin.",
                "Passe Embed-Farbe, Fußzeile und Titel für Bot-Antworten an.",
            )
            .to_string(),
            fields: vec![
                EmbedField {
                    name: pick(locale, "Embed Color", "Gömü Rengi", "Embed-Farbe").to_string(),
                    value: val(
                        &cfg.embed_color,
                        &format!("#{:06X} ({default_word})", self.default_embed_color),
                    ),
                    inline: true,
                },
                EmbedField {
                    name: pick(locale, "Embed Footer", "Gömü Alt Bilgisi", "Embed-Fußzeile")
                        .to_string(),
                    value: val(&cfg.embed_footer, not_set),
                    inline: true,
                },
                EmbedField {
                    name: pick(locale, "Welcome Title", "Karşılama Başlığı", "Willkommenstitel")
                        .to_string(),
                    value: val(
                        &cfg.welcome_title,
                        &format!(
                            "{} ({default_word})",
                            pick(locale, "Welcome!", "Hoş Geldiniz!", "Willkommen!")
                        ),
                    ),
                    inline: false,
                },
                EmbedField {
                    name: pick(locale, "Rules Title", "Kurallar Başlığı", "Regeltitel").to_string(),
                    value: val(
                        &cfg.rules_title,
                        &format!(
                            "{} ({default_word})",
                            pick(locale, "Server Rules", "Sunucu Kuralları", "Serverregeln")
                        ),
                    ),
                    inline: true,
                },
                EmbedField {
                    name: pick(locale, "Modlog Title", "Modlog Başlığı", "Modlog-Titel")
                        .to_string(),
                    value: val(
                        &cfg.modlog_title,
                        &format!(
                            "{} ({default_word})",
                            pick(
                                locale,
                                "Moderation: {action}",
                                "Moderasyon: {action}",
                                "Moderation: {action}"
                            )
                        ),
                    ),
                    inline: true,
                },
            ],
            ..Default::default()
        };

        let components = vec![ActionRow {
            components: vec![
                Component::Button {
                    label: pick(
                        locale,
                        "Edit Theme & Titles",
                        "Tema ve Başlıkları Düzenle",
                        "Design & Titel ändern",
                    )
                    .to_string(),
                    style: ButtonStyle::Primary,
                    custom_id: format!("{SETTINGS_UI_PREFIX}app_modal"),
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    label: pick(locale, "Reset Theme", "Temayı Sıfırla", "Design zurücksetzen")
                        .to_string(),
                    style: ButtonStyle::Danger,
                    custom_id: format!("{SETTINGS_UI_PREFIX}app_reset"),
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    label: pick(
                        locale,
                        "Back to Overview",
                        "Genel Bakışa Dön",
                        "Zurück zur Übersicht",
                    )
                    .to_string(),
                    style: ButtonStyle::Secondary,
                    custom_id: format!("{SETTINGS_UI_PREFIX}nav:overview"),
                    disabled: false,
                    url: None,
                },
            ],
        }];

        (embed, components)
    }

    fn build_settings_profile(
        &self,
        cfg: &GuildSettings,
        locale: Locale,
    ) -> (Embed, Vec<ActionRow>) {
        let default_lbl = pick(locale, "Default", "Varsayılan", "Standard");
        let nick_status = if cfg.bot_nickname.is_empty() {
            format!("⚪ {default_lbl} ({})", self.bot_name)
        } else {
            format!("🟢 **{}**", cfg.bot_nickname)
        };

        let embed = Embed {
            title: match locale {
                Locale::En => format!("{} Settings — Bot Profile", self.bot_name),
                Locale::Tr => format!("{} Ayarlar — Bot Profili", self.bot_name),
                Locale::De => format!("{} Einstellungen — Bot-Profil", self.bot_name),
            },
            description: match locale {
                Locale::En => format!(
                    "Customize how **{}** appears in this server.",
                    self.bot_name
                ),
                Locale::Tr => format!(
                    "**{}** botunun bu sunucuda nasıl göründüğünü özelleştirin.",
                    self.bot_name
                ),
                Locale::De => format!(
                    "Passe an, wie **{}** auf diesem Server erscheint.",
                    self.bot_name
                ),
            },
            fields: vec![EmbedField {
                name: pick(locale, "Server Nickname", "Sunucu Takma Adı", "Server-Nickname")
                    .to_string(),
                value: nick_status,
                inline: false,
            }],
            ..Default::default()
        };

        let components = vec![ActionRow {
            components: vec![
                Component::Button {
                    label: pick(
                        locale,
                        "Edit Bot Nickname",
                        "Bot Takma Adını Düzenle",
                        "Bot-Nickname ändern",
                    )
                    .to_string(),
                    style: ButtonStyle::Primary,
                    custom_id: format!("{SETTINGS_UI_PREFIX}prof_modal"),
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    label: pick(
                        locale,
                        "Reset Nickname",
                        "Takma Adı Sıfırla",
                        "Nickname zurücksetzen",
                    )
                    .to_string(),
                    style: ButtonStyle::Danger,
                    custom_id: format!("{SETTINGS_UI_PREFIX}prof_reset"),
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    label: pick(
                        locale,
                        "Back to Overview",
                        "Genel Bakışa Dön",
                        "Zurück zur Übersicht",
                    )
                    .to_string(),
                    style: ButtonStyle::Secondary,
                    custom_id: format!("{SETTINGS_UI_PREFIX}nav:overview"),
                    disabled: false,
                    url: None,
                },
            ],
        }];

        (embed, components)
    }

    async fn build_settings_tempvoice(
        &self,
        guild_id: &str,
        locale: Locale,
    ) -> (Embed, Vec<ActionRow>) {
        let not_set = pick(locale, "⚪ Not set", "⚪ Ayarlanmadı", "⚪ Nicht gesetzt");
        let (tv_cfg, active_rooms) = if let Some(tv_repo) =
            self.features().and_then(|d| d.temp_voice_repo.as_ref())
        {
            let cfg = tv_repo
                .get_settings(guild_id)
                .await
                .unwrap_or_else(|_| TempVoiceSettings::default_for(guild_id));
            let active = tv_repo
                .list_channels(guild_id)
                .await
                .map(|c| c.len())
                .unwrap_or(0);
            (cfg, active)
        } else {
            (TempVoiceSettings::default_for(guild_id), 0)
        };

        let creator_str = if tv_cfg.creator_channel_id.is_empty() {
            not_set.to_string()
        } else {
            format!("🟢 <#{}>", tv_cfg.creator_channel_id)
        };
        let category_str = if tv_cfg.category_id.is_empty() {
            not_set.to_string()
        } else {
            format!("🟢 <#{}>", tv_cfg.category_id)
        };
        let interface_str = if tv_cfg.interface_channel_id.is_empty() {
            not_set.to_string()
        } else {
            format!("🟢 <#{}>", tv_cfg.interface_channel_id)
        };
        let limit_str = if tv_cfg.default_user_limit == 0 {
            pick(locale, "Unlimited", "Sınırsız", "Unbegrenzt").to_string()
        } else {
            tv_cfg.default_user_limit.to_string()
        };

        let embed = Embed {
            title: match locale {
                Locale::En => format!("{} Settings — TempVoice", self.bot_name),
                Locale::Tr => format!("{} Ayarlar — TempVoice", self.bot_name),
                Locale::De => format!("{} Einstellungen — TempVoice", self.bot_name),
            },
            description: pick(
                locale,
                "Configure Join-to-Create temporary voice channels, default room settings, and the persistent control panel.",
                "Katıl-Oluştur geçici ses kanallarını, varsayılan oda ayarlarını ve kalıcı kontrol panelini yapılandırın.",
                "Konfiguriere temporäre Join-to-Create Sprachkanäle, Standard-Raumeinstellungen und das dauerhafte Bedienfeld.",
            )
            .to_string(),
            fields: vec![
                EmbedField {
                    name: pick(locale, "Status", "Durum", "Status").to_string(),
                    value: status_badge(tv_cfg.enabled).to_string(),
                    inline: true,
                },
                EmbedField {
                    name: pick(locale, "Active Rooms", "Aktif Odalar", "Aktive Räume").to_string(),
                    value: format!("**{active_rooms}**"),
                    inline: true,
                },
                EmbedField {
                    name: pick(
                        locale,
                        "Creator Channel",
                        "Oluşturma Kanalı",
                        "Erstellungs-Kanal",
                    )
                    .to_string(),
                    value: creator_str,
                    inline: true,
                },
                EmbedField {
                    name: pick(locale, "Target Category", "Hedef Kategori", "Zielkategorie")
                        .to_string(),
                    value: category_str,
                    inline: true,
                },
                EmbedField {
                    name: pick(
                        locale,
                        "Interface Channel",
                        "Arayüz Kanalı",
                        "Bedienfeld-Kanal",
                    )
                    .to_string(),
                    value: interface_str,
                    inline: true,
                },
                EmbedField {
                    name: pick(locale, "Name Template", "İsim Şablonu", "Namensvorlage")
                        .to_string(),
                    value: format!("`{}`", tv_cfg.name_template),
                    inline: true,
                },
                EmbedField {
                    name: pick(locale, "Default Limit", "Varsayılan Sınır", "Standard-Limit")
                        .to_string(),
                    value: limit_str,
                    inline: true,
                },
                EmbedField {
                    name: pick(
                        locale,
                        "Default Bitrate",
                        "Varsayılan Bit Hızı",
                        "Standard-Bitrate",
                    )
                    .to_string(),
                    value: format!("{} kbps", tv_cfg.default_bitrate_kbps),
                    inline: true,
                },
            ],
            ..Default::default()
        };

        let toggle_label = if tv_cfg.enabled {
            pick(locale, "Disable", "Devre Dışı Bırak", "Deaktivieren")
        } else {
            pick(locale, "Enable", "Etkinleştir", "Aktivieren")
        };
        let toggle_style = if tv_cfg.enabled {
            ButtonStyle::Danger
        } else {
            ButtonStyle::Success
        };

        let components = vec![
            ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::Channel,
                    custom_id: format!("{SETTINGS_UI_PREFIX}tv_creator"),
                    placeholder: pick(
                        locale,
                        "Select Join-to-Create voice channel",
                        "Katıl-Oluştur ses kanalını seçin",
                        "Join-to-Create Sprachkanal auswählen",
                    )
                    .to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options: Vec::new(),
                    channel_types: vec![ChannelType::GuildVoice],
                    disabled: false,
                }],
            },
            ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::Channel,
                    custom_id: format!("{SETTINGS_UI_PREFIX}tv_category"),
                    placeholder: pick(
                        locale,
                        "Select target category for temp rooms",
                        "Geçici odalar için hedef kategoriyi seçin",
                        "Zielkategorie für temporäre Räume auswählen",
                    )
                    .to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options: Vec::new(),
                    channel_types: vec![ChannelType::GuildCategory],
                    disabled: false,
                }],
            },
            ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::Channel,
                    custom_id: format!("{SETTINGS_UI_PREFIX}tv_interface"),
                    placeholder: pick(
                        locale,
                        "Select text channel for control panel",
                        "Kontrol paneli için metin kanalını seçin",
                        "Textkanal für Bedienfeld auswählen",
                    )
                    .to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options: Vec::new(),
                    channel_types: vec![ChannelType::GuildText],
                    disabled: false,
                }],
            },
            ActionRow {
                components: vec![
                    Component::Button {
                        label: toggle_label.to_string(),
                        style: toggle_style,
                        custom_id: format!("{SETTINGS_UI_PREFIX}tv_toggle"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: pick(
                            locale,
                            "Configure Defaults",
                            "Varsayılanları Ayarla",
                            "Standards konfigurieren",
                        )
                        .to_string(),
                        style: ButtonStyle::Primary,
                        custom_id: format!("{SETTINGS_UI_PREFIX}tv_defaults"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: pick(locale, "Post Panel", "Paneli Gönder", "Panel posten")
                            .to_string(),
                        style: ButtonStyle::Secondary,
                        custom_id: format!("{SETTINGS_UI_PREFIX}tv_panel"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: pick(
                            locale,
                            "Back to Overview",
                            "Genel Bakışa Dön",
                            "Zurück zur Übersicht",
                        )
                        .to_string(),
                        style: ButtonStyle::Secondary,
                        custom_id: format!("{SETTINGS_UI_PREFIX}nav:overview"),
                        disabled: false,
                        url: None,
                    },
                ],
            },
        ];

        (embed, components)
    }

    async fn open_tempvoice_defaults_modal(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        custom_id: &str,
    ) {
        let locale = Locale::from_interaction(interaction);
        let Some(tv_repo) = self.features().and_then(|d| d.temp_voice_repo.as_ref()) else {
            reply_ephemeral(
                client,
                interaction,
                pick(
                    locale,
                    "TempVoice module is not configured.",
                    "TempVoice modülü yapılandırılmamış.",
                    "TempVoice-Modul ist nicht eingerichtet.",
                ),
            )
            .await;
            return;
        };
        let tv = match tv_repo.get_settings(&interaction.guild_id).await {
            Ok(s) => s,
            Err(err) => {
                error!(guild_id = %interaction.guild_id, error = %err, "tempvoice: failed to load settings for modal");
                reply_ephemeral(
                    client,
                    interaction,
                    pick(
                        locale,
                        "Failed to load TempVoice settings.",
                        "TempVoice ayarları yüklenemedi.",
                        "TempVoice-Einstellungen konnten nicht geladen werden.",
                    ),
                )
                .await;
                return;
            }
        };

        self.respond_modal(
            client,
            interaction,
            custom_id,
            pick(
                locale,
                "TempVoice Defaults",
                "TempVoice Varsayılanları",
                "TempVoice-Standards",
            ),
            vec![
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "template".to_string(),
                        label: pick(
                            locale,
                            "Room Name Template ({user}, {username})",
                            "Oda Adı Şablonu ({user}, {username})",
                            "Raumnamen-Vorlage ({user}, {username})",
                        )
                        .to_string(),
                        style: TextInputStyle::Short,
                        placeholder: "{user}'s Room".to_string(),
                        value: tv.name_template,
                        required: true,
                        min_length: Some(1),
                        max_length: Some(100),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "limit".to_string(),
                        label: pick(
                            locale,
                            "Default User Limit (0-99, 0 = unlimited)",
                            "Varsayılan Kullanıcı Sınırı (0-99)",
                            "Standard-Benutzerlimit (0-99)",
                        )
                        .to_string(),
                        style: TextInputStyle::Short,
                        placeholder: "0".to_string(),
                        value: tv.default_user_limit.to_string(),
                        required: true,
                        min_length: Some(1),
                        max_length: Some(2),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "bitrate".to_string(),
                        label: pick(
                            locale,
                            "Default Bitrate in kbps (8-96)",
                            "Varsayılan Bit Hızı kbps (8-96)",
                            "Standard-Bitrate in kbps (8-96)",
                        )
                        .to_string(),
                        style: TextInputStyle::Short,
                        placeholder: "64".to_string(),
                        value: tv.default_bitrate_kbps.to_string(),
                        required: true,
                        min_length: Some(1),
                        max_length: Some(3),
                    }],
                },
            ],
        )
        .await;
    }

    async fn apply_tempvoice_defaults_modal(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        fields: &HashMap<String, String>,
    ) -> bool {
        let locale = Locale::from_interaction(interaction);
        let Some(tv_repo) = self.features().and_then(|d| d.temp_voice_repo.as_ref()) else {
            reply_ephemeral(
                client,
                interaction,
                pick(
                    locale,
                    "TempVoice module is not configured.",
                    "TempVoice modülü yapılandırılmamış.",
                    "TempVoice-Modul ist nicht eingerichtet.",
                ),
            )
            .await;
            return false;
        };

        let raw_tpl = fields.get("template").map(String::as_str).unwrap_or("");
        let Some(tpl) = sanitize_channel_name(raw_tpl) else {
            reply_ephemeral(
                client,
                interaction,
                pick(
                    locale,
                    "Name template cannot be empty.",
                    "Oda adı şablonu boş olamaz.",
                    "Die Namensvorlage darf nicht leer sein.",
                ),
            )
            .await;
            return false;
        };

        let raw_limit = fields
            .get("limit")
            .map(|s| s.trim())
            .unwrap_or("")
            .parse::<i64>();
        let limit = match raw_limit.ok().and_then(|v| validate_user_limit(v).ok()) {
            Some(v) => v,
            None => {
                reply_ephemeral(
                    client,
                    interaction,
                    pick(
                        locale,
                        "User limit must be a number between 0 and 99.",
                        "Kullanıcı sınırı 0 ile 99 arasında bir sayı olmalıdır.",
                        "Das Benutzerlimit muss eine Zahl zwischen 0 und 99 sein.",
                    ),
                )
                .await;
                return false;
            }
        };

        let raw_bitrate = fields
            .get("bitrate")
            .map(|s| s.trim())
            .unwrap_or("")
            .parse::<i64>();
        let bitrate = match raw_bitrate.ok().and_then(|v| validate_bitrate_kbps(v).ok()) {
            Some(v) => v,
            None => {
                reply_ephemeral(
                    client,
                    interaction,
                    pick(
                        locale,
                        "Bitrate must be a number between 8 and 96 kbps.",
                        "Bit hızı 8 ile 96 kbps arasında bir sayı olmalıdır.",
                        "Die Bitrate muss eine Zahl zwischen 8 und 96 kbps sein.",
                    ),
                )
                .await;
                return false;
            }
        };

        let _guard = self.guild_lock(&interaction.guild_id);
        let _lock = _guard.lock().await;
        let mut tv = match tv_repo.get_settings(&interaction.guild_id).await {
            Ok(s) => s,
            Err(err) => {
                error!(guild_id = %interaction.guild_id, error = %err, "tempvoice: failed to load settings for modal submit");
                reply_ephemeral(
                    client,
                    interaction,
                    pick(
                        locale,
                        "Failed to update TempVoice settings.",
                        "TempVoice ayarları güncellenemedi.",
                        "TempVoice-Einstellungen konnten nicht aktualisiert werden.",
                    ),
                )
                .await;
                return false;
            }
        };
        tv.name_template = tpl;
        tv.default_user_limit = limit;
        tv.default_bitrate_kbps = bitrate;
        if let Err(err) = tv_repo.upsert_settings(&tv).await {
            error!(guild_id = %interaction.guild_id, error = %err, "tempvoice: failed to save defaults modal");
            reply_ephemeral(
                client,
                interaction,
                pick(
                    locale,
                    "Failed to save TempVoice settings.",
                    "TempVoice ayarları kaydedilemedi.",
                    "TempVoice-Einstellungen konnten nicht gespeichert werden.",
                ),
            )
            .await;
            return false;
        }
        true
    }
    async fn build_settings_confessions(
        &self,
        guild_id: &str,
        locale: Locale,
    ) -> (Embed, Vec<ActionRow>) {
        let not_set = pick(locale, "⚪ Not set", "⚪ Ayarlanmadı", "⚪ Nicht gesetzt");
        let cfg = if let Some(fun_repo) = self.features().and_then(|d| d.fun_repo.as_ref()) {
            fun_repo
                .get_confession_settings(guild_id)
                .await
                .unwrap_or_else(|_| ConfessionSettings {
                        guild_id: guild_id.to_string(),
                        next_number: 1,
                        ..Default::default()
                    })
        } else {
            ConfessionSettings {
                        guild_id: guild_id.to_string(),
                        next_number: 1,
                        ..Default::default()
                    }
        };

        let public_str = if cfg.channel_id.is_empty() {
            not_set.to_string()
        } else {
            format!("🟢 <#{}>", cfg.channel_id)
        };
        let approval_str = if cfg.approval_channel_id.is_empty() {
            not_set.to_string()
        } else {
            format!("🟢 <#{}>", cfg.approval_channel_id)
        };

        let embed = Embed {
            title: match locale {
                Locale::En => format!("{} Settings — Confessions", self.bot_name),
                Locale::Tr => format!("{} Ayarlar — İtiraflar", self.bot_name),
                Locale::De => format!("{} Einstellungen — Geständnisse", self.bot_name),
            },
            description: pick(
                locale,
                "Configure anonymous confessions, moderation approval routing, and public reply threads.",
                "Anonim itirafları, moderatör onay kanalını ve herkese açık yanıt ayarlarını yapılandırın.",
                "Konfiguriere anonyme Geständnisse, Moderationsfreigaben und öffentliche Antworten.",
            )
            .to_string(),
            fields: vec![
                EmbedField {
                    name: pick(locale, "Public Channel", "Genel Kanal", "Öffentlicher Kanal")
                        .to_string(),
                    value: public_str,
                    inline: true,
                },
                EmbedField {
                    name: pick(locale, "Approval Channel", "Onay Kanalı", "Freigabekanal")
                        .to_string(),
                    value: approval_str,
                    inline: true,
                },
                EmbedField {
                    name: pick(
                        locale,
                        "Require Approval",
                        "Onay Gereksin",
                        "Freigabe erforderlich",
                    )
                    .to_string(),
                    value: crate::bot::embed::status_badge(cfg.require_approval).to_string(),
                    inline: true,
                },
                EmbedField {
                    name: pick(
                        locale,
                        "Allow Replies",
                        "Yanıtlara İzin Ver",
                        "Antworten erlauben",
                    )
                    .to_string(),
                    value: crate::bot::embed::status_badge(cfg.allow_replies).to_string(),
                    inline: true,
                },
            ],
            ..Default::default()
        };

        let approval_btn_label = if cfg.require_approval {
            pick(locale, "Approval: ON", "Onay: AÇIK", "Freigabe: AN")
        } else {
            pick(locale, "Approval: OFF", "Onay: KAPALI", "Freigabe: AUS")
        };
        let replies_btn_label = if cfg.allow_replies {
            pick(locale, "Replies: ON", "Yanıtlar: AÇIK", "Antworten: AN")
        } else {
            pick(locale, "Replies: OFF", "Yanıtlar: KAPALI", "Antworten: AUS")
        };

        let components = vec![
            ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::Channel,
                    custom_id: format!("{SETTINGS_UI_PREFIX}confess_ch"),
                    placeholder: pick(
                        locale,
                        "Select public confession channel",
                        "Genel itiraf kanalını seçin",
                        "Öffentlichen Geständniskanal auswählen",
                    )
                    .to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options: Vec::new(),
                    channel_types: vec![ChannelType::GuildText],
                    disabled: false,
                }],
            },
            ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::Channel,
                    custom_id: format!("{SETTINGS_UI_PREFIX}confess_approval_ch"),
                    placeholder: pick(
                        locale,
                        "Select moderator approval channel",
                        "Moderatör onay kanalını seçin",
                        "Moderations-Freigabekanal auswählen",
                    )
                    .to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options: Vec::new(),
                    channel_types: vec![ChannelType::GuildText],
                    disabled: false,
                }],
            },
            ActionRow {
                components: vec![
                    Component::Button {
                        label: approval_btn_label.to_string(),
                        style: if cfg.require_approval {
                            ButtonStyle::Success
                        } else {
                            ButtonStyle::Secondary
                        },
                        custom_id: format!("{SETTINGS_UI_PREFIX}confess_toggle_approval"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: replies_btn_label.to_string(),
                        style: if cfg.allow_replies {
                            ButtonStyle::Success
                        } else {
                            ButtonStyle::Secondary
                        },
                        custom_id: format!("{SETTINGS_UI_PREFIX}confess_toggle_replies"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: pick(
                            locale,
                            "Clear Approval Channel",
                            "Onay Kanalını Temizle",
                            "Freigabekanal leeren",
                        )
                        .to_string(),
                        style: ButtonStyle::Danger,
                        custom_id: format!("{SETTINGS_UI_PREFIX}confess_clear_approval"),
                        disabled: cfg.approval_channel_id.is_empty(),
                        url: None,
                    },
                    Component::Button {
                        label: pick(
                            locale,
                            "Back to Overview",
                            "Genel Bakışa Dön",
                            "Zurück zur Übersicht",
                        )
                        .to_string(),
                        style: ButtonStyle::Secondary,
                        custom_id: format!("{SETTINGS_UI_PREFIX}nav:overview"),
                        disabled: false,
                        url: None,
                    },
                ],
            },
        ];

        (embed, components)
    }
}

fn is_feature_section(section: &str) -> bool {
    matches!(
        section,
        "security"
            | "bypass"
            | "escalation"
            | "tickets"
            | "snapshots"
            | "templates"
            | "roles"
            | "feedback"
    )
}

fn is_valid_settings_section(section: &str) -> bool {
    matches!(
        section,
        "overview"
            | "moderation"
            | "onboarding"
            | "appearance"
            | "profile"
            | "logging"
            | "tempvoice"
            | "confessions"
    ) || is_feature_section(section)
}

pub(crate) fn modal_field_values(rows: &[Vec<ModalInputValue>]) -> HashMap<String, String> {
    let mut vals = HashMap::new();
    for row in rows {
        for item in row {
            vals.insert(item.custom_id.clone(), item.value.clone());
        }
    }
    vals
}
