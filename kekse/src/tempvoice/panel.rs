use std::sync::Arc;

use tracing::warn;

use crate::bot::embed::{sanitize_embed_bounds, status_badge};
use crate::bot::permissions::{defer_ephemeral, reply_or_edit};
use crate::bot::{
    apply_guild_theme, has_permission, reply_ephemeral, ActionRow, ApplicationCommandData,
    ButtonStyle, ChannelType, CommandDef, CommandOption, CommandOptionDef, CommandOptionType,
    CommandOptionValue, Component, DiscordClient, Embed, EmbedField, Interaction,
    InteractionResponse, InteractionResponseData, InteractionResponseType, MessageSend,
    Permissions, SelectMenuKind, TextInputStyle, EPHEMERAL_FLAG,
};
use crate::i18n::{pick, tr_de_loc, Locale};
use crate::store::TempVoiceSettings;

use super::service::{
    sanitize_channel_name, validate_bitrate_kbps, validate_user_limit, RoomError, TempVoiceService,
};
use super::{TEMPVOICE_MODAL_PREFIX, TEMPVOICE_UI_PREFIX};

pub fn tempvoice_command_def() -> CommandDef {
    CommandDef {
        name: "tempvoice".to_string(),
        description: "Manage temporary voice channels".to_string(),
        description_localizations: tr_de_loc(
            "Gecici ses kanallarini yonet",
            "Temporaere Sprachkanaele verwalten",
        ),
        dm_permission: Some(false),
        contexts: Some(vec![crate::bot::InteractionContextType::Guild]),
        options: vec![
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "setup".to_string(),
                description: "Configure Join-to-Create TempVoice (Manage Server)".to_string(),
                description_localizations: tr_de_loc(
                    "Katil-Olustur TempVoice ayarlarini yapilandir (Sunucuyu Yonet)",
                    "Join-to-Create TempVoice konfigurieren (Server verwalten)",
                ),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::Channel,
                        name: "creator".to_string(),
                        description: "Join-to-Create voice channel".to_string(),
                        description_localizations: tr_de_loc(
                            "Katil-Olustur ses kanali",
                            "Join-to-Create Sprachkanal",
                        ),
                        required: true,
                        channel_types: vec![ChannelType::GuildVoice],
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::Channel,
                        name: "category".to_string(),
                        description: "Category for newly created temp rooms".to_string(),
                        description_localizations: tr_de_loc(
                            "Yeni gecici odalar icin kategori",
                            "Kategorie fuer neue temporaere Raeume",
                        ),
                        channel_types: vec![ChannelType::GuildCategory],
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::Channel,
                        name: "interface".to_string(),
                        description: "Text channel for the persistent control panel".to_string(),
                        description_localizations: tr_de_loc(
                            "Kalici kontrol paneli icin metin kanali",
                            "Textkanal fuer das dauerhafte Bedienfeld",
                        ),
                        channel_types: vec![ChannelType::GuildText],
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "template".to_string(),
                        description:
                            "Room name template (supports {user}, {username}, {display_name})"
                                .to_string(),
                        description_localizations: tr_de_loc(
                            "Oda adi sablonu ({user}, {username}, {display_name})",
                            "Raumnamen-Vorlage ({user}, {username}, {display_name})",
                        ),
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::Integer,
                        name: "limit".to_string(),
                        description: "Default user limit (0-99, 0 = unlimited)".to_string(),
                        description_localizations: tr_de_loc(
                            "Varsayilan kullanici siniri (0-99, 0 = sinirsiz)",
                            "Standard-Benutzerlimit (0-99, 0 = unbegrenzt)",
                        ),
                        min_value: Some(0),
                        max_value: Some(99),
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::Integer,
                        name: "bitrate".to_string(),
                        description: "Default bitrate in kbps (8-96)".to_string(),
                        description_localizations: tr_de_loc(
                            "Varsayilan bit hizi kbps (8-96)",
                            "Standard-Bitrate in kbps (8-96)",
                        ),
                        min_value: Some(8),
                        max_value: Some(96),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "panel".to_string(),
                description: "Post or refresh the TempVoice control panel (Manage Server)"
                    .to_string(),
                description_localizations: tr_de_loc(
                    "TempVoice kontrol panelini gonder veya yenile (Sunucuyu Yonet)",
                    "TempVoice-Bedienfeld posten oder aktualisieren (Server verwalten)",
                ),
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "status".to_string(),
                description: "Show TempVoice settings and active room count (Manage Server)"
                    .to_string(),
                description_localizations: tr_de_loc(
                    "TempVoice ayarlarini ve aktif oda sayisini goster (Sunucuyu Yonet)",
                    "TempVoice-Einstellungen und aktive Raumzahl anzeigen (Server verwalten)",
                ),
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "disable".to_string(),
                description: "Disable TempVoice in this server (Manage Server)".to_string(),
                description_localizations: tr_de_loc(
                    "Bu sunucuda TempVoice ozelligini devre disi birak (Sunucuyu Yonet)",
                    "TempVoice auf diesem Server deaktivieren (Server verwalten)",
                ),
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "rename".to_string(),
                description: "Rename your temporary voice channel".to_string(),
                description_localizations: tr_de_loc(
                    "Gecici ses kanalini yeniden adlandir",
                    "Temporaeren Sprachkanal umbenennen",
                ),
                options: vec![CommandOptionDef {
                    kind: CommandOptionType::String,
                    name: "name".to_string(),
                    description: "New room name (1-100 characters)".to_string(),
                    description_localizations: tr_de_loc(
                        "Yeni oda adi (1-100 karakter)",
                        "Neuer Raumname (1-100 Zeichen)",
                    ),
                    required: true,
                    ..Default::default()
                }],
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "limit".to_string(),
                description: "Set the user limit for your room".to_string(),
                description_localizations: tr_de_loc(
                    "Odanin kullanici sinirini ayarla",
                    "Benutzerlimit fuer deinen Raum festlegen",
                ),
                options: vec![CommandOptionDef {
                    kind: CommandOptionType::Integer,
                    name: "max".to_string(),
                    description: "User limit (0-99, 0 = unlimited)".to_string(),
                    description_localizations: tr_de_loc(
                        "Kullanici siniri (0-99, 0 = sinirsiz)",
                        "Benutzerlimit (0-99, 0 = unbegrenzt)",
                    ),
                    required: true,
                    min_value: Some(0),
                    max_value: Some(99),
                    ..Default::default()
                }],
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "bitrate".to_string(),
                description: "Set the audio bitrate for your room".to_string(),
                description_localizations: tr_de_loc(
                    "Odanin ses bit hizini ayarla",
                    "Audio-Bitrate fuer deinen Raum festlegen",
                ),
                options: vec![CommandOptionDef {
                    kind: CommandOptionType::Integer,
                    name: "kbps".to_string(),
                    description: "Bitrate in kbps (8-96)".to_string(),
                    description_localizations: tr_de_loc(
                        "Bit hizi kbps (8-96)",
                        "Bitrate in kbps (8-96)",
                    ),
                    required: true,
                    min_value: Some(8),
                    max_value: Some(96),
                    ..Default::default()
                }],
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "lock".to_string(),
                description: "Lock your room so others cannot join".to_string(),
                description_localizations: tr_de_loc(
                    "Baskalarinin katilamamasi icin odani kilitle",
                    "Sperre deinen Raum fuer andere",
                ),
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "unlock".to_string(),
                description: "Unlock your room".to_string(),
                description_localizations: tr_de_loc("Odanin kilidini ac", "Entsperre deinen Raum"),
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "hide".to_string(),
                description: "Hide your room from other members".to_string(),
                description_localizations: tr_de_loc(
                    "Odani diger uyelerden gizle",
                    "Verstecke deinen Raum vor anderen",
                ),
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "unhide".to_string(),
                description: "Make your room visible again".to_string(),
                description_localizations: tr_de_loc(
                    "Odani tekrar gorunur yap",
                    "Mache deinen Raum wieder sichtbar",
                ),
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "permit".to_string(),
                description: "Allow a member to view and join your room".to_string(),
                description_localizations: tr_de_loc(
                    "Bir uyenin odani gormesine ve katilmasina izin ver",
                    "Einem Mitglied erlauben, deinen Raum zu sehen und zu betreten",
                ),
                options: vec![CommandOptionDef {
                    kind: CommandOptionType::User,
                    name: "user".to_string(),
                    description: "Member to permit".to_string(),
                    description_localizations: tr_de_loc(
                        "Izin verilecek uye",
                        "Zu erlaubendes Mitglied",
                    ),
                    required: true,
                    ..Default::default()
                }],
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "reject".to_string(),
                description: "Block a member from your room and disconnect them".to_string(),
                description_localizations: tr_de_loc(
                    "Bir uyeyi odadan engelle ve baglantisini kes",
                    "Ein Mitglied blockieren und aus dem Raum trennen",
                ),
                options: vec![CommandOptionDef {
                    kind: CommandOptionType::User,
                    name: "user".to_string(),
                    description: "Member to reject".to_string(),
                    description_localizations: tr_de_loc(
                        "Engellenecek uye",
                        "Abzulehnendes Mitglied",
                    ),
                    required: true,
                    ..Default::default()
                }],
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "kick".to_string(),
                description: "Disconnect a member from your room".to_string(),
                description_localizations: tr_de_loc(
                    "Bir uyeyi odandan cikar",
                    "Ein Mitglied aus deinem Raum werfen",
                ),
                options: vec![CommandOptionDef {
                    kind: CommandOptionType::User,
                    name: "user".to_string(),
                    description: "Member to disconnect".to_string(),
                    description_localizations: tr_de_loc(
                        "Cikarilacak uye",
                        "Zu trennendes Mitglied",
                    ),
                    required: true,
                    ..Default::default()
                }],
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "transfer".to_string(),
                description: "Transfer room ownership to another member".to_string(),
                description_localizations: tr_de_loc(
                    "Oda sahipligini baska bir uyeye aktar",
                    "Raumbesitz an ein anderes Mitglied uebergeben",
                ),
                options: vec![CommandOptionDef {
                    kind: CommandOptionType::User,
                    name: "user".to_string(),
                    description: "New room owner".to_string(),
                    description_localizations: tr_de_loc("Yeni oda sahibi", "Neuer Raumbesitzer"),
                    required: true,
                    ..Default::default()
                }],
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "claim".to_string(),
                description: "Claim ownership if the current owner left the room".to_string(),
                description_localizations: tr_de_loc(
                    "Mevcut sahip odadan ayrildiysa sahipligi devral",
                    "Besitz uebernehmen, wenn der Besitzer den Raum verlassen hat",
                ),
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "delete".to_string(),
                description: "Delete your temporary voice channel".to_string(),
                description_localizations: tr_de_loc(
                    "Gecici ses kanalini sil",
                    "Temporaeren Sprachkanal loeschen",
                ),
                ..Default::default()
            },
        ],
        ..Default::default()
    }
}

fn actor_info(interaction: &Interaction) -> (&str, u64) {
    let user_id = interaction
        .member
        .as_ref()
        .and_then(|m| m.user.as_ref())
        .or(interaction.user.as_ref())
        .map(|u| u.id.as_str())
        .unwrap_or("");
    let perms = interaction
        .member
        .as_ref()
        .map(|m| m.permissions)
        .unwrap_or(0);
    (user_id, perms)
}

fn get_sub_channel_id<'a>(sub_opts: &'a [CommandOption], name: &str) -> Option<&'a str> {
    match &sub_opts.iter().find(|o| o.name == name)?.value {
        CommandOptionValue::Channel(v) => Some(v.as_str()),
        _ => None,
    }
}

fn build_single_input_modal(
    custom_id: &str,
    title: &str,
    input_id: &str,
    label: &str,
    placeholder: &str,
    max_length: u16,
) -> InteractionResponse {
    InteractionResponse {
        kind: InteractionResponseType::Modal,
        data: Some(InteractionResponseData {
            custom_id: custom_id.to_string(),
            title: title.to_string(),
            components: vec![ActionRow {
                components: vec![Component::TextInput {
                    custom_id: input_id.to_string(),
                    label: label.to_string(),
                    style: TextInputStyle::Short,
                    placeholder: placeholder.to_string(),
                    value: String::new(),
                    required: true,
                    min_length: Some(1),
                    max_length: Some(max_length),
                }],
            }],
            ..Default::default()
        }),
    }
}

fn build_user_picker_response(
    custom_id: &str,
    content: &str,
    placeholder: &str,
) -> InteractionResponse {
    InteractionResponse {
        kind: InteractionResponseType::ChannelMessageWithSource,
        data: Some(InteractionResponseData {
            content: content.to_string(),
            components: vec![ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::User,
                    custom_id: custom_id.to_string(),
                    placeholder: placeholder.to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options: Vec::new(),
                    channel_types: Vec::new(),
                    disabled: false,
                }],
            }],
            flags: EPHEMERAL_FLAG,
            ..Default::default()
        }),
    }
}

impl TempVoiceService {
    pub async fn build_control_panel_message(&self, guild_id: &str, locale: Locale) -> MessageSend {
        let settings = match self.repo.get_settings(guild_id).await {
            Ok(s) => s,
            Err(err) => {
                warn!(guild_id, error = %err, "tempvoice: failed to load settings for panel");
                TempVoiceSettings::default_for(guild_id)
            }
        };
        let theme = match self.guilds.get(guild_id).await {
            Ok(t) => t,
            Err(err) => {
                warn!(guild_id, error = %err, "tempvoice: failed to load guild theme for panel");
                Default::default()
            }
        };

        let creator_value = if settings.creator_channel_id.is_empty() {
            pick(
                locale,
                "⚪ Not configured",
                "⚪ Ayarlanmadı",
                "⚪ Nicht eingerichtet",
            )
            .to_string()
        } else {
            format!("🟢 <#{}>", settings.creator_channel_id)
        };
        let limit_value = if settings.default_user_limit == 0 {
            pick(locale, "Unlimited", "Sınırsız", "Unbegrenzt").to_string()
        } else {
            settings.default_user_limit.to_string()
        };
        let defaults_value = match locale {
            Locale::En => format!(
                "Limit: {limit_value} • {} kbps",
                settings.default_bitrate_kbps
            ),
            Locale::Tr => format!(
                "Sınır: {limit_value} • {} kbps",
                settings.default_bitrate_kbps
            ),
            Locale::De => format!(
                "Limit: {limit_value} • {} kbps",
                settings.default_bitrate_kbps
            ),
        };

        let mut embed = Embed {
            title: "TempVoice".to_string(),
            description: pick(
                locale,
                "Join the creator channel to spin up your own voice room. Use the controls below while inside your room to rename it, adjust limits, manage access, or transfer ownership.",
                "Kendi ses odanı oluşturmak için oluşturma kanalına katıl. Odandayken aşağıdaki kontrollerle adını değiştirebilir, sınırları ayarlayabilir, erişimi yönetebilir veya sahipliği aktarabilirsin.",
                "Tritt dem Erstellungs-Kanal bei, um deinen eigenen Sprachraum zu erstellen. Nutze die Bedienelemente unten in deinem Raum, um Namen, Limits, Zugriff oder Besitz zu verwalten.",
            )
            .to_string(),
            fields: vec![
                EmbedField {
                    name: pick(locale, "Status", "Durum", "Status").to_string(),
                    value: status_badge(settings.enabled).to_string(),
                    inline: true,
                },
                EmbedField {
                    name: pick(locale, "Creator Channel", "Oluşturma Kanalı", "Erstellungs-Kanal")
                        .to_string(),
                    value: creator_value,
                    inline: true,
                },
                EmbedField {
                    name: pick(locale, "Defaults", "Varsayılanlar", "Standards").to_string(),
                    value: defaults_value,
                    inline: true,
                },
                EmbedField {
                    name: pick(locale, "Controls", "Kontroller", "Steuerung").to_string(),
                    value: pick(
                        locale,
                        "Rename, limit, bitrate, lock/hide, claim, kick, transfer, delete, permit, and reject.",
                        "Adlandır, sınır, bit hızı, kilitle/gizle, devral, çıkar, aktar, sil, izin ver ve engelle.",
                        "Umbenennen, Limit, Bitrate, Sperren/Verstecken, Übernehmen, Kicken, Übergeben, Löschen, Erlauben und Ablehnen.",
                    )
                    .to_string(),
                    inline: false,
                },
            ],
            ..Default::default()
        };

        apply_guild_theme(
            &mut embed,
            &theme.embed_color,
            &theme.embed_footer,
            self.default_embed_color,
        );
        sanitize_embed_bounds(&mut embed);

        let components = vec![
            ActionRow {
                components: vec![
                    Component::Button {
                        custom_id: format!("{TEMPVOICE_UI_PREFIX}rename"),
                        label: pick(locale, "Rename", "Adlandır", "Umbenennen").to_string(),
                        style: ButtonStyle::Secondary,
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{TEMPVOICE_UI_PREFIX}limit"),
                        label: pick(locale, "Limit", "Sınır", "Limit").to_string(),
                        style: ButtonStyle::Secondary,
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{TEMPVOICE_UI_PREFIX}bitrate"),
                        label: pick(locale, "Bitrate", "Bit Hızı", "Bitrate").to_string(),
                        style: ButtonStyle::Secondary,
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{TEMPVOICE_UI_PREFIX}lock"),
                        label: pick(locale, "Lock / Unlock", "Kilitle / Aç", "Sperren / Öffnen")
                            .to_string(),
                        style: ButtonStyle::Secondary,
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{TEMPVOICE_UI_PREFIX}hide"),
                        label: pick(
                            locale,
                            "Hide / Unhide",
                            "Gizle / Göster",
                            "Verstecken / Zeigen",
                        )
                        .to_string(),
                        style: ButtonStyle::Secondary,
                        disabled: false,
                        url: None,
                    },
                ],
            },
            ActionRow {
                components: vec![
                    Component::Button {
                        custom_id: format!("{TEMPVOICE_UI_PREFIX}claim"),
                        label: pick(locale, "Claim", "Devral", "Übernehmen").to_string(),
                        style: ButtonStyle::Primary,
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{TEMPVOICE_UI_PREFIX}kick"),
                        label: pick(locale, "Kick", "Çıkar", "Kicken").to_string(),
                        style: ButtonStyle::Secondary,
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{TEMPVOICE_UI_PREFIX}transfer"),
                        label: pick(locale, "Transfer", "Aktar", "Übergeben").to_string(),
                        style: ButtonStyle::Secondary,
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{TEMPVOICE_UI_PREFIX}delete"),
                        label: pick(locale, "Delete", "Sil", "Löschen").to_string(),
                        style: ButtonStyle::Danger,
                        disabled: false,
                        url: None,
                    },
                ],
            },
            ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::User,
                    custom_id: format!("{TEMPVOICE_UI_PREFIX}permit"),
                    placeholder: pick(
                        locale,
                        "Permit / trust a member",
                        "Bir üyeye izin ver",
                        "Mitglied erlauben / vertrauen",
                    )
                    .to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options: Vec::new(),
                    channel_types: Vec::new(),
                    disabled: false,
                }],
            },
            ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::User,
                    custom_id: format!("{TEMPVOICE_UI_PREFIX}reject"),
                    placeholder: pick(
                        locale,
                        "Reject / block a member",
                        "Bir uyeyi engelle",
                        "Mitglied ablehnen / blockieren",
                    )
                    .to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options: Vec::new(),
                    channel_types: Vec::new(),
                    disabled: false,
                }],
            },
        ];

        MessageSend {
            content: String::new(),
            embeds: vec![embed],
            components,
            suppress_mentions: true,
        }
    }

    pub async fn publish_control_panel(
        &self,
        client: &dyn DiscordClient,
        guild_id: &str,
        locale: Locale,
    ) -> Result<String, RoomError> {
        let mut settings = self.repo.get_settings(guild_id).await.map_err(|err| {
            warn!(guild_id, error = %err, "tempvoice: failed to load settings for panel publish");
            RoomError::DbError
        })?;

        if settings.interface_channel_id.is_empty() {
            return Err(RoomError::InvalidInput(
                pick(
                    locale,
                    "No interface channel is configured. Run `/tempvoice setup` with an `interface` channel first.",
                    "Arayuz kanali ayarlanmamis. Once `/tempvoice setup` komutunu bir `interface` kanaliyla calistir.",
                    "Es ist kein Bedienfeld-Kanal eingerichtet. Fuehre zuerst `/tempvoice setup` mit einem `interface`-Kanal aus.",
                )
                .to_string(),
            ));
        }

        let msg = self.build_control_panel_message(guild_id, locale).await;
        if !settings.interface_message_id.is_empty() {
            match client
                .channel_message_edit(
                    &settings.interface_channel_id,
                    &settings.interface_message_id,
                    msg.clone(),
                )
                .await
            {
                Ok(()) => return Ok(settings.interface_message_id),
                Err(err) => {
                    warn!(
                        guild_id,
                        channel_id = %settings.interface_channel_id,
                        message_id = %settings.interface_message_id,
                        error = %err,
                        "tempvoice: failed to edit existing control panel; sending a new one"
                    );
                }
            }
        }

        let msg_id = client
            .channel_message_send_returning_id(&settings.interface_channel_id, msg)
            .await
            .map_err(|err| {
                warn!(
                    guild_id,
                    channel_id = %settings.interface_channel_id,
                    error = %err,
                    "tempvoice: failed to send control panel message"
                );
                RoomError::ApiError
            })?;

        settings.interface_message_id = msg_id.clone();
        self.repo.upsert_settings(&settings).await.map_err(|err| {
            warn!(guild_id, error = %err, "tempvoice: failed to save interface_message_id");
            RoomError::DbError
        })?;

        Ok(msg_id)
    }

    pub async fn handle_command(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        let locale = Locale::from_interaction(&interaction);
        if !self
            .require_guild(client.as_ref(), &interaction, locale)
            .await
        {
            return;
        }
        let Some(data) = interaction.application_command_data() else {
            return;
        };
        let Some((sub, sub_opts)) = data.subcommand() else {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Please choose a `/tempvoice` subcommand.",
                    "Lutfen bir `/tempvoice` alt komutu sec.",
                    "Bitte waehle einen `/tempvoice`-Unterbefehl.",
                ),
            )
            .await;
            return;
        };

        let (actor_id, actor_perms) = actor_info(&interaction);
        let guild_id = &interaction.guild_id;

        match sub {
            "setup" => {
                if !self
                    .require_manage_guild(client.as_ref(), &interaction, locale)
                    .await
                {
                    return;
                }
                let Some(creator_id) = get_sub_channel_id(sub_opts, "creator") else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Please specify a creator voice channel.",
                            "Lutfen bir olusturma ses kanali belirt.",
                            "Bitte gib einen Erstellungs-Sprachkanal an.",
                        ),
                    )
                    .await;
                    return;
                };

                let mut settings = match self.repo.get_settings(guild_id).await {
                    Ok(s) => s,
                    Err(err) => {
                        warn!(guild_id, error = %err, "tempvoice: setup load failed");
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            &RoomError::DbError.user_message(locale),
                        )
                        .await;
                        return;
                    }
                };

                if let Some(raw_limit) = ApplicationCommandData::get_sub_int(sub_opts, "limit") {
                    match validate_user_limit(raw_limit) {
                        Ok(l) => settings.default_user_limit = l,
                        Err(e) => {
                            reply_ephemeral(client.as_ref(), &interaction, &e).await;
                            return;
                        }
                    }
                }
                if let Some(raw_kbps) = ApplicationCommandData::get_sub_int(sub_opts, "bitrate") {
                    match validate_bitrate_kbps(raw_kbps) {
                        Ok(b) => settings.default_bitrate_kbps = b,
                        Err(e) => {
                            reply_ephemeral(client.as_ref(), &interaction, &e).await;
                            return;
                        }
                    }
                }
                if let Some(raw_tpl) = ApplicationCommandData::get_sub_string(sub_opts, "template")
                {
                    match sanitize_channel_name(raw_tpl) {
                        Some(tpl) => settings.name_template = tpl,
                        None => {
                            reply_ephemeral(
                                client.as_ref(),
                                &interaction,
                                pick(
                                    locale,
                                    "Name template cannot be empty.",
                                    "Oda adi sablonu bos olamaz.",
                                    "Die Namensvorlage darf nicht leer sein.",
                                ),
                            )
                            .await;
                            return;
                        }
                    }
                }

                let deferred = defer_ephemeral(&client, &interaction).await;

                if !verify_tempvoice_channel_guild(client.as_ref(), creator_id, guild_id).await {
                    reply_or_edit(
                        &client,
                        &interaction,
                        deferred,
                        pick(
                            locale,
                            "Selected creator channel does not belong to this server.",
                            "Seçilen oluşturucu kanal bu sunucuya ait değil.",
                            "Der ausgewählte Erstellerkanal gehört nicht zu diesem Server.",
                        ),
                    )
                    .await;
                    return;
                }
                settings.enabled = true;
                settings.creator_channel_id = creator_id.to_string();
                if let Some(cat_id) = get_sub_channel_id(sub_opts, "category") {
                    if !verify_tempvoice_channel_guild(client.as_ref(), cat_id, guild_id).await {
                        reply_or_edit(
                            &client,
                            &interaction,
                            deferred,
                            pick(
                                locale,
                                "Selected category does not belong to this server.",
                                "Seçilen kategori bu sunucuya ait değil.",
                                "Die ausgewählte Kategorie gehört nicht zu diesem Server.",
                            ),
                        )
                        .await;
                        return;
                    }
                    settings.category_id = cat_id.to_string();
                }
                if let Some(iface_id) = get_sub_channel_id(sub_opts, "interface") {
                    if !verify_tempvoice_channel_guild(client.as_ref(), iface_id, guild_id).await {
                        reply_or_edit(
                            &client,
                            &interaction,
                            deferred,
                            pick(
                                locale,
                                "Selected interface channel does not belong to this server.",
                                "Seçilen arayüz kanalı bu sunucuya ait değil.",
                                "Der ausgewählte Interface-Kanal gehört nicht zu diesem Server.",
                            ),
                        )
                        .await;
                        return;
                    }
                    if settings.interface_channel_id != iface_id {
                        settings.interface_channel_id = iface_id.to_string();
                        settings.interface_message_id.clear();
                    }
                }

                if let Err(err) = self.repo.upsert_settings(&settings).await {
                    warn!(guild_id, error = %err, "tempvoice: setup upsert failed");
                    reply_or_edit(
                        &client,
                        &interaction,
                        deferred,
                        &RoomError::DbError.user_message(locale),
                    )
                    .await;
                    return;
                }

                let mut msg = match locale {
                    Locale::En => format!(
                        "TempVoice enabled. Creator: <#{}>, default limit: {}, bitrate: {} kbps.",
                        settings.creator_channel_id,
                        settings.default_user_limit,
                        settings.default_bitrate_kbps
                    ),
                    Locale::Tr => format!(
                        "TempVoice etkinleştirildi. Oluşturucu: <#{}>, varsayılan sınır: {}, bit hızı: {} kbps.",
                        settings.creator_channel_id,
                        settings.default_user_limit,
                        settings.default_bitrate_kbps
                    ),
                    Locale::De => format!(
                        "TempVoice aktiviert. Ersteller: <#{}>, Standard-Limit: {}, Bitrate: {} kbps.",
                        settings.creator_channel_id,
                        settings.default_user_limit,
                        settings.default_bitrate_kbps
                    ),
                };

                if !settings.interface_channel_id.is_empty() {
                    match self
                        .publish_control_panel(client.as_ref(), guild_id, locale)
                        .await
                    {
                        Ok(_) => {
                            let panel_note = match locale {
                                Locale::En => format!(
                                    "\nControl panel published in <#{}>.",
                                    settings.interface_channel_id
                                ),
                                Locale::Tr => format!(
                                    "\nKontrol paneli <#{}> kanalında yayınlandı.",
                                    settings.interface_channel_id
                                ),
                                Locale::De => format!(
                                    "\nBedienfeld wurde in <#{}> veröffentlicht.",
                                    settings.interface_channel_id
                                ),
                            };
                            msg.push_str(&panel_note);
                        }
                        Err(err) => {
                            warn!(guild_id, channel_id = %settings.interface_channel_id, error = ?err, "tempvoice: setup auto-publish failed");
                            let warn_note = match locale {
                                Locale::En => format!(
                                    "\nCould not publish the control panel to <#{}>. Check the bot's send/embed permissions and run `/tempvoice panel`.",
                                    settings.interface_channel_id
                                ),
                                Locale::Tr => format!(
                                    "\nKontrol paneli <#{}> kanalına gönderilemedi. Botun mesaj/embed izinlerini kontrol edip `/tempvoice panel` çalıştır.",
                                    settings.interface_channel_id
                                ),
                                Locale::De => format!(
                                    "\nDas Bedienfeld konnte nicht in <#{}> gesendet werden. Prüfe die Sende-/Embed-Rechte des Bots und führe `/tempvoice panel` aus.",
                                    settings.interface_channel_id
                                ),
                            };
                            msg.push_str(&warn_note);
                        }
                    }
                }

                reply_or_edit(&client, &interaction, deferred, &msg).await;
            }
            "panel" => {
                if !self
                    .require_manage_guild(client.as_ref(), &interaction, locale)
                    .await
                {
                    return;
                }
                match self
                    .publish_control_panel(client.as_ref(), guild_id, locale)
                    .await
                {
                    Ok(_) => {
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            pick(
                                locale,
                                "TempVoice control panel published.",
                                "TempVoice kontrol paneli yayinlandi.",
                                "TempVoice-Bedienfeld wurde veroeffentlicht.",
                            ),
                        )
                        .await;
                    }
                    Err(err) => {
                        reply_ephemeral(client.as_ref(), &interaction, &err.user_message(locale))
                            .await;
                    }
                }
            }
            "status" => {
                if !self
                    .require_manage_guild(client.as_ref(), &interaction, locale)
                    .await
                {
                    return;
                }
                let settings = match self.repo.get_settings(guild_id).await {
                    Ok(s) => s,
                    Err(err) => {
                        warn!(guild_id, error = %err, "tempvoice: status load failed");
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            &RoomError::DbError.user_message(locale),
                        )
                        .await;
                        return;
                    }
                };
                let active_count = match self.repo.list_channels(guild_id).await {
                    Ok(v) => v.len(),
                    Err(err) => {
                        warn!(guild_id, error = %err, "tempvoice: status list_channels failed");
                        0
                    }
                };
                let creator = if settings.creator_channel_id.is_empty() {
                    pick(locale, "Not set", "Ayarlanmadi", "Nicht festgelegt").to_string()
                } else {
                    format!("<#{}>", settings.creator_channel_id)
                };
                let category = if settings.category_id.is_empty() {
                    pick(locale, "Not set", "Ayarlanmadi", "Nicht festgelegt").to_string()
                } else {
                    format!("<#{}>", settings.category_id)
                };
                let iface = if settings.interface_channel_id.is_empty() {
                    pick(locale, "Not set", "Ayarlanmadi", "Nicht festgelegt").to_string()
                } else {
                    format!("<#{}>", settings.interface_channel_id)
                };
                let msg = match locale {
                    Locale::En => format!(
                        "TempVoice: {}\nCreator: {creator}\nCategory: {category}\nInterface: {iface}\nTemplate: `{}`\nDefaults: limit {}, {} kbps\nActive rooms: **{active_count}**",
                        status_badge(settings.enabled),
                        settings.name_template,
                        settings.default_user_limit,
                        settings.default_bitrate_kbps
                    ),
                    Locale::Tr => format!(
                        "TempVoice: {}\nOlusturucu: {creator}\nKategori: {category}\nArayuz: {iface}\nSablon: `{}`\nVarsayilan: sinir {}, {} kbps\nAktif odalar: **{active_count}**",
                        status_badge(settings.enabled),
                        settings.name_template,
                        settings.default_user_limit,
                        settings.default_bitrate_kbps
                    ),
                    Locale::De => format!(
                        "TempVoice: {}\nErsteller: {creator}\nKategorie: {category}\nBedienfeld: {iface}\nVorlage: `{}`\nStandards: Limit {}, {} kbps\nAktive Raeume: **{active_count}**",
                        status_badge(settings.enabled),
                        settings.name_template,
                        settings.default_user_limit,
                        settings.default_bitrate_kbps
                    ),
                };
                reply_ephemeral(client.as_ref(), &interaction, &msg).await;
            }
            "disable" => {
                if !self
                    .require_manage_guild(client.as_ref(), &interaction, locale)
                    .await
                {
                    return;
                }
                let mut settings = match self.repo.get_settings(guild_id).await {
                    Ok(s) => s,
                    Err(err) => {
                        warn!(guild_id, error = %err, "tempvoice: disable load failed");
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            &RoomError::DbError.user_message(locale),
                        )
                        .await;
                        return;
                    }
                };
                settings.enabled = false;
                if let Err(err) = self.repo.upsert_settings(&settings).await {
                    warn!(guild_id, error = %err, "tempvoice: disable upsert failed");
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        &RoomError::DbError.user_message(locale),
                    )
                    .await;
                    return;
                }
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "TempVoice has been disabled for this server.",
                        "Bu sunucuda TempVoice devre disi birakildi.",
                        "TempVoice wurde fuer diesen Server deaktiviert.",
                    ),
                )
                .await;
            }
            "rename" => {
                let name = ApplicationCommandData::get_sub_string(sub_opts, "name").unwrap_or("");
                match self
                    .rename_room(client.as_ref(), guild_id, actor_id, actor_perms, name)
                    .await
                {
                    Ok(_) => {
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            pick(
                                locale,
                                "Room renamed.",
                                "Oda yeniden adlandirildi.",
                                "Raum umbenannt.",
                            ),
                        )
                        .await
                    }
                    Err(e) => {
                        reply_ephemeral(client.as_ref(), &interaction, &e.user_message(locale))
                            .await
                    }
                }
            }
            "limit" => {
                let Some(max) = ApplicationCommandData::get_sub_int(sub_opts, "max") else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Missing `max` value.",
                            "`max` degeri eksik.",
                            "Wert `max` fehlt.",
                        ),
                    )
                    .await;
                    return;
                };
                match self
                    .set_room_limit(client.as_ref(), guild_id, actor_id, actor_perms, max)
                    .await
                {
                    Ok(ch) => {
                        let msg = match locale {
                            Locale::En => format!("Room user limit set to **{}**.", ch.user_limit),
                            Locale::Tr => format!(
                                "Oda kullanici siniri **{}** olarak ayarlandi.",
                                ch.user_limit
                            ),
                            Locale::De => {
                                format!("Benutzerlimit auf **{}** gesetzt.", ch.user_limit)
                            }
                        };
                        reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                    }
                    Err(e) => {
                        reply_ephemeral(client.as_ref(), &interaction, &e.user_message(locale))
                            .await
                    }
                }
            }
            "bitrate" => {
                let Some(kbps) = ApplicationCommandData::get_sub_int(sub_opts, "kbps") else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Missing `kbps` value.",
                            "`kbps` degeri eksik.",
                            "Wert `kbps` fehlt.",
                        ),
                    )
                    .await;
                    return;
                };
                match self
                    .set_room_bitrate(client.as_ref(), guild_id, actor_id, actor_perms, kbps)
                    .await
                {
                    Ok(ch) => {
                        let msg = match locale {
                            Locale::En => {
                                format!("Room bitrate set to **{} kbps**.", ch.bitrate_kbps)
                            }
                            Locale::Tr => format!(
                                "Oda bit hizi **{} kbps** olarak ayarlandi.",
                                ch.bitrate_kbps
                            ),
                            Locale::De => {
                                format!("Bitrate auf **{} kbps** gesetzt.", ch.bitrate_kbps)
                            }
                        };
                        reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                    }
                    Err(e) => {
                        reply_ephemeral(client.as_ref(), &interaction, &e.user_message(locale))
                            .await
                    }
                }
            }
            "lock" => {
                self.reply_lock_result(
                    client.as_ref(),
                    &interaction,
                    locale,
                    self.set_lock(client.as_ref(), guild_id, actor_id, actor_perms, true)
                        .await,
                )
                .await;
            }
            "unlock" => {
                self.reply_lock_result(
                    client.as_ref(),
                    &interaction,
                    locale,
                    self.set_lock(client.as_ref(), guild_id, actor_id, actor_perms, false)
                        .await,
                )
                .await;
            }
            "hide" => {
                self.reply_hide_result(
                    client.as_ref(),
                    &interaction,
                    locale,
                    self.set_hide(client.as_ref(), guild_id, actor_id, actor_perms, true)
                        .await,
                )
                .await;
            }
            "unhide" => {
                self.reply_hide_result(
                    client.as_ref(),
                    &interaction,
                    locale,
                    self.set_hide(client.as_ref(), guild_id, actor_id, actor_perms, false)
                        .await,
                )
                .await;
            }
            "permit" => {
                let Some(target) = ApplicationCommandData::get_sub_user_id(sub_opts, "user") else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Missing `user` option.",
                            "`user` secenegi eksik.",
                            "Option `user` fehlt.",
                        ),
                    )
                    .await;
                    return;
                };
                self.exec_permit(
                    client.as_ref(),
                    &interaction,
                    locale,
                    guild_id,
                    actor_id,
                    actor_perms,
                    target,
                )
                .await;
            }
            "reject" => {
                let Some(target) = ApplicationCommandData::get_sub_user_id(sub_opts, "user") else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Missing `user` option.",
                            "`user` secenegi eksik.",
                            "Option `user` fehlt.",
                        ),
                    )
                    .await;
                    return;
                };
                self.exec_reject(
                    client.as_ref(),
                    &interaction,
                    locale,
                    guild_id,
                    actor_id,
                    actor_perms,
                    target,
                )
                .await;
            }
            "kick" => {
                let Some(target) = ApplicationCommandData::get_sub_user_id(sub_opts, "user") else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Missing `user` option.",
                            "`user` secenegi eksik.",
                            "Option `user` fehlt.",
                        ),
                    )
                    .await;
                    return;
                };
                self.exec_kick(
                    client.as_ref(),
                    &interaction,
                    locale,
                    guild_id,
                    actor_id,
                    actor_perms,
                    target,
                )
                .await;
            }
            "transfer" => {
                let Some(target) = ApplicationCommandData::get_sub_user_id(sub_opts, "user") else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Missing `user` option.",
                            "`user` secenegi eksik.",
                            "Option `user` fehlt.",
                        ),
                    )
                    .await;
                    return;
                };
                self.exec_transfer(
                    client.as_ref(),
                    &interaction,
                    locale,
                    guild_id,
                    actor_id,
                    actor_perms,
                    target,
                )
                .await;
            }
            "claim" => {
                self.exec_claim(
                    client.as_ref(),
                    &interaction,
                    locale,
                    guild_id,
                    actor_id,
                    actor_perms,
                )
                .await;
            }
            "delete" => {
                self.exec_delete(
                    client.as_ref(),
                    &interaction,
                    locale,
                    guild_id,
                    actor_id,
                    actor_perms,
                )
                .await;
            }
            _ => {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Unknown `/tempvoice` subcommand.",
                        "Bilinmeyen `/tempvoice` alt komutu.",
                        "Unbekannter `/tempvoice`-Unterbefehl.",
                    ),
                )
                .await;
            }
        }
    }

    pub async fn handle_component(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        let locale = Locale::from_interaction(&interaction);
        if !self
            .require_guild(client.as_ref(), &interaction, locale)
            .await
        {
            return;
        }
        let Some(data) = interaction.message_component_data() else {
            return;
        };
        let Some(action) = data.custom_id.strip_prefix(TEMPVOICE_UI_PREFIX) else {
            return;
        };

        let (actor_id, actor_perms) = actor_info(&interaction);
        let guild_id = &interaction.guild_id;

        match action {
            "rename" => {
                let resp = build_single_input_modal(
                    &format!("{TEMPVOICE_MODAL_PREFIX}rename"),
                    pick(locale, "Rename Room", "Odayi Adlandir", "Raum umbenennen"),
                    "name",
                    pick(locale, "New name", "Yeni ad", "Neuer Name"),
                    "1-100",
                    100,
                );
                if let Err(err) = client.interaction_respond(&interaction, resp).await {
                    warn!(guild_id, error = %err, "tempvoice: failed to open rename modal");
                }
            }
            "limit" => {
                let resp = build_single_input_modal(
                    &format!("{TEMPVOICE_MODAL_PREFIX}limit"),
                    pick(
                        locale,
                        "Set User Limit",
                        "Kullanici Siniri",
                        "Benutzerlimit",
                    ),
                    "limit",
                    pick(
                        locale,
                        "Max users (0 = unlimited)",
                        "Maksimum kullanici (0 = sinirsiz)",
                        "Max. Benutzer (0 = unbegrenzt)",
                    ),
                    "0-99",
                    2,
                );
                if let Err(err) = client.interaction_respond(&interaction, resp).await {
                    warn!(guild_id, error = %err, "tempvoice: failed to open limit modal");
                }
            }
            "bitrate" => {
                let resp = build_single_input_modal(
                    &format!("{TEMPVOICE_MODAL_PREFIX}bitrate"),
                    pick(locale, "Set Bitrate", "Bit Hizi", "Bitrate festlegen"),
                    "bitrate",
                    pick(
                        locale,
                        "Bitrate (kbps)",
                        "Bit hizi (kbps)",
                        "Bitrate (kbps)",
                    ),
                    "8-96",
                    2,
                );
                if let Err(err) = client.interaction_respond(&interaction, resp).await {
                    warn!(guild_id, error = %err, "tempvoice: failed to open bitrate modal");
                }
            }
            "lock" => {
                self.reply_lock_result(
                    client.as_ref(),
                    &interaction,
                    locale,
                    self.toggle_lock(client.as_ref(), guild_id, actor_id, actor_perms)
                        .await,
                )
                .await;
            }
            "hide" => {
                self.reply_hide_result(
                    client.as_ref(),
                    &interaction,
                    locale,
                    self.toggle_hide(client.as_ref(), guild_id, actor_id, actor_perms)
                        .await,
                )
                .await;
            }
            "claim" => {
                self.exec_claim(
                    client.as_ref(),
                    &interaction,
                    locale,
                    guild_id,
                    actor_id,
                    actor_perms,
                )
                .await;
            }
            "delete" => {
                self.exec_delete(
                    client.as_ref(),
                    &interaction,
                    locale,
                    guild_id,
                    actor_id,
                    actor_perms,
                )
                .await;
            }
            "kick" => {
                let resp = build_user_picker_response(
                    &format!("{TEMPVOICE_UI_PREFIX}kick_sel"),
                    pick(
                        locale,
                        "Select a member to disconnect from your room.",
                        "Odandan cikarilacak uyeyi sec.",
                        "Waehle ein Mitglied zum Trennen aus deinem Raum.",
                    ),
                    pick(
                        locale,
                        "Select a member to kick",
                        "Cikarilacak uyeyi sec",
                        "Mitglied zum Kicken waehlen",
                    ),
                );
                if let Err(err) = client.interaction_respond(&interaction, resp).await {
                    warn!(guild_id, error = %err, "tempvoice: failed to open kick picker");
                }
            }
            "transfer" => {
                let resp = build_user_picker_response(
                    &format!("{TEMPVOICE_UI_PREFIX}transfer_sel"),
                    pick(
                        locale,
                        "Select a member to transfer ownership to.",
                        "Sahipligi aktaracagin uyeyi sec.",
                        "Waehle ein Mitglied fuer die Uebergabe.",
                    ),
                    pick(
                        locale,
                        "Select a new room owner",
                        "Yeni oda sahibini sec",
                        "Neuen Raumbesitzer waehlen",
                    ),
                );
                if let Err(err) = client.interaction_respond(&interaction, resp).await {
                    warn!(guild_id, error = %err, "tempvoice: failed to open transfer picker");
                }
            }
            "permit" => {
                let Some(target) = data.values.first() else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "No member selected.",
                            "Uye secilmedi.",
                            "Kein Mitglied ausgewaehlt.",
                        ),
                    )
                    .await;
                    return;
                };
                self.exec_permit(
                    client.as_ref(),
                    &interaction,
                    locale,
                    guild_id,
                    actor_id,
                    actor_perms,
                    target,
                )
                .await;
            }
            "reject" => {
                let Some(target) = data.values.first() else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "No member selected.",
                            "Uye secilmedi.",
                            "Kein Mitglied ausgewaehlt.",
                        ),
                    )
                    .await;
                    return;
                };
                self.exec_reject(
                    client.as_ref(),
                    &interaction,
                    locale,
                    guild_id,
                    actor_id,
                    actor_perms,
                    target,
                )
                .await;
            }
            "kick_sel" => {
                let Some(target) = data.values.first() else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "No member selected.",
                            "Uye secilmedi.",
                            "Kein Mitglied ausgewaehlt.",
                        ),
                    )
                    .await;
                    return;
                };
                self.exec_kick(
                    client.as_ref(),
                    &interaction,
                    locale,
                    guild_id,
                    actor_id,
                    actor_perms,
                    target,
                )
                .await;
            }
            "transfer_sel" => {
                let Some(target) = data.values.first() else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "No member selected.",
                            "Uye secilmedi.",
                            "Kein Mitglied ausgewaehlt.",
                        ),
                    )
                    .await;
                    return;
                };
                self.exec_transfer(
                    client.as_ref(),
                    &interaction,
                    locale,
                    guild_id,
                    actor_id,
                    actor_perms,
                    target,
                )
                .await;
            }
            _ => {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Unknown TempVoice action.",
                        "Bilinmeyen TempVoice islemi.",
                        "Unbekannte TempVoice-Aktion.",
                    ),
                )
                .await;
            }
        }
    }

    pub async fn handle_modal(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        let locale = Locale::from_interaction(&interaction);
        if !self
            .require_guild(client.as_ref(), &interaction, locale)
            .await
        {
            return;
        }
        let Some(data) = interaction.modal_submit_data() else {
            return;
        };
        let Some(action) = data.custom_id.strip_prefix(TEMPVOICE_MODAL_PREFIX) else {
            return;
        };

        let (actor_id, actor_perms) = actor_info(&interaction);
        let guild_id = &interaction.guild_id;

        match action {
            "rename" => {
                let raw = data.get_value("name").unwrap_or("");
                match self
                    .rename_room(client.as_ref(), guild_id, actor_id, actor_perms, raw)
                    .await
                {
                    Ok(_) => {
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            pick(
                                locale,
                                "Room renamed.",
                                "Oda yeniden adlandirildi.",
                                "Raum umbenannt.",
                            ),
                        )
                        .await
                    }
                    Err(e) => {
                        reply_ephemeral(client.as_ref(), &interaction, &e.user_message(locale))
                            .await
                    }
                }
            }
            "limit" => {
                let raw = data.get_value("limit").unwrap_or("").trim();
                let Ok(val) = raw.parse::<i64>() else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Please enter a whole number between 0 and 99.",
                            "Lutfen 0 ile 99 arasinda bir tam sayi gir.",
                            "Bitte gib eine ganze Zahl zwischen 0 und 99 ein.",
                        ),
                    )
                    .await;
                    return;
                };
                match self
                    .set_room_limit(client.as_ref(), guild_id, actor_id, actor_perms, val)
                    .await
                {
                    Ok(ch) => {
                        let msg = match locale {
                            Locale::En => format!("Room user limit set to **{}**.", ch.user_limit),
                            Locale::Tr => format!(
                                "Oda kullanici siniri **{}** olarak ayarlandi.",
                                ch.user_limit
                            ),
                            Locale::De => {
                                format!("Benutzerlimit auf **{}** gesetzt.", ch.user_limit)
                            }
                        };
                        reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                    }
                    Err(e) => {
                        reply_ephemeral(client.as_ref(), &interaction, &e.user_message(locale))
                            .await
                    }
                }
            }
            "bitrate" => {
                let raw = data.get_value("bitrate").unwrap_or("").trim();
                let Ok(val) = raw.parse::<i64>() else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Please enter a whole number between 8 and 96.",
                            "Lutfen 8 ile 96 arasinda bir tam sayi gir.",
                            "Bitte gib eine ganze Zahl zwischen 8 und 96 ein.",
                        ),
                    )
                    .await;
                    return;
                };
                match self
                    .set_room_bitrate(client.as_ref(), guild_id, actor_id, actor_perms, val)
                    .await
                {
                    Ok(ch) => {
                        let msg = match locale {
                            Locale::En => {
                                format!("Room bitrate set to **{} kbps**.", ch.bitrate_kbps)
                            }
                            Locale::Tr => format!(
                                "Oda bit hizi **{} kbps** olarak ayarlandi.",
                                ch.bitrate_kbps
                            ),
                            Locale::De => {
                                format!("Bitrate auf **{} kbps** gesetzt.", ch.bitrate_kbps)
                            }
                        };
                        reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                    }
                    Err(e) => {
                        reply_ephemeral(client.as_ref(), &interaction, &e.user_message(locale))
                            .await
                    }
                }
            }
            _ => {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Unknown TempVoice form.",
                        "Bilinmeyen TempVoice formu.",
                        "Unbekanntes TempVoice-Formular.",
                    ),
                )
                .await;
            }
        }
    }

    async fn require_guild(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        locale: Locale,
    ) -> bool {
        if !interaction.guild_id.is_empty() {
            return true;
        }
        reply_ephemeral(
            client,
            interaction,
            pick(
                locale,
                "This command can only be used inside a server.",
                "Bu komut yalnizca bir sunucu icinde kullanilabilir.",
                "Dieser Befehl kann nur innerhalb eines Servers verwendet werden.",
            ),
        )
        .await;
        false
    }

    async fn require_manage_guild(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        locale: Locale,
    ) -> bool {
        if has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            return true;
        }
        reply_ephemeral(
            client,
            interaction,
            pick(
                locale,
                "You need Manage Server permission to run this command.",
                "Bu komutu calistirmak icin Sunucuyu Yonet iznine ihtiyacin var.",
                "Du benoetigst die Berechtigung Server verwalten fuer diesen Befehl.",
            ),
        )
        .await;
        false
    }

    async fn reply_lock_result(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        locale: Locale,
        res: Result<crate::store::TempVoiceChannel, RoomError>,
    ) {
        match res {
            Ok(ch) => {
                let msg = if ch.locked {
                    pick(locale, "Room locked.", "Oda kilitlendi.", "Raum gesperrt.")
                } else {
                    pick(
                        locale,
                        "Room unlocked.",
                        "Odanin kilidi acildi.",
                        "Raum entsperrt.",
                    )
                };
                reply_ephemeral(client, interaction, msg).await;
            }
            Err(e) => reply_ephemeral(client, interaction, &e.user_message(locale)).await,
        }
    }

    async fn reply_hide_result(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        locale: Locale,
        res: Result<crate::store::TempVoiceChannel, RoomError>,
    ) {
        match res {
            Ok(ch) => {
                let msg = if ch.hidden {
                    pick(locale, "Room hidden.", "Oda gizlendi.", "Raum versteckt.")
                } else {
                    pick(
                        locale,
                        "Room is now visible.",
                        "Oda tekrar gorunur.",
                        "Raum ist wieder sichtbar.",
                    )
                };
                reply_ephemeral(client, interaction, msg).await;
            }
            Err(e) => reply_ephemeral(client, interaction, &e.user_message(locale)).await,
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn exec_permit(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        locale: Locale,
        guild_id: &str,
        actor_id: &str,
        actor_perms: u64,
        target: &str,
    ) {
        match self
            .permit_user(client, guild_id, actor_id, actor_perms, target)
            .await
        {
            Ok(_) => {
                let msg = match locale {
                    Locale::En => format!("Permitted <@{target}> to join your room."),
                    Locale::Tr => format!("<@{target}> uyesine odana katilma izni verildi."),
                    Locale::De => format!("<@{target}> darf deinen Raum jetzt betreten."),
                };
                reply_ephemeral(client, interaction, &msg).await;
            }
            Err(e) => reply_ephemeral(client, interaction, &e.user_message(locale)).await,
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn exec_reject(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        locale: Locale,
        guild_id: &str,
        actor_id: &str,
        actor_perms: u64,
        target: &str,
    ) {
        match self
            .reject_user(client, guild_id, actor_id, actor_perms, target)
            .await
        {
            Ok(_) => {
                let msg = match locale {
                    Locale::En => format!("Rejected <@{target}> from your room."),
                    Locale::Tr => format!("<@{target}> odandan engellendi."),
                    Locale::De => format!("<@{target}> wurde aus deinem Raum blockiert."),
                };
                reply_ephemeral(client, interaction, &msg).await;
            }
            Err(e) => reply_ephemeral(client, interaction, &e.user_message(locale)).await,
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn exec_kick(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        locale: Locale,
        guild_id: &str,
        actor_id: &str,
        actor_perms: u64,
        target: &str,
    ) {
        match self
            .kick_user(client, guild_id, actor_id, actor_perms, target)
            .await
        {
            Ok(()) => {
                let msg = match locale {
                    Locale::En => format!("Disconnected <@{target}> from your room."),
                    Locale::Tr => format!("<@{target}> odandan cikarildi."),
                    Locale::De => format!("<@{target}> wurde aus deinem Raum getrennt."),
                };
                reply_ephemeral(client, interaction, &msg).await;
            }
            Err(e) => reply_ephemeral(client, interaction, &e.user_message(locale)).await,
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn exec_transfer(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        locale: Locale,
        guild_id: &str,
        actor_id: &str,
        actor_perms: u64,
        target: &str,
    ) {
        match self
            .transfer_ownership(client, guild_id, actor_id, actor_perms, target)
            .await
        {
            Ok(_) => {
                let msg = match locale {
                    Locale::En => format!("Transferred room ownership to <@{target}>."),
                    Locale::Tr => format!("Oda sahipligi <@{target}> uyesine aktarildi."),
                    Locale::De => format!("Raumbesitz an <@{target}> uebergeben."),
                };
                reply_ephemeral(client, interaction, &msg).await;
            }
            Err(e) => reply_ephemeral(client, interaction, &e.user_message(locale)).await,
        }
    }

    async fn exec_claim(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        locale: Locale,
        guild_id: &str,
        actor_id: &str,
        actor_perms: u64,
    ) {
        match self
            .claim_room(client, guild_id, actor_id, actor_perms)
            .await
        {
            Ok(_) => {
                reply_ephemeral(
                    client,
                    interaction,
                    pick(
                        locale,
                        "You are now the owner of this room.",
                        "Artik bu odanin sahibisin.",
                        "Du bist jetzt der Besitzer dieses Raums.",
                    ),
                )
                .await;
            }
            Err(e) => reply_ephemeral(client, interaction, &e.user_message(locale)).await,
        }
    }

    async fn exec_delete(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        locale: Locale,
        guild_id: &str,
        actor_id: &str,
        actor_perms: u64,
    ) {
        match self
            .delete_room(client, guild_id, actor_id, actor_perms)
            .await
        {
            Ok(()) => {
                reply_ephemeral(
                    client,
                    interaction,
                    pick(locale, "Room deleted.", "Oda silindi.", "Raum geloescht."),
                )
                .await;
            }
            Err(e) => reply_ephemeral(client, interaction, &e.user_message(locale)).await,
        }
    }
}

async fn verify_tempvoice_channel_guild(
    client: &dyn DiscordClient,
    channel_id: &str,
    guild_id: &str,
) -> bool {
    match client.channel_guild_id(channel_id).await {
        Ok(owner_guild) => owner_guild == guild_id,
        Err(crate::bot::client::DiscordError::NilSession) => true,
        Err(_) => false,
    }
}
