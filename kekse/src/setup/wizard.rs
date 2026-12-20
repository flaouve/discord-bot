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
                        "Event logging is not configured.",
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
                            "Failed to save logging settings.",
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
                    "Unknown setup wizard action.",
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
                reply_ephemeral(client.as_ref(), &interaction, "Unknown setup wizard modal.").await;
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

        let (mut embed, components) = match step {
            2 => self.build_wizard_step2(&cfg),
            3 => self.build_wizard_step3(&cfg),
            4 => self.build_wizard_step4(&cfg, log_cfg.as_ref()),
            _ => self.build_wizard_step1(&cfg),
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

        let (mut embed, components) = self.build_wizard_summary(&cfg, log_cfg.as_ref());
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

    fn build_wizard_step1(&self, cfg: &GuildSettings) -> (Embed, Vec<ActionRow>) {
        let mod_status = if cfg.modlog_channel_id.is_empty() {
            "⚪ Not set".to_string()
        } else {
            format!("🟢 <#{}>", cfg.modlog_channel_id)
        };

        let embed = Embed {
            title: format!(
                "{} Setup Wizard [1/4] — Moderation & Modlog",
                self.bot_name
            ),
            description: format!(
                "{}\n\nChoose the default channel where moderation actions (bans, kicks, timeouts, warnings) will be logged.",
                wizard_progress_bar(1)
            ),
            fields: vec![EmbedField {
                name: "Modlog Channel".to_string(),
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
                        label: "Next".to_string(),
                        style: ButtonStyle::Primary,
                        custom_id: format!("{SETUP_WIZ_PREFIX}step:2"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: "Skip".to_string(),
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

    fn build_wizard_step2(&self, cfg: &GuildSettings) -> (Embed, Vec<ActionRow>) {
        let ch_status = if cfg.welcome_channel_id.is_empty() {
            "⚪ Not set".to_string()
        } else {
            format!("🟢 <#{}>", cfg.welcome_channel_id)
        };
        let role_status = if cfg.autorole_id.is_empty() {
            "⚪ Not set".to_string()
        } else {
            format!("🟢 <@&{}>", cfg.autorole_id)
        };
        let msg_status = if cfg.welcome_message.is_empty() {
            "⚪ Not set".to_string()
        } else {
            format!("🟢 {}", truncate_summary(&cfg.welcome_message, 200))
        };

        let embed = Embed {
            title: format!("{} Setup Wizard [2/4] — Onboarding", self.bot_name),
            description: format!(
                "{}\n\nConfigure welcome messages and automatic role assignment for new members.",
                wizard_progress_bar(2)
            ),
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
                    custom_id: format!("{SETUP_WIZ_PREFIX}onb_ch"),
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
                    custom_id: format!("{SETUP_WIZ_PREFIX}onb_role"),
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
                        custom_id: format!("{SETUP_WIZ_PREFIX}welcome_modal"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: "Back".to_string(),
                        style: ButtonStyle::Secondary,
                        custom_id: format!("{SETUP_WIZ_PREFIX}step:1"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: "Next".to_string(),
                        style: ButtonStyle::Primary,
                        custom_id: format!("{SETUP_WIZ_PREFIX}step:3"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: "Skip".to_string(),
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

    fn build_wizard_step3(&self, cfg: &GuildSettings) -> (Embed, Vec<ActionRow>) {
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

        let embed = Embed {
            title: format!(
                "{} Setup Wizard [3/4] — Appearance & Bot Profile",
                self.bot_name
            ),
            description: format!(
                "{}\n\nCustomize embed theme colors, titles, and the bot's server nickname.",
                wizard_progress_bar(3)
            ),
            fields: vec![
                EmbedField {
                    name: "Embed Color".to_string(),
                    value: color_status,
                    inline: true,
                },
                EmbedField {
                    name: "Embed Footer".to_string(),
                    value: footer_status,
                    inline: true,
                },
                EmbedField {
                    name: "Server Nickname".to_string(),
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
                        label: "Edit Theme & Titles".to_string(),
                        style: ButtonStyle::Primary,
                        custom_id: format!("{SETUP_WIZ_PREFIX}app_modal"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: "Edit Bot Nickname".to_string(),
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
                        label: "Back".to_string(),
                        style: ButtonStyle::Secondary,
                        custom_id: format!("{SETUP_WIZ_PREFIX}step:2"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: "Next".to_string(),
                        style: ButtonStyle::Primary,
                        custom_id: format!("{SETUP_WIZ_PREFIX}step:4"),
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        label: "Skip".to_string(),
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
    ) -> (Embed, Vec<ActionRow>) {
        let log_status = match log_cfg {
            None => "⚪ Not configured".to_string(),
            Some(lcfg) if !lcfg.single_channel_id.is_empty() => {
                format!("🟢 <#{}> (`{}`)", lcfg.single_channel_id, lcfg.routing_mode)
            }
            Some(_) if !cfg.modlog_channel_id.is_empty() => {
                format!("🟢 <#{}> (modlog fallback)", cfg.modlog_channel_id)
            }
            Some(lcfg) => format!("⚪ No channel set (`{}`)", lcfg.routing_mode),
        };

        let embed = Embed {
            title: format!("{} Setup Wizard [4/4] — Event Logging", self.bot_name),
            description: format!(
                "{}\n\nSelect a primary channel for server event logging, or finish now and fine-tune routing later in `/settings`.",
                wizard_progress_bar(4)
            ),
            fields: vec![EmbedField {
                name: "Event Logging Channel".to_string(),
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
                    placeholder: "Select primary event logging channel".to_string(),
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
                    label: "Back".to_string(),
                    style: ButtonStyle::Secondary,
                    custom_id: format!("{SETUP_WIZ_PREFIX}step:3"),
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    label: "Finish".to_string(),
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
    ) -> (Embed, Vec<ActionRow>) {
        let ch = |id: &str| {
            if id.is_empty() {
                "⚪ Not set".to_string()
            } else {
                format!("🟢 <#{id}>")
            }
        };
        let role = |id: &str| {
            if id.is_empty() {
                "⚪ Not set".to_string()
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
                name: "Moderation".to_string(),
                value: format!("Modlog: {}", ch(&cfg.modlog_channel_id)),
                inline: true,
            },
            EmbedField {
                name: "Bot Profile".to_string(),
                value: format!(
                    "Nickname: {}",
                    text(&cfg.bot_nickname, &format!("{} (default)", self.bot_name))
                ),
                inline: true,
            },
            EmbedField {
                name: "Appearance".to_string(),
                value: format!(
                    "Color: {}\nFooter: {}",
                    text(
                        &cfg.embed_color,
                        &format!("#{:06X} (default)", self.default_embed_color)
                    ),
                    text(&truncate_summary(&cfg.embed_footer, 60), "Not set")
                ),
                inline: true,
            },
            EmbedField {
                name: "Onboarding".to_string(),
                value: format!(
                    "Channel: {}\nAutorole: {}\nMessage: {}",
                    ch(&cfg.welcome_channel_id),
                    role(&cfg.autorole_id),
                    text(&truncate_summary(&cfg.welcome_message, 120), "Not set")
                ),
                inline: false,
            },
        ];

        if let Some(lcfg) = log_cfg {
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
                    "Routing: `{}`\nPrimary Channel: {}",
                    lcfg.routing_mode, log_ch
                ),
                inline: false,
            });
        }

        if self.features().is_some() {
            fields.push(EmbedField {
                name: "Protection & Management".to_string(),
                value: "Security Filters, Anti-Nuke, Bypass, Escalation, Support Tickets, Snapshots, and Server Templates are ready to configure inside `/settings`.".to_string(),
                inline: false,
            });
        }

        let embed = Embed {
            title: format!("{} Setup Complete", self.bot_name),
            description: "Your server configuration has been saved. You can adjust any setting at any time using `/settings`.".to_string(),
            fields,
            ..Default::default()
        };

        let mut finish_buttons = vec![Component::Button {
            label: "Open /settings".to_string(),
            style: ButtonStyle::Primary,
            custom_id: format!("{SETTINGS_UI_PREFIX}nav:overview"),
            disabled: false,
            url: None,
        }];
        if self.features().is_some() {
            finish_buttons.push(Component::Button {
                label: "Security Panel".to_string(),
                style: ButtonStyle::Secondary,
                custom_id: format!("{SETTINGS_UI_PREFIX}nav:security"),
                disabled: false,
                url: None,
            });
            finish_buttons.push(Component::Button {
                label: "Server Templates".to_string(),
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

fn wizard_progress_bar(step: usize) -> String {
    let clamped = step.clamp(1, TOTAL_WIZARD_STEPS);
    let filled = "█".repeat(clamped * 2);
    let empty = "░".repeat((TOTAL_WIZARD_STEPS - clamped) * 2);
    format!("`[{filled}{empty}]` Step {clamped}/{TOTAL_WIZARD_STEPS}")
}

fn parse_wizard_step(raw: &str) -> usize {
    match raw.trim().parse::<usize>() {
        Ok(n) if (1..=TOTAL_WIZARD_STEPS).contains(&n) => n,
        _ => 1,
    }
}
