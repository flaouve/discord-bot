use std::sync::Arc;

use crate::bot::embed::{sanitize_embed_bounds, status_badge};
use crate::bot::{
    apply_guild_theme, has_permission, reply_ephemeral, truncate_runes, ActionRow, ButtonStyle,
    ChannelType, Component, DiscordClient, Embed, EmbedField, Interaction, InteractionResponse,
    InteractionResponseData, InteractionResponseType, ModalInputValue, Permissions, SelectMenuKind,
    SelectOption, TextInputStyle, EPHEMERAL_FLAG,
};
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
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client,
                interaction,
                "You need Manage Server permission to manage support tickets.",
            )
            .await;
            return;
        }

        let categories = match self.tickets.list_categories(&interaction.guild_id).await {
            Ok(list) => list,
            Err(err) => {
                reply_ephemeral(
                    client,
                    interaction,
                    &format!("Failed to load ticket categories: {err}"),
                )
                .await;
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
            desc.push_str("⚪ No categories configured\n");
            desc.push_str(
                "Click **Seed Defaults** to create 4 starter categories, or **Add Category** to create a custom one.",
            );
        } else {
            desc.push_str(&format!(
                "🟢 {} {} configured\n",
                categories.len(),
                if categories.len() == 1 {
                    "category"
                } else {
                    "categories"
                }
            ));
            desc.push_str(
                "Select a category below to edit its roles, channels, questions, or enabled state.",
            );
        }

        let mut fields = Vec::new();
        for cat in categories.iter().take(25) {
            let badge = if cat.enabled { "🟢" } else { "⚪" };
            let staff = if cat.staff_role_ids.is_empty() {
                "⚪ None".to_string()
            } else {
                cat.staff_role_ids
                    .iter()
                    .map(|r| format!("<@&{r}>"))
                    .collect::<Vec<_>>()
                    .join(", ")
            };
            let log_ch = if cat.log_channel_id.is_empty() {
                "⚪ Fallback".to_string()
            } else {
                format!("<#{}>", cat.log_channel_id)
            };
            let parent = if cat.parent_category_id.is_empty() {
                "⚪ None".to_string()
            } else {
                format!("<#{}>", cat.parent_category_id)
            };
            let q_count = cat.questions.len();
            fields.push(EmbedField {
                name: truncate_runes(&format!("{badge} {} (`{}`)", cat.name, cat.slug), 256),
                value: truncate_runes(
                    &format!(
                        "Staff: {staff} • Log: {log_ch} • Parent: {parent} • Questions: **{q_count}**"
                    ),
                    1024,
                ),
                inline: false,
            });
        }

        let mut embed = Embed {
            title: "Support Tickets — Manager".to_string(),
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
                    placeholder: "Select a category to edit...".to_string(),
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
                placeholder: "Post public ticket panel to channel...".to_string(),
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
                    label: "Add Category".to_string(),
                    style: ButtonStyle::Success,
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    custom_id: format!("{TICKET_MGR_UI_PREFIX}seed_defaults"),
                    label: "Seed Defaults".to_string(),
                    style: ButtonStyle::Primary,
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    custom_id: format!("{TICKET_MGR_UI_PREFIX}refresh"),
                    label: "Refresh".to_string(),
                    style: ButtonStyle::Secondary,
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    custom_id: BACK_TO_SETTINGS_ID.to_string(),
                    label: "Back to Settings".to_string(),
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
            "Status: {} • Slug: `{}`\n",
            status_badge(cat.enabled),
            cat.slug
        ));
        if cat.description.trim().is_empty() {
            desc.push_str("Description: ⚪ Not set");
        } else {
            desc.push_str(&format!("Description: {}", cat.description.trim()));
        }

        let staff_val = if cat.staff_role_ids.is_empty() {
            "⚪ None configured".to_string()
        } else {
            cat.staff_role_ids
                .iter()
                .map(|r| format!("🟢 <@&{r}>"))
                .collect::<Vec<_>>()
                .join(", ")
        };
        let log_val = if cat.log_channel_id.is_empty() {
            "⚪ Uses server fallback".to_string()
        } else {
            format!("🟢 <#{}>", cat.log_channel_id)
        };
        let parent_val = if cat.parent_category_id.is_empty() {
            "⚪ None (top-level)".to_string()
        } else {
            format!("🟢 <#{}>", cat.parent_category_id)
        };
        let questions_val = if cat.questions.is_empty() {
            "⚪ No form questions (opens immediately)".to_string()
        } else {
            cat.questions
                .iter()
                .enumerate()
                .map(|(i, q)| format!("{}. {}", i + 1, q))
                .collect::<Vec<_>>()
                .join("\n")
        };

        let mut embed = Embed {
            title: truncate_runes(&format!("Ticket Category — {}", cat.name), 256),
            description: desc,
            fields: vec![
                EmbedField {
                    name: "Staff Roles".to_string(),
                    value: truncate_runes(&staff_val, 1024),
                    inline: false,
                },
                EmbedField {
                    name: "Transcript Log Channel".to_string(),
                    value: truncate_runes(&log_val, 1024),
                    inline: true,
                },
                EmbedField {
                    name: "Parent Category".to_string(),
                    value: truncate_runes(&parent_val, 1024),
                    inline: true,
                },
                EmbedField {
                    name: format!("Modal Questions ({})", cat.questions.len()),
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
                    placeholder: "Toggle a staff role for this category...".to_string(),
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
                    placeholder: "Set transcript log channel...".to_string(),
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
                    placeholder: "Set parent Discord category...".to_string(),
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
                            "Enabled: ON".to_string()
                        } else {
                            "Enabled: OFF".to_string()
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
                        label: "Edit Details".to_string(),
                        style: ButtonStyle::Primary,
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{TICKET_MGR_UI_PREFIX}cat_delete:{slug}"),
                        label: "Delete Category".to_string(),
                        style: ButtonStyle::Danger,
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{TICKET_MGR_UI_PREFIX}overview"),
                        label: "All Categories".to_string(),
                        style: ButtonStyle::Secondary,
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: BACK_TO_SETTINGS_ID.to_string(),
                        label: "Back to Settings".to_string(),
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
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "You need Manage Server permission to manage support tickets.",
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
                        self.open_manage_panel(
                            client.as_ref(),
                            &interaction,
                            true,
                            &format!("Failed to seed defaults: {err}"),
                        )
                        .await;
                        return;
                    }
                    count += 1;
                }
                self.open_manage_panel(
                    client.as_ref(),
                    &interaction,
                    true,
                    &format!("Seeded {count} default ticket categories."),
                )
                .await;
            }
            "add_modal" => {
                let resp = InteractionResponse {
                    kind: InteractionResponseType::Modal,
                    data: Some(InteractionResponseData {
                        custom_id: format!("{TICKET_MGR_MODAL_PREFIX}add"),
                        title: "Add Ticket Category".to_string(),
                        components: vec![
                            modal_text_row(
                                "slug",
                                "Category slug (e.g. vip-support)",
                                TextInputStyle::Short,
                                true,
                                "",
                                "vip-support",
                                32,
                            ),
                            modal_text_row(
                                "name",
                                "Display name",
                                TextInputStyle::Short,
                                true,
                                "",
                                "VIP Support",
                                80,
                            ),
                            modal_text_row(
                                "description",
                                "Description (optional)",
                                TextInputStyle::Short,
                                false,
                                "",
                                "Priority support for VIP members.",
                                100,
                            ),
                            modal_text_row(
                                "questions",
                                "Questions separated by | (max 5, optional)",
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
                        "Please select a category.",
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
                        self.open_manage_panel(
                            client.as_ref(),
                            &interaction,
                            true,
                            &format!("Category `{slug}` was not found."),
                        )
                        .await;
                    }
                    Err(err) => {
                        self.open_manage_panel(
                            client.as_ref(),
                            &interaction,
                            true,
                            &format!("Failed to load category `{slug}`: {err}"),
                        )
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
                        "Please select a target channel.",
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
                    )
                    .await
                {
                    Ok(()) => {
                        self.open_manage_panel(
                            client.as_ref(),
                            &interaction,
                            true,
                            &format!("Posted public ticket panel to <#{channel_id}>."),
                        )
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
                        "Unknown ticket manager action.",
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
        match self
            .tickets
            .get_category_by_slug(&interaction.guild_id, slug)
            .await
        {
            Ok(Some(cat)) => Some(cat),
            Ok(None) => {
                self.open_manage_panel(
                    client,
                    interaction,
                    true,
                    &format!("Category `{slug}` was not found."),
                )
                .await;
                None
            }
            Err(err) => {
                self.open_manage_panel(
                    client,
                    interaction,
                    true,
                    &format!("Failed to load category `{slug}`: {err}"),
                )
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
        let now_ms = (self.clock)().timestamp_millis();
        match self.tickets.upsert_category(cat_to_new(&cat), now_ms).await {
            Ok(updated) => {
                self.open_category_editor(client, interaction, &updated, notice)
                    .await;
            }
            Err(err) => {
                self.open_category_editor(
                    client,
                    interaction,
                    &cat,
                    &format!("Failed to save category: {err}"),
                )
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
        let Some(mut cat) = self.load_cat_or_overview(client, interaction, slug).await else {
            return;
        };
        let Some(role_id) = values.first() else {
            self.open_category_editor(client, interaction, &cat, "Please select a role.")
                .await;
            return;
        };
        if !crate::bot::permissions::is_valid_snowflake(role_id) || role_id == &interaction.guild_id
        {
            self.open_category_editor(
                client,
                interaction,
                &cat,
                "Invalid staff role selected (`@everyone` is not allowed).",
            )
            .await;
            return;
        }
        let notice = if let Some(pos) = cat.staff_role_ids.iter().position(|r| r == role_id) {
            cat.staff_role_ids.remove(pos);
            format!("Removed <@&{role_id}> from staff roles.")
        } else {
            cat.staff_role_ids.push(role_id.clone());
            format!("Added <@&{role_id}> to staff roles.")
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
        let Some(mut cat) = self.load_cat_or_overview(client, interaction, slug).await else {
            return;
        };
        let Some(channel_id) = values.first() else {
            self.open_category_editor(client, interaction, &cat, "Please select a channel.")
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
        self.save_cat_and_render_editor(
            client,
            interaction,
            cat,
            &format!("Set transcript log channel to <#{channel_id}>."),
        )
        .await;
    }

    async fn mgr_set_parent_channel(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        slug: &str,
        values: &[String],
    ) {
        let Some(mut cat) = self.load_cat_or_overview(client, interaction, slug).await else {
            return;
        };
        let Some(channel_id) = values.first() else {
            self.open_category_editor(
                client,
                interaction,
                &cat,
                "Please select a parent category.",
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
        self.save_cat_and_render_editor(
            client,
            interaction,
            cat,
            &format!("Set parent Discord category to <#{channel_id}>."),
        )
        .await;
    }

    async fn mgr_toggle_enabled(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        slug: &str,
    ) {
        let Some(mut cat) = self.load_cat_or_overview(client, interaction, slug).await else {
            return;
        };
        cat.enabled = !cat.enabled;
        let state = if cat.enabled { "enabled" } else { "disabled" };
        self.save_cat_and_render_editor(
            client,
            interaction,
            cat,
            &format!("Category is now {state}."),
        )
        .await;
    }

    async fn mgr_open_edit_modal(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        slug: &str,
    ) {
        let Some(cat) = self.load_cat_or_overview(client, interaction, slug).await else {
            return;
        };
        let joined_questions = cat.questions.join(" | ");
        let resp = InteractionResponse {
            kind: InteractionResponseType::Modal,
            data: Some(InteractionResponseData {
                custom_id: format!("{TICKET_MGR_MODAL_PREFIX}edit:{}", cat.slug),
                title: truncate_runes(&format!("Edit {}", cat.name), 45),
                components: vec![
                    modal_text_row(
                        "name",
                        "Display name",
                        TextInputStyle::Short,
                        true,
                        &cat.name,
                        "Category name",
                        80,
                    ),
                    modal_text_row(
                        "description",
                        "Description (optional)",
                        TextInputStyle::Short,
                        false,
                        &cat.description,
                        "Short description",
                        100,
                    ),
                    modal_text_row(
                        "questions",
                        "Questions separated by | (max 5, optional)",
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
        match self
            .tickets
            .delete_category(&interaction.guild_id, slug)
            .await
        {
            Ok(true) => {
                self.open_manage_panel(
                    client,
                    interaction,
                    true,
                    &format!("Deleted category `{slug}`."),
                )
                .await;
            }
            Ok(false) => {
                self.open_manage_panel(
                    client,
                    interaction,
                    true,
                    &format!("Category `{slug}` was not found."),
                )
                .await;
            }
            Err(err) => {
                self.open_manage_panel(
                    client,
                    interaction,
                    true,
                    &format!("Failed to delete category `{slug}`: {err}"),
                )
                .await;
            }
        }
    }

    pub async fn handle_mgr_modal(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        if interaction.guild_id.is_empty() {
            return;
        }
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "You need Manage Server permission to manage support tickets.",
            )
            .await;
            return;
        }
        let Some(data) = interaction.modal_submit_data() else {
            reply_ephemeral(client.as_ref(), &interaction, "Invalid form submission.").await;
            return;
        };
        let Some(action) = data.custom_id.strip_prefix(TICKET_MGR_MODAL_PREFIX) else {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "Unknown ticket manager form.",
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
                    "Both slug and display name are required.",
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
                    self.open_manage_panel(
                        client.as_ref(),
                        &interaction,
                        true,
                        &format!("Added category **{}** (`{}`).", saved.name, saved.slug),
                    )
                    .await;
                }
                Err(err) => {
                    self.open_manage_panel(
                        client.as_ref(),
                        &interaction,
                        true,
                        &format!("Failed to add category: {err}"),
                    )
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
                    "Display name cannot be empty.",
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
                "Updated category details.",
            )
            .await;
            return;
        }

        reply_ephemeral(
            client.as_ref(),
            &interaction,
            "Unknown ticket manager form.",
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
