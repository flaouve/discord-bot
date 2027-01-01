use std::sync::Arc;

use tracing::error;

use crate::bot::client::DiscordClient;
use crate::bot::embed::{sanitize_embed_bounds, status_badge};
use crate::bot::router::{has_permission, reply_ephemeral, Router};
use crate::bot::types::{
    ActionRow, ButtonStyle, ChannelType, CommandDef, CommandKind, CommandOptionDef,
    CommandOptionType, Component, Embed, EmbedField, EmbedFooter, Interaction,
    InteractionContextType, InteractionResponse, InteractionResponseData, InteractionResponseType,
    MessageSend, Permissions, TextInputStyle, EPHEMERAL_FLAG,
};
use crate::fun::helpers;
use crate::i18n::{pick, tr_de_loc, Locale};
use crate::store::fun_repo::{ConfessionRecord, ConfessionSettings};
use crate::store::FunRepo;

pub const CONFESS_MODAL_PREFIX: &str = "fun_confess_modal:";
pub const CONFESS_MOD_PREFIX: &str = "fun_confess_mod:";
pub const CONFESS_PUB_PREFIX: &str = "fun_confess_pub:";
pub const CONFESS_REPLY_MODAL_PREFIX: &str = "fun_confess_reply:";

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const CONFESS_EMBED_COLOR: u32 = 0x7B61FF;
const MAX_CONFESS_LEN: usize = 1000;
const CONFESS_COOLDOWN: Duration = Duration::from_secs(15);
const CONFESS_HOURLY_WINDOW: Duration = Duration::from_secs(3600);
const CONFESS_HOURLY_LIMIT: usize = 10;
const CONFESS_MAX_TRACKED_USERS: usize = 4096;

pub struct ConfessService {
    fun_repo: Arc<FunRepo>,
    default_embed_color: u32,
    rate_limiter: Arc<Mutex<HashMap<String, VecDeque<Instant>>>>,
}

impl ConfessService {
    pub fn new(fun_repo: Arc<FunRepo>, default_embed_color: u32) -> Self {
        Self {
            fun_repo,
            default_embed_color,
            rate_limiter: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn check_rate_limit(&self, user_id: &str, now: Instant) -> Result<(), Duration> {
        let mut guard = self.rate_limiter.lock().unwrap_or_else(|e| e.into_inner());
        if guard.len() >= CONFESS_MAX_TRACKED_USERS {
            guard.retain(|_, q| {
                q.back()
                    .is_some_and(|t| now.saturating_duration_since(*t) < CONFESS_HOURLY_WINDOW)
            });
            // Enforce a hard cap even when all tracked entries are still within the active window.
            if guard.len() >= CONFESS_MAX_TRACKED_USERS && !guard.contains_key(user_id) {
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
            .is_some_and(|t| now.saturating_duration_since(*t) >= CONFESS_HOURLY_WINDOW)
        {
            q.pop_front();
        }
        if let Some(last) = q.back() {
            let elapsed = now.saturating_duration_since(*last);
            if elapsed < CONFESS_COOLDOWN {
                return Err(CONFESS_COOLDOWN - elapsed);
            }
        }
        if q.len() >= CONFESS_HOURLY_LIMIT {
            let oldest = q.front().copied().unwrap_or(now);
            let elapsed = now.saturating_duration_since(oldest);
            return Err(CONFESS_HOURLY_WINDOW.saturating_sub(elapsed));
        }
        q.push_back(now);
        Ok(())
    }

    async fn handle_confess(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        let locale = Locale::from_interaction(&interaction);
        if !is_guild_context(&interaction) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Anonymous confessions can only be submitted inside a server.",
                    "Anonim itiraflar yalnızca bir sunucu içinde gönderilebilir.",
                    "Anonyme Geständnisse können nur auf einem Server eingereicht werden.",
                ),
            )
            .await;
            return;
        }

        let resp = InteractionResponse {
            kind: InteractionResponseType::Modal,
            data: Some(InteractionResponseData {
                custom_id: format!("{CONFESS_MODAL_PREFIX}submit"),
                title: pick(
                    locale,
                    "Anonymous Confession",
                    "Anonim İtiraf",
                    "Anonymes Geständnis",
                )
                .to_string(),
                components: vec![ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "content".to_string(),
                        label: pick(locale, "Your confession", "İtirafın", "Dein Geständnis")
                            .to_string(),
                        style: TextInputStyle::Paragraph,
                        placeholder: pick(
                            locale,
                            "Write something anonymously...",
                            "Anonim olarak bir şey yaz...",
                            "Schreibe etwas Anonymes...",
                        )
                        .to_string(),
                        value: String::new(),
                        required: true,
                        min_length: Some(3),
                        max_length: Some(1000),
                    }],
                }],
                ..Default::default()
            }),
        };
        if let Err(err) = client.interaction_respond(&interaction, resp).await {
            error!(error = %err, "failed to open confession modal");
        }
    }

    async fn handle_confess_config(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        let locale = Locale::from_interaction(&interaction);
        if !is_guild_context(&interaction) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "This command can only be used inside a server.",
                    "Bu komut yalnızca bir sunucu içinde kullanılabilir.",
                    "Dieser Befehl kann nur auf einem Server verwendet werden.",
                ),
            )
            .await;
            return;
        }
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "You need the **Manage Server** permission to configure confessions.",
                    "İtirafları yapılandırmak için **Sunucuyu Yönet** iznine ihtiyacınız var.",
                    "Du benötigst die Berechtigung **Server verwalten**, um Geständnisse zu konfigurieren.",
                ),
            )
            .await;
            return;
        }

        let Some(data) = interaction.application_command_data() else {
            return;
        };
        let Some(channel_id) = data.get_channel_id("channel") else {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Please choose a target confession channel.",
                    "Lütfen bir hedef itiraf kanalı seçin.",
                    "Bitte wähle einen Zielkanal für Geständnisse.",
                ),
            )
            .await;
            return;
        };

        let existing = match self
            .fun_repo
            .get_confession_settings(&interaction.guild_id)
            .await
        {
            Ok(s) => s,
            Err(err) => {
                error!(error = %err, "failed to load confession settings");
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Could not load confession settings.",
                        "İtiraf ayarları yüklenemedi.",
                        "Geständniseinstellungen konnten nicht geladen werden.",
                    ),
                )
                .await;
                return;
            }
        };

        let updated = ConfessionSettings {
            guild_id: interaction.guild_id.clone(),
            channel_id: channel_id.to_string(),
            approval_channel_id: data
                .get_channel_id("approval_channel")
                .map(ToString::to_string)
                .unwrap_or(existing.approval_channel_id),
            require_approval: data
                .get_bool("require_approval")
                .unwrap_or(existing.require_approval),
            allow_replies: data
                .get_bool("allow_replies")
                .unwrap_or(existing.allow_replies),
            next_number: existing.next_number.max(1),
        };

        if updated.require_approval && updated.approval_channel_id.is_empty() {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Please specify `approval_channel` when `require_approval` is enabled.",
                    "`require_approval` etkinken lütfen `approval_channel` belirtin.",
                    "Bitte gib `approval_channel` an, wenn `require_approval` aktiviert ist.",
                ),
            )
            .await;
            return;
        }

        if let Err(msg) = verify_channel_belongs_to_guild(
            client.as_ref(),
            channel_id,
            &interaction.guild_id,
            locale,
        )
        .await
        {
            reply_ephemeral(client.as_ref(), &interaction, &msg).await;
            return;
        }
        if let Some(approval_id) = data.get_channel_id("approval_channel") {
            if let Err(msg) = verify_channel_belongs_to_guild(
                client.as_ref(),
                approval_id,
                &interaction.guild_id,
                locale,
            )
            .await
            {
                reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                return;
            }
        }

        if let Err(err) = self
            .fun_repo
            .upsert_confession_settings(updated.clone())
            .await
        {
            error!(error = %err, "failed to save confession settings");
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Could not save confession settings.",
                    "İtiraf ayarları kaydedilemedi.",
                    "Geständniseinstellungen konnten nicht gespeichert werden.",
                ),
            )
            .await;
            return;
        }

        let approval_text = if updated.approval_channel_id.is_empty() {
            pick(
                locale,
                "⚪ Not set",
                "⚪ Ayarlanmadı",
                "⚪ Nicht festgelegt",
            )
            .to_string()
        } else {
            format!("🟢 <#{}>", updated.approval_channel_id)
        };
        let mut embed = Embed {
            title: pick(
                locale,
                "Confessions Configured",
                "İtiraflar Yapılandırıldı",
                "Geständnisse konfiguriert",
            )
            .to_string(),
            color: Some(self.default_embed_color),
            fields: vec![
                EmbedField {
                    name: pick(
                        locale,
                        "Public Channel",
                        "Genel Kanal",
                        "Öffentlicher Kanal",
                    )
                    .to_string(),
                    value: format!("🟢 <#{}>", updated.channel_id),
                    inline: true,
                },
                EmbedField {
                    name: pick(locale, "Approval Channel", "Onay Kanalı", "Freigabekanal")
                        .to_string(),
                    value: approval_text,
                    inline: true,
                },
                EmbedField {
                    name: pick(
                        locale,
                        "Require Approval",
                        "Onay Gereksin",
                        "Freigabe erforderlich",
                    )
                    .to_string(),
                    value: status_badge(updated.require_approval).to_string(),
                    inline: true,
                },
                EmbedField {
                    name: pick(
                        locale,
                        "Allow Replies",
                        "Yanıtlara İzin Ver",
                        "Antworten erlauben",
                    )
                    .to_string(),
                    value: status_badge(updated.allow_replies).to_string(),
                    inline: true,
                },
            ],
            ..Default::default()
        };
        sanitize_embed_bounds(&mut embed);

        let resp = InteractionResponse {
            kind: InteractionResponseType::ChannelMessageWithSource,
            data: Some(InteractionResponseData {
                embeds: vec![embed],
                components: vec![ActionRow {
                    components: vec![Component::Button {
                        custom_id: format!(
                            "{}nav:confessions",
                            crate::setup::settings_panel::SETTINGS_UI_PREFIX
                        ),
                        label: pick(
                            locale,
                            "Open in Settings",
                            "Ayarlarda Aç",
                            "In Einstellungen öffnen",
                        )
                        .to_string(),
                        style: ButtonStyle::Secondary,
                        disabled: false,
                        url: None,
                    }],
                }],
                flags: EPHEMERAL_FLAG,
                ..Default::default()
            }),
        };
        if let Err(err) = client.interaction_respond(&interaction, resp).await {
            error!(error = %err, "failed to reply to confess-config");
        }
    }

    async fn handle_confess_modal(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        let locale = Locale::from_interaction(&interaction);
        if !is_guild_context(&interaction) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Anonymous confessions can only be submitted inside a server.",
                    "Anonim itiraflar yalnızca bir sunucu içinde gönderilebilir.",
                    "Anonyme Geständnisse können nur auf einem Server eingereicht werden.",
                ),
            )
            .await;
            return;
        }

        let Some(data) = interaction.modal_submit_data() else {
            return;
        };
        let raw = data.get_value("content").unwrap_or_default().trim();
        if raw.chars().count() < 3 {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Your confession must be at least 3 characters long.",
                    "İtirafınız en az 3 karakter uzunluğunda olmalıdır.",
                    "Dein Geständnis muss mindestens 3 Zeichen lang sein.",
                ),
            )
            .await;
            return;
        }
        let content = truncate_chars(raw, MAX_CONFESS_LEN);
        let (author_id, _, _) = helpers::invoker_info(&interaction);
        if author_id.is_empty() {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Could not identify user.",
                    "Kullanıcı belirlenemedi.",
                    "Benutzer konnte nicht identifiziert werden.",
                ),
            )
            .await;
            return;
        }
        if let Some(reason) = check_confession_links(&interaction.guild_id, &content, locale) {
            reply_ephemeral(client.as_ref(), &interaction, &reason).await;
            return;
        }
        if let Err(wait) = self.check_rate_limit(&author_id, Instant::now()) {
            let secs = wait.as_secs().max(1);
            let msg = match locale {
                Locale::En => format!("Please wait {secs}s before submitting another confession."),
                Locale::Tr => {
                    format!("Başka bir itiraf göndermeden önce lütfen {secs} sn bekleyin.")
                }
                Locale::De => {
                    format!("Bitte warte {secs}s, bevor du ein weiteres Geständnis einreichst.")
                }
            };
            reply_ephemeral(client.as_ref(), &interaction, &msg).await;
            return;
        }

        let settings = match self
            .fun_repo
            .get_confession_settings(&interaction.guild_id)
            .await
        {
            Ok(s) => s,
            Err(err) => {
                error!(error = %err, "failed to load confession settings");
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Could not submit your confession right now.",
                        "İtirafınız şu anda gönderilemedi.",
                        "Dein Geständnis konnte gerade nicht eingereicht werden.",
                    ),
                )
                .await;
                return;
            }
        };

        if settings.require_approval {
            if settings.approval_channel_id.is_empty() {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Confessions are currently paused because approval is required but no approval channel is configured.",
                        "Onay gerekli ancak onay kanalı yapılandırılmadığı için itiraflar şu anda duraklatıldı.",
                        "Geständnisse sind derzeit pausiert, da eine Freigabe erforderlich ist, aber kein Freigabekanal konfiguriert wurde.",
                    ),
                )
                .await;
                return;
            }
            let record = match self
                .fun_repo
                .create_confession(&interaction.guild_id, &author_id, &content, "pending")
                .await
            {
                Ok(r) => r,
                Err(err) => {
                    error!(error = %err, "failed to create pending confession");
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Could not submit your confession right now.",
                            "İtirafınız şu anda gönderilemedi.",
                            "Dein Geständnis konnte gerade nicht eingereicht werden.",
                        ),
                    )
                    .await;
                    return;
                }
            };

            let mod_msg = MessageSend {
                embeds: vec![build_mod_queue_embed(
                    record.confession_number,
                    &record.content,
                    pick(
                        locale,
                        "Awaiting moderation",
                        "Moderasyon bekleniyor",
                        "Wartet auf Moderation",
                    ),
                    locale,
                )],
                components: mod_queue_buttons(record.id, false, locale),
                suppress_mentions: true,
                ..Default::default()
            };
            if let Err(err) = client
                .channel_message_send_returning_id(&settings.approval_channel_id, mod_msg)
                .await
            {
                error!(error = %err, "failed to post confession to approval channel");
                if let Err(del_err) = self.fun_repo.delete_pending_confession(record.id).await {
                    error!(error = %del_err, confession_id = record.id, "failed to clean up orphaned pending confession");
                }
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Could not deliver your confession to the approval queue.",
                        "İtirafınız onay sırasına iletilemedi.",
                        "Dein Geständnis konnte nicht an die Freigabewarteschlange gesendet werden.",
                    ),
                )
                .await;
                return;
            }

            let msg = match locale {
                Locale::En => format!(
                    "Your anonymous confession (#{}) has been submitted for moderator review.",
                    record.confession_number
                ),
                Locale::Tr => format!(
                    "Anonim itirafınız (#{}) moderatörler tarafından incelenmek üzere gönderildi.",
                    record.confession_number
                ),
                Locale::De => format!(
                    "Dein anonymes Geständnis (#{}) wurde zur Prüfung durch Moderatoren eingereicht.",
                    record.confession_number
                ),
            };
            reply_ephemeral(client.as_ref(), &interaction, &msg).await;
            return;
        }

        let record = match self
            .fun_repo
            .create_confession(&interaction.guild_id, &author_id, &content, "approved")
            .await
        {
            Ok(r) => r,
            Err(err) => {
                error!(error = %err, "failed to create approved confession");
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Could not submit your confession right now.",
                        "İtirafınız şu anda gönderilemedi.",
                        "Dein Geständnis konnte gerade nicht eingereicht werden.",
                    ),
                )
                .await;
                return;
            }
        };

        let target = target_channel(&settings, &interaction.channel_id);
        let pub_msg = MessageSend {
            embeds: vec![build_public_embed(
                record.confession_number,
                &record.content,
                locale,
            )],
            components: if settings.allow_replies {
                public_confession_buttons(record.id, locale)
            } else {
                vec![]
            },
            suppress_mentions: true,
            ..Default::default()
        };
        let msg_id = match client
            .channel_message_send_returning_id(&target, pub_msg)
            .await
        {
            Ok(id) => id,
            Err(err) => {
                error!(error = %err, "failed to publish anonymous confession");
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Could not publish your confession right now.",
                        "İtirafınız şu anda yayınlanamadı.",
                        "Dein Geständnis konnte gerade nicht veröffentlicht werden.",
                    ),
                )
                .await;
                return;
            }
        };

        if let Err(err) = self
            .fun_repo
            .update_confession_status_and_message(record.id, "approved", &msg_id, "")
            .await
        {
            error!(error = %err, "failed to store confession message id");
        }

        let msg = match locale {
            Locale::En => format!(
                "Your anonymous confession (#{}) has been posted!",
                record.confession_number
            ),
            Locale::Tr => format!(
                "Anonim itirafınız (#{}) yayınlandı!",
                record.confession_number
            ),
            Locale::De => format!(
                "Dein anonymes Geständnis (#{}) wurde veröffentlicht!",
                record.confession_number
            ),
        };
        reply_ephemeral(client.as_ref(), &interaction, &msg).await;
    }

    async fn handle_mod_action(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        let locale = Locale::from_interaction(&interaction);
        if !is_guild_context(&interaction) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "This control can only be used inside a server.",
                    "Bu kontrol yalnızca bir sunucu içinde kullanılabilir.",
                    "Dieses Steuerelement kann nur auf einem Server verwendet werden.",
                ),
            )
            .await;
            return;
        }
        let is_mod = has_permission(interaction.member.as_ref(), Permissions::MODERATE_MEMBERS)
            || has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD);
        if !is_mod {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "You need **Moderate Members** or **Manage Server** to review confessions.",
                    "İtirafları incelemek için **Üyeleri Yönet (Zaman Aşımı)** veya **Sunucuyu Yönet** iznine ihtiyacınız var.",
                    "Du benötigst **Mitglieder moderieren** oder **Server verwalten**, um Geständnisse zu prüfen.",
                ),
            )
            .await;
            return;
        }

        let Some(data) = interaction.message_component_data() else {
            return;
        };
        let Some(rest) = data.custom_id.strip_prefix(CONFESS_MOD_PREFIX) else {
            return;
        };
        let (action, id_str) = if let Some(id) = rest.strip_prefix("app:") {
            ("app", id)
        } else if let Some(id) = rest.strip_prefix("rej:") {
            ("rej", id)
        } else {
            return;
        };
        let Ok(confession_id) = id_str.parse::<i64>() else {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Invalid confession ID.",
                    "Geçersiz itiraf kimliği.",
                    "Ungültige Geständnis-ID.",
                ),
            )
            .await;
            return;
        };

        let record = match self.fun_repo.get_confession(confession_id).await {
            Ok(Some(r)) => r,
            Ok(None) => {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Confession not found.",
                        "İtiraf bulunamadı.",
                        "Geständnis nicht gefunden.",
                    ),
                )
                .await;
                return;
            }
            Err(err) => {
                error!(error = %err, "failed to load confession for moderation");
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Could not load confession.",
                        "İtiraf yüklenemedi.",
                        "Geständnis konnte nicht geladen werden.",
                    ),
                )
                .await;
                return;
            }
        };

        // Cross-guild isolation check.
        if record.guild_id != interaction.guild_id {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "This confession does not belong to this server.",
                    "Bu itiraf bu sunucuya ait değil.",
                    "Dieses Geständnis gehört nicht zu diesem Server.",
                ),
            )
            .await;
            return;
        }

        if record.status != "pending" {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "This confession has already been reviewed.",
                    "Bu itiraf zaten incelendi.",
                    "Dieses Geständnis wurde bereits geprüft.",
                ),
            )
            .await;
            return;
        }

        let (reviewer_id, _, _) = helpers::invoker_info(&interaction);
        let claim_status = if action == "app" {
            "publishing"
        } else {
            "rejected"
        };
        let record = match self
            .fun_repo
            .claim_confession_for_review(
                confession_id,
                &interaction.guild_id,
                claim_status,
                &reviewer_id,
            )
            .await
        {
            Ok(Some(r)) => r,
            Ok(None) => {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "This confession has already been reviewed or is currently being processed.",
                        "Bu itiraf zaten incelendi veya şu anda işleniyor.",
                        "Dieses Geständnis wurde bereits geprüft oder wird gerade verarbeitet.",
                    ),
                )
                .await;
                return;
            }
            Err(err) => {
                error!(error = %err, "failed to claim confession for review");
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Could not process this confession right now.",
                        "Bu itiraf şu anda işlenemedi.",
                        "Dieses Geständnis konnte gerade nicht verarbeitet werden.",
                    ),
                )
                .await;
                return;
            }
        };

        if action == "app" {
            let settings = match self
                .fun_repo
                .get_confession_settings(&interaction.guild_id)
                .await
            {
                Ok(s) => s,
                Err(err) => {
                    error!(error = %err, "failed to load confession settings on approve");
                    if let Err(rev_err) = self
                        .fun_repo
                        .revert_confession_to_pending(record.id, &interaction.guild_id)
                        .await
                    {
                        error!(error = %rev_err, "failed to revert confession to pending");
                    }
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Could not load confession settings.",
                            "İtiraf ayarları yüklenemedi.",
                            "Geständniseinstellungen konnten nicht geladen werden.",
                        ),
                    )
                    .await;
                    return;
                }
            };
            let target = target_channel(&settings, &interaction.channel_id);
            let pub_msg = MessageSend {
                embeds: vec![build_public_embed(
                    record.confession_number,
                    &record.content,
                    locale,
                )],
                components: if settings.allow_replies {
                    public_confession_buttons(record.id, locale)
                } else {
                    vec![]
                },
                suppress_mentions: true,
                ..Default::default()
            };
            let msg_id = match client
                .channel_message_send_returning_id(&target, pub_msg)
                .await
            {
                Ok(id) => id,
                Err(err) => {
                    error!(error = %err, "failed to publish approved confession");
                    if let Err(rev_err) = self
                        .fun_repo
                        .revert_confession_to_pending(record.id, &interaction.guild_id)
                        .await
                    {
                        error!(error = %rev_err, "failed to revert confession to pending");
                    }
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Could not publish the approved confession.",
                            "Onaylanan itiraf yayınlanamadı.",
                            "Das genehmigte Geständnis konnte nicht veröffentlicht werden.",
                        ),
                    )
                    .await;
                    return;
                }
            };
            if let Err(err) = self
                .fun_repo
                .update_confession_status_and_message(record.id, "approved", &msg_id, &reviewer_id)
                .await
            {
                error!(error = %err, "failed to update approved confession");
            }

            let status_note = match locale {
                Locale::En => format!("Approved by <@{reviewer_id}>"),
                Locale::Tr => format!("<@{reviewer_id}> tarafından onaylandı"),
                Locale::De => format!("Genehmigt von <@{reviewer_id}>"),
            };
            let resp = InteractionResponse {
                kind: InteractionResponseType::UpdateMessage,
                data: Some(InteractionResponseData {
                    embeds: vec![build_mod_queue_embed(
                        record.confession_number,
                        &record.content,
                        &status_note,
                        locale,
                    )],
                    components: mod_queue_buttons(record.id, true, locale),
                    ..Default::default()
                }),
            };
            if let Err(err) = client.interaction_respond(&interaction, resp).await {
                error!(error = %err, "failed to update mod queue message after approve");
            }
        } else {
            let status_note = match locale {
                Locale::En => format!("Rejected by <@{reviewer_id}>"),
                Locale::Tr => format!("<@{reviewer_id}> tarafından reddedildi"),
                Locale::De => format!("Abgelehnt von <@{reviewer_id}>"),
            };
            let resp = InteractionResponse {
                kind: InteractionResponseType::UpdateMessage,
                data: Some(InteractionResponseData {
                    embeds: vec![build_mod_queue_embed(
                        record.confession_number,
                        &record.content,
                        &status_note,
                        locale,
                    )],
                    components: mod_queue_buttons(record.id, true, locale),
                    ..Default::default()
                }),
            };
            if let Err(err) = client.interaction_respond(&interaction, resp).await {
                error!(error = %err, "failed to update mod queue message after reject");
            }
        }
    }

    async fn handle_public_button(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        let locale = Locale::from_interaction(&interaction);
        if !is_guild_context(&interaction) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "This control can only be used inside a server.",
                    "Bu kontrol yalnızca bir sunucu içinde kullanılabilir.",
                    "Dieses Steuerelement kann nur auf einem Server verwendet werden.",
                ),
            )
            .await;
            return;
        }

        let Some(data) = interaction.message_component_data() else {
            return;
        };
        let Some(rest) = data.custom_id.strip_prefix(CONFESS_PUB_PREFIX) else {
            return;
        };
        let (action, id_str) = if let Some(id) = rest.strip_prefix("rep:") {
            ("rep", id)
        } else if let Some(id) = rest.strip_prefix("thr:") {
            ("thr", id)
        } else {
            return;
        };
        let Ok(confession_id) = id_str.parse::<i64>() else {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Invalid confession ID.",
                    "Geçersiz itiraf kimliği.",
                    "Ungültige Geständnis-ID.",
                ),
            )
            .await;
            return;
        };

        let record = match self.fun_repo.get_confession(confession_id).await {
            Ok(Some(r)) => r,
            Ok(None) => {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Confession not found.",
                        "İtiraf bulunamadı.",
                        "Geständnis nicht gefunden.",
                    ),
                )
                .await;
                return;
            }
            Err(err) => {
                error!(error = %err, "failed to load confession");
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Could not load confession.",
                        "İtiraf yüklenemedi.",
                        "Geständnis konnte nicht geladen werden.",
                    ),
                )
                .await;
                return;
            }
        };

        // Cross-guild isolation check.
        if record.guild_id != interaction.guild_id {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "This confession does not belong to this server.",
                    "Bu itiraf bu sunucuya ait değil.",
                    "Dieses Geständnis gehört nicht zu diesem Server.",
                ),
            )
            .await;
            return;
        }
        if record.status != "approved" {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "This confession is not available for replies.",
                    "Bu itiraf yanıtlara açık değil.",
                    "Dieses Geständnis steht nicht für Antworten zur Verfügung.",
                ),
            )
            .await;
            return;
        }

        let settings = match self
            .fun_repo
            .get_confession_settings(&interaction.guild_id)
            .await
        {
            Ok(s) => s,
            Err(err) => {
                error!(error = %err, "failed to load confession settings");
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Could not load confession settings.",
                        "İtiraf ayarları yüklenemedi.",
                        "Geständniseinstellungen konnten nicht geladen werden.",
                    ),
                )
                .await;
                return;
            }
        };
        if !settings.allow_replies {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Replies are disabled for confessions in this server.",
                    "Bu sunucuda itiraflara yanıt verme devre dışı.",
                    "Antworten auf Geständnisse sind auf diesem Server deaktiviert.",
                ),
            )
            .await;
            return;
        }

        if action == "rep" {
            let title = match locale {
                Locale::En => format!("Reply to Confession #{}", record.confession_number),
                Locale::Tr => format!("İtiraf #{} için Yanıt", record.confession_number),
                Locale::De => format!("Antwort auf Geständnis #{}", record.confession_number),
            };
            let resp = InteractionResponse {
                kind: InteractionResponseType::Modal,
                data: Some(InteractionResponseData {
                    custom_id: format!("{CONFESS_REPLY_MODAL_PREFIX}{}", record.id),
                    title: truncate_chars(&title, 45),
                    components: vec![ActionRow {
                        components: vec![Component::TextInput {
                            custom_id: "reply".to_string(),
                            label: pick(
                                locale,
                                "Your anonymous reply",
                                "Anonim yanıtın",
                                "Deine anonyme Antwort",
                            )
                            .to_string(),
                            style: TextInputStyle::Paragraph,
                            placeholder: pick(
                                locale,
                                "Write an anonymous reply...",
                                "Anonim bir yanıt yaz...",
                                "Schreibe eine anonyme Antwort...",
                            )
                            .to_string(),
                            value: String::new(),
                            required: true,
                            min_length: Some(1),
                            max_length: Some(1000),
                        }],
                    }],
                    ..Default::default()
                }),
            };
            if let Err(err) = client.interaction_respond(&interaction, resp).await {
                error!(error = %err, "failed to open anonymous reply modal");
            }
        } else {
            let (opener_id, _, _) = helpers::invoker_info(&interaction);
            if !opener_id.is_empty() {
                if let Err(wait) = self.check_rate_limit(&opener_id, Instant::now()) {
                    let secs = wait.as_secs().max(1);
                    let msg = match locale {
                        Locale::En => {
                            format!("Please wait {secs}s before opening another confession thread.")
                        }
                        Locale::Tr => {
                            format!("Başka bir itiraf alt başlığı açmadan önce lütfen {secs} sn bekleyin.")
                        }
                        Locale::De => {
                            format!("Bitte warte {secs}s, bevor du einen weiteren Geständnis-Thread öffnest.")
                        }
                    };
                    reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                    return;
                }
            }

            let Some(thread_id) = ensure_confession_thread(
                &self.fun_repo,
                client.as_ref(),
                &interaction,
                &record,
                &settings,
                locale,
            )
            .await
            else {
                return;
            };

            let msg = match locale {
                Locale::En => format!("Confession thread: <#{thread_id}>"),
                Locale::Tr => format!("İtiraf alt başlığı: <#{thread_id}>"),
                Locale::De => format!("Geständnis-Thread: <#{thread_id}>"),
            };
            reply_ephemeral(client.as_ref(), &interaction, &msg).await;
        }
    }

    async fn handle_reply_modal(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        let locale = Locale::from_interaction(&interaction);
        if !is_guild_context(&interaction) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Anonymous replies can only be submitted inside a server.",
                    "Anonim yanıtlar yalnızca bir sunucu içinde gönderilebilir.",
                    "Anonyme Antworten können nur auf einem Server eingereicht werden.",
                ),
            )
            .await;
            return;
        }

        let Some(data) = interaction.modal_submit_data() else {
            return;
        };
        let Some(id_str) = data.custom_id.strip_prefix(CONFESS_REPLY_MODAL_PREFIX) else {
            return;
        };
        let Ok(confession_id) = id_str.parse::<i64>() else {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Invalid confession ID.",
                    "Geçersiz itiraf kimliği.",
                    "Ungültige Geständnis-ID.",
                ),
            )
            .await;
            return;
        };

        let raw = data.get_value("reply").unwrap_or_default().trim();
        if raw.is_empty() {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Your reply cannot be empty.",
                    "Yanıtınız boş olamaz.",
                    "Deine Antwort darf nicht leer sein.",
                ),
            )
            .await;
            return;
        }
        let reply_text = truncate_chars(raw, MAX_CONFESS_LEN);

        let record = match self.fun_repo.get_confession(confession_id).await {
            Ok(Some(r)) => r,
            Ok(None) => {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Confession not found.",
                        "İtiraf bulunamadı.",
                        "Geständnis nicht gefunden.",
                    ),
                )
                .await;
                return;
            }
            Err(err) => {
                error!(error = %err, "failed to load confession for reply");
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Could not load confession.",
                        "İtiraf yüklenemedi.",
                        "Geständnis konnte nicht geladen werden.",
                    ),
                )
                .await;
                return;
            }
        };

        // Cross-guild isolation check.
        if record.guild_id != interaction.guild_id {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "This confession does not belong to this server.",
                    "Bu itiraf bu sunucuya ait değil.",
                    "Dieses Geständnis gehört nicht zu diesem Server.",
                ),
            )
            .await;
            return;
        }
        if record.status != "approved" {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "This confession is not available for replies.",
                    "Bu itiraf yanıtlara açık değil.",
                    "Dieses Geständnis steht nicht für Antworten zur Verfügung.",
                ),
            )
            .await;
            return;
        }

        let settings = match self
            .fun_repo
            .get_confession_settings(&interaction.guild_id)
            .await
        {
            Ok(s) => s,
            Err(err) => {
                error!(error = %err, "failed to load confession settings for reply");
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Could not load confession settings.",
                        "İtiraf ayarları yüklenemedi.",
                        "Geständniseinstellungen konnten nicht geladen werden.",
                    ),
                )
                .await;
                return;
            }
        };
        if !settings.allow_replies {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Replies are disabled for confessions in this server.",
                    "Bu sunucuda itiraflara yanıt verme devre dışı.",
                    "Antworten auf Geständnisse sind auf diesem Server deaktiviert.",
                ),
            )
            .await;
            return;
        }

        if let Some(reason) = check_confession_links(&interaction.guild_id, &reply_text, locale) {
            reply_ephemeral(client.as_ref(), &interaction, &reason).await;
            return;
        }
        let (replier_id, _, _) = helpers::invoker_info(&interaction);
        if !replier_id.is_empty() {
            if let Err(wait) = self.check_rate_limit(&replier_id, Instant::now()) {
                let secs = wait.as_secs().max(1);
                let msg = match locale {
                    Locale::En => {
                        format!("Please wait {secs}s before posting another anonymous reply.")
                    }
                    Locale::Tr => {
                        format!(
                            "Başka bir anonim yanıt göndermeden önce lütfen {secs} sn bekleyin."
                        )
                    }
                    Locale::De => {
                        format!(
                            "Bitte warte {secs}s, bevor du eine weitere anonyme Antwort postest."
                        )
                    }
                };
                reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                return;
            }
        }

        let Some(thread_id) = ensure_confession_thread(
            &self.fun_repo,
            client.as_ref(),
            &interaction,
            &record,
            &settings,
            locale,
        )
        .await
        else {
            return;
        };

        let reply_msg = MessageSend {
            embeds: vec![Embed {
                title: pick(locale, "Anonymous Reply", "Anonim Yanıt", "Anonyme Antwort")
                    .to_string(),
                description: reply_text,
                color: Some(CONFESS_EMBED_COLOR),
                footer: Some(EmbedFooter {
                    text: match locale {
                        Locale::En => {
                            format!("Confession #{} • Anonymous", record.confession_number)
                        }
                        Locale::Tr => format!("İtiraf #{} • Anonim", record.confession_number),
                        Locale::De => format!("Geständnis #{} • Anonym", record.confession_number),
                    },
                    ..Default::default()
                }),
                ..Default::default()
            }],
            suppress_mentions: true,
            ..Default::default()
        };

        if let Err(err) = client
            .channel_message_send_complex(&thread_id, reply_msg)
            .await
        {
            error!(error = %err, "failed to post anonymous reply");
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Could not post your anonymous reply right now.",
                    "Anonim yanıtınız şu anda gönderilemedi.",
                    "Deine anonyme Antwort konnte gerade nicht gesendet werden.",
                ),
            )
            .await;
            return;
        }

        let msg = match locale {
            Locale::En => format!("Your anonymous reply has been posted in <#{thread_id}>."),
            Locale::Tr => format!("Anonim yanıtınız <#{thread_id}> alt başlığında yayınlandı."),
            Locale::De => format!("Deine anonyme Antwort wurde in <#{thread_id}> gepostet."),
        };
        reply_ephemeral(client.as_ref(), &interaction, &msg).await;
    }
}

pub fn register_confess(router: &Router, svc: Arc<ConfessService>) {
    let confess_def = CommandDef {
        name: "confess".to_string(),
        description: "Submit an anonymous confession to this server.".to_string(),
        description_localizations: tr_de_loc(
            "Bu sunucuya anonim bir itiraf gönder.",
            "Sende ein anonymes Geständnis an diesen Server.",
        ),
        kind: CommandKind::ChatInput,
        dm_permission: Some(false),
        contexts: Some(vec![InteractionContextType::Guild]),
        ..Default::default()
    };

    let s = svc.clone();
    router.register_command(confess_def, 0, move |client, interaction| {
        let s = s.clone();
        Box::pin(async move {
            s.handle_confess(client, interaction).await;
        })
    });

    let config_def = CommandDef {
        name: "confess-config".to_string(),
        description: "Configure anonymous confessions for this server.".to_string(),
        description_localizations: tr_de_loc(
            "Bu sunucu için anonim itirafları yapılandır.",
            "Konfiguriere anonyme Geständnisse für diesen Server.",
        ),
        kind: CommandKind::ChatInput,
        default_member_permissions: Some(Permissions::MANAGE_GUILD),
        dm_permission: Some(false),
        contexts: Some(vec![InteractionContextType::Guild]),
        options: vec![
            CommandOptionDef {
                kind: CommandOptionType::Channel,
                name: "channel".to_string(),
                description: "Channel where approved confessions are posted.".to_string(),
                required: true,
                channel_types: vec![ChannelType::GuildText],
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::Channel,
                name: "approval_channel".to_string(),
                description: "Channel where pending confessions wait for review.".to_string(),
                required: false,
                channel_types: vec![ChannelType::GuildText],
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::Boolean,
                name: "require_approval".to_string(),
                description: "Require moderator approval before publishing.".to_string(),
                required: false,
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::Boolean,
                name: "allow_replies".to_string(),
                description: "Allow anonymous replies and threads on confessions.".to_string(),
                required: false,
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    let s = svc.clone();
    router.register_command(
        config_def,
        Permissions::MANAGE_GUILD,
        move |client, interaction| {
            let s = s.clone();
            Box::pin(async move {
                s.handle_confess_config(client, interaction).await;
            })
        },
    );

    let s = svc.clone();
    router.register_modal_with_perm(CONFESS_MODAL_PREFIX, 0, true, move |client, interaction| {
        let s = s.clone();
        Box::pin(async move {
            s.handle_confess_modal(client, interaction).await;
        })
    });

    // Mod queue checks MODERATE_MEMBERS or MANAGE_GUILD (or ADMINISTRATOR) inside the handler.
    let s = svc.clone();
    router.register_component_with_perm(CONFESS_MOD_PREFIX, 0, true, move |client, interaction| {
        let s = s.clone();
        Box::pin(async move {
            s.handle_mod_action(client, interaction).await;
        })
    });

    let s = svc.clone();
    router.register_component_with_perm(CONFESS_PUB_PREFIX, 0, true, move |client, interaction| {
        let s = s.clone();
        Box::pin(async move {
            s.handle_public_button(client, interaction).await;
        })
    });

    let s = svc;
    router.register_modal_with_perm(
        CONFESS_REPLY_MODAL_PREFIX,
        0,
        true,
        move |client, interaction| {
            let s = s.clone();
            Box::pin(async move {
                s.handle_reply_modal(client, interaction).await;
            })
        },
    );
}

async fn ensure_confession_thread(
    fun_repo: &FunRepo,
    client: &dyn DiscordClient,
    interaction: &Interaction,
    record: &ConfessionRecord,
    settings: &ConfessionSettings,
    locale: Locale,
) -> Option<String> {
    if !record.thread_id.is_empty() {
        return Some(record.thread_id.clone());
    }
    if record.message_id.is_empty() {
        reply_ephemeral(
            client,
            interaction,
            pick(
                locale,
                "Could not open a thread for this confession.",
                "Bu itiraf için alt başlık açılamadı.",
                "Für dieses Geständnis konnte kein Thread geöffnet werden.",
            ),
        )
        .await;
        return None;
    }
    let target = target_channel(settings, &interaction.channel_id);
    let name = match locale {
        Locale::En => format!("Confession #{}", record.confession_number),
        Locale::Tr => format!("İtiraf #{}", record.confession_number),
        Locale::De => format!("Geständnis #{}", record.confession_number),
    };
    match client
        .thread_create_from_message(&target, &record.message_id, &name)
        .await
    {
        Ok(tid) => {
            if let Err(err) = fun_repo.set_confession_thread(record.id, &tid).await {
                error!(error = %err, "failed to save confession thread id");
            }
            Some(tid)
        }
        Err(err) => {
            if let Ok(Some(fresh)) = fun_repo.get_confession(record.id).await {
                if !fresh.thread_id.is_empty() {
                    return Some(fresh.thread_id);
                }
            }
            error!(error = %err, "failed to create confession thread");
            reply_ephemeral(
                client,
                interaction,
                pick(
                    locale,
                    "Could not open a thread right now.",
                    "Şu anda alt başlık açılamadı.",
                    "Ein Thread konnte gerade nicht geöffnet werden.",
                ),
            )
            .await;
            None
        }
    }
}

fn check_confession_links(guild_id: &str, content: &str, locale: Locale) -> Option<String> {
    let mut settings = crate::store::SecuritySettings::default_for(guild_id);
    settings.link_filter_enabled = true;
    settings.phishing_block_enabled = true;
    settings.masked_link_block_enabled = true;
    settings.malicious_url_ext_block_enabled = true;
    let out = crate::security::link_filter::check_content_links(content, &settings);
    if out.blocked {
        Some(match locale {
            Locale::En => format!(
                "Your confession was blocked by the link filter: {}",
                out.reason
            ),
            Locale::Tr => format!(
                "İtirafınız bağlantı filtresi tarafından engellendi: {}",
                out.reason
            ),
            Locale::De => format!(
                "Dein Geständnis wurde vom Link-Filter blockiert: {}",
                out.reason
            ),
        })
    } else {
        None
    }
}

async fn verify_channel_belongs_to_guild(
    client: &dyn DiscordClient,
    channel_id: &str,
    guild_id: &str,
    locale: Locale,
) -> Result<(), String> {
    match client.channel_guild_id(channel_id).await {
        Ok(owner) if owner == guild_id => Ok(()),
        Ok(_) => Err(pick(
            locale,
            "Selected channel does not belong to this server.",
            "Seçilen kanal bu sunucuya ait değil.",
            "Der ausgewählte Kanal gehört nicht zu diesem Server.",
        )
        .to_string()),
        Err(crate::bot::DiscordError::NilSession) => Ok(()),
        Err(err) => {
            error!(error = %err, channel_id, guild_id, "failed to verify confession channel ownership");
            Err(pick(
                locale,
                "Could not verify that the selected channel belongs to this server.",
                "Seçilen kanalın bu sunucuya ait olduğu doğrulanamadı.",
                "Es konnte nicht überprüft werden, ob der ausgewählte Kanal zu diesem Server gehört.",
            )
            .to_string())
        }
    }
}

fn is_guild_context(interaction: &Interaction) -> bool {
    !interaction.guild_id.is_empty() && interaction.member.is_some()
}

fn target_channel(settings: &ConfessionSettings, fallback: &str) -> String {
    if !settings.channel_id.is_empty() {
        settings.channel_id.clone()
    } else {
        fallback.to_string()
    }
}

fn truncate_chars(input: &str, max_chars: usize) -> String {
    input.chars().take(max_chars).collect()
}

fn build_public_embed(number: i64, content: &str, locale: Locale) -> Embed {
    Embed {
        title: match locale {
            Locale::En => format!("Anonymous Confession #{number}"),
            Locale::Tr => format!("Anonim İtiraf #{number}"),
            Locale::De => format!("Anonymes Geständnis #{number}"),
        },
        description: content.to_string(),
        color: Some(CONFESS_EMBED_COLOR),
        footer: Some(EmbedFooter {
            text: pick(
                locale,
                "Use /confess to submit anonymously.",
                "Anonim olarak göndermek için /confess kullanın.",
                "Verwende /confess, um anonym etwas einzureichen.",
            )
            .to_string(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn build_mod_queue_embed(number: i64, content: &str, status_note: &str, locale: Locale) -> Embed {
    Embed {
        title: match locale {
            Locale::En => format!("Confession #{number} — Moderation Queue"),
            Locale::Tr => format!("İtiraf #{number} — Moderasyon Sırası"),
            Locale::De => format!("Geständnis #{number} — Moderationswarteschlange"),
        },
        description: content.to_string(),
        color: Some(CONFESS_EMBED_COLOR),
        fields: vec![EmbedField {
            name: pick(locale, "Status", "Durum", "Status").to_string(),
            value: status_note.to_string(),
            inline: false,
        }],
        footer: Some(EmbedFooter {
            text: pick(
                locale,
                "Anonymous submission",
                "Anonim gönderim",
                "Anonyme Einreichung",
            )
            .to_string(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn mod_queue_buttons(confession_id: i64, disabled: bool, locale: Locale) -> Vec<ActionRow> {
    vec![ActionRow {
        components: vec![
            Component::Button {
                custom_id: format!("{CONFESS_MOD_PREFIX}app:{confession_id}"),
                label: pick(locale, "Approve", "Onayla", "Genehmigen").to_string(),
                style: ButtonStyle::Success,
                disabled,
                url: None,
            },
            Component::Button {
                custom_id: format!("{CONFESS_MOD_PREFIX}rej:{confession_id}"),
                label: pick(locale, "Reject", "Reddet", "Ablehnen").to_string(),
                style: ButtonStyle::Danger,
                disabled,
                url: None,
            },
        ],
    }]
}

fn public_confession_buttons(confession_id: i64, locale: Locale) -> Vec<ActionRow> {
    vec![ActionRow {
        components: vec![
            Component::Button {
                custom_id: format!("{CONFESS_PUB_PREFIX}rep:{confession_id}"),
                label: pick(locale, "Anonymous Reply", "Anonim Yanıt", "Anonyme Antwort")
                    .to_string(),
                style: ButtonStyle::Primary,
                disabled: false,
                url: None,
            },
            Component::Button {
                custom_id: format!("{CONFESS_PUB_PREFIX}thr:{confession_id}"),
                label: pick(locale, "Open Thread", "Alt Başlık Aç", "Thread öffnen").to_string(),
                style: ButtonStyle::Secondary,
                disabled: false,
                url: None,
            },
        ],
    }]
}
