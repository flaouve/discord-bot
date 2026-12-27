use std::collections::HashMap;
use std::sync::{Arc, Mutex as StdMutex, OnceLock};

use crate::bot::client::{DiscordClient, DiscordError};
use crate::bot::embed::{apply_guild_theme, parse_hex_color, truncate_runes, DEFAULT_EMBED_COLOR};
use crate::bot::permissions::invoker_id;
use crate::bot::router::{has_permission, reply_ephemeral};
use crate::bot::types::{Embed, Interaction, InteractionResponseType, MessageSend, Permissions};
use crate::button_roles::ButtonRoleService;
use crate::escalation::EscalationService;
use crate::feedback::FeedbackService;
use crate::i18n::{pick, Locale};
use crate::security::SecurityService;
use crate::snapshot::{SnapshotService, TemplateService};
use crate::store::{
    ButtonRoleRepo, EscalationRepo, FunRepo, GuildRepo, GuildSettings, LogCategory, LogRepo,
    LogSettings, SecurityRepo, SnapshotRepo, TempVoiceRepo, TicketRepo,
};
use crate::tempvoice::TempVoiceService;
use crate::tickets::TicketService;

#[derive(Clone, Default)]
pub struct SetupFeatureDeps {
    pub security_repo: Option<Arc<SecurityRepo>>,
    pub security_svc: Option<Arc<SecurityService>>,
    pub escalation_repo: Option<Arc<EscalationRepo>>,
    pub escalation_svc: Option<Arc<EscalationService>>,
    pub tickets_repo: Option<Arc<TicketRepo>>,
    pub ticket_svc: Option<Arc<TicketService>>,
    pub snapshots_repo: Option<Arc<SnapshotRepo>>,
    pub snapshot_svc: Option<Arc<SnapshotService>>,
    pub template_svc: Option<Arc<TemplateService>>,
    pub feedback_svc: Option<Arc<FeedbackService>>,
    pub temp_voice_repo: Option<Arc<TempVoiceRepo>>,
    pub temp_voice_svc: Option<Arc<TempVoiceService>>,
    pub button_roles_repo: Option<Arc<ButtonRoleRepo>>,
    pub button_roles_svc: Option<Arc<ButtonRoleService>>,
    pub fun_repo: Option<Arc<FunRepo>>,
}

#[derive(Clone)]
pub struct SetupService {
    pub(crate) guilds: Arc<GuildRepo>,
    pub(crate) logs: Option<Arc<LogRepo>>,
    pub(crate) bot_name: String,
    pub(crate) default_embed_color: u32,
    guild_locks: Arc<StdMutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>>,
    features: Arc<OnceLock<SetupFeatureDeps>>,
}

impl SetupService {
    pub fn new(guilds: Arc<GuildRepo>, bot_name: impl Into<String>) -> Self {
        Self::new_with_logs(guilds, None, bot_name)
    }

    pub fn new_with_logs(
        guilds: Arc<GuildRepo>,
        logs: Option<Arc<LogRepo>>,
        bot_name: impl Into<String>,
    ) -> Self {
        Self::new_with_config(guilds, logs, bot_name, DEFAULT_EMBED_COLOR)
    }

    pub fn new_with_config(
        guilds: Arc<GuildRepo>,
        logs: Option<Arc<LogRepo>>,
        bot_name: impl Into<String>,
        default_embed_color: u32,
    ) -> Self {
        let mut name = bot_name.into();
        if name.is_empty() {
            name = "Kekse".to_string();
        }
        Self {
            guilds,
            logs,
            bot_name: name,
            default_embed_color,
            guild_locks: Arc::new(StdMutex::new(HashMap::new())),
            features: Arc::new(OnceLock::new()),
        }
    }

    pub fn attach_features(&self, deps: SetupFeatureDeps) {
        let _ = self.features.set(deps);
    }

    pub(crate) fn features(&self) -> Option<&SetupFeatureDeps> {
        self.features.get()
    }

    pub(crate) fn guild_lock(&self, guild_id: &str) -> Arc<tokio::sync::Mutex<()>> {
        let mut guard = self.guild_locks.lock().unwrap_or_else(|e| e.into_inner());
        if guard.len() > 1024 {
            guard.retain(|_, lock| Arc::strong_count(lock) > 1);
        }
        Arc::clone(
            guard
                .entry(guild_id.to_string())
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
        )
    }

    pub fn bot_name(&self) -> &str {
        &self.bot_name
    }

    /// Launches the interactive 4-step server setup wizard ephemerally.
    pub async fn setup(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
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
        self.respond_wizard_step(
            client,
            &interaction,
            1,
            InteractionResponseType::ChannelMessageWithSource,
        )
        .await;
    }

    /// Posts a custom announcement embed to the target (or current) channel.
    pub async fn send_announcement_embed(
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
                    "You do not have permission to send announcement embeds.",
                    "Duyuru gömüsü gönderme yetkiniz yok.",
                    "Du hast keine Berechtigung, Ankündigungs-Embeds zu senden.",
                ),
            )
            .await;
            return;
        }

        let Some(data) = interaction.application_command_data() else {
            return;
        };

        let title = data.get_string("title").unwrap_or("").trim().to_string();
        let desc = data
            .get_string("description")
            .unwrap_or("")
            .trim()
            .replace(r"\n", "\n");
        if title.is_empty() || desc.is_empty() {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Title and description are required.",
                    "Başlık ve açıklama gereklidir.",
                    "Titel und Beschreibung sind erforderlich.",
                ),
            )
            .await;
            return;
        }

        let target_ch = data
            .get_channel_id("channel")
            .or_else(|| data.get_string("channel"))
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| interaction.channel_id.clone());

        if !target_ch.is_empty() {
            match client.channel_guild_id(&target_ch).await {
                Err(DiscordError::NilSession) => {}
                Err(_) => {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Failed to verify target channel.",
                            "Hedef kanal doğrulanamadı.",
                            "Zielkanal konnte nicht überprüft werden.",
                        ),
                    )
                    .await;
                    return;
                }
                Ok(ch_guild) if !ch_guild.is_empty() && ch_guild != interaction.guild_id => {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Target channel must belong to this server.",
                            "Hedef kanal bu sunucuya ait olmalıdır.",
                            "Der Zielkanal muss zu diesem Server gehören.",
                        ),
                    )
                    .await;
                    return;
                }
                Ok(_) => {}
            }

            let need =
                Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES | Permissions::EMBED_LINKS;
            let uid = invoker_id(&interaction);
            if !uid.is_empty() {
                match client.user_channel_permissions(&uid, &target_ch).await {
                    Ok(perms) => {
                        if (perms & need) != need {
                            reply_ephemeral(
                                client.as_ref(),
                                &interaction,
                                pick(
                                    locale,
                                    "You do not have permission to send embeds in that channel.",
                                    "O kanalda gömü gönderme izniniz yok.",
                                    "Du hast keine Berechtigung, in diesem Kanal Embeds zu senden.",
                                ),
                            )
                            .await;
                            return;
                        }
                    }
                    Err(DiscordError::NilSession) => {}
                    Err(_) => {
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            pick(
                                locale,
                                "Failed to verify your permissions in that channel.",
                                "O kanaldaki izinleriniz doğrulanamadı.",
                                "Deine Berechtigungen in diesem Kanal konnten nicht geprüft werden.",
                            ),
                        )
                        .await;
                        return;
                    }
                }
            }
            let bot_id = client.bot_user_id();
            if !bot_id.is_empty() {
                match client.user_channel_permissions(&bot_id, &target_ch).await {
                    Ok(perms) => {
                        if (perms & need) != need {
                            reply_ephemeral(
                                client.as_ref(),
                                &interaction,
                                pick(
                                    locale,
                                    "I do not have permission to send embeds in that channel.",
                                    "O kanalda gömü gönderme iznim yok.",
                                    "Ich habe keine Berechtigung, in diesem Kanal Embeds zu senden.",
                                ),
                            )
                            .await;
                            return;
                        }
                    }
                    Err(DiscordError::NilSession) => {}
                    Err(_) => {
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            pick(
                                locale,
                                "Failed to verify bot permissions in that channel.",
                                "O kanaldaki bot izinleri doğrulanamadı.",
                                "Bot-Berechtigungen in diesem Kanal konnten nicht geprüft werden.",
                            ),
                        )
                        .await;
                        return;
                    }
                }
            }
        }

        let theme = self
            .guilds
            .get(&interaction.guild_id)
            .await
            .unwrap_or_default();

        let mut color_hex = theme.embed_color.clone();
        if let Some(override_color) = data.get_string("color") {
            if !override_color.trim().is_empty() {
                if let Err(err) = parse_hex_color(override_color, self.default_embed_color) {
                    reply_ephemeral(client.as_ref(), &interaction, &err.to_string()).await;
                    return;
                }
                color_hex = override_color.to_string();
            }
        }

        let mut footer = theme.embed_footer.clone();
        if let Some(override_footer) = data.get_string("footer") {
            footer = override_footer.trim().to_string();
        }

        let mut embed = Embed {
            title,
            description: desc,
            ..Default::default()
        };
        apply_guild_theme(&mut embed, &color_hex, &footer, self.default_embed_color);
        sanitize_embed_bounds(&mut embed);

        if client
            .channel_message_send_complex(
                &target_ch,
                MessageSend {
                    embeds: vec![embed],
                    suppress_mentions: true,
                    ..Default::default()
                },
            )
            .await
            .is_err()
        {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Failed to send announcement embed.",
                    "Duyuru gömüsü gönderilemedi.",
                    "Ankündigungs-Embed konnte nicht gesendet werden.",
                ),
            )
            .await;
            return;
        }

        let msg = match locale {
            Locale::En => format!("Announcement embed sent to <#{target_ch}>."),
            Locale::Tr => format!("Duyuru gömüsü <#{target_ch}> kanalına gönderildi."),
            Locale::De => format!("Ankündigungs-Embed an <#{target_ch}> gesendet."),
        };
        reply_ephemeral(client.as_ref(), &interaction, &msg).await;
    }

    pub(crate) async fn load_guild_settings_best_effort(&self, guild_id: &str) -> GuildSettings {
        self.guilds
            .get(guild_id)
            .await
            .unwrap_or_else(|_| GuildSettings {
                guild_id: guild_id.to_string(),
                ..Default::default()
            })
    }
}

pub fn truncate_summary(s: &str, max_chars: usize) -> String {
    truncate_runes(s, max_chars)
}

pub(crate) fn format_mode_label_localized(embed: bool, locale: Locale) -> &'static str {
    if embed {
        pick(locale, "Embed", "Gömü", "Embed")
    } else {
        pick(locale, "Plain Text", "Düz Metin", "Klartext")
    }
}

pub(crate) fn category_effective_enabled(settings: &LogSettings, cat: LogCategory) -> bool {
    if let Some(c) = settings.categories.get(&cat) {
        if let Some(enabled) = c.enabled {
            return enabled;
        }
    }
    cat.default_enabled()
}

pub const MAX_EMBED_TITLE_LEN: usize = 256;
pub const MAX_EMBED_DESC_LEN: usize = 4096;
pub const MAX_EMBED_FIELD_NAME: usize = 256;
pub const MAX_EMBED_FIELD_VAL: usize = 1024;
pub const MAX_EMBED_FOOTER_LEN: usize = 2048;
pub const MAX_EMBED_TOTAL_LEN: usize = 6000;

pub(crate) fn sanitize_embed_bounds(embed: &mut Embed) {
    crate::bot::embed::sanitize_embed_bounds_with_order(
        embed,
        crate::bot::embed::EmbedTrimOrder::DescriptionFirst,
    );
}
