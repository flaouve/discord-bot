use std::sync::Arc;

use tracing::warn;

mod panel;

pub use panel::{
    build_chooser_response, build_feedback_modal, build_owner_dm_embed, build_submission_embed,
};

use crate::bot::{
    has_permission, reply_ephemeral, truncate_runes, CommandDef, DiscordClient, Interaction,
    Permissions, Router, DEFAULT_EMBED_COLOR,
};
use crate::store::{FeedbackRepo, FeedbackTarget, GuildRepo, GuildSettings, NewFeedback};

pub const FEEDBACK_UI_PREFIX: &str = "feedback_ui:";
pub const FEEDBACK_MODAL_PREFIX: &str = "feedback_modal:";
pub const FEEDBACK_MGR_UI_PREFIX: &str = "feedback_mgr_ui:";

const MAX_SUBJECT_LEN: usize = 100;
const MAX_CONTENT_LEN: usize = 1500;

#[derive(Clone)]
pub struct FeedbackService {
    feedback: Arc<FeedbackRepo>,
    guilds: Arc<GuildRepo>,
    bot_name: String,
    bot_feedback_channel_id: String,
    bot_owner_id: String,
    default_embed_color: u32,
}

impl FeedbackService {
    pub fn new(feedback: Arc<FeedbackRepo>, guilds: Arc<GuildRepo>, bot_name: &str) -> Self {
        Self::new_with_config(feedback, guilds, bot_name, "", DEFAULT_EMBED_COLOR)
    }

    pub fn new_with_config(
        feedback: Arc<FeedbackRepo>,
        guilds: Arc<GuildRepo>,
        bot_name: impl Into<String>,
        bot_feedback_channel_id: impl Into<String>,
        default_embed_color: u32,
    ) -> Self {
        let name = bot_name.into();
        let trimmed_name = name.trim();
        Self {
            feedback,
            guilds,
            bot_name: if trimmed_name.is_empty() {
                "Bot".to_string()
            } else {
                trimmed_name.to_string()
            },
            bot_feedback_channel_id: bot_feedback_channel_id.into().trim().to_string(),
            bot_owner_id: String::new(),
            default_embed_color,
        }
    }

    pub fn with_bot_owner_id(mut self, bot_owner_id: impl Into<String>) -> Self {
        self.bot_owner_id = bot_owner_id.into().trim().to_string();
        self
    }

    pub async fn handle_feedback_cmd(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        let in_guild = !interaction.guild_id.is_empty();
        let theme = if in_guild {
            self.guilds
                .get(&interaction.guild_id)
                .await
                .unwrap_or_default()
        } else {
            GuildSettings::default()
        };

        let resp = build_chooser_response(&self.bot_name, in_guild, &theme, self.default_embed_color);
        let _ = client.interaction_respond(&interaction, resp).await;
    }

    pub async fn handle_component(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        let Some(data) = interaction.message_component_data() else {
            return;
        };
        let Some(action) = data.custom_id.strip_prefix(FEEDBACK_UI_PREFIX) else {
            return;
        };

        match action {
            "choose:server" => {
                if interaction.guild_id.is_empty() {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        "Server feedback requires a server. Run `/feedback` inside a server to send server feedback.",
                    )
                    .await;
                    return;
                }
                let resp = build_feedback_modal(FeedbackTarget::Server);
                let _ = client.interaction_respond(&interaction, resp).await;
            }
            "choose:bot" => {
                let resp = build_feedback_modal(FeedbackTarget::Bot);
                let _ = client.interaction_respond(&interaction, resp).await;
            }
            _ => {
                reply_ephemeral(client.as_ref(), &interaction, "Unknown feedback action.").await;
            }
        }
    }

    pub async fn handle_modal(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        let Some(data) = interaction.modal_submit_data() else {
            reply_ephemeral(client.as_ref(), &interaction, "Invalid feedback submission.").await;
            return;
        };
        let Some(target_key) = data.custom_id.strip_prefix(&format!("{FEEDBACK_MODAL_PREFIX}submit:")) else {
            reply_ephemeral(client.as_ref(), &interaction, "Unknown feedback form.").await;
            return;
        };
        let Some(target) = FeedbackTarget::parse(target_key) else {
            reply_ephemeral(client.as_ref(), &interaction, "Unknown feedback target.").await;
            return;
        };

        if target == FeedbackTarget::Server && interaction.guild_id.is_empty() {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "Server feedback requires a server.",
            )
            .await;
            return;
        }

        let raw_content = data.get_value("message").unwrap_or("").trim();
        if raw_content.is_empty() {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "Feedback message cannot be empty.",
            )
            .await;
            return;
        }

        let subject = truncate_runes(
            data.get_value("subject").unwrap_or("").trim(),
            MAX_SUBJECT_LEN,
        );
        let content = truncate_runes(raw_content, MAX_CONTENT_LEN);

        let user = interaction
            .member
            .as_ref()
            .and_then(|m| m.user.as_ref())
            .or(interaction.user.as_ref());
        let user_id = user.map(|u| u.id.clone()).unwrap_or_default();
        let username = user.map(|u| u.username.clone()).unwrap_or_default();

        let record = match self
            .feedback
            .create(NewFeedback {
                target,
                guild_id: interaction.guild_id.clone(),
                user_id,
                username,
                subject,
                content,
            })
            .await
        {
            Ok(rec) => rec,
            Err(err) => {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    &format!("Failed to save feedback: {err}"),
                )
                .await;
                return;
            }
        };

        let guild_theme = if !interaction.guild_id.is_empty() {
            self.guilds
                .get(&interaction.guild_id)
                .await
                .unwrap_or_default()
        } else {
            GuildSettings::default()
        };

        match target {
            FeedbackTarget::Server => {
                let channel_id = guild_theme.feedback_channel_id.trim();
                if channel_id.is_empty() {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        &format!(
                            "Thank you for your feedback! Feedback #{} has been saved. No feedback channel is configured yet.",
                            record.id
                        ),
                    )
                    .await;
                    return;
                }

                let embed = build_submission_embed(
                    &record,
                    &self.bot_name,
                    &guild_theme,
                    self.default_embed_color,
                );
                match client.channel_message_send_embed(channel_id, embed).await {
                    Ok(()) => {
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            &format!(
                                "Thank you for your feedback! Feedback #{} has been sent to <#{channel_id}>.",
                                record.id
                            ),
                        )
                        .await;
                    }
                    Err(err) => {
                        warn!(
                            feedback_id = record.id,
                            guild_id = %interaction.guild_id,
                            channel_id,
                            error = %err,
                            "failed to deliver server feedback embed"
                        );
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            &format!(
                                "Thank you for your feedback! Feedback #{} has been saved, but delivery to <#{channel_id}> failed.",
                                record.id
                            ),
                        )
                        .await;
                    }
                }
            }
            FeedbackTarget::Bot => {
                let mut delivered = false;

                let resolved_owner_id = if !self.bot_owner_id.is_empty() {
                    Some(self.bot_owner_id.clone())
                } else {
                    match client.bot_owner_id().await {
                        Ok(id) => id.filter(|s| !s.trim().is_empty()),
                        Err(err) => {
                            warn!(
                                feedback_id = record.id,
                                error = %err,
                                "failed to resolve bot owner id for feedback DM"
                            );
                            None
                        }
                    }
                };

                if let Some(owner_id) = resolved_owner_id {
                    let guild_name = if record.guild_id.is_empty() {
                        String::new()
                    } else {
                        client.guild_name(&record.guild_id)
                    };
                    let dm_embed = build_owner_dm_embed(
                        &record,
                        &self.bot_name,
                        &guild_name,
                        self.default_embed_color,
                    );
                    match client.user_dm_send_embed(&owner_id, dm_embed).await {
                        Ok(()) => delivered = true,
                        Err(err) => {
                            warn!(
                                feedback_id = record.id,
                                owner_id,
                                error = %err,
                                "failed to DM bot owner for feedback"
                            );
                        }
                    }
                }

                let channel_id = self.bot_feedback_channel_id.as_str();
                if !channel_id.is_empty() {
                    let embed = build_submission_embed(
                        &record,
                        &self.bot_name,
                        &guild_theme,
                        self.default_embed_color,
                    );
                    match client.channel_message_send_embed(channel_id, embed).await {
                        Ok(()) => delivered = true,
                        Err(err) => {
                            warn!(
                                feedback_id = record.id,
                                channel_id,
                                error = %err,
                                "failed to deliver bot feedback embed"
                            );
                        }
                    }
                }

                let reply = if delivered {
                    format!(
                        "Thank you for your feedback! Feedback #{} has been sent to the {} team.",
                        record.id, self.bot_name
                    )
                } else {
                    format!(
                        "Thank you for your feedback! Feedback #{} has been saved.",
                        record.id
                    )
                };
                reply_ephemeral(client.as_ref(), &interaction, &reply).await;
            }
        }
    }

    pub async fn handle_mgr_component(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "You need Manage Server permission to manage feedback.",
            )
            .await;
            return;
        }

        let Some(data) = interaction.message_component_data() else {
            return;
        };
        let Some(action) = data.custom_id.strip_prefix(FEEDBACK_MGR_UI_PREFIX) else {
            return;
        };

        match action {
            "refresh" => {
                self.open_manage_panel(client.as_ref(), &interaction, true, "")
                    .await;
            }
            "set_ch" => {
                let Some(channel_id) = data.values.first() else {
                    self.open_manage_panel(
                        client.as_ref(),
                        &interaction,
                        true,
                        "Please select a channel.",
                    )
                    .await;
                    return;
                };
                let mut settings = self
                    .guilds
                    .get(&interaction.guild_id)
                    .await
                    .unwrap_or_else(|_| GuildSettings {
                        guild_id: interaction.guild_id.clone(),
                        ..Default::default()
                    });
                settings.feedback_channel_id = channel_id.clone();
                if let Err(err) = self.guilds.upsert(settings).await {
                    self.open_manage_panel(
                        client.as_ref(),
                        &interaction,
                        true,
                        &format!("Failed to save feedback channel: {err}"),
                    )
                    .await;
                    return;
                }
                self.open_manage_panel(
                    client.as_ref(),
                    &interaction,
                    true,
                    &format!("Set feedback channel to <#{channel_id}>."),
                )
                .await;
            }
            "clear_ch" => {
                let mut settings = self
                    .guilds
                    .get(&interaction.guild_id)
                    .await
                    .unwrap_or_else(|_| GuildSettings {
                        guild_id: interaction.guild_id.clone(),
                        ..Default::default()
                    });
                settings.feedback_channel_id.clear();
                if let Err(err) = self.guilds.upsert(settings).await {
                    self.open_manage_panel(
                        client.as_ref(),
                        &interaction,
                        true,
                        &format!("Failed to clear feedback channel: {err}"),
                    )
                    .await;
                    return;
                }
                self.open_manage_panel(
                    client.as_ref(),
                    &interaction,
                    true,
                    "Cleared feedback channel.",
                )
                .await;
            }
            _ => {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    "Unknown feedback manager action.",
                )
                .await;
            }
        }
    }
}

pub fn register(
    router: &Router,
    feedback: Arc<FeedbackRepo>,
    guilds: Arc<GuildRepo>,
    bot_name: &str,
) -> Arc<FeedbackService> {
    register_with_config(router, feedback, guilds, bot_name, "", DEFAULT_EMBED_COLOR)
}

pub fn register_with_config(
    router: &Router,
    feedback: Arc<FeedbackRepo>,
    guilds: Arc<GuildRepo>,
    bot_name: impl Into<String>,
    bot_feedback_channel_id: impl Into<String>,
    default_embed_color: u32,
) -> Arc<FeedbackService> {
    let svc = Arc::new(FeedbackService::new_with_config(
        feedback,
        guilds,
        bot_name,
        bot_feedback_channel_id,
        default_embed_color,
    ));
    register_service(router, svc)
}

pub fn register_service(router: &Router, svc: Arc<FeedbackService>) -> Arc<FeedbackService> {

    let cmd_svc = svc.clone();
    router.register_command(
        CommandDef {
            name: "feedback".to_string(),
            description: "Send feedback for this server or the bot".to_string(),
            ..Default::default()
        },
        0,
        move |client, interaction| {
            let svc = cmd_svc.clone();
            Box::pin(async move { svc.handle_feedback_cmd(client, interaction).await })
        },
    );

    let ui_svc = svc.clone();
    router.register_component_with_perm(FEEDBACK_UI_PREFIX, 0, false, move |client, interaction| {
        let svc = ui_svc.clone();
        Box::pin(async move { svc.handle_component(client, interaction).await })
    });

    let modal_svc = svc.clone();
    router.register_modal_with_perm(FEEDBACK_MODAL_PREFIX, 0, false, move |client, interaction| {
        let svc = modal_svc.clone();
        Box::pin(async move { svc.handle_modal(client, interaction).await })
    });

    let mgr_svc = svc.clone();
    router.register_component_with_perm(
        FEEDBACK_MGR_UI_PREFIX,
        Permissions::MANAGE_GUILD,
        true,
        move |client, interaction| {
            let svc = mgr_svc.clone();
            Box::pin(async move { svc.handle_mgr_component(client, interaction).await })
        },
    );

    svc
}
