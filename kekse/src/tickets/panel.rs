use std::sync::Arc;

use crate::bot::embed::{sanitize_embed_bounds, status_badge};
use crate::bot::{
    apply_guild_theme, has_permission, reply_ephemeral, truncate_runes, ActionRow, ButtonStyle,
    ChannelType, Component, DiscordClient, Embed, EmbedField, Interaction, InteractionResponse,
    InteractionResponseData, InteractionResponseType, ModalInputValue, Permissions, SelectMenuKind,
    SelectOption, TextInputStyle, EPHEMERAL_FLAG,
};
use crate::i18n::{pick, Locale};
use crate::store::{NewTicketCategory, TicketCategory};

use super::{
    default_categories, normalize_slug, parse_questions, validate_channel_in_guild, TicketService,
    TICKET_MGR_MODAL_PREFIX, TICKET_MGR_UI_PREFIX,
};

const BACK_TO_SETTINGS_ID: &str = "settings_ui:nav:overview";

impl TicketService {
    /// Open or refresh the interactive Support Tickets Manager panel (Overview view).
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
                    "You need Manage Server permission to manage support tickets.",
                    "Destek biletlerini yönetmek için Sunucuyu Yönet iznine ihtiyacınız var.",
                    "Du benötigst die Berechtigung Server verwalten, um Support-Tickets zu verwalten.",
                ),
            )
            .await;
            return;
        }

        let categories = match self.tickets.list_categories(&interaction.guild_id).await {
            Ok(list) => list,
            Err(err) => {
                let msg = match locale {
                    Locale::En => format!("Failed to load ticket categories: {err}"),
                    Locale::Tr => format!("Destek bileti kategorileri yüklenemedi: {err}"),
                    Locale::De => format!("Ticket-Kategorien konnten nicht geladen werden: {err}"),
                };
                reply_ephemeral(client, interaction, &msg).await;
                return;
            }
        };

        let theme = self
            .guilds
            .get(&interaction.guild_id)
            .await
            .unwrap_or_default();

        let mut desc = String::new();
        if !notice.trim().is_empty() {
            desc.push_str(&format!("> {}\n\n", notice.trim()));
        }
        if categories.is_empty() {
            desc.push_str(pick(
                locale,
                "⚪ No categories configured\n",
                "⚪ Yapılandırılmış kategori yok\n",
                "⚪ Keine Kategorien konfiguriert\n",
            ));
            desc.push_str(pick(
                locale,
                "Click **Seed Defaults** to create 4 starter categories, or **Add Category** to create a custom one.",
                "4 başlangıç kategorisi oluşturmak için **Varsayılanları Oluştur**'a veya özel kategori için **Kategori Ekle**'ye tıklayın.",
                "Klicke auf **Standardwerte anlegen**, um 4 Starter-Kategorien zu erstellen, oder auf **Kategorie hinzufügen**.",
            ));
        } else {
            let count = categories.len();
            match locale {
                Locale::En => desc.push_str(&format!(
                    "🟢 {count} {} configured\n",
                    if count == 1 { "category" } else { "categories" }
                )),
                Locale::Tr => desc.push_str(&format!("🟢 {count} kategori yapılandırıldı\n")),
                Locale::De => desc.push_str(&format!(
                    "🟢 {count} {} konfiguriert\n",
                    if count == 1 {
                        "Kategorie"
                    } else {
                        "Kategorien"
                    }
                )),
            }
            desc.push_str(pick(
                locale,
                "Select a category below to edit its roles, channels, questions, or enabled state.",
                "Rollerini, kanallarını, sorularını veya durumunu düzenlemek için aşağıdan bir kategori seçin.",
                "Wähle unten eine Kategorie aus, um Rollen, Kanäle, Fragen oder den Status zu bearbeiten.",
            ));
        }

        let none_lbl = pick(locale, "⚪ None", "⚪ Yok", "⚪ Keine");
        let fallback_lbl = pick(locale, "⚪ Fallback", "⚪ Varsayılan", "⚪ Fallback");
        let mut fields = Vec::new();
        for cat in categories.iter().take(25) {
            let badge = if cat.enabled { "🟢" } else { "⚪" };
            let staff = if cat.staff_role_ids.is_empty() {
                none_lbl.to_string()
            } else {
                cat.staff_role_ids
                    .iter()
                    .map(|r| format!("<@&{r}>"))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let log_ch = if cat.log_channel_id.is_empty() {
                fallback_lbl.to_string()
            } else {
                format!("<#{}>", cat.log_channel_id)
            };
            let parent = if cat.parent_category_id.is_empty() {
                none_lbl.to_string()
            } else {
                format!("<#{}>", cat.parent_category_id)
            };
            let q_count = cat.questions.len();
            let val = match locale {
                Locale::En => format!(
                    "Staff: {staff} • Log: {log_ch} • Parent: {parent} • Questions: **{q_count}**"
                ),
                Locale::Tr => format!(
                    "Yetkili: {staff} • Kayıt: {log_ch} • Üst Kategori: {parent} • Soru: **{q_count}**"
                ),
                Locale::De => format!(
                    "Team: {staff} • Log: {log_ch} • Kategorie: {parent} • Fragen: **{q_count}**"
                ),
            };
            fields.push(EmbedField {
                name: truncate_runes(&format!("{badge} {} (`{}`)", cat.name, cat.slug), 256),
                value: truncate_runes(&val, 1024),
                inline: false,
            });
        }

        let mut embed = Embed {
            title: pick(
                locale,
                "Support Tickets — Manager",
                "Destek Biletleri — Yönetici",
                "Support-Tickets — Verwaltung",
            )
            .to_string(),
            description: desc,
            fields,
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &theme.embed_color,
            &theme.embed_footer,
            self.default_embed_color,
        );
        sanitize_embed_bounds(&mut embed);

        let mut rows = Vec::new();

        // Row 1 (if categories 1..=25): StringSelectMenu to edit a category
        if !categories.is_empty() {
            let options: Vec<SelectOption> = categories
                .iter()
                .take(25)
                .map(|c| SelectOption {
                    label: truncate_runes(&c.name, 100),
                    value: c.slug.clone(),
                    description: truncate_runes(
                        if c.description.trim().is_empty() {
                            &c.slug
                        } else {
                            c.description.trim()
                        },
                        100,
                    ),
                    default: false,
                })
                .collect();
            rows.push(ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::String,
                    custom_id: format!("{TICKET_MGR_UI_PREFIX}select_cat"),
                    placeholder: pick(
                        locale,
                        "Select a category to edit...",
                        "Düzenlemek için bir kategori seçin...",
                        "Kategorie zum Bearbeiten auswählen...",
                    )
                    .to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options,
                    channel_types: Vec::new(),
                    disabled: false,
                }],
            });
        }

        // Row 2: Native ChannelSelectMenu to post public Ticket Panel
        rows.push(ActionRow {
            components: vec![Component::SelectMenu {
                kind: SelectMenuKind::Channel,
                custom_id: format!("{TICKET_MGR_UI_PREFIX}post_panel_ch"),
                placeholder: pick(
                    locale,
                    "Post public ticket panel to channel...",
                    "Genel bilet panelini kanala gönder...",
                    "Öffentliches Ticket-Panel in Kanal posten...",
                )
                .to_string(),
                min_values: Some(1),
                max_values: Some(1),
                options: Vec::new(),
                channel_types: vec![ChannelType::GuildText],
                disabled: false,
            }],
        });

        // Row 3: Action buttons
        rows.push(ActionRow {
            components: vec![
                Component::Button {
                    custom_id: format!("{TICKET_MGR_UI_PREFIX}add_modal"),
                    label: pick(
                        locale,
                        "Add Category",
                        "Kategori Ekle",
                        "Kategorie hinzufügen",
                    )
                    .to_string(),
                    style: ButtonStyle::Success,
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    custom_id: format!("{TICKET_MGR_UI_PREFIX}seed_defaults"),
                    label: pick(
                        locale,
                        "Seed Defaults",
                        "Varsayılanları Oluştur",
                        "Standardwerte anlegen",
                    )
                    .to_string(),
                    style: ButtonStyle::Primary,
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    custom_id: format!("{TICKET_MGR_UI_PREFIX}refresh"),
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
        });

        respond_panel(client, interaction, update, embed, rows).await;
    }

    /// Render the Category Editor view for a single ticket category.
    async fn open_category_editor(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        cat: &TicketCategory,
        notice: &str,
    ) {
        let locale = Locale::from_interaction(interaction);
        let theme = self
            .guilds
            .get(&interaction.guild_id)
            .await
            .unwrap_or_default();

        let mut desc = String::new();
        if !notice.trim().is_empty() {
            desc.push_str(&format!("> {}\n\n", notice.trim()));
        }
        desc.push_str(&format!(
            "{}: {} • Slug: `{}`\n",
            pick(locale, "Status", "Durum", "Status"),
            status_badge(cat.enabled),
            cat.slug
        ));
        if cat.description.trim().is_empty() {
            desc.push_str(pick(
                locale,
                "Description: ⚪ Not set",
                "Açıklama: ⚪ Ayarlanmadı",
                "Beschreibung: ⚪ Nicht festgelegt",
            ));
        } else {
            desc.push_str(&format!(
                "{}: {}",
                pick(locale, "Description", "Açıklama", "Beschreibung"),
                cat.description.trim()
            ));
        }

        let staff_val = if cat.staff_role_ids.is_empty() {
            pick(
                locale,
                "⚪ None configured",
                "⚪ Yapılandırılmadı",
                "⚪ Keine konfiguriert",
            )
            .to_string()
        } else {
            cat.staff_role_ids
                .iter()
                .map(|r| format!("🟢 <@&{r}>"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let log_val = if cat.log_channel_id.is_empty() {
            pick(
                locale,
                "⚪ Uses server fallback",
                "⚪ Sunucu varsayılanını kullanır",
                "⚪ Nutzt Server-Fallback",
            )
            .to_string()
        } else {
            format!("🟢 <#{}>", cat.log_channel_id)
        };
        let parent_val = if cat.parent_category_id.is_empty() {
            pick(
                locale,
                "⚪ None (top-level)",
                "⚪ Yok (üst düzey)",
                "⚪ Keine (oberste Ebene)",
            )
            .to_string()
        } else {
            format!("🟢 <#{}>", cat.parent_category_id)
        };
        let questions_val = if cat.questions.is_empty() {
            pick(
                locale,
                "⚪ No form questions (opens immediately)",
                "⚪ Form sorusu yok (hemen açılır)",
                "⚪ Keine Formularfragen (öffnet sofort)",
            )
            .to_string()
        } else {
            cat.questions
                .iter()
                .enumerate()
                .map(|(i, q)| format!("{}. {}", i + 1, q))
                .collect::<Vec<_>>()
                .join("\n")
        };

        let mut embed = Embed {
            title: truncate_runes(
                &match locale {
                    Locale::En => format!("Ticket Category — {}", cat.name),
                    Locale::Tr => format!("Bilet Kategorisi — {}", cat.name),
                    Locale::De => format!("Ticket-Kategorie — {}", cat.name),
                },
                256,
            ),
            description: desc,
            fields: vec![
                EmbedField {
                    name: pick(locale, "Staff Roles", "Yetkili Roller", "Team-Rollen").to_string(),
                    value: truncate_runes(&staff_val, 1024),
                    inline: false,
                },
                EmbedField {
                    name: pick(
                        locale,
                        "Transcript Log Channel",
                        "Kayıt (Transcript) Kanalı",
                        "Transkript-Logkanal",
                    )
                    .to_string(),
                    value: truncate_runes(&log_val, 1024),
                    inline: true,
                },
                EmbedField {
                    name: pick(
                        locale,
                        "Parent Category",
                        "Üst Kategori",
                        "Übergeordnete Kategorie",
                    )
                    .to_string(),
                    value: truncate_runes(&parent_val, 1024),
                    inline: true,
                },
                EmbedField {
                    name: match locale {
                        Locale::En => format!("Modal Questions ({})", cat.questions.len()),
                        Locale::Tr => format!("Form Soruları ({})", cat.questions.len()),
                        Locale::De => format!("Formularfragen ({})", cat.questions.len()),
                    },
                    value: truncate_runes(&questions_val, 1024),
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

        let slug = &cat.slug;
        let rows = vec![
            // Row 1: RoleSelectMenu — toggles a staff role on/off
            ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::Role,
                    custom_id: format!("{TICKET_MGR_UI_PREFIX}cat_staff:{slug}"),
                    placeholder: pick(
                        locale,
                        "Toggle a staff role for this category...",
                        "Bu kategori için bir yetkili rolü aç/kapat...",
                        "Team-Rolle für diese Kategorie umschalten...",
                    )
                    .to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options: Vec::new(),
                    channel_types: Vec::new(),
                    disabled: false,
                }],
            },
            // Row 2: ChannelSelectMenu (GuildText) — sets transcript log channel
            ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::Channel,
                    custom_id: format!("{TICKET_MGR_UI_PREFIX}cat_log:{slug}"),
                    placeholder: pick(
                        locale,
                        "Set transcript log channel...",
                        "Kayıt (transcript) kanalını ayarla...",
                        "Transkript-Logkanal festlegen...",
                    )
                    .to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options: Vec::new(),
                    channel_types: vec![ChannelType::GuildText],
                    disabled: false,
                }],
            },
            // Row 3: ChannelSelectMenu (GuildCategory) — sets parent category
            ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::Channel,
                    custom_id: format!("{TICKET_MGR_UI_PREFIX}cat_parent:{slug}"),
                    placeholder: pick(
                        locale,
                        "Set parent Discord category...",
                        "Üst Discord kategorisini ayarla...",
                        "Übergeordnete Discord-Kategorie festlegen...",
                    )
                    .to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options: Vec::new(),
                    channel_types: vec![ChannelType::GuildCategory],
                    disabled: false,
                }],
            },
            // Row 4: Action buttons (5 buttons max)
            ActionRow {
                components: vec![
                    Component::Button {
                        custom_id: format!("{TICKET_MGR_UI_PREFIX}cat_toggle:{slug}"),
                        label: if cat.enabled {
                            pick(locale, "Enabled: ON", "Etkin: AÇIK", "Aktiviert: EIN").to_string()
                        } else {
                            pick(locale, "Enabled: OFF", "Etkin: KAPALI", "Aktiviert: AUS")
                                .to_string()
                        },
                        style: if cat.enabled {
                            ButtonStyle::Success
                        } else {
                            ButtonStyle::Secondary
                        },
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{TICKET_MGR_UI_PREFIX}edit_modal:{slug}"),
                        label: pick(
                            locale,
                            "Edit Details",
                            "Ayrıntıları Düzenle",
                            "Details bearbeiten",
                        )
                        .to_string(),
                        style: ButtonStyle::Primary,
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{TICKET_MGR_UI_PREFIX}cat_delete:{slug}"),
                        label: pick(
                            locale,
                            "Delete Category",
                            "Kategoriyi Sil",
                            "Kategorie löschen",
                        )
                        .to_string(),
                        style: ButtonStyle::Danger,
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{TICKET_MGR_UI_PREFIX}overview"),
                        label: pick(
                            locale,
                            "All Categories",
                            "Tüm Kategoriler",
                            "Alle Kategorien",
                        )
                        .to_string(),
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

        respond_panel(client, interaction, true, embed, rows).await;
    }

    pub(super) async fn handle_mgr_component(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
        mgr_action: &str,
    ) {
        let locale = Locale::from_interaction(&interaction);
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "You need Manage Server permission to manage support tickets.",
                    "Destek biletlerini yönetmek için Sunucuyu Yönet iznine ihtiyacınız var.",
                    "Du benötigst die Berechtigung Server verwalten, um Support-Tickets zu verwalten.",
                ),
            )
            .await;
            return;
        }

        let Some(data) = interaction.message_component_data() else {
            return;
        };

        match mgr_action {
            "overview" | "refresh" => {
                self.open_manage_panel(client.as_ref(), &interaction, true, "")
                    .await;
            }
            "seed_defaults" => {
                let now_ms = (self.clock)().timestamp_millis();
                let defaults = default_categories(&interaction.guild_id, &[], "", "");
                let mut count = 0usize;
                for cat in defaults {
                    if let Err(err) = self.tickets.upsert_category(cat, now_ms).await {
                        let msg = match locale {
                            Locale::En => format!("Failed to seed defaults: {err}"),
                            Locale::Tr => format!("Varsayılanlar oluşturulamadı: {err}"),
                            Locale::De => {
                                format!("Standardwerte konnten nicht erstellt werden: {err}")
                            }
                        };
                        self.open_manage_panel(client.as_ref(), &interaction, true, &msg)
                            .await;
                        return;
                    }
                    count += 1;
                }
                let msg = match locale {
                    Locale::En => format!("Seeded {count} default ticket categories."),
                    Locale::Tr => {
                        format!("{count} varsayılan destek bileti kategorisi oluşturuldu.")
                    }
                    Locale::De => format!("{count} Standard-Ticket-Kategorien angelegt."),
                };
                self.open_manage_panel(client.as_ref(), &interaction, true, &msg)
                    .await;
            }
            "add_modal" => {
                let resp = InteractionResponse {
                    kind: InteractionResponseType::Modal,
                    data: Some(InteractionResponseData {
                        custom_id: format!("{TICKET_MGR_MODAL_PREFIX}add"),
                        title: pick(
                            locale,
                            "Add Ticket Category",
                            "Bilet Kategorisi Ekle",
                            "Ticket-Kategorie hinzufügen",
                        )
                        .to_string(),
                        components: vec![
                            modal_text_row(
                                "slug",
                                pick(
                                    locale,
                                    "Category slug (e.g. vip-support)",
                                    "Kategori kısa adı (örn. vip-support)",
                                    "Kategorie-Slug (z. B. vip-support)",
                                ),
                                TextInputStyle::Short,
                                true,
                                "",
                                "vip-support",
                                32,
                            ),
                            modal_text_row(
                                "name",
                                pick(locale, "Display name", "Görünen ad", "Anzeigename"),
                                TextInputStyle::Short,
                                true,
                                "",
                                "VIP Support",
                                80,
                            ),
                            modal_text_row(
                                "description",
                                pick(
                                    locale,
                                    "Description (optional)",
                                    "Açıklama (isteğe bağlı)",
                                    "Beschreibung (optional)",
                                ),
                                TextInputStyle::Short,
                                false,
                                "",
                                "Priority support for VIP members.",
                                100,
                            ),
                            modal_text_row(
                                "questions",
                                pick(
                                    locale,
                                    "Questions separated by | (max 5, optional)",
                                    "| ile ayrılmış sorular (en fazla 5)",
                                    "Fragen getrennt durch | (max. 5, optional)",
                                ),
                                TextInputStyle::Paragraph,
                                false,
                                "",
                                "How can we help? | Any links?",
                                400,
                            ),
                        ],
                        ..Default::default()
                    }),
                };
                let _ = client.interaction_respond(&interaction, resp).await;
            }
            "select_cat" => {
                let Some(slug) = data.values.first() else {
                    self.open_manage_panel(
                        client.as_ref(),
                        &interaction,
                        true,
                        pick(
                            locale,
                            "Please select a category.",
                            "Lütfen bir kategori seçin.",
                            "Bitte wähle eine Kategorie aus.",
                        ),
                    )
                    .await;
                    return;
                };
                match self
                    .tickets
                    .get_category_by_slug(&interaction.guild_id, slug)
                    .await
                {
                    Ok(Some(cat)) => {
                        self.open_category_editor(client.as_ref(), &interaction, &cat, "")
                            .await;
                    }
                    Ok(None) => {
                        let msg = match locale {
                            Locale::En => format!("Category `{slug}` was not found."),
                            Locale::Tr => format!("`{slug}` kategorisi bulunamadı."),
                            Locale::De => format!("Kategorie `{slug}` wurde nicht gefunden."),
                        };
                        self.open_manage_panel(client.as_ref(), &interaction, true, &msg)
                            .await;
                    }
                    Err(err) => {
                        let msg = match locale {
                            Locale::En => format!("Failed to load category `{slug}`: {err}"),
                            Locale::Tr => format!("`{slug}` kategorisi yüklenemedi: {err}"),
                            Locale::De => {
                                format!("Kategorie `{slug}` konnte nicht geladen werden: {err}")
                            }
                        };
                        self.open_manage_panel(client.as_ref(), &interaction, true, &msg)
                            .await;
                    }
                }
            }
            "post_panel_ch" => {
                let Some(channel_id) = data.values.first() else {
                    self.open_manage_panel(
                        client.as_ref(),
                        &interaction,
                        true,
                        pick(
                            locale,
                            "Please select a target channel.",
                            "Lütfen bir hedef kanal seçin.",
                            "Bitte wähle einen Zielkanal aus.",
                        ),
                    )
                    .await;
                    return;
                };
                match self
                    .post_ticket_panel_to_channel(
                        client.as_ref(),
                        &interaction.guild_id,
                        channel_id,
                        None,
                        None,
                        locale,
                    )
                    .await
                {
                    Ok(()) => {
                        let msg = match locale {
                            Locale::En => {
                                format!("Posted public ticket panel to <#{channel_id}>.")
                            }
                            Locale::Tr => format!(
                                "Genel destek bileti paneli <#{channel_id}> kanalına gönderildi."
                            ),
                            Locale::De => {
                                format!("Öffentliches Ticket-Panel in <#{channel_id}> gepostet.")
                            }
                        };
                        self.open_manage_panel(client.as_ref(), &interaction, true, &msg)
                            .await;
                    }
                    Err(err) => {
                        self.open_manage_panel(client.as_ref(), &interaction, true, &err)
                            .await;
                    }
                }
            }
            _ => {
                if let Some(slug) = mgr_action.strip_prefix("cat_staff:") {
                    self.mgr_toggle_staff_role(client.as_ref(), &interaction, slug, &data.values)
                        .await;
                } else if let Some(slug) = mgr_action.strip_prefix("cat_log:") {
                    self.mgr_set_log_channel(client.as_ref(), &interaction, slug, &data.values)
                        .await;
                } else if let Some(slug) = mgr_action.strip_prefix("cat_parent:") {
                    self.mgr_set_parent_channel(client.as_ref(), &interaction, slug, &data.values)
                        .await;
                } else if let Some(slug) = mgr_action.strip_prefix("cat_toggle:") {
                    self.mgr_toggle_enabled(client.as_ref(), &interaction, slug)
                        .await;
                } else if let Some(slug) = mgr_action.strip_prefix("edit_modal:") {
                    self.mgr_open_edit_modal(client.as_ref(), &interaction, slug)
                        .await;
                } else if let Some(slug) = mgr_action.strip_prefix("cat_delete:") {
                    self.mgr_delete_category(client.as_ref(), &interaction, slug)
                        .await;
                } else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Unknown ticket manager action.",
                            "Bilinmeyen bilet yöneticisi işlemi.",
                            "Unbekannte Ticket-Manager-Aktion.",
                        ),
                    )
                    .await;
                }
            }
        }
    }

    async fn load_cat_or_overview(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        slug: &str,
    ) -> Option<TicketCategory> {
        let locale = Locale::from_interaction(interaction);
        match self
            .tickets
            .get_category_by_slug(&interaction.guild_id, slug)
            .await
        {
            Ok(Some(cat)) => Some(cat),
            Ok(None) => {
                let msg = match locale {
                    Locale::En => format!("Category `{slug}` was not found."),
                    Locale::Tr => format!("`{slug}` kategorisi bulunamadı."),
                    Locale::De => format!("Kategorie `{slug}` wurde nicht gefunden."),
                };
                self.open_manage_panel(client, interaction, true, &msg)
                    .await;
                None
            }
            Err(err) => {
                let msg = match locale {
                    Locale::En => format!("Failed to load category `{slug}`: {err}"),
                    Locale::Tr => format!("`{slug}` kategorisi yüklenemedi: {err}"),
                    Locale::De => format!("Kategorie `{slug}` konnte nicht geladen werden: {err}"),
                };
                self.open_manage_panel(client, interaction, true, &msg)
                    .await;
                None
            }
        }
    }

    async fn save_cat_and_render_editor(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        cat: TicketCategory,
        notice: &str,
    ) {
        let locale = Locale::from_interaction(interaction);
        let now_ms = (self.clock)().timestamp_millis();
        match self.tickets.upsert_category(cat_to_new(&cat), now_ms).await {
            Ok(updated) => {
                self.open_category_editor(client, interaction, &updated, notice)
                    .await;
            }
            Err(err) => {
                let msg = match locale {
                    Locale::En => format!("Failed to save category: {err}"),
                    Locale::Tr => format!("Kategori kaydedilemedi: {err}"),
                    Locale::De => format!("Kategorie konnte nicht gespeichert werden: {err}"),
                };
                self.open_category_editor(client, interaction, &cat, &msg)
                    .await;
            }
        }
    }

    async fn mgr_toggle_staff_role(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        slug: &str,
        values: &[String],
    ) {
        let locale = Locale::from_interaction(interaction);
        let Some(mut cat) = self.load_cat_or_overview(client, interaction, slug).await else {
            return;
        };
        let Some(role_id) = values.first() else {
            self.open_category_editor(
                client,
                interaction,
                &cat,
                pick(
                    locale,
                    "Please select a role.",
                    "Lütfen bir rol seçin.",
                    "Bitte wähle eine Rolle aus.",
                ),
            )
            .await;
            return;
        };
        if !crate::bot::permissions::is_valid_snowflake(role_id) || role_id == &interaction.guild_id
        {
            self.open_category_editor(
                client,
                interaction,
                &cat,
                pick(
                    locale,
                    "Invalid staff role selected (`@everyone` is not allowed).",
                    "Geçersiz yetkili rolü seçildi (`@everyone` kullanılamaz).",
                    "Ungültige Team-Rolle ausgewählt (`@everyone` ist nicht erlaubt).",
                ),
            )
            .await;
            return;
        }
        let notice = if let Some(pos) = cat.staff_role_ids.iter().position(|r| r == role_id) {
            cat.staff_role_ids.remove(pos);
            match locale {
                Locale::En => format!("Removed <@&{role_id}> from staff roles."),
                Locale::Tr => format!("<@&{role_id}> yetkili rollerden kaldırıldı."),
                Locale::De => format!("<@&{role_id}> aus den Team-Rollen entfernt."),
            }
        } else {
            cat.staff_role_ids.push(role_id.clone());
            match locale {
                Locale::En => format!("Added <@&{role_id}> to staff roles."),
                Locale::Tr => format!("<@&{role_id}> yetkili rollere eklendi."),
                Locale::De => format!("<@&{role_id}> zu den Team-Rollen hinzugefügt."),
            }
        };
        self.save_cat_and_render_editor(client, interaction, cat, &notice)
            .await;
    }

    async fn mgr_set_log_channel(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        slug: &str,
        values: &[String],
    ) {
        let locale = Locale::from_interaction(interaction);
        let Some(mut cat) = self.load_cat_or_overview(client, interaction, slug).await else {
            return;
        };
        let Some(channel_id) = values.first() else {
            self.open_category_editor(
                client,
                interaction,
                &cat,
                pick(
                    locale,
                    "Please select a channel.",
                    "Lütfen bir kanal seçin.",
                    "Bitte wähle einen Kanal aus.",
                ),
            )
            .await;
            return;
        };
        if let Err(err) =
            validate_channel_in_guild(client, &interaction.guild_id, channel_id, "log channel")
                .await
        {
            self.open_category_editor(client, interaction, &cat, &err)
                .await;
            return;
        }
        cat.log_channel_id = channel_id.clone();
        let notice = match locale {
            Locale::En => format!("Set transcript log channel to <#{channel_id}>."),
            Locale::Tr => format!("Kayıt (transcript) kanalı <#{channel_id}> olarak ayarlandı."),
            Locale::De => format!("Transkript-Logkanal auf <#{channel_id}> festgelegt."),
        };
        self.save_cat_and_render_editor(client, interaction, cat, &notice)
            .await;
    }

    async fn mgr_set_parent_channel(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        slug: &str,
        values: &[String],
    ) {
        let locale = Locale::from_interaction(interaction);
        let Some(mut cat) = self.load_cat_or_overview(client, interaction, slug).await else {
            return;
        };
        let Some(channel_id) = values.first() else {
            self.open_category_editor(
                client,
                interaction,
                &cat,
                pick(
                    locale,
                    "Please select a parent category.",
                    "Lütfen bir üst kategori seçin.",
                    "Bitte wähle eine übergeordnete Kategorie aus.",
                ),
            )
            .await;
            return;
        };
        if let Err(err) =
            validate_channel_in_guild(client, &interaction.guild_id, channel_id, "parent category")
                .await
        {
            self.open_category_editor(client, interaction, &cat, &err)
                .await;
            return;
        }
        cat.parent_category_id = channel_id.clone();
        let notice = match locale {
            Locale::En => format!("Set parent Discord category to <#{channel_id}>."),
            Locale::Tr => format!("Üst Discord kategorisi <#{channel_id}> olarak ayarlandı."),
            Locale::De => {
                format!("Übergeordnete Discord-Kategorie auf <#{channel_id}> festgelegt.")
            }
        };
        self.save_cat_and_render_editor(client, interaction, cat, &notice)
            .await;
    }

    async fn mgr_toggle_enabled(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        slug: &str,
    ) {
        let locale = Locale::from_interaction(interaction);
        let Some(mut cat) = self.load_cat_or_overview(client, interaction, slug).await else {
            return;
        };
        cat.enabled = !cat.enabled;
        let notice = match (locale, cat.enabled) {
            (Locale::En, true) => "Category is now enabled.",
            (Locale::En, false) => "Category is now disabled.",
            (Locale::Tr, true) => "Kategori artık etkin.",
            (Locale::Tr, false) => "Kategori artık devre dışı.",
            (Locale::De, true) => "Kategorie ist jetzt aktiviert.",
            (Locale::De, false) => "Kategorie ist jetzt deaktiviert.",
        };
        self.save_cat_and_render_editor(client, interaction, cat, notice)
            .await;
    }

    async fn mgr_open_edit_modal(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        slug: &str,
    ) {
        let locale = Locale::from_interaction(interaction);
        let Some(cat) = self.load_cat_or_overview(client, interaction, slug).await else {
            return;
        };
        let joined_questions = cat.questions.join(" | ");
        let resp = InteractionResponse {
            kind: InteractionResponseType::Modal,
            data: Some(InteractionResponseData {
                custom_id: format!("{TICKET_MGR_MODAL_PREFIX}edit:{}", cat.slug),
                title: truncate_runes(
                    &match locale {
                        Locale::En => format!("Edit {}", cat.name),
                        Locale::Tr => format!("Düzenle: {}", cat.name),
                        Locale::De => format!("Bearbeiten: {}", cat.name),
                    },
                    45,
                ),
                components: vec![
                    modal_text_row(
                        "name",
                        pick(locale, "Display name", "Görünen ad", "Anzeigename"),
                        TextInputStyle::Short,
                        true,
                        &cat.name,
                        "Category name",
                        80,
                    ),
                    modal_text_row(
                        "description",
                        pick(
                            locale,
                            "Description (optional)",
                            "Açıklama (isteğe bağlı)",
                            "Beschreibung (optional)",
                        ),
                        TextInputStyle::Short,
                        false,
                        &cat.description,
                        "Short description",
                        100,
                    ),
                    modal_text_row(
                        "questions",
                        pick(
                            locale,
                            "Questions separated by | (max 5, optional)",
                            "| ile ayrılmış sorular (en fazla 5)",
                            "Fragen getrennt durch | (max. 5, optional)",
                        ),
                        TextInputStyle::Paragraph,
                        false,
                        &joined_questions,
                        "Question 1 | Question 2",
                        400,
                    ),
                ],
                ..Default::default()
            }),
        };
        let _ = client.interaction_respond(interaction, resp).await;
    }

    async fn mgr_delete_category(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        slug: &str,
    ) {
        let locale = Locale::from_interaction(interaction);
        match self
            .tickets
            .delete_category(&interaction.guild_id, slug)
            .await
        {
            Ok(true) => {
                let msg = match locale {
                    Locale::En => format!("Deleted category `{slug}`."),
                    Locale::Tr => format!("`{slug}` kategorisi silindi."),
                    Locale::De => format!("Kategorie `{slug}` gelöscht."),
                };
                self.open_manage_panel(client, interaction, true, &msg)
                    .await;
            }
            Ok(false) => {
                let msg = match locale {
                    Locale::En => format!("Category `{slug}` was not found."),
                    Locale::Tr => format!("`{slug}` kategorisi bulunamadı."),
                    Locale::De => format!("Kategorie `{slug}` wurde nicht gefunden."),
                };
                self.open_manage_panel(client, interaction, true, &msg)
                    .await;
            }
            Err(err) => {
                let msg = match locale {
                    Locale::En => format!("Failed to delete category `{slug}`: {err}"),
                    Locale::Tr => format!("`{slug}` kategorisi silinemedi: {err}"),
                    Locale::De => format!("Kategorie `{slug}` konnte nicht gelöscht werden: {err}"),
                };
                self.open_manage_panel(client, interaction, true, &msg)
                    .await;
            }
        }
    }

    pub async fn handle_mgr_modal(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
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
                    "You need Manage Server permission to manage support tickets.",
                    "Destek biletlerini yönetmek için Sunucuyu Yönet iznine ihtiyacınız var.",
                    "Du benötigst die Berechtigung Server verwalten, um Support-Tickets zu verwalten.",
                ),
            )
            .await;
            return;
        }
        let Some(data) = interaction.modal_submit_data() else {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Invalid form submission.",
                    "Geçersiz form gönderimi.",
                    "Ungültige Formularübermittlung.",
                ),
            )
            .await;
            return;
        };
        let Some(action) = data.custom_id.strip_prefix(TICKET_MGR_MODAL_PREFIX) else {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Unknown ticket manager form.",
                    "Bilinmeyen bilet yöneticisi formu.",
                    "Unbekanntes Ticket-Manager-Formular.",
                ),
            )
            .await;
            return;
        };

        if action == "add" {
            let raw_slug = modal_value(&data.components, "slug");
            let slug = normalize_slug(raw_slug);
            let name = modal_value(&data.components, "name").trim().to_string();
            let description = modal_value(&data.components, "description")
                .trim()
                .to_string();
            let questions = parse_questions(modal_value(&data.components, "questions"));

            if slug.is_empty() || name.is_empty() {
                self.open_manage_panel(
                    client.as_ref(),
                    &interaction,
                    true,
                    pick(
                        locale,
                        "Both slug and display name are required.",
                        "Hem kısa ad hem de görünen ad zorunludur.",
                        "Sowohl Slug als auch Anzeigename sind erforderlich.",
                    ),
                )
                .await;
                return;
            }

            let now_ms = (self.clock)().timestamp_millis();
            let new_cat = NewTicketCategory {
                guild_id: interaction.guild_id.clone(),
                slug: slug.clone(),
                name: truncate_runes(&name, 80),
                description: truncate_runes(&description, 100),
                staff_role_ids: Vec::new(),
                log_channel_id: String::new(),
                parent_category_id: String::new(),
                questions,
                enabled: true,
            };
            match self.tickets.upsert_category(new_cat, now_ms).await {
                Ok(saved) => {
                    let msg = match locale {
                        Locale::En => {
                            format!("Added category **{}** (`{}`).", saved.name, saved.slug)
                        }
                        Locale::Tr => {
                            format!("**{}** (`{}`) kategorisi eklendi.", saved.name, saved.slug)
                        }
                        Locale::De => {
                            format!(
                                "Kategorie **{}** (`{}`) hinzugefügt.",
                                saved.name, saved.slug
                            )
                        }
                    };
                    self.open_manage_panel(client.as_ref(), &interaction, true, &msg)
                        .await;
                }
                Err(err) => {
                    let msg = match locale {
                        Locale::En => format!("Failed to add category: {err}"),
                        Locale::Tr => format!("Kategori eklenemedi: {err}"),
                        Locale::De => format!("Kategorie konnte nicht hinzugefügt werden: {err}"),
                    };
                    self.open_manage_panel(client.as_ref(), &interaction, true, &msg)
                        .await;
                }
            }
            return;
        }

        if let Some(slug) = action.strip_prefix("edit:") {
            let Some(mut cat) = self
                .load_cat_or_overview(client.as_ref(), &interaction, slug)
                .await
            else {
                return;
            };
            let name = modal_value(&data.components, "name").trim().to_string();
            if name.is_empty() {
                self.open_category_editor(
                    client.as_ref(),
                    &interaction,
                    &cat,
                    pick(
                        locale,
                        "Display name cannot be empty.",
                        "Görünen ad boş olamaz.",
                        "Der Anzeigename darf nicht leer sein.",
                    ),
                )
                .await;
                return;
            }
            cat.name = truncate_runes(&name, 80);
            cat.description =
                truncate_runes(modal_value(&data.components, "description").trim(), 100);
            cat.questions = parse_questions(modal_value(&data.components, "questions"));
            self.save_cat_and_render_editor(
                client.as_ref(),
                &interaction,
                cat,
                pick(
                    locale,
                    "Updated category details.",
                    "Kategori ayrıntıları güncellendi.",
                    "Kategoriedetails aktualisiert.",
                ),
            )
            .await;
            return;
        }

        reply_ephemeral(
            client.as_ref(),
            &interaction,
            pick(
                locale,
                "Unknown ticket manager form.",
                "Bilinmeyen bilet yöneticisi formu.",
                "Unbekanntes Ticket-Manager-Formular.",
            ),
        )
        .await;
    }
}

fn cat_to_new(cat: &TicketCategory) -> NewTicketCategory {
    NewTicketCategory {
        guild_id: cat.guild_id.clone(),
        slug: cat.slug.clone(),
        name: cat.name.clone(),
        description: cat.description.clone(),
        staff_role_ids: cat.staff_role_ids.clone(),
        log_channel_id: cat.log_channel_id.clone(),
        parent_category_id: cat.parent_category_id.clone(),
        questions: cat.questions.clone(),
        enabled: cat.enabled,
    }
}

fn modal_value<'a>(rows: &'a [Vec<ModalInputValue>], custom_id: &str) -> &'a str {
    for row in rows {
        for input in row {
            if input.custom_id == custom_id {
                return &input.value;
            }
        }
    }
    ""
}

fn modal_text_row(
    custom_id: &str,
    label: &str,
    style: TextInputStyle,
    required: bool,
    value: &str,
    placeholder: &str,
    max_length: u16,
) -> ActionRow {
    ActionRow {
        components: vec![Component::TextInput {
            custom_id: custom_id.to_string(),
            label: truncate_runes(label, 45),
            style,
            placeholder: placeholder.to_string(),
            value: value.to_string(),
            required,
            min_length: None,
            max_length: Some(max_length),
        }],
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
