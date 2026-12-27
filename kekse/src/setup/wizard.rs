use std::sync::Arc;

use tracing::error;

use crate::bot::client::DiscordClient;
use crate::bot::embed::apply_guild_theme;
use crate::bot::permissions::{invoker_id, validate_assignable_role};
use crate::bot::router::{has_permission, reply_ephemeral};
use crate::bot::types::{
    ActionRow, ButtonStyle, ChannelType, Component, Embed, EmbedField, Interaction,
    InteractionResponse, InteractionResponseData, InteractionResponseType, Permissions,
    SelectMenuKind, EPHEMERAL_FLAG,
};
use crate::i18n::{pick, Locale};
use crate::store::{GuildSettings, LogSettings};

use super::service::{sanitize_embed_bounds, truncate_summary, SetupService};
use super::settings_panel::{modal_field_values, SETTINGS_UI_PREFIX};

pub const SETUP_WIZ_PREFIX: &str = "setup_wiz:";
pub const SETUP_WIZ_MODAL_PREFIX: &str = "setup_wiz_modal:";
const TOTAL_WIZARD_STEPS: usize = 4;

impl SetupService {
    /// Handles interactive component callbacks prefixed with "setup_wiz:".
    pub async fn handle_wizard_component(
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
            .strip_prefix(SETUP_WIZ_PREFIX)
            .unwrap_or(&data.custom_id);
        let parts: Vec<&str> = trimmed.split(':').collect();
        let action = parts.first().copied().unwrap_or("");

        match action {
            "step" | "skip" => {
                let step = parse_wizard_step(parts.get(1).copied().unwrap_or(""));
                self.respond_wizard_step(
                    client,
                    &interaction,
                    step,
                    InteractionResponseType::UpdateMessage,
                )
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
                self.respond_wizard_step(
                    client,
                    &interaction,
                    1,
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
                self.respond_wizard_step(
                    client,
                    &interaction,
                    2,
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
                self.respond_wizard_step(
                    client,
                    &interaction,
                    2,
                    InteractionResponseType::UpdateMessage,
                )
                .await;
            }
            "welcome_modal" => {
                self.open_welcome_msg_modal(
                    client.as_ref(),
                    &interaction,
                    &format!("{SETUP_WIZ_MODAL_PREFIX}welcome_msg"),
                )
                .await;
            }
            "app_modal" => {
                self.open_appearance_modal(
                    client.as_ref(),
                    &interaction,
                    &format!("{SETUP_WIZ_MODAL_PREFIX}appearance"),
                )
                .await;
            }
            "prof_modal" => {
                self.open_profile_modal(
                    client.as_ref(),
                    &interaction,
                    &format!("{SETUP_WIZ_MODAL_PREFIX}profile"),
                )
                .await;
            }
            "log_ch" => {
                let Some(logs) = &self.logs else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Event logging is not configured.",
                            "Olay kayıt sistemi yapılandırılmamış.",
                            "Ereignisprotokollierung ist nicht eingerichtet.",
                        ),
                    )
                    .await;
                    return;
                };
                if let Some(ch_id) = data
                    .values
                    .first()
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                {
                    if logs
                        .set_single_channel(&interaction.guild_id, ch_id)
                        .await
                        .is_err()
                    {
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            pick(
                                locale,
                                "Failed to save logging settings.",
                                "Kayıt ayarları kaydedilemedi.",
                                "Protokolleinstellungen konnten nicht gespeichert werden.",
                            ),
                        )
                        .await;
                        return;
                    }
                }
                self.respond_wizard_step(
                    client,
                    &interaction,
                    4,
                    InteractionResponseType::UpdateMessage,
                )
                .await;
            }
            "finish" => {
                self.respond_wizard_finish(client, &interaction).await;
            }
            _ => {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Unknown setup wizard action.",
                        "Bilinmeyen kurulum sihirbazı işlemi.",
                        "Unbekannte Assistenten-Aktion.",
                    ),
                )
                .await;
            }
        }
    }

    /// Handles modal submissions prefixed with "setup_wiz_modal:".
    pub async fn handle_wizard_modal(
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
            .strip_prefix(SETUP_WIZ_MODAL_PREFIX)
            .unwrap_or(&data.custom_id);

        match modal_name {
            "welcome_msg" => {
                if !self
                    .apply_welcome_msg_modal(client.as_ref(), &interaction, &fields)
                    .await
                {
                    return;
                }
                self.respond_wizard_step(
                    client,
                    &interaction,
                    2,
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
                self.respond_wizard_step(
                    client,
                    &interaction,
                    3,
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
                self.respond_wizard_step(
                    client,
                    &interaction,
                    3,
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
                        "Unknown setup wizard modal.",
                        "Bilinmeyen kurulum sihirbazı formu.",
                        "Unbekanntes Assistenten-Formular.",
                    ),
                )
                .await;
            }
        }
    }

    pub(crate) async fn respond_wizard_step(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: &Interaction,
        step: usize,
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

        let (mut embed, components) = match step {
            2 => self.build_wizard_step2(&cfg, locale),
            3 => self.build_wizard_step3(&cfg, locale),
            4 => self.build_wizard_step4(&cfg, log_cfg.as_ref(), locale),
            _ => self.build_wizard_step1(&cfg, locale),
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
                step = step,
                error = %err,
                "failed to send setup wizard response"
            );
        }
    }

    async fn respond_wizard_finish(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: &Interaction,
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

        let (mut embed, components) = self.build_wizard_summary(&cfg, log_cfg.as_ref(), locale);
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
                    kind: InteractionResponseType::UpdateMessage,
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
                error = %err,
                "failed to send setup wizard summary"
            );
        }
    }

    fn build_wizard_step1(&self, cfg: &GuildSettings, locale: Locale) -> (Embed, Vec<ActionRow>) {
        let not_set = pick(locale, "⚪ Not set", "⚪ Ayarlanmadı", "⚪ Nicht gesetzt");
        let mod_status = if cfg.modlog_channel_id.is_empty() {
            not_set.to_string()
        } else {
            format!("🟢 <#{}>", cfg.modlog_channel_id)
        };

        let embed = Embed {
            title: match locale {
                Locale::En => format!(
                    "{} Setup Wizard [1/4] — Moderation & Modlog",
                    self.bot_name
                ),
                Locale::Tr => format!(
                    "{} Kurulum Sihirbazı [1/4] — Moderasyon ve Modlog",
                    self.bot_name
                ),
                Locale::De => format!(
                    "{} Einrichtungsassistent [1/4] — Moderation & Modlog",
                    self.bot_name
                ),
            },
            description: format!(
                "{}\n\n{}",
                wizard_progress_bar_localized(1, locale),
                pick(
                    locale,
                    "Choose the default channel where moderation actions (bans, kicks, timeouts, warnings) will be logged.",
                    "Moderasyon işlemlerinin (yasaklama, atma, zamanaşımı, uyarılar) kaydedileceği varsayılan kanalı seçin.",
                    "Wähle den Standardkanal, in dem Moderationsaktionen (Bans, Kicks, Timeouts, Verwarnungen) protokolliert werden.",
                )
            ),
            fields: vec![EmbedField {
                name: pick(locale, "Modlog Channel", "Modlog Kanalı", "Modlog-Kanal").to_string(),
                value: mod_status,
                inline: false,
            }],
            ..Default::default()
        };

        let components = vec![
            ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::Channel,
                    custom_id: format!("{SETUP_WIZ_PREFIX}mod_ch"),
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
                        label: pick(locale, "Next", "İleri", "Weiter").to_string(),
                        style: ButtonStyle::Primary,
                        custom_id: format!("{SETUP_WIZ_PREFIX}step:2"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: pick(locale, "Skip", "Atla", "Überspringen").to_string(),
                        style: ButtonStyle::Secondary,
                        custom_id: format!("{SETUP_WIZ_PREFIX}skip:2"),
                        disabled: false,
                        url: None,
                    },
                ],
            },
        ];

        (embed, components)
    }

    fn build_wizard_step2(&self, cfg: &GuildSettings, locale: Locale) -> (Embed, Vec<ActionRow>) {
        let not_set = pick(locale, "⚪ Not set", "⚪ Ayarlanmadı", "⚪ Nicht gesetzt");
        let ch_status = if cfg.welcome_channel_id.is_empty() {
            not_set.to_string()
        } else {
            format!("🟢 <#{}>", cfg.welcome_channel_id)
        };
        let role_status = if cfg.autorole_id.is_empty() {
            not_set.to_string()
        } else {
            format!("🟢 <@&{}>", cfg.autorole_id)
        };
        let msg_status = if cfg.welcome_message.is_empty() {
            not_set.to_string()
        } else {
            format!("🟢 {}", truncate_summary(&cfg.welcome_message, 200))
        };

        let embed = Embed {
            title: match locale {
                Locale::En => format!("{} Setup Wizard [2/4] — Onboarding", self.bot_name),
                Locale::Tr => format!("{} Kurulum Sihirbazı [2/4] — Karşılama", self.bot_name),
                Locale::De => format!(
                    "{} Einrichtungsassistent [2/4] — Onboarding",
                    self.bot_name
                ),
            },
            description: format!(
                "{}\n\n{}",
                wizard_progress_bar_localized(2, locale),
                pick(
                    locale,
                    "Configure welcome messages and automatic role assignment for new members.",
                    "Yeni üyeler için karşılama mesajlarını ve otomatik rol atamasını ayarlayın.",
                    "Konfiguriere Willkommensnachrichten und automatische Rollenvergabe für neue Mitglieder.",
                )
            ),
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
                    custom_id: format!("{SETUP_WIZ_PREFIX}onb_ch"),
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
                    custom_id: format!("{SETUP_WIZ_PREFIX}onb_role"),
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
                        custom_id: format!("{SETUP_WIZ_PREFIX}welcome_modal"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: pick(locale, "Back", "Geri", "Zurück").to_string(),
                        style: ButtonStyle::Secondary,
                        custom_id: format!("{SETUP_WIZ_PREFIX}step:1"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: pick(locale, "Next", "İleri", "Weiter").to_string(),
                        style: ButtonStyle::Primary,
                        custom_id: format!("{SETUP_WIZ_PREFIX}step:3"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: pick(locale, "Skip", "Atla", "Überspringen").to_string(),
                        style: ButtonStyle::Secondary,
                        custom_id: format!("{SETUP_WIZ_PREFIX}skip:3"),
                        disabled: false,
                        url: None,
                    },
                ],
            },
        ];

        (embed, components)
    }

    fn build_wizard_step3(&self, cfg: &GuildSettings, locale: Locale) -> (Embed, Vec<ActionRow>) {
        let not_set = pick(locale, "⚪ Not set", "⚪ Ayarlanmadı", "⚪ Nicht gesetzt");
        let default_lbl = pick(locale, "Default", "Varsayılan", "Standard");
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

        let embed = Embed {
            title: match locale {
                Locale::En => format!(
                    "{} Setup Wizard [3/4] — Appearance & Bot Profile",
                    self.bot_name
                ),
                Locale::Tr => format!(
                    "{} Kurulum Sihirbazı [3/4] — Görünüm ve Bot Profili",
                    self.bot_name
                ),
                Locale::De => format!(
                    "{} Einrichtungsassistent [3/4] — Erscheinungsbild & Bot-Profil",
                    self.bot_name
                ),
            },
            description: format!(
                "{}\n\n{}",
                wizard_progress_bar_localized(3, locale),
                pick(
                    locale,
                    "Customize embed theme colors, titles, and the bot's server nickname.",
                    "Gömü tema renklerini, başlıklarını ve botun sunucu takma adını özelleştirin.",
                    "Passe Embed-Farben, Titel und den Server-Nickname des Bots an.",
                )
            ),
            fields: vec![
                EmbedField {
                    name: pick(locale, "Embed Color", "Gömü Rengi", "Embed-Farbe").to_string(),
                    value: color_status,
                    inline: true,
                },
                EmbedField {
                    name: pick(locale, "Embed Footer", "Gömü Alt Bilgisi", "Embed-Fußzeile")
                        .to_string(),
                    value: footer_status,
                    inline: true,
                },
                EmbedField {
                    name: pick(
                        locale,
                        "Server Nickname",
                        "Sunucu Takma Adı",
                        "Server-Nickname",
                    )
                    .to_string(),
                    value: nick_status,
                    inline: true,
                },
            ],
            ..Default::default()
        };

        let components = vec![
            ActionRow {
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
                        custom_id: format!("{SETUP_WIZ_PREFIX}app_modal"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: pick(
                            locale,
                            "Edit Bot Nickname",
                            "Bot Takma Adını Düzenle",
                            "Bot-Nickname ändern",
                        )
                        .to_string(),
                        style: ButtonStyle::Primary,
                        custom_id: format!("{SETUP_WIZ_PREFIX}prof_modal"),
                        disabled: false,
                        url: None,
                    },
                ],
            },
            ActionRow {
                components: vec![
                    Component::Button {
                        label: pick(locale, "Back", "Geri", "Zurück").to_string(),
                        style: ButtonStyle::Secondary,
                        custom_id: format!("{SETUP_WIZ_PREFIX}step:2"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: pick(locale, "Next", "İleri", "Weiter").to_string(),
                        style: ButtonStyle::Primary,
                        custom_id: format!("{SETUP_WIZ_PREFIX}step:4"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: pick(locale, "Skip", "Atla", "Überspringen").to_string(),
                        style: ButtonStyle::Secondary,
                        custom_id: format!("{SETUP_WIZ_PREFIX}skip:4"),
                        disabled: false,
                        url: None,
                    },
                ],
            },
        ];

        (embed, components)
    }

    fn build_wizard_step4(
        &self,
        cfg: &GuildSettings,
        log_cfg: Option<&LogSettings>,
        locale: Locale,
    ) -> (Embed, Vec<ActionRow>) {
        let log_status = match log_cfg {
            None => pick(
                locale,
                "⚪ Not configured",
                "⚪ Yapılandırılmadı",
                "⚪ Nicht eingerichtet",
            )
            .to_string(),
            Some(lcfg) if !lcfg.single_channel_id.is_empty() => {
                format!("🟢 <#{}> (`{}`)", lcfg.single_channel_id, lcfg.routing_mode)
            }
            Some(_) if !cfg.modlog_channel_id.is_empty() => {
                let fb = pick(
                    locale,
                    "modlog fallback",
                    "modlog yedeği",
                    "Modlog-Fallback",
                );
                format!("🟢 <#{}> ({fb})", cfg.modlog_channel_id)
            }
            Some(lcfg) => match locale {
                Locale::En => format!("⚪ No channel set (`{}`)", lcfg.routing_mode),
                Locale::Tr => format!("⚪ Kanal ayarlanmadı (`{}`)", lcfg.routing_mode),
                Locale::De => format!("⚪ Kein Kanal gesetzt (`{}`)", lcfg.routing_mode),
            },
        };

        let embed = Embed {
            title: match locale {
                Locale::En => format!("{} Setup Wizard [4/4] — Event Logging", self.bot_name),
                Locale::Tr => format!("{} Kurulum Sihirbazı [4/4] — Olay Kayıtları", self.bot_name),
                Locale::De => format!(
                    "{} Einrichtungsassistent [4/4] — Ereignisprotokollierung",
                    self.bot_name
                ),
            },
            description: format!(
                "{}\n\n{}",
                wizard_progress_bar_localized(4, locale),
                pick(
                    locale,
                    "Select a primary channel for server event logging, or finish now and fine-tune routing later in `/settings`.",
                    "Sunucu olay kayıtları için birincil bir kanal seçin veya şimdi bitirip yönlendirmeyi daha sonra `/settings` üzerinden ince ayarlayın.",
                    "Wähle einen primären Kanal für die Ereignisprotokollierung oder schließe jetzt ab und verfeinere die Weiterleitung später in `/settings`.",
                )
            ),
            fields: vec![EmbedField {
                name: pick(
                    locale,
                    "Event Logging Channel",
                    "Olay Kayıt Kanalı",
                    "Ereignisprotokoll-Kanal",
                )
                .to_string(),
                value: log_status,
                inline: false,
            }],
            ..Default::default()
        };

        let mut components = Vec::new();
        if self.logs.is_some() {
            components.push(ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::Channel,
                    custom_id: format!("{SETUP_WIZ_PREFIX}log_ch"),
                    placeholder: pick(
                        locale,
                        "Select primary event logging channel",
                        "Birincil olay kayıt kanalını seçin",
                        "Primären Protokollkanal auswählen",
                    )
                    .to_string(),
                    min_values: None,
                    max_values: None,
                    options: Vec::new(),
                    channel_types: vec![ChannelType::GuildText],
                    disabled: false,
                }],
            });
        }
        components.push(ActionRow {
            components: vec![
                Component::Button {
                    label: pick(locale, "Back", "Geri", "Zurück").to_string(),
                    style: ButtonStyle::Secondary,
                    custom_id: format!("{SETUP_WIZ_PREFIX}step:3"),
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    label: pick(locale, "Finish", "Bitir", "Abschließen").to_string(),
                    style: ButtonStyle::Success,
                    custom_id: format!("{SETUP_WIZ_PREFIX}finish"),
                    disabled: false,
                    url: None,
                },
            ],
        });

        (embed, components)
    }

    fn build_wizard_summary(
        &self,
        cfg: &GuildSettings,
        log_cfg: Option<&LogSettings>,
        locale: Locale,
    ) -> (Embed, Vec<ActionRow>) {
        let not_set = pick(locale, "Not set", "Ayarlanmadı", "Nicht gesetzt");
        let default_word = pick(locale, "default", "varsayılan", "Standard");
        let ch = |id: &str| {
            if id.is_empty() {
                format!("⚪ {not_set}")
            } else {
                format!("🟢 <#{id}>")
            }
        };
        let role = |id: &str| {
            if id.is_empty() {
                format!("⚪ {not_set}")
            } else {
                format!("🟢 <@&{id}>")
            }
        };
        let text = |v: &str, fallback: &str| {
            if v.is_empty() {
                format!("⚪ {fallback}")
            } else {
                format!("🟢 {v}")
            }
        };

        let mut fields = vec![
            EmbedField {
                name: pick(locale, "Moderation", "Moderasyon", "Moderation").to_string(),
                value: format!("Modlog: {}", ch(&cfg.modlog_channel_id)),
                inline: true,
            },
            EmbedField {
                name: pick(locale, "Bot Profile", "Bot Profili", "Bot-Profil").to_string(),
                value: format!(
                    "{}: {}",
                    pick(locale, "Nickname", "Takma Ad", "Nickname"),
                    text(
                        &cfg.bot_nickname,
                        &format!("{} ({default_word})", self.bot_name)
                    )
                ),
                inline: true,
            },
            EmbedField {
                name: pick(locale, "Appearance", "Görünüm", "Erscheinungsbild").to_string(),
                value: format!(
                    "{}: {}\n{}: {}",
                    pick(locale, "Color", "Renk", "Farbe"),
                    text(
                        &cfg.embed_color,
                        &format!("#{:06X} ({default_word})", self.default_embed_color)
                    ),
                    pick(locale, "Footer", "Alt Bilgi", "Fußzeile"),
                    text(&truncate_summary(&cfg.embed_footer, 60), not_set)
                ),
                inline: true,
            },
            EmbedField {
                name: pick(locale, "Onboarding", "Karşılama", "Onboarding").to_string(),
                value: format!(
                    "{}: {}\n{}: {}\n{}: {}",
                    pick(locale, "Channel", "Kanal", "Kanal"),
                    ch(&cfg.welcome_channel_id),
                    pick(locale, "Autorole", "Otomatik Rol", "Autorolle"),
                    role(&cfg.autorole_id),
                    pick(locale, "Message", "Mesaj", "Nachricht"),
                    text(&truncate_summary(&cfg.welcome_message, 120), not_set)
                ),
                inline: false,
            },
        ];

        if let Some(lcfg) = log_cfg {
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
                format!("⚪ {not_set}")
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
                    "{}: `{}`\n{}: {}",
                    pick(locale, "Routing", "Yönlendirme", "Weiterleitung"),
                    lcfg.routing_mode,
                    pick(locale, "Primary Channel", "Birincil Kanal", "Primärkanal"),
                    log_ch
                ),
                inline: false,
            });
        }

        if self.features().is_some() {
            fields.push(EmbedField {
                name: pick(
                    locale,
                    "Protection & Management",
                    "Koruma ve Yönetim",
                    "Schutz & Verwaltung",
                )
                .to_string(),
                value: pick(
                    locale,
                    "Security Filters, Anti-Nuke, Bypass, Escalation, Support Tickets, Snapshots, and Server Templates are ready to configure inside `/settings`.",
                    "Güvenlik Filtreleri, Anti-Nuke, İstisnalar, Kademelendirme, Destek Talepleri, Anlık Görüntüler ve Sunucu Şablonları `/settings` içinde yapılandırmaya hazır.",
                    "Sicherheitsfilter, Anti-Nuke, Ausnahmen, Eskalation, Support-Tickets, Snapshots und Server-Vorlagen können in `/settings` konfiguriert werden.",
                )
                .to_string(),
                inline: false,
            });
        }

        let embed = Embed {
            title: match locale {
                Locale::En => format!("{} Setup Complete", self.bot_name),
                Locale::Tr => format!("{} Kurulumu Tamamlandı", self.bot_name),
                Locale::De => format!("{} Einrichtung abgeschlossen", self.bot_name),
            },
            description: pick(
                locale,
                "Your server configuration has been saved. You can adjust any setting at any time using `/settings`.",
                "Sunucu yapılandırmanız kaydedildi. İstediğiniz zaman `/settings` komutunu kullanarak herhangi bir ayarı değiştirebilirsiniz.",
                "Deine Serverkonfiguration wurde gespeichert. Du kannst jede Einstellung jederzeit über `/settings` anpassen.",
            )
            .to_string(),
            fields,
            ..Default::default()
        };

        let mut finish_buttons = vec![Component::Button {
            label: pick(locale, "Open /settings", "/settings Aç", "/settings öffnen").to_string(),
            style: ButtonStyle::Primary,
            custom_id: format!("{SETTINGS_UI_PREFIX}nav:overview"),
            disabled: false,
            url: None,
        }];
        if self.features().is_some() {
            finish_buttons.push(Component::Button {
                label: pick(
                    locale,
                    "Security Panel",
                    "Güvenlik Paneli",
                    "Sicherheitspanel",
                )
                .to_string(),
                style: ButtonStyle::Secondary,
                custom_id: format!("{SETTINGS_UI_PREFIX}nav:security"),
                disabled: false,
                url: None,
            });
            finish_buttons.push(Component::Button {
                label: pick(
                    locale,
                    "Server Templates",
                    "Sunucu Şablonları",
                    "Server-Vorlagen",
                )
                .to_string(),
                style: ButtonStyle::Secondary,
                custom_id: format!("{SETTINGS_UI_PREFIX}nav:templates"),
                disabled: false,
                url: None,
            });
        }

        let components = vec![ActionRow {
            components: finish_buttons,
        }];

        (embed, components)
    }
}

fn wizard_progress_bar_localized(step: usize, locale: Locale) -> String {
    let clamped = step.clamp(1, TOTAL_WIZARD_STEPS);
    let filled = "█".repeat(clamped * 2);
    let empty = "░".repeat((TOTAL_WIZARD_STEPS - clamped) * 2);
    let step_word = pick(locale, "Step", "Adım", "Schritt");
    format!("`[{filled}{empty}]` {step_word} {clamped}/{TOTAL_WIZARD_STEPS}")
}

fn parse_wizard_step(raw: &str) -> usize {
    match raw.trim().parse::<usize>() {
        Ok(n) if (1..=TOTAL_WIZARD_STEPS).contains(&n) => n,
        _ => 1,
    }
}
