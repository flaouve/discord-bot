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
use crate::snapshot::templates::all_templates;
use crate::store::{all_categories, GuildSettings, LogSettings};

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
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "You do not have permission to manage server settings.",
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
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                &format!("Unknown settings section {section:?}."),
            )
            .await;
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
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "You do not have permission to manage server settings.",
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
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        &format!("Failed to reset bot server nickname: {err}"),
                    )
                    .await;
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
            _ => {
                reply_ephemeral(client.as_ref(), &interaction, "Unknown settings action.").await;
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
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "You do not have permission to manage server settings.",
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
            _ => {
                reply_ephemeral(client.as_ref(), &interaction, "Unknown settings modal.").await;
            }
        }
    }

    pub(crate) async fn open_welcome_msg_modal(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        custom_id: &str,
    ) {
        let Ok(cfg) = self.guilds.get(&interaction.guild_id).await else {
            reply_ephemeral(client, interaction, "Failed to load server settings.").await;
            return;
        };
        self.respond_modal(
            client,
            interaction,
            custom_id,
            "Edit Welcome Message",
            vec![ActionRow {
                components: vec![Component::TextInput {
                    custom_id: "welcome_message".to_string(),
                    label: "Welcome Message ({user}, {server})".to_string(),
                    style: TextInputStyle::Paragraph,
                    placeholder: "Welcome {user} to {server}!".to_string(),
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
        let Ok(cfg) = self.guilds.get(&interaction.guild_id).await else {
            reply_ephemeral(client, interaction, "Failed to load server settings.").await;
            return;
        };
        self.respond_modal(
            client,
            interaction,
            custom_id,
            "Edit Theme & Titles",
            vec![
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "color".to_string(),
                        label: "Embed Color (Hex, e.g. #FF5733)".to_string(),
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
                        label: "Embed Footer Text".to_string(),
                        style: TextInputStyle::Short,
                        placeholder: "Leave empty to clear".to_string(),
                        value: cfg.embed_footer,
                        required: false,
                        min_length: None,
                        max_length: Some(256),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "welcome_title".to_string(),
                        label: "Welcome Embed Title".to_string(),
                        style: TextInputStyle::Short,
                        placeholder: "Welcome!".to_string(),
                        value: cfg.welcome_title,
                        required: false,
                        min_length: None,
                        max_length: Some(128),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "rules_title".to_string(),
                        label: "Rules Embed Title".to_string(),
                        style: TextInputStyle::Short,
                        placeholder: "Server Rules".to_string(),
                        value: cfg.rules_title,
                        required: false,
                        min_length: None,
                        max_length: Some(128),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "modlog_title".to_string(),
                        label: "Modlog Title ({action})".to_string(),
                        style: TextInputStyle::Short,
                        placeholder: "Moderation: {action}".to_string(),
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
        let Ok(cfg) = self.guilds.get(&interaction.guild_id).await else {
            reply_ephemeral(client, interaction, "Failed to load server settings.").await;
            return;
        };
        self.respond_modal(
            client,
            interaction,
            custom_id,
            "Edit Bot Nickname",
            vec![ActionRow {
                components: vec![Component::TextInput {
                    custom_id: "nickname".to_string(),
                    label: "Bot Nickname (leave empty to reset)".to_string(),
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
        if let Err(err) = client
            .guild_member_nickname(&interaction.guild_id, "@me", &nick)
            .await
        {
            reply_ephemeral(
                client,
                interaction,
                &format!("Failed to update bot server profile: {err}"),
            )
            .await;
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
        let guild_mutex = self.guild_lock(&interaction.guild_id);
        let _guard = guild_mutex.lock().await;
        let Ok(mut cfg) = self.guilds.get(&interaction.guild_id).await else {
            reply_ephemeral(client, interaction, "Failed to load server settings.").await;
            return false;
        };
        f(&mut cfg);
        if self.guilds.upsert(cfg).await.is_err() {
            reply_ephemeral(client, interaction, "Failed to save server settings.").await;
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
        if section == "logging" {
            self.open_log_panel(client, interaction, InteractionResponseType::UpdateMessage)
                .await;
            return;
        }
        if !is_valid_settings_section(section) {
            reply_ephemeral(client.as_ref(), interaction, "Unknown settings section.").await;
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
            reply_ephemeral(
                client,
                interaction,
                "That feature module is not configured.",
            )
            .await;
            return;
        };

        match section {
            "security" => {
                let Some(svc) = deps.security_svc.as_ref() else {
                    reply_ephemeral(
                        client,
                        interaction,
                        "That feature module is not configured.",
                    )
                    .await;
                    return;
                };
                svc.open_panel_at(client, interaction, "overview", update, "")
                    .await;
            }
            "bypass" => {
                let Some(svc) = deps.security_svc.as_ref() else {
                    reply_ephemeral(
                        client,
                        interaction,
                        "That feature module is not configured.",
                    )
                    .await;
                    return;
                };
                svc.open_bypass_panel(client, interaction, None, update, "")
                    .await;
            }
            "escalation" => {
                let Some(svc) = deps.escalation_svc.as_ref() else {
                    reply_ephemeral(
                        client,
                        interaction,
                        "That feature module is not configured.",
                    )
                    .await;
                    return;
                };
                svc.open_panel(client, interaction, update, "").await;
            }
            "tickets" => {
                let Some(svc) = deps.ticket_svc.as_ref() else {
                    reply_ephemeral(
                        client,
                        interaction,
                        "That feature module is not configured.",
                    )
                    .await;
                    return;
                };
                svc.open_manage_panel(client, interaction, update, "").await;
            }
            "snapshots" => {
                let Some(svc) = deps.snapshot_svc.as_ref() else {
                    reply_ephemeral(
                        client,
                        interaction,
                        "That feature module is not configured.",
                    )
                    .await;
                    return;
                };
                svc.open_panel(client, interaction, update, "").await;
            }
            "templates" => {
                let Some(svc) = deps.template_svc.as_ref() else {
                    reply_ephemeral(
                        client,
                        interaction,
                        "That feature module is not configured.",
                    )
                    .await;
                    return;
                };
                svc.open_panel(client, interaction, update, "").await;
            }
            "feedback" => {
                let Some(svc) = deps.feedback_svc.as_ref() else {
                    reply_ephemeral(
                        client,
                        interaction,
                        "That feature module is not configured.",
                    )
                    .await;
                    return;
                };
                svc.open_manage_panel(client, interaction, update, "").await;
            }
            _ => {
                reply_ephemeral(client, interaction, "Unknown settings section.").await;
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
        let Ok(cfg) = self.guilds.get(&interaction.guild_id).await else {
            reply_ephemeral(
                client.as_ref(),
                interaction,
                "Failed to load server settings.",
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
            "moderation" => self.build_settings_moderation(&cfg),
            "onboarding" => self.build_settings_onboarding(&cfg),
            "appearance" => self.build_settings_appearance(&cfg),
            "profile" => self.build_settings_profile(&cfg),
            _ => {
                self.build_settings_overview(
                    client.as_ref(),
                    &interaction.guild_id,
                    &cfg,
                    log_cfg.as_ref(),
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
    ) -> (Embed, Vec<ActionRow>) {
        let guild_name = client.guild_name(guild_id);
        let mut desc = format!(
            "Select a category below to configure **{}** for this server.",
            self.bot_name
        );
        if !guild_name.is_empty() {
            desc = format!("**Server:** {guild_name}\n{desc}");
        }

        let mod_status = if cfg.modlog_channel_id.is_empty() {
            "⚪ Not set".to_string()
        } else {
            format!("🟢 <#{}>", cfg.modlog_channel_id)
        };

        let wel_ch = if cfg.welcome_channel_id.is_empty() {
            "⚪ Not set".to_string()
        } else {
            format!("🟢 <#{}>", cfg.welcome_channel_id)
        };
        let wel_msg = if cfg.welcome_message.is_empty() {
            "⚪ Not set".to_string()
        } else {
            "🟢 Custom message set".to_string()
        };
        let auto_role = if cfg.autorole_id.is_empty() {
            "⚪ Not set".to_string()
        } else {
            format!("🟢 <@&{}>", cfg.autorole_id)
        };

        let color_status = if cfg.embed_color.is_empty() {
            format!("⚪ Default (`#{:06X}`)", self.default_embed_color)
        } else {
            format!("🟢 `{}`", cfg.embed_color)
        };
        let footer_status = if cfg.embed_footer.is_empty() {
            "⚪ Not set".to_string()
        } else {
            format!("🟢 {}", truncate_summary(&cfg.embed_footer, 60))
        };

        let nick_status = if cfg.bot_nickname.is_empty() {
            format!("⚪ Default ({})", self.bot_name)
        } else {
            format!("🟢 **{}**", cfg.bot_nickname)
        };

        let mut fields = vec![
            EmbedField {
                name: "Moderation".to_string(),
                value: format!("Modlog Channel: {mod_status}"),
                inline: true,
            },
            EmbedField {
                name: "Bot Profile".to_string(),
                value: format!("Nickname: {nick_status}"),
                inline: true,
            },
            EmbedField {
                name: "Appearance & Theme".to_string(),
                value: format!("Color: {color_status}\nFooter: {footer_status}"),
                inline: true,
            },
            EmbedField {
                name: "Onboarding".to_string(),
                value: format!("Channel: {wel_ch}\nMessage: {wel_msg}\nAutorole: {auto_role}"),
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
                format!("🟢 <#{}> (modlog fallback)", cfg.modlog_channel_id)
            } else {
                "⚪ Not set".to_string()
            };
            fields.push(EmbedField {
                name: "Event Logging".to_string(),
                value: format!(
                    "Routing: `{}` | Categories: **{}/{}** ON\nPrimary Channel: {}",
                    lcfg.routing_mode,
                    enabled_cats,
                    cats.len(),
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
                "🔴 Lockdown ACTIVE"
            } else {
                "🟢 Normal"
            };
            fields.push(EmbedField {
                name: "Security & Protection".to_string(),
                value: format!(
                    "Modules: **{enabled_modules}/6** ON | Bypass: **{bypass_count}**\nStatus: {lockdown_str}"
                ),
                inline: true,
            });
            fields.push(EmbedField {
                name: "Escalation & Tickets".to_string(),
                value: format!(
                    "Escalation: {} ({tier_count} tiers)\nTicket Categories: **{ticket_cat_count}**",
                    status_badge(esc_enabled)
                ),
                inline: true,
            });
            fields.push(EmbedField {
                name: "Snapshots & Templates".to_string(),
                value: format!(
                    "Snapshots: **{snap_count}/{snap_limit}**\nTemplates: **{}** built-in",
                    all_templates().len()
                ),
                inline: true,
            });
        }

        let embed = Embed {
            title: format!("{} Settings — Overview", self.bot_name),
            description: desc,
            fields,
            ..Default::default()
        };

        let mut components = vec![ActionRow {
            components: vec![
                Component::Button {
                    label: "Moderation".to_string(),
                    style: ButtonStyle::Primary,
                    custom_id: format!("{SETTINGS_UI_PREFIX}nav:moderation"),
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    label: "Onboarding".to_string(),
                    style: ButtonStyle::Primary,
                    custom_id: format!("{SETTINGS_UI_PREFIX}nav:onboarding"),
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    label: "Appearance".to_string(),
                    style: ButtonStyle::Primary,
                    custom_id: format!("{SETTINGS_UI_PREFIX}nav:appearance"),
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    label: "Bot Profile".to_string(),
                    style: ButtonStyle::Primary,
                    custom_id: format!("{SETTINGS_UI_PREFIX}nav:profile"),
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    label: "Event Logging".to_string(),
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
                    placeholder: "Open Protection & Management panel...".to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options: vec![
                        SelectOption {
                            label: "Security & Filters".to_string(),
                            value: "security".to_string(),
                            description: "Filters, anti-raid, anti-nuke, quarantine & jail"
                                .to_string(),
                            default: false,
                        },
                        SelectOption {
                            label: "Security Bypass".to_string(),
                            value: "bypass".to_string(),
                            description: "Manage role and user bypass/whitelist entries"
                                .to_string(),
                            default: false,
                        },
                        SelectOption {
                            label: "Escalation".to_string(),
                            value: "escalation".to_string(),
                            description: "Points, decay rate, rule weights & punishment tiers"
                                .to_string(),
                            default: false,
                        },
                        SelectOption {
                            label: "Support Tickets".to_string(),
                            value: "tickets".to_string(),
                            description: "Categories, modal forms & ticket panel publisher"
                                .to_string(),
                            default: false,
                        },
                        SelectOption {
                            label: "Server Snapshots".to_string(),
                            value: "snapshots".to_string(),
                            description: "Create, inspect, restore & configure quotas (Admin)"
                                .to_string(),
                            default: false,
                        },
                        SelectOption {
                            label: "Server Templates".to_string(),
                            value: "templates".to_string(),
                            description: "Preview and apply built-in server blueprints (Admin)"
                                .to_string(),
                            default: false,
                        },
                        SelectOption {
                            label: "Feedback".to_string(),
                            value: "feedback".to_string(),
                            description: "Configure feedback channel and review recent submissions"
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
                        label: "Security".to_string(),
                        style: ButtonStyle::Secondary,
                        custom_id: format!("{SETTINGS_UI_PREFIX}nav:security"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: "Bypass".to_string(),
                        style: ButtonStyle::Secondary,
                        custom_id: format!("{SETTINGS_UI_PREFIX}nav:bypass"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: "Escalation".to_string(),
                        style: ButtonStyle::Secondary,
                        custom_id: format!("{SETTINGS_UI_PREFIX}nav:escalation"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: "Tickets".to_string(),
                        style: ButtonStyle::Secondary,
                        custom_id: format!("{SETTINGS_UI_PREFIX}nav:tickets"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: "Snapshots".to_string(),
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

    fn build_settings_moderation(&self, cfg: &GuildSettings) -> (Embed, Vec<ActionRow>) {
        let ch_status = if cfg.modlog_channel_id.is_empty() {
            "⚪ Not set".to_string()
        } else {
            format!("🟢 <#{}>", cfg.modlog_channel_id)
        };

        let embed = Embed {
            title: format!("{} Settings — Moderation", self.bot_name),
            description: "Configure the default moderation audit-log channel. For per-event or per-category log routing, use **Event Logging**.".to_string(),
            fields: vec![EmbedField {
                name: "Modlog Channel".to_string(),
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
                    placeholder: "Select moderation log channel".to_string(),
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
                        label: "Clear Modlog Channel".to_string(),
                        style: ButtonStyle::Danger,
                        custom_id: format!("{SETTINGS_UI_PREFIX}mod_clear"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: "Back to Overview".to_string(),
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

    fn build_settings_onboarding(&self, cfg: &GuildSettings) -> (Embed, Vec<ActionRow>) {
        let ch_status = if cfg.welcome_channel_id.is_empty() {
            "⚪ Not set".to_string()
        } else {
            format!("🟢 <#{}>", cfg.welcome_channel_id)
        };
        let msg_status = if cfg.welcome_message.is_empty() {
            "⚪ Not set".to_string()
        } else {
            format!("🟢 {}", truncate_summary(&cfg.welcome_message, 200))
        };
        let role_status = if cfg.autorole_id.is_empty() {
            "⚪ Not set".to_string()
        } else {
            format!("🟢 <@&{}>", cfg.autorole_id)
        };

        let embed = Embed {
            title: format!("{} Settings — Onboarding", self.bot_name),
            description:
                "Configure welcome messages and automatic role assignment for new members."
                    .to_string(),
            fields: vec![
                EmbedField {
                    name: "Welcome Channel".to_string(),
                    value: ch_status,
                    inline: true,
                },
                EmbedField {
                    name: "Autorole".to_string(),
                    value: role_status,
                    inline: true,
                },
                EmbedField {
                    name: "Welcome Message".to_string(),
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
                    placeholder: "Select welcome channel".to_string(),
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
                    placeholder: "Select autorole for new members".to_string(),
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
                        label: "Edit Welcome Message".to_string(),
                        style: ButtonStyle::Primary,
                        custom_id: format!("{SETTINGS_UI_PREFIX}onb_msg_modal"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: "Clear Channel".to_string(),
                        style: ButtonStyle::Danger,
                        custom_id: format!("{SETTINGS_UI_PREFIX}onb_clear_ch"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: "Clear Message".to_string(),
                        style: ButtonStyle::Danger,
                        custom_id: format!("{SETTINGS_UI_PREFIX}onb_clear_msg"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: "Clear Autorole".to_string(),
                        style: ButtonStyle::Danger,
                        custom_id: format!("{SETTINGS_UI_PREFIX}onb_clear_role"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: "Back to Overview".to_string(),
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

    fn build_settings_appearance(&self, cfg: &GuildSettings) -> (Embed, Vec<ActionRow>) {
        let val = |v: &str, fallback: &str| {
            if v.is_empty() {
                format!("⚪ {fallback}")
            } else {
                format!("🟢 {v}")
            }
        };

        let embed = Embed {
            title: format!("{} Settings — Appearance & Theme", self.bot_name),
            description:
                "Customize the embed color, footer, and localized titles used across bot responses."
                    .to_string(),
            fields: vec![
                EmbedField {
                    name: "Embed Color".to_string(),
                    value: val(
                        &cfg.embed_color,
                        &format!("#{:06X} (default)", self.default_embed_color),
                    ),
                    inline: true,
                },
                EmbedField {
                    name: "Embed Footer".to_string(),
                    value: val(&cfg.embed_footer, "Not set"),
                    inline: true,
                },
                EmbedField {
                    name: "Welcome Title".to_string(),
                    value: val(&cfg.welcome_title, "Welcome! (default)"),
                    inline: false,
                },
                EmbedField {
                    name: "Rules Title".to_string(),
                    value: val(&cfg.rules_title, "Server Rules (default)"),
                    inline: true,
                },
                EmbedField {
                    name: "Modlog Title".to_string(),
                    value: val(&cfg.modlog_title, "Moderation: {action} (default)"),
                    inline: true,
                },
            ],
            ..Default::default()
        };

        let components = vec![ActionRow {
            components: vec![
                Component::Button {
                    label: "Edit Theme & Titles".to_string(),
                    style: ButtonStyle::Primary,
                    custom_id: format!("{SETTINGS_UI_PREFIX}app_modal"),
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    label: "Reset Theme".to_string(),
                    style: ButtonStyle::Danger,
                    custom_id: format!("{SETTINGS_UI_PREFIX}app_reset"),
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    label: "Back to Overview".to_string(),
                    style: ButtonStyle::Secondary,
                    custom_id: format!("{SETTINGS_UI_PREFIX}nav:overview"),
                    disabled: false,
                    url: None,
                },
            ],
        }];

        (embed, components)
    }

    fn build_settings_profile(&self, cfg: &GuildSettings) -> (Embed, Vec<ActionRow>) {
        let nick_status = if cfg.bot_nickname.is_empty() {
            format!("⚪ Default ({})", self.bot_name)
        } else {
            format!("🟢 **{}**", cfg.bot_nickname)
        };

        let embed = Embed {
            title: format!("{} Settings — Bot Profile", self.bot_name),
            description: format!(
                "Customize how **{}** appears in this server.",
                self.bot_name
            ),
            fields: vec![EmbedField {
                name: "Server Nickname".to_string(),
                value: nick_status,
                inline: false,
            }],
            ..Default::default()
        };

        let components = vec![ActionRow {
            components: vec![
                Component::Button {
                    label: "Edit Bot Nickname".to_string(),
                    style: ButtonStyle::Primary,
                    custom_id: format!("{SETTINGS_UI_PREFIX}prof_modal"),
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    label: "Reset Nickname".to_string(),
                    style: ButtonStyle::Danger,
                    custom_id: format!("{SETTINGS_UI_PREFIX}prof_reset"),
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    label: "Back to Overview".to_string(),
                    style: ButtonStyle::Secondary,
                    custom_id: format!("{SETTINGS_UI_PREFIX}nav:overview"),
                    disabled: false,
                    url: None,
                },
            ],
        }];

        (embed, components)
    }
}

fn is_feature_section(section: &str) -> bool {
    matches!(
        section,
        "security" | "bypass" | "escalation" | "tickets" | "snapshots" | "templates" | "feedback"
    )
}

fn is_valid_settings_section(section: &str) -> bool {
    matches!(
        section,
        "overview" | "moderation" | "onboarding" | "appearance" | "profile" | "logging"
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
