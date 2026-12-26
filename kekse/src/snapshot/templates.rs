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
    BypassScope, BypassTargetKind, GuildRepo, GuildSettings, LogRepo, NewTicketCategory,
    PendingConfirmation, SecurityRepo, SecuritySettings, SnapshotPeriod, SnapshotRecord,
    TicketRepo, WhitelistEntry,
};

use super::{
    create_channel_with_fallback, parse_template_code, remap_overwrites, sub_string,
    DiscordTemplateData, SnapshotChannel, SnapshotRole, SnapshotService, TEMPLATE_MODAL_PREFIX,
    TEMPLATE_UI_PREFIX,
};

pub const TEMPLATE_CONFIRM_ACTION: &str = "template_apply";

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
    pub name: &'static str,
    pub kind: ChannelType,
    pub category: Option<&'static str>,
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
    /// Ordered bottom-up (lowest role first, highest role last).
    pub roles: Vec<TemplateRoleSpec>,
    pub categories: Vec<&'static str>,
    pub channels: Vec<TemplateChannelSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TemplateApplyPayload {
    pub template_key: String,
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
        self.prompt_apply_by_key(client.as_ref(), interaction, actor_id, raw_name)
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
            .apply_template(client.clone(), &conf.guild_id, tpl.id, &conf.user_id)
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
        let tpl = build_template(template_id);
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
                name: (*cat_name).to_string(),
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
                    category_ids.insert((*cat_name).to_string(), ch.id.clone());
                    created_channels.push(ch);
                }
                Err(err) => {
                    warnings.push(format!("Failed to create category {cat_name}: {err}"));
                }
            }
        }

        // Create channels under categories.
        let mut channel_ids_by_name: HashMap<String, String> = HashMap::new();
        for (idx, ch_spec) in tpl.channels.iter().enumerate() {
            let parent_id = ch_spec
                .category
                .and_then(|cat_name| category_ids.get(cat_name).cloned());

            let overwrites = resolve_template_overwrites(&ch_spec.overwrites, guild_id, &role_map);
            let spec = CreateChannelSpec {
                name: ch_spec.name.to_string(),
                kind: ch_spec.kind,
                parent_id,
                position: Some(idx as i64),
                topic: if ch_spec.topic.is_empty() {
                    None
                } else {
                    Some(ch_spec.topic.to_string())
                },
                nsfw: Some(ch_spec.nsfw),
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
                    channel_ids_by_name.insert(ch_spec.name.to_string(), ch.id.clone());
                    created_channels.push(ch);
                }
                Err(err) => {
                    warnings.push(format!("Failed to create channel #{}: {err}", ch_spec.name));
                }
            }
        }

        if tpl.id == TemplateId::TestTemplate {
            self.wire_test_template_state(
                guild_id,
                actor_id,
                &role_map,
                &category_ids,
                &channel_ids_by_name,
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
                nsfw: Some(ch.nsfw),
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
        let mut gs = self
            .guilds
            .get(guild_id)
            .await
            .unwrap_or_else(|_| GuildSettings {
                guild_id: guild_id.to_string(),
                ..Default::default()
            });
        if !modlog_id.is_empty() {
            gs.modlog_channel_id = modlog_id.clone();
        }
        if !welcome_id.is_empty() {
            gs.welcome_channel_id = welcome_id;
        }
        if let Err(err) = self.guilds.upsert(gs).await {
            warnings.push(format!("Failed to wire guild settings: {err}"));
        }

        // 2. LogRepo single channel
        if !modlog_id.is_empty() {
            if let Err(err) = self.logs.set_single_channel(guild_id, &modlog_id).await {
                warnings.push(format!("Failed to wire log single channel: {err}"));
            }
        }

        // 3. SecurityRepo (keep anti_raid_enabled == false!)
        let mut sec = self
            .security
            .get_settings(guild_id)
            .await
            .unwrap_or_else(|_| SecuritySettings::default_for(guild_id));
        sec.security_log_channel_id = modlog_id.clone();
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
            .get("🔒 Restricted & Tickets")
            .cloned()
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
        if let Some(ch) = created_channels
            .iter()
            .find(|c| c.kind == ChannelType::GuildText && c.name.eq_ignore_ascii_case("mod-log"))
        {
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
    vec![
        build_template(TemplateId::GameStudio),
        build_template(TemplateId::Community),
        build_template(TemplateId::OpenSource),
        build_template(TemplateId::Foundation),
        build_template(TemplateId::GamingClan),
        build_template(TemplateId::Roleplay),
        build_template(TemplateId::CreatorHub),
        build_template(TemplateId::Education),
        build_template(TemplateId::SaasSupport),
        build_template(TemplateId::EventTournament),
        build_template(TemplateId::TestTemplate),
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
                description: "List all 11 built-in server templates".to_string(),
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "apply".to_string(),
                description: "Apply a built-in server template (takes safety snapshot first)"
                    .to_string(),
                options: vec![CommandOptionDef {
                    kind: CommandOptionType::String,
                    name: "name".to_string(),
                    description: "Template to apply".to_string(),
                    required: true,
                    choices,
                    ..Default::default()
                }],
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

fn ch(
    name: &'static str,
    kind: ChannelType,
    category: &'static str,
    topic: &'static str,
    overwrites: Vec<TemplateOverwriteSpec>,
) -> TemplateChannelSpec {
    TemplateChannelSpec {
        name,
        kind,
        category: Some(category),
        topic,
        nsfw: false,
        overwrites,
    }
}

pub fn build_template(id: TemplateId) -> TemplateDefinition {
    match id {
        TemplateId::GameStudio => TemplateDefinition {
            id,
            key: id.key(),
            name: id.display_name(),
            description: "Game development studio with devlogs, QA feedback, internal engineering, and playtest channels.",
            roles: vec![
                role_spec("Community", 0x95A5A6, false, BASIC_TEXT_PERMS),
                role_spec("Playtester", 0x1ABC9C, true, BASIC_TEXT_PERMS),
                role_spec("QA Tester", 0x3498DB, true, BASIC_TEXT_PERMS),
                role_spec("Artist / Audio", 0x9B59B6, true, BASIC_TEXT_PERMS),
                role_spec("Developer", 0x2ECC71, true, BASIC_TEXT_PERMS),
                role_spec("Producer / Mod", 0xE67E22, true, MOD_PERMS),
                role_spec("Studio Lead", 0xE74C3C, true, Permissions::ADMINISTRATOR),
            ],
            categories: vec![
                "📢 Studio",
                "💬 Community",
                "🛠️ Studio Internal",
                "🔊 Voice",
            ],
            channels: vec![
                ch("announcements", ChannelType::GuildNews, "📢 Studio", "Official studio announcements", read_only_for_everyone()),
                ch("devlogs", ChannelType::GuildNews, "📢 Studio", "Development updates & patch notes", read_only_for_everyone()),
                ch("rules", ChannelType::GuildText, "📢 Studio", "Studio & community rules", read_only_for_everyone()),
                ch("roadmap", ChannelType::GuildText, "📢 Studio", "Upcoming milestones", read_only_for_everyone()),
                ch("general", ChannelType::GuildText, "💬 Community", "General community chat", vec![]),
                ch("feedback", ChannelType::GuildForum, "💬 Community", "Gameplay & feature feedback", vec![]),
                ch("bug-reports", ChannelType::GuildForum, "💬 Community", "Report bugs with repro steps", vec![]),
                ch("showcase", ChannelType::GuildText, "💬 Community", "Fan creations and screenshots", vec![]),
                ch("team-chat", ChannelType::GuildText, "🛠️ Studio Internal", "Internal studio discussions", staff_only(&["Studio Lead", "Producer / Mod", "Developer", "Artist / Audio", "QA Tester"])),
                ch("build-updates", ChannelType::GuildText, "🛠️ Studio Internal", "CI & nightly build notifications", staff_only(&["Studio Lead", "Producer / Mod", "Developer", "QA Tester"])),
                ch("mod-log", ChannelType::GuildText, "🛠️ Studio Internal", "Moderation & security logs", staff_only(&["Studio Lead", "Producer / Mod"])),
                ch("Community Lounge", ChannelType::GuildVoice, "🔊 Voice", "", vec![]),
                ch("Dev Standup", ChannelType::GuildVoice, "🔊 Voice", "", staff_only(&["Studio Lead", "Producer / Mod", "Developer", "Artist / Audio"])),
                ch("Playtest Stage", ChannelType::GuildStageVoice, "🔊 Voice", "", vec![]),
            ],
        },
        TemplateId::Community => TemplateDefinition {
            id,
            key: id.key(),
            name: id.display_name(),
            description: "General community server with welcome, announcements, media, voice lounge, and moderation logs.",
            roles: vec![
                role_spec("Member", 0x95A5A6, false, BASIC_TEXT_PERMS),
                role_spec("VIP / Supporter", 0xF1C40F, true, BASIC_TEXT_PERMS),
                role_spec("Moderator", 0x3498DB, true, MOD_PERMS),
                role_spec("Admin", 0xE74C3C, true, Permissions::ADMINISTRATOR),
            ],
            categories: vec!["📌 Information", "💬 General", "🎙️ Voice", "🛡️ Moderation"],
            channels: vec![
                ch("rules", ChannelType::GuildText, "📌 Information", "Community rules", read_only_for_everyone()),
                ch("announcements", ChannelType::GuildNews, "📌 Information", "Server news", read_only_for_everyone()),
                ch("welcome", ChannelType::GuildText, "📌 Information", "Welcome new members", read_only_for_everyone()),
                ch("roles", ChannelType::GuildText, "📌 Information", "Self-assignable role menus", read_only_for_everyone()),
                ch("general", ChannelType::GuildText, "💬 General", "General chat", vec![]),
                ch("media", ChannelType::GuildText, "💬 General", "Images and clips", vec![]),
                ch("memes", ChannelType::GuildText, "💬 General", "Off-topic fun", vec![]),
                ch("bot-commands", ChannelType::GuildText, "💬 General", "Bot usage channel", vec![]),
                ch("Lounge", ChannelType::GuildVoice, "🎙️ Voice", "", vec![]),
                ch("Music", ChannelType::GuildVoice, "🎙️ Voice", "", vec![]),
                ch("Community Stage", ChannelType::GuildStageVoice, "🎙️ Voice", "", vec![]),
                ch("mod-log", ChannelType::GuildText, "🛡️ Moderation", "Security & moderation logs", staff_only(&["Admin", "Moderator"])),
                ch("staff-chat", ChannelType::GuildText, "🛡️ Moderation", "Private staff room", staff_only(&["Admin", "Moderator"])),
            ],
        },
        TemplateId::OpenSource => TemplateDefinition {
            id,
            key: id.key(),
            name: id.display_name(),
            description: "Open-source & engineering team hub with RFC forums, PR/CI channels, triage, and security reports.",
            roles: vec![
                role_spec("User", 0x95A5A6, false, BASIC_TEXT_PERMS),
                role_spec("Triage", 0x1ABC9C, true, BASIC_TEXT_PERMS),
                role_spec("Contributor", 0x2ECC71, true, BASIC_TEXT_PERMS),
                role_spec("Core Team", 0x3498DB, true, MOD_PERMS),
                role_spec("Maintainer", 0xE74C3C, true, Permissions::ADMINISTRATOR),
            ],
            categories: vec!["📖 Project", "💻 Engineering", "🛡️ Maintainers", "🔊 Calls"],
            channels: vec![
                ch("announcements", ChannelType::GuildNews, "📖 Project", "Project announcements", read_only_for_everyone()),
                ch("releases", ChannelType::GuildNews, "📖 Project", "Version releases & changelogs", read_only_for_everyone()),
                ch("rules", ChannelType::GuildText, "📖 Project", "Code of conduct", read_only_for_everyone()),
                ch("contributing", ChannelType::GuildText, "📖 Project", "Contribution guide", read_only_for_everyone()),
                ch("general-dev", ChannelType::GuildText, "💻 Engineering", "Engineering discussion", vec![]),
                ch("help-and-support", ChannelType::GuildForum, "💻 Engineering", "Community Q&A", vec![]),
                ch("architecture-rfc", ChannelType::GuildForum, "💻 Engineering", "RFCs and design proposals", vec![]),
                ch("ci-alerts", ChannelType::GuildText, "💻 Engineering", "Build & test status", read_only_for_everyone()),
                ch("core-internal", ChannelType::GuildText, "🛡️ Maintainers", "Maintainer coordination", staff_only(&["Maintainer", "Core Team"])),
                ch("security-reports", ChannelType::GuildText, "🛡️ Maintainers", "Vulnerability triage", staff_only(&["Maintainer", "Core Team"])),
                ch("mod-log", ChannelType::GuildText, "🛡️ Maintainers", "Moderation & security logs", staff_only(&["Maintainer", "Core Team"])),
                ch("Office Hours", ChannelType::GuildVoice, "🔊 Calls", "", vec![]),
                ch("Pairing Room", ChannelType::GuildVoice, "🔊 Calls", "", vec![]),
            ],
        },
        TemplateId::Foundation => TemplateDefinition {
            id,
            key: id.key(),
            name: id.display_name(),
            description: "Foundation & non-profit organization layout with board rooms, volunteer coordination, and general assembly.",
            roles: vec![
                role_spec("Member", 0x95A5A6, false, BASIC_TEXT_PERMS),
                role_spec("Donor / Destekçi", 0xF1C40F, true, BASIC_TEXT_PERMS),
                role_spec("Volunteer / Gönüllü", 0x2ECC71, true, BASIC_TEXT_PERMS),
                role_spec("Coordinator", 0x3498DB, true, MOD_PERMS),
                role_spec("Board / Yönetim", 0xE74C3C, true, Permissions::ADMINISTRATOR),
            ],
            categories: vec![
                "🏛️ Kurumsal (Official)",
                "🤝 Topluluk & Gönüllüler",
                "🗂️ Yönetim",
                "🎙️ Toplantı",
            ],
            channels: vec![
                ch("duyurular", ChannelType::GuildNews, "🏛️ Kurumsal (Official)", "Resmi vakıf duyuruları", read_only_for_everyone()),
                ch("tüzük-ve-kurallar", ChannelType::GuildText, "🏛️ Kurumsal (Official)", "Vakıf kuralları ve tüzük", read_only_for_everyone()),
                ch("etkinlik-takvimi", ChannelType::GuildText, "🏛️ Kurumsal (Official)", "Yaklaşan etkinlikler", read_only_for_everyone()),
                ch("genel-sohbet", ChannelType::GuildText, "🤝 Topluluk & Gönüllüler", "Topluluk sohbeti", vec![]),
                ch("gönüllü-koordinasyon", ChannelType::GuildText, "🤝 Topluluk & Gönüllüler", "Gönüllü görev dağılımı", vec![]),
                ch("projeler", ChannelType::GuildForum, "🤝 Topluluk & Gönüllüler", "Aktif vakıf projeleri", vec![]),
                ch("yönetim-kurulu", ChannelType::GuildText, "🗂️ Yönetim", "Yönetim kurulu kanalı", staff_only(&["Board / Yönetim", "Coordinator"])),
                ch("finans-ve-sponsorluk", ChannelType::GuildText, "🗂️ Yönetim", "Bütçe ve sponsorluk", staff_only(&["Board / Yönetim"])),
                ch("mod-log", ChannelType::GuildText, "🗂️ Yönetim", "Güvenlik ve moderasyon kayıtları", staff_only(&["Board / Yönetim", "Coordinator"])),
                ch("Genel Kurul", ChannelType::GuildStageVoice, "🎙️ Toplantı", "", vec![]),
                ch("Çalışma Odası", ChannelType::GuildVoice, "🎙️ Toplantı", "", vec![]),
            ],
        },
        TemplateId::GamingClan => TemplateDefinition {
            id,
            key: id.key(),
            name: id.display_name(),
            description: "Gaming clan & esports server with LFG, scrim planning, tactical forums, and team voice lobbies.",
            roles: vec![
                role_spec("Clan Member", 0x95A5A6, false, BASIC_TEXT_PERMS),
                role_spec("Academy", 0x1ABC9C, true, BASIC_TEXT_PERMS),
                role_spec("Pro Roster", 0x9B59B6, true, BASIC_TEXT_PERMS),
                role_spec("Officer / Coach", 0x3498DB, true, MOD_PERMS),
                role_spec("Clan Leader", 0xE74C3C, true, Permissions::ADMINISTRATOR),
            ],
            categories: vec![
                "🏆 Klan & Duyurular",
                "🎮 Oyun & LFG",
                "🛡️ Yönetim",
                "🔊 Ses Kanalları",
            ],
            channels: vec![
                ch("duyurular", ChannelType::GuildNews, "🏆 Klan & Duyurular", "Klan ve turnuva duyuruları", read_only_for_everyone()),
                ch("turnuva-sonuçları", ChannelType::GuildText, "🏆 Klan & Duyurular", "Maç skorları", read_only_for_everyone()),
                ch("kurallar", ChannelType::GuildText, "🏆 Klan & Duyurular", "Klan kuralları", read_only_for_everyone()),
                ch("genel-sohbet", ChannelType::GuildText, "🎮 Oyun & LFG", "Genel sohbet", vec![]),
                ch("takım-arama-lfg", ChannelType::GuildText, "🎮 Oyun & LFG", "Oyuncu ve takım arama", vec![]),
                ch("klipler-ve-highlights", ChannelType::GuildText, "🎮 Oyun & LFG", "En iyi anlar", vec![]),
                ch("taktik-analiz", ChannelType::GuildForum, "🎮 Oyun & LFG", "Harita ve strateji tartışmaları", vec![]),
                ch("officer-chat", ChannelType::GuildText, "🛡️ Yönetim", "Yönetici ve koç kanalı", staff_only(&["Clan Leader", "Officer / Coach"])),
                ch("scrim-planlama", ChannelType::GuildText, "🛡️ Yönetim", "Antrenman maçı takvimi", staff_only(&["Clan Leader", "Officer / Coach", "Pro Roster"])),
                ch("mod-log", ChannelType::GuildText, "🛡️ Yönetim", "Moderasyon kayıtları", staff_only(&["Clan Leader", "Officer / Coach"])),
                ch("Lobby 1", ChannelType::GuildVoice, "🔊 Ses Kanalları", "", vec![]),
                ch("Scrim Room A", ChannelType::GuildVoice, "🔊 Ses Kanalları", "", vec![]),
                ch("Scrim Room B", ChannelType::GuildVoice, "🔊 Ses Kanalları", "", vec![]),
                ch("Watch Party", ChannelType::GuildStageVoice, "🔊 Ses Kanalları", "", vec![]),
            ],
        },
        TemplateId::Roleplay => TemplateDefinition {
            id,
            key: id.key(),
            name: id.display_name(),
            description: "Roleplay & world-building server with Lore, IC/OOC separation, character approval forums, and GM rooms.",
            roles: vec![
                role_spec("Wanderer", 0x95A5A6, false, BASIC_TEXT_PERMS),
                role_spec("Verified Character", 0x2ECC71, true, BASIC_TEXT_PERMS),
                role_spec("Storyteller", 0x9B59B6, true, BASIC_TEXT_PERMS),
                role_spec("Lorekeeper / Mod", 0x3498DB, true, MOD_PERMS),
                role_spec("Game Master / Admin", 0xE74C3C, true, Permissions::ADMINISTRATOR),
            ],
            categories: vec![
                "📜 Evren & Kurallar",
                "🗺️ In-Character (IC)",
                "💭 Out-of-Character (OOC)",
                "🛡️ GM Alanı",
                "🎙️ Ses",
            ],
            channels: vec![
                ch("lore-announcements", ChannelType::GuildNews, "📜 Evren & Kurallar", "Evren güncellemeleri", read_only_for_everyone()),
                ch("rp-kuralları", ChannelType::GuildText, "📜 Evren & Kurallar", "Roleplay kuralları", read_only_for_everyone()),
                ch("dünya-tarihi", ChannelType::GuildText, "📜 Evren & Kurallar", "Evren kronolojisi", read_only_for_everyone()),
                ch("karakter-onay", ChannelType::GuildForum, "📜 Evren & Kurallar", "Karakter başvuruları", vec![]),
                ch("başkent-meydanı", ChannelType::GuildText, "🗺️ In-Character (IC)", "IC ana meydan", vec![]),
                ch("han-taverna", ChannelType::GuildText, "🗺️ In-Character (IC)", "IC han sohbeti", vec![]),
                ch("orman-sınırı", ChannelType::GuildText, "🗺️ In-Character (IC)", "Keşif bölgesi", vec![]),
                ch("ooc-sohbet", ChannelType::GuildText, "💭 Out-of-Character (OOC)", "Karakter dışı sohbet", vec![]),
                ch("sanat-ve-haritalar", ChannelType::GuildText, "💭 Out-of-Character (OOC)", "Karakter çizimleri ve haritalar", vec![]),
                ch("gm-planlama", ChannelType::GuildText, "🛡️ GM Alanı", "Senaryo planlama", staff_only(&["Game Master / Admin", "Lorekeeper / Mod", "Storyteller"])),
                ch("mod-log", ChannelType::GuildText, "🛡️ GM Alanı", "Moderasyon kayıtları", staff_only(&["Game Master / Admin", "Lorekeeper / Mod"])),
                ch("RP Masa 1", ChannelType::GuildVoice, "🎙️ Ses", "", vec![]),
                ch("OOC Lounge", ChannelType::GuildVoice, "🎙️ Ses", "", vec![]),
            ],
        },
        TemplateId::CreatorHub => TemplateDefinition {
            id,
            key: id.key(),
            name: id.display_name(),
            description: "Streamer & content creator hub with live alerts, subscriber lounge, fan-art, and Q&A stage.",
            roles: vec![
                role_spec("Follower", 0x95A5A6, false, BASIC_TEXT_PERMS),
                role_spec("VIP", 0xE91E63, true, BASIC_TEXT_PERMS),
                role_spec("Subscriber / Abone", 0x9B59B6, true, BASIC_TEXT_PERMS),
                role_spec("Mod Ekibi", 0x3498DB, true, MOD_PERMS),
                role_spec("Creator / Admin", 0xE74C3C, true, Permissions::ADMINISTRATOR),
            ],
            categories: vec![
                "📺 Yayın & Sosyal",
                "💬 Topluluk",
                "⭐ Abone Özel",
                "🛡️ Moderatör",
                "🔊 Ses",
            ],
            channels: vec![
                ch("canlı-yayın-bildirim", ChannelType::GuildNews, "📺 Yayın & Sosyal", "Yayın açıldığında bildirimler", read_only_for_everyone()),
                ch("duyurular", ChannelType::GuildNews, "📺 Yayın & Sosyal", "Kanal duyuruları", read_only_for_everyone()),
                ch("kurallar", ChannelType::GuildText, "📺 Yayın & Sosyal", "Sunucu kuralları", read_only_for_everyone()),
                ch("sohbet", ChannelType::GuildText, "💬 Topluluk", "Genel sohbet", vec![]),
                ch("yayın-önerileri", ChannelType::GuildForum, "💬 Topluluk", "İçerik fikirleri", vec![]),
                ch("fan-art", ChannelType::GuildText, "💬 Topluluk", "Topluluk çizimleri", vec![]),
                ch("klipler", ChannelType::GuildText, "💬 Topluluk", "Yayın klipleri", vec![]),
                ch("abone-sohbet", ChannelType::GuildText, "⭐ Abone Özel", "Abone ve VIP alanı", staff_only(&["Creator / Admin", "Mod Ekibi", "Subscriber / Abone", "VIP"])),
                ch("mod-odası", ChannelType::GuildText, "🛡️ Moderatör", "Moderatör iletişimi", staff_only(&["Creator / Admin", "Mod Ekibi"])),
                ch("mod-log", ChannelType::GuildText, "🛡️ Moderatör", "Moderasyon kayıtları", staff_only(&["Creator / Admin", "Mod Ekibi"])),
                ch("Yayın Bekleme", ChannelType::GuildVoice, "🔊 Ses", "", vec![]),
                ch("Topluluk Sohbet", ChannelType::GuildVoice, "🔊 Ses", "", vec![]),
                ch("Stage Q&A", ChannelType::GuildStageVoice, "🔊 Ses", "", vec![]),
            ],
        },
        TemplateId::Education => TemplateDefinition {
            id,
            key: id.key(),
            name: id.display_name(),
            description: "Education & study server with curriculum announcements, Q&A forums, silent Pomodoro & group study rooms.",
            roles: vec![
                role_spec("Öğrenci", 0x95A5A6, false, BASIC_TEXT_PERMS),
                role_spec("Mentor", 0x2ECC71, true, BASIC_TEXT_PERMS),
                role_spec("Asistan / Mod", 0x3498DB, true, MOD_PERMS),
                role_spec("Eğitmen / Admin", 0xE74C3C, true, Permissions::ADMINISTRATOR),
            ],
            categories: vec![
                "📚 Duyuru & Müfredat",
                "✏️ Ders & Soru-Cevap",
                "🛡️ Eğitmen Odası",
                "🎧 Çalışma Odaları",
            ],
            channels: vec![
                ch("ders-duyuruları", ChannelType::GuildNews, "📚 Duyuru & Müfredat", "Ders saatleri ve duyurular", read_only_for_everyone()),
                ch("kurallar", ChannelType::GuildText, "📚 Duyuru & Müfredat", "Çalışma kuralları", read_only_for_everyone()),
                ch("kaynaklar", ChannelType::GuildText, "📚 Duyuru & Müfredat", "Ders notları ve bağlantılar", read_only_for_everyone()),
                ch("genel-çalışma", ChannelType::GuildText, "✏️ Ders & Soru-Cevap", "Genel sohbet", vec![]),
                ch("soru-cevap", ChannelType::GuildForum, "✏️ Ders & Soru-Cevap", "Ders soruları", vec![]),
                ch("proje-paylaşımı", ChannelType::GuildText, "✏️ Ders & Soru-Cevap", "Öğrenci projeleri", vec![]),
                ch("eğitmen-sohbet", ChannelType::GuildText, "🛡️ Eğitmen Odası", "Eğitmen ve asistan odası", staff_only(&["Eğitmen / Admin", "Asistan / Mod", "Mentor"])),
                ch("mod-log", ChannelType::GuildText, "🛡️ Eğitmen Odası", "Moderasyon ve güvenlik kayıtları", staff_only(&["Eğitmen / Admin", "Asistan / Mod"])),
                ch("Sessiz Çalışma (Pomodoro)", ChannelType::GuildVoice, "🎧 Çalışma Odaları", "", vec![]),
                ch("Grup Çalışması 1", ChannelType::GuildVoice, "🎧 Çalışma Odaları", "", vec![]),
                ch("Seminer Salonu", ChannelType::GuildStageVoice, "🎧 Çalışma Odaları", "", vec![]),
            ],
        },
        TemplateId::SaasSupport => TemplateDefinition {
            id,
            key: id.key(),
            name: id.display_name(),
            description: "SaaS & product support server with status updates, forum help/feature requests, and support triage.",
            roles: vec![
                role_spec("User", 0x95A5A6, false, BASIC_TEXT_PERMS),
                role_spec("Customer / Pro", 0xF1C40F, true, BASIC_TEXT_PERMS),
                role_spec("Support Engineer", 0x2ECC71, true, BASIC_TEXT_PERMS),
                role_spec("Support Lead", 0x3498DB, true, MOD_PERMS),
                role_spec("Founder / Admin", 0xE74C3C, true, Permissions::ADMINISTRATOR),
            ],
            categories: vec![
                "📣 Ürün & Durum",
                "🛟 Destek & Geri Bildirim",
                "🔧 Support Internal",
                "🔊 Calls",
            ],
            channels: vec![
                ch("product-updates", ChannelType::GuildNews, "📣 Ürün & Durum", "Release notes & updates", read_only_for_everyone()),
                ch("status-and-incidents", ChannelType::GuildNews, "📣 Ürün & Durum", "Service status alerts", read_only_for_everyone()),
                ch("rules", ChannelType::GuildText, "📣 Ürün & Durum", "Support guidelines", read_only_for_everyone()),
                ch("general", ChannelType::GuildText, "🛟 Destek & Geri Bildirim", "General product chat", vec![]),
                ch("community-help", ChannelType::GuildForum, "🛟 Destek & Geri Bildirim", "Peer & staff help forum", vec![]),
                ch("feature-requests", ChannelType::GuildForum, "🛟 Destek & Geri Bildirim", "Vote & suggest features", vec![]),
                ch("bug-reports", ChannelType::GuildForum, "🛟 Destek & Geri Bildirim", "Report defects", vec![]),
                ch("triage-queue", ChannelType::GuildText, "🔧 Support Internal", "Internal triage queue", staff_only(&["Founder / Admin", "Support Lead", "Support Engineer"])),
                ch("mod-log", ChannelType::GuildText, "🔧 Support Internal", "Security & moderation logs", staff_only(&["Founder / Admin", "Support Lead"])),
                ch("Customer Office Hours", ChannelType::GuildStageVoice, "🔊 Calls", "", vec![]),
                ch("Support Sync", ChannelType::GuildVoice, "🔊 Calls", "", staff_only(&["Founder / Admin", "Support Lead", "Support Engineer"])),
            ],
        },
        TemplateId::EventTournament => TemplateDefinition {
            id,
            key: id.key(),
            name: id.display_name(),
            description: "Event & tournament server with brackets, check-in, team captain comms, referee room, and match stages.",
            roles: vec![
                role_spec("Spectator", 0x95A5A6, false, BASIC_TEXT_PERMS),
                role_spec("Competitor", 0x2ECC71, true, BASIC_TEXT_PERMS),
                role_spec("Team Captain", 0xF1C40F, true, BASIC_TEXT_PERMS),
                role_spec("Referee / Hakem", 0x3498DB, true, MOD_PERMS),
                role_spec("Organizer / Admin", 0xE74C3C, true, Permissions::ADMINISTRATOR),
            ],
            categories: vec![
                "📣 Turnuva Merkezi",
                "⚔️ Katılımcı Alanı",
                "🛡️ Hakem & Organizasyon",
                "🎙️ Sahne & Maç Odaları",
            ],
            channels: vec![
                ch("duyurular", ChannelType::GuildNews, "📣 Turnuva Merkezi", "Turnuva duyuruları", read_only_for_everyone()),
                ch("turnuva-kuralları", ChannelType::GuildText, "📣 Turnuva Merkezi", "Resmi kurallar", read_only_for_everyone()),
                ch("fikstür-ve-bracket", ChannelType::GuildText, "📣 Turnuva Merkezi", "Eşleşmeler ve program", read_only_for_everyone()),
                ch("sonuçlar", ChannelType::GuildText, "📣 Turnuva Merkezi", "Resmi maç sonuçları", read_only_for_everyone()),
                ch("genel-sohbet", ChannelType::GuildText, "⚔️ Katılımcı Alanı", "Turnuva sohbeti", vec![]),
                ch("takım-check-in", ChannelType::GuildText, "⚔️ Katılımcı Alanı", "Maç öncesi yoklama", vec![]),
                ch("kaptan-iletişim", ChannelType::GuildText, "⚔️ Katılımcı Alanı", "Takım kaptanları ve hakemler", staff_only(&["Organizer / Admin", "Referee / Hakem", "Team Captain"])),
                ch("itiraz-destek", ChannelType::GuildForum, "⚔️ Katılımcı Alanı", "Maç itirazları", vec![]),
                ch("hakem-odası", ChannelType::GuildText, "🛡️ Hakem & Organizasyon", "Hakem karar kanalı", staff_only(&["Organizer / Admin", "Referee / Hakem"])),
                ch("mod-log", ChannelType::GuildText, "🛡️ Hakem & Organizasyon", "Güvenlik ve moderasyon kayıtları", staff_only(&["Organizer / Admin", "Referee / Hakem"])),
                ch("Ana Yayın Sahnesi", ChannelType::GuildStageVoice, "🎙️ Sahne & Maç Odaları", "", vec![]),
                ch("Takım A", ChannelType::GuildVoice, "🎙️ Sahne & Maç Odaları", "", vec![]),
                ch("Takım B", ChannelType::GuildVoice, "🎙️ Sahne & Maç Odaları", "", vec![]),
            ],
        },
        TemplateId::TestTemplate => build_test_template(id),
    }
}

fn build_test_template(id: TemplateId) -> TemplateDefinition {
    let restrict_q_j = |extra: Vec<TemplateOverwriteSpec>| -> Vec<TemplateOverwriteSpec> {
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
    };

    let quarantine_room_ow = vec![
        TemplateOverwriteSpec {
            target: TemplateOverwriteTarget::Everyone,
            allow: 0,
            deny: Permissions::VIEW_CHANNEL,
        },
        TemplateOverwriteSpec {
            target: TemplateOverwriteTarget::Role("Quarantined"),
            allow: BASIC_TEXT_PERMS,
            deny: 0,
        },
        TemplateOverwriteSpec {
            target: TemplateOverwriteTarget::Role("Jailed"),
            allow: 0,
            deny: Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES,
        },
        TemplateOverwriteSpec {
            target: TemplateOverwriteTarget::Role("Admin"),
            allow: BASIC_TEXT_PERMS,
            deny: 0,
        },
        TemplateOverwriteSpec {
            target: TemplateOverwriteTarget::Role("Moderator"),
            allow: BASIC_TEXT_PERMS,
            deny: 0,
        },
    ];

    let jail_appeal_ow = vec![
        TemplateOverwriteSpec {
            target: TemplateOverwriteTarget::Everyone,
            allow: 0,
            deny: Permissions::VIEW_CHANNEL,
        },
        TemplateOverwriteSpec {
            target: TemplateOverwriteTarget::Role("Jailed"),
            allow: BASIC_TEXT_PERMS,
            deny: 0,
        },
        TemplateOverwriteSpec {
            target: TemplateOverwriteTarget::Role("Quarantined"),
            allow: 0,
            deny: Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES,
        },
        TemplateOverwriteSpec {
            target: TemplateOverwriteTarget::Role("Admin"),
            allow: BASIC_TEXT_PERMS,
            deny: 0,
        },
        TemplateOverwriteSpec {
            target: TemplateOverwriteTarget::Role("Moderator"),
            allow: BASIC_TEXT_PERMS,
            deny: 0,
        },
    ];

    TemplateDefinition {
        id,
        key: id.key(),
        name: id.display_name(),
        description: "Complete bot QA/test template creating all security, honeypot, quarantine, jail, ticket, filter, and modlog channels & auto-wiring DB state (Anti-Raid kept OFF).",
        roles: vec![
            role_spec("Member", 0x95A5A6, false, BASIC_TEXT_PERMS),
            role_spec("Jailed", 0xE67E22, true, 0),
            role_spec("Quarantined", 0xE74C3C, true, 0),
            role_spec("Trusted (Bypass)", 0x2ECC71, true, BASIC_TEXT_PERMS),
            role_spec("Moderator", 0x3498DB, true, MOD_PERMS),
            role_spec("Admin", 0x9B59B6, true, Permissions::ADMINISTRATOR),
        ],
        categories: vec![
            "📋 Info & Onboarding",
            "🛡️ Moderation & Logs",
            "💬 General & Security Tests",
            "🔒 Restricted & Tickets",
        ],
        channels: vec![
            ch(
                "rules",
                ChannelType::GuildText,
                "📋 Info & Onboarding",
                "Server rules (read-only)",
                restrict_q_j(read_only_for_everyone()),
            ),
            ch(
                "welcome",
                ChannelType::GuildText,
                "📋 Info & Onboarding",
                "Welcome messages",
                restrict_q_j(vec![]),
            ),
            ch(
                "mod-log",
                ChannelType::GuildText,
                "🛡️ Moderation & Logs",
                "Extended ModLog & Security Log channel",
                restrict_q_j(staff_only(&["Admin", "Moderator"])),
            ),
            ch(
                "tickets-logs",
                ChannelType::GuildText,
                "🛡️ Moderation & Logs",
                "Ticket transcript logs",
                restrict_q_j(staff_only(&["Admin", "Moderator"])),
            ),
            ch(
                "general",
                ChannelType::GuildText,
                "💬 General & Security Tests",
                "General chat",
                restrict_q_j(vec![]),
            ),
            ch(
                "honeypot",
                ChannelType::GuildText,
                "💬 General & Security Tests",
                "DO NOT MESSAGE HERE — Automated Honeypot Trap Channel",
                restrict_q_j(vec![]),
            ),
            ch(
                "file-filter-test",
                ChannelType::GuildText,
                "💬 General & Security Tests",
                "File extension allowlist filter test channel",
                restrict_q_j(vec![]),
            ),
            ch(
                "link-filter-test",
                ChannelType::GuildText,
                "💬 General & Security Tests",
                "Phishing & masked link filter test channel",
                restrict_q_j(vec![]),
            ),
            ch(
                "bot-commands",
                ChannelType::GuildText,
                "💬 General & Security Tests",
                "Bot command testing channel",
                restrict_q_j(vec![]),
            ),
            ch(
                "quarantine-room",
                ChannelType::GuildText,
                "🔒 Restricted & Tickets",
                "Quarantined members room",
                quarantine_room_ow,
            ),
            ch(
                "jail-appeal",
                ChannelType::GuildText,
                "🔒 Restricted & Tickets",
                "Jailed members appeal room",
                jail_appeal_ow,
            ),
            ch(
                "tickets-panel",
                ChannelType::GuildText,
                "🔒 Restricted & Tickets",
                "Support & appeal ticket panel",
                restrict_q_j(vec![]),
            ),
        ],
    }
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
    fn all_eleven_templates_exist_and_test_template_has_expected_layout() {
        let all = all_templates();
        assert_eq!(all.len(), 11);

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
            "test_template",
        ] {
            assert!(keys.contains(&expected), "missing template {expected}");
        }

        let test_tpl = find_template("test_template").unwrap();
        let role_names: Vec<&str> = test_tpl.roles.iter().map(|r| r.name).collect();
        for r in [
            "Admin",
            "Moderator",
            "Trusted (Bypass)",
            "Quarantined",
            "Jailed",
            "Member",
        ] {
            assert!(role_names.contains(&r), "missing role {r}");
        }

        let ch_names: Vec<&str> = test_tpl.channels.iter().map(|c| c.name).collect();
        for c in [
            "rules",
            "mod-log",
            "welcome",
            "general",
            "honeypot",
            "quarantine-room",
            "jail-appeal",
            "tickets-panel",
            "tickets-logs",
            "file-filter-test",
            "link-filter-test",
            "bot-commands",
        ] {
            assert!(ch_names.contains(&c), "missing channel {c}");
        }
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
        assert_eq!(summary.channels_created, 16); // 4 categories + 12 channels

        let gs = fx.guilds.get("g1").await.unwrap();
        assert!(!gs.modlog_channel_id.is_empty());
        assert!(!gs.welcome_channel_id.is_empty());

        let ls = fx.logs.get("g1").await.unwrap();
        assert_eq!(ls.single_channel_id, gs.modlog_channel_id);

        let sec = fx.security.get_settings("g1").await.unwrap();
        assert!(!sec.anti_raid_enabled);
        assert_eq!(sec.security_log_channel_id, gs.modlog_channel_id);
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
