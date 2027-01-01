use std::collections::HashMap;
use std::sync::Arc;

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::bot::embed::sanitize_embed_bounds;
use crate::bot::{
    apply_guild_theme, check_bot_guild_permissions, check_invoker_admin_or_owner, invoker_id,
    log_enforcement_error, reply_ephemeral, truncate_runes, ActiveOperationGuard, ApiQueue,
    ChannelInfo, ChannelType, CommandChoice, CommandDef, CommandOption, CommandOptionDef,
    CommandOptionType, ConfirmationService, CreateChannelSpec, DiscordClient, Embed,
    GuildRoleDetails, GuildRoleSpec, Interaction, InteractionResponse, InteractionResponseType,
    MessageSend, ModAuditEntry, ModAuditLogger, PermissionOverwriteData, Permissions,
    RolePositionUpdate, Router, SuppressionGuard, DEFAULT_EMBED_COLOR,
};
use crate::config::SnapshotsConfig;
use crate::i18n::{pick, tr_de_loc, Locale};
use crate::store::{
    BypassScope, BypassTargetKind, GuildRepo, LogRepo, NewTicketCategory, PendingConfirmation,
    SecurityRepo, SnapshotPeriod, SnapshotRecord, TicketRepo, WhitelistEntry,
};

use super::{
    create_channel_with_fallback, parse_template_code, remap_overwrites, sub_string,
    DiscordTemplateData, SnapshotChannel, SnapshotRole, SnapshotService, TEMPLATE_MODAL_PREFIX,
    TEMPLATE_UI_PREFIX,
};

pub const TEMPLATE_CONFIRM_ACTION: &str = "template_apply";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TemplateStyle {
    #[default]
    Emoji,
    Plain,
    Ascii,
}

impl TemplateStyle {
    pub fn key(self) -> &'static str {
        match self {
            Self::Emoji => "emoji",
            Self::Plain => "plain",
            Self::Ascii => "ascii",
        }
    }

    pub fn display_name(self) -> &'static str {
        self.display_name_loc(Locale::En)
    }

    pub fn display_name_loc(self, locale: Locale) -> &'static str {
        match self {
            Self::Emoji => pick(locale, "Emoji", "Emoji (Emojili)", "Emoji"),
            Self::Plain => pick(locale, "Plain", "Sade (Emojisiz)", "Schlicht (Ohne Emoji)"),
            Self::Ascii => pick(
                locale,
                "ASCII (Tagged)",
                "ASCII Art (Sembol)",
                "ASCII (Mit Kürzel)",
            ),
        }
    }

    pub fn from_str_opt(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "emoji" | "emojili" => Some(Self::Emoji),
            "plain" | "emojisiz" | "sade" => Some(Self::Plain),
            "ascii" | "ascii_art" | "sembol" => Some(Self::Ascii),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TemplateId {
    GameStudio,
    Community,
    OpenSource,
    Foundation,
    GamingClan,
    Roleplay,
    CreatorHub,
    Education,
    SaasSupport,
    EventTournament,
    Labs,
    CybersecLab,
    TestTemplate,
}

impl TemplateId {
    pub fn key(self) -> &'static str {
        match self {
            Self::GameStudio => "game_studio",
            Self::Community => "community",
            Self::OpenSource => "open_source",
            Self::Foundation => "foundation",
            Self::GamingClan => "gaming_clan",
            Self::Roleplay => "roleplay",
            Self::CreatorHub => "creator_hub",
            Self::Education => "education",
            Self::SaasSupport => "saas_support",
            Self::EventTournament => "event_tournament",
            Self::Labs => "labs",
            Self::CybersecLab => "cybersec_lab",
            Self::TestTemplate => "test_template",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::GameStudio => "Game Studio",
            Self::Community => "Community",
            Self::OpenSource => "Open Source / Geliştirici Ekibi",
            Self::Foundation => "Foundation / Vakıf & Organizasyon",
            Self::GamingClan => "Oyun Sunucusu / Klan & E-Spor",
            Self::Roleplay => "Roleplay / Evren & Lore",
            Self::CreatorHub => "İçerik Üreticisi / Yayıncı (Creator Hub)",
            Self::Education => "Eğitim / Ders & Çalışma",
            Self::SaasSupport => "Yazılım / Ürün Destek (Support & SaaS)",
            Self::EventTournament => "Etkinlik / Turnuva",
            Self::Labs => "LABS (Google Labs — Deneysel Projeler)",
            Self::CybersecLab => "CyberSec Lab (CTF & Bug Bounty)",
            Self::TestTemplate => "Test Şablonu (Test Template)",
        }
    }

    pub fn from_str_opt(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "game_studio" | "game studio" | "gamestudio" => Some(Self::GameStudio),
            "community" => Some(Self::Community),
            "open_source" | "open source" | "opensource" => Some(Self::OpenSource),
            "foundation" | "vakif" | "vakıf" => Some(Self::Foundation),
            "gaming_clan" | "gaming clan" | "clan" | "espor" | "e-spor" => Some(Self::GamingClan),
            "roleplay" | "rp" => Some(Self::Roleplay),
            "creator_hub" | "creator hub" | "creator" => Some(Self::CreatorHub),
            "education" | "egitim" | "eğitim" => Some(Self::Education),
            "saas_support" | "saas" | "support" => Some(Self::SaasSupport),
            "event_tournament" | "event" | "tournament" | "turnuva" => Some(Self::EventTournament),
            "labs" | "google_labs" | "google labs" | "lab" => Some(Self::Labs),
            "cybersec_lab" | "cybersec" | "cyber" | "ctf" | "bug_bounty" | "bug bounty" => {
                Some(Self::CybersecLab)
            }
            "test_template" | "test template" | "test" | "test şablonu" | "test sablonu" => {
                Some(Self::TestTemplate)
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TemplateOverwriteTarget {
    Everyone,
    Role(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateOverwriteSpec {
    pub target: TemplateOverwriteTarget,
    pub allow: u64,
    pub deny: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateRoleSpec {
    pub name: &'static str,
    pub color: u32,
    pub hoist: bool,
    pub mentionable: bool,
    pub permissions: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateChannelSpec {
    pub base_name: &'static str,
    pub name: String,
    pub kind: ChannelType,
    pub category: Option<String>,
    pub topic: &'static str,
    pub nsfw: bool,
    pub overwrites: Vec<TemplateOverwriteSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateDefinition {
    pub id: TemplateId,
    pub key: &'static str,
    pub name: &'static str,
    pub description: &'static str,
    pub style: TemplateStyle,
    /// Ordered bottom-up (lowest role first, highest role last).
    pub roles: Vec<TemplateRoleSpec>,
    pub categories: Vec<String>,
    pub channels: Vec<TemplateChannelSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateApplyPayload {
    pub template_key: String,
    #[serde(default)]
    pub style: TemplateStyle,
    #[serde(default)]
    pub custom_code: Option<String>,
    #[serde(default)]
    pub custom_template: Option<DiscordTemplateData>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TemplateApplySummary {
    pub template_key: String,
    pub template_name: String,
    pub safety_snapshot_id: i64,
    pub roles_deleted: usize,
    pub roles_created: usize,
    pub channels_deleted: usize,
    pub channels_created: usize,
    pub created_roles: Vec<GuildRoleDetails>,
    pub created_channels: Vec<ChannelInfo>,
    pub warnings: Vec<String>,
}

impl TemplateApplySummary {
    pub fn report_text(&self) -> String {
        let mut msg = format!(
            "Template **{}** (`{}`) applied (safety snapshot **#{}** taken before wipe): {} role(s) created, {} channel(s) created.",
            self.template_name,
            self.template_key,
            self.safety_snapshot_id,
            self.roles_created,
            self.channels_created
        );
        if !self.warnings.is_empty() {
            msg.push_str(&format!(
                "\nWarnings ({}): {}",
                self.warnings.len(),
                self.warnings.join("; ")
            ));
        }
        truncate_runes(&msg, 4096)
    }
}

#[derive(Clone)]
pub struct TemplateService {
    snapshot_svc: Arc<SnapshotService>,
    pub(super) confirmations: Arc<ConfirmationService>,
    queue: Arc<ApiQueue>,
    suppression: Arc<ActiveOperationGuard>,
    pub(super) guilds: Arc<GuildRepo>,
    logs: Arc<LogRepo>,
    security: Arc<SecurityRepo>,
    tickets: Arc<TicketRepo>,
    audit: Option<Arc<dyn ModAuditLogger>>,
    template_voice_bitrate: u32,
    pub(super) default_embed_color: u32,
}

impl TemplateService {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        snapshot_svc: Arc<SnapshotService>,
        confirmations: Arc<ConfirmationService>,
        queue: Arc<ApiQueue>,
        suppression: Arc<ActiveOperationGuard>,
        guilds: Arc<GuildRepo>,
        logs: Arc<LogRepo>,
        security: Arc<SecurityRepo>,
        tickets: Arc<TicketRepo>,
        audit: Option<Arc<dyn ModAuditLogger>>,
    ) -> Self {
        Self::with_config(
            snapshot_svc,
            confirmations,
            queue,
            suppression,
            guilds,
            logs,
            security,
            tickets,
            audit,
            &SnapshotsConfig::default(),
            DEFAULT_EMBED_COLOR,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn with_config(
        snapshot_svc: Arc<SnapshotService>,
        confirmations: Arc<ConfirmationService>,
        queue: Arc<ApiQueue>,
        suppression: Arc<ActiveOperationGuard>,
        guilds: Arc<GuildRepo>,
        logs: Arc<LogRepo>,
        security: Arc<SecurityRepo>,
        tickets: Arc<TicketRepo>,
        audit: Option<Arc<dyn ModAuditLogger>>,
        cfg: &SnapshotsConfig,
        default_embed_color: u32,
    ) -> Self {
        Self {
            snapshot_svc,
            confirmations,
            queue,
            suppression,
            guilds,
            logs,
            security,
            tickets,
            audit,
            template_voice_bitrate: u32::try_from(cfg.template_voice_bitrate.max(8_000))
                .unwrap_or(64_000),
            default_embed_color,
        }
    }

    pub fn with_runtime_config(mut self, cfg: &SnapshotsConfig, default_embed_color: u32) -> Self {
        self.template_voice_bitrate =
            u32::try_from(cfg.template_voice_bitrate.max(8_000)).unwrap_or(64_000);
        self.default_embed_color = default_embed_color;
        self
    }

    pub fn register_confirmations(self: &Arc<Self>) {
        let svc = Arc::clone(self);
        self.confirmations.register_action(
            TEMPLATE_CONFIRM_ACTION,
            move |client, interaction, conf| {
                let svc = Arc::clone(&svc);
                Box::pin(async move {
                    svc.handle_apply_confirmed(client, interaction, conf).await;
                })
            },
        );
    }

    pub fn register_commands(self: &Arc<Self>, router: &Router) {
        self.register_confirmations();

        let svc = Arc::clone(self);
        router.register_command(
            template_command_def(),
            Permissions::ADMINISTRATOR,
            move |client, interaction| {
                let svc = Arc::clone(&svc);
                Box::pin(async move {
                    svc.handle_command(client, interaction).await;
                })
            },
        );

        let svc = Arc::clone(self);
        router.register_component_with_perm(
            TEMPLATE_UI_PREFIX,
            Permissions::ADMINISTRATOR,
            true,
            move |client, interaction| {
                let svc = Arc::clone(&svc);
                Box::pin(async move {
                    svc.handle_template_component(client, interaction).await;
                })
            },
        );

        let svc = Arc::clone(self);
        router.register_modal_with_perm(
            TEMPLATE_MODAL_PREFIX,
            Permissions::ADMINISTRATOR,
            true,
            move |client, interaction| {
                let svc = Arc::clone(&svc);
                Box::pin(async move {
                    svc.handle_template_modal(client, interaction).await;
                })
            },
        );
    }

    async fn handle_command(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        if interaction.guild_id.is_empty() {
            return;
        }
        let actor_id = invoker_id(&interaction);
        if let Err(err) =
            check_invoker_admin_or_owner(client.as_ref(), &interaction.guild_id, &actor_id).await
        {
            reply_ephemeral(client.as_ref(), &interaction, &err).await;
            return;
        }

        let Some(data) = interaction.application_command_data() else {
            return;
        };

        match data.subcommand() {
            Some(("list", _)) => {
                self.open_panel(client.as_ref(), &interaction, false, "")
                    .await
            }
            Some(("apply", opts)) => {
                self.cmd_apply_prompt(client, &interaction, &actor_id, opts)
                    .await
            }
            Some(("custom", opts)) => {
                let raw_link = sub_string(opts, "link").unwrap_or("");
                self.prompt_custom_template(client.as_ref(), &interaction, &actor_id, raw_link)
                    .await
            }
            _ => {
                let locale = Locale::from_interaction(&interaction);
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Unknown template subcommand.",
                        "Bilinmeyen şablon alt komutu.",
                        "Unbekannter Vorlagen-Unterbefehl.",
                    ),
                )
                .await;
            }
        }
    }

    async fn cmd_apply_prompt(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: &Interaction,
        actor_id: &str,
        opts: &[CommandOption],
    ) {
        let raw_name = sub_string(opts, "name").unwrap_or("");
        let style = sub_string(opts, "style")
            .and_then(TemplateStyle::from_str_opt)
            .unwrap_or_default();
        self.prompt_apply_by_key_with_style(
            client.as_ref(),
            interaction,
            actor_id,
            raw_name,
            style,
        )
        .await;
    }

    /// Parses and fetches a custom Discord template link/code, then sends a confirmation prompt.
    pub(crate) async fn prompt_custom_template(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        actor_id: &str,
        raw_link: &str,
    ) {
        let locale = Locale::from_interaction(interaction);
        let code = match parse_template_code(raw_link) {
            Ok(c) => c,
            Err(err) => {
                reply_ephemeral(client, interaction, &err).await;
                return;
            }
        };

        let template = match client.fetch_discord_template(&code).await {
            Ok(t) => t,
            Err(err) => {
                let msg = match locale {
                    Locale::En => format!("Failed to load Discord template `{code}`: {err}"),
                    Locale::Tr => format!("Discord şablonu `{code}` yüklenemedi: {err}"),
                    Locale::De => {
                        format!("Discord-Vorlage `{code}` konnte nicht geladen werden: {err}")
                    }
                };
                reply_ephemeral(client, interaction, &msg).await;
                return;
            }
        };

        let payload_json = match serde_json::to_string(&TemplateApplyPayload {
            template_key: format!("custom:{code}"),
            style: TemplateStyle::Plain,
            custom_code: Some(code.clone()),
            custom_template: Some(template.clone()),
        }) {
            Ok(j) => j,
            Err(err) => {
                let msg = match locale {
                    Locale::En => format!("Failed to serialize confirmation payload: {err}"),
                    Locale::Tr => format!("Onay verisi hazırlanamadı: {err}"),
                    Locale::De => {
                        format!("Bestätigungsdaten konnten nicht serialisiert werden: {err}")
                    }
                };
                reply_ephemeral(client, interaction, &msg).await;
                return;
            }
        };

        let custom_roles = template
            .snapshot
            .roles
            .iter()
            .filter(|r| {
                !is_everyone_or_target_role(r, &template.snapshot.guild_id, &interaction.guild_id)
                    && !r.managed
            })
            .count();
        let tpl_name = custom_template_display_name(&template);
        let tpl_desc = if template.description.trim().is_empty() {
            pick(
                locale,
                "No description provided.",
                "Açıklama sağlanmadı.",
                "Keine Beschreibung vorhanden.",
            )
            .to_string()
        } else {
            template.description.clone()
        };
        let desc = truncate_runes(
            &match locale {
                Locale::En => format!(
                    "Apply custom Discord template **{}** (`custom:{}`)?\n{}\n\n**What will happen:**\n1. An automatic **safety snapshot** will be taken first (aborts if snapshot fails).\n2. All existing channels and removable roles will be deleted.\n3. {} role(s) and {} channel(s) will be created.",
                    tpl_name, code, tpl_desc, custom_roles, template.snapshot.channels.len()
                ),
                Locale::Tr => format!(
                    "**{}** (`custom:{}`) özel Discord şablonu uygulansın mı?\n{}\n\n**Ne olacak:**\n1. Önce otomatik bir **güvenlik yedeği** alınacak (başarısız olursa iptal edilir).\n2. Tüm mevcut kanallar ve kaldırılabilir roller silinecek.\n3. {} rol ve {} kanal oluşturulacak.",
                    tpl_name, code, tpl_desc, custom_roles, template.snapshot.channels.len()
                ),
                Locale::De => format!(
                    "Eigene Discord-Vorlage **{}** (`custom:{}`) anwenden?\n{}\n\n**Was passieren wird:**\n1. Zuerst wird automatisch ein **Sicherheits-Snapshot** erstellt (Abbruch bei Fehler).\n2. Alle vorhandenen Kanäle und entfernbaren Rollen werden gelöscht.\n3. {} Rolle(n) und {} Kanal/Kanäle werden erstellt.",
                    tpl_name, code, tpl_desc, custom_roles, template.snapshot.channels.len()
                ),
            },
            4000,
        );
        let title = pick(
            locale,
            "Confirm Custom Template Apply",
            "Özel Şablon Uygulamayı Onayla",
            "Eigene Vorlage bestätigen",
        );

        match self
            .confirmations
            .create_prompt(
                &interaction.guild_id,
                actor_id,
                TEMPLATE_CONFIRM_ACTION,
                &payload_json,
                title,
                &desc,
            )
            .await
        {
            Ok((_, resp)) => {
                let _ = client.interaction_respond(interaction, resp).await;
            }
            Err(err) => {
                reply_ephemeral(client, interaction, &err).await;
            }
        }
    }

    async fn handle_apply_confirmed(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
        conf: PendingConfirmation,
    ) {
        let locale = Locale::from_interaction(&interaction);
        let _ = client
            .interaction_respond(
                &interaction,
                InteractionResponse {
                    kind: InteractionResponseType::DeferredUpdateMessage,
                    data: None,
                },
            )
            .await;

        let payload: TemplateApplyPayload = match serde_json::from_str(&conf.payload_json) {
            Ok(p) => p,
            Err(err) => {
                let msg = match locale {
                    Locale::En => format!("Invalid confirmation payload: {err}"),
                    Locale::Tr => format!("Geçersiz onay verisi: {err}"),
                    Locale::De => format!("Ungültige Bestätigungsdaten: {err}"),
                };
                let _ = client.interaction_response_edit(&interaction, &msg).await;
                return;
            }
        };

        if let Some(code) = payload.custom_code.as_deref() {
            let normalized_code = match parse_template_code(code) {
                Ok(c) => c,
                Err(err) => {
                    let msg = match locale {
                        Locale::En => format!("Invalid custom template code: {err}"),
                        Locale::Tr => format!("Geçersiz özel şablon kodu: {err}"),
                        Locale::De => format!("Ungültiger eigener Vorlagencode: {err}"),
                    };
                    let _ = client.interaction_response_edit(&interaction, &msg).await;
                    return;
                }
            };

            let template = if let Some(previewed) = payload.custom_template.clone() {
                if previewed.code != normalized_code {
                    let _ = client
                        .interaction_response_edit(
                            &interaction,
                            pick(
                                locale,
                                "Custom template preview mismatch; aborted for safety.",
                                "Özel şablon önizlemesi uyuşmuyor; güvenlik için iptal edildi.",
                                "Vorschau der eigenen Vorlage stimmt nicht überein; aus Sicherheitsgründen abgebrochen.",
                            ),
                        )
                        .await;
                    return;
                }
                previewed
            } else {
                match client.fetch_discord_template(&normalized_code).await {
                    Ok(t) => t,
                    Err(err) => {
                        let msg = match locale {
                            Locale::En => format!(
                                "Failed to fetch Discord template `{normalized_code}`: {err}"
                            ),
                            Locale::Tr => format!(
                                "Discord şablonu `{normalized_code}` alınamadı: {err}"
                            ),
                            Locale::De => format!(
                                "Discord-Vorlage `{normalized_code}` konnte nicht abgerufen werden: {err}"
                            ),
                        };
                        let _ = client.interaction_response_edit(&interaction, &msg).await;
                        return;
                    }
                }
            };

            let display_name = custom_template_display_name(&template);
            let accept_msg = match locale {
                Locale::En => format!(
                    "Confirmation accepted. Creating safety snapshot and applying custom template **{display_name}**..."
                ),
                Locale::Tr => format!(
                    "Onay kabul edildi. Güvenlik yedeği alınıyor ve **{display_name}** özel şablonu uygulanıyor..."
                ),
                Locale::De => format!(
                    "Bestätigung akzeptiert. Sicherheits-Snapshot wird erstellt und eigene Vorlage **{display_name}** wird angewendet..."
                ),
            };
            let _ = client
                .interaction_response_edit(&interaction, &accept_msg)
                .await;

            match self
                .apply_custom_template(client.clone(), &conf.guild_id, &template, &conf.user_id)
                .await
            {
                Ok(summary) => {
                    self.post_apply_report(&client, &conf.guild_id, &summary)
                        .await;
                }
                Err(err) => {
                    self.report_apply_failure(
                        &client,
                        &interaction,
                        &conf,
                        &format!("custom:{}", template.code),
                        &display_name,
                        &err,
                    )
                    .await;
                }
            }
            return;
        }

        let Some(tpl) = find_template(&payload.template_key) else {
            let msg = match locale {
                Locale::En => format!("Unknown template `{}`.", payload.template_key),
                Locale::Tr => format!("Bilinmeyen şablon `{}`.", payload.template_key),
                Locale::De => format!("Unbekannte Vorlage `{}`.", payload.template_key),
            };
            let _ = client.interaction_response_edit(&interaction, &msg).await;
            return;
        };

        // Update confirmation message BEFORE taking snapshot & deleting channels.
        let accept_msg = match locale {
            Locale::En => format!(
                "Confirmation accepted. Creating safety snapshot and applying template **{}**...",
                tpl.name
            ),
            Locale::Tr => format!(
                "Onay kabul edildi. Güvenlik yedeği alınıyor ve **{}** şablonu uygulanıyor...",
                tpl.name
            ),
            Locale::De => format!(
                "Bestätigung akzeptiert. Sicherheits-Snapshot wird erstellt und Vorlage **{}** wird angewendet...",
                tpl.name
            ),
        };
        let _ = client
            .interaction_response_edit(&interaction, &accept_msg)
            .await;

        match self
            .apply_template_with_style(
                client.clone(),
                &conf.guild_id,
                tpl.id,
                payload.style,
                &conf.user_id,
            )
            .await
        {
            Ok(summary) => {
                self.post_apply_report(&client, &conf.guild_id, &summary)
                    .await;
            }
            Err(err) => {
                self.report_apply_failure(&client, &interaction, &conf, tpl.key, tpl.name, &err)
                    .await;
            }
        }
    }

    async fn report_apply_failure(
        &self,
        client: &Arc<dyn DiscordClient>,
        interaction: &Interaction,
        conf: &PendingConfirmation,
        template_key: &str,
        template_name: &str,
        err: &str,
    ) {
        let err_msg = format!("Template apply aborted: {err}");
        self.emit_audit(
            client,
            ModAuditEntry {
                guild_id: conf.guild_id.clone(),
                event_type: "bot_template".to_string(),
                action: "Template Apply Failed".to_string(),
                target_id: template_key.to_string(),
                moderator_id: if conf.user_id.is_empty() {
                    "system".to_string()
                } else {
                    conf.user_id.clone()
                },
                reason: template_name.to_string(),
                details: err_msg.clone(),
            },
        )
        .await;

        let edit_text = truncate_runes(&err_msg, 2000);
        if let Err(edit_err) = client
            .interaction_response_edit(interaction, &edit_text)
            .await
        {
            tracing::warn!(
                guild_id = %conf.guild_id,
                template_key = template_key,
                error = %edit_err,
                "interaction_response_edit failed after template apply error; falling back to channel report"
            );
            self.post_error_report(
                client,
                &conf.guild_id,
                &format!("Template Apply Failed: {template_name}"),
                &err_msg,
            )
            .await;
        }
    }

    async fn prepare_template_apply(
        &self,
        client: &Arc<dyn DiscordClient>,
        guild_id: &str,
        safety_label: &str,
        actor_id: &str,
    ) -> Result<(SuppressionGuard, SnapshotRecord), String> {
        if guild_id.is_empty() {
            return Err("Guild ID is required.".to_string());
        }

        let required_perms = Permissions::MANAGE_ROLES | Permissions::MANAGE_CHANNELS;
        if let Err(err) =
            check_bot_guild_permissions(client.as_ref(), guild_id, required_perms).await
        {
            log_enforcement_error(
                self.audit.as_ref(),
                client.clone(),
                guild_id,
                "bot_permission_error",
                "TemplateApply",
                guild_id,
                &err,
            )
            .await;
            return Err(err);
        }

        let guard = self.suppression.try_acquire_restore(guild_id).ok_or_else(|| {
            "Another snapshot restore or template apply operation is already in progress for this server.".to_string()
        })?;

        // Mandatory pre-apply safety snapshot BEFORE wiping anything!
        let safety_snap = self
            .snapshot_svc
            .create_snapshot(
                client.clone(),
                guild_id,
                SnapshotPeriod::Manual,
                safety_label,
                actor_id,
            )
            .await
            .map_err(|e| format!("Pre-apply safety snapshot failed (no changes made): {e}"))?;

        Ok((guard, safety_snap))
    }

    async fn wipe_existing_guild_structure(
        &self,
        client: &Arc<dyn DiscordClient>,
        guild_id: &str,
        warnings: &mut Vec<String>,
    ) -> Result<(usize, usize, String, String, i64), String> {
        // Wipe existing channels (non-categories first, then categories) via ApiQueue.
        let mut existing_channels = self
            .queue
            .run(guild_id, || client.guild_channels_list(guild_id))
            .await
            .map_err(|e| format!("Failed to list existing channels: {e}"))?;
        existing_channels.sort_by_key(|ch| ch.kind == ChannelType::GuildCategory);

        let mut channels_deleted = 0usize;
        for ch in &existing_channels {
            match self
                .queue
                .run(guild_id, || client.guild_channel_delete(&ch.id))
                .await
            {
                Ok(()) => channels_deleted += 1,
                Err(err) => warnings.push(format!("Could not delete channel #{}: {err}", ch.name)),
            }
        }

        // Wipe removable roles below bot's top role via ApiQueue.
        let existing_roles = self
            .queue
            .run(guild_id, || client.guild_roles_list(guild_id))
            .await
            .map_err(|e| format!("Failed to list existing roles: {e}"))?;

        let bot_id = client.bot_user_id();
        let owner_id = client.guild_owner_id(guild_id).await.unwrap_or_default();
        let bot_top_pos = if !bot_id.is_empty() && bot_id != owner_id {
            client
                .member_highest_role_position(guild_id, &bot_id)
                .await
                .map(|(p, _)| p)
                .unwrap_or(0)
        } else {
            i64::MAX
        };

        let mut roles_deleted = 0usize;
        for role in existing_roles {
            let is_everyone = role.id == guild_id;
            let above_or_equal_bot = bot_id != owner_id && role.position >= bot_top_pos;
            if is_everyone || role.managed || above_or_equal_bot {
                continue;
            }
            match self
                .queue
                .run(guild_id, || client.guild_role_delete(guild_id, &role.id))
                .await
            {
                Ok(()) => roles_deleted += 1,
                Err(err) => warnings.push(format!("Could not delete role @{}: {err}", role.name)),
            }
        }

        Ok((
            channels_deleted,
            roles_deleted,
            bot_id,
            owner_id,
            bot_top_pos,
        ))
    }

    pub async fn apply_template(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        template_id: TemplateId,
        actor_id: &str,
    ) -> Result<TemplateApplySummary, String> {
        self.apply_template_with_style(
            client,
            guild_id,
            template_id,
            TemplateStyle::Emoji,
            actor_id,
        )
        .await
    }

    pub async fn apply_template_with_style(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        template_id: TemplateId,
        style: TemplateStyle,
        actor_id: &str,
    ) -> Result<TemplateApplySummary, String> {
        let tpl = build_template_with_style(template_id, style);
        let safety_label = format!("pre-template-{}", tpl.key);
        let (_guard, safety_snap) = self
            .prepare_template_apply(&client, guild_id, &safety_label, actor_id)
            .await?;

        let mut warnings = Vec::new();
        let (channels_deleted, roles_deleted, bot_id, owner_id, bot_top_pos) = self
            .wipe_existing_guild_structure(&client, guild_id, &mut warnings)
            .await?;

        // Create template roles bottom-up.
        let mut role_map: HashMap<String, String> = HashMap::new();
        let mut created_roles = Vec::new();
        let mut reorder_updates = Vec::new();

        for (idx, rspec) in tpl.roles.iter().enumerate() {
            let spec = GuildRoleSpec {
                name: rspec.name.to_string(),
                color: rspec.color,
                hoist: rspec.hoist,
                mentionable: rspec.mentionable,
                permissions: rspec.permissions,
            };
            let created = match self
                .queue
                .run(guild_id, || {
                    client.guild_role_create(guild_id, spec.clone())
                })
                .await
            {
                Ok(r) => r,
                Err(err) => {
                    warnings.push(format!("Failed to create role {}: {err}", rspec.name));
                    continue;
                }
            };
            role_map.insert(rspec.name.to_string(), created.id.clone());
            let clamped_pos =
                clamp_role_position((idx as i64) + 1, &bot_id, &owner_id, bot_top_pos);
            reorder_updates.push(RolePositionUpdate {
                role_id: created.id.clone(),
                position: clamped_pos,
            });
            created_roles.push(created);
        }

        if !reorder_updates.is_empty() {
            if let Err(err) = self
                .queue
                .run(guild_id, || {
                    client.guild_roles_reorder(guild_id, &reorder_updates)
                })
                .await
            {
                warnings.push(format!("Role reorder failed: {err}"));
            }
        }

        // Create categories first.
        let mut category_ids: HashMap<String, String> = HashMap::new();
        let mut created_channels = Vec::new();
        for (idx, cat_name) in tpl.categories.iter().enumerate() {
            let mut cat_overwrites = Vec::new();
            if tpl.id == TemplateId::TestTemplate {
                if let Some(qid) = role_map.get("Quarantined") {
                    cat_overwrites.push(PermissionOverwriteData {
                        id: qid.clone(),
                        kind: 0,
                        allow: 0,
                        deny: Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES,
                    });
                }
                if let Some(jid) = role_map.get("Jailed") {
                    cat_overwrites.push(PermissionOverwriteData {
                        id: jid.clone(),
                        kind: 0,
                        allow: 0,
                        deny: Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES,
                    });
                }
            }

            let spec = CreateChannelSpec {
                name: cat_name.clone(),
                kind: ChannelType::GuildCategory,
                parent_id: None,
                position: Some(idx as i64),
                topic: None,
                nsfw: None,
                rate_limit_per_user: None,
                bitrate: None,
                user_limit: None,
                permission_overwrites: cat_overwrites,
            };
            match create_channel_with_fallback(&self.queue, &client, guild_id, spec, &mut warnings)
                .await
            {
                Ok(ch) => {
                    category_ids.insert(cat_name.clone(), ch.id.clone());
                    created_channels.push(ch);
                }
                Err(err) => {
                    warnings.push(format!("Failed to create category {cat_name}: {err}"));
                }
            }
        }

        // Create channels under categories.
        let mut channel_ids_by_base_name: HashMap<String, String> = HashMap::new();
        for (idx, ch_spec) in tpl.channels.iter().enumerate() {
            let parent_id = ch_spec
                .category
                .as_ref()
                .and_then(|cat_name| category_ids.get(cat_name).cloned());

            let overwrites = resolve_template_overwrites(&ch_spec.overwrites, guild_id, &role_map);
            let spec = CreateChannelSpec {
                name: ch_spec.name.clone(),
                kind: ch_spec.kind,
                parent_id,
                position: Some(idx as i64),
                topic: if ch_spec.topic.is_empty() {
                    None
                } else {
                    Some(ch_spec.topic.to_string())
                },
                nsfw: if matches!(
                    ch_spec.kind,
                    ChannelType::GuildStageVoice | ChannelType::GuildCategory
                ) {
                    None
                } else {
                    Some(ch_spec.nsfw)
                },
                rate_limit_per_user: None,
                bitrate: if matches!(
                    ch_spec.kind,
                    ChannelType::GuildVoice | ChannelType::GuildStageVoice
                ) {
                    Some(self.template_voice_bitrate)
                } else {
                    None
                },
                user_limit: None,
                permission_overwrites: overwrites,
            };

            match create_channel_with_fallback(&self.queue, &client, guild_id, spec, &mut warnings)
                .await
            {
                Ok(ch) => {
                    channel_ids_by_base_name.insert(ch_spec.base_name.to_string(), ch.id.clone());
                    created_channels.push(ch);
                }
                Err(err) => {
                    warnings.push(format!("Failed to create channel #{}: {err}", ch_spec.name));
                }
            }
        }

        // Best-effort: configure Discord's native Community rules channel.
        if let Some(rules_ch_id) = channel_ids_by_base_name.get("rules") {
            if let Err(err) = self
                .queue
                .run(guild_id, || {
                    client.set_guild_rules_channel(guild_id, rules_ch_id)
                })
                .await
            {
                tracing::warn!(
                    guild_id,
                    channel_id = %rules_ch_id,
                    error = %err,
                    "failed to set Discord native rules channel"
                );
                warnings.push(
                    "Could not set Discord native rules channel (requires Community enabled and Manage Server permission)."
                        .to_string(),
                );
            }
        }

        if tpl.id == TemplateId::TestTemplate {
            self.wire_test_template_state(
                guild_id,
                actor_id,
                &role_map,
                &category_ids,
                &channel_ids_by_base_name,
                &mut warnings,
            )
            .await;
        }

        let summary = TemplateApplySummary {
            template_key: tpl.key.to_string(),
            template_name: tpl.name.to_string(),
            safety_snapshot_id: safety_snap.id,
            roles_deleted,
            roles_created: created_roles.len(),
            channels_deleted,
            channels_created: created_channels.len(),
            created_roles,
            created_channels,
            warnings,
        };

        self.emit_audit(
            &client,
            ModAuditEntry {
                guild_id: guild_id.to_string(),
                event_type: "bot_template".to_string(),
                action: "Template Applied".to_string(),
                target_id: tpl.key.to_string(),
                moderator_id: if actor_id.is_empty() {
                    "system".to_string()
                } else {
                    actor_id.to_string()
                },
                reason: tpl.name.to_string(),
                details: summary.report_text(),
            },
        )
        .await;

        Ok(summary)
    }

    /// Applies a parsed Discord template (`discord.new/<code>`) after taking a mandatory
    /// pre-apply safety snapshot and wiping existing guild channels and removable roles.
    pub async fn apply_custom_template(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        template: &DiscordTemplateData,
        actor_id: &str,
    ) -> Result<TemplateApplySummary, String> {
        let safety_label = format!("pre-custom-template-{}", template.code);
        let (_guard, safety_snap) = self
            .prepare_template_apply(&client, guild_id, &safety_label, actor_id)
            .await?;

        let mut warnings = Vec::new();
        let (channels_deleted, roles_deleted, bot_id, owner_id, bot_top_pos) = self
            .wipe_existing_guild_structure(&client, guild_id, &mut warnings)
            .await?;

        let mut role_id_map: HashMap<String, String> = HashMap::new();
        if !template.snapshot.guild_id.is_empty() {
            role_id_map.insert(template.snapshot.guild_id.clone(), guild_id.to_string());
        }
        role_id_map.insert("0".to_string(), guild_id.to_string());
        role_id_map.insert(guild_id.to_string(), guild_id.to_string());

        let mut roles_to_create: Vec<&SnapshotRole> = template
            .snapshot
            .roles
            .iter()
            .filter(|r| {
                if is_everyone_or_target_role(r, &template.snapshot.guild_id, guild_id) {
                    role_id_map.insert(r.id.clone(), guild_id.to_string());
                    return false;
                }
                !r.managed
            })
            .collect();
        roles_to_create.sort_by(|a, b| a.position.cmp(&b.position).then_with(|| a.id.cmp(&b.id)));

        let mut created_roles = Vec::new();
        let mut reorder_updates = Vec::new();
        for (idx, sr) in roles_to_create.iter().enumerate() {
            let spec = GuildRoleSpec {
                name: sr.name.clone(),
                color: sr.color,
                hoist: sr.hoist,
                mentionable: sr.mentionable,
                permissions: sr.permissions,
            };
            let created = match self
                .queue
                .run(guild_id, || {
                    client.guild_role_create(guild_id, spec.clone())
                })
                .await
            {
                Ok(r) => r,
                Err(err) => {
                    warnings.push(format!("Failed to create role {}: {err}", sr.name));
                    continue;
                }
            };
            role_id_map.insert(sr.id.clone(), created.id.clone());
            let desired_pos = if sr.position > 0 {
                sr.position
            } else {
                (idx as i64) + 1
            };
            reorder_updates.push(RolePositionUpdate {
                role_id: created.id.clone(),
                position: clamp_role_position(desired_pos, &bot_id, &owner_id, bot_top_pos),
            });
            created_roles.push(created);
        }

        if !reorder_updates.is_empty() {
            if let Err(err) = self
                .queue
                .run(guild_id, || {
                    client.guild_roles_reorder(guild_id, &reorder_updates)
                })
                .await
            {
                warnings.push(format!("Role reorder failed: {err}"));
            }
        }

        let mut category_id_map: HashMap<String, String> = HashMap::new();
        let mut created_channels = Vec::new();

        let mut categories: Vec<&SnapshotChannel> = template
            .snapshot
            .channels
            .iter()
            .filter(|ch| ch.kind == ChannelType::GuildCategory)
            .collect();
        categories.sort_by(|a, b| a.position.cmp(&b.position).then_with(|| a.id.cmp(&b.id)));

        for cat in categories {
            let spec = CreateChannelSpec {
                name: cat.name.clone(),
                kind: ChannelType::GuildCategory,
                parent_id: None,
                position: Some(cat.position),
                topic: None,
                nsfw: None,
                rate_limit_per_user: None,
                bitrate: None,
                user_limit: None,
                permission_overwrites: remap_overwrites(&cat.permission_overwrites, &role_id_map),
            };
            match create_channel_with_fallback(&self.queue, &client, guild_id, spec, &mut warnings)
                .await
            {
                Ok(created) => {
                    category_id_map.insert(cat.id.clone(), created.id.clone());
                    created_channels.push(created);
                }
                Err(err) => {
                    warnings.push(format!("Failed to create category {}: {err}", cat.name));
                }
            }
        }

        let mut non_categories: Vec<&SnapshotChannel> = template
            .snapshot
            .channels
            .iter()
            .filter(|ch| ch.kind != ChannelType::GuildCategory)
            .collect();
        non_categories.sort_by(|a, b| a.position.cmp(&b.position).then_with(|| a.id.cmp(&b.id)));

        for ch in non_categories {
            let mapped_parent = ch
                .parent_id
                .as_ref()
                .and_then(|pid| category_id_map.get(pid).cloned());
            let spec = CreateChannelSpec {
                name: ch.name.clone(),
                kind: ch.kind,
                parent_id: mapped_parent,
                position: Some(ch.position),
                topic: if ch.topic.is_empty() {
                    None
                } else {
                    Some(ch.topic.clone())
                },
                nsfw: if matches!(
                    ch.kind,
                    ChannelType::GuildStageVoice | ChannelType::GuildCategory
                ) {
                    None
                } else {
                    Some(ch.nsfw)
                },
                rate_limit_per_user: if ch.rate_limit_per_user > 0 {
                    Some(ch.rate_limit_per_user)
                } else {
                    None
                },
                bitrate: if ch.bitrate > 0 {
                    Some(ch.bitrate)
                } else if matches!(
                    ch.kind,
                    ChannelType::GuildVoice | ChannelType::GuildStageVoice
                ) {
                    Some(self.template_voice_bitrate)
                } else {
                    None
                },
                user_limit: if ch.user_limit > 0 {
                    Some(ch.user_limit)
                } else {
                    None
                },
                permission_overwrites: remap_overwrites(&ch.permission_overwrites, &role_id_map),
            };
            match create_channel_with_fallback(&self.queue, &client, guild_id, spec, &mut warnings)
                .await
            {
                Ok(created) => created_channels.push(created),
                Err(err) => {
                    warnings.push(format!("Failed to create channel #{}: {err}", ch.name));
                }
            }
        }

        let template_key = format!("custom:{}", template.code);
        let template_name = custom_template_display_name(template);

        let summary = TemplateApplySummary {
            template_key: template_key.clone(),
            template_name: template_name.clone(),
            safety_snapshot_id: safety_snap.id,
            roles_deleted,
            roles_created: created_roles.len(),
            channels_deleted,
            channels_created: created_channels.len(),
            created_roles,
            created_channels,
            warnings,
        };

        self.emit_audit(
            &client,
            ModAuditEntry {
                guild_id: guild_id.to_string(),
                event_type: "bot_template".to_string(),
                action: "Custom Template Applied".to_string(),
                target_id: template_key,
                moderator_id: if actor_id.is_empty() {
                    "system".to_string()
                } else {
                    actor_id.to_string()
                },
                reason: template_name,
                details: summary.report_text(),
            },
        )
        .await;

        Ok(summary)
    }

    async fn wire_test_template_state(
        &self,
        guild_id: &str,
        actor_id: &str,
        role_map: &HashMap<String, String>,
        category_ids: &HashMap<String, String>,
        channel_ids: &HashMap<String, String>,
        warnings: &mut Vec<String>,
    ) {
        let modlog_id = channel_ids.get("mod-log").cloned().unwrap_or_default();
        let welcome_id = channel_ids.get("welcome").cloned().unwrap_or_default();
        let honeypot_id = channel_ids.get("honeypot").cloned().unwrap_or_default();
        let quarantine_room_id = channel_ids
            .get("quarantine-room")
            .cloned()
            .unwrap_or_default();
        let jail_appeal_id = channel_ids.get("jail-appeal").cloned().unwrap_or_default();
        let tickets_logs_id = channel_ids
            .get("tickets-logs")
            .cloned()
            .unwrap_or_else(|| modlog_id.clone());

        let admin_role_id = role_map.get("Admin").cloned().unwrap_or_default();
        let mod_role_id = role_map.get("Moderator").cloned().unwrap_or_default();
        let trusted_role_id = role_map
            .get("Trusted (Bypass)")
            .cloned()
            .unwrap_or_default();
        let quarantined_role_id = role_map.get("Quarantined").cloned().unwrap_or_default();
        let jailed_role_id = role_map.get("Jailed").cloned().unwrap_or_default();

        // 1. GuildRepo
        match self.guilds.get(guild_id).await {
            Ok(mut gs) => {
                if !modlog_id.is_empty() {
                    gs.modlog_channel_id = modlog_id.clone();
                }
                if !welcome_id.is_empty() {
                    gs.welcome_channel_id = welcome_id;
                }
                if let Err(err) = self.guilds.upsert(gs).await {
                    warnings.push(format!("Failed to wire guild settings: {err}"));
                }
            }
            Err(err) => {
                tracing::warn!(guild_id, error = %err, "failed to load guild settings during test template wiring");
                warnings
                    .push("Failed to load guild settings for auto-wiring; skipped.".to_string());
            }
        }

        // 2. LogRepo single channel
        if !modlog_id.is_empty() {
            if let Err(err) = self.logs.set_single_channel(guild_id, &modlog_id).await {
                warnings.push(format!("Failed to wire log single channel: {err}"));
            }
        }

        // 3. SecurityRepo (keep anti_raid_enabled == false!)
        match self.security.get_settings(guild_id).await {
            Ok(mut sec) => {
                let security_log_id = channel_ids
                    .get("security-log")
                    .cloned()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| modlog_id.clone());
                sec.security_log_channel_id = security_log_id;
                sec.honeypot_channel_id = honeypot_id;
                sec.quarantine_role_id = quarantined_role_id;
                sec.quarantine_channel_ids = if quarantine_room_id.is_empty() {
                    Vec::new()
                } else {
                    vec![quarantine_room_id]
                };
                sec.jail_role_id = jailed_role_id;
                sec.jail_channel_ids = if jail_appeal_id.is_empty() {
                    Vec::new()
                } else {
                    vec![jail_appeal_id]
                };
                sec.anti_raid_enabled = false;
                if let Err(err) = self.security.upsert_settings(sec).await {
                    warnings.push(format!("Failed to wire security settings: {err}"));
                }
            }
            Err(err) => {
                tracing::warn!(guild_id, error = %err, "failed to load security settings during test template wiring");
                warnings
                    .push("Failed to load security settings for auto-wiring; skipped.".to_string());
            }
        }

        // 4. Whitelist entry for Trusted (Bypass)
        if !trusted_role_id.is_empty() {
            let now_ms = Utc::now().timestamp_millis();
            if let Err(err) = self
                .security
                .add_whitelist(WhitelistEntry {
                    guild_id: guild_id.to_string(),
                    target_kind: BypassTargetKind::Role.as_str().to_string(),
                    target_id: trusted_role_id,
                    scope: BypassScope::All.as_str().to_string(),
                    added_by: actor_id.to_string(),
                    created_at_ms: now_ms,
                })
                .await
            {
                warnings.push(format!("Failed to wire Trusted bypass whitelist: {err}"));
            }
        }

        // 5. Default TicketRepo categories
        let staff_roles: Vec<String> = [admin_role_id, mod_role_id]
            .into_iter()
            .filter(|id| !id.is_empty())
            .collect();
        let parent_cat = category_ids
            .iter()
            .find(|(k, _)| k.contains("restricted-and-tickets"))
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        let now_ms = Utc::now().timestamp_millis();
        let defaults = [
            (
                "general",
                "General Support",
                "General server questions & support",
                vec![
                    "What do you need help with?".to_string(),
                    "Additional details".to_string(),
                ],
            ),
            (
                "appeal",
                "Jail / Ban Appeal",
                "Appeal a moderation or security penalty",
                vec![
                    "Which action are you appealing?".to_string(),
                    "Why should this penalty be reviewed?".to_string(),
                ],
            ),
            (
                "bug",
                "Bug Report",
                "Report a bot or server issue",
                vec![
                    "Describe the issue".to_string(),
                    "Steps to reproduce".to_string(),
                ],
            ),
        ];
        for (slug, name, desc, questions) in defaults {
            if let Err(err) = self
                .tickets
                .upsert_category(
                    NewTicketCategory {
                        guild_id: guild_id.to_string(),
                        slug: slug.to_string(),
                        name: name.to_string(),
                        description: desc.to_string(),
                        staff_role_ids: staff_roles.clone(),
                        log_channel_id: tickets_logs_id.clone(),
                        parent_category_id: parent_cat.clone(),
                        questions,
                        enabled: true,
                    },
                    now_ms,
                )
                .await
            {
                warnings.push(format!("Failed to seed ticket category '{slug}': {err}"));
            }
        }
    }

    pub async fn post_apply_report(
        &self,
        client: &Arc<dyn DiscordClient>,
        guild_id: &str,
        summary: &TemplateApplySummary,
    ) -> Option<String> {
        let target_ch = self
            .resolve_report_channel(guild_id, &summary.created_channels)
            .await?;

        let theme = self.guilds.get(guild_id).await.unwrap_or_default();
        let mut embed = Embed {
            title: format!("Template Applied: {}", summary.template_name),
            description: truncate_runes(&summary.report_text(), 4000),
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &theme.embed_color,
            &theme.embed_footer,
            self.default_embed_color,
        );
        sanitize_embed_bounds(&mut embed);

        let _ = client
            .channel_message_send_complex(
                &target_ch,
                MessageSend {
                    embeds: vec![embed],
                    suppress_mentions: true,
                    ..Default::default()
                },
            )
            .await;

        Some(target_ch)
    }

    async fn post_error_report(
        &self,
        client: &Arc<dyn DiscordClient>,
        guild_id: &str,
        title: &str,
        message: &str,
    ) -> Option<String> {
        let existing_channels = client
            .guild_channels_list(guild_id)
            .await
            .unwrap_or_default();
        let target_ch = match self
            .resolve_report_channel(guild_id, &existing_channels)
            .await
        {
            Some(ch) => ch,
            None => {
                let created = self
                    .queue
                    .run(guild_id, || {
                        client.guild_channel_create(
                            guild_id,
                            CreateChannelSpec {
                                name: "mod-log".to_string(),
                                kind: ChannelType::GuildText,
                                ..Default::default()
                            },
                        )
                    })
                    .await
                    .ok()?;
                created.id
            }
        };

        let theme = self.guilds.get(guild_id).await.unwrap_or_default();
        let mut embed = Embed {
            title: truncate_runes(title, 256),
            description: truncate_runes(message, 4000),
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &theme.embed_color,
            &theme.embed_footer,
            self.default_embed_color,
        );
        sanitize_embed_bounds(&mut embed);

        if let Err(err) = client
            .channel_message_send_complex(
                &target_ch,
                MessageSend {
                    embeds: vec![embed],
                    suppress_mentions: true,
                    ..Default::default()
                },
            )
            .await
        {
            tracing::warn!(guild_id, channel_id = %target_ch, error = %err, "failed to post fallback template error report");
            return None;
        }
        Some(target_ch)
    }

    async fn resolve_report_channel(
        &self,
        guild_id: &str,
        created_channels: &[ChannelInfo],
    ) -> Option<String> {
        if let Ok(settings) = self.guilds.get(guild_id).await {
            if !settings.modlog_channel_id.is_empty()
                && created_channels
                    .iter()
                    .any(|c| c.id == settings.modlog_channel_id && c.kind == ChannelType::GuildText)
            {
                return Some(settings.modlog_channel_id);
            }
        }
        if let Some(ch) = created_channels.iter().find(|c| {
            c.kind == ChannelType::GuildText && c.name.to_ascii_lowercase().contains("mod-log")
        }) {
            return Some(ch.id.clone());
        }
        created_channels
            .iter()
            .find(|c| c.kind == ChannelType::GuildText)
            .map(|c| c.id.clone())
    }

    async fn emit_audit(&self, client: &Arc<dyn DiscordClient>, mut entry: ModAuditEntry) {
        entry.action = truncate_runes(&entry.action, 256);
        entry.reason = truncate_runes(&entry.reason, 1024);
        entry.details = truncate_runes(&entry.details, 4096);
        if let Some(audit) = &self.audit {
            audit.log_bot_action(Arc::clone(client), entry).await;
        }
    }
}

pub(super) fn is_everyone_or_target_role(
    role: &SnapshotRole,
    source_everyone_id: &str,
    target_guild_id: &str,
) -> bool {
    role.name == "@everyone"
        || role.id == "0"
        || (!source_everyone_id.is_empty() && role.id == source_everyone_id)
        || role.id == target_guild_id
}

pub(super) fn custom_template_display_name(template: &DiscordTemplateData) -> String {
    if template.name.trim().is_empty() {
        format!("Custom Template ({})", template.code)
    } else {
        template.name.clone()
    }
}

fn clamp_role_position(desired_pos: i64, bot_id: &str, owner_id: &str, bot_top_pos: i64) -> i64 {
    if bot_id != owner_id && bot_top_pos > 1 && desired_pos >= bot_top_pos {
        bot_top_pos - 1
    } else {
        desired_pos
    }
}

fn resolve_template_overwrites(
    specs: &[TemplateOverwriteSpec],
    guild_id: &str,
    role_map: &HashMap<String, String>,
) -> Vec<PermissionOverwriteData> {
    let mut out = Vec::new();
    for ow in specs {
        let id = match ow.target {
            TemplateOverwriteTarget::Everyone => guild_id.to_string(),
            TemplateOverwriteTarget::Role(name) => match role_map.get(name) {
                Some(rid) => rid.clone(),
                None => continue,
            },
        };
        out.push(PermissionOverwriteData {
            id,
            kind: 0,
            allow: ow.allow,
            deny: ow.deny,
        });
    }
    out
}

pub fn all_templates() -> Vec<TemplateDefinition> {
    all_templates_with_style(TemplateStyle::Emoji)
}

pub fn all_templates_with_style(style: TemplateStyle) -> Vec<TemplateDefinition> {
    vec![
        build_template_with_style(TemplateId::GameStudio, style),
        build_template_with_style(TemplateId::Community, style),
        build_template_with_style(TemplateId::OpenSource, style),
        build_template_with_style(TemplateId::Foundation, style),
        build_template_with_style(TemplateId::GamingClan, style),
        build_template_with_style(TemplateId::Roleplay, style),
        build_template_with_style(TemplateId::CreatorHub, style),
        build_template_with_style(TemplateId::Education, style),
        build_template_with_style(TemplateId::SaasSupport, style),
        build_template_with_style(TemplateId::EventTournament, style),
        build_template_with_style(TemplateId::Labs, style),
        build_template_with_style(TemplateId::CybersecLab, style),
        build_template_with_style(TemplateId::TestTemplate, style),
    ]
}

pub fn find_template(key_or_name: &str) -> Option<TemplateDefinition> {
    TemplateId::from_str_opt(key_or_name).map(build_template)
}

fn template_command_def() -> CommandDef {
    let choices: Vec<CommandChoice> = all_templates()
        .into_iter()
        .map(|t| CommandChoice {
            name: t.name.to_string(),
            value: t.key.to_string(),
            ..Default::default()
        })
        .collect();
    let style_choices = vec![
        CommandChoice {
            name: TemplateStyle::Emoji.display_name().to_string(),
            name_localizations: tr_de_loc(
                TemplateStyle::Emoji.display_name_loc(Locale::Tr),
                TemplateStyle::Emoji.display_name_loc(Locale::De),
            ),
            value: TemplateStyle::Emoji.key().to_string(),
        },
        CommandChoice {
            name: TemplateStyle::Plain.display_name().to_string(),
            name_localizations: tr_de_loc(
                TemplateStyle::Plain.display_name_loc(Locale::Tr),
                TemplateStyle::Plain.display_name_loc(Locale::De),
            ),
            value: TemplateStyle::Plain.key().to_string(),
        },
        CommandChoice {
            name: TemplateStyle::Ascii.display_name().to_string(),
            name_localizations: tr_de_loc(
                TemplateStyle::Ascii.display_name_loc(Locale::Tr),
                TemplateStyle::Ascii.display_name_loc(Locale::De),
            ),
            value: TemplateStyle::Ascii.key().to_string(),
        },
    ];

    CommandDef {
        name: "template".to_string(),
        description: "List and apply built-in server templates (safety snapshot taken first)"
            .to_string(),
        description_localizations: tr_de_loc(
            "Hazır sunucu şablonlarını listele ve uygula (önce güvenlik yedeği alınır)",
            "Server-Vorlagen auflisten und anwenden (erstellt zuerst ein Backup)",
        ),
        default_member_permissions: Some(Permissions::ADMINISTRATOR),
        options: vec![
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "list".to_string(),
                description: "List all 13 built-in server templates".to_string(),
                description_localizations: tr_de_loc(
                    "13 hazır sunucu şablonunu listele",
                    "Alle 13 integrierten Server-Vorlagen auflisten",
                ),
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "apply".to_string(),
                description: "Apply a built-in server template (takes safety snapshot first)"
                    .to_string(),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "name".to_string(),
                        description: "Template to apply".to_string(),
                        required: true,
                        choices,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "style".to_string(),
                        description: "Naming style: emoji, plain, or ascii".to_string(),
                        description_localizations: tr_de_loc(
                            "İsimlendirme stili: emoji, sade veya ascii",
                            "Namensstil: Emoji, Schlicht oder ASCII",
                        ),
                        required: false,
                        choices: style_choices,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "custom".to_string(),
                description:
                    "Apply a custom Discord template from a link or code (takes safety snapshot first)"
                        .to_string(),
                options: vec![CommandOptionDef {
                    kind: CommandOptionType::String,
                    name: "link".to_string(),
                    description: "Discord template link (e.g. https://discord.new/...) or code"
                        .to_string(),
                    required: true,
                    ..Default::default()
                }],
                ..Default::default()
            },
        ],
        ..Default::default()
    }
}

const BASIC_TEXT_PERMS: u64 =
    Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES | Permissions::READ_MESSAGE_HISTORY;
const MOD_PERMS: u64 = Permissions::KICK_MEMBERS
    | Permissions::BAN_MEMBERS
    | Permissions::MODERATE_MEMBERS
    | Permissions::MANAGE_MESSAGES
    | Permissions::VIEW_AUDIT_LOG
    | Permissions::VIEW_CHANNEL
    | Permissions::SEND_MESSAGES
    | Permissions::EMBED_LINKS
    | Permissions::ATTACH_FILES
    | Permissions::READ_MESSAGE_HISTORY;

fn read_only_for_everyone() -> Vec<TemplateOverwriteSpec> {
    vec![TemplateOverwriteSpec {
        target: TemplateOverwriteTarget::Everyone,
        allow: Permissions::VIEW_CHANNEL | Permissions::READ_MESSAGE_HISTORY,
        deny: Permissions::SEND_MESSAGES,
    }]
}

fn staff_only(staff_roles: &[&'static str]) -> Vec<TemplateOverwriteSpec> {
    let mut out = vec![TemplateOverwriteSpec {
        target: TemplateOverwriteTarget::Everyone,
        allow: 0,
        deny: Permissions::VIEW_CHANNEL,
    }];
    for role in staff_roles {
        out.push(TemplateOverwriteSpec {
            target: TemplateOverwriteTarget::Role(role),
            allow: BASIC_TEXT_PERMS,
            deny: 0,
        });
    }
    out
}

fn role_spec(name: &'static str, color: u32, hoist: bool, permissions: u64) -> TemplateRoleSpec {
    TemplateRoleSpec {
        name,
        color,
        hoist,
        mentionable: false,
        permissions,
    }
}

pub fn find_template_with_style(
    key_or_name: &str,
    style: TemplateStyle,
) -> Option<TemplateDefinition> {
    TemplateId::from_str_opt(key_or_name).map(|id| build_template_with_style(id, style))
}

struct CategoryDraft {
    emoji: &'static str,
    ascii_tag: &'static str,
    plain: &'static str,
    channels: Vec<ChannelDraft>,
}

struct ChannelDraft {
    emoji: &'static str,
    ascii_tag: &'static str,
    base_name: &'static str,
    kind: ChannelType,
    topic: &'static str,
    overwrites: Vec<TemplateOverwriteSpec>,
}

impl CategoryDraft {
    fn new(emoji: &'static str, ascii_tag: &'static str, plain: &'static str) -> Self {
        Self {
            emoji,
            ascii_tag,
            plain,
            channels: Vec::new(),
        }
    }

    fn ch(
        mut self,
        emoji: &'static str,
        ascii_tag: &'static str,
        base_name: &'static str,
        kind: ChannelType,
        topic: &'static str,
        overwrites: Vec<TemplateOverwriteSpec>,
    ) -> Self {
        self.channels.push(ChannelDraft {
            emoji,
            ascii_tag,
            base_name,
            kind,
            topic,
            overwrites,
        });
        self
    }
}

fn format_category_name(
    style: TemplateStyle,
    emoji: &'static str,
    ascii_tag: &'static str,
    plain: &'static str,
    is_first: bool,
    is_last: bool,
) -> String {
    match style {
        TemplateStyle::Emoji => {
            let prefix = if is_first {
                "┌──"
            } else if is_last {
                "└──"
            } else {
                "├──"
            };
            format!("{prefix}「{emoji}」・{plain}")
        }
        TemplateStyle::Plain => plain.to_string(),
        TemplateStyle::Ascii => {
            let (left, right) = if is_first {
                ("╔═", "═╗")
            } else if is_last {
                ("╚═", "═╝")
            } else {
                ("╠═", "═╣")
            };
            let cat_tag = match ascii_tag {
                "!" => "¶.¶",
                ":" => "•‿•",
                "+" => "◈.◈",
                "=" => "♪.♪",
                "*" => "★.★",
                ">" => "°ロ°",
                other => other,
            };
            format!("{left}〔{cat_tag}〕═ {plain} {right}")
        }
    }
}

fn creative_ascii_tag(ascii_tag: &'static str) -> &'static str {
    match ascii_tag {
        ":|" => "•‿•",
        "§" => "§.§",
        ":=" => "◈.◈",
        ">>" => "✦.✦",
        "::" => "^.^",
        "??" => "◔.◔",
        "[]" => "o.O",
        "**" => "¬_¬",
        "$_" => "◉_◉",
        "~=" => "^.^",
        "<))" => "°▽°",
        other => other,
    }
}

fn format_channel_name(
    style: TemplateStyle,
    kind: ChannelType,
    emoji: &'static str,
    ascii_tag: &'static str,
    base_name: &'static str,
) -> String {
    match style {
        TemplateStyle::Emoji => {
            let sep = if matches!(kind, ChannelType::GuildVoice | ChannelType::GuildStageVoice) {
                '・'
            } else {
                '│'
            };
            format!("{emoji}{sep}{base_name}")
        }
        TemplateStyle::Plain => base_name.to_string(),
        TemplateStyle::Ascii => {
            let tag = creative_ascii_tag(ascii_tag);
            match kind {
                ChannelType::GuildVoice => format!("~〔{tag}〕~ {base_name}"),
                ChannelType::GuildStageVoice => format!("♪〔{tag}〕♪ {base_name}"),
                _ => format!("{tag}─{base_name}"),
            }
        }
    }
}

fn restrict_q_j(extra: Vec<TemplateOverwriteSpec>) -> Vec<TemplateOverwriteSpec> {
    let mut out = extra;
    out.push(TemplateOverwriteSpec {
        target: TemplateOverwriteTarget::Role("Quarantined"),
        allow: 0,
        deny: Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES,
    });
    out.push(TemplateOverwriteSpec {
        target: TemplateOverwriteTarget::Role("Jailed"),
        allow: 0,
        deny: Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES,
    });
    out
}

fn restricted_room_overwrites(
    allowed_role: &'static str,
    denied_role: &'static str,
    staff_roles: &[&'static str],
) -> Vec<TemplateOverwriteSpec> {
    let mut out = vec![
        TemplateOverwriteSpec {
            target: TemplateOverwriteTarget::Everyone,
            allow: 0,
            deny: Permissions::VIEW_CHANNEL,
        },
        TemplateOverwriteSpec {
            target: TemplateOverwriteTarget::Role(allowed_role),
            allow: BASIC_TEXT_PERMS,
            deny: 0,
        },
        TemplateOverwriteSpec {
            target: TemplateOverwriteTarget::Role(denied_role),
            allow: 0,
            deny: Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES,
        },
    ];
    for role in staff_roles {
        out.push(TemplateOverwriteSpec {
            target: TemplateOverwriteTarget::Role(role),
            allow: BASIC_TEXT_PERMS,
            deny: 0,
        });
    }
    out
}

fn ensure_security_roles(roles: &mut Vec<TemplateRoleSpec>) {
    let has = |roles: &[TemplateRoleSpec], name: &str| roles.iter().any(|r| r.name == name);
    if !has(roles, "Jailed") {
        roles.insert(0, role_spec("Jailed", 0xE67E22, true, 0));
    }
    if !has(roles, "Quarantined") {
        roles.insert(0, role_spec("Quarantined", 0xE74C3C, true, 0));
    }
    if !has(roles, "Trusted (Bypass)") {
        let insert_idx = roles.len().saturating_sub(2);
        roles.insert(
            insert_idx,
            role_spec("Trusted (Bypass)", 0x2ECC71, true, BASIC_TEXT_PERMS),
        );
    }
}

fn security_access_category(staff_roles: &[&'static str]) -> CategoryDraft {
    CategoryDraft::new("🛡️", "ಠ_ಠ", "restricted-and-tickets")
        .ch(
            "🔒",
            "ಠ_ಠ",
            "quarantine-room",
            ChannelType::GuildText,
            "Quarantined members room",
            restricted_room_overwrites("Quarantined", "Jailed", staff_roles),
        )
        .ch(
            "⚖️",
            "〒.〒",
            "jail-appeal",
            ChannelType::GuildText,
            "Jailed members appeal room",
            restricted_room_overwrites("Jailed", "Quarantined", staff_roles),
        )
        .ch(
            "🎫",
            "✧.✧",
            "tickets-panel",
            ChannelType::GuildText,
            "Support & appeal ticket panel",
            restrict_q_j(vec![]),
        )
        .ch(
            "🍯",
            "°o°",
            "honeypot",
            ChannelType::GuildText,
            "DO NOT MESSAGE HERE — Automated Honeypot Trap Channel",
            restrict_q_j(vec![]),
        )
}

fn logs_hub_category(staff_roles: &[&'static str]) -> CategoryDraft {
    let ow = || restrict_q_j(staff_only(staff_roles));
    CategoryDraft::new("📜", "#.#", "logs-hub")
        .ch(
            "🛡️",
            "ಠ_ಠ",
            "mod-log",
            ChannelType::GuildText,
            "Moderation logs (ban, kick, timeout, warn)",
            ow(),
        )
        .ch(
            "🚨",
            "°ロ°",
            "security-log",
            ChannelType::GuildText,
            "Security, anti-raid, anti-nuke & honeypot alerts",
            ow(),
        )
        .ch(
            "✉️",
            "✎.✎",
            "messages-log",
            ChannelType::GuildText,
            "Message create, edit, delete & pin logs",
            ow(),
        )
        .ch(
            "😀",
            "^‿^",
            "reactions-log",
            ChannelType::GuildText,
            "Reaction add/remove/clear logs",
            ow(),
        )
        .ch(
            "🧵",
            "≈.≈",
            "threads-log",
            ChannelType::GuildText,
            "Thread create, update, delete & member logs",
            ow(),
        )
        .ch(
            "👤",
            "•.•",
            "member-log",
            ChannelType::GuildText,
            "Member join/leave, profile, role & boost logs",
            ow(),
        )
        .ch(
            "🟢",
            "◈.◈",
            "presence-log",
            ChannelType::GuildText,
            "Presence, game, music & status logs",
            ow(),
        )
        .ch(
            "⌨️",
            "…_…",
            "typing-log",
            ChannelType::GuildText,
            "Typing start logs",
            ow(),
        )
        .ch(
            "🎙️",
            "♪.♪",
            "voice-log",
            ChannelType::GuildText,
            "Voice & stage activity logs",
            ow(),
        )
        .ch(
            "🏛️",
            "╬.╬",
            "server-log",
            ChannelType::GuildText,
            "Server, channel, role, invite & emoji logs",
            ow(),
        )
        .ch(
            "📅",
            "★.★",
            "events-log",
            ChannelType::GuildText,
            "Scheduled event & RSVP logs",
            ow(),
        )
        .ch(
            "🤖",
            "◉.◉",
            "automod-log",
            ChannelType::GuildText,
            "AutoMod rule & action logs",
            ow(),
        )
        .ch(
            "🔌",
            "∞.∞",
            "integrations-log",
            ChannelType::GuildText,
            "Webhook, integration & command audit logs",
            ow(),
        )
        .ch(
            "🗂️",
            "¶.¶",
            "tickets-logs",
            ChannelType::GuildText,
            "Ticket transcript logs (.txt & HTML)",
            ow(),
        )
}

fn finalize_template(
    id: TemplateId,
    style: TemplateStyle,
    description: &'static str,
    mut roles: Vec<TemplateRoleSpec>,
    staff_roles: &[&'static str],
    mut draft_categories: Vec<CategoryDraft>,
) -> TemplateDefinition {
    ensure_security_roles(&mut roles);
    draft_categories.push(security_access_category(staff_roles));
    draft_categories.push(logs_hub_category(staff_roles));

    let cat_count = draft_categories.len();
    let mut categories = Vec::with_capacity(cat_count);
    let mut channels = Vec::new();
    for (idx, cat) in draft_categories.into_iter().enumerate() {
        let cat_name = format_category_name(
            style,
            cat.emoji,
            cat.ascii_tag,
            cat.plain,
            idx == 0,
            idx + 1 == cat_count,
        );
        for cd in cat.channels {
            let name = format_channel_name(style, cd.kind, cd.emoji, cd.ascii_tag, cd.base_name);
            channels.push(TemplateChannelSpec {
                base_name: cd.base_name,
                name,
                kind: cd.kind,
                category: Some(cat_name.clone()),
                topic: cd.topic,
                nsfw: false,
                overwrites: cd.overwrites,
            });
        }
        categories.push(cat_name);
    }

    TemplateDefinition {
        id,
        key: id.key(),
        name: id.display_name(),
        description,
        style,
        roles,
        categories,
        channels,
    }
}

pub fn build_template(id: TemplateId) -> TemplateDefinition {
    build_template_with_style(id, TemplateStyle::Emoji)
}

pub fn build_template_with_style(id: TemplateId, style: TemplateStyle) -> TemplateDefinition {
    let ro = || restrict_q_j(read_only_for_everyone());
    let pub_ch = || restrict_q_j(vec![]);

    match id {
        TemplateId::GameStudio => {
            let staff = &["Studio Lead", "Producer / Mod"];
            let cats = vec![
                CategoryDraft::new("📢", "!", "studio-info")
                    .ch(
                        "📌",
                        ":|",
                        "welcome",
                        ChannelType::GuildText,
                        "Welcome new members",
                        ro(),
                    )
                    .ch(
                        "📜",
                        "§",
                        "rules",
                        ChannelType::GuildText,
                        "Studio & community rules",
                        ro(),
                    )
                    .ch(
                        "🏷️",
                        ":=",
                        "roles",
                        ChannelType::GuildText,
                        "Self-assignable role menus",
                        ro(),
                    )
                    .ch(
                        "📣",
                        ">>",
                        "announcements",
                        ChannelType::GuildNews,
                        "Official studio announcements",
                        ro(),
                    )
                    .ch(
                        "📝",
                        ">>",
                        "devlogs",
                        ChannelType::GuildNews,
                        "Development updates & patch notes",
                        ro(),
                    )
                    .ch(
                        "🗺️",
                        "::",
                        "roadmap",
                        ChannelType::GuildText,
                        "Upcoming milestones",
                        ro(),
                    ),
                CategoryDraft::new("💬", ":", "community")
                    .ch(
                        "💬",
                        "::",
                        "general",
                        ChannelType::GuildText,
                        "General community chat",
                        pub_ch(),
                    )
                    .ch(
                        "🎨",
                        "::",
                        "showcase",
                        ChannelType::GuildText,
                        "Fan creations and screenshots",
                        pub_ch(),
                    )
                    .ch(
                        "💭",
                        "??",
                        "feedback",
                        ChannelType::GuildForum,
                        "Gameplay & feature feedback",
                        pub_ch(),
                    )
                    .ch(
                        "🐛",
                        "[]",
                        "bug-reports",
                        ChannelType::GuildForum,
                        "Report bugs with repro steps",
                        pub_ch(),
                    )
                    .ch(
                        "🤫",
                        "**",
                        "confessions",
                        ChannelType::GuildText,
                        "Anonymous confessions",
                        pub_ch(),
                    )
                    .ch(
                        "🤖",
                        "$_",
                        "bot-commands",
                        ChannelType::GuildText,
                        "Bot commands, games & image tools",
                        pub_ch(),
                    ),
                CategoryDraft::new("🛠️", "+", "studio-internal")
                    .ch(
                        "👥",
                        "::",
                        "team-chat",
                        ChannelType::GuildText,
                        "Internal studio discussions",
                        restrict_q_j(staff_only(&[
                            "Studio Lead",
                            "Producer / Mod",
                            "Developer",
                            "Artist / Audio",
                            "QA Tester",
                        ])),
                    )
                    .ch(
                        "⚙️",
                        "::",
                        "build-updates",
                        ChannelType::GuildText,
                        "CI & nightly build notifications",
                        restrict_q_j(staff_only(&[
                            "Studio Lead",
                            "Producer / Mod",
                            "Developer",
                            "QA Tester",
                        ])),
                    ),
                CategoryDraft::new("🔊", "=", "voice")
                    .ch(
                        "🔊",
                        "~=",
                        "Community Lounge",
                        ChannelType::GuildVoice,
                        "",
                        pub_ch(),
                    )
                    .ch(
                        "💼",
                        "~=",
                        "Dev Standup",
                        ChannelType::GuildVoice,
                        "",
                        restrict_q_j(staff_only(&[
                            "Studio Lead",
                            "Producer / Mod",
                            "Developer",
                            "Artist / Audio",
                        ])),
                    )
                    .ch(
                        "🎙️",
                        "<))",
                        "Playtest Stage",
                        ChannelType::GuildStageVoice,
                        "",
                        pub_ch(),
                    ),
            ];
            finalize_template(
                id,
                style,
                "Game development studio with devlogs, QA feedback forums, internal engineering, playtest stage, and full Kekse logs/security.",
                vec![
                    role_spec("Community", 0x95A5A6, false, BASIC_TEXT_PERMS),
                    role_spec("Playtester", 0x1ABC9C, true, BASIC_TEXT_PERMS),
                    role_spec("QA Tester", 0x3498DB, true, BASIC_TEXT_PERMS),
                    role_spec("Artist / Audio", 0x9B59B6, true, BASIC_TEXT_PERMS),
                    role_spec("Developer", 0x2ECC71, true, BASIC_TEXT_PERMS),
                    role_spec("Producer / Mod", 0xE67E22, true, MOD_PERMS),
                    role_spec("Studio Lead", 0xE74C3C, true, Permissions::ADMINISTRATOR),
                ],
                staff,
                cats,
            )
        }
        TemplateId::Community => {
            let staff = &["Admin", "Moderator"];
            let cats = vec![
                CategoryDraft::new("📌", "!", "information")
                    .ch(
                        "📌",
                        ":|",
                        "welcome",
                        ChannelType::GuildText,
                        "Welcome new members",
                        ro(),
                    )
                    .ch(
                        "📜",
                        "§",
                        "rules",
                        ChannelType::GuildText,
                        "Community rules",
                        ro(),
                    )
                    .ch(
                        "🏷️",
                        ":=",
                        "roles",
                        ChannelType::GuildText,
                        "Self-assignable role menus",
                        ro(),
                    )
                    .ch(
                        "📣",
                        ">>",
                        "announcements",
                        ChannelType::GuildNews,
                        "Server news",
                        ro(),
                    ),
                CategoryDraft::new("💬", ":", "general")
                    .ch(
                        "💬",
                        "::",
                        "general",
                        ChannelType::GuildText,
                        "General chat",
                        pub_ch(),
                    )
                    .ch(
                        "🖼️",
                        "::",
                        "media",
                        ChannelType::GuildText,
                        "Images and clips",
                        pub_ch(),
                    )
                    .ch(
                        "😂",
                        "::",
                        "memes",
                        ChannelType::GuildText,
                        "Off-topic fun",
                        pub_ch(),
                    )
                    .ch(
                        "💭",
                        "??",
                        "feedback",
                        ChannelType::GuildForum,
                        "Server feedback & suggestions",
                        pub_ch(),
                    )
                    .ch(
                        "🤫",
                        "**",
                        "confessions",
                        ChannelType::GuildText,
                        "Anonymous confessions",
                        pub_ch(),
                    )
                    .ch(
                        "🤖",
                        "$_",
                        "bot-commands",
                        ChannelType::GuildText,
                        "Bot usage & mini games",
                        pub_ch(),
                    ),
                CategoryDraft::new("🛡️", "+", "staff").ch(
                    "👥",
                    "::",
                    "staff-chat",
                    ChannelType::GuildText,
                    "Private staff room",
                    restrict_q_j(staff_only(staff)),
                ),
                CategoryDraft::new("🎙️", "=", "voice")
                    .ch("🔊", "~=", "Lounge", ChannelType::GuildVoice, "", pub_ch())
                    .ch("🎵", "~=", "Music", ChannelType::GuildVoice, "", pub_ch())
                    .ch(
                        "🎙️",
                        "<))",
                        "Community Stage",
                        ChannelType::GuildStageVoice,
                        "",
                        pub_ch(),
                    ),
            ];
            finalize_template(
                id,
                style,
                "General community server with welcome, announcements, feedback forum, voice/stage, confessions, and full Kekse logs/security.",
                vec![
                    role_spec("Member", 0x95A5A6, false, BASIC_TEXT_PERMS),
                    role_spec("VIP / Supporter", 0xF1C40F, true, BASIC_TEXT_PERMS),
                    role_spec("Moderator", 0x3498DB, true, MOD_PERMS),
                    role_spec("Admin", 0xE74C3C, true, Permissions::ADMINISTRATOR),
                ],
                staff,
                cats,
            )
        }
        TemplateId::OpenSource => {
            let staff = &["Maintainer", "Core Team"];
            let cats = vec![
                CategoryDraft::new("📖", "!", "project")
                    .ch(
                        "📌",
                        ":|",
                        "welcome",
                        ChannelType::GuildText,
                        "Welcome contributors",
                        ro(),
                    )
                    .ch(
                        "📜",
                        "§",
                        "rules",
                        ChannelType::GuildText,
                        "Code of conduct",
                        ro(),
                    )
                    .ch(
                        "🏷️",
                        ":=",
                        "roles",
                        ChannelType::GuildText,
                        "Self-assignable role menus",
                        ro(),
                    )
                    .ch(
                        "📣",
                        ">>",
                        "announcements",
                        ChannelType::GuildNews,
                        "Project announcements",
                        ro(),
                    )
                    .ch(
                        "🚀",
                        ">>",
                        "releases",
                        ChannelType::GuildNews,
                        "Version releases & changelogs",
                        ro(),
                    )
                    .ch(
                        "🤝",
                        "::",
                        "contributing",
                        ChannelType::GuildText,
                        "Contribution guide",
                        ro(),
                    ),
                CategoryDraft::new("💻", ":", "engineering")
                    .ch(
                        "💬",
                        "::",
                        "general-dev",
                        ChannelType::GuildText,
                        "Engineering discussion",
                        pub_ch(),
                    )
                    .ch(
                        "❓",
                        "[]",
                        "help-and-support",
                        ChannelType::GuildForum,
                        "Community Q&A",
                        pub_ch(),
                    )
                    .ch(
                        "🧩",
                        "[]",
                        "architecture-rfc",
                        ChannelType::GuildForum,
                        "RFCs and design proposals",
                        pub_ch(),
                    )
                    .ch(
                        "💭",
                        "??",
                        "feedback",
                        ChannelType::GuildForum,
                        "Project feedback",
                        pub_ch(),
                    )
                    .ch(
                        "⚙️",
                        "::",
                        "ci-alerts",
                        ChannelType::GuildText,
                        "Build & test status",
                        ro(),
                    )
                    .ch(
                        "🤫",
                        "**",
                        "confessions",
                        ChannelType::GuildText,
                        "Anonymous confessions",
                        pub_ch(),
                    )
                    .ch(
                        "🤖",
                        "$_",
                        "bot-commands",
                        ChannelType::GuildText,
                        "Bot commands & fun",
                        pub_ch(),
                    ),
                CategoryDraft::new("🛡️", "+", "maintainers")
                    .ch(
                        "👥",
                        "::",
                        "core-internal",
                        ChannelType::GuildText,
                        "Maintainer coordination",
                        restrict_q_j(staff_only(staff)),
                    )
                    .ch(
                        "🔐",
                        "::",
                        "security-reports",
                        ChannelType::GuildText,
                        "Vulnerability triage",
                        restrict_q_j(staff_only(staff)),
                    ),
                CategoryDraft::new("🔊", "=", "calls")
                    .ch(
                        "🔊",
                        "~=",
                        "Office Hours",
                        ChannelType::GuildVoice,
                        "",
                        pub_ch(),
                    )
                    .ch(
                        "💻",
                        "~=",
                        "Pairing Room",
                        ChannelType::GuildVoice,
                        "",
                        pub_ch(),
                    )
                    .ch(
                        "🎙️",
                        "<))",
                        "Release Townhall",
                        ChannelType::GuildStageVoice,
                        "",
                        pub_ch(),
                    ),
            ];
            finalize_template(
                id,
                style,
                "Open-source & engineering team hub with RFC forums, releases, CI alerts, townhall stage, and full Kekse logs/security.",
                vec![
                    role_spec("User", 0x95A5A6, false, BASIC_TEXT_PERMS),
                    role_spec("Triage", 0x1ABC9C, true, BASIC_TEXT_PERMS),
                    role_spec("Contributor", 0x2ECC71, true, BASIC_TEXT_PERMS),
                    role_spec("Core Team", 0x3498DB, true, MOD_PERMS),
                    role_spec("Maintainer", 0xE74C3C, true, Permissions::ADMINISTRATOR),
                ],
                staff,
                cats,
            )
        }
        TemplateId::Foundation => {
            let staff = &["Board / Yönetim", "Coordinator"];
            let cats = vec![
                CategoryDraft::new("🏛️", "!", "kurumsal-bilgi")
                    .ch(
                        "📌",
                        ":|",
                        "welcome",
                        ChannelType::GuildText,
                        "Hoş geldiniz",
                        ro(),
                    )
                    .ch(
                        "📜",
                        "§",
                        "rules",
                        ChannelType::GuildText,
                        "Vakıf kuralları ve tüzük",
                        ro(),
                    )
                    .ch(
                        "🏷️",
                        ":=",
                        "roles",
                        ChannelType::GuildText,
                        "Rol seçim menüsü",
                        ro(),
                    )
                    .ch(
                        "📣",
                        ">>",
                        "duyurular",
                        ChannelType::GuildNews,
                        "Resmi vakıf duyuruları",
                        ro(),
                    )
                    .ch(
                        "🗓️",
                        "::",
                        "etkinlik-takvimi",
                        ChannelType::GuildText,
                        "Yaklaşan etkinlikler",
                        ro(),
                    ),
                CategoryDraft::new("🤝", ":", "topluluk-ve-gonulluler")
                    .ch(
                        "💬",
                        "::",
                        "genel-sohbet",
                        ChannelType::GuildText,
                        "Topluluk sohbeti",
                        pub_ch(),
                    )
                    .ch(
                        "📋",
                        "::",
                        "gönüllü-koordinasyon",
                        ChannelType::GuildText,
                        "Gönüllü görev dağılımı",
                        pub_ch(),
                    )
                    .ch(
                        "📂",
                        "[]",
                        "projeler",
                        ChannelType::GuildForum,
                        "Aktif vakıf projeleri",
                        pub_ch(),
                    )
                    .ch(
                        "💭",
                        "??",
                        "feedback",
                        ChannelType::GuildForum,
                        "Öneri ve geri bildirim",
                        pub_ch(),
                    )
                    .ch(
                        "🤫",
                        "**",
                        "confessions",
                        ChannelType::GuildText,
                        "Anonim itiraflar",
                        pub_ch(),
                    )
                    .ch(
                        "🤖",
                        "$_",
                        "bot-commands",
                        ChannelType::GuildText,
                        "Bot komutları",
                        pub_ch(),
                    ),
                CategoryDraft::new("🗂️", "+", "yonetim")
                    .ch(
                        "👥",
                        "::",
                        "yönetim-kurulu",
                        ChannelType::GuildText,
                        "Yönetim kurulu kanalı",
                        restrict_q_j(staff_only(staff)),
                    )
                    .ch(
                        "💰",
                        "::",
                        "finans-ve-sponsorluk",
                        ChannelType::GuildText,
                        "Bütçe ve sponsorluk",
                        restrict_q_j(staff_only(&["Board / Yönetim"])),
                    ),
                CategoryDraft::new("🎙️", "=", "toplanti")
                    .ch(
                        "🎙️",
                        "<))",
                        "Genel Kurul",
                        ChannelType::GuildStageVoice,
                        "",
                        pub_ch(),
                    )
                    .ch(
                        "🔊",
                        "~=",
                        "Çalışma Odası",
                        ChannelType::GuildVoice,
                        "",
                        pub_ch(),
                    ),
            ];
            finalize_template(
                id,
                style,
                "Foundation & non-profit layout with board rooms, volunteer forums, general assembly stage, and full Kekse logs/security.",
                vec![
                    role_spec("Member", 0x95A5A6, false, BASIC_TEXT_PERMS),
                    role_spec("Donor / Destekçi", 0xF1C40F, true, BASIC_TEXT_PERMS),
                    role_spec("Volunteer / Gönüllü", 0x2ECC71, true, BASIC_TEXT_PERMS),
                    role_spec("Coordinator", 0x3498DB, true, MOD_PERMS),
                    role_spec("Board / Yönetim", 0xE74C3C, true, Permissions::ADMINISTRATOR),
                ],
                staff,
                cats,
            )
        }
        TemplateId::GamingClan => {
            let staff = &["Clan Leader", "Officer / Coach"];
            let cats = vec![
                CategoryDraft::new("🏆", "!", "klan-bilgi")
                    .ch(
                        "📌",
                        ":|",
                        "welcome",
                        ChannelType::GuildText,
                        "Klana hoş geldin",
                        ro(),
                    )
                    .ch(
                        "📜",
                        "§",
                        "rules",
                        ChannelType::GuildText,
                        "Klan kuralları",
                        ro(),
                    )
                    .ch(
                        "🏷️",
                        ":=",
                        "roles",
                        ChannelType::GuildText,
                        "Rol seçim menüsü",
                        ro(),
                    )
                    .ch(
                        "📣",
                        ">>",
                        "duyurular",
                        ChannelType::GuildNews,
                        "Klan ve turnuva duyuruları",
                        ro(),
                    )
                    .ch(
                        "📊",
                        ">>",
                        "turnuva-sonuçları",
                        ChannelType::GuildNews,
                        "Maç skorları",
                        ro(),
                    ),
                CategoryDraft::new("🎮", ":", "oyun-ve-lfg")
                    .ch(
                        "💬",
                        "::",
                        "genel-sohbet",
                        ChannelType::GuildText,
                        "Genel sohbet",
                        pub_ch(),
                    )
                    .ch(
                        "🔍",
                        "::",
                        "takım-arama-lfg",
                        ChannelType::GuildText,
                        "Oyuncu ve takım arama",
                        pub_ch(),
                    )
                    .ch(
                        "🎬",
                        "::",
                        "klipler-ve-highlights",
                        ChannelType::GuildText,
                        "En iyi anlar",
                        pub_ch(),
                    )
                    .ch(
                        "🧠",
                        "[]",
                        "taktik-analiz",
                        ChannelType::GuildForum,
                        "Harita ve strateji tartışmaları",
                        pub_ch(),
                    )
                    .ch(
                        "💭",
                        "??",
                        "feedback",
                        ChannelType::GuildForum,
                        "Klan geri bildirim",
                        pub_ch(),
                    )
                    .ch(
                        "🤫",
                        "**",
                        "confessions",
                        ChannelType::GuildText,
                        "Anonim itiraflar",
                        pub_ch(),
                    )
                    .ch(
                        "🤖",
                        "$_",
                        "bot-commands",
                        ChannelType::GuildText,
                        "Bot komutları & oyunlar",
                        pub_ch(),
                    ),
                CategoryDraft::new("🛡️", "+", "yonetim")
                    .ch(
                        "👥",
                        "::",
                        "officer-chat",
                        ChannelType::GuildText,
                        "Yönetici ve koç kanalı",
                        restrict_q_j(staff_only(staff)),
                    )
                    .ch(
                        "📅",
                        "::",
                        "scrim-planlama",
                        ChannelType::GuildText,
                        "Antrenman maçı takvimi",
                        restrict_q_j(staff_only(&[
                            "Clan Leader",
                            "Officer / Coach",
                            "Pro Roster",
                        ])),
                    ),
                CategoryDraft::new("🔊", "=", "ses-kanallari")
                    .ch("🔊", "~=", "Lobby 1", ChannelType::GuildVoice, "", pub_ch())
                    .ch(
                        "⚔️",
                        "~=",
                        "Scrim Room A",
                        ChannelType::GuildVoice,
                        "",
                        pub_ch(),
                    )
                    .ch(
                        "⚔️",
                        "~=",
                        "Scrim Room B",
                        ChannelType::GuildVoice,
                        "",
                        pub_ch(),
                    )
                    .ch(
                        "🎙️",
                        "<))",
                        "Watch Party",
                        ChannelType::GuildStageVoice,
                        "",
                        pub_ch(),
                    ),
            ];
            finalize_template(
                id,
                style,
                "Gaming clan & esports server with LFG, scrim planning, tactical forums, watch party stage, and full Kekse logs/security.",
                vec![
                    role_spec("Clan Member", 0x95A5A6, false, BASIC_TEXT_PERMS),
                    role_spec("Academy", 0x1ABC9C, true, BASIC_TEXT_PERMS),
                    role_spec("Pro Roster", 0x9B59B6, true, BASIC_TEXT_PERMS),
                    role_spec("Officer / Coach", 0x3498DB, true, MOD_PERMS),
                    role_spec("Clan Leader", 0xE74C3C, true, Permissions::ADMINISTRATOR),
                ],
                staff,
                cats,
            )
        }
        TemplateId::Roleplay => {
            let staff = &["Game Master / Admin", "Lorekeeper / Mod"];
            let cats = vec![
                CategoryDraft::new("📜", "!", "evren-ve-kurallar")
                    .ch(
                        "📌",
                        ":|",
                        "welcome",
                        ChannelType::GuildText,
                        "Evrene hoş geldiniz",
                        ro(),
                    )
                    .ch(
                        "📜",
                        "§",
                        "rules",
                        ChannelType::GuildText,
                        "Roleplay kuralları",
                        ro(),
                    )
                    .ch(
                        "🏷️",
                        ":=",
                        "roles",
                        ChannelType::GuildText,
                        "Rol seçim menüsü",
                        ro(),
                    )
                    .ch(
                        "📣",
                        ">>",
                        "lore-announcements",
                        ChannelType::GuildNews,
                        "Evren güncellemeleri",
                        ro(),
                    )
                    .ch(
                        "📖",
                        "::",
                        "dünya-tarihi",
                        ChannelType::GuildText,
                        "Evren kronolojisi",
                        ro(),
                    )
                    .ch(
                        "✍️",
                        "[]",
                        "karakter-onay",
                        ChannelType::GuildForum,
                        "Karakter başvuruları",
                        pub_ch(),
                    ),
                CategoryDraft::new("🗺️", ":", "in-character-ic")
                    .ch(
                        "🏰",
                        "::",
                        "başkent-meydanı",
                        ChannelType::GuildText,
                        "IC ana meydan",
                        pub_ch(),
                    )
                    .ch(
                        "🍺",
                        "::",
                        "han-taverna",
                        ChannelType::GuildText,
                        "IC han sohbeti",
                        pub_ch(),
                    )
                    .ch(
                        "🌲",
                        "::",
                        "orman-sınırı",
                        ChannelType::GuildText,
                        "Keşif bölgesi",
                        pub_ch(),
                    ),
                CategoryDraft::new("💭", ":", "out-of-character-ooc")
                    .ch(
                        "💬",
                        "::",
                        "ooc-sohbet",
                        ChannelType::GuildText,
                        "Karakter dışı sohbet",
                        pub_ch(),
                    )
                    .ch(
                        "🎨",
                        "::",
                        "sanat-ve-haritalar",
                        ChannelType::GuildText,
                        "Karakter çizimleri ve haritalar",
                        pub_ch(),
                    )
                    .ch(
                        "💭",
                        "??",
                        "feedback",
                        ChannelType::GuildForum,
                        "Evren & RP önerileri",
                        pub_ch(),
                    )
                    .ch(
                        "🤫",
                        "**",
                        "confessions",
                        ChannelType::GuildText,
                        "Anonim itiraflar",
                        pub_ch(),
                    )
                    .ch(
                        "🤖",
                        "$_",
                        "bot-commands",
                        ChannelType::GuildText,
                        "Bot komutları & zarlar",
                        pub_ch(),
                    ),
                CategoryDraft::new("🛡️", "+", "gm-alani").ch(
                    "👥",
                    "::",
                    "gm-planlama",
                    ChannelType::GuildText,
                    "Senaryo planlama",
                    restrict_q_j(staff_only(&[
                        "Game Master / Admin",
                        "Lorekeeper / Mod",
                        "Storyteller",
                    ])),
                ),
                CategoryDraft::new("🎙️", "=", "ses")
                    .ch(
                        "🎲",
                        "~=",
                        "RP Masa 1",
                        ChannelType::GuildVoice,
                        "",
                        pub_ch(),
                    )
                    .ch(
                        "🔊",
                        "~=",
                        "OOC Lounge",
                        ChannelType::GuildVoice,
                        "",
                        pub_ch(),
                    )
                    .ch(
                        "🎙️",
                        "<))",
                        "Büyük Meclis (IC)",
                        ChannelType::GuildStageVoice,
                        "",
                        pub_ch(),
                    ),
            ];
            finalize_template(
                id,
                style,
                "Roleplay & world-building server with lore, IC/OOC separation, character approval forum, stage, and full Kekse logs/security.",
                vec![
                    role_spec("Wanderer", 0x95A5A6, false, BASIC_TEXT_PERMS),
                    role_spec("Verified Character", 0x2ECC71, true, BASIC_TEXT_PERMS),
                    role_spec("Storyteller", 0x9B59B6, true, BASIC_TEXT_PERMS),
                    role_spec("Lorekeeper / Mod", 0x3498DB, true, MOD_PERMS),
                    role_spec("Game Master / Admin", 0xE74C3C, true, Permissions::ADMINISTRATOR),
                ],
                staff,
                cats,
            )
        }
        TemplateId::CreatorHub => {
            let staff = &["Creator / Admin", "Mod Ekibi"];
            let cats = vec![
                CategoryDraft::new("📺", "!", "yayin-ve-sosyal")
                    .ch(
                        "📌",
                        ":|",
                        "welcome",
                        ChannelType::GuildText,
                        "Hoş geldiniz",
                        ro(),
                    )
                    .ch(
                        "📜",
                        "§",
                        "rules",
                        ChannelType::GuildText,
                        "Sunucu kuralları",
                        ro(),
                    )
                    .ch(
                        "🏷️",
                        ":=",
                        "roles",
                        ChannelType::GuildText,
                        "Rol seçim menüsü",
                        ro(),
                    )
                    .ch(
                        "🔴",
                        ">>",
                        "canlı-yayın-bildirim",
                        ChannelType::GuildNews,
                        "Yayın açıldığında bildirimler",
                        ro(),
                    )
                    .ch(
                        "📣",
                        ">>",
                        "duyurular",
                        ChannelType::GuildNews,
                        "Kanal duyuruları",
                        ro(),
                    ),
                CategoryDraft::new("💬", ":", "topluluk")
                    .ch(
                        "💬",
                        "::",
                        "sohbet",
                        ChannelType::GuildText,
                        "Genel sohbet",
                        pub_ch(),
                    )
                    .ch(
                        "💡",
                        "[]",
                        "yayın-önerileri",
                        ChannelType::GuildForum,
                        "İçerik fikirleri",
                        pub_ch(),
                    )
                    .ch(
                        "🎨",
                        "::",
                        "fan-art",
                        ChannelType::GuildText,
                        "Topluluk çizimleri",
                        pub_ch(),
                    )
                    .ch(
                        "🎬",
                        "::",
                        "klipler",
                        ChannelType::GuildText,
                        "Yayın klipleri",
                        pub_ch(),
                    )
                    .ch(
                        "💭",
                        "??",
                        "feedback",
                        ChannelType::GuildForum,
                        "Topluluk geri bildirim",
                        pub_ch(),
                    )
                    .ch(
                        "🤫",
                        "**",
                        "confessions",
                        ChannelType::GuildText,
                        "Anonim itiraflar",
                        pub_ch(),
                    )
                    .ch(
                        "🤖",
                        "$_",
                        "bot-commands",
                        ChannelType::GuildText,
                        "Bot komutları",
                        pub_ch(),
                    ),
                CategoryDraft::new("⭐", "*", "abone-ozel").ch(
                    "💎",
                    "::",
                    "abone-sohbet",
                    ChannelType::GuildText,
                    "Abone ve VIP alanı",
                    restrict_q_j(staff_only(&[
                        "Creator / Admin",
                        "Mod Ekibi",
                        "Subscriber / Abone",
                        "VIP",
                    ])),
                ),
                CategoryDraft::new("🛡️", "+", "moderator").ch(
                    "👥",
                    "::",
                    "mod-odası",
                    ChannelType::GuildText,
                    "Moderatör iletişimi",
                    restrict_q_j(staff_only(staff)),
                ),
                CategoryDraft::new("🔊", "=", "ses")
                    .ch(
                        "⏳",
                        "~=",
                        "Yayın Bekleme",
                        ChannelType::GuildVoice,
                        "",
                        pub_ch(),
                    )
                    .ch(
                        "🔊",
                        "~=",
                        "Topluluk Sohbet",
                        ChannelType::GuildVoice,
                        "",
                        pub_ch(),
                    )
                    .ch(
                        "🎙️",
                        "<))",
                        "Stage Q&A",
                        ChannelType::GuildStageVoice,
                        "",
                        pub_ch(),
                    ),
            ];
            finalize_template(
                id,
                style,
                "Streamer & content creator hub with live alerts, subscriber lounge, suggestion forum, Q&A stage, and full Kekse logs/security.",
                vec![
                    role_spec("Follower", 0x95A5A6, false, BASIC_TEXT_PERMS),
                    role_spec("VIP", 0xE91E63, true, BASIC_TEXT_PERMS),
                    role_spec("Subscriber / Abone", 0x9B59B6, true, BASIC_TEXT_PERMS),
                    role_spec("Mod Ekibi", 0x3498DB, true, MOD_PERMS),
                    role_spec("Creator / Admin", 0xE74C3C, true, Permissions::ADMINISTRATOR),
                ],
                staff,
                cats,
            )
        }
        TemplateId::Education => {
            let staff = &["Eğitmen / Admin", "Asistan / Mod"];
            let cats = vec![
                CategoryDraft::new("📚", "!", "duyuru-ve-mufredat")
                    .ch(
                        "📌",
                        ":|",
                        "welcome",
                        ChannelType::GuildText,
                        "Hoş geldiniz",
                        ro(),
                    )
                    .ch(
                        "📜",
                        "§",
                        "rules",
                        ChannelType::GuildText,
                        "Çalışma kuralları",
                        ro(),
                    )
                    .ch(
                        "🏷️",
                        ":=",
                        "roles",
                        ChannelType::GuildText,
                        "Rol seçim menüsü",
                        ro(),
                    )
                    .ch(
                        "📣",
                        ">>",
                        "ders-duyuruları",
                        ChannelType::GuildNews,
                        "Ders saatleri ve duyurular",
                        ro(),
                    )
                    .ch(
                        "📎",
                        "::",
                        "kaynaklar",
                        ChannelType::GuildText,
                        "Ders notları ve bağlantılar",
                        ro(),
                    ),
                CategoryDraft::new("✏️", ":", "ders-ve-soru-cevap")
                    .ch(
                        "💬",
                        "::",
                        "genel-çalışma",
                        ChannelType::GuildText,
                        "Genel sohbet",
                        pub_ch(),
                    )
                    .ch(
                        "❓",
                        "[]",
                        "soru-cevap",
                        ChannelType::GuildForum,
                        "Ders soruları",
                        pub_ch(),
                    )
                    .ch(
                        "📂",
                        "::",
                        "proje-paylaşımı",
                        ChannelType::GuildText,
                        "Öğrenci projeleri",
                        pub_ch(),
                    )
                    .ch(
                        "💭",
                        "??",
                        "feedback",
                        ChannelType::GuildForum,
                        "Ders & sunucu geri bildirimi",
                        pub_ch(),
                    )
                    .ch(
                        "🤫",
                        "**",
                        "confessions",
                        ChannelType::GuildText,
                        "Anonim itiraflar",
                        pub_ch(),
                    )
                    .ch(
                        "🤖",
                        "$_",
                        "bot-commands",
                        ChannelType::GuildText,
                        "Bot komutları",
                        pub_ch(),
                    ),
                CategoryDraft::new("🛡️", "+", "egitmen-odasi").ch(
                    "👥",
                    "::",
                    "eğitmen-sohbet",
                    ChannelType::GuildText,
                    "Eğitmen ve asistan odası",
                    restrict_q_j(staff_only(&["Eğitmen / Admin", "Asistan / Mod", "Mentor"])),
                ),
                CategoryDraft::new("🎧", "=", "calisma-odalari")
                    .ch(
                        "🍅",
                        "~=",
                        "Sessiz Çalışma (Pomodoro)",
                        ChannelType::GuildVoice,
                        "",
                        pub_ch(),
                    )
                    .ch(
                        "👥",
                        "~=",
                        "Grup Çalışması 1",
                        ChannelType::GuildVoice,
                        "",
                        pub_ch(),
                    )
                    .ch(
                        "🎙️",
                        "<))",
                        "Seminer Salonu",
                        ChannelType::GuildStageVoice,
                        "",
                        pub_ch(),
                    ),
            ];
            finalize_template(
                id,
                style,
                "Education & study server with curriculum announcements, Q&A forum, Pomodoro rooms, seminar stage, and full Kekse logs/security.",
                vec![
                    role_spec("Öğrenci", 0x95A5A6, false, BASIC_TEXT_PERMS),
                    role_spec("Mentor", 0x2ECC71, true, BASIC_TEXT_PERMS),
                    role_spec("Asistan / Mod", 0x3498DB, true, MOD_PERMS),
                    role_spec("Eğitmen / Admin", 0xE74C3C, true, Permissions::ADMINISTRATOR),
                ],
                staff,
                cats,
            )
        }
        TemplateId::SaasSupport => {
            let staff = &["Founder / Admin", "Support Lead"];
            let cats = vec![
                CategoryDraft::new("📣", "!", "urun-ve-durum")
                    .ch(
                        "📌",
                        ":|",
                        "welcome",
                        ChannelType::GuildText,
                        "Welcome",
                        ro(),
                    )
                    .ch(
                        "📜",
                        "§",
                        "rules",
                        ChannelType::GuildText,
                        "Support guidelines",
                        ro(),
                    )
                    .ch(
                        "🏷️",
                        ":=",
                        "roles",
                        ChannelType::GuildText,
                        "Self-assignable role menus",
                        ro(),
                    )
                    .ch(
                        "🚀",
                        ">>",
                        "product-updates",
                        ChannelType::GuildNews,
                        "Release notes & updates",
                        ro(),
                    )
                    .ch(
                        "🟢",
                        ">>",
                        "status-and-incidents",
                        ChannelType::GuildNews,
                        "Service status alerts",
                        ro(),
                    ),
                CategoryDraft::new("🛟", ":", "destek-ve-geri-bildirim")
                    .ch(
                        "💬",
                        "::",
                        "general",
                        ChannelType::GuildText,
                        "General product chat",
                        pub_ch(),
                    )
                    .ch(
                        "❓",
                        "[]",
                        "community-help",
                        ChannelType::GuildForum,
                        "Peer & staff help forum",
                        pub_ch(),
                    )
                    .ch(
                        "💡",
                        "[]",
                        "feature-requests",
                        ChannelType::GuildForum,
                        "Vote & suggest features",
                        pub_ch(),
                    )
                    .ch(
                        "🐛",
                        "[]",
                        "bug-reports",
                        ChannelType::GuildForum,
                        "Report defects",
                        pub_ch(),
                    )
                    .ch(
                        "💭",
                        "??",
                        "feedback",
                        ChannelType::GuildText,
                        "Product feedback",
                        pub_ch(),
                    )
                    .ch(
                        "🤫",
                        "**",
                        "confessions",
                        ChannelType::GuildText,
                        "Anonymous confessions",
                        pub_ch(),
                    )
                    .ch(
                        "🤖",
                        "$_",
                        "bot-commands",
                        ChannelType::GuildText,
                        "Bot commands",
                        pub_ch(),
                    ),
                CategoryDraft::new("🔧", "+", "support-internal").ch(
                    "📋",
                    "::",
                    "triage-queue",
                    ChannelType::GuildText,
                    "Internal triage queue",
                    restrict_q_j(staff_only(&[
                        "Founder / Admin",
                        "Support Lead",
                        "Support Engineer",
                    ])),
                ),
                CategoryDraft::new("🔊", "=", "calls")
                    .ch(
                        "🎙️",
                        "<))",
                        "Customer Office Hours",
                        ChannelType::GuildStageVoice,
                        "",
                        pub_ch(),
                    )
                    .ch(
                        "👥",
                        "~=",
                        "Support Sync",
                        ChannelType::GuildVoice,
                        "",
                        restrict_q_j(staff_only(&[
                            "Founder / Admin",
                            "Support Lead",
                            "Support Engineer",
                        ])),
                    ),
            ];
            finalize_template(
                id,
                style,
                "SaaS & product support server with status announcements, help/feature/bug forums, office hours stage, and full Kekse logs/security.",
                vec![
                    role_spec("User", 0x95A5A6, false, BASIC_TEXT_PERMS),
                    role_spec("Customer / Pro", 0xF1C40F, true, BASIC_TEXT_PERMS),
                    role_spec("Support Engineer", 0x2ECC71, true, BASIC_TEXT_PERMS),
                    role_spec("Support Lead", 0x3498DB, true, MOD_PERMS),
                    role_spec("Founder / Admin", 0xE74C3C, true, Permissions::ADMINISTRATOR),
                ],
                staff,
                cats,
            )
        }
        TemplateId::EventTournament => {
            let staff = &["Organizer / Admin", "Referee / Hakem"];
            let cats = vec![
                CategoryDraft::new("📣", "!", "turnuva-merkezi")
                    .ch(
                        "📌",
                        ":|",
                        "welcome",
                        ChannelType::GuildText,
                        "Turnuvaya hoş geldiniz",
                        ro(),
                    )
                    .ch(
                        "📜",
                        "§",
                        "rules",
                        ChannelType::GuildText,
                        "Resmi kurallar",
                        ro(),
                    )
                    .ch(
                        "🏷️",
                        ":=",
                        "roles",
                        ChannelType::GuildText,
                        "Rol seçim menüsü",
                        ro(),
                    )
                    .ch(
                        "📣",
                        ">>",
                        "duyurular",
                        ChannelType::GuildNews,
                        "Turnuva duyuruları",
                        ro(),
                    )
                    .ch(
                        "🗂️",
                        "::",
                        "fikstür-ve-bracket",
                        ChannelType::GuildText,
                        "Eşleşmeler ve program",
                        ro(),
                    )
                    .ch(
                        "🏆",
                        ">>",
                        "sonuçlar",
                        ChannelType::GuildNews,
                        "Resmi maç sonuçları",
                        ro(),
                    ),
                CategoryDraft::new("⚔️", ":", "katilimci-alani")
                    .ch(
                        "💬",
                        "::",
                        "genel-sohbet",
                        ChannelType::GuildText,
                        "Turnuva sohbeti",
                        pub_ch(),
                    )
                    .ch(
                        "✅",
                        "::",
                        "takım-check-in",
                        ChannelType::GuildText,
                        "Maç öncesi yoklama",
                        pub_ch(),
                    )
                    .ch(
                        "👑",
                        "::",
                        "kaptan-iletişim",
                        ChannelType::GuildText,
                        "Takım kaptanları ve hakemler",
                        restrict_q_j(staff_only(&[
                            "Organizer / Admin",
                            "Referee / Hakem",
                            "Team Captain",
                        ])),
                    )
                    .ch(
                        "⚖️",
                        "[]",
                        "itiraz-destek",
                        ChannelType::GuildForum,
                        "Maç itirazları",
                        pub_ch(),
                    )
                    .ch(
                        "💭",
                        "??",
                        "feedback",
                        ChannelType::GuildForum,
                        "Turnuva geri bildirimi",
                        pub_ch(),
                    )
                    .ch(
                        "🤫",
                        "**",
                        "confessions",
                        ChannelType::GuildText,
                        "Anonim itiraflar",
                        pub_ch(),
                    )
                    .ch(
                        "🤖",
                        "$_",
                        "bot-commands",
                        ChannelType::GuildText,
                        "Bot komutları",
                        pub_ch(),
                    ),
                CategoryDraft::new("🛡️", "+", "hakem-ve-organizasyon").ch(
                    "👥",
                    "::",
                    "hakem-odası",
                    ChannelType::GuildText,
                    "Hakem karar kanalı",
                    restrict_q_j(staff_only(staff)),
                ),
                CategoryDraft::new("🎙️", "=", "sahne-ve-mac-odalari")
                    .ch(
                        "🎙️",
                        "<))",
                        "Ana Yayın Sahnesi",
                        ChannelType::GuildStageVoice,
                        "",
                        pub_ch(),
                    )
                    .ch("🔵", "~=", "Takım A", ChannelType::GuildVoice, "", pub_ch())
                    .ch("🔴", "~=", "Takım B", ChannelType::GuildVoice, "", pub_ch()),
            ];
            finalize_template(
                id,
                style,
                "Event & tournament server with brackets, check-in, disputes forum, main broadcast stage, and full Kekse logs/security.",
                vec![
                    role_spec("Spectator", 0x95A5A6, false, BASIC_TEXT_PERMS),
                    role_spec("Competitor", 0x2ECC71, true, BASIC_TEXT_PERMS),
                    role_spec("Team Captain", 0xF1C40F, true, BASIC_TEXT_PERMS),
                    role_spec("Referee / Hakem", 0x3498DB, true, MOD_PERMS),
                    role_spec("Organizer / Admin", 0xE74C3C, true, Permissions::ADMINISTRATOR),
                ],
                staff,
                cats,
            )
        }
        TemplateId::Labs => {
            let staff = &["Lab Lead", "Researcher / Mod"];
            let cats = vec![
                CategoryDraft::new("🧪", "¶.¶", "labs-home")
                    .ch(
                        "📌",
                        ":|",
                        "welcome",
                        ChannelType::GuildText,
                        "Welcome to LABS — experimental playground",
                        ro(),
                    )
                    .ch(
                        "📜",
                        "§",
                        "rules",
                        ChannelType::GuildText,
                        "Lab participation rules",
                        ro(),
                    )
                    .ch(
                        "🏷️",
                        ":=",
                        "roles",
                        ChannelType::GuildText,
                        "Opt-in experiment & track roles",
                        ro(),
                    )
                    .ch(
                        "📣",
                        ">>",
                        "featured-experiments",
                        ChannelType::GuildNews,
                        "New Google-Labs-style experiment launches",
                        ro(),
                    )
                    .ch(
                        "🎓",
                        ">>",
                        "graduated-projects",
                        ChannelType::GuildNews,
                        "Experiments graduated to production",
                        ro(),
                    )
                    .ch(
                        "🪦",
                        ">>",
                        "sunset-and-graveyard",
                        ChannelType::GuildNews,
                        "Retired experiments & post-mortems",
                        ro(),
                    ),
                CategoryDraft::new("⚗️", "o.O", "experiment-tracks")
                    .ch(
                        "🗂️",
                        "[]",
                        "experiments-directory",
                        ChannelType::GuildForum,
                        "Directory of all active experiments",
                        pub_ch(),
                    )
                    .ch(
                        "🤖",
                        "::",
                        "ai-and-prompt-lab",
                        ChannelType::GuildText,
                        "AI, LLM & NotebookLM-style experiments",
                        pub_ch(),
                    )
                    .ch(
                        "🎨",
                        "::",
                        "search-and-ui-labs",
                        ChannelType::GuildText,
                        "UI/UX & search prototypes",
                        pub_ch(),
                    )
                    .ch(
                        "🎧",
                        "::",
                        "audio-and-media-labs",
                        ChannelType::GuildText,
                        "Audio, image & video experiments",
                        pub_ch(),
                    )
                    .ch(
                        "🏳️",
                        "::",
                        "early-access-beta",
                        ChannelType::GuildText,
                        "Waitlists, feature flags & beta drops",
                        pub_ch(),
                    ),
                CategoryDraft::new("💬", ":", "community-and-feedback")
                    .ch(
                        "💬",
                        "::",
                        "general-lab",
                        ChannelType::GuildText,
                        "General lab discussion",
                        pub_ch(),
                    )
                    .ch(
                        "💭",
                        "[]",
                        "feedback",
                        ChannelType::GuildForum,
                        "Experiment surveys & structured feedback",
                        pub_ch(),
                    )
                    .ch(
                        "🐛",
                        "[]",
                        "bug-bash",
                        ChannelType::GuildForum,
                        "Bug bashes & reproduction steps",
                        pub_ch(),
                    )
                    .ch(
                        "🤫",
                        "**",
                        "confessions",
                        ChannelType::GuildText,
                        "Anonymous confessions",
                        pub_ch(),
                    )
                    .ch(
                        "🤖",
                        "$_",
                        "bot-commands",
                        ChannelType::GuildText,
                        "Bot commands, games & media tools",
                        pub_ch(),
                    ),
                CategoryDraft::new("🧰", "+", "labs-internal")
                    .ch(
                        "👥",
                        "::",
                        "researchers-chat",
                        ChannelType::GuildText,
                        "Internal researcher sync",
                        restrict_q_j(staff_only(staff)),
                    )
                    .ch(
                        "📊",
                        "::",
                        "experiment-metrics",
                        ChannelType::GuildText,
                        "Retention, opt-in & telemetry reviews",
                        restrict_q_j(staff_only(staff)),
                    )
                    .ch(
                        "🚦",
                        "::",
                        "release-gates",
                        ChannelType::GuildText,
                        "Graduate or sunset decisions",
                        restrict_q_j(staff_only(staff)),
                    ),
                CategoryDraft::new("🎙️", "=", "labs-stages-and-voice")
                    .ch(
                        "🎙️",
                        "<))",
                        "Demo Day Stage",
                        ChannelType::GuildStageVoice,
                        "",
                        pub_ch(),
                    )
                    .ch(
                        "🧠",
                        "~=",
                        "Brainstorm Room",
                        ChannelType::GuildVoice,
                        "",
                        pub_ch(),
                    )
                    .ch(
                        "🧪",
                        "~=",
                        "Playtest Pod",
                        ChannelType::GuildVoice,
                        "",
                        pub_ch(),
                    ),
            ];
            finalize_template(
                id,
                style,
                "Google Labs inspired experimental hub with featured/graduated/sunset announcements, experiment directory forum, AI/UI/media tracks, and full Kekse logs/security.",
                vec![
                    role_spec("Explorer", 0x95A5A6, false, BASIC_TEXT_PERMS),
                    role_spec("Beta Tester", 0x1ABC9C, true, BASIC_TEXT_PERMS),
                    role_spec("Experimenter", 0x9B59B6, true, BASIC_TEXT_PERMS),
                    role_spec("Researcher / Mod", 0x3498DB, true, MOD_PERMS),
                    role_spec("Lab Lead", 0xE74C3C, true, Permissions::ADMINISTRATOR),
                ],
                staff,
                cats,
            )
        }
        TemplateId::CybersecLab => {
            let staff = &["CISO / Admin", "SOC Analyst"];
            let cats = vec![
                CategoryDraft::new("🔐", "§", "cybersec-hub")
                    .ch(
                        "📌",
                        ":|",
                        "welcome",
                        ChannelType::GuildText,
                        "Welcome to CyberSec Lab",
                        ro(),
                    )
                    .ch(
                        "📜",
                        "§",
                        "rules",
                        ChannelType::GuildText,
                        "Responsible disclosure & lab rules",
                        ro(),
                    )
                    .ch(
                        "🏷️",
                        ":=",
                        "roles",
                        ChannelType::GuildText,
                        "Red/Blue team & CTF role selection",
                        ro(),
                    )
                    .ch(
                        "🏁",
                        ">>",
                        "ctf-announcements",
                        ChannelType::GuildNews,
                        "CTF events & schedules",
                        ro(),
                    )
                    .ch(
                        "🚨",
                        ">>",
                        "cve-alerts",
                        ChannelType::GuildNews,
                        "Critical CVE & patch alerts",
                        ro(),
                    )
                    .ch(
                        "📡",
                        ">>",
                        "threat-intel",
                        ChannelType::GuildNews,
                        "Threat intelligence feeds",
                        ro(),
                    ),
                CategoryDraft::new("⚔️", ">", "operations-and-ctf")
                    .ch(
                        "💬",
                        "::",
                        "general-sec",
                        ChannelType::GuildText,
                        "General security chat",
                        pub_ch(),
                    )
                    .ch(
                        "📝",
                        "[]",
                        "ctf-writeups",
                        ChannelType::GuildForum,
                        "CTF challenge writeups",
                        pub_ch(),
                    )
                    .ch(
                        "🐞",
                        "[]",
                        "bug-bounty-reports",
                        ChannelType::GuildForum,
                        "Bug bounty discussions",
                        pub_ch(),
                    )
                    .ch(
                        "⚔️",
                        "::",
                        "red-vs-blue",
                        ChannelType::GuildText,
                        "Purple team exercises",
                        pub_ch(),
                    )
                    .ch(
                        "🧬",
                        "::",
                        "malware-sandbox",
                        ChannelType::GuildText,
                        "Static/dynamic analysis notes (no live payloads!)",
                        pub_ch(),
                    )
                    .ch(
                        "💭",
                        "??",
                        "feedback",
                        ChannelType::GuildText,
                        "Lab feedback",
                        pub_ch(),
                    )
                    .ch(
                        "🤫",
                        "**",
                        "confessions",
                        ChannelType::GuildText,
                        "Anonymous confessions",
                        pub_ch(),
                    )
                    .ch(
                        "🤖",
                        "$_",
                        "bot-commands",
                        ChannelType::GuildText,
                        "Bot commands",
                        pub_ch(),
                    ),
                CategoryDraft::new("🛡️", "!", "soc-internal")
                    .ch(
                        "📋",
                        "::",
                        "soc-triage",
                        ChannelType::GuildText,
                        "Internal alert triage",
                        restrict_q_j(staff_only(staff)),
                    )
                    .ch(
                        "🔥",
                        "::",
                        "incident-war-room",
                        ChannelType::GuildText,
                        "Active incident response",
                        restrict_q_j(staff_only(staff)),
                    )
                    .ch(
                        "🔎",
                        "::",
                        "forensics-notes",
                        ChannelType::GuildText,
                        "Forensic investigation notes",
                        restrict_q_j(staff_only(staff)),
                    ),
                CategoryDraft::new("🔊", "=", "war-rooms")
                    .ch(
                        "🎙️",
                        "<))",
                        "Security Briefing Stage",
                        ChannelType::GuildStageVoice,
                        "",
                        pub_ch(),
                    )
                    .ch(
                        "🔴",
                        "~=",
                        "Red Team Comms",
                        ChannelType::GuildVoice,
                        "",
                        pub_ch(),
                    )
                    .ch(
                        "🔵",
                        "~=",
                        "Blue Team SOC",
                        ChannelType::GuildVoice,
                        "",
                        pub_ch(),
                    ),
            ];
            finalize_template(
                id,
                style,
                "Cybersecurity, CTF & bug bounty hub with CVE/threat-intel feeds, writeups forum, SOC war rooms, and full Kekse logs/security.",
                vec![
                    role_spec("Observer", 0x95A5A6, false, BASIC_TEXT_PERMS),
                    role_spec("CTF Player", 0x1ABC9C, true, BASIC_TEXT_PERMS),
                    role_spec("Red Team", 0xE74C3C, true, BASIC_TEXT_PERMS),
                    role_spec("Blue Team", 0x3498DB, true, BASIC_TEXT_PERMS),
                    role_spec("SOC Analyst", 0x9B59B6, true, MOD_PERMS),
                    role_spec("CISO / Admin", 0xF1C40F, true, Permissions::ADMINISTRATOR),
                ],
                staff,
                cats,
            )
        }
        TemplateId::TestTemplate => build_test_template(id, style),
    }
}

fn build_test_template(id: TemplateId, style: TemplateStyle) -> TemplateDefinition {
    let staff = &["Admin", "Moderator"];
    let ro = || restrict_q_j(read_only_for_everyone());
    let pub_ch = || restrict_q_j(vec![]);

    let cats = vec![
        CategoryDraft::new("📋", "!", "info-and-onboarding")
            .ch(
                "📌",
                ":|",
                "welcome",
                ChannelType::GuildText,
                "Welcome messages",
                pub_ch(),
            )
            .ch(
                "📜",
                "§",
                "rules",
                ChannelType::GuildText,
                "Server rules (read-only)",
                ro(),
            )
            .ch(
                "🏷️",
                ":=",
                "roles",
                ChannelType::GuildText,
                "Self-assignable role menus",
                ro(),
            )
            .ch(
                "📣",
                ">>",
                "announcements",
                ChannelType::GuildNews,
                "Test announcements",
                ro(),
            ),
        CategoryDraft::new("💬", ":", "general-and-security-tests")
            .ch(
                "💬",
                "::",
                "general",
                ChannelType::GuildText,
                "General chat",
                pub_ch(),
            )
            .ch(
                "📁",
                "::",
                "file-filter-test",
                ChannelType::GuildText,
                "File extension allowlist filter test channel",
                pub_ch(),
            )
            .ch(
                "🔗",
                "::",
                "link-filter-test",
                ChannelType::GuildText,
                "Phishing & masked link filter test channel",
                pub_ch(),
            )
            .ch(
                "💭",
                "[]",
                "feedback",
                ChannelType::GuildForum,
                "Feedback & QA forum",
                pub_ch(),
            )
            .ch(
                "🤫",
                "**",
                "confessions",
                ChannelType::GuildText,
                "Anonymous confessions test channel",
                pub_ch(),
            )
            .ch(
                "🤖",
                "$_",
                "bot-commands",
                ChannelType::GuildText,
                "Bot command testing channel",
                pub_ch(),
            ),
        CategoryDraft::new("🔊", "=", "voice-tests")
            .ch(
                "🔊",
                "~=",
                "QA Voice Room",
                ChannelType::GuildVoice,
                "",
                pub_ch(),
            )
            .ch(
                "🎙️",
                "<))",
                "QA Stage",
                ChannelType::GuildStageVoice,
                "",
                pub_ch(),
            ),
    ];

    finalize_template(
        id,
        style,
        "Complete bot QA/test template creating all 14 log channels, security, honeypot, quarantine, jail, ticket, filter, forum, stage & announcement channels and auto-wiring DB state (Anti-Raid kept OFF).",
        vec![
            role_spec("Member", 0x95A5A6, false, BASIC_TEXT_PERMS),
            role_spec("Jailed", 0xE67E22, true, 0),
            role_spec("Quarantined", 0xE74C3C, true, 0),
            role_spec("Trusted (Bypass)", 0x2ECC71, true, BASIC_TEXT_PERMS),
            role_spec("Moderator", 0x3498DB, true, MOD_PERMS),
            role_spec("Admin", 0x9B59B6, true, Permissions::ADMINISTRATOR),
        ],
        staff,
        cats,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::test_support::{make_channel, RecordingAudit, StubClient};
    use crate::store::{ConfirmationRepo, SnapshotRepo, SqliteDb};

    struct TestFixture {
        tpl_svc: Arc<TemplateService>,
        snapshots: Arc<SnapshotRepo>,
        guilds: Arc<GuildRepo>,
        logs: Arc<LogRepo>,
        security: Arc<SecurityRepo>,
        tickets: Arc<TicketRepo>,
        audit: Arc<RecordingAudit>,
    }

    fn make_template_service(db: &SqliteDb) -> TestFixture {
        let snapshots = Arc::new(SnapshotRepo::new(db.clone()));
        let confirmations = Arc::new(ConfirmationService::new(Arc::new(ConfirmationRepo::new(
            db.clone(),
        ))));
        let queue = Arc::new(ApiQueue::for_tests());
        let suppression = Arc::new(ActiveOperationGuard::new());
        let guilds = Arc::new(GuildRepo::new(db.clone()));
        let logs = Arc::new(LogRepo::new(db.clone()));
        let security = Arc::new(SecurityRepo::new(db.clone()));
        let tickets = Arc::new(TicketRepo::new(db.clone()));
        let audit = Arc::new(RecordingAudit::default());

        let snapshot_svc = Arc::new(SnapshotService::new(
            Arc::clone(&snapshots),
            Arc::clone(&queue),
            Arc::clone(&suppression),
            Arc::clone(&confirmations),
            Arc::clone(&guilds),
            Some(Arc::clone(&audit) as Arc<dyn ModAuditLogger>),
        ));
        let tpl_svc = Arc::new(TemplateService::new(
            snapshot_svc,
            confirmations,
            queue,
            suppression,
            Arc::clone(&guilds),
            Arc::clone(&logs),
            Arc::clone(&security),
            Arc::clone(&tickets),
            Some(Arc::clone(&audit) as Arc<dyn ModAuditLogger>),
        ));
        TestFixture {
            tpl_svc,
            snapshots,
            guilds,
            logs,
            security,
            tickets,
            audit,
        }
    }

    #[test]
    fn all_thirteen_templates_exist_and_cover_all_bot_features() {
        let all = all_templates();
        assert_eq!(all.len(), 13);

        let keys: Vec<&str> = all.iter().map(|t| t.key).collect();
        for expected in [
            "game_studio",
            "community",
            "open_source",
            "foundation",
            "gaming_clan",
            "roleplay",
            "creator_hub",
            "education",
            "saas_support",
            "event_tournament",
            "labs",
            "cybersec_lab",
            "test_template",
        ] {
            assert!(keys.contains(&expected), "missing template {expected}");
        }

        let required_roles = ["Trusted (Bypass)", "Quarantined", "Jailed"];
        let required_logs = [
            "mod-log",
            "security-log",
            "messages-log",
            "reactions-log",
            "threads-log",
            "member-log",
            "presence-log",
            "typing-log",
            "voice-log",
            "server-log",
            "events-log",
            "automod-log",
            "integrations-log",
            "tickets-logs",
        ];
        let required_channels = [
            "rules",
            "welcome",
            "roles",
            "honeypot",
            "quarantine-room",
            "jail-appeal",
            "tickets-panel",
            "feedback",
            "confessions",
            "bot-commands",
        ];

        for tpl in &all {
            let role_names: Vec<&str> = tpl.roles.iter().map(|r| r.name).collect();
            for r in required_roles {
                assert!(role_names.contains(&r), "{} missing role {r}", tpl.key);
            }
            let base_names: Vec<&str> = tpl.channels.iter().map(|c| c.base_name).collect();
            for c in required_logs.into_iter().chain(required_channels) {
                assert!(base_names.contains(&c), "{} missing channel {c}", tpl.key);
            }
            assert!(
                tpl.channels
                    .iter()
                    .any(|c| c.kind == ChannelType::GuildNews),
                "{} missing announcement channel",
                tpl.key
            );
            assert!(
                tpl.channels
                    .iter()
                    .any(|c| c.kind == ChannelType::GuildForum),
                "{} missing forum channel",
                tpl.key
            );
            assert!(
                tpl.channels
                    .iter()
                    .any(|c| c.kind == ChannelType::GuildStageVoice),
                "{} missing stage channel",
                tpl.key
            );
            assert!(
                tpl.channels
                    .iter()
                    .any(|c| c.kind == ChannelType::GuildVoice),
                "{} missing voice channel",
                tpl.key
            );
        }
    }

    #[test]
    fn template_styles_format_emoji_plain_and_ascii_distinctly() {
        let emoji = build_template_with_style(TemplateId::Labs, TemplateStyle::Emoji);
        let plain = build_template_with_style(TemplateId::Labs, TemplateStyle::Plain);
        let ascii = build_template_with_style(TemplateId::Labs, TemplateStyle::Ascii);

        assert_eq!(emoji.channels.len(), plain.channels.len());
        assert_eq!(plain.channels.len(), ascii.channels.len());
        assert_eq!(emoji.categories.len(), plain.categories.len());
        assert_eq!(plain.categories.len(), ascii.categories.len());

        assert!(emoji.categories[0].contains("┌──"));
        assert!(emoji.categories[0].contains('・'));
        assert!(!plain.categories[0].contains("┌──"));
        assert!(!plain.categories[0].contains('🧪'));
        assert!(ascii.categories[0].contains("〔¶.¶〕"));
        assert!(ascii.categories.last().unwrap().contains("〔#.#〕"));

        let emoji_rules = emoji
            .channels
            .iter()
            .find(|c| c.base_name == "rules")
            .unwrap();
        let plain_rules = plain
            .channels
            .iter()
            .find(|c| c.base_name == "rules")
            .unwrap();
        let ascii_rules = ascii
            .channels
            .iter()
            .find(|c| c.base_name == "rules")
            .unwrap();
        assert_ne!(emoji_rules.name, plain_rules.name);
        assert_ne!(plain_rules.name, ascii_rules.name);
        assert_ne!(emoji_rules.name, ascii_rules.name);
        assert_eq!(plain_rules.name, "rules");
        assert_eq!(ascii_rules.name, "§.§─rules");

        let gs_ascii = build_template_with_style(TemplateId::GameStudio, TemplateStyle::Ascii);
        let ann = gs_ascii
            .channels
            .iter()
            .find(|c| c.base_name == "announcements")
            .unwrap();
        let stage = gs_ascii
            .channels
            .iter()
            .find(|c| c.base_name == "Playtest Stage")
            .unwrap();
        let modlog = gs_ascii
            .channels
            .iter()
            .find(|c| c.base_name == "mod-log")
            .unwrap();
        assert_eq!(ann.name, "✦.✦─announcements");
        assert_eq!(stage.name, "♪〔°▽°〕♪ Playtest Stage");
        assert_eq!(modlog.name, "ಠ_ಠ─mod-log");
        assert!(!gs_ascii.channels.iter().any(|c| {
            c.name.starts_with("L1")
                || c.name.starts_with("L2")
                || c.name.starts_with("chat-")
                || c.name.starts_with("gen-")
                || c.name.starts_with("cmd-")
        }));
    }

    #[tokio::test]
    async fn standard_template_sets_rules_channel_without_autowiring_db() {
        let db = SqliteDb::open(":memory:").unwrap();
        db.migrate().unwrap();
        let fx = make_template_service(&db);
        let stub = Arc::new(StubClient::new());

        let summary = fx
            .tpl_svc
            .apply_template_with_style(
                Arc::clone(&stub) as Arc<dyn DiscordClient>,
                "g1",
                TemplateId::Labs,
                TemplateStyle::Ascii,
                "admin-1",
            )
            .await
            .unwrap();

        assert_eq!(summary.template_key, "labs");
        let rules_ch = summary
            .created_channels
            .iter()
            .find(|c| c.name.contains("rules"))
            .expect("rules channel created");
        assert_eq!(
            stub.state.lock().unwrap().rules_channel_updates,
            vec![("g1".to_string(), rules_ch.id.clone())]
        );

        // Non-test templates must NOT auto-wire DB settings
        let sec = fx.security.get_settings("g1").await.unwrap();
        assert!(sec.honeypot_channel_id.is_empty());
        assert!(sec.quarantine_role_id.is_empty());
        assert!(sec.jail_role_id.is_empty());
        let cats = fx.tickets.list_categories("g1").await.unwrap();
        assert!(cats.is_empty());
    }

    #[tokio::test]
    async fn template_apply_aborts_if_safety_snapshot_fails() {
        let db = SqliteDb::open(":memory:").unwrap();
        db.migrate().unwrap();
        let fx = make_template_service(&db);
        let stub = Arc::new(StubClient::new());
        {
            let mut st = stub.state.lock().unwrap();
            st.fail_roles_list = true;
            st.channels.insert(
                "g1".to_string(),
                vec![make_channel("ch-keep", "important", ChannelType::GuildText)],
            );
        }

        let err = fx
            .tpl_svc
            .apply_template(
                Arc::clone(&stub) as Arc<dyn DiscordClient>,
                "g1",
                TemplateId::Community,
                "admin-1",
            )
            .await
            .unwrap_err();
        assert!(err.contains("safety snapshot failed"));
        assert!(stub.state.lock().unwrap().deleted_channels.is_empty());
        assert_eq!(fx.snapshots.list("g1").await.unwrap().len(), 0);
    }

    #[tokio::test]
    async fn template_apply_test_template_wires_all_repos_and_keeps_antiraid_off() {
        let db = SqliteDb::open(":memory:").unwrap();
        db.migrate().unwrap();
        let fx = make_template_service(&db);
        let stub = Arc::new(StubClient::new());
        {
            let mut st = stub.state.lock().unwrap();
            st.channels.insert(
                "g1".to_string(),
                vec![make_channel(
                    "ch-old",
                    "old-general",
                    ChannelType::GuildText,
                )],
            );
        }

        let summary = fx
            .tpl_svc
            .apply_template(
                Arc::clone(&stub) as Arc<dyn DiscordClient>,
                "g1",
                TemplateId::TestTemplate,
                "admin-1",
            )
            .await
            .unwrap();

        assert_eq!(summary.template_key, "test_template");
        assert!(summary.safety_snapshot_id > 0);
        assert_eq!(fx.snapshots.list("g1").await.unwrap().len(), 1);
        assert_eq!(summary.roles_created, 6);
        assert_eq!(summary.channels_created, 35); // 5 categories + 30 channels

        let gs = fx.guilds.get("g1").await.unwrap();
        assert!(!gs.modlog_channel_id.is_empty());
        assert!(!gs.welcome_channel_id.is_empty());

        let ls = fx.logs.get("g1").await.unwrap();
        assert_eq!(ls.single_channel_id, gs.modlog_channel_id);

        let sec = fx.security.get_settings("g1").await.unwrap();
        assert!(!sec.anti_raid_enabled);
        assert!(!sec.security_log_channel_id.is_empty());
        assert_ne!(sec.security_log_channel_id, gs.modlog_channel_id);
        assert!(!sec.honeypot_channel_id.is_empty());
        assert!(!sec.quarantine_role_id.is_empty());
        assert_eq!(sec.quarantine_channel_ids.len(), 1);
        assert!(!sec.jail_role_id.is_empty());
        assert_eq!(sec.jail_channel_ids.len(), 1);

        let trusted_role = summary
            .created_roles
            .iter()
            .find(|r| r.name == "Trusted (Bypass)")
            .unwrap();
        assert!(fx
            .security
            .is_bypassed("g1", "", "", std::slice::from_ref(&trusted_role.id), "all")
            .await
            .unwrap());

        let cats = fx.tickets.list_categories("g1").await.unwrap();
        assert_eq!(cats.len(), 3);

        let entries = fx.audit.entries.lock().unwrap();
        assert!(entries.iter().any(|e| e.event_type == "bot_template"));
    }
}
