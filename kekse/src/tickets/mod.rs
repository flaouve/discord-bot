use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use chrono::{DateTime, SecondsFormat, Utc};
use tracing::{error, warn};

mod panel;
mod transcript;

use crate::bot::embed::sanitize_embed_bounds;
use crate::bot::{
    apply_guild_theme, check_bot_guild_permissions, defer_ephemeral, has_permission, invoker_id,
    is_valid_snowflake, reply_ephemeral, reply_or_edit, truncate_runes, ActionRow, ButtonStyle,
    ChannelType, CommandDef, CommandOption, CommandOptionDef, CommandOptionType,
    CommandOptionValue, Component, CreateChannelSpec, DiscordClient, DiscordError, Embed,
    EmbedField, GuildMemberProfile, Interaction, InteractionContextType, InteractionResponse,
    InteractionResponseData, InteractionResponseType, MessageSend, ModAuditEntry, ModAuditLogger,
    PermissionOverwriteData, Permissions, Router, SelectMenuKind, SelectOption, TextInputStyle,
    DEFAULT_EMBED_COLOR,
};
use crate::config::TicketsConfig;
use crate::i18n::{pick, tr_de_loc, Locale};
use crate::store::{
    GuildRepo, GuildSettings, NewTicketCategory, SecurityRepo, StoreError, TicketCategory,
    TicketRecord, TicketRepo,
};

pub const TICKET_UI_PREFIX: &str = "ticket_ui:";
pub const TICKET_MGR_UI_PREFIX: &str = "ticket_ui:mgr:";
pub const TICKET_MODAL_PREFIX: &str = "ticket_modal:submit:";
pub const TICKET_MGR_MODAL_PREFIX: &str = "ticket_modal:mgr:";
pub const MAX_OPEN_TICKETS_PER_USER: usize = 3;
pub const MAX_MODAL_QUESTIONS: usize = 5;
pub const MAX_MODAL_LABEL_LEN: usize = 45;

static TICKET_CHANNEL_SEQ: AtomicU64 = AtomicU64::new(1);

pub type TicketClock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

#[derive(Clone)]
pub struct TicketService {
    tickets: Arc<TicketRepo>,
    guilds: Arc<GuildRepo>,
    security: Arc<SecurityRepo>,
    audit: Option<Arc<dyn ModAuditLogger>>,
    clock: TicketClock,
    max_open_per_user: usize,
    transcript_fetch_limit: usize,
    default_embed_color: u32,
}

impl TicketService {
    pub fn new(
        tickets: Arc<TicketRepo>,
        guilds: Arc<GuildRepo>,
        security: Arc<SecurityRepo>,
        audit: Option<Arc<dyn ModAuditLogger>>,
    ) -> Self {
        Self::with_clock(tickets, guilds, security, audit, Arc::new(Utc::now))
    }

    pub fn with_clock(
        tickets: Arc<TicketRepo>,
        guilds: Arc<GuildRepo>,
        security: Arc<SecurityRepo>,
        audit: Option<Arc<dyn ModAuditLogger>>,
        clock: TicketClock,
    ) -> Self {
        Self::with_config(
            tickets,
            guilds,
            security,
            audit,
            clock,
            &TicketsConfig::default(),
            DEFAULT_EMBED_COLOR,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn with_config(
        tickets: Arc<TicketRepo>,
        guilds: Arc<GuildRepo>,
        security: Arc<SecurityRepo>,
        audit: Option<Arc<dyn ModAuditLogger>>,
        clock: TicketClock,
        cfg: &TicketsConfig,
        default_embed_color: u32,
    ) -> Self {
        Self {
            tickets,
            guilds,
            security,
            audit,
            clock,
            max_open_per_user: cfg.max_open_per_user.max(1),
            transcript_fetch_limit: cfg.transcript_fetch_limit.max(1),
            default_embed_color,
        }
    }

    pub fn with_runtime_config(mut self, cfg: &TicketsConfig, default_embed_color: u32) -> Self {
        self.max_open_per_user = cfg.max_open_per_user.max(1);
        self.transcript_fetch_limit = cfg.transcript_fetch_limit.max(1);
        self.default_embed_color = default_embed_color;
        self
    }

    pub fn with_custom_clock(mut self, clock: TicketClock) -> Self {
        self.clock = clock;
        self
    }

    pub async fn handle_ticket_cmd(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        if interaction.guild_id.is_empty() {
            return;
        }
        let Some(data) = interaction.application_command_data() else {
            return;
        };
        let Some((sub, opts)) = data.subcommand() else {
            self.open_manage_panel(client.as_ref(), &interaction, false, "")
                .await;
            return;
        };
        let sub = sub.to_string();
        let opts = opts.to_vec();

        match sub.as_str() {
            "manage" => {
                self.open_manage_panel(client.as_ref(), &interaction, false, "")
                    .await;
            }
            "setup-defaults" => self.cmd_setup_defaults(client, interaction, &opts).await,
            "category-add" => self.cmd_category_add(client, interaction, &opts).await,
            "category-remove" => self.cmd_category_remove(client, interaction, &opts).await,
            "panel" => self.cmd_panel(client, interaction, &opts).await,
            "claim" => self.cmd_claim(client, interaction).await,
            "close" => self.cmd_close(client, interaction, &opts).await,
            _ => {
                let locale = Locale::from_interaction(&interaction);
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Unknown `/ticket` subcommand.",
                        "Bilinmeyen `/ticket` alt komutu.",
                        "Unbekannter `/ticket`-Unterbefehl.",
                    ),
                )
                .await;
            }
        }
    }

    pub async fn handle_component(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        if interaction.guild_id.is_empty() {
            return;
        }
        let Some(data) = interaction.message_component_data() else {
            return;
        };
        let action = data
            .custom_id
            .strip_prefix(TICKET_UI_PREFIX)
            .unwrap_or(&data.custom_id)
            .to_string();

        if let Some(mgr_action) = action.strip_prefix("mgr:") {
            self.handle_mgr_component(client, interaction, mgr_action)
                .await;
            return;
        }

        if action == "select" {
            let locale = Locale::from_interaction(&interaction);
            let Some(slug) = data.values.first().cloned() else {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Please select a ticket category.",
                        "Lütfen bir destek bileti kategorisi seçin.",
                        "Bitte wähle eine Ticket-Kategorie aus.",
                    ),
                )
                .await;
                return;
            };
            self.handle_open_request(client, interaction, &slug).await;
            return;
        }

        if let Some(slug) = action.strip_prefix("open:") {
            let slug = slug.to_string();
            self.handle_open_request(client, interaction, &slug).await;
            return;
        }

        match action.as_str() {
            "claim" => self.cmd_claim(client, interaction).await,
            "close" => self.cmd_close(client, interaction, &[]).await,
            _ => {
                let locale = Locale::from_interaction(&interaction);
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Unknown ticket control action.",
                        "Bilinmeyen destek bileti kontrol işlemi.",
                        "Unbekannte Ticket-Steuerungsaktion.",
                    ),
                )
                .await;
            }
        }
    }

    pub async fn handle_modal(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        if interaction.guild_id.is_empty() {
            return;
        }
        let locale = Locale::from_interaction(&interaction);
        let Some(data) = interaction.modal_submit_data() else {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Invalid ticket form submission.",
                    "Geçersiz destek bileti form gönderimi.",
                    "Ungültige Ticket-Formularübermittlung.",
                ),
            )
            .await;
            return;
        };
        let Some(slug) = data.custom_id.strip_prefix(TICKET_MODAL_PREFIX) else {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Unknown ticket form.",
                    "Bilinmeyen destek bileti formu.",
                    "Unbekanntes Ticket-Formular.",
                ),
            )
            .await;
            return;
        };

        let deferred = defer_ephemeral(&client, &interaction).await;
        let category = match self
            .tickets
            .get_category_by_slug(&interaction.guild_id, slug)
            .await
        {
            Ok(Some(c)) if c.enabled => c,
            Ok(Some(_)) => {
                reply_or_edit(
                    &client,
                    &interaction,
                    deferred,
                    pick(
                        locale,
                        "That ticket category is currently disabled.",
                        "Bu destek bileti kategorisi şu anda devre dışı.",
                        "Diese Ticket-Kategorie ist derzeit deaktiviert.",
                    ),
                )
                .await;
                return;
            }
            Ok(None) => {
                reply_or_edit(
                    &client,
                    &interaction,
                    deferred,
                    pick(
                        locale,
                        "That ticket category no longer exists.",
                        "Bu destek bileti kategorisi artık mevcut değil.",
                        "Diese Ticket-Kategorie existiert nicht mehr.",
                    ),
                )
                .await;
                return;
            }
            Err(err) => {
                let msg = match locale {
                    Locale::En => format!("Failed to load ticket category: {err}"),
                    Locale::Tr => format!("Destek bileti kategorisi yüklenemedi: {err}"),
                    Locale::De => format!("Ticket-Kategorie konnte nicht geladen werden: {err}"),
                };
                reply_or_edit(&client, &interaction, deferred, &msg).await;
                return;
            }
        };

        let mut answers = Vec::new();
        for idx in 0..category.questions.len().min(MAX_MODAL_QUESTIONS) {
            let key = format!("q_{idx}");
            let val = data
                .get_value(&key)
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            answers.push(val);
        }

        let opener_id = invoker_id(&interaction);
        match self
            .open_ticket_channel_localized(
                Arc::clone(&client),
                &interaction.guild_id,
                &opener_id,
                &category,
                &answers,
                locale,
            )
            .await
        {
            Ok(ticket) => {
                let msg = match locale {
                    Locale::En => format!(
                        "Ticket **#{}** created: <#{}>",
                        ticket.ticket_number, ticket.channel_id
                    ),
                    Locale::Tr => format!(
                        "Destek bileti **#{}** oluşturuldu: <#{}>",
                        ticket.ticket_number, ticket.channel_id
                    ),
                    Locale::De => format!(
                        "Ticket **#{}** erstellt: <#{}>",
                        ticket.ticket_number, ticket.channel_id
                    ),
                };
                reply_or_edit(&client, &interaction, deferred, &msg).await;
            }
            Err(err) => {
                reply_or_edit(&client, &interaction, deferred, &err).await;
            }
        }
    }

    async fn cmd_setup_defaults(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
        opts: &[CommandOption],
    ) {
        let locale = Locale::from_interaction(&interaction);
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "You need Manage Server permission to configure tickets.",
                    "Destek biletlerini yapılandırmak için Sunucuyu Yönet iznine ihtiyacınız var.",
                    "Du benötigst die Berechtigung Server verwalten, um Tickets zu konfigurieren.",
                ),
            )
            .await;
            return;
        }
        let deferred = defer_ephemeral(&client, &interaction).await;

        let log_channel_id = sub_channel_id(opts, "log_channel")
            .unwrap_or_default()
            .to_string();
        let parent_category_id = sub_channel_id(opts, "parent_category")
            .unwrap_or_default()
            .to_string();
        let staff_role_ids = sub_string(opts, "staff_roles")
            .map(parse_role_ids)
            .unwrap_or_default();

        if let Err(err) = validate_channel_in_guild(
            client.as_ref(),
            &interaction.guild_id,
            &log_channel_id,
            "log channel",
        )
        .await
        {
            reply_or_edit(&client, &interaction, deferred, &err).await;
            return;
        }
        if let Err(err) = validate_channel_in_guild(
            client.as_ref(),
            &interaction.guild_id,
            &parent_category_id,
            "parent category",
        )
        .await
        {
            reply_or_edit(&client, &interaction, deferred, &err).await;
            return;
        }

        let defaults = default_categories(
            &interaction.guild_id,
            &staff_role_ids,
            &log_channel_id,
            &parent_category_id,
        );
        let now_ms = (self.clock)().timestamp_millis();
        let mut created_slugs = Vec::new();
        for cat in defaults {
            match self.tickets.upsert_category(cat, now_ms).await {
                Ok(saved) => created_slugs.push(saved.slug),
                Err(err) => {
                    let msg = match locale {
                        Locale::En => format!("Failed to seed default ticket categories: {err}"),
                        Locale::Tr => {
                            format!("Varsayılan destek bileti kategorileri oluşturulamadı: {err}")
                        }
                        Locale::De => {
                            format!(
                                "Standard-Ticket-Kategorien konnten nicht erstellt werden: {err}"
                            )
                        }
                    };
                    reply_or_edit(&client, &interaction, deferred, &msg).await;
                    return;
                }
            }
        }

        self.emit_bot_log(
            Arc::clone(&client),
            ModAuditEntry {
                guild_id: interaction.guild_id.clone(),
                event_type: "bot_ticket".to_string(),
                action: "Ticket Defaults Configured".to_string(),
                target_id: log_channel_id.clone(),
                moderator_id: invoker_id(&interaction),
                reason: "Default ticket categories configured".to_string(),
                details: format!("Categories: {}", created_slugs.join(", ")),
            },
        )
        .await;

        let msg = match locale {
            Locale::En => format!(
                "Configured default ticket categories: `{}`.",
                created_slugs.join("`, `")
            ),
            Locale::Tr => format!(
                "Varsayılan destek bileti kategorileri yapılandırıldı: `{}`.",
                created_slugs.join("`, `")
            ),
            Locale::De => format!(
                "Standard-Ticket-Kategorien eingerichtet: `{}`.",
                created_slugs.join("`, `")
            ),
        };
        reply_or_edit(&client, &interaction, deferred, &msg).await;
    }

    async fn cmd_category_add(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
        opts: &[CommandOption],
    ) {
        let locale = Locale::from_interaction(&interaction);
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "You need Manage Server permission to manage ticket categories.",
                    "Destek bileti kategorilerini yönetmek için Sunucuyu Yönet iznine ihtiyacınız var.",
                    "Du benötigst die Berechtigung Server verwalten, um Ticket-Kategorien zu verwalten.",
                ),
            )
            .await;
            return;
        }
        let deferred = defer_ephemeral(&client, &interaction).await;

        let raw_slug = sub_string(opts, "slug").unwrap_or_default();
        let slug = normalize_slug(raw_slug);
        if slug.is_empty() {
            reply_or_edit(
                &client,
                &interaction,
                deferred,
                pick(
                    locale,
                    "Slug must contain letters or numbers (e.g. `vip-support`).",
                    "Kısa ad (slug) harf veya rakam içermelidir (örn. `vip-support`).",
                    "Der Slug muss Buchstaben oder Zahlen enthalten (z. B. `vip-support`).",
                ),
            )
            .await;
            return;
        }
        let name = sub_string(opts, "name")
            .unwrap_or_default()
            .trim()
            .to_string();
        if name.is_empty() {
            reply_or_edit(
                &client,
                &interaction,
                deferred,
                pick(
                    locale,
                    "Category name cannot be empty.",
                    "Kategori adı boş olamaz.",
                    "Der Kategoriename darf nicht leer sein.",
                ),
            )
            .await;
            return;
        }
        let description = sub_string(opts, "description")
            .unwrap_or_default()
            .trim()
            .to_string();
        let staff_role_ids = sub_string(opts, "staff_roles")
            .map(parse_role_ids)
            .unwrap_or_default();
        let log_channel_id = sub_channel_id(opts, "log_channel")
            .unwrap_or_default()
            .to_string();
        let parent_category_id = sub_channel_id(opts, "parent_category")
            .unwrap_or_default()
            .to_string();
        let questions = sub_string(opts, "questions")
            .map(parse_questions)
            .unwrap_or_default();

        if let Err(err) = validate_channel_in_guild(
            client.as_ref(),
            &interaction.guild_id,
            &log_channel_id,
            "log channel",
        )
        .await
        {
            reply_or_edit(&client, &interaction, deferred, &err).await;
            return;
        }
        if let Err(err) = validate_channel_in_guild(
            client.as_ref(),
            &interaction.guild_id,
            &parent_category_id,
            "parent category",
        )
        .await
        {
            reply_or_edit(&client, &interaction, deferred, &err).await;
            return;
        }

        let now_ms = (self.clock)().timestamp_millis();
        match self
            .tickets
            .upsert_category(
                NewTicketCategory {
                    guild_id: interaction.guild_id.clone(),
                    slug: slug.clone(),
                    name: truncate_runes(&name, 100),
                    description: truncate_runes(&description, 100),
                    staff_role_ids,
                    log_channel_id,
                    parent_category_id,
                    questions: questions.clone(),
                    enabled: true,
                },
                now_ms,
            )
            .await
        {
            Ok(saved) => {
                let msg = match locale {
                    Locale::En => format!(
                        "Saved ticket category **{}** (`{}`) with {} modal question(s).",
                        saved.name,
                        saved.slug,
                        saved.questions.len()
                    ),
                    Locale::Tr => format!(
                        "**{}** (`{}`) destek bileti kategorisi {} form sorusuyla kaydedildi.",
                        saved.name,
                        saved.slug,
                        saved.questions.len()
                    ),
                    Locale::De => format!(
                        "Ticket-Kategorie **{}** (`{}`) gespeichert ({} Formularfrage(n)).",
                        saved.name,
                        saved.slug,
                        saved.questions.len()
                    ),
                };
                reply_or_edit(&client, &interaction, deferred, &msg).await;
            }
            Err(err) => {
                let msg = match locale {
                    Locale::En => format!("Failed to save ticket category: {err}"),
                    Locale::Tr => format!("Destek bileti kategorisi kaydedilemedi: {err}"),
                    Locale::De => {
                        format!("Ticket-Kategorie konnte nicht gespeichert werden: {err}")
                    }
                };
                reply_or_edit(&client, &interaction, deferred, &msg).await;
            }
        }
    }

    async fn cmd_category_remove(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
        opts: &[CommandOption],
    ) {
        let locale = Locale::from_interaction(&interaction);
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "You need Manage Server permission to manage ticket categories.",
                    "Destek bileti kategorilerini yönetmek için Sunucuyu Yönet iznine ihtiyacınız var.",
                    "Du benötigst die Berechtigung Server verwalten, um Ticket-Kategorien zu verwalten.",
                ),
            )
            .await;
            return;
        }
        let deferred = defer_ephemeral(&client, &interaction).await;
        let slug = normalize_slug(sub_string(opts, "slug").unwrap_or_default());
        if slug.is_empty() {
            reply_or_edit(
                &client,
                &interaction,
                deferred,
                pick(
                    locale,
                    "Category slug is required.",
                    "Kategori kısa adı (slug) zorunludur.",
                    "Kategorie-Slug ist erforderlich.",
                ),
            )
            .await;
            return;
        }

        match self
            .tickets
            .delete_category(&interaction.guild_id, &slug)
            .await
        {
            Ok(true) => {
                let msg = match locale {
                    Locale::En => format!("Removed ticket category `{slug}`."),
                    Locale::Tr => format!("`{slug}` destek bileti kategorisi kaldırıldı."),
                    Locale::De => format!("Ticket-Kategorie `{slug}` entfernt."),
                };
                reply_or_edit(&client, &interaction, deferred, &msg).await;
            }
            Ok(false) => {
                let msg = match locale {
                    Locale::En => format!("Ticket category `{slug}` was not found."),
                    Locale::Tr => format!("`{slug}` destek bileti kategorisi bulunamadı."),
                    Locale::De => format!("Ticket-Kategorie `{slug}` wurde nicht gefunden."),
                };
                reply_or_edit(&client, &interaction, deferred, &msg).await;
            }
            Err(err) => {
                let msg = match locale {
                    Locale::En => format!("Failed to remove ticket category: {err}"),
                    Locale::Tr => format!("Destek bileti kategorisi kaldırılamadı: {err}"),
                    Locale::De => format!("Ticket-Kategorie konnte nicht entfernt werden: {err}"),
                };
                reply_or_edit(&client, &interaction, deferred, &msg).await;
            }
        }
    }

    pub(super) async fn post_ticket_panel_to_channel(
        &self,
        client: &dyn DiscordClient,
        guild_id: &str,
        target_channel_id: &str,
        title: Option<&str>,
        description: Option<&str>,
        locale: Locale,
    ) -> Result<(), String> {
        if target_channel_id.is_empty() {
            return Err(pick(
                locale,
                "Target channel is required.",
                "Hedef kanal zorunludur.",
                "Zielkanal ist erforderlich.",
            )
            .to_string());
        }
        validate_channel_in_guild(client, guild_id, target_channel_id, "target channel").await?;

        let categories = self
            .tickets
            .list_categories(guild_id)
            .await
            .map_err(|err| match locale {
                Locale::En => format!("Failed to load ticket categories: {err}"),
                Locale::Tr => format!("Destek bileti kategorileri yüklenemedi: {err}"),
                Locale::De => format!("Ticket-Kategorien konnten nicht geladen werden: {err}"),
            })?
            .into_iter()
            .filter(|c| c.enabled)
            .collect::<Vec<_>>();
        if categories.is_empty() {
            return Err(pick(
                locale,
                "No enabled ticket categories found. Run `/ticket setup-defaults` or `/ticket category-add` first.",
                "Etkin destek bileti kategorisi bulunamadı. Önce `/ticket setup-defaults` veya `/ticket category-add` çalıştırın.",
                "Keine aktivierten Ticket-Kategorien gefunden. Führe zuerst `/ticket setup-defaults` oder `/ticket category-add` aus.",
            )
            .to_string());
        }

        let theme = self.guilds.get(guild_id).await.unwrap_or_default();

        let title = title
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(pick(
                locale,
                "Support Tickets",
                "Destek Biletleri",
                "Support-Tickets",
            ));
        let custom_desc = description.map(str::trim).filter(|s| !s.is_empty());

        let mut body = custom_desc
            .unwrap_or(pick(
                locale,
                "Select a category below to open a private support ticket.",
                "Özel bir destek bileti açmak için aşağıdan bir kategori seçin.",
                "Wähle unten eine Kategorie aus, um ein privates Support-Ticket zu öffnen.",
            ))
            .to_string();
        body.push_str("\n\n");
        for cat in &categories {
            if cat.description.trim().is_empty() {
                body.push_str(&format!("• **{}** (`{}`)\n", cat.name, cat.slug));
            } else {
                body.push_str(&format!("• **{}** — {}\n", cat.name, cat.description));
            }
        }

        let mut embed = Embed {
            title: truncate_runes(title, 256),
            description: truncate_runes(body.trim(), 4096),
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &theme.embed_color,
            &theme.embed_footer,
            self.default_embed_color,
        );
        sanitize_embed_bounds(&mut embed);

        let select_options: Vec<SelectOption> = categories
            .iter()
            .take(25)
            .map(|c| SelectOption {
                label: truncate_runes(&c.name, 100),
                value: c.slug.clone(),
                description: truncate_runes(&c.description, 100),
                default: false,
            })
            .collect();

        let mut rows = vec![ActionRow {
            components: vec![Component::SelectMenu {
                kind: SelectMenuKind::String,
                custom_id: format!("{TICKET_UI_PREFIX}select"),
                placeholder: pick(
                    locale,
                    "Choose a ticket category...",
                    "Bir destek bileti kategorisi seçin...",
                    "Ticket-Kategorie auswählen...",
                )
                .to_string(),
                min_values: Some(1),
                max_values: Some(1),
                options: select_options,
                channel_types: Vec::new(),
                disabled: false,
            }],
        }];

        if categories.len() <= 5 {
            let btns = categories
                .iter()
                .map(|c| Component::Button {
                    custom_id: format!("{TICKET_UI_PREFIX}open:{}", c.slug),
                    label: truncate_runes(&c.name, 80),
                    style: ButtonStyle::Primary,
                    disabled: false,
                    url: None,
                })
                .collect();
            rows.push(ActionRow { components: btns });
        }

        let msg = MessageSend {
            embeds: vec![embed],
            components: rows,
            ..Default::default()
        };

        client
            .channel_message_send_complex(target_channel_id, msg)
            .await
            .map_err(|err| match locale {
                Locale::En => {
                    format!("Failed to post ticket panel in <#{target_channel_id}>: {err}")
                }
                Locale::Tr => {
                    format!("Destek bileti paneli <#{target_channel_id}> kanalına gönderilemedi: {err}")
                }
                Locale::De => {
                    format!("Ticket-Panel konnte nicht in <#{target_channel_id}> gesendet werden: {err}")
                }
            })
    }

    async fn cmd_panel(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
        opts: &[CommandOption],
    ) {
        let locale = Locale::from_interaction(&interaction);
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "You need Manage Server permission to post a ticket panel.",
                    "Destek bileti paneli göndermek için Sunucuyu Yönet iznine ihtiyacınız var.",
                    "Du benötigst die Berechtigung Server verwalten, um ein Ticket-Panel zu posten.",
                ),
            )
            .await;
            return;
        }
        let deferred = defer_ephemeral(&client, &interaction).await;
        let target_channel_id = sub_channel_id(opts, "channel")
            .filter(|s| !s.is_empty())
            .unwrap_or(&interaction.channel_id)
            .to_string();

        match self
            .post_ticket_panel_to_channel(
                client.as_ref(),
                &interaction.guild_id,
                &target_channel_id,
                sub_string(opts, "title"),
                sub_string(opts, "description"),
                locale,
            )
            .await
        {
            Ok(()) => {
                let msg = match locale {
                    Locale::En => format!("Posted ticket panel to <#{target_channel_id}>."),
                    Locale::Tr => {
                        format!("Destek bileti paneli <#{target_channel_id}> kanalına gönderildi.")
                    }
                    Locale::De => format!("Ticket-Panel in <#{target_channel_id}> gepostet."),
                };
                reply_or_edit(&client, &interaction, deferred, &msg).await;
            }
            Err(err) => {
                reply_or_edit(&client, &interaction, deferred, &err).await;
            }
        }
    }

    async fn handle_open_request(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
        slug: &str,
    ) {
        let locale = Locale::from_interaction(&interaction);
        let opener_id = invoker_id(&interaction);
        if opener_id.is_empty() {
            return;
        }

        let category = match self
            .tickets
            .get_category_by_slug(&interaction.guild_id, slug)
            .await
        {
            Ok(Some(c)) if c.enabled => c,
            Ok(Some(_)) => {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "This ticket category is currently disabled.",
                        "Bu destek bileti kategorisi şu anda devre dışı.",
                        "Diese Ticket-Kategorie ist derzeit deaktiviert.",
                    ),
                )
                .await;
                return;
            }
            Ok(None) => {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Ticket category not found.",
                        "Destek bileti kategorisi bulunamadı.",
                        "Ticket-Kategorie nicht gefunden.",
                    ),
                )
                .await;
                return;
            }
            Err(err) => {
                let msg = match locale {
                    Locale::En => format!("Failed to load ticket category: {err}"),
                    Locale::Tr => format!("Destek bileti kategorisi yüklenemedi: {err}"),
                    Locale::De => format!("Ticket-Kategorie konnte nicht geladen werden: {err}"),
                };
                reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                return;
            }
        };

        match self
            .tickets
            .count_open_tickets_by_opener(&interaction.guild_id, &opener_id)
            .await
        {
            Ok(count) if count >= self.max_open_per_user => {
                let max = self.max_open_per_user;
                let msg = match locale {
                    Locale::En => format!(
                        "You already have {count} open tickets (maximum {max}). Please close an existing ticket first."
                    ),
                    Locale::Tr => format!(
                        "Zaten {count} açık destek biletiniz var (en fazla {max}). Lütfen önce mevcut bir bileti kapatın."
                    ),
                    Locale::De => format!(
                        "Du hast bereits {count} offene Tickets (Maximum {max}). Bitte schließe zuerst ein bestehendes Ticket."
                    ),
                };
                reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                return;
            }
            Ok(_) => {}
            Err(err) => {
                let msg = match locale {
                    Locale::En => format!("Failed to check open ticket limit: {err}"),
                    Locale::Tr => format!("Açık destek bileti sınırı kontrol edilemedi: {err}"),
                    Locale::De => {
                        format!("Limit für offene Tickets konnte nicht geprüft werden: {err}")
                    }
                };
                reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                return;
            }
        }

        if category.questions.is_empty() {
            let deferred = defer_ephemeral(&client, &interaction).await;
            match self
                .open_ticket_channel_localized(
                    Arc::clone(&client),
                    &interaction.guild_id,
                    &opener_id,
                    &category,
                    &[],
                    locale,
                )
                .await
            {
                Ok(ticket) => {
                    let msg = match locale {
                        Locale::En => format!(
                            "Ticket **#{}** created: <#{}>",
                            ticket.ticket_number, ticket.channel_id
                        ),
                        Locale::Tr => format!(
                            "Destek bileti **#{}** oluşturuldu: <#{}>",
                            ticket.ticket_number, ticket.channel_id
                        ),
                        Locale::De => format!(
                            "Ticket **#{}** erstellt: <#{}>",
                            ticket.ticket_number, ticket.channel_id
                        ),
                    };
                    reply_or_edit(&client, &interaction, deferred, &msg).await;
                }
                Err(err) => {
                    reply_or_edit(&client, &interaction, deferred, &err).await;
                }
            }
            return;
        }

        let placeholder = pick(
            locale,
            "Enter your answer...",
            "Yanıtınızı girin...",
            "Deine Antwort eingeben...",
        );
        let rows: Vec<ActionRow> = category
            .questions
            .iter()
            .take(MAX_MODAL_QUESTIONS)
            .enumerate()
            .map(|(idx, q)| ActionRow {
                components: vec![Component::TextInput {
                    custom_id: format!("q_{idx}"),
                    label: truncate_runes(q, MAX_MODAL_LABEL_LEN),
                    style: TextInputStyle::Paragraph,
                    placeholder: placeholder.to_string(),
                    value: String::new(),
                    required: true,
                    min_length: None,
                    max_length: Some(1000),
                }],
            })
            .collect();

        let resp = InteractionResponse {
            kind: InteractionResponseType::Modal,
            data: Some(InteractionResponseData {
                custom_id: format!("{TICKET_MODAL_PREFIX}{}", category.slug),
                title: truncate_runes(&category.name, 45),
                components: rows,
                ..Default::default()
            }),
        };
        if let Err(err) = client.interaction_respond(&interaction, resp).await {
            error!(guild_id = %interaction.guild_id, error = %err, "failed to open ticket modal");
        }
    }

    #[cfg(test)]
    async fn open_ticket_channel(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        opener_id: &str,
        category: &TicketCategory,
        answers: &[String],
    ) -> Result<TicketRecord, String> {
        self.open_ticket_channel_localized(
            client,
            guild_id,
            opener_id,
            category,
            answers,
            Locale::En,
        )
        .await
    }

    async fn open_ticket_channel_localized(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        opener_id: &str,
        category: &TicketCategory,
        answers: &[String],
        locale: Locale,
    ) -> Result<TicketRecord, String> {
        let open_count = self
            .tickets
            .count_open_tickets_by_opener(guild_id, opener_id)
            .await
            .map_err(|e| match locale {
                Locale::En => format!("Failed to check open ticket limit: {e}"),
                Locale::Tr => format!("Açık destek bileti sınırı kontrol edilemedi: {e}"),
                Locale::De => format!("Limit für offene Tickets konnte nicht geprüft werden: {e}"),
            })?;
        if open_count >= self.max_open_per_user {
            let max = self.max_open_per_user;
            return Err(match locale {
                Locale::En => {
                    format!("You already have {open_count} open tickets (maximum {max}).")
                }
                Locale::Tr => {
                    format!("Zaten {open_count} açık destek biletiniz var (en fazla {max}).")
                }
                Locale::De => {
                    format!("Du hast bereits {open_count} offene Tickets (Maximum {max}).")
                }
            });
        }

        check_bot_guild_permissions(client.as_ref(), guild_id, Permissions::MANAGE_CHANNELS)
            .await?;

        let access_perms = Permissions::VIEW_CHANNEL
            | Permissions::SEND_MESSAGES
            | Permissions::READ_MESSAGE_HISTORY
            | Permissions::ATTACH_FILES;

        let mut overwrites = vec![
            PermissionOverwriteData {
                id: guild_id.to_string(),
                kind: 0,
                allow: 0,
                deny: Permissions::VIEW_CHANNEL,
            },
            PermissionOverwriteData {
                id: opener_id.to_string(),
                kind: 1,
                allow: access_perms,
                deny: 0,
            },
        ];

        let bot_id = client.bot_user_id();
        if !bot_id.is_empty() && bot_id != opener_id {
            overwrites.push(PermissionOverwriteData {
                id: bot_id,
                kind: 1,
                allow: access_perms | Permissions::MANAGE_CHANNELS,
                deny: 0,
            });
        }

        let mut seen_roles = HashSet::new();
        for rid in &category.staff_role_ids {
            if !rid.is_empty() && rid != guild_id && seen_roles.insert(rid.clone()) {
                overwrites.push(PermissionOverwriteData {
                    id: rid.clone(),
                    kind: 0,
                    allow: access_perms,
                    deny: 0,
                });
            }
        }

        let now = (self.clock)();
        let now_ms = now.timestamp_millis();
        let ch_name = build_ticket_channel_name(&category.slug, opener_id, now_ms);
        let parent_id =
            (!category.parent_category_id.is_empty()).then(|| category.parent_category_id.clone());

        let channel = client
            .guild_channel_create(
                guild_id,
                CreateChannelSpec {
                    name: ch_name,
                    kind: ChannelType::GuildText,
                    parent_id,
                    position: None,
                    topic: Some(format!("Ticket opened by {opener_id} ({})", category.name)),
                    nsfw: Some(false),
                    rate_limit_per_user: None,
                    bitrate: None,
                    user_limit: None,
                    permission_overwrites: overwrites,
                },
            )
            .await
            .map_err(|e| format!("Failed to create private ticket channel: {e}"))?;

        let ticket = match self
            .tickets
            .create_ticket_atomic_with_limit(
                guild_id,
                category.id,
                &channel.id,
                opener_id,
                answers,
                now_ms,
                self.max_open_per_user,
            )
            .await
        {
            Ok(rec) => rec,
            Err(err) => {
                if let Err(del_err) = client.guild_channel_delete(&channel.id).await {
                    warn!(
                        guild_id,
                        channel_id = %channel.id,
                        error = %del_err,
                        "failed to roll back orphaned ticket channel after DB insert error"
                    );
                }
                return Err(match err {
                    StoreError::Validation(msg) => msg,
                    other => {
                        warn!(guild_id, error = %other, "failed to record ticket in database");
                        pick(
                            locale,
                            "Failed to record ticket in database. Please try again later.",
                            "Destek bileti veritabanına kaydedilemedi. Lütfen daha sonra tekrar deneyin.",
                            "Ticket konnte nicht in der Datenbank gespeichert werden. Bitte versuche es später erneut.",
                        )
                        .to_string()
                    }
                });
            }
        };

        let theme = self.guilds.get(guild_id).await.unwrap_or_default();

        let mut fields = vec![
            EmbedField {
                name: pick(locale, "Opener", "Açan", "Erstellt von").to_string(),
                value: format!("<@{opener_id}>"),
                inline: true,
            },
            EmbedField {
                name: pick(locale, "Category", "Kategori", "Kategorie").to_string(),
                value: truncate_runes(&category.name, 1024),
                inline: true,
            },
        ];

        for (idx, q) in category
            .questions
            .iter()
            .take(MAX_MODAL_QUESTIONS)
            .enumerate()
        {
            let ans = answers
                .get(idx)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .unwrap_or(pick(
                    locale,
                    "(no answer)",
                    "(yanıt yok)",
                    "(keine Antwort)",
                ));
            fields.push(EmbedField {
                name: truncate_runes(q, 256),
                value: truncate_runes(ans, 1024),
                inline: false,
            });
        }

        let mut embed = Embed {
            title: truncate_runes(
                &match locale {
                    Locale::En => format!("Ticket #{} — {}", ticket.ticket_number, category.name),
                    Locale::Tr => format!("Bilet #{} — {}", ticket.ticket_number, category.name),
                    Locale::De => format!("Ticket #{} — {}", ticket.ticket_number, category.name),
                },
                256,
            ),
            description: pick(
                locale,
                "Staff will be with you shortly. Use the buttons below to claim or close this ticket.",
                "Yetkili ekibimiz kısa süre içinde sizinle ilgilenecektir. Bu bileti üstlenmek veya kapatmak için aşağıdaki düğmeleri kullanın.",
                "Unser Team kümmert sich in Kürze um dein Anliegen. Nutze die Schaltflächen unten, um dieses Ticket zu übernehmen oder zu schließen.",
            )
            .to_string(),
            fields,
            timestamp: Some(now.to_rfc3339_opts(SecondsFormat::Secs, true)),
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &theme.embed_color,
            &theme.embed_footer,
            self.default_embed_color,
        );
        sanitize_embed_bounds(&mut embed);

        let controls = vec![ActionRow {
            components: vec![
                Component::Button {
                    custom_id: format!("{TICKET_UI_PREFIX}claim"),
                    label: pick(locale, "Claim Ticket", "Bileti Üstlen", "Ticket übernehmen")
                        .to_string(),
                    style: ButtonStyle::Primary,
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    custom_id: format!("{TICKET_UI_PREFIX}close"),
                    label: pick(locale, "Close Ticket", "Bileti Kapat", "Ticket schließen")
                        .to_string(),
                    style: ButtonStyle::Danger,
                    disabled: false,
                    url: None,
                },
            ],
        }];

        let staff_mentions: String = category
            .staff_role_ids
            .iter()
            .map(|r| format!("<@&{r}>"))
            .collect::<Vec<_>>()
            .join(" ");
        let content = if staff_mentions.is_empty() {
            format!("<@{opener_id}>")
        } else {
            format!("<@{opener_id}> {staff_mentions}")
        };

        if let Err(err) = client
            .channel_message_send_complex(
                &channel.id,
                MessageSend {
                    content,
                    embeds: vec![embed],
                    components: controls,
                    suppress_mentions: false,
                },
            )
            .await
        {
            warn!(guild_id, channel_id = %channel.id, error = %err, "failed to send initial ticket message");
        }

        self.emit_bot_log(
            client,
            ModAuditEntry {
                guild_id: guild_id.to_string(),
                event_type: "bot_ticket".to_string(),
                action: "Ticket Opened".to_string(),
                target_id: opener_id.to_string(),
                moderator_id: opener_id.to_string(),
                reason: format!("Category: {}", category.slug),
                details: format!("Ticket #{} in <#{}>", ticket.ticket_number, channel.id),
            },
        )
        .await;

        Ok(ticket)
    }

    async fn cmd_claim(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        let locale = Locale::from_interaction(&interaction);
        let deferred = defer_ephemeral(&client, &interaction).await;
        let caller_id = invoker_id(&interaction);
        let ticket = match self
            .tickets
            .get_ticket_by_channel(&interaction.channel_id)
            .await
        {
            Ok(Some(t)) if t.guild_id == interaction.guild_id => t,
            Ok(Some(_)) | Ok(None) => {
                reply_or_edit(
                    &client,
                    &interaction,
                    deferred,
                    pick(
                        locale,
                        "This channel is not an active ticket.",
                        "Bu kanal aktif bir destek bileti değil.",
                        "Dieser Kanal ist kein aktives Ticket.",
                    ),
                )
                .await;
                return;
            }
            Err(err) => {
                let msg = match locale {
                    Locale::En => format!("Failed to look up ticket: {err}"),
                    Locale::Tr => format!("Destek bileti sorgulanamadı: {err}"),
                    Locale::De => format!("Ticket konnte nicht abgerufen werden: {err}"),
                };
                reply_or_edit(&client, &interaction, deferred, &msg).await;
                return;
            }
        };

        if ticket.status != "open" {
            reply_or_edit(
                &client,
                &interaction,
                deferred,
                pick(
                    locale,
                    "This ticket is already closed.",
                    "Bu destek bileti zaten kapatılmış.",
                    "Dieses Ticket ist bereits geschlossen.",
                ),
            )
            .await;
            return;
        }

        let category = self
            .tickets
            .get_category(&interaction.guild_id, ticket.category_id)
            .await
            .ok()
            .flatten();

        if !self
            .is_ticket_staff_or_mod(&client, &interaction, category.as_ref(), &caller_id)
            .await
        {
            reply_or_edit(
                &client,
                &interaction,
                deferred,
                pick(
                    locale,
                    "Only ticket staff or members with Manage Channels can claim tickets.",
                    "Biletleri yalnızca destek yetkilileri veya Kanalları Yönet iznine sahip üyeler üstlenebilir.",
                    "Nur Ticket-Personal oder Mitglieder mit Kanäle verwalten können Tickets übernehmen.",
                ),
            )
            .await;
            return;
        }

        match self
            .tickets
            .claim_ticket(&interaction.guild_id, ticket.id, &caller_id)
            .await
        {
            Ok(true) => {
                let announce = match locale {
                    Locale::En => format!(
                        "Ticket #{} claimed by <@{caller_id}>.",
                        ticket.ticket_number
                    ),
                    Locale::Tr => format!(
                        "Destek bileti #{} <@{caller_id}> tarafından üstlenildi.",
                        ticket.ticket_number
                    ),
                    Locale::De => format!(
                        "Ticket #{} wurde von <@{caller_id}> übernommen.",
                        ticket.ticket_number
                    ),
                };
                let _ = client
                    .channel_message_send(&ticket.channel_id, &announce)
                    .await;
                self.emit_bot_log(
                    Arc::clone(&client),
                    ModAuditEntry {
                        guild_id: interaction.guild_id.clone(),
                        event_type: "bot_ticket".to_string(),
                        action: "Ticket Claimed".to_string(),
                        target_id: ticket.opener_id.clone(),
                        moderator_id: caller_id.clone(),
                        reason: format!("Ticket #{} claimed", ticket.ticket_number),
                        details: format!("Channel: <#{}>", ticket.channel_id),
                    },
                )
                .await;
                let msg = match locale {
                    Locale::En => format!("You claimed ticket **#{}**.", ticket.ticket_number),
                    Locale::Tr => {
                        format!("**#{}** numaralı bileti üstlendiniz.", ticket.ticket_number)
                    }
                    Locale::De => {
                        format!("Du hast Ticket **#{}** übernommen.", ticket.ticket_number)
                    }
                };
                reply_or_edit(&client, &interaction, deferred, &msg).await;
            }
            Ok(false) => {
                reply_or_edit(
                    &client,
                    &interaction,
                    deferred,
                    pick(
                        locale,
                        "Ticket could not be claimed (already closed).",
                        "Destek bileti üstlenilemedi (zaten kapalı).",
                        "Ticket konnte nicht übernommen werden (bereits geschlossen).",
                    ),
                )
                .await;
            }
            Err(err) => {
                let msg = match locale {
                    Locale::En => format!("Failed to claim ticket: {err}"),
                    Locale::Tr => format!("Destek bileti üstlenilemedi: {err}"),
                    Locale::De => format!("Ticket konnte nicht übernommen werden: {err}"),
                };
                reply_or_edit(&client, &interaction, deferred, &msg).await;
            }
        }
    }

    async fn cmd_close(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
        opts: &[CommandOption],
    ) {
        let locale = Locale::from_interaction(&interaction);
        let deferred = defer_ephemeral(&client, &interaction).await;
        let caller_id = invoker_id(&interaction);
        let reason = sub_string(opts, "reason")
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| {
                pick(
                    locale,
                    "Closed by user/staff",
                    "Kullanıcı/yetkili tarafından kapatıldı",
                    "Von Benutzer/Team geschlossen",
                )
                .to_string()
            });

        let ticket = match self
            .tickets
            .get_ticket_by_channel(&interaction.channel_id)
            .await
        {
            Ok(Some(t)) if t.guild_id == interaction.guild_id => t,
            Ok(Some(_)) | Ok(None) => {
                reply_or_edit(
                    &client,
                    &interaction,
                    deferred,
                    pick(
                        locale,
                        "This channel is not an active ticket.",
                        "Bu kanal aktif bir destek bileti değil.",
                        "Dieser Kanal ist kein aktives Ticket.",
                    ),
                )
                .await;
                return;
            }
            Err(err) => {
                let msg = match locale {
                    Locale::En => format!("Failed to look up ticket: {err}"),
                    Locale::Tr => format!("Destek bileti sorgulanamadı: {err}"),
                    Locale::De => format!("Ticket konnte nicht abgerufen werden: {err}"),
                };
                reply_or_edit(&client, &interaction, deferred, &msg).await;
                return;
            }
        };

        if ticket.status != "open" {
            reply_or_edit(
                &client,
                &interaction,
                deferred,
                pick(
                    locale,
                    "This ticket is already closed.",
                    "Bu destek bileti zaten kapatılmış.",
                    "Dieses Ticket ist bereits geschlossen.",
                ),
            )
            .await;
            return;
        }

        let category = self
            .tickets
            .get_category(&interaction.guild_id, ticket.category_id)
            .await
            .ok()
            .flatten();

        let has_manage_channels =
            has_permission(interaction.member.as_ref(), Permissions::MANAGE_CHANNELS);
        let is_staff = if !has_manage_channels && ticket.claimed_by.is_empty() {
            self.is_ticket_staff_or_mod(&client, &interaction, category.as_ref(), &caller_id)
                .await
        } else {
            false
        };

        if !can_close_ticket(&ticket, &caller_id, is_staff, has_manage_channels) {
            let msg = if ticket.claimed_by.is_empty() {
                pick(
                    locale,
                    "Only ticket staff or members with Manage Channels can close this ticket.",
                    "Bu bileti yalnızca destek yetkilileri veya Kanalları Yönet iznine sahip üyeler kapatabilir.",
                    "Nur Ticket-Personal oder Mitglieder mit Kanäle verwalten können dieses Ticket schließen.",
                )
            } else {
                pick(
                    locale,
                    "Only the staff member who claimed this ticket or members with Manage Channels can close it.",
                    "Bu bileti yalnızca üstlenen yetkili veya Kanalları Yönet iznine sahip üyeler kapatabilir.",
                    "Nur das Teammitglied, das dieses Ticket übernommen hat, oder Mitglieder mit Kanäle verwalten können es schließen.",
                )
            };
            reply_or_edit(&client, &interaction, deferred, msg).await;
            return;
        }

        let requested_limit = u16::try_from(self.transcript_fetch_limit.max(1)).unwrap_or(u16::MAX);
        let (messages, fetch_warning) = match client
            .channel_messages_list(&ticket.channel_id, requested_limit)
            .await
        {
            Ok(mut msgs) => {
                // `channel_messages_list` returns newest-first; reverse to chronological oldest-first.
                msgs.reverse();
                let effective_cap = self.transcript_fetch_limit.clamp(1, 100);
                let warning = if msgs.len() >= self.transcript_fetch_limit
                    || (self.transcript_fetch_limit > 100 && msgs.len() >= effective_cap)
                {
                    Some(format!(
                        "Warning: Transcript reached the message fetch limit ({} messages); older messages may be omitted.",
                        msgs.len()
                    ))
                } else {
                    None
                };
                (msgs, warning)
            }
            Err(err) => {
                warn!(
                    guild_id = %interaction.guild_id,
                    channel_id = %ticket.channel_id,
                    error = %err,
                    "failed to fetch ticket channel messages for transcript"
                );
                (
                    Vec::new(),
                    Some(format!(
                        "Warning: Failed to fetch channel messages ({err}); transcript is incomplete."
                    )),
                )
            }
        };

        let now = (self.clock)();
        let transcript = format_transcript_with_options(
            &ticket,
            category.as_ref(),
            &caller_id,
            &reason,
            &messages,
            fetch_warning.as_deref(),
            now,
        );
        let now_ms = now.timestamp_millis();

        match self
            .tickets
            .close_ticket(
                &interaction.guild_id,
                ticket.id,
                &caller_id,
                &transcript,
                now_ms,
            )
            .await
        {
            Ok(true) => {}
            Ok(false) => {
                reply_or_edit(
                    &client,
                    &interaction,
                    deferred,
                    pick(
                        locale,
                        "This ticket was already closed.",
                        "Bu destek bileti zaten kapatılmıştı.",
                        "Dieses Ticket wurde bereits geschlossen.",
                    ),
                )
                .await;
                return;
            }
            Err(err) => {
                let msg = match locale {
                    Locale::En => format!("Failed to close ticket in database: {err}"),
                    Locale::Tr => format!("Destek bileti veritabanında kapatılamadı: {err}"),
                    Locale::De => {
                        format!("Ticket konnte in der Datenbank nicht geschlossen werden: {err}")
                    }
                };
                reply_or_edit(&client, &interaction, deferred, &msg).await;
                return;
            }
        }

        let sec_settings = self.security.get_settings(&interaction.guild_id).await.ok();
        let guild_settings = self.guilds.get(&interaction.guild_id).await.ok();

        let log_channel_id = resolve_transcript_log_channel(
            category.as_ref(),
            sec_settings.as_ref(),
            guild_settings.as_ref(),
        );

        let transcript_note = if let Some(ref ch_id) = log_channel_id {
            let mut summary_embed = Embed {
                title: format!("Ticket #{} Closed", ticket.ticket_number),
                description: format!("Transcript attached for <#{}>.", ticket.channel_id),
                fields: vec![
                    EmbedField {
                        name: "Opener".to_string(),
                        value: format!("<@{}> ({})", ticket.opener_id, ticket.opener_id),
                        inline: true,
                    },
                    EmbedField {
                        name: "Closed By".to_string(),
                        value: format!("<@{caller_id}> ({caller_id})"),
                        inline: true,
                    },
                    EmbedField {
                        name: "Reason".to_string(),
                        value: truncate_runes(&reason, 1024),
                        inline: false,
                    },
                ],
                timestamp: Some(now.to_rfc3339_opts(SecondsFormat::Secs, true)),
                ..Default::default()
            };
            apply_guild_theme(
                &mut summary_embed,
                guild_settings
                    .as_ref()
                    .map(|gs| gs.embed_color.as_str())
                    .unwrap_or(""),
                guild_settings
                    .as_ref()
                    .map(|gs| gs.embed_footer.as_str())
                    .unwrap_or(""),
                self.default_embed_color,
            );
            sanitize_embed_bounds(&mut summary_embed);
            let guild_roles = client
                .guild_roles_list(&interaction.guild_id)
                .await
                .unwrap_or_default();

            let mut participant_ids = BTreeSet::new();
            for msg in &messages {
                if !msg.author_id.is_empty() {
                    participant_ids.insert(msg.author_id.clone());
                }
            }
            for uid in [&ticket.opener_id, &ticket.claimed_by, &caller_id] {
                if !uid.is_empty() {
                    participant_ids.insert(uid.clone());
                }
            }

            let mut profiles: HashMap<String, GuildMemberProfile> = HashMap::new();
            for uid in participant_ids {
                match client
                    .guild_member_profile(&interaction.guild_id, &uid)
                    .await
                {
                    Ok(profile) => {
                        profiles.insert(uid, profile);
                    }
                    Err(_) => {
                        if let Ok(role_ids) = client
                            .guild_member_roles_list(&interaction.guild_id, &uid)
                            .await
                        {
                            profiles.insert(
                                uid.clone(),
                                GuildMemberProfile {
                                    user_id: uid,
                                    role_ids,
                                    ..Default::default()
                                },
                            );
                        }
                    }
                }
            }

            let ctx = transcript::build_transcript_context(
                &ticket,
                category.as_ref(),
                &caller_id,
                &reason,
                &messages,
                &profiles,
                &guild_roles,
                fetch_warning.as_deref(),
                now,
            );
            let simple_html = transcript::render_simple_html(&ctx);
            let rich_html = transcript::render_rich_html(&ctx);

            let files = vec![
                (
                    format!("ticket-{}.txt", ticket.ticket_number),
                    transcript.as_bytes().to_vec(),
                ),
                (
                    format!("ticket-{}-simple.html", ticket.ticket_number),
                    simple_html.into_bytes(),
                ),
                (
                    format!("ticket-{}-rich.html", ticket.ticket_number),
                    rich_html.into_bytes(),
                ),
            ];
            if let Err(err) = client
                .channel_message_send_with_attachments(
                    ch_id,
                    MessageSend {
                        embeds: vec![summary_embed],
                        suppress_mentions: true,
                        ..Default::default()
                    },
                    files,
                )
                .await
            {
                warn!(guild_id = %interaction.guild_id, channel_id = %ch_id, error = %err, "failed to upload ticket transcript");
                match locale {
                    Locale::En => {
                        format!("Transcript upload to <#{ch_id}> failed; kept in DB.")
                    }
                    Locale::Tr => format!(
                        "Transkript <#{ch_id}> kanalına yüklenemedi; veritabanında saklandı."
                    ),
                    Locale::De => format!(
                        "Transkript-Upload nach <#{ch_id}> fehlgeschlagen; in der Datenbank gespeichert."
                    ),
                }
            } else {
                match locale {
                    Locale::En => format!("Transcript sent to <#{ch_id}>."),
                    Locale::Tr => format!("Transkript <#{ch_id}> kanalına gönderildi."),
                    Locale::De => format!("Transkript an <#{ch_id}> gesendet."),
                }
            }
        } else {
            pick(
                locale,
                "Warning: no transcript log channel configured; transcript saved to DB only.",
                "Uyarı: transkript kayıt kanalı yapılandırılmadı; transkript yalnızca veritabanına kaydedildi.",
                "Warnung: Kein Transkript-Logkanal konfiguriert; Transkript wurde nur in der Datenbank gespeichert.",
            )
            .to_string()
        };

        // Reply before deleting the ticket channel so interaction response still succeeds.
        let close_msg = match locale {
            Locale::En => format!(
                "Closing ticket **#{}**. {transcript_note}",
                ticket.ticket_number
            ),
            Locale::Tr => format!(
                "Destek bileti **#{}** kapatılıyor. {transcript_note}",
                ticket.ticket_number
            ),
            Locale::De => format!(
                "Ticket **#{}** wird geschlossen. {transcript_note}",
                ticket.ticket_number
            ),
        };
        reply_or_edit(&client, &interaction, deferred, &close_msg).await;

        if let Err(err) = client.guild_channel_delete(&ticket.channel_id).await {
            warn!(guild_id = %interaction.guild_id, channel_id = %ticket.channel_id, error = %err, "failed to delete closed ticket channel");
        }

        self.emit_bot_log(
            client,
            ModAuditEntry {
                guild_id: interaction.guild_id,
                event_type: "bot_ticket".to_string(),
                action: "Ticket Closed".to_string(),
                target_id: ticket.opener_id,
                moderator_id: caller_id,
                reason,
                details: format!(
                    "Ticket #{} ({} msgs) | {transcript_note}",
                    ticket.ticket_number,
                    messages.len()
                ),
            },
        )
        .await;
    }

    async fn is_ticket_staff_or_mod(
        &self,
        client: &Arc<dyn DiscordClient>,
        interaction: &Interaction,
        category: Option<&TicketCategory>,
        caller_id: &str,
    ) -> bool {
        if has_permission(interaction.member.as_ref(), Permissions::MANAGE_CHANNELS) {
            return true;
        }
        let Some(cat) = category else {
            return false;
        };
        if cat.staff_role_ids.is_empty() {
            return false;
        }
        if let Some(member) = &interaction.member {
            if member.roles.iter().any(|r| cat.staff_role_ids.contains(r)) {
                return true;
            }
        }
        if !caller_id.is_empty() {
            if let Ok(roles) = client
                .guild_member_roles_list(&interaction.guild_id, caller_id)
                .await
            {
                if roles.iter().any(|r| cat.staff_role_ids.contains(r)) {
                    return true;
                }
            }
        }
        false
    }

    async fn emit_bot_log(&self, client: Arc<dyn DiscordClient>, entry: ModAuditEntry) {
        if let Some(audit) = &self.audit {
            audit.log_bot_action(client, entry).await;
        }
    }
}

/// Returns whether `caller_id` is authorized to close `ticket`.
///
/// Claimed tickets can only be closed by the claiming staff member or a member
/// with `MANAGE_CHANNELS`. Unclaimed tickets can be closed by category staff
/// (`is_staff_or_mod`) or a member with `MANAGE_CHANNELS`. The ticket opener
/// has no implicit close permission.
fn can_close_ticket(
    ticket: &TicketRecord,
    caller_id: &str,
    is_staff_or_mod: bool,
    has_manage_channels: bool,
) -> bool {
    if has_manage_channels {
        return true;
    }
    if !ticket.claimed_by.is_empty() {
        return !caller_id.is_empty() && caller_id == ticket.claimed_by;
    }
    is_staff_or_mod
}

pub fn parse_questions(raw: &str) -> Vec<String> {
    raw.split('|')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .take(MAX_MODAL_QUESTIONS)
        .map(|s| truncate_runes(s, MAX_MODAL_LABEL_LEN))
        .collect()
}

fn parse_role_ids(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    for token in raw.split([',', ' ', '\n', '\t']) {
        let cleaned = token.trim().trim_start_matches("<@&").trim_end_matches('>');
        if is_valid_snowflake(cleaned) && !out.iter().any(|x| x == cleaned) {
            out.push(cleaned.to_string());
        }
    }
    out
}

fn normalize_slug(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.trim().to_ascii_lowercase().chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch);
            prev_dash = false;
        } else if (ch == '-' || ch == '_' || ch == ' ') && !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    out.chars().take(32).collect()
}

fn default_categories(
    guild_id: &str,
    staff_role_ids: &[String],
    log_channel_id: &str,
    parent_category_id: &str,
) -> Vec<NewTicketCategory> {
    vec![
        NewTicketCategory {
            guild_id: guild_id.to_string(),
            slug: "general-support".to_string(),
            name: "General Support".to_string(),
            description: "General questions and server support.".to_string(),
            staff_role_ids: staff_role_ids.to_vec(),
            log_channel_id: log_channel_id.to_string(),
            parent_category_id: parent_category_id.to_string(),
            questions: vec![
                "How can we help you?".to_string(),
                "Any relevant context or links?".to_string(),
            ],
            enabled: true,
        },
        NewTicketCategory {
            guild_id: guild_id.to_string(),
            slug: "appeal".to_string(),
            name: "Punishment Appeal".to_string(),
            description: "Appeal a moderation action or restriction.".to_string(),
            staff_role_ids: staff_role_ids.to_vec(),
            log_channel_id: log_channel_id.to_string(),
            parent_category_id: parent_category_id.to_string(),
            questions: vec![
                "Which punishment are you appealing?".to_string(),
                "Why should this appeal be accepted?".to_string(),
            ],
            enabled: true,
        },
        NewTicketCategory {
            guild_id: guild_id.to_string(),
            slug: "cs2-support".to_string(),
            name: "CS2 Support".to_string(),
            description: "Counter-Strike 2 server or technical support.".to_string(),
            staff_role_ids: staff_role_ids.to_vec(),
            log_channel_id: log_channel_id.to_string(),
            parent_category_id: parent_category_id.to_string(),
            questions: vec![
                "Steam ID or profile link".to_string(),
                "Describe the CS2 issue".to_string(),
            ],
            enabled: true,
        },
        NewTicketCategory {
            guild_id: guild_id.to_string(),
            slug: "bug-report".to_string(),
            name: "Bug Report".to_string(),
            description: "Report a bug with the server or bot.".to_string(),
            staff_role_ids: staff_role_ids.to_vec(),
            log_channel_id: log_channel_id.to_string(),
            parent_category_id: parent_category_id.to_string(),
            questions: vec![
                "Steps to reproduce".to_string(),
                "Expected vs actual behavior".to_string(),
            ],
            enabled: true,
        },
    ]
}

fn resolve_transcript_log_channel(
    category: Option<&TicketCategory>,
    security: Option<&crate::store::SecuritySettings>,
    guild: Option<&GuildSettings>,
) -> Option<String> {
    if let Some(cat) = category {
        if !cat.log_channel_id.trim().is_empty() {
            return Some(cat.log_channel_id.clone());
        }
    }
    if let Some(sec) = security {
        if !sec.security_log_channel_id.trim().is_empty() {
            return Some(sec.security_log_channel_id.clone());
        }
    }
    if let Some(gs) = guild {
        if !gs.modlog_channel_id.trim().is_empty() {
            return Some(gs.modlog_channel_id.clone());
        }
    }
    None
}

async fn validate_channel_in_guild(
    client: &dyn DiscordClient,
    guild_id: &str,
    channel_id: &str,
    label: &str,
) -> Result<(), String> {
    if channel_id.is_empty() {
        return Ok(());
    }
    match client.channel_guild_id(channel_id).await {
        Ok(ch_guild) => {
            if ch_guild != guild_id {
                return Err(format!(
                    "Selected {label} (<#{channel_id}>) does not belong to this server."
                ));
            }
            Ok(())
        }
        Err(DiscordError::NilSession) => Ok(()),
        Err(err) => Err(format!("Failed to verify {label}: {err}")),
    }
}

fn build_ticket_channel_name(slug: &str, opener_id: &str, now_ms: i64) -> String {
    let norm_slug = normalize_slug(slug);
    let slug_part = if norm_slug.is_empty() {
        "support"
    } else {
        norm_slug.as_str()
    };
    let clean_user: String = opener_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let short_user: String = clean_user
        .chars()
        .rev()
        .take(4)
        .collect::<String>()
        .chars()
        .rev()
        .collect();
    let user_part = if short_user.is_empty() {
        "user"
    } else {
        short_user.as_str()
    };
    let seq = TICKET_CHANNEL_SEQ.fetch_add(1, Ordering::Relaxed) % 10_000;
    let time_tag = now_ms.unsigned_abs() % 10_000;
    truncate_runes(
        &format!("ticket-{slug_part}-{user_part}-{time_tag:04}{seq:04}"),
        95,
    )
}

#[cfg(test)]
fn format_transcript(
    ticket: &TicketRecord,
    category: Option<&TicketCategory>,
    closed_by: &str,
    reason: &str,
    messages: &[crate::bot::ChannelMessageInfo],
) -> String {
    format_transcript_with_options(
        ticket,
        category,
        closed_by,
        reason,
        messages,
        None,
        Utc::now(),
    )
}

fn format_transcript_with_options(
    ticket: &TicketRecord,
    category: Option<&TicketCategory>,
    closed_by: &str,
    reason: &str,
    messages: &[crate::bot::ChannelMessageInfo],
    fetch_warning: Option<&str>,
    generated_at: DateTime<Utc>,
) -> String {
    let cat_name = category
        .map(|c| c.name.as_str())
        .unwrap_or("Unknown Category");
    let mut out = format!(
        "=== Ticket #{} ({}) ===\nGuild: {}\nChannel: {}\nOpener: {}\nClaimed By: {}\nClosed By: {}\nReason: {}\nGenerated: {}\n",
        ticket.ticket_number,
        cat_name,
        ticket.guild_id,
        ticket.channel_id,
        ticket.opener_id,
        if ticket.claimed_by.is_empty() {
            "(unclaimed)"
        } else {
            &ticket.claimed_by
        },
        closed_by,
        reason,
        generated_at.to_rfc3339_opts(SecondsFormat::Secs, true),
    );
    if let Some(warning) = fetch_warning {
        out.push_str(&format!("{warning}\n"));
    }
    out.push('\n');

    if !ticket.form_answers.is_empty() {
        out.push_str("--- Form Answers ---\n");
        for (idx, ans) in ticket.form_answers.iter().enumerate() {
            let label = category
                .and_then(|c| c.questions.get(idx))
                .map(String::as_str)
                .unwrap_or("Question");
            out.push_str(&format!("Q{}: {label}\nA{}: {ans}\n", idx + 1, idx + 1));
        }
        out.push('\n');
    }

    out.push_str("--- Messages (Chronological) ---\n");
    if messages.is_empty() {
        out.push_str("(no messages)\n");
    } else {
        for m in messages {
            let ts = m.timestamp.to_rfc3339_opts(SecondsFormat::Secs, true);
            let author = if m.author_username.is_empty() {
                m.author_id.as_str()
            } else {
                m.author_username.as_str()
            };
            out.push_str(&format!(
                "[{ts}] {author} ({}): {}\n",
                m.author_id, m.content
            ));
            if !m.attachment_urls.is_empty() {
                out.push_str(&format!(
                    "  Attachments: {}\n",
                    m.attachment_urls.join(", ")
                ));
            }
        }
    }
    out
}

fn sub_string<'a>(opts: &'a [CommandOption], name: &str) -> Option<&'a str> {
    opts.iter()
        .find(|o| o.name == name)
        .and_then(|o| match &o.value {
            CommandOptionValue::String(s) => Some(s.as_str()),
            _ => None,
        })
}

fn sub_channel_id<'a>(opts: &'a [CommandOption], name: &str) -> Option<&'a str> {
    opts.iter()
        .find(|o| o.name == name)
        .and_then(|o| match &o.value {
            CommandOptionValue::Channel(s) => Some(s.as_str()),
            _ => None,
        })
}

pub fn register(
    router: &Router,
    tickets: Arc<TicketRepo>,
    guilds: Arc<GuildRepo>,
    security: Arc<SecurityRepo>,
    audit: Option<Arc<dyn ModAuditLogger>>,
) -> Arc<TicketService> {
    register_with_config(
        router,
        tickets,
        guilds,
        security,
        audit,
        &TicketsConfig::default(),
        DEFAULT_EMBED_COLOR,
    )
}

pub fn register_with_config(
    router: &Router,
    tickets: Arc<TicketRepo>,
    guilds: Arc<GuildRepo>,
    security: Arc<SecurityRepo>,
    audit: Option<Arc<dyn ModAuditLogger>>,
    cfg: &TicketsConfig,
    default_embed_color: u32,
) -> Arc<TicketService> {
    let svc = Arc::new(TicketService::with_config(
        tickets,
        guilds,
        security,
        audit,
        Arc::new(Utc::now),
        cfg,
        default_embed_color,
    ));
    let guild_ctx = Some(vec![InteractionContextType::Guild]);

    // /ticket
    {
        let s = Arc::clone(&svc);
        router.register_command(
            CommandDef {
                name: "ticket".to_string(),
                description: "Manage support ticket categories, panels, claims, and closing"
                    .to_string(),
                description_localizations: tr_de_loc(
                    "Destek bileti kategorilerini, panellerini, üstlenmeyi ve kapatmayı yönet",
                    "Support-Ticket-Kategorien, Panels, Übernahmen und Abschlüsse verwalten",
                ),
                default_member_permissions: None,
                dm_permission: Some(false),
                contexts: guild_ctx,
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::SubCommand,
                        name: "manage".to_string(),
                        description: "Open the interactive support ticket manager".to_string(),
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::SubCommand,
                        name: "setup-defaults".to_string(),
                        description: "Seed the 4 default support ticket categories".to_string(),
                        options: vec![
                            CommandOptionDef {
                                kind: CommandOptionType::Channel,
                                name: "log_channel".to_string(),
                                description: "Default channel for closed ticket transcripts"
                                    .to_string(),
                                required: false,
                                channel_types: vec![ChannelType::GuildText],
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::Channel,
                                name: "parent_category".to_string(),
                                description: "Category channel where new tickets are created"
                                    .to_string(),
                                required: false,
                                channel_types: vec![ChannelType::GuildCategory],
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::String,
                                name: "staff_roles".to_string(),
                                description: "Comma-separated staff role IDs or mentions"
                                    .to_string(),
                                required: false,
                                ..Default::default()
                            },
                        ],
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::SubCommand,
                        name: "category-add".to_string(),
                        description: "Add or update a custom ticket category".to_string(),
                        options: vec![
                            CommandOptionDef {
                                kind: CommandOptionType::String,
                                name: "slug".to_string(),
                                description: "Unique category slug (e.g. vip-support)".to_string(),
                                required: true,
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::String,
                                name: "name".to_string(),
                                description: "Display name for the category".to_string(),
                                required: true,
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::String,
                                name: "description".to_string(),
                                description: "Short description shown on the ticket panel"
                                    .to_string(),
                                required: false,
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::String,
                                name: "staff_roles".to_string(),
                                description: "Comma-separated staff role IDs or mentions"
                                    .to_string(),
                                required: false,
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::Channel,
                                name: "log_channel".to_string(),
                                description: "Transcript log channel for this category".to_string(),
                                required: false,
                                channel_types: vec![ChannelType::GuildText],
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::Channel,
                                name: "parent_category".to_string(),
                                description: "Category channel where tickets are created"
                                    .to_string(),
                                required: false,
                                channel_types: vec![ChannelType::GuildCategory],
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::String,
                                name: "questions".to_string(),
                                description: "Up to 5 modal questions separated by |".to_string(),
                                required: false,
                                ..Default::default()
                            },
                        ],
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::SubCommand,
                        name: "category-remove".to_string(),
                        description: "Remove a ticket category by slug".to_string(),
                        options: vec![CommandOptionDef {
                            kind: CommandOptionType::String,
                            name: "slug".to_string(),
                            description: "Slug of the category to remove".to_string(),
                            required: true,
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::SubCommand,
                        name: "panel".to_string(),
                        description: "Post an interactive ticket creation panel".to_string(),
                        options: vec![
                            CommandOptionDef {
                                kind: CommandOptionType::Channel,
                                name: "channel".to_string(),
                                description: "Target channel (defaults to current channel)"
                                    .to_string(),
                                required: false,
                                channel_types: vec![ChannelType::GuildText],
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::String,
                                name: "title".to_string(),
                                description: "Panel embed title".to_string(),
                                required: false,
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::String,
                                name: "description".to_string(),
                                description: "Panel embed description".to_string(),
                                required: false,
                                ..Default::default()
                            },
                        ],
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::SubCommand,
                        name: "claim".to_string(),
                        description: "Claim the current ticket channel (staff only)".to_string(),
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::SubCommand,
                        name: "close".to_string(),
                        description: "Close the current ticket and save its transcript".to_string(),
                        options: vec![CommandOptionDef {
                            kind: CommandOptionType::String,
                            name: "reason".to_string(),
                            description: "Reason for closing the ticket".to_string(),
                            required: false,
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            0,
            move |client, interaction| {
                let s = Arc::clone(&s);
                Box::pin(async move {
                    s.handle_ticket_cmd(client, interaction).await;
                })
            },
        );
    }

    // ticket_ui: components
    {
        let s = Arc::clone(&svc);
        router.register_component_with_perm(
            TICKET_UI_PREFIX,
            0,
            true,
            move |client, interaction| {
                let s = Arc::clone(&s);
                Box::pin(async move {
                    s.handle_component(client, interaction).await;
                })
            },
        );
    }

    // ticket_modal:submit: modals
    {
        let s = Arc::clone(&svc);
        router.register_modal_with_perm(
            TICKET_MODAL_PREFIX,
            0,
            true,
            move |client, interaction| {
                let s = Arc::clone(&s);
                Box::pin(async move {
                    s.handle_modal(client, interaction).await;
                })
            },
        );
    }

    // ticket_modal:mgr: modals (MANAGE_GUILD required)
    {
        let s = Arc::clone(&svc);
        router.register_modal_with_perm(
            TICKET_MGR_MODAL_PREFIX,
            Permissions::MANAGE_GUILD,
            true,
            move |client, interaction| {
                let s = Arc::clone(&s);
                Box::pin(async move {
                    s.handle_mgr_modal(client, interaction).await;
                })
            },
        );
    }

    svc
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::ChannelMessageInfo;
    use chrono::TimeZone;

    #[test]
    fn parse_questions_enforces_max_5_and_45_char_limit() {
        let raw = "Q1 | Q2 | | Q3 | Q4 | This question is definitely much longer than forty five characters total | Q6";
        let qs = parse_questions(raw);
        assert_eq!(qs.len(), 5);
        assert_eq!(qs[0], "Q1");
        assert_eq!(qs[3], "Q4");
        assert!(qs[4].chars().count() <= 45);
    }

    #[test]
    fn transcript_renders_messages_and_answers() {
        let ticket = TicketRecord {
            id: 1,
            guild_id: "g1".to_string(),
            ticket_number: 7,
            category_id: 2,
            channel_id: "ch-7".to_string(),
            opener_id: "u1".to_string(),
            status: "open".to_string(),
            form_answers: vec!["Crash on launch".to_string()],
            claimed_by: "mod-1".to_string(),
            closed_by: String::new(),
            transcript: String::new(),
            created_at_ms: 1000,
            closed_at_ms: None,
        };
        let cat = TicketCategory {
            id: 2,
            guild_id: "g1".to_string(),
            slug: "bug-report".to_string(),
            name: "Bug Report".to_string(),
            questions: vec!["What happened?".to_string()],
            ..Default::default()
        };
        let msgs = vec![
            ChannelMessageInfo {
                id: "m1".to_string(),
                channel_id: "ch-7".to_string(),
                author_id: "u1".to_string(),
                author_username: "alice".to_string(),
                content: "First message".to_string(),
                attachment_urls: vec![],
                timestamp: Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 1).unwrap(),
                ..Default::default()
            },
            ChannelMessageInfo {
                id: "m2".to_string(),
                channel_id: "ch-7".to_string(),
                author_id: "mod-1".to_string(),
                author_username: "bob".to_string(),
                content: "Second message".to_string(),
                attachment_urls: vec![],
                timestamp: Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 2).unwrap(),
                ..Default::default()
            },
        ];

        let t = format_transcript(&ticket, Some(&cat), "mod-1", "Resolved", &msgs);
        let idx1 = t.find("First message").unwrap();
        let idx2 = t.find("Second message").unwrap();
        assert!(idx1 < idx2);
        assert!(t.contains("Crash on launch"));
    }

    fn sample_ticket_for_close(claimed_by: &str) -> TicketRecord {
        TicketRecord {
            id: 1,
            guild_id: "g1".to_string(),
            ticket_number: 1,
            category_id: 1,
            channel_id: "ch-1".to_string(),
            opener_id: "opener-1".to_string(),
            status: "open".to_string(),
            form_answers: vec![],
            claimed_by: claimed_by.to_string(),
            closed_by: String::new(),
            transcript: String::new(),
            created_at_ms: 1000,
            closed_at_ms: None,
        }
    }

    #[test]
    fn can_close_opener_cannot_close_unclaimed_ticket() {
        let ticket = sample_ticket_for_close("");
        assert!(!can_close_ticket(&ticket, "opener-1", false, false));
    }

    #[test]
    fn can_close_opener_cannot_close_claimed_ticket() {
        let ticket = sample_ticket_for_close("claimer-1");
        assert!(!can_close_ticket(&ticket, "opener-1", false, false));
    }

    #[test]
    fn can_close_staff_can_close_unclaimed_ticket() {
        let ticket = sample_ticket_for_close("");
        assert!(can_close_ticket(&ticket, "staff-1", true, false));
    }

    #[test]
    fn can_close_other_staff_cannot_close_claimed_ticket() {
        let ticket = sample_ticket_for_close("claimer-1");
        assert!(!can_close_ticket(&ticket, "other-staff", true, false));
    }

    #[test]
    fn can_close_claimer_can_close_claimed_ticket() {
        let ticket = sample_ticket_for_close("claimer-1");
        assert!(can_close_ticket(&ticket, "claimer-1", false, false));
        assert!(can_close_ticket(&ticket, "claimer-1", true, false));
    }

    #[test]
    fn can_close_manage_channels_can_close_claimed_and_unclaimed() {
        let unclaimed = sample_ticket_for_close("");
        let claimed = sample_ticket_for_close("claimer-1");
        assert!(can_close_ticket(&unclaimed, "mod-1", true, true));
        assert!(can_close_ticket(&unclaimed, "mod-1", false, true));
        assert!(can_close_ticket(&claimed, "mod-1", true, true));
        assert!(can_close_ticket(&claimed, "mod-1", false, true));
    }

    mod m5_tests {
        use std::collections::HashMap;
        use std::sync::atomic::{AtomicI64, Ordering};
        use std::sync::Mutex;

        use async_trait::async_trait;
        use chrono::TimeZone;

        use super::*;
        use crate::bot::{
            ApplicationCommandData, AuditLogEntryInfo, ChannelInfo, ChannelMessageInfo,
            EmbedFooter, GuildRoleDetails, GuildRoleSpec, InteractionData, InteractionType, Member,
            RoleInfo, RolePositionUpdate, User, WebhookInfo,
        };
        use crate::store::SqliteDb;

        #[derive(Default)]
        struct StubState {
            next_id: u64,
            channel_guilds: HashMap<String, Result<String, DiscordError>>,
            channel_messages: HashMap<String, Result<Vec<ChannelMessageInfo>, DiscordError>>,
            created_channels: Vec<ChannelInfo>,
            deleted_channels: Vec<String>,
            sent_complex: Vec<(String, MessageSend)>,
            attachments: Vec<(String, MessageSend, String, Vec<u8>)>,
            responses: Vec<InteractionResponse>,
            edits: Vec<String>,
        }

        struct StubClient {
            state: Mutex<StubState>,
        }

        impl StubClient {
            fn new() -> Self {
                Self {
                    state: Mutex::new(StubState::default()),
                }
            }
        }

        #[async_trait]
        impl DiscordClient for StubClient {
            fn bot_user_id(&self) -> String {
                "100000000000000001".to_string()
            }
            fn guild_name(&self, guild_id: &str) -> String {
                format!("Guild-{guild_id}")
            }
            fn channel_name(&self, _: &str) -> String {
                String::new()
            }
            fn role_name(&self, _: &str, _: &str) -> String {
                String::new()
            }
            async fn interaction_respond(
                &self,
                _: &Interaction,
                resp: InteractionResponse,
            ) -> Result<(), DiscordError> {
                self.state.lock().unwrap().responses.push(resp);
                Ok(())
            }
            async fn interaction_response_edit(
                &self,
                _: &Interaction,
                content: &str,
            ) -> Result<(), DiscordError> {
                self.state.lock().unwrap().edits.push(content.to_string());
                Ok(())
            }
            async fn followup_message_create(
                &self,
                _: &Interaction,
                _: bool,
                _: &str,
            ) -> Result<(), DiscordError> {
                Ok(())
            }
            async fn channel_message_send(&self, _: &str, _: &str) -> Result<(), DiscordError> {
                Ok(())
            }
            async fn channel_message_send_embed(
                &self,
                _: &str,
                _: Embed,
            ) -> Result<(), DiscordError> {
                Ok(())
            }
            async fn channel_message_send_complex(
                &self,
                channel_id: &str,
                data: MessageSend,
            ) -> Result<(), DiscordError> {
                self.state
                    .lock()
                    .unwrap()
                    .sent_complex
                    .push((channel_id.to_string(), data));
                Ok(())
            }
            async fn guild_ban_create_with_reason(
                &self,
                _: &str,
                _: &str,
                _: &str,
                _: u8,
            ) -> Result<(), DiscordError> {
                Ok(())
            }
            async fn guild_ban_delete(&self, _: &str, _: &str) -> Result<(), DiscordError> {
                Ok(())
            }
            async fn guild_member_delete_with_reason(
                &self,
                _: &str,
                _: &str,
                _: &str,
            ) -> Result<(), DiscordError> {
                Ok(())
            }
            async fn guild_member_timeout(
                &self,
                _: &str,
                _: &str,
                _: Option<DateTime<Utc>>,
            ) -> Result<(), DiscordError> {
                Ok(())
            }
            async fn guild_member_role_add(
                &self,
                _: &str,
                _: &str,
                _: &str,
            ) -> Result<(), DiscordError> {
                Ok(())
            }
            async fn guild_member_role_remove(
                &self,
                _: &str,
                _: &str,
                _: &str,
            ) -> Result<(), DiscordError> {
                Ok(())
            }
            async fn member_has_role(
                &self,
                _: &str,
                _: &str,
                _: &str,
            ) -> Result<bool, DiscordError> {
                Ok(false)
            }
            async fn guild_member_nickname(
                &self,
                _: &str,
                _: &str,
                _: &str,
            ) -> Result<(), DiscordError> {
                Ok(())
            }
            async fn guild_owner_id(&self, _: &str) -> Result<String, DiscordError> {
                Ok("100000000000000002".to_string())
            }
            async fn member_highest_role_position(
                &self,
                _: &str,
                _: &str,
            ) -> Result<(i64, bool), DiscordError> {
                Ok((50, false))
            }
            async fn guild_member_permissions(
                &self,
                _: &str,
                _: &str,
            ) -> Result<u64, DiscordError> {
                Ok(Permissions::ALL)
            }
            async fn role_info(&self, _: &str, role_id: &str) -> Result<RoleInfo, DiscordError> {
                Ok(RoleInfo {
                    id: role_id.to_string(),
                    ..Default::default()
                })
            }
            async fn channel_guild_id(&self, channel_id: &str) -> Result<String, DiscordError> {
                self.state
                    .lock()
                    .unwrap()
                    .channel_guilds
                    .get(channel_id)
                    .cloned()
                    .unwrap_or_else(|| Err(DiscordError::NilSession))
            }
            async fn user_channel_permissions(
                &self,
                _: &str,
                _: &str,
            ) -> Result<u64, DiscordError> {
                Ok(Permissions::ALL)
            }
            async fn message_delete(&self, _: &str, _: &str) -> Result<(), DiscordError> {
                Ok(())
            }
            async fn messages_bulk_delete(
                &self,
                _: &str,
                _: &[String],
            ) -> Result<(), DiscordError> {
                Ok(())
            }
            async fn channel_messages_list(
                &self,
                channel_id: &str,
                limit: u16,
            ) -> Result<Vec<ChannelMessageInfo>, DiscordError> {
                let st = self.state.lock().unwrap();
                match st.channel_messages.get(channel_id) {
                    Some(Ok(list)) => Ok(list.iter().take(usize::from(limit)).cloned().collect()),
                    Some(Err(err)) => Err(err.clone()),
                    None => Ok(Vec::new()),
                }
            }
            async fn channel_message_send_with_attachment(
                &self,
                channel_id: &str,
                data: MessageSend,
                filename: &str,
                bytes: Vec<u8>,
            ) -> Result<(), DiscordError> {
                self.state.lock().unwrap().attachments.push((
                    channel_id.to_string(),
                    data,
                    filename.to_string(),
                    bytes,
                ));
                Ok(())
            }
            async fn guild_channels_list(&self, _: &str) -> Result<Vec<ChannelInfo>, DiscordError> {
                Ok(Vec::new())
            }
            async fn guild_channel_create(
                &self,
                guild_id: &str,
                spec: CreateChannelSpec,
            ) -> Result<ChannelInfo, DiscordError> {
                let mut st = self.state.lock().unwrap();
                st.next_id += 1;
                let id = format!("9000000000000000{:02}", st.next_id);
                let info = ChannelInfo {
                    id,
                    guild_id: guild_id.to_string(),
                    name: spec.name,
                    kind: spec.kind,
                    parent_id: spec.parent_id,
                    ..Default::default()
                };
                st.created_channels.push(info.clone());
                Ok(info)
            }
            async fn guild_channel_delete(&self, channel_id: &str) -> Result<(), DiscordError> {
                self.state
                    .lock()
                    .unwrap()
                    .deleted_channels
                    .push(channel_id.to_string());
                Ok(())
            }
            async fn channel_permission_overwrite_set(
                &self,
                _: &str,
                _: PermissionOverwriteData,
            ) -> Result<(), DiscordError> {
                Ok(())
            }
            async fn channel_permission_overwrite_delete(
                &self,
                _: &str,
                _: &str,
                _: u8,
            ) -> Result<(), DiscordError> {
                Ok(())
            }
            async fn guild_roles_list(
                &self,
                _: &str,
            ) -> Result<Vec<GuildRoleDetails>, DiscordError> {
                Ok(Vec::new())
            }
            async fn guild_role_create(
                &self,
                _: &str,
                spec: GuildRoleSpec,
            ) -> Result<GuildRoleDetails, DiscordError> {
                Ok(GuildRoleDetails {
                    id: "role-1".to_string(),
                    name: spec.name,
                    ..Default::default()
                })
            }
            async fn guild_role_edit(
                &self,
                _: &str,
                role_id: &str,
                spec: GuildRoleSpec,
            ) -> Result<GuildRoleDetails, DiscordError> {
                Ok(GuildRoleDetails {
                    id: role_id.to_string(),
                    name: spec.name,
                    ..Default::default()
                })
            }
            async fn guild_roles_reorder(
                &self,
                _: &str,
                _: &[RolePositionUpdate],
            ) -> Result<(), DiscordError> {
                Ok(())
            }
            async fn guild_role_delete(&self, _: &str, _: &str) -> Result<(), DiscordError> {
                Ok(())
            }
            async fn guild_member_roles_list(
                &self,
                _: &str,
                _: &str,
            ) -> Result<Vec<String>, DiscordError> {
                Ok(Vec::new())
            }
            async fn channel_webhooks_list(
                &self,
                _: &str,
            ) -> Result<Vec<WebhookInfo>, DiscordError> {
                Ok(Vec::new())
            }
            async fn webhook_delete(&self, _: &str) -> Result<(), DiscordError> {
                Ok(())
            }
            async fn guild_audit_logs_list(
                &self,
                _: &str,
                _: Option<u8>,
                _: u8,
            ) -> Result<Vec<AuditLogEntryInfo>, DiscordError> {
                Ok(Vec::new())
            }
        }

        fn make_svc(
            db: &SqliteDb,
            clock_ms: Arc<AtomicI64>,
            cfg: TicketsConfig,
            color: u32,
        ) -> (
            TicketService,
            Arc<TicketRepo>,
            Arc<GuildRepo>,
            Arc<SecurityRepo>,
        ) {
            let tickets = Arc::new(TicketRepo::new(db.clone()));
            let guilds = Arc::new(GuildRepo::new(db.clone()));
            let security = Arc::new(SecurityRepo::new(db.clone()));
            let svc = TicketService::with_config(
                Arc::clone(&tickets),
                Arc::clone(&guilds),
                Arc::clone(&security),
                None,
                Arc::new(move || {
                    Utc.timestamp_millis_opt(clock_ms.load(Ordering::SeqCst))
                        .unwrap()
                }),
                &cfg,
                color,
            );
            (svc, tickets, guilds, security)
        }

        fn slash_cmd(
            guild_id: &str,
            channel_id: &str,
            user_id: &str,
            perms: u64,
            sub: &str,
            opts: Vec<CommandOption>,
        ) -> Interaction {
            Interaction {
                id: "int-1".to_string(),
                token: "tok-1".to_string(),
                kind: InteractionType::ApplicationCommand,
                guild_id: guild_id.to_string(),
                channel_id: channel_id.to_string(),
                member: Some(Member {
                    guild_id: guild_id.to_string(),
                    permissions: perms,
                    user: Some(User {
                        id: user_id.to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                data: InteractionData::ApplicationCommand(ApplicationCommandData {
                    id: "cmd-1".to_string(),
                    name: "ticket".to_string(),
                    options: vec![CommandOption {
                        name: sub.to_string(),
                        value: CommandOptionValue::SubCommand(opts),
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            }
        }

        fn embed_char_total(e: &Embed) -> usize {
            e.title.chars().count()
                + e.description.chars().count()
                + e.fields
                    .iter()
                    .map(|f| f.name.chars().count() + f.value.chars().count())
                    .sum::<usize>()
                + e.footer
                    .as_ref()
                    .map(|f| f.text.chars().count())
                    .unwrap_or(0)
        }

        #[test]
        fn sanitize_embed_bounds_enforces_6000_char_cap_with_multibyte_utf8() {
            let mut embed = Embed {
                title: "Ü".repeat(256),
                description: "ğ".repeat(1500),
                fields: (0..5)
                    .map(|i| EmbedField {
                        name: format!("Soru #{i}: {}", "ş".repeat(40)),
                        value: "🔥".repeat(1000),
                        inline: false,
                    })
                    .collect(),
                footer: Some(EmbedFooter {
                    text: "ç".repeat(2048),
                    icon_url: String::new(),
                }),
                ..Default::default()
            };
            assert!(embed_char_total(&embed) > 6000);
            sanitize_embed_bounds(&mut embed);
            assert!(embed_char_total(&embed) <= 6000);
        }

        #[test]
        fn channel_naming_starts_with_ticket_slug_and_is_unique() {
            let a =
                build_ticket_channel_name("vip-support", "100000000000001234", 1_700_000_000_000);
            let b =
                build_ticket_channel_name("vip-support", "100000000000001234", 1_700_000_000_000);
            assert!(a.starts_with("ticket-vip-support-1234-"));
            assert!(b.starts_with("ticket-vip-support-1234-"));
            assert_ne!(a, b);
            assert!(a.len() <= 95);
        }

        #[tokio::test]
        async fn channel_guild_validation_rejects_foreign_and_errors_allows_nilsession() {
            let db = SqliteDb::open(":memory:").unwrap();
            db.migrate().unwrap();
            let clock_ms = Arc::new(AtomicI64::new(1_700_000_000_000));
            let (svc, tickets, _, _) =
                make_svc(&db, clock_ms, TicketsConfig::default(), DEFAULT_EMBED_COLOR);
            let stub = Arc::new(StubClient::new());
            {
                let mut st = stub.state.lock().unwrap();
                st.channel_guilds
                    .insert("200000000000000001".to_string(), Ok("g-other".to_string()));
                st.channel_guilds.insert(
                    "200000000000000002".to_string(),
                    Err(DiscordError::Api("lookup failed".to_string())),
                );
                st.channel_guilds
                    .insert("200000000000000003".to_string(), Ok("g1".to_string()));
            }
            let client: Arc<dyn DiscordClient> = stub.clone();

            // Foreign log_channel rejected in setup-defaults
            svc.handle_ticket_cmd(
                client.clone(),
                slash_cmd(
                    "g1",
                    "200000000000000003",
                    "u1",
                    Permissions::MANAGE_GUILD,
                    "setup-defaults",
                    vec![CommandOption {
                        name: "log_channel".to_string(),
                        value: CommandOptionValue::Channel("200000000000000001".to_string()),
                    }],
                ),
            )
            .await;
            assert!(stub
                .state
                .lock()
                .unwrap()
                .edits
                .last()
                .unwrap()
                .contains("does not belong to this server"));
            assert!(tickets.list_categories("g1").await.unwrap().is_empty());

            // Non-NilSession API error rejected in category-add
            svc.handle_ticket_cmd(
                client.clone(),
                slash_cmd(
                    "g1",
                    "200000000000000003",
                    "u1",
                    Permissions::MANAGE_GUILD,
                    "category-add",
                    vec![
                        CommandOption {
                            name: "slug".to_string(),
                            value: CommandOptionValue::String("vip".to_string()),
                        },
                        CommandOption {
                            name: "name".to_string(),
                            value: CommandOptionValue::String("VIP".to_string()),
                        },
                        CommandOption {
                            name: "parent_category".to_string(),
                            value: CommandOptionValue::Channel("200000000000000002".to_string()),
                        },
                    ],
                ),
            )
            .await;
            assert!(stub
                .state
                .lock()
                .unwrap()
                .edits
                .last()
                .unwrap()
                .contains("Failed to verify parent category"));
            assert!(tickets.list_categories("g1").await.unwrap().is_empty());

            // NilSession allowed (for unit tests without guild channel cache)
            svc.handle_ticket_cmd(
                client.clone(),
                slash_cmd(
                    "g1",
                    "200000000000000003",
                    "u1",
                    Permissions::MANAGE_GUILD,
                    "category-add",
                    vec![
                        CommandOption {
                            name: "slug".to_string(),
                            value: CommandOptionValue::String("vip".to_string()),
                        },
                        CommandOption {
                            name: "name".to_string(),
                            value: CommandOptionValue::String("VIP".to_string()),
                        },
                        CommandOption {
                            name: "log_channel".to_string(),
                            value: CommandOptionValue::Channel("200000000000000099".to_string()),
                        },
                    ],
                ),
            )
            .await;
            assert_eq!(tickets.list_categories("g1").await.unwrap().len(), 1);

            // Foreign target channel rejected in panel
            svc.handle_ticket_cmd(
                client,
                slash_cmd(
                    "g1",
                    "200000000000000003",
                    "u1",
                    Permissions::MANAGE_GUILD,
                    "panel",
                    vec![CommandOption {
                        name: "channel".to_string(),
                        value: CommandOptionValue::Channel("200000000000000001".to_string()),
                    }],
                ),
            )
            .await;
            assert!(stub
                .state
                .lock()
                .unwrap()
                .edits
                .last()
                .unwrap()
                .contains("does not belong to this server"));
            assert!(stub.state.lock().unwrap().sent_complex.is_empty());
        }

        #[tokio::test]
        async fn config_max_open_welcome_embed_cap_clock_and_cross_guild_protection() {
            let db = SqliteDb::open(":memory:").unwrap();
            db.migrate().unwrap();
            let clock_ms = Arc::new(AtomicI64::new(1_700_000_123_000));
            let cfg = TicketsConfig {
                max_open_per_user: 1,
                transcript_fetch_limit: 2,
            };
            let (svc, tickets, guilds, _) = make_svc(&db, Arc::clone(&clock_ms), cfg, 0x123456);
            guilds
                .upsert(GuildSettings {
                    guild_id: "g1".to_string(),
                    embed_footer: "f".repeat(2048),
                    ..Default::default()
                })
                .await
                .unwrap();

            let cat = tickets
                .upsert_category(
                    NewTicketCategory {
                        guild_id: "g1".to_string(),
                        slug: "support".to_string(),
                        name: "Support".to_string(),
                        description: "Help".to_string(),
                        staff_role_ids: vec![],
                        log_channel_id: "200000000000000009".to_string(),
                        parent_category_id: String::new(),
                        questions: (1..=5).map(|i| format!("Question {i}")).collect(),
                        enabled: true,
                    },
                    1000,
                )
                .await
                .unwrap();

            let stub = Arc::new(StubClient::new());
            let client: Arc<dyn DiscordClient> = stub.clone();

            // 5 answers * 1000 chars + 2048 footer exceeds 6000 -> sanitized <= 6000 + uses custom embed color + clock
            let big_answers: Vec<String> = (0..5).map(|_| "a".repeat(1000)).collect();
            let rec = svc
                .open_ticket_channel(client.clone(), "g1", "u1", &cat, &big_answers)
                .await
                .unwrap();
            assert_eq!(rec.created_at_ms, 1_700_000_123_000);
            {
                let st = stub.state.lock().unwrap();
                let (_, msg) = st.sent_complex.last().unwrap();
                assert_eq!(msg.embeds[0].color, Some(0x123456));
                assert!(embed_char_total(&msg.embeds[0]) <= 6000);
            }

            // Second open rejected by configured max_open_per_user = 1
            let err = svc
                .open_ticket_channel(client.clone(), "g1", "u1", &cat, &[])
                .await
                .unwrap_err();
            assert!(err.contains("maximum 1"));

            // B12.4: Cross-guild claim and close rejected
            svc.handle_ticket_cmd(
                client.clone(),
                slash_cmd(
                    "g-other",
                    &rec.channel_id,
                    "admin",
                    Permissions::ADMINISTRATOR,
                    "claim",
                    vec![],
                ),
            )
            .await;
            assert_eq!(
                stub.state.lock().unwrap().edits.last().unwrap(),
                "This channel is not an active ticket."
            );

            svc.handle_ticket_cmd(
                client.clone(),
                slash_cmd(
                    "g-other",
                    &rec.channel_id,
                    "admin",
                    Permissions::ADMINISTRATOR,
                    "close",
                    vec![],
                ),
            )
            .await;
            assert_eq!(
                stub.state.lock().unwrap().edits.last().unwrap(),
                "This channel is not an active ticket."
            );
            assert_eq!(
                tickets
                    .get_ticket_by_id("g1", rec.id)
                    .await
                    .unwrap()
                    .unwrap()
                    .status,
                "open"
            );

            // B12.5: Reaching transcript_fetch_limit (2) adds truncation warning in transcript header
            {
                let mut st = stub.state.lock().unwrap();
                st.channel_messages.insert(
                    rec.channel_id.clone(),
                    Ok(vec![
                        ChannelMessageInfo {
                            id: "m2".to_string(),
                            channel_id: rec.channel_id.clone(),
                            author_id: "u1".to_string(),
                            author_username: "u1".to_string(),
                            content: "msg2".to_string(),
                            timestamp: Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 2).unwrap(),
                            ..Default::default()
                        },
                        ChannelMessageInfo {
                            id: "m1".to_string(),
                            channel_id: rec.channel_id.clone(),
                            author_id: "u1".to_string(),
                            author_username: "u1".to_string(),
                            content: "msg1".to_string(),
                            timestamp: Utc.with_ymd_and_hms(2026, 1, 1, 0, 0, 1).unwrap(),
                            ..Default::default()
                        },
                    ]),
                );
            }
            clock_ms.store(1_700_000_200_000, Ordering::SeqCst);
            // Opener cannot close without staff role or MANAGE_CHANNELS
            svc.handle_ticket_cmd(
                client.clone(),
                slash_cmd(
                    "g1",
                    &rec.channel_id,
                    "u1",
                    Permissions::VIEW_CHANNEL,
                    "close",
                    vec![],
                ),
            )
            .await;
            assert_eq!(
                tickets
                    .get_ticket_by_id("g1", rec.id)
                    .await
                    .unwrap()
                    .unwrap()
                    .status,
                "open"
            );

            svc.handle_ticket_cmd(
                client.clone(),
                slash_cmd(
                    "g1",
                    &rec.channel_id,
                    "mod-1",
                    Permissions::MANAGE_CHANNELS,
                    "close",
                    vec![],
                ),
            )
            .await;
            let closed = tickets
                .get_ticket_by_id("g1", rec.id)
                .await
                .unwrap()
                .unwrap();
            assert_eq!(closed.status, "closed");
            assert_eq!(closed.closed_at_ms, Some(1_700_000_200_000));
            assert!(closed
                .transcript
                .contains("Warning: Transcript reached the message fetch limit"));

            // B12.5: Fetch error also warns in transcript header instead of silent empty transcript
            let cfg_unlimited = TicketsConfig {
                max_open_per_user: 3,
                transcript_fetch_limit: 50,
            };
            let svc2 = svc.clone().with_runtime_config(&cfg_unlimited, 0xABCDEF);
            let rec2 = svc2
                .open_ticket_channel(client.clone(), "g1", "u2", &cat, &[])
                .await
                .unwrap();
            {
                let mut st = stub.state.lock().unwrap();
                st.channel_messages.insert(
                    rec2.channel_id.clone(),
                    Err(DiscordError::Api("rate limited".to_string())),
                );
            }
            svc2.handle_ticket_cmd(
                client,
                slash_cmd(
                    "g1",
                    &rec2.channel_id,
                    "mod-1",
                    Permissions::MANAGE_CHANNELS,
                    "close",
                    vec![],
                ),
            )
            .await;
            let closed2 = tickets
                .get_ticket_by_id("g1", rec2.id)
                .await
                .unwrap()
                .unwrap();
            assert!(closed2
                .transcript
                .contains("Warning: Failed to fetch channel messages"));
        }
    }
}
