use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tracing::warn;

mod panel;

pub use panel::{
    build_chooser_response, build_feedback_modal, build_owner_dm_embed, build_submission_embed,
};

use crate::bot::{
    defer_ephemeral, has_permission, reply_ephemeral, reply_or_edit, truncate_runes, CommandDef,
    DiscordClient, Interaction, Permissions, Router, DEFAULT_EMBED_COLOR,
};
use crate::i18n::{pick, tr_de_loc, Locale};
use crate::store::{FeedbackRepo, FeedbackTarget, GuildRepo, GuildSettings, NewFeedback};

pub const FEEDBACK_UI_PREFIX: &str = "feedback_ui:";
pub const FEEDBACK_MODAL_PREFIX: &str = "feedback_modal:";
pub const FEEDBACK_MGR_UI_PREFIX: &str = "feedback_mgr_ui:";

const MAX_SUBJECT_LEN: usize = 100;
const MAX_CONTENT_LEN: usize = 1500;
const FEEDBACK_COOLDOWN: Duration = Duration::from_secs(60);
const FEEDBACK_HOURLY_WINDOW: Duration = Duration::from_secs(3600);
const FEEDBACK_HOURLY_LIMIT: usize = 5;
const FEEDBACK_MAX_TRACKED_USERS: usize = 4096;

#[derive(Clone)]
pub struct FeedbackService {
    feedback: Arc<FeedbackRepo>,
    guilds: Arc<GuildRepo>,
    bot_name: String,
    bot_feedback_channel_id: String,
    bot_owner_id: String,
    default_embed_color: u32,
    rate_limiter: Arc<Mutex<HashMap<String, VecDeque<Instant>>>>,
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
            rate_limiter: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn check_and_record_rate_limit(&self, user_id: &str, now: Instant) -> Result<(), Duration> {
        let mut guard = self.rate_limiter.lock().unwrap_or_else(|e| e.into_inner());
        if guard.len() >= FEEDBACK_MAX_TRACKED_USERS {
            guard.retain(|_, q| {
                q.back()
                    .is_some_and(|t| now.saturating_duration_since(*t) < FEEDBACK_HOURLY_WINDOW)
            });
            // Enforce a hard cap even when all tracked entries are still within the active window.
            if guard.len() >= FEEDBACK_MAX_TRACKED_USERS && !guard.contains_key(user_id) {
                if let Some(oldest_key) = guard
                    .iter()
                    .min_by_key(|(_, q)| q.back().copied())
                    .map(|(k, _)| k.clone())
                {
                    guard.remove(&oldest_key);
                }
            }
        }
        let q = guard.entry(user_id.to_string()).or_default();
        while q
            .front()
            .is_some_and(|t| now.saturating_duration_since(*t) >= FEEDBACK_HOURLY_WINDOW)
        {
            q.pop_front();
        }
        if let Some(last) = q.back() {
            let elapsed = now.saturating_duration_since(*last);
            if elapsed < FEEDBACK_COOLDOWN {
                return Err(FEEDBACK_COOLDOWN - elapsed);
            }
        }
        if q.len() >= FEEDBACK_HOURLY_LIMIT {
            let oldest = q.front().copied().unwrap_or(now);
            let elapsed = now.saturating_duration_since(oldest);
            return Err(FEEDBACK_HOURLY_WINDOW.saturating_sub(elapsed));
        }
        q.push_back(now);
        Ok(())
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
        let locale = Locale::from_interaction(&interaction);
        let in_guild = !interaction.guild_id.is_empty();
        let theme = if in_guild {
            self.guilds
                .get(&interaction.guild_id)
                .await
                .unwrap_or_default()
        } else {
            GuildSettings::default()
        };

        let mut resp =
            build_chooser_response(&self.bot_name, in_guild, &theme, self.default_embed_color);
        if locale == Locale::Tr {
            localize_chooser_response_tr(&mut resp, &self.bot_name, in_guild);
        } else if locale == Locale::De {
            localize_chooser_response_de(&mut resp, &self.bot_name, in_guild);
        }
        let _ = client.interaction_respond(&interaction, resp).await;
    }

    pub async fn handle_component(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        let locale = Locale::from_interaction(&interaction);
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
                        pick(
                            locale,
                            "Server feedback requires a server. Run `/feedback` inside a server to send server feedback.",
                            "Sunucu geri bildirimi için bir sunucu gereklidir. Sunucu geri bildirimi göndermek için bir sunucunun içinde `/feedback` komutunu çalıştırın.",
                            "Server-Feedback erfordert einen Server. Führe `/feedback` in einem Server aus, um Server-Feedback zu senden.",
                        ),
                    )
                    .await;
                    return;
                }
                let mut resp = build_feedback_modal(FeedbackTarget::Server);
                if locale == Locale::Tr {
                    localize_feedback_modal_tr(&mut resp, FeedbackTarget::Server);
                } else if locale == Locale::De {
                    localize_feedback_modal_de(&mut resp, FeedbackTarget::Server);
                }
                let _ = client.interaction_respond(&interaction, resp).await;
            }
            "choose:bot" => {
                let mut resp = build_feedback_modal(FeedbackTarget::Bot);
                if locale == Locale::Tr {
                    localize_feedback_modal_tr(&mut resp, FeedbackTarget::Bot);
                } else if locale == Locale::De {
                    localize_feedback_modal_de(&mut resp, FeedbackTarget::Bot);
                }
                let _ = client.interaction_respond(&interaction, resp).await;
            }
            _ => {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Unknown feedback action.",
                        "Bilinmeyen geri bildirim işlemi.",
                        "Unbekannte Feedback-Aktion.",
                    ),
                )
                .await;
            }
        }
    }

    pub async fn handle_modal(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        let locale = Locale::from_interaction(&interaction);
        let Some(data) = interaction.modal_submit_data() else {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Invalid feedback submission.",
                    "Geçersiz geri bildirim gönderimi.",
                    "Ungültige Feedback-Übermittlung.",
                ),
            )
            .await;
            return;
        };
        let Some(target_key) = data
            .custom_id
            .strip_prefix(&format!("{FEEDBACK_MODAL_PREFIX}submit:"))
        else {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Unknown feedback form.",
                    "Bilinmeyen geri bildirim formu.",
                    "Unbekanntes Feedback-Formular.",
                ),
            )
            .await;
            return;
        };
        let Some(target) = FeedbackTarget::parse(target_key) else {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Unknown feedback target.",
                    "Bilinmeyen geri bildirim hedefi.",
                    "Unbekanntes Feedback-Ziel.",
                ),
            )
            .await;
            return;
        };

        if target == FeedbackTarget::Server && interaction.guild_id.is_empty() {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Server feedback requires a server.",
                    "Sunucu geri bildirimi için bir sunucu gereklidir.",
                    "Server-Feedback erfordert einen Server.",
                ),
            )
            .await;
            return;
        }

        let raw_content = data.get_value("message").unwrap_or("").trim();
        if raw_content.is_empty() {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Feedback message cannot be empty.",
                    "Geri bildirim mesajı boş olamaz.",
                    "Die Feedback-Nachricht darf nicht leer sein.",
                ),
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

        if !user_id.is_empty() {
            if let Err(wait) = self.check_and_record_rate_limit(&user_id, Instant::now()) {
                let secs = wait.as_secs().max(1);
                let msg = match locale {
                    Locale::En => format!("Please wait {secs}s before submitting more feedback."),
                    Locale::Tr => {
                        format!("Yeni geri bildirim göndermeden önce lütfen {secs} sn bekleyin.")
                    }
                    Locale::De => {
                        format!("Bitte warte {secs} Sek., bevor du weiteres Feedback sendest.")
                    }
                };
                reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                return;
            }
        }

        let deferred = defer_ephemeral(&client, &interaction).await;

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
                warn!(guild_id = %interaction.guild_id, error = %err, "failed to save feedback");
                reply_or_edit(
                    &client,
                    &interaction,
                    deferred,
                    pick(
                        locale,
                        "Failed to save feedback. Please try again later.",
                        "Geri bildirim kaydedilemedi. Lütfen daha sonra tekrar deneyin.",
                        "Feedback konnte nicht gespeichert werden. Bitte versuche es später erneut.",
                    ),
                )
                .await;
                return;
            }
        };

        let (guild_theme, guild_lookup_failed) = if !interaction.guild_id.is_empty() {
            match self.guilds.get(&interaction.guild_id).await {
                Ok(s) => (s, false),
                Err(err) => {
                    warn!(guild_id = %interaction.guild_id, error = %err, "failed to load guild settings for feedback delivery");
                    (GuildSettings::default(), true)
                }
            }
        } else {
            (GuildSettings::default(), false)
        };

        match target {
            FeedbackTarget::Server => {
                if guild_lookup_failed {
                    let msg = match locale {
                        Locale::En => format!(
                            "Thank you for your feedback! Feedback #{} has been saved, but server settings could not be loaded for channel delivery.",
                            record.id
                        ),
                        Locale::Tr => format!(
                            "Geri bildiriminiz için teşekkürler! #{} numaralı geri bildirim kaydedildi, ancak kanal iletimi için sunucu ayarları yüklenemedi.",
                            record.id
                        ),
                        Locale::De => format!(
                            "Danke für dein Feedback! Feedback #{} wurde gespeichert, aber die Servereinstellungen konnten für die Kanalzustellung nicht geladen werden.",
                            record.id
                        ),
                    };
                    reply_or_edit(&client, &interaction, deferred, &msg).await;
                    return;
                }
                let channel_id = guild_theme.feedback_channel_id.trim();
                if channel_id.is_empty() {
                    let msg = match locale {
                        Locale::En => format!(
                            "Thank you for your feedback! Feedback #{} has been saved. No feedback channel is configured yet.",
                            record.id
                        ),
                        Locale::Tr => format!(
                            "Geri bildiriminiz için teşekkürler! #{} numaralı geri bildirim kaydedildi. Henüz bir geri bildirim kanalı ayarlanmadı.",
                            record.id
                        ),
                        Locale::De => format!(
                            "Danke für dein Feedback! Feedback #{} wurde gespeichert. Es ist noch kein Feedback-Kanal konfiguriert.",
                            record.id
                        ),
                    };
                    reply_or_edit(&client, &interaction, deferred, &msg).await;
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
                        let msg = match locale {
                            Locale::En => format!(
                                "Thank you for your feedback! Feedback #{} has been sent to <#{channel_id}>.",
                                record.id
                            ),
                            Locale::Tr => format!(
                                "Geri bildiriminiz için teşekkürler! #{} numaralı geri bildirim <#{channel_id}> kanalına gönderildi.",
                                record.id
                            ),
                            Locale::De => format!(
                                "Danke für dein Feedback! Feedback #{} wurde an <#{channel_id}> gesendet.",
                                record.id
                            ),
                        };
                        reply_or_edit(&client, &interaction, deferred, &msg).await;
                    }
                    Err(err) => {
                        warn!(
                            feedback_id = record.id,
                            guild_id = %interaction.guild_id,
                            channel_id,
                            error = %err,
                            "failed to deliver server feedback embed"
                        );
                        let msg = match locale {
                            Locale::En => format!(
                                "Thank you for your feedback! Feedback #{} has been saved, but delivery to <#{channel_id}> failed.",
                                record.id
                            ),
                            Locale::Tr => format!(
                                "Geri bildiriminiz için teşekkürler! #{} numaralı geri bildirim kaydedildi, ancak <#{channel_id}> kanalına iletilemedi.",
                                record.id
                            ),
                            Locale::De => format!(
                                "Danke für dein Feedback! Feedback #{} wurde gespeichert, aber die Zustellung an <#{channel_id}> ist fehlgeschlagen.",
                                record.id
                            ),
                        };
                        reply_or_edit(&client, &interaction, deferred, &msg).await;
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
                    match locale {
                        Locale::En => format!(
                            "Thank you for your feedback! Feedback #{} has been sent to the {} team.",
                            record.id, self.bot_name
                        ),
                        Locale::Tr => format!(
                            "Geri bildiriminiz için teşekkürler! #{} numaralı geri bildirim {} ekibine gönderildi.",
                            record.id, self.bot_name
                        ),
                        Locale::De => format!(
                            "Danke für dein Feedback! Feedback #{} wurde an das {}-Team gesendet.",
                            record.id, self.bot_name
                        ),
                    }
                } else {
                    match locale {
                        Locale::En => format!(
                            "Thank you for your feedback! Feedback #{} has been saved.",
                            record.id
                        ),
                        Locale::Tr => format!(
                            "Geri bildiriminiz için teşekkürler! #{} numaralı geri bildirim kaydedildi.",
                            record.id
                        ),
                        Locale::De => format!(
                            "Danke für dein Feedback! Feedback #{} wurde gespeichert.",
                            record.id
                        ),
                    }
                };
                reply_or_edit(&client, &interaction, deferred, &reply).await;
            }
        }
    }

    pub async fn handle_mgr_component(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        let locale = Locale::from_interaction(&interaction);
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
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
                if !crate::bot::permissions::is_valid_snowflake(channel_id) {
                    self.open_manage_panel(
                        client.as_ref(),
                        &interaction,
                        true,
                        "Invalid feedback channel ID.",
                    )
                    .await;
                    return;
                }
                match client.channel_guild_id(channel_id).await {
                    Ok(owner_guild) if owner_guild == interaction.guild_id => {}
                    Ok(_) => {
                        self.open_manage_panel(
                            client.as_ref(),
                            &interaction,
                            true,
                            "Selected channel does not belong to this server.",
                        )
                        .await;
                        return;
                    }
                    Err(crate::bot::DiscordError::NilSession) => {}
                    Err(err) => {
                        warn!(
                            guild_id = %interaction.guild_id,
                            channel_id = %channel_id,
                            error = %err,
                            "failed to verify feedback channel ownership"
                        );
                        self.open_manage_panel(
                            client.as_ref(),
                            &interaction,
                            true,
                            "Could not verify the selected channel belongs to this server.",
                        )
                        .await;
                        return;
                    }
                }
                self.update_feedback_channel(
                    client.as_ref(),
                    &interaction,
                    Some(channel_id.clone()),
                )
                .await;
            }
            "clear_ch" => {
                self.update_feedback_channel(client.as_ref(), &interaction, None)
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

    async fn update_feedback_channel(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        new_channel_id: Option<String>,
    ) {
        let mut settings = match self.guilds.get(&interaction.guild_id).await {
            Ok(s) => s,
            Err(err) => {
                warn!(guild_id = %interaction.guild_id, error = %err, "failed to load guild settings");
                self.open_manage_panel(
                    client,
                    interaction,
                    true,
                    "Failed to load server settings. No changes were made.",
                )
                .await;
                return;
            }
        };
        let notice = match new_channel_id {
            Some(ch) => {
                let msg = format!("Set feedback channel to <#{ch}>.");
                settings.feedback_channel_id = ch;
                msg
            }
            None => {
                settings.feedback_channel_id.clear();
                "Cleared feedback channel.".to_string()
            }
        };
        if let Err(err) = self.guilds.upsert(settings).await {
            warn!(guild_id = %interaction.guild_id, error = %err, "failed to save feedback channel");
            self.open_manage_panel(
                client,
                interaction,
                true,
                "Failed to save feedback channel. Please try again later.",
            )
            .await;
            return;
        }
        self.open_manage_panel(client, interaction, true, &notice)
            .await;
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
            description_localizations: tr_de_loc(
                "Bu sunucu veya bot hakkında geri bildirim gönder",
                "Feedback zu diesem Server oder dem Bot senden",
            ),
            ..Default::default()
        },
        0,
        move |client, interaction| {
            let svc = cmd_svc.clone();
            Box::pin(async move { svc.handle_feedback_cmd(client, interaction).await })
        },
    );

    let ui_svc = svc.clone();
    router.register_component_with_perm(
        FEEDBACK_UI_PREFIX,
        0,
        false,
        move |client, interaction| {
            let svc = ui_svc.clone();
            Box::pin(async move { svc.handle_component(client, interaction).await })
        },
    );

    let modal_svc = svc.clone();
    router.register_modal_with_perm(
        FEEDBACK_MODAL_PREFIX,
        0,
        false,
        move |client, interaction| {
            let svc = modal_svc.clone();
            Box::pin(async move { svc.handle_modal(client, interaction).await })
        },
    );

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

fn localize_chooser_response_tr(
    resp: &mut crate::bot::InteractionResponse,
    bot_name: &str,
    in_guild: bool,
) {
    let Some(data) = resp.data.as_mut() else {
        return;
    };
    if let Some(embed) = data.embeds.first_mut() {
        embed.title = "Geri Bildirim Gönder".to_string();
        let mut description = if in_guild {
            format!(
                "Geri bildiriminizin bu **sunucu** için mi yoksa **{bot_name}** (bot) için mi olduğunu seçin."
            )
        } else {
            format!(
                "Doğrudan mesajlar yalnızca bot geri bildirimini destekler. **{bot_name}** hakkında geri bildirim göndermek için aşağıdaki **Bot Geri Bildirimi** düğmesine tıklayın."
            )
        };
        if !in_guild {
            description
                .push_str("\n\nSunucu geri bildirimi yalnızca bir sunucu içinde kullanılabilir.");
        }
        embed.description = description;
    }
    for row in &mut data.components {
        for comp in &mut row.components {
            if let crate::bot::Component::Button {
                custom_id, label, ..
            } = comp
            {
                if custom_id.ends_with("choose:server") {
                    *label = "Sunucu Geri Bildirimi".to_string();
                } else if custom_id.ends_with("choose:bot") {
                    *label = "Bot Geri Bildirimi".to_string();
                }
            }
        }
    }
}

fn localize_feedback_modal_tr(resp: &mut crate::bot::InteractionResponse, target: FeedbackTarget) {
    let Some(data) = resp.data.as_mut() else {
        return;
    };
    let (title, message_placeholder) = match target {
        FeedbackTarget::Server => (
            "Sunucu Geri Bildirimi",
            "Bu sunucu için önerinizi, sorununuzu veya yorumunuzu paylaşın...",
        ),
        FeedbackTarget::Bot => (
            "Bot Geri Bildirimi",
            "Bot hakkında bir hata raporu, özellik fikri veya yorum paylaşın...",
        ),
    };
    data.title = title.to_string();
    for row in &mut data.components {
        for comp in &mut row.components {
            if let crate::bot::Component::TextInput {
                custom_id,
                label,
                placeholder,
                ..
            } = comp
            {
                if custom_id == "subject" {
                    *label = "Konu (isteğe bağlı)".to_string();
                    *placeholder = "Kısa özet".to_string();
                } else if custom_id == "message" {
                    *label = "Geri Bildirim".to_string();
                    *placeholder = message_placeholder.to_string();
                }
            }
        }
    }
}

fn localize_chooser_response_de(
    resp: &mut crate::bot::InteractionResponse,
    bot_name: &str,
    in_guild: bool,
) {
    let Some(data) = resp.data.as_mut() else {
        return;
    };
    if let Some(embed) = data.embeds.first_mut() {
        embed.title = "Feedback senden".to_string();
        let mut description = if in_guild {
            format!(
                "Wähle aus, ob dein Feedback für diesen **Server** oder für **{bot_name}** (den Bot) bestimmt ist."
            )
        } else {
            format!(
                "Direktnachrichten unterstützen nur Bot-Feedback. Klicke unten auf **Bot-Feedback**, um Feedback zu **{bot_name}** zu senden."
            )
        };
        if !in_guild {
            description.push_str("\n\nServer-Feedback ist nur innerhalb eines Servers verfügbar.");
        }
        embed.description = description;
    }
    for row in &mut data.components {
        for comp in &mut row.components {
            if let crate::bot::Component::Button {
                custom_id, label, ..
            } = comp
            {
                if custom_id.ends_with("choose:server") {
                    *label = "Server-Feedback".to_string();
                } else if custom_id.ends_with("choose:bot") {
                    *label = "Bot-Feedback".to_string();
                }
            }
        }
    }
}

fn localize_feedback_modal_de(resp: &mut crate::bot::InteractionResponse, target: FeedbackTarget) {
    let Some(data) = resp.data.as_mut() else {
        return;
    };
    let (title, message_placeholder) = match target {
        FeedbackTarget::Server => (
            "Server-Feedback",
            "Teile einen Vorschlag, ein Problem oder einen Kommentar für diesen Server...",
        ),
        FeedbackTarget::Bot => (
            "Bot-Feedback",
            "Teile einen Fehlerbericht, eine Funktionsidee oder einen Kommentar zum Bot...",
        ),
    };
    data.title = title.to_string();
    for row in &mut data.components {
        for comp in &mut row.components {
            if let crate::bot::Component::TextInput {
                custom_id,
                label,
                placeholder,
                ..
            } = comp
            {
                if custom_id == "subject" {
                    *label = "Betreff (optional)".to_string();
                    *placeholder = "Kurze Zusammenfassung".to_string();
                } else if custom_id == "message" {
                    *label = "Feedback".to_string();
                    *placeholder = message_placeholder.to_string();
                }
            }
        }
    }
}
