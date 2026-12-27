use crate::bot::{
    apply_guild_theme, channel_status, has_permission, reply_ephemeral, sanitize_embed_bounds,
    truncate_runes, ActionRow, ButtonStyle, ChannelType, Component, DiscordClient, Embed,
    EmbedField, EmbedFooter, Interaction, InteractionResponse, InteractionResponseData,
    InteractionResponseType, Permissions, SelectMenuKind, TextInputStyle, EPHEMERAL_FLAG,
};
use crate::i18n::{pick, Locale};
use crate::store::{FeedbackRecord, FeedbackTarget, GuildSettings};

use super::{FeedbackService, FEEDBACK_MGR_UI_PREFIX, FEEDBACK_MODAL_PREFIX, FEEDBACK_UI_PREFIX};

const BACK_TO_SETTINGS_ID: &str = "settings_ui:nav:overview";
const RECENT_ENTRIES_LIMIT: usize = 5;

pub fn build_chooser_response(
    bot_name: &str,
    in_guild: bool,
    theme: &GuildSettings,
    default_color: u32,
) -> InteractionResponse {
    let mut description = if in_guild {
        format!(
            "Choose whether your feedback is for this **server** or for **{bot_name}** (the bot)."
        )
    } else {
        format!(
            "Direct messages only support bot feedback. Click **Bot Feedback** below to send feedback about **{bot_name}**."
        )
    };
    if !in_guild {
        description.push_str("\n\nServer feedback is only available inside a server.");
    }

    let mut embed = Embed {
        title: "Send Feedback".to_string(),
        description,
        ..Default::default()
    };
    apply_guild_theme(
        &mut embed,
        &theme.embed_color,
        &theme.embed_footer,
        default_color,
    );
    sanitize_embed_bounds(&mut embed);

    let components = vec![ActionRow {
        components: vec![
            Component::Button {
                custom_id: format!("{FEEDBACK_UI_PREFIX}choose:server"),
                label: "Server Feedback".to_string(),
                style: ButtonStyle::Primary,
                disabled: !in_guild,
                url: None,
            },
            Component::Button {
                custom_id: format!("{FEEDBACK_UI_PREFIX}choose:bot"),
                label: "Bot Feedback".to_string(),
                style: ButtonStyle::Secondary,
                disabled: false,
                url: None,
            },
        ],
    }];

    InteractionResponse {
        kind: InteractionResponseType::ChannelMessageWithSource,
        data: Some(InteractionResponseData {
            embeds: vec![embed],
            components,
            flags: EPHEMERAL_FLAG,
            ..Default::default()
        }),
    }
}

pub fn build_feedback_modal(target: FeedbackTarget) -> InteractionResponse {
    let (target_key, title, message_placeholder) = match target {
        FeedbackTarget::Server => (
            "server",
            "Server Feedback",
            "Share your suggestion, issue, or comment for this server...",
        ),
        FeedbackTarget::Bot => (
            "bot",
            "Bot Feedback",
            "Share a bug report, feature idea, or comment about the bot...",
        ),
    };

    InteractionResponse {
        kind: InteractionResponseType::Modal,
        data: Some(InteractionResponseData {
            custom_id: format!("{FEEDBACK_MODAL_PREFIX}submit:{target_key}"),
            title: title.to_string(),
            components: vec![
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "subject".to_string(),
                        label: "Subject (optional)".to_string(),
                        style: TextInputStyle::Short,
                        placeholder: "Short summary".to_string(),
                        value: String::new(),
                        required: false,
                        min_length: None,
                        max_length: Some(100),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "message".to_string(),
                        label: "Feedback".to_string(),
                        style: TextInputStyle::Paragraph,
                        placeholder: message_placeholder.to_string(),
                        value: String::new(),
                        required: true,
                        min_length: Some(1),
                        max_length: Some(1500),
                    }],
                },
            ],
            ..Default::default()
        }),
    }
}

fn format_feedback_sender(record: &FeedbackRecord) -> String {
    if record.username.is_empty() {
        format!("<@{}>", record.user_id)
    } else {
        format!("<@{}> ({})", record.user_id, record.username)
    }
}

pub fn build_submission_embed(
    record: &FeedbackRecord,
    bot_name: &str,
    guild_theme: &GuildSettings,
    default_color: u32,
) -> Embed {
    let title = match record.target {
        FeedbackTarget::Server => format!("Server Feedback #{}", record.id),
        FeedbackTarget::Bot => format!("{bot_name} Bot Feedback #{}", record.id),
    };

    let mut fields = vec![EmbedField {
        name: "From".to_string(),
        value: format_feedback_sender(record),
        inline: true,
    }];

    if record.target == FeedbackTarget::Bot && !record.guild_id.is_empty() {
        fields.push(EmbedField {
            name: "Guild ID".to_string(),
            value: record.guild_id.clone(),
            inline: true,
        });
    }

    if !record.subject.is_empty() {
        fields.push(EmbedField {
            name: "Subject".to_string(),
            value: truncate_runes(&record.subject, 1024),
            inline: false,
        });
    }

    let mut embed = Embed {
        title,
        description: truncate_runes(&record.content, 4096),
        fields,
        ..Default::default()
    };
    apply_guild_theme(
        &mut embed,
        &guild_theme.embed_color,
        &guild_theme.embed_footer,
        default_color,
    );
    sanitize_embed_bounds(&mut embed);
    embed
}

pub fn build_owner_dm_embed(
    record: &FeedbackRecord,
    bot_name: &str,
    guild_name: &str,
    default_color: u32,
) -> Embed {
    let sender = if record.username.is_empty() {
        format!("<@{}>", record.user_id)
    } else {
        record.username.clone()
    };
    let origin = if record.guild_id.is_empty() {
        "Direct Message".to_string()
    } else if !guild_name.trim().is_empty() {
        format!("{} ({})", guild_name.trim(), record.guild_id)
    } else {
        format!("Server ({})", record.guild_id)
    };

    let mut fields = vec![
        EmbedField {
            name: "From".to_string(),
            value: format_feedback_sender(record),
            inline: true,
        },
        EmbedField {
            name: "Origin".to_string(),
            value: origin,
            inline: true,
        },
    ];

    if !record.subject.is_empty() {
        fields.push(EmbedField {
            name: "Topic".to_string(),
            value: truncate_runes(&record.subject, 1024),
            inline: false,
        });
    }

    let mut embed = Embed {
        title: truncate_runes(&format!("New Bot Feedback from {sender}"), 256),
        description: truncate_runes(&record.content, 4096),
        fields,
        footer: Some(EmbedFooter {
            text: truncate_runes(&format!("{bot_name} • Feedback #{}", record.id), 2048),
            ..Default::default()
        }),
        color: Some(default_color),
        ..Default::default()
    };
    sanitize_embed_bounds(&mut embed);
    embed
}

impl FeedbackService {
    pub async fn open_manage_panel(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        update: bool,
        notice: &str,
    ) {
        let locale = Locale::from_interaction(interaction);
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client,
                interaction,
                pick(
                    locale,
                    "You need Manage Server permission to manage feedback.",
                    "Geri bildirimleri yönetmek için Sunucuyu Yönet iznine ihtiyacınız var.",
                    "Du benötigst die Berechtigung Server verwalten, um Feedback zu verwalten.",
                ),
            )
            .await;
            return;
        }

        let settings = match self.guilds.get(&interaction.guild_id).await {
            Ok(s) => s,
            Err(err) => {
                tracing::warn!(guild_id = %interaction.guild_id, error = %err, "failed to load guild settings for feedback panel");
                reply_ephemeral(
                    client,
                    interaction,
                    pick(
                        locale,
                        "Failed to load server settings. Please try again later.",
                        "Sunucu ayarları yüklenemedi. Lütfen daha sonra tekrar deneyin.",
                        "Servereinstellungen konnten nicht geladen werden. Bitte versuche es später erneut.",
                    ),
                )
                .await;
                return;
            }
        };
        let count = match self.feedback.count_by_guild(&interaction.guild_id).await {
            Ok(c) => c,
            Err(err) => {
                tracing::warn!(guild_id = %interaction.guild_id, error = %err, "failed to count feedback entries");
                reply_ephemeral(
                    client,
                    interaction,
                    pick(
                        locale,
                        "Failed to load feedback entries. Please try again later.",
                        "Geri bildirim kayıtları yüklenemedi. Lütfen daha sonra tekrar deneyin.",
                        "Feedback-Einträge konnten nicht geladen werden. Bitte versuche es später erneut.",
                    ),
                )
                .await;
                return;
            }
        };
        let recent = match self
            .feedback
            .list_by_guild(&interaction.guild_id, RECENT_ENTRIES_LIMIT)
            .await
        {
            Ok(list) => list,
            Err(err) => {
                tracing::warn!(guild_id = %interaction.guild_id, error = %err, "failed to list feedback entries");
                reply_ephemeral(
                    client,
                    interaction,
                    pick(
                        locale,
                        "Failed to load feedback entries. Please try again later.",
                        "Geri bildirim kayıtları yüklenemedi. Lütfen daha sonra tekrar deneyin.",
                        "Feedback-Einträge konnten nicht geladen werden. Bitte versuche es später erneut.",
                    ),
                )
                .await;
                return;
            }
        };

        let mut desc = String::new();
        if !notice.trim().is_empty() {
            desc.push_str(&format!("> {}\n\n", notice.trim()));
        }
        let ch_text = channel_status(
            &settings.feedback_channel_id,
            pick(
                locale,
                "Not configured",
                "Ayarlanmadı",
                "Nicht eingerichtet",
            ),
        );
        desc.push_str(&match locale {
            Locale::En => format!("Channel: {ch_text}\nSaved entries: **{count}**"),
            Locale::Tr => format!("Kanal: {ch_text}\nKayıtlı geri bildirim: **{count}**"),
            Locale::De => format!("Kanal: {ch_text}\nGespeicherte Einträge: **{count}**"),
        });
        if recent.is_empty() {
            desc.push_str(pick(
                locale,
                "\n\nNo server feedback submitted yet.",
                "\n\nHenüz sunucu geri bildirimi gönderilmedi.",
                "\n\nNoch kein Server-Feedback eingegangen.",
            ));
        }

        let from_lbl = pick(locale, "From", "Gönderen", "Von");
        let fields: Vec<EmbedField> = recent
            .iter()
            .map(|entry| {
                let heading = if entry.subject.is_empty() {
                    let who = if entry.username.trim().is_empty() {
                        format!("<@{}>", entry.user_id)
                    } else {
                        entry.username.clone()
                    };
                    format!("#{} — {who}", entry.id)
                } else {
                    format!("#{} — {}", entry.id, entry.subject)
                };
                let body = if entry.subject.is_empty() {
                    entry.content.clone()
                } else {
                    format!("{from_lbl} <@{}>: {}", entry.user_id, entry.content)
                };
                EmbedField {
                    name: truncate_runes(&heading, 256),
                    value: truncate_runes(&body, 1024),
                    inline: false,
                }
            })
            .collect();

        let mut embed = Embed {
            title: pick(
                locale,
                "Feedback — Manager",
                "Geri Bildirim — Yönetici",
                "Feedback — Verwaltung",
            )
            .to_string(),
            description: desc,
            fields,
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &settings.embed_color,
            &settings.embed_footer,
            self.default_embed_color,
        );
        sanitize_embed_bounds(&mut embed);

        let rows = vec![
            ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::Channel,
                    custom_id: format!("{FEEDBACK_MGR_UI_PREFIX}set_ch"),
                    placeholder: pick(
                        locale,
                        "Select server feedback channel...",
                        "Sunucu geri bildirim kanalını seçin...",
                        "Server-Feedback-Kanal auswählen...",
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
                        custom_id: format!("{FEEDBACK_MGR_UI_PREFIX}clear_ch"),
                        label: pick(locale, "Clear Channel", "Kanalı Temizle", "Kanal leeren")
                            .to_string(),
                        style: ButtonStyle::Danger,
                        disabled: settings.feedback_channel_id.is_empty(),
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{FEEDBACK_MGR_UI_PREFIX}refresh"),
                        label: pick(locale, "Refresh", "Yenile", "Aktualisieren").to_string(),
                        style: ButtonStyle::Secondary,
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: BACK_TO_SETTINGS_ID.to_string(),
                        label: pick(
                            locale,
                            "Back to Settings",
                            "Ayarlara Dön",
                            "Zurück zu Einstellungen",
                        )
                        .to_string(),
                        style: ButtonStyle::Secondary,
                        disabled: false,
                        url: None,
                    },
                ],
            },
        ];

        respond_panel(client, interaction, update, embed, rows).await;
    }
}

async fn respond_panel(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    update: bool,
    embed: Embed,
    components: Vec<ActionRow>,
) {
    let resp = InteractionResponse {
        kind: if update {
            InteractionResponseType::UpdateMessage
        } else {
            InteractionResponseType::ChannelMessageWithSource
        },
        data: Some(InteractionResponseData {
            embeds: vec![embed],
            components,
            flags: if update { 0 } else { EPHEMERAL_FLAG },
            ..Default::default()
        }),
    };
    let _ = client.interaction_respond(interaction, resp).await;
}
