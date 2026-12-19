pub mod antiraid;
pub mod bypass;
pub mod file_filter;
pub mod honeypot;
pub mod link_filter;

use std::collections::HashMap;
use std::sync::Arc;

use chrono::{Duration, Utc};
use tracing::warn;

use crate::bot::{
    apply_guild_theme, check_bot_hierarchy_over_member, check_interaction_member_or_client_perm,
    invoker_id, is_valid_snowflake, log_enforcement_error, reply_ephemeral, truncate_runes,
    ActionRow, ButtonStyle, ChannelType, CommandChoice, CommandDef, CommandOption,
    CommandOptionDef, CommandOptionType, CommandOptionValue, Component, DiscordClient,
    DiscordError, Embed, EmbedField, EscalationTrigger, GuildMemberAdd, GuildMessageEvent,
    GuildMessageUpdateEvent, Interaction, InteractionContextType, InteractionResponse,
    InteractionResponseData, InteractionResponseType, ModAuditLogger, Permissions,
    QuarantineEnforcer, Router, TextInputStyle, DEFAULT_EMBED_COLOR, EPHEMERAL_FLAG,
};
use crate::config::SecurityConfig;
use crate::moderation::{format_duration, resolve_rule_reason_with_repo};
use crate::store::{
    GuildRepo, RuleRepo, SecurityRepo, SecuritySettings, WarningRepo, DEFAULT_ALLOWED_EXTENSIONS,
};

pub use antiraid::{AntiRaidService, ClockFn};
pub use bypass::BypassService;
pub use file_filter::{
    check_attachments, check_filename, effective_allowed_extensions, normalize_extension,
    parse_extension_list, FileFilterService, DANGEROUS_EXTENSIONS,
};
pub use honeypot::HoneypotService;
pub use link_filter::{
    check_content_links, damerau_levenshtein, normalize_domain_entry, registrable_domain,
    strip_zero_width, LinkCheckOutcome, LinkFilterService, LinkViolationKind,
};

pub const SECURITY_UI_PREFIX: &str = "security_ui:";
pub const SECURITY_MODAL_PREFIX: &str = "security_modal:";

#[derive(Clone)]
pub struct SecurityService {
    security: Arc<SecurityRepo>,
    guilds: Arc<GuildRepo>,
    bypass: BypassService,
    honeypot: HoneypotService,
    link_filter: LinkFilterService,
    file_filter: FileFilterService,
    antiraid: AntiRaidService,
    default_embed_color: u32,
}

impl SecurityService {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        security: Arc<SecurityRepo>,
        guilds: Arc<GuildRepo>,
        rules: Arc<RuleRepo>,
        warnings: Option<Arc<WarningRepo>>,
        api_queue: Arc<crate::bot::ApiQueue>,
        quarantine: Option<Arc<dyn QuarantineEnforcer>>,
        escalation: Option<Arc<dyn EscalationTrigger>>,
        audit: Option<Arc<dyn ModAuditLogger>>,
    ) -> Self {
        Self::with_clock(
            security,
            guilds,
            rules,
            warnings,
            api_queue,
            quarantine,
            escalation,
            audit,
            Arc::new(Utc::now),
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn with_clock(
        security: Arc<SecurityRepo>,
        guilds: Arc<GuildRepo>,
        rules: Arc<RuleRepo>,
        warnings: Option<Arc<WarningRepo>>,
        api_queue: Arc<crate::bot::ApiQueue>,
        quarantine: Option<Arc<dyn QuarantineEnforcer>>,
        escalation: Option<Arc<dyn EscalationTrigger>>,
        audit: Option<Arc<dyn ModAuditLogger>>,
        clock: ClockFn,
    ) -> Self {
        let bypass =
            BypassService::with_deps(security.clone(), Some(guilds.clone()), audit.clone());
        let honeypot = HoneypotService::new(
            security.clone(),
            rules.clone(),
            quarantine.clone(),
            audit.clone(),
        );
        let link_filter = LinkFilterService::new(
            security.clone(),
            rules.clone(),
            warnings.clone(),
            quarantine.clone(),
            escalation.clone(),
            audit.clone(),
        );
        let file_filter = FileFilterService::new(
            security.clone(),
            rules.clone(),
            warnings.clone(),
            quarantine.clone(),
            escalation.clone(),
            audit.clone(),
        );
        let antiraid = AntiRaidService::with_clock(
            security.clone(),
            api_queue.clone(),
            quarantine.clone(),
            audit.clone(),
            clock,
        );

        Self {
            security,
            guilds,
            bypass,
            honeypot,
            link_filter,
            file_filter,
            antiraid,
            default_embed_color: DEFAULT_EMBED_COLOR,
        }
    }

    pub fn with_runtime_config(mut self, cfg: &SecurityConfig, default_embed_color: u32) -> Self {
        self.bypass = self.bypass.with_embed_color(default_embed_color);
        self.honeypot = self.honeypot.with_security_config(cfg);
        self.link_filter = self.link_filter.with_security_config(cfg);
        self.file_filter = self.file_filter.with_security_config(cfg);
        self.antiraid = self.antiraid.with_security_config(cfg);
        self.default_embed_color = default_embed_color;
        self
    }

    pub fn with_security_config(self, cfg: &SecurityConfig) -> Self {
        let color = self.default_embed_color;
        self.with_runtime_config(cfg, color)
    }

    pub fn bypass(&self) -> &BypassService {
        &self.bypass
    }

    pub fn honeypot(&self) -> &HoneypotService {
        &self.honeypot
    }

    pub fn link_filter(&self) -> &LinkFilterService {
        &self.link_filter
    }

    pub fn file_filter(&self) -> &FileFilterService {
        &self.file_filter
    }

    pub fn antiraid(&self) -> &AntiRaidService {
        &self.antiraid
    }

    pub fn security_repo(&self) -> &Arc<SecurityRepo> {
        &self.security
    }

    /// Pipeline order for `message_create`:
    /// 1. Honeypot (short-circuits on deletion)
    /// 2. Skip user filters when `webhook_id.is_some()` (handled by AntiNuke webhook protection)
    /// 3. FileFilter (short-circuits on deletion)
    /// 4. LinkFilter
    pub async fn on_message_create(
        &self,
        client: Arc<dyn DiscordClient>,
        event: GuildMessageEvent,
    ) {
        if self
            .honeypot
            .inspect_message(
                client.clone(),
                &event.guild_id,
                &event.channel_id,
                &event.id,
                &event.author_id,
                event.webhook_id.as_deref(),
                &event.member_roles,
            )
            .await
        {
            return;
        }

        if event.webhook_id.is_some() {
            return;
        }

        if self
            .file_filter
            .inspect_message(
                client.clone(),
                &event.guild_id,
                &event.channel_id,
                &event.id,
                &event.author_id,
                event.webhook_id.as_deref(),
                &event.member_roles,
                &event.attachments,
            )
            .await
        {
            return;
        }

        self.link_filter
            .inspect_message(
                client,
                &event.guild_id,
                &event.channel_id,
                &event.id,
                &event.author_id,
                event.webhook_id.as_deref(),
                &event.member_roles,
                &event.content,
            )
            .await;
    }

    /// Pipeline order for `message_update`:
    /// 1. Honeypot (short-circuits on deletion)
    /// 2. Skip user filters when `webhook_id.is_some()`
    /// 3. LinkFilter (if content present, short-circuits on deletion)
    /// 4. FileFilter (if attachments present)
    pub async fn on_message_update(
        &self,
        client: Arc<dyn DiscordClient>,
        event: GuildMessageUpdateEvent,
    ) {
        if self
            .honeypot
            .inspect_message(
                client.clone(),
                &event.guild_id,
                &event.channel_id,
                &event.id,
                &event.author_id,
                event.webhook_id.as_deref(),
                &event.member_roles,
            )
            .await
        {
            return;
        }

        if event.webhook_id.is_some() {
            return;
        }

        if let Some(content) = event.content.as_deref() {
            if self
                .link_filter
                .inspect_message(
                    client.clone(),
                    &event.guild_id,
                    &event.channel_id,
                    &event.id,
                    &event.author_id,
                    event.webhook_id.as_deref(),
                    &event.member_roles,
                    content,
                )
                .await
            {
                return;
            }
        }

        if let Some(attachments) = event.attachments.as_deref() {
            self.file_filter
                .inspect_message(
                    client,
                    &event.guild_id,
                    &event.channel_id,
                    &event.id,
                    &event.author_id,
                    event.webhook_id.as_deref(),
                    &event.member_roles,
                    attachments,
                )
                .await;
        }
    }

    pub async fn on_member_add(&self, client: Arc<dyn DiscordClient>, event: GuildMemberAdd) {
        self.antiraid.on_member_add(client, event).await;
    }

    pub async fn handle_bypass(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        self.bypass.handle_bypass_command(client, interaction).await;
    }

    pub async fn handle_security(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        if interaction.guild_id.is_empty() {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "This command can only be used inside a server.",
            )
            .await;
            return;
        }

        let actor_id = invoker_id(&interaction);
        if !has_security_perm(
            client.as_ref(),
            &interaction,
            &actor_id,
            Permissions::MANAGE_GUILD,
        )
        .await
        {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "You do not have permission to use this command.",
            )
            .await;
            return;
        }

        let Some(data) = interaction.application_command_data() else {
            return;
        };

        let Some((group, sub, opts)) = extract_subcommand(&data.options) else {
            self.open_panel(client.as_ref(), &interaction, false, "")
                .await;
            return;
        };

        let guild_id = interaction.guild_id.clone();

        match (group, sub) {
            (None, "panel") => {
                self.open_panel(client.as_ref(), &interaction, false, "")
                    .await;
            }
            (None, "status") => match self.security.get_settings(&guild_id).await {
                Ok(settings) => {
                    let embed = self.build_panel_embed(&guild_id, &settings, "").await;
                    let resp = InteractionResponse {
                        kind: InteractionResponseType::ChannelMessageWithSource,
                        data: Some(InteractionResponseData {
                            embeds: vec![embed],
                            flags: EPHEMERAL_FLAG,
                            ..Default::default()
                        }),
                    };
                    let _ = client.interaction_respond(&interaction, resp).await;
                }
                Err(err) => {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        &format!("Failed to load security settings: {err}"),
                    )
                    .await;
                }
            },
            (None, "log-channel") => {
                let channel_id = get_channel_opt(opts, "channel")
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if !channel_id.is_empty() {
                    if !is_valid_snowflake(&channel_id) {
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            "Selected security log channel ID is invalid.",
                        )
                        .await;
                        return;
                    }
                    match client.channel_guild_id(&channel_id).await {
                        Ok(ch_guild) => {
                            if !ch_guild.is_empty() && ch_guild != guild_id {
                                reply_ephemeral(
                                    client.as_ref(),
                                    &interaction,
                                    "Selected security log channel does not belong to this server.",
                                )
                                .await;
                                return;
                            }
                        }
                        Err(DiscordError::NilSession) => {}
                        Err(err) => {
                            reply_ephemeral(
                                client.as_ref(),
                                &interaction,
                                &format!("Failed to verify security log channel: {err}"),
                            )
                            .await;
                            return;
                        }
                    }
                }
                let mut settings = match self.security.get_settings(&guild_id).await {
                    Ok(s) => s,
                    Err(err) => {
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            &format!("Failed to load security settings: {err}"),
                        )
                        .await;
                        return;
                    }
                };
                settings.security_log_channel_id = channel_id.clone();
                if let Err(err) = self.security.upsert_settings(settings).await {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        &format!("Failed to update security log channel: {err}"),
                    )
                    .await;
                    return;
                }
                let msg = if channel_id.is_empty() {
                    "Security log channel cleared (will fall back to server modlog).".to_string()
                } else {
                    format!("Security log channel set to <#{channel_id}>.")
                };
                reply_ephemeral(client.as_ref(), &interaction, &msg).await;
            }
            (Some("honeypot"), "enable") => {
                let action = get_str_opt(opts, "action").unwrap_or("quarantine");
                let channel_id = get_channel_opt(opts, "channel").map(str::to_string);
                let rule_number = get_int_opt(opts, "rule_number");
                let delete_days = get_int_opt(opts, "delete_days");

                match self
                    .honeypot
                    .enable(
                        client.clone(),
                        &guild_id,
                        &actor_id,
                        channel_id,
                        action,
                        rule_number,
                        delete_days,
                    )
                    .await
                {
                    Ok((cid, act)) => {
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            &format!("Honeypot enabled in <#{cid}> with action `{act}`."),
                        )
                        .await;
                    }
                    Err(err) => reply_ephemeral(client.as_ref(), &interaction, &err).await,
                }
            }
            (Some("honeypot"), "disable") => match self.honeypot.disable(&guild_id).await {
                Ok(()) => {
                    reply_ephemeral(client.as_ref(), &interaction, "Honeypot disabled.").await;
                }
                Err(err) => reply_ephemeral(client.as_ref(), &interaction, &err).await,
            },
            (Some("link-filter"), "config") => {
                let mut settings = match self.security.get_settings(&guild_id).await {
                    Ok(s) => s,
                    Err(err) => {
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            &format!("Failed to load security settings: {err}"),
                        )
                        .await;
                        return;
                    }
                };
                if let Some(v) = get_bool_opt(opts, "enabled") {
                    settings.link_filter_enabled = v;
                }
                if let Some(v) = get_bool_opt(opts, "phishing") {
                    settings.phishing_block_enabled = v;
                }
                if let Some(v) = get_bool_opt(opts, "masked_links") {
                    settings.masked_link_block_enabled = v;
                }
                if let Some(v) = get_bool_opt(opts, "malicious_urls") {
                    settings.malicious_url_ext_block_enabled = v;
                }
                if let Some(act) = get_str_opt(opts, "action") {
                    let norm = act.trim().to_ascii_lowercase();
                    if !is_valid_filter_action(&norm) {
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            "Invalid action. Use `delete_only`, `delete_warn`, `delete_timeout`, `delete_quarantine`, or `escalation`.",
                        )
                        .await;
                        return;
                    }
                    settings.link_action = norm;
                }
                if let Err(err) = self.security.upsert_settings(settings.clone()).await {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        &format!("Failed to save link filter configuration: {err}"),
                    )
                    .await;
                    return;
                }
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    &format!(
                        "Link filter updated: enabled=`{}`, phishing=`{}`, masked_links=`{}`, malicious_urls=`{}`, action=`{}`.",
                        settings.link_filter_enabled,
                        settings.phishing_block_enabled,
                        settings.masked_link_block_enabled,
                        settings.malicious_url_ext_block_enabled,
                        settings.link_action
                    ),
                )
                .await;
            }
            (Some("link-filter"), "block-domain") => {
                let Some(raw_dom) = get_str_opt(opts, "domain") else {
                    reply_ephemeral(client.as_ref(), &interaction, "Domain is required.").await;
                    return;
                };
                let remove = get_bool_opt(opts, "remove").unwrap_or(false);
                let dom = match normalize_domain_entry(raw_dom) {
                    Ok(d) => d,
                    Err(err) => {
                        reply_ephemeral(client.as_ref(), &interaction, &err).await;
                        return;
                    }
                };
                let mut settings = match self.security.get_settings(&guild_id).await {
                    Ok(s) => s,
                    Err(err) => {
                        reply_ephemeral(client.as_ref(), &interaction, &err.to_string()).await;
                        return;
                    }
                };
                if remove {
                    settings.custom_blocked_domains.retain(|d| d != &dom);
                } else {
                    if !settings.custom_blocked_domains.contains(&dom) {
                        settings.custom_blocked_domains.push(dom.clone());
                    }
                    settings.custom_allowed_domains.retain(|d| d != &dom);
                }
                if let Err(err) = self.security.upsert_settings(settings).await {
                    reply_ephemeral(client.as_ref(), &interaction, &err.to_string()).await;
                    return;
                }
                let verb = if remove { "Removed" } else { "Added" };
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    &format!("{verb} `{dom}` in custom blocked domains."),
                )
                .await;
            }
            (Some("link-filter"), "allow-domain") => {
                let Some(raw_dom) = get_str_opt(opts, "domain") else {
                    reply_ephemeral(client.as_ref(), &interaction, "Domain is required.").await;
                    return;
                };
                let remove = get_bool_opt(opts, "remove").unwrap_or(false);
                let dom = match normalize_domain_entry(raw_dom) {
                    Ok(d) => d,
                    Err(err) => {
                        reply_ephemeral(client.as_ref(), &interaction, &err).await;
                        return;
                    }
                };
                let mut settings = match self.security.get_settings(&guild_id).await {
                    Ok(s) => s,
                    Err(err) => {
                        reply_ephemeral(client.as_ref(), &interaction, &err.to_string()).await;
                        return;
                    }
                };
                if remove {
                    settings.custom_allowed_domains.retain(|d| d != &dom);
                } else {
                    if !settings.custom_allowed_domains.contains(&dom) {
                        settings.custom_allowed_domains.push(dom.clone());
                    }
                    settings.custom_blocked_domains.retain(|d| d != &dom);
                }
                if let Err(err) = self.security.upsert_settings(settings).await {
                    reply_ephemeral(client.as_ref(), &interaction, &err.to_string()).await;
                    return;
                }
                let verb = if remove { "Removed" } else { "Added" };
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    &format!("{verb} `{dom}` in custom allowed domains."),
                )
                .await;
            }
            (Some("file-filter"), "toggle") => {
                let Some(enabled) = get_bool_opt(opts, "enabled") else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        "`enabled` boolean option is required.",
                    )
                    .await;
                    return;
                };
                let mut settings = match self.security.get_settings(&guild_id).await {
                    Ok(s) => s,
                    Err(err) => {
                        reply_ephemeral(client.as_ref(), &interaction, &err.to_string()).await;
                        return;
                    }
                };
                settings.file_filter_enabled = enabled;
                if let Some(act) = get_str_opt(opts, "action") {
                    let norm = act.trim().to_ascii_lowercase();
                    if !is_valid_filter_action(&norm) {
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            "Invalid action. Use `delete_only`, `delete_warn`, `delete_timeout`, `delete_quarantine`, or `escalation`.",
                        )
                        .await;
                        return;
                    }
                    settings.file_action = norm;
                }
                let act_out = settings.file_action.clone();
                if let Err(err) = self.security.upsert_settings(settings).await {
                    reply_ephemeral(client.as_ref(), &interaction, &err.to_string()).await;
                    return;
                }
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    &format!("File filter enabled=`{enabled}`, action=`{act_out}`."),
                )
                .await;
            }
            (Some("file-filter"), "allow-ext") => {
                let Some(raw_ext) = get_str_opt(opts, "extension") else {
                    reply_ephemeral(client.as_ref(), &interaction, "Extension is required.").await;
                    return;
                };
                let to_add = match parse_extension_list(raw_ext) {
                    Ok(v) => v,
                    Err(err) => {
                        reply_ephemeral(client.as_ref(), &interaction, &err).await;
                        return;
                    }
                };
                let mut settings = match self.security.get_settings(&guild_id).await {
                    Ok(s) => s,
                    Err(err) => {
                        reply_ephemeral(client.as_ref(), &interaction, &err.to_string()).await;
                        return;
                    }
                };
                for ext in &to_add {
                    if !settings
                        .allowed_extensions
                        .iter()
                        .any(|e| e.eq_ignore_ascii_case(ext))
                    {
                        settings.allowed_extensions.push(ext.clone());
                    }
                }
                let list_str = settings.allowed_extensions.join(", ");
                if let Err(err) = self.security.upsert_settings(settings).await {
                    reply_ephemeral(client.as_ref(), &interaction, &err.to_string()).await;
                    return;
                }
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    &format!(
                        "Added `{}`. Allowed extensions: `{list_str}`.",
                        to_add.join(", ")
                    ),
                )
                .await;
            }
            (Some("file-filter"), "remove-ext") => {
                let Some(raw_ext) = get_str_opt(opts, "extension") else {
                    reply_ephemeral(client.as_ref(), &interaction, "Extension is required.").await;
                    return;
                };
                let ext = match normalize_extension(raw_ext) {
                    Ok(v) => v,
                    Err(err) => {
                        reply_ephemeral(client.as_ref(), &interaction, &err).await;
                        return;
                    }
                };
                let mut settings = match self.security.get_settings(&guild_id).await {
                    Ok(s) => s,
                    Err(err) => {
                        reply_ephemeral(client.as_ref(), &interaction, &err.to_string()).await;
                        return;
                    }
                };
                let before = settings.allowed_extensions.len();
                settings
                    .allowed_extensions
                    .retain(|e| !e.eq_ignore_ascii_case(&ext));
                if settings.allowed_extensions.len() == before {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        &format!("Extension `{ext}` was not in the allowlist."),
                    )
                    .await;
                    return;
                }
                let list_str = if settings.allowed_extensions.is_empty() {
                    "(none)".to_string()
                } else {
                    settings.allowed_extensions.join(", ")
                };
                if let Err(err) = self.security.upsert_settings(settings).await {
                    reply_ephemeral(client.as_ref(), &interaction, &err.to_string()).await;
                    return;
                }
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    &format!("Removed `{ext}`. Allowed extensions: `{list_str}`."),
                )
                .await;
            }
            (Some("file-filter"), "list") => match self.security.get_settings(&guild_id).await {
                Ok(settings) => {
                    let list_str = if settings.allowed_extensions.is_empty() {
                        "(none)".to_string()
                    } else {
                        settings.allowed_extensions.join(", ")
                    };
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        &format!(
                            "File filter is **{}** (action: `{}`).\nAllowed extensions: `{list_str}`",
                            if settings.file_filter_enabled { "ENABLED" } else { "DISABLED" },
                            settings.file_action
                        ),
                    )
                    .await;
                }
                Err(err) => reply_ephemeral(client.as_ref(), &interaction, &err.to_string()).await,
            },
            (Some("antiraid"), "config") => {
                if !has_security_perm(
                    client.as_ref(),
                    &interaction,
                    &actor_id,
                    Permissions::ADMINISTRATOR,
                )
                .await
                {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        "Administrator or server owner permission is required to configure anti-raid.",
                    )
                    .await;
                    return;
                }
                let mut settings = match self.security.get_settings(&guild_id).await {
                    Ok(s) => s,
                    Err(err) => {
                        reply_ephemeral(client.as_ref(), &interaction, &err.to_string()).await;
                        return;
                    }
                };
                if let Some(v) = get_bool_opt(opts, "enabled") {
                    settings.anti_raid_enabled = v;
                }
                if let Some(days) = get_int_opt(opts, "min_account_age_days") {
                    if days < 0 {
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            "`min_account_age_days` must be >= 0.",
                        )
                        .await;
                        return;
                    }
                    settings.min_account_age_days = days;
                }
                if let Some(limit) = get_int_opt(opts, "join_rate_limit") {
                    if limit < 1 {
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            "`join_rate_limit` must be >= 1.",
                        )
                        .await;
                        return;
                    }
                    settings.join_rate_limit = limit;
                }
                if let Some(win) = get_int_opt(opts, "join_rate_window_secs") {
                    if win < 1 {
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            "`join_rate_window_secs` must be >= 1.",
                        )
                        .await;
                        return;
                    }
                    settings.join_rate_window_secs = win;
                }
                if let Some(act) = get_str_opt(opts, "action") {
                    let norm = act.trim().to_ascii_lowercase();
                    if !matches!(
                        norm.as_str(),
                        "quarantine" | "timeout" | "kick" | "lockdown"
                    ) {
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            "Invalid anti-raid action. Use `quarantine`, `timeout`, `kick`, or `lockdown`.",
                        )
                        .await;
                        return;
                    }
                    settings.anti_raid_action = norm;
                }
                if let Some(secs) = get_int_opt(opts, "timeout_secs") {
                    if !(60..=28 * 86_400).contains(&secs) {
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            "`timeout_secs` must be between 60 and 2419200 (28 days).",
                        )
                        .await;
                        return;
                    }
                    settings.anti_raid_timeout_secs = secs;
                }
                let summary = format!(
                    "Anti-Raid updated: enabled=`{}`, min_account_age_days=`{}`, join_rate=`{}/{}s`, action=`{}`.",
                    settings.anti_raid_enabled,
                    settings.min_account_age_days,
                    settings.join_rate_limit,
                    settings.join_rate_window_secs,
                    settings.anti_raid_action
                );
                if let Err(err) = self.security.upsert_settings(settings).await {
                    reply_ephemeral(client.as_ref(), &interaction, &err.to_string()).await;
                    return;
                }
                reply_ephemeral(client.as_ref(), &interaction, &summary).await;
            }
            (Some("antiraid"), "unlock") => {
                if !has_security_perm(
                    client.as_ref(),
                    &interaction,
                    &actor_id,
                    Permissions::ADMINISTRATOR,
                )
                .await
                {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        "Administrator or server owner permission is required to unlock server lockdown.",
                    )
                    .await;
                    return;
                }
                match self
                    .antiraid
                    .unlock_lockdown(client.clone(), &guild_id, &actor_id)
                    .await
                {
                    Ok(msg) => reply_ephemeral(client.as_ref(), &interaction, &msg).await,
                    Err(err) => reply_ephemeral(client.as_ref(), &interaction, &err).await,
                }
            }
            _ => {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    "Unknown security subcommand.",
                )
                .await;
            }
        }
    }

    pub async fn handle_security_component(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        if interaction.guild_id.is_empty() {
            return;
        }
        let actor_id = invoker_id(&interaction);
        if !has_security_perm(
            client.as_ref(),
            &interaction,
            &actor_id,
            Permissions::MANAGE_GUILD,
        )
        .await
        {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "You do not have permission to manage security settings.",
            )
            .await;
            return;
        }

        let Some(data) = interaction.message_component_data() else {
            return;
        };
        let action = data
            .custom_id
            .strip_prefix(SECURITY_UI_PREFIX)
            .unwrap_or(&data.custom_id);
        let guild_id = interaction.guild_id.clone();

        match action {
            "refresh" => {
                self.open_panel(client.as_ref(), &interaction, true, "")
                    .await;
            }
            "file_exts_modal" => {
                let current = self
                    .security
                    .get_settings(&guild_id)
                    .await
                    .map(|s| s.allowed_extensions.join(", "))
                    .unwrap_or_else(|_| DEFAULT_ALLOWED_EXTENSIONS.join(", "));
                open_file_exts_modal(client.as_ref(), &interaction, &current).await;
            }
            "file_exts_reset" => {
                let mut settings = match self.security.get_settings(&guild_id).await {
                    Ok(s) => s,
                    Err(err) => {
                        reply_ephemeral(client.as_ref(), &interaction, &err.to_string()).await;
                        return;
                    }
                };
                settings.allowed_extensions = DEFAULT_ALLOWED_EXTENSIONS
                    .iter()
                    .map(|s| (*s).to_string())
                    .collect();
                if let Err(err) = self.security.upsert_settings(settings).await {
                    reply_ephemeral(client.as_ref(), &interaction, &err.to_string()).await;
                    return;
                }
                self.open_panel(
                    client.as_ref(),
                    &interaction,
                    true,
                    "Reset allowed file extensions to defaults.",
                )
                .await;
            }
            "toggle_honeypot" => {
                let settings = match self.security.get_settings(&guild_id).await {
                    Ok(s) => s,
                    Err(err) => {
                        reply_ephemeral(client.as_ref(), &interaction, &err.to_string()).await;
                        return;
                    }
                };
                if settings.honeypot_enabled {
                    if let Err(err) = self.honeypot.disable(&guild_id).await {
                        reply_ephemeral(client.as_ref(), &interaction, &err).await;
                        return;
                    }
                    self.open_panel(client.as_ref(), &interaction, true, "Honeypot disabled.")
                        .await;
                } else {
                    let act = if settings.honeypot_action.is_empty() {
                        "quarantine"
                    } else {
                        settings.honeypot_action.as_str()
                    };
                    match self
                        .honeypot
                        .enable(
                            client.clone(),
                            &guild_id,
                            &actor_id,
                            None,
                            act,
                            settings.honeypot_rule_number,
                            Some(settings.honeypot_delete_days),
                        )
                        .await
                    {
                        Ok((cid, _)) => {
                            self.open_panel(
                                client.as_ref(),
                                &interaction,
                                true,
                                &format!("Honeypot enabled in <#{cid}>."),
                            )
                            .await;
                        }
                        Err(err) => reply_ephemeral(client.as_ref(), &interaction, &err).await,
                    }
                }
            }
            "toggle_link" => {
                self.toggle_bool_field(client.as_ref(), &interaction, |s| {
                    s.link_filter_enabled = !s.link_filter_enabled;
                    format!(
                        "Link filter {}.",
                        if s.link_filter_enabled {
                            "enabled"
                        } else {
                            "disabled"
                        }
                    )
                })
                .await;
            }
            "toggle_phishing" => {
                self.toggle_bool_field(client.as_ref(), &interaction, |s| {
                    s.phishing_block_enabled = !s.phishing_block_enabled;
                    format!(
                        "Phishing protection {}.",
                        if s.phishing_block_enabled {
                            "enabled"
                        } else {
                            "disabled"
                        }
                    )
                })
                .await;
            }
            "toggle_masked" => {
                self.toggle_bool_field(client.as_ref(), &interaction, |s| {
                    s.masked_link_block_enabled = !s.masked_link_block_enabled;
                    format!(
                        "Masked link protection {}.",
                        if s.masked_link_block_enabled {
                            "enabled"
                        } else {
                            "disabled"
                        }
                    )
                })
                .await;
            }
            "toggle_malicious_url" => {
                self.toggle_bool_field(client.as_ref(), &interaction, |s| {
                    s.malicious_url_ext_block_enabled = !s.malicious_url_ext_block_enabled;
                    format!(
                        "Malicious URL extension filter {}.",
                        if s.malicious_url_ext_block_enabled {
                            "enabled"
                        } else {
                            "disabled"
                        }
                    )
                })
                .await;
            }
            "toggle_file" => {
                self.toggle_bool_field(client.as_ref(), &interaction, |s| {
                    s.file_filter_enabled = !s.file_filter_enabled;
                    format!(
                        "File extension allowlist filter {}.",
                        if s.file_filter_enabled {
                            "enabled"
                        } else {
                            "disabled"
                        }
                    )
                })
                .await;
            }
            "toggle_antiraid" => {
                if !has_security_perm(
                    client.as_ref(),
                    &interaction,
                    &actor_id,
                    Permissions::ADMINISTRATOR,
                )
                .await
                {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        "Administrator or server owner permission is required to toggle anti-raid.",
                    )
                    .await;
                    return;
                }
                self.toggle_bool_field(client.as_ref(), &interaction, |s| {
                    s.anti_raid_enabled = !s.anti_raid_enabled;
                    format!(
                        "Anti-Raid {}.",
                        if s.anti_raid_enabled {
                            "enabled"
                        } else {
                            "disabled"
                        }
                    )
                })
                .await;
            }
            "unlock_lockdown" => {
                if !has_security_perm(
                    client.as_ref(),
                    &interaction,
                    &actor_id,
                    Permissions::ADMINISTRATOR,
                )
                .await
                {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        "Administrator or server owner permission is required to unlock lockdown.",
                    )
                    .await;
                    return;
                }
                match self
                    .antiraid
                    .unlock_lockdown(client.clone(), &guild_id, &actor_id)
                    .await
                {
                    Ok(msg) => {
                        self.open_panel(client.as_ref(), &interaction, true, &msg)
                            .await;
                    }
                    Err(err) => reply_ephemeral(client.as_ref(), &interaction, &err).await,
                }
            }
            _ => {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    "Unknown security panel action.",
                )
                .await;
            }
        }
    }

    pub async fn handle_security_modal(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        if interaction.guild_id.is_empty() {
            return;
        }
        let actor_id = invoker_id(&interaction);
        if !has_security_perm(
            client.as_ref(),
            &interaction,
            &actor_id,
            Permissions::MANAGE_GUILD,
        )
        .await
        {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "You do not have permission to manage security settings.",
            )
            .await;
            return;
        }

        let Some(data) = interaction.modal_submit_data() else {
            reply_ephemeral(client.as_ref(), &interaction, "Invalid modal submission.").await;
            return;
        };

        let action = data
            .custom_id
            .strip_prefix(SECURITY_MODAL_PREFIX)
            .unwrap_or(&data.custom_id);
        let fields = modal_field_values(&data.components);

        match action {
            "file_exts" => {
                let raw = fields.get("extensions").map(String::as_str).unwrap_or("");
                let parsed = match parse_extension_list(raw) {
                    Ok(list) => list,
                    Err(err) => {
                        reply_ephemeral(client.as_ref(), &interaction, &err).await;
                        return;
                    }
                };
                let mut settings = match self.security.get_settings(&interaction.guild_id).await {
                    Ok(s) => s,
                    Err(err) => {
                        reply_ephemeral(client.as_ref(), &interaction, &err.to_string()).await;
                        return;
                    }
                };
                settings.allowed_extensions = parsed.clone();
                if let Err(err) = self.security.upsert_settings(settings).await {
                    reply_ephemeral(client.as_ref(), &interaction, &err.to_string()).await;
                    return;
                }
                let msg = format!("Updated allowed extensions: `{}`", parsed.join(", "));
                self.open_panel(client.as_ref(), &interaction, false, &msg)
                    .await;
            }
            _ => {
                reply_ephemeral(client.as_ref(), &interaction, "Unknown security modal.").await;
            }
        }
    }

    async fn toggle_bool_field<F>(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        mutate: F,
    ) where
        F: FnOnce(&mut SecuritySettings) -> String,
    {
        let mut settings = match self.security.get_settings(&interaction.guild_id).await {
            Ok(s) => s,
            Err(err) => {
                reply_ephemeral(client, interaction, &err.to_string()).await;
                return;
            }
        };
        let notice = mutate(&mut settings);
        if let Err(err) = self.security.upsert_settings(settings).await {
            reply_ephemeral(client, interaction, &err.to_string()).await;
            return;
        }
        self.open_panel(client, interaction, true, &notice).await;
    }

    async fn open_panel(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        update: bool,
        notice: &str,
    ) {
        let settings = match self.security.get_settings(&interaction.guild_id).await {
            Ok(s) => s,
            Err(err) => {
                reply_ephemeral(
                    client,
                    interaction,
                    &format!("Failed to load security settings: {err}"),
                )
                .await;
                return;
            }
        };
        let embed = self
            .build_panel_embed(&interaction.guild_id, &settings, notice)
            .await;
        let components = build_panel_components(&settings);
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

    async fn build_panel_embed(&self, guild_id: &str, s: &SecuritySettings, notice: &str) -> Embed {
        let log_ch = if s.security_log_channel_id.is_empty() {
            "(fallback to modlog)".to_string()
        } else {
            format!("<#{}>", s.security_log_channel_id)
        };
        let honeypot_ch = if s.honeypot_channel_id.is_empty() {
            "(not set)".to_string()
        } else {
            format!("<#{}>", s.honeypot_channel_id)
        };
        let exts = if s.allowed_extensions.is_empty() {
            "(none)".to_string()
        } else {
            s.allowed_extensions.join(", ")
        };

        let description = if notice.is_empty() {
            "Configure automated security protections for this server.".to_string()
        } else {
            truncate_runes(&format!("> {notice}"), 4096)
        };

        let mut embed = Embed {
            title: "Security Control Panel".to_string(),
            description,
            fields: vec![
                EmbedField {
                    name: "Security Log Channel".to_string(),
                    value: log_ch,
                    inline: true,
                },
                EmbedField {
                    name: "Honeypot".to_string(),
                    value: truncate_runes(
                        &format!(
                            "{} | Channel: {} | Action: `{}`",
                            on_off(s.honeypot_enabled),
                            honeypot_ch,
                            s.honeypot_action
                        ),
                        1024,
                    ),
                    inline: false,
                },
                EmbedField {
                    name: "Link Filter".to_string(),
                    value: truncate_runes(
                        &format!(
                            "{} | Phishing: {} | Masked: {} | Malicious URL: {}\nAction: `{}` | Blocked: {} | Allowed: {}",
                            on_off(s.link_filter_enabled),
                            on_off(s.phishing_block_enabled),
                            on_off(s.masked_link_block_enabled),
                            on_off(s.malicious_url_ext_block_enabled),
                            s.link_action,
                            s.custom_blocked_domains.len(),
                            s.custom_allowed_domains.len()
                        ),
                        1024,
                    ),
                    inline: false,
                },
                EmbedField {
                    name: "File Extension Allowlist".to_string(),
                    value: truncate_runes(
                        &format!(
                            "{} | Action: `{}`\nAllowed: `{}`",
                            on_off(s.file_filter_enabled),
                            s.file_action,
                            exts
                        ),
                        1024,
                    ),
                    inline: false,
                },
                EmbedField {
                    name: "Anti-Raid".to_string(),
                    value: truncate_runes(
                        &format!(
                            "{} | Min Age: {}d | Join Rate: {}/{}s | Action: `{}` | Lockdown: {}",
                            on_off(s.anti_raid_enabled),
                            s.min_account_age_days,
                            s.join_rate_limit,
                            s.join_rate_window_secs,
                            s.anti_raid_action,
                            if s.lockdown_active { "ACTIVE" } else { "Inactive" }
                        ),
                        1024,
                    ),
                    inline: false,
                },
            ],
            ..Default::default()
        };

        if let Ok(theme) = self.guilds.get(guild_id).await {
            apply_guild_theme(
                &mut embed,
                &theme.embed_color,
                &theme.embed_footer,
                self.default_embed_color,
            );
        } else {
            embed.color = Some(self.default_embed_color);
        }
        sanitize_embed_bounds(&mut embed);
        embed
    }
}

pub(crate) fn sanitize_embed_bounds(embed: &mut Embed) {
    embed.fields.truncate(25);
    embed.title = truncate_runes(&embed.title, 256);
    embed.description = truncate_runes(&embed.description, 4096);
    for f in &mut embed.fields {
        f.name = truncate_runes(&f.name, 256);
        f.value = truncate_runes(&f.value, 1024);
    }
    if let Some(footer) = &mut embed.footer {
        footer.text = truncate_runes(&footer.text, 2048);
    }

    let total_chars = |e: &Embed| -> usize {
        e.title.chars().count()
            + e.description.chars().count()
            + e.fields
                .iter()
                .map(|f| f.name.chars().count() + f.value.chars().count())
                .sum::<usize>()
            + e.footer.as_ref().map_or(0, |ft| ft.text.chars().count())
    };

    let mut excess = total_chars(embed).saturating_sub(6000);
    if excess == 0 {
        return;
    }

    fn trim_chars(s: &mut String, excess: &mut usize) {
        if *excess == 0 || s.is_empty() {
            return;
        }
        let before = s.chars().count();
        let target = before.saturating_sub(*excess);
        *s = truncate_runes(s, target);
        let after = s.chars().count();
        *excess = excess.saturating_sub(before.saturating_sub(after));
    }

    trim_chars(&mut embed.description, &mut excess);
    for f in embed.fields.iter_mut().rev() {
        if excess == 0 {
            break;
        }
        trim_chars(&mut f.value, &mut excess);
        trim_chars(&mut f.name, &mut excess);
    }
    if let Some(footer) = &mut embed.footer {
        trim_chars(&mut footer.text, &mut excess);
    }
    trim_chars(&mut embed.title, &mut excess);
}

#[allow(clippy::too_many_arguments)]
pub fn register(
    router: &Router,
    security: Arc<SecurityRepo>,
    guilds: Arc<GuildRepo>,
    rules: Arc<RuleRepo>,
    warnings: Option<Arc<WarningRepo>>,
    api_queue: Arc<crate::bot::ApiQueue>,
    quarantine: Option<Arc<dyn QuarantineEnforcer>>,
    escalation: Option<Arc<dyn EscalationTrigger>>,
    audit: Option<Arc<dyn ModAuditLogger>>,
) -> Arc<SecurityService> {
    register_with_config(
        router,
        security,
        guilds,
        rules,
        warnings,
        api_queue,
        quarantine,
        escalation,
        audit,
        &SecurityConfig::default(),
        DEFAULT_EMBED_COLOR,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn register_with_config(
    router: &Router,
    security: Arc<SecurityRepo>,
    guilds: Arc<GuildRepo>,
    rules: Arc<RuleRepo>,
    warnings: Option<Arc<WarningRepo>>,
    api_queue: Arc<crate::bot::ApiQueue>,
    quarantine: Option<Arc<dyn QuarantineEnforcer>>,
    escalation: Option<Arc<dyn EscalationTrigger>>,
    audit: Option<Arc<dyn ModAuditLogger>>,
    cfg: &SecurityConfig,
    default_embed_color: u32,
) -> Arc<SecurityService> {
    let svc = Arc::new(
        SecurityService::new(
            security, guilds, rules, warnings, api_queue, quarantine, escalation, audit,
        )
        .with_runtime_config(cfg, default_embed_color),
    );

    let guild_ctx = Some(vec![InteractionContextType::Guild]);

    // /security
    {
        let s = svc.clone();
        router.register_command(
            build_security_command_def(guild_ctx.clone()),
            0,
            move |client, interaction| {
                let s = s.clone();
                Box::pin(async move { s.handle_security(client, interaction).await })
            },
        );
    }

    // /bypass
    {
        let s = svc.clone();
        router.register_command(
            build_bypass_command_def(guild_ctx),
            0,
            move |client, interaction| {
                let s = s.clone();
                Box::pin(async move { s.handle_bypass(client, interaction).await })
            },
        );
    }

    // security_ui:
    {
        let s = svc.clone();
        router.register_component_with_perm(
            SECURITY_UI_PREFIX,
            0,
            true,
            move |client, interaction| {
                let s = s.clone();
                Box::pin(async move { s.handle_security_component(client, interaction).await })
            },
        );
    }

    // security_modal:
    {
        let s = svc.clone();
        router.register_modal_with_perm(
            SECURITY_MODAL_PREFIX,
            0,
            true,
            move |client, interaction| {
                let s = s.clone();
                Box::pin(async move { s.handle_security_modal(client, interaction).await })
            },
        );
    }

    // message_create
    {
        let s = svc.clone();
        router.register_message_create(move |client, event| {
            let s = s.clone();
            Box::pin(async move { s.on_message_create(client, event).await })
        });
    }

    // message_update
    {
        let s = svc.clone();
        router.register_message_update(move |client, event| {
            let s = s.clone();
            Box::pin(async move { s.on_message_update(client, event).await })
        });
    }

    // member_add
    {
        let s = svc.clone();
        router.register_member_add(move |client, event| {
            let s = s.clone();
            Box::pin(async move { s.on_member_add(client, event).await })
        });
    }

    svc
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn enforce_filter_action(
    client: Arc<dyn DiscordClient>,
    settings: &SecuritySettings,
    action: &str,
    guild_id: &str,
    author_id: &str,
    reason: &str,
    filter_timeout_duration: Duration,
    rules: &Arc<RuleRepo>,
    warnings: Option<&Arc<WarningRepo>>,
    quarantine: Option<&Arc<dyn QuarantineEnforcer>>,
    escalation: Option<&Arc<dyn EscalationTrigger>>,
    audit: Option<&Arc<dyn ModAuditLogger>>,
) -> String {
    let bot_id = client.bot_user_id();
    let actor_id = if bot_id.is_empty() {
        "system".to_string()
    } else {
        bot_id
    };

    match action {
        "delete_only" => "Action: Deleted message".to_string(),
        "delete_timeout" => {
            if let Err(err) =
                check_bot_hierarchy_over_member(client.as_ref(), guild_id, author_id).await
            {
                log_enforcement_error(
                    audit,
                    client,
                    guild_id,
                    "bot_hierarchy_error",
                    "Filter Timeout",
                    author_id,
                    &err,
                )
                .await;
                return format!("Action: Deleted message (timeout skipped: {err})");
            }
            let timeout_dur = filter_timeout_duration.max(Duration::seconds(1));
            let until = Utc::now() + timeout_dur;
            if let Some(a) = audit {
                a.mark_mod_action(guild_id, author_id, "timeout");
            }
            match client
                .guild_member_timeout(guild_id, author_id, Some(until))
                .await
            {
                Ok(()) => format!(
                    "Action: Deleted message + {} timeout",
                    format_duration(timeout_dur)
                ),
                Err(err) => {
                    if let Some(a) = audit {
                        a.clear_mod_action(guild_id, author_id, "timeout");
                    }
                    log_enforcement_error(
                        audit,
                        client,
                        guild_id,
                        "bot_permission_error",
                        "Filter Timeout",
                        author_id,
                        &format!("Failed to timeout user: {err}"),
                    )
                    .await;
                    format!("Action: Deleted message (timeout failed: {err})")
                }
            }
        }
        "delete_quarantine" => {
            if let Some(q) = quarantine {
                match q
                    .apply_quarantine(client.clone(), guild_id, author_id, &actor_id, reason)
                    .await
                {
                    Ok(msg) => format!("Action: Deleted message + Quarantine ({msg})"),
                    Err(err) => {
                        let tag = if err.to_ascii_lowercase().contains("administrator")
                            || err.to_ascii_lowercase().contains("hierarchy")
                            || err.to_ascii_lowercase().contains("owner")
                        {
                            "bot_hierarchy_error"
                        } else {
                            "bot_permission_error"
                        };
                        log_enforcement_error(
                            audit,
                            client,
                            guild_id,
                            tag,
                            "Filter Quarantine",
                            author_id,
                            &err,
                        )
                        .await;
                        format!("Action: Deleted message (quarantine failed: {err})")
                    }
                }
            } else {
                "Action: Deleted message (quarantine service unavailable)".to_string()
            }
        }
        "escalation" => {
            if let (Some(esc), Some(rule_num)) = (escalation, settings.default_filter_rule_number) {
                match esc
                    .record_rule_violation(
                        client.clone(),
                        guild_id,
                        author_id,
                        &actor_id,
                        rule_num,
                        reason,
                    )
                    .await
                {
                    Ok(Some(msg)) => {
                        return format!("Action: Deleted message + Escalation ({msg})");
                    }
                    Ok(None) => {
                        return format!(
                            "Action: Deleted message + Escalation (rule #{rule_num} recorded)"
                        );
                    }
                    Err(err) => {
                        warn!(guild_id, author_id, error = %err, "escalation trigger failed; falling back to warning");
                    }
                }
            }
            record_filter_warning(
                guild_id, author_id, &actor_id, reason, settings, rules, warnings,
            )
            .await
        }
        _ => {
            // "delete_warn" (default)
            record_filter_warning(
                guild_id, author_id, &actor_id, reason, settings, rules, warnings,
            )
            .await
        }
    }
}

async fn record_filter_warning(
    guild_id: &str,
    author_id: &str,
    actor_id: &str,
    reason: &str,
    settings: &SecuritySettings,
    rules: &Arc<RuleRepo>,
    warnings: Option<&Arc<WarningRepo>>,
) -> String {
    let Some(warnings_repo) = warnings else {
        return "Action: Deleted message (warnings repo unavailable)".to_string();
    };
    let full_reason = if let Some(rn) = settings.default_filter_rule_number {
        resolve_rule_reason_with_repo(Some(rules.as_ref()), guild_id, rn, reason)
            .await
            .unwrap_or_else(|_| reason.to_string())
    } else {
        reason.to_string()
    };
    match warnings_repo
        .add(guild_id, author_id, actor_id, &full_reason)
        .await
    {
        Ok(id) => format!("Action: Deleted message + Warning #{id}"),
        Err(err) => format!("Action: Deleted message (warning failed: {err})"),
    }
}

fn build_panel_components(s: &SecuritySettings) -> Vec<ActionRow> {
    let row1 = ActionRow {
        components: vec![
            Component::Button {
                custom_id: format!("{SECURITY_UI_PREFIX}toggle_honeypot"),
                label: format!("Honeypot: {}", on_off_short(s.honeypot_enabled)),
                style: if s.honeypot_enabled {
                    ButtonStyle::Success
                } else {
                    ButtonStyle::Secondary
                },
                disabled: false,
                url: None,
            },
            Component::Button {
                custom_id: format!("{SECURITY_UI_PREFIX}toggle_link"),
                label: format!("Link Filter: {}", on_off_short(s.link_filter_enabled)),
                style: if s.link_filter_enabled {
                    ButtonStyle::Success
                } else {
                    ButtonStyle::Secondary
                },
                disabled: false,
                url: None,
            },
            Component::Button {
                custom_id: format!("{SECURITY_UI_PREFIX}toggle_file"),
                label: format!("File Filter: {}", on_off_short(s.file_filter_enabled)),
                style: if s.file_filter_enabled {
                    ButtonStyle::Success
                } else {
                    ButtonStyle::Secondary
                },
                disabled: false,
                url: None,
            },
            Component::Button {
                custom_id: format!("{SECURITY_UI_PREFIX}toggle_antiraid"),
                label: format!("Anti-Raid: {}", on_off_short(s.anti_raid_enabled)),
                style: if s.anti_raid_enabled {
                    ButtonStyle::Success
                } else {
                    ButtonStyle::Secondary
                },
                disabled: false,
                url: None,
            },
            Component::Button {
                custom_id: format!("{SECURITY_UI_PREFIX}refresh"),
                label: "Refresh".to_string(),
                style: ButtonStyle::Primary,
                disabled: false,
                url: None,
            },
        ],
    };

    let row2 = ActionRow {
        components: vec![
            Component::Button {
                custom_id: format!("{SECURITY_UI_PREFIX}file_exts_modal"),
                label: "Edit Allowed Exts".to_string(),
                style: ButtonStyle::Primary,
                disabled: false,
                url: None,
            },
            Component::Button {
                custom_id: format!("{SECURITY_UI_PREFIX}file_exts_reset"),
                label: "Reset Default Exts".to_string(),
                style: ButtonStyle::Secondary,
                disabled: false,
                url: None,
            },
            Component::Button {
                custom_id: format!("{SECURITY_UI_PREFIX}toggle_phishing"),
                label: format!("Phishing: {}", on_off_short(s.phishing_block_enabled)),
                style: if s.phishing_block_enabled {
                    ButtonStyle::Success
                } else {
                    ButtonStyle::Secondary
                },
                disabled: false,
                url: None,
            },
            Component::Button {
                custom_id: format!("{SECURITY_UI_PREFIX}toggle_masked"),
                label: format!("Masked: {}", on_off_short(s.masked_link_block_enabled)),
                style: if s.masked_link_block_enabled {
                    ButtonStyle::Success
                } else {
                    ButtonStyle::Secondary
                },
                disabled: false,
                url: None,
            },
            Component::Button {
                custom_id: format!("{SECURITY_UI_PREFIX}toggle_malicious_url"),
                label: format!(
                    "Malicious URLs: {}",
                    on_off_short(s.malicious_url_ext_block_enabled)
                ),
                style: if s.malicious_url_ext_block_enabled {
                    ButtonStyle::Success
                } else {
                    ButtonStyle::Secondary
                },
                disabled: false,
                url: None,
            },
        ],
    };

    let row3 = ActionRow {
        components: vec![Component::Button {
            custom_id: format!("{SECURITY_UI_PREFIX}unlock_lockdown"),
            label: "Unlock Lockdown".to_string(),
            style: if s.lockdown_active {
                ButtonStyle::Danger
            } else {
                ButtonStyle::Secondary
            },
            disabled: !s.lockdown_active,
            url: None,
        }],
    };

    vec![row1, row2, row3]
}

async fn open_file_exts_modal(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    current_exts: &str,
) {
    let resp = InteractionResponse {
        kind: InteractionResponseType::Modal,
        data: Some(InteractionResponseData {
            custom_id: format!("{SECURITY_MODAL_PREFIX}file_exts"),
            title: "Allowed File Extensions".to_string(),
            components: vec![ActionRow {
                components: vec![Component::TextInput {
                    custom_id: "extensions".to_string(),
                    label: "Comma-separated extensions (.png, .jpg)".to_string(),
                    style: TextInputStyle::Paragraph,
                    placeholder: ".png, .jpg, .jpeg, .webp, .gif".to_string(),
                    value: truncate_runes(current_exts, 1000),
                    required: true,
                    min_length: Some(2),
                    max_length: Some(1000),
                }],
            }],
            ..Default::default()
        }),
    };
    let _ = client.interaction_respond(interaction, resp).await;
}

fn filter_action_choices() -> Vec<CommandChoice> {
    vec![
        CommandChoice {
            name: "Delete Only".to_string(),
            value: "delete_only".to_string(),
        },
        CommandChoice {
            name: "Delete + Warn".to_string(),
            value: "delete_warn".to_string(),
        },
        CommandChoice {
            name: "Delete + Timeout".to_string(),
            value: "delete_timeout".to_string(),
        },
        CommandChoice {
            name: "Delete + Quarantine".to_string(),
            value: "delete_quarantine".to_string(),
        },
        CommandChoice {
            name: "Delete + Escalation".to_string(),
            value: "escalation".to_string(),
        },
    ]
}

fn bypass_scope_choices() -> Vec<CommandChoice> {
    vec![
        CommandChoice {
            name: "all (Admin/Owner only)".to_string(),
            value: "all".to_string(),
        },
        CommandChoice {
            name: "file_filter".to_string(),
            value: "file_filter".to_string(),
        },
        CommandChoice {
            name: "link_filter".to_string(),
            value: "link_filter".to_string(),
        },
        CommandChoice {
            name: "honeypot".to_string(),
            value: "honeypot".to_string(),
        },
        CommandChoice {
            name: "anti_raid".to_string(),
            value: "anti_raid".to_string(),
        },
        CommandChoice {
            name: "anti_nuke (Admin/Owner only)".to_string(),
            value: "anti_nuke".to_string(),
        },
        CommandChoice {
            name: "webhook (Admin/Owner only)".to_string(),
            value: "webhook".to_string(),
        },
    ]
}

fn build_bypass_command_def(
    contexts: Option<Vec<crate::bot::InteractionContextType>>,
) -> CommandDef {
    let target_opts = vec![
        CommandOptionDef {
            kind: CommandOptionType::String,
            name: "scope".to_string(),
            description: "Security scope to bypass".to_string(),
            required: true,
            choices: bypass_scope_choices(),
            ..Default::default()
        },
        CommandOptionDef {
            kind: CommandOptionType::User,
            name: "user".to_string(),
            description: "User or bot to exempt".to_string(),
            required: false,
            ..Default::default()
        },
        CommandOptionDef {
            kind: CommandOptionType::Channel,
            name: "channel".to_string(),
            description: "Channel to exempt".to_string(),
            required: false,
            ..Default::default()
        },
        CommandOptionDef {
            kind: CommandOptionType::String,
            name: "role".to_string(),
            description: "Role ID, mention, or name to exempt".to_string(),
            required: false,
            ..Default::default()
        },
    ];

    CommandDef {
        name: "bypass".to_string(),
        description: "Manage security bypass/whitelist exemptions for roles, channels, and users"
            .to_string(),
        default_member_permissions: Some(Permissions::ADMINISTRATOR),
        dm_permission: Some(false),
        contexts,
        options: vec![
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "add".to_string(),
                description: "Add a role, channel, or user/bot to the security bypass list"
                    .to_string(),
                options: target_opts.clone(),
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "remove".to_string(),
                description: "Remove a role, channel, or user/bot from the security bypass list"
                    .to_string(),
                options: target_opts,
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "list".to_string(),
                description: "List configured security bypass entries".to_string(),
                options: vec![CommandOptionDef {
                    kind: CommandOptionType::String,
                    name: "scope".to_string(),
                    description: "Optional scope filter".to_string(),
                    required: false,
                    choices: bypass_scope_choices(),
                    ..Default::default()
                }],
                ..Default::default()
            },
        ],
    }
}

fn build_security_command_def(
    contexts: Option<Vec<crate::bot::InteractionContextType>>,
) -> CommandDef {
    CommandDef {
        name: "security".to_string(),
        description: "Configure server security filters, honeypot, and anti-raid protection"
            .to_string(),
        default_member_permissions: Some(Permissions::MANAGE_GUILD),
        dm_permission: Some(false),
        contexts,
        options: vec![
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "panel".to_string(),
                description: "Open the interactive security control panel".to_string(),
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "status".to_string(),
                description: "View current server security configuration".to_string(),
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "log-channel".to_string(),
                description: "Set or clear the dedicated security log channel".to_string(),
                options: vec![CommandOptionDef {
                    kind: CommandOptionType::Channel,
                    name: "channel".to_string(),
                    description: "Security log channel (omit to clear)".to_string(),
                    channel_types: vec![ChannelType::GuildText],
                    required: false,
                    ..Default::default()
                }],
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommandGroup,
                name: "honeypot".to_string(),
                description: "Configure the honeypot trap channel".to_string(),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::SubCommand,
                        name: "enable".to_string(),
                        description: "Enable honeypot (auto-creates #honeypot if omitted)"
                            .to_string(),
                        options: vec![
                            CommandOptionDef {
                                kind: CommandOptionType::String,
                                name: "action".to_string(),
                                description: "Action on trigger".to_string(),
                                required: false,
                                choices: vec![
                                    CommandChoice {
                                        name: "Quarantine".to_string(),
                                        value: "quarantine".to_string(),
                                    },
                                    CommandChoice {
                                        name: "Kick".to_string(),
                                        value: "kick".to_string(),
                                    },
                                    CommandChoice {
                                        name: "Rule Ban".to_string(),
                                        value: "rule_ban".to_string(),
                                    },
                                ],
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::Channel,
                                name: "channel".to_string(),
                                description: "Existing channel to use as honeypot".to_string(),
                                channel_types: vec![ChannelType::GuildText],
                                required: false,
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::Integer,
                                name: "rule_number".to_string(),
                                description: "Server rule number (required for rule_ban)"
                                    .to_string(),
                                min_value: Some(1),
                                required: false,
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::Integer,
                                name: "delete_days".to_string(),
                                description: "Message delete days for rule_ban (0-7)".to_string(),
                                min_value: Some(0),
                                max_value: Some(7),
                                required: false,
                                ..Default::default()
                            },
                        ],
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::SubCommand,
                        name: "disable".to_string(),
                        description: "Disable honeypot trap".to_string(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommandGroup,
                name: "link-filter".to_string(),
                description: "Configure phishing, masked link, and malicious URL filtering"
                    .to_string(),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::SubCommand,
                        name: "config".to_string(),
                        description: "Configure link filter toggles and action".to_string(),
                        options: vec![
                            CommandOptionDef {
                                kind: CommandOptionType::Boolean,
                                name: "enabled".to_string(),
                                description: "Enable or disable link filter".to_string(),
                                required: false,
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::Boolean,
                                name: "phishing".to_string(),
                                description: "Block phishing, typosquatting, and homographs"
                                    .to_string(),
                                required: false,
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::Boolean,
                                name: "masked_links".to_string(),
                                description: "Block mismatched [text](url) masked links"
                                    .to_string(),
                                required: false,
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::Boolean,
                                name: "malicious_urls".to_string(),
                                description: "Block malicious executable/double-ext URLs"
                                    .to_string(),
                                required: false,
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::String,
                                name: "action".to_string(),
                                description: "Action on violation".to_string(),
                                choices: filter_action_choices(),
                                required: false,
                                ..Default::default()
                            },
                        ],
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::SubCommand,
                        name: "block-domain".to_string(),
                        description: "Add or remove a domain from the custom blocklist".to_string(),
                        options: vec![
                            CommandOptionDef {
                                kind: CommandOptionType::String,
                                name: "domain".to_string(),
                                description: "Domain name (e.g. evil.com)".to_string(),
                                required: true,
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::Boolean,
                                name: "remove".to_string(),
                                description: "Set true to remove instead of add".to_string(),
                                required: false,
                                ..Default::default()
                            },
                        ],
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::SubCommand,
                        name: "allow-domain".to_string(),
                        description: "Add or remove a domain from the custom allowlist".to_string(),
                        options: vec![
                            CommandOptionDef {
                                kind: CommandOptionType::String,
                                name: "domain".to_string(),
                                description: "Domain name (e.g. trusted.com)".to_string(),
                                required: true,
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::Boolean,
                                name: "remove".to_string(),
                                description: "Set true to remove instead of add".to_string(),
                                required: false,
                                ..Default::default()
                            },
                        ],
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommandGroup,
                name: "file-filter".to_string(),
                description: "Configure attachment file extension allowlist".to_string(),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::SubCommand,
                        name: "toggle".to_string(),
                        description: "Enable or disable file extension allowlist filter"
                            .to_string(),
                        options: vec![
                            CommandOptionDef {
                                kind: CommandOptionType::Boolean,
                                name: "enabled".to_string(),
                                description: "Enable or disable file filter".to_string(),
                                required: true,
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::String,
                                name: "action".to_string(),
                                description: "Action on violation".to_string(),
                                choices: filter_action_choices(),
                                required: false,
                                ..Default::default()
                            },
                        ],
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::SubCommand,
                        name: "allow-ext".to_string(),
                        description: "Allow one or more file extensions (e.g. .pdf)".to_string(),
                        options: vec![CommandOptionDef {
                            kind: CommandOptionType::String,
                            name: "extension".to_string(),
                            description: "Extension(s) to allow (e.g. .pdf or .png, .jpg)"
                                .to_string(),
                            required: true,
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::SubCommand,
                        name: "remove-ext".to_string(),
                        description: "Remove a file extension from the allowlist".to_string(),
                        options: vec![CommandOptionDef {
                            kind: CommandOptionType::String,
                            name: "extension".to_string(),
                            description: "Extension to remove (e.g. .gif)".to_string(),
                            required: true,
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::SubCommand,
                        name: "list".to_string(),
                        description: "List allowed file extensions".to_string(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommandGroup,
                name: "antiraid".to_string(),
                description: "Configure anti-raid join & account-age protection (Admin/Owner)"
                    .to_string(),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::SubCommand,
                        name: "config".to_string(),
                        description: "Configure anti-raid thresholds and response action"
                            .to_string(),
                        options: vec![
                            CommandOptionDef {
                                kind: CommandOptionType::Boolean,
                                name: "enabled".to_string(),
                                description: "Enable or disable anti-raid".to_string(),
                                required: false,
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::Integer,
                                name: "min_account_age_days".to_string(),
                                description: "Minimum account age in days (0 disables age check)"
                                    .to_string(),
                                min_value: Some(0),
                                required: false,
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::Integer,
                                name: "join_rate_limit".to_string(),
                                description: "Max joins per window before triggering".to_string(),
                                min_value: Some(1),
                                required: false,
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::Integer,
                                name: "join_rate_window_secs".to_string(),
                                description: "Sliding window duration in seconds".to_string(),
                                min_value: Some(1),
                                required: false,
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::String,
                                name: "action".to_string(),
                                description: "Response action on raid trigger".to_string(),
                                choices: vec![
                                    CommandChoice {
                                        name: "Quarantine".to_string(),
                                        value: "quarantine".to_string(),
                                    },
                                    CommandChoice {
                                        name: "Timeout".to_string(),
                                        value: "timeout".to_string(),
                                    },
                                    CommandChoice {
                                        name: "Kick".to_string(),
                                        value: "kick".to_string(),
                                    },
                                    CommandChoice {
                                        name: "Lockdown".to_string(),
                                        value: "lockdown".to_string(),
                                    },
                                ],
                                required: false,
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::Integer,
                                name: "timeout_secs".to_string(),
                                description: "Timeout duration in seconds when action=timeout"
                                    .to_string(),
                                min_value: Some(60),
                                max_value: Some(28 * 86_400),
                                required: false,
                                ..Default::default()
                            },
                        ],
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::SubCommand,
                        name: "unlock".to_string(),
                        description: "Lift anti-raid lockdown and restore saved channel states"
                            .to_string(),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
        ],
    }
}

async fn has_security_perm(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    actor_id: &str,
    required_perm: u64,
) -> bool {
    check_interaction_member_or_client_perm(client, interaction, actor_id, required_perm).await
}

fn extract_subcommand(options: &[CommandOption]) -> Option<(Option<&str>, &str, &[CommandOption])> {
    for opt in options {
        match &opt.value {
            CommandOptionValue::SubCommandGroup(sub_opts) => {
                for sub in sub_opts {
                    if let CommandOptionValue::SubCommand(inner_opts) = &sub.value {
                        return Some((
                            Some(opt.name.as_str()),
                            sub.name.as_str(),
                            inner_opts.as_slice(),
                        ));
                    }
                }
            }
            CommandOptionValue::SubCommand(inner_opts) => {
                return Some((None, opt.name.as_str(), inner_opts.as_slice()));
            }
            _ => {}
        }
    }
    None
}

fn is_valid_filter_action(action: &str) -> bool {
    matches!(
        action,
        "delete_only" | "delete_warn" | "delete_timeout" | "delete_quarantine" | "escalation"
    )
}

fn on_off(b: bool) -> &'static str {
    if b {
        "🟢 ON"
    } else {
        "⚪ OFF"
    }
}

fn on_off_short(b: bool) -> &'static str {
    if b {
        "ON"
    } else {
        "OFF"
    }
}

fn get_str_opt<'a>(opts: &'a [CommandOption], name: &str) -> Option<&'a str> {
    opts.iter()
        .find(|o| o.name == name)
        .and_then(|o| match &o.value {
            CommandOptionValue::String(v) => Some(v.as_str()),
            _ => None,
        })
}

fn get_int_opt(opts: &[CommandOption], name: &str) -> Option<i64> {
    opts.iter()
        .find(|o| o.name == name)
        .and_then(|o| match o.value {
            CommandOptionValue::Integer(v) => Some(v),
            _ => None,
        })
}

fn get_bool_opt(opts: &[CommandOption], name: &str) -> Option<bool> {
    opts.iter()
        .find(|o| o.name == name)
        .and_then(|o| match o.value {
            CommandOptionValue::Boolean(v) => Some(v),
            _ => None,
        })
}

fn get_channel_opt<'a>(opts: &'a [CommandOption], name: &str) -> Option<&'a str> {
    opts.iter()
        .find(|o| o.name == name)
        .and_then(|o| match &o.value {
            CommandOptionValue::Channel(v) => Some(v.as_str()),
            _ => None,
        })
}

fn modal_field_values(rows: &[Vec<crate::bot::types::ModalInputValue>]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for row in rows {
        for item in row {
            out.insert(item.custom_id.clone(), item.value.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::AttachmentInfo;
    use crate::store::{BypassScope, BypassTargetKind, SqliteDb};

    fn link_settings() -> SecuritySettings {
        let mut s = SecuritySettings::default_for("g1");
        s.link_filter_enabled = true;
        s
    }

    #[test]
    fn link_filter_blocks_fake_nitro_steam_and_typosquats() {
        let s = link_settings();

        for evil in [
            "Claim free nitro at https://discord-nitro.com/gift",
            "Get gift https://dlscord.gift/abc",
            "Free nitro https://free-discord-nitro.xyz/claim",
            "Steam trade https://steamcommunlty.com/tradeoffer",
            "Steam ru https://steamcommunity.ru/id/123",
            "Typo https://discrod.com/login",
            "Typo alt TLD https://dlscord.xyz/gift",
            "Typo github https://githbu.com/login",
            "Typo paypal https://paypai.com/signin",
            "Subdomain trap https://discord.com.evil.com/login",
            "Userinfo trap https://discord.com@evil.com/login",
        ] {
            let res = check_content_links(evil, &s);
            assert!(res.blocked, "expected blocked for: {evil}");
        }

        for safe in [
            "Official https://discord.com/nitro",
            "Invite https://discord.gg/rust",
            "CDN https://cdn.discordapp.com/attachments/1/2/photo.png",
            "Steam https://store.steampowered.com/app/440",
            "Normal https://doc.rust-lang.org/book/",
        ] {
            let res = check_content_links(safe, &s);
            assert!(!res.blocked, "expected allowed for: {safe}, got {res:?}");
        }
    }

    #[test]
    fn link_filter_handles_punycode_homographs_and_zero_width() {
        let s = link_settings();

        let puny = check_content_links("https://xn--discrd-9za.com/nitro", &s);
        assert!(puny.blocked);
        assert_eq!(puny.category, LinkViolationKind::PunycodeOrHomograph);

        // Cyrillic 'і' (U+0456) mixed script
        let homo = check_content_links("https://d\u{0456}scord.com/login", &s);
        assert!(homo.blocked);
        assert_eq!(homo.category, LinkViolationKind::PunycodeOrHomograph);

        // Zero-width space obfuscation
        let zw = check_content_links("https://dis\u{200B}cord-nitro.com/claim", &s);
        assert!(zw.blocked);

        let zw_masked = check_content_links("[dis\u{200D}cord.com](<https://evil.com>)", &s);
        assert!(zw_masked.blocked);
        assert_eq!(zw_masked.category, LinkViolationKind::MaskedLinkMismatch);
    }

    #[test]
    fn link_filter_masked_links_and_multipart_tlds() {
        let s = link_settings();

        let mismatch = check_content_links("[discord.com](<https://evil.com/auth>)", &s);
        assert!(mismatch.blocked);
        assert_eq!(mismatch.category, LinkViolationKind::MaskedLinkMismatch);

        let multipart_mismatch = check_content_links("[a.co.uk](https://b.co.uk/login)", &s);
        assert!(multipart_mismatch.blocked);
        assert_eq!(
            multipart_mismatch.category,
            LinkViolationKind::MaskedLinkMismatch
        );

        let multipart_tr = check_content_links("[bank.com.tr](https://evil.com.tr/login)", &s);
        assert!(multipart_tr.blocked);

        let same_multipart = check_content_links("[sub.a.co.uk](https://a.co.uk/home)", &s);
        assert!(!same_multipart.blocked);

        let benign_label = check_content_links("[click here](https://github.com/rust-lang)", &s);
        assert!(!benign_label.blocked);

        let benign_file_label =
            check_content_links("[screenshot.png](https://cdn.discordapp.com/1/2/a.png)", &s);
        assert!(!benign_file_label.blocked);
    }

    #[test]
    fn link_filter_malicious_url_extensions_and_custom_lists() {
        let mut s = link_settings();
        s.custom_blocked_domains = vec!["bad-domain.org".to_string()];
        s.custom_allowed_domains = vec!["partner-nitro-helper.example".to_string()];

        for bad_url in [
            "https://example.com/files/payload.exe",
            "https://example.com/files/archive.7z.exe",
            "https://example.com/files/screen.scr?dl=1",
            "https://example.com/files/script.bat",
            "https://example.com/files/pic.exe.png",
            "https://example.com/files/doc.png.exe",
        ] {
            let res = check_content_links(bad_url, &s);
            assert!(res.blocked, "expected blocked URL ext: {bad_url}");
            assert_eq!(res.category, LinkViolationKind::MaliciousUrlExtension);
        }

        let blocked = check_content_links("Visit https://sub.bad-domain.org/test", &s);
        assert!(blocked.blocked);
        assert_eq!(blocked.category, LinkViolationKind::CustomBlocked);

        let allowed = check_content_links("See https://partner-nitro-helper.example/free-gift", &s);
        assert!(!allowed.blocked);
    }

    #[test]
    fn damerau_levenshtein_and_registrable_domain_accuracy() {
        assert_eq!(damerau_levenshtein("discord.com", "discrod.com"), 1);
        assert_eq!(damerau_levenshtein("discord.com", "dlscord.com"), 1);
        assert_eq!(damerau_levenshtein("discord.com", "discorcl.com"), 2);
        assert_eq!(registrable_domain("a.co.uk"), "a.co.uk");
        assert_eq!(registrable_domain("sub.a.co.uk"), "a.co.uk");
        assert_eq!(registrable_domain("discord.com.evil.com"), "evil.com");
    }

    #[test]
    fn file_filter_extension_validation_and_double_extensions() {
        let defaults: Vec<String> = DEFAULT_ALLOWED_EXTENSIONS
            .iter()
            .map(|s| (*s).to_string())
            .collect();

        assert!(check_filename("photo.png", &defaults).is_ok());
        assert!(check_filename("photo.JPG", &defaults).is_ok());
        assert!(check_filename("my.vacation.photo.webp", &defaults).is_ok());
        assert!(check_filename("anim.gif", &defaults).is_ok());

        assert!(check_filename("README", &defaults).is_err());
        assert!(check_filename("malware.exe", &defaults).is_err());
        assert!(check_filename("archive.zip", &defaults).is_err());
        assert!(check_filename("notes.txt", &defaults).is_err());
        assert!(check_filename("payload.exe.png", &defaults).is_err());
        assert!(check_filename("photo.png.exe", &defaults).is_err());
        assert!(check_filename("invoice.scr.jpg", &defaults).is_err());
        assert!(check_filename("setup.bat.webp", &defaults).is_err());

        let atts = vec![AttachmentInfo {
            id: "1".to_string(),
            filename: "payload.exe.png".to_string(),
            url: "https://cdn.discordapp.com/payload.exe.png".to_string(),
            content_type: None,
            size: 100,
        }];
        assert!(check_attachments(&atts, &defaults).is_err());

        assert_eq!(normalize_extension("pdf").unwrap(), ".pdf");
        assert_eq!(normalize_extension(" .PNG ").unwrap(), ".png");
        assert!(normalize_extension("").is_err());
        assert!(normalize_extension("   ").is_err());
        assert!(normalize_extension(".p ng").is_err());
        assert!(normalize_extension("../exe").is_err());
        assert!(normalize_extension("a/b").is_err());
        assert!(normalize_extension("a\\b").is_err());
        assert!(normalize_extension(".exe.png").is_err());

        assert_eq!(
            parse_extension_list("png, .JPG, png, .webp").unwrap(),
            vec![".png", ".jpg", ".webp"]
        );
    }

    #[tokio::test]
    async fn bypass_service_add_list_remove_and_scopes() {
        let db = SqliteDb::open(":memory:").unwrap();
        db.migrate().unwrap();
        let repo = Arc::new(SecurityRepo::new(db));
        let svc = BypassService::new(repo);

        let role_id = "300000000000000001";
        let bot_id = "100000000000000009";

        assert!(svc
            .add_entry(
                "g1",
                BypassTargetKind::Role,
                "not-a-snowflake",
                BypassScope::LinkFilter,
                "admin-1"
            )
            .await
            .is_err());

        svc.add_entry(
            "g1",
            BypassTargetKind::Role,
            &format!("<@&{role_id}>"),
            BypassScope::LinkFilter,
            "admin-1",
        )
        .await
        .unwrap();
        svc.add_entry(
            "g1",
            BypassTargetKind::User,
            &format!("<@!{bot_id}>"),
            BypassScope::All,
            "admin-1",
        )
        .await
        .unwrap();

        assert!(svc
            .is_bypassed(
                "g1",
                "ch-1",
                "u-1",
                &[role_id.to_string()],
                BypassScope::LinkFilter
            )
            .await
            .unwrap());
        assert!(!svc
            .is_bypassed(
                "g1",
                "ch-1",
                "u-1",
                &[role_id.to_string()],
                BypassScope::FileFilter
            )
            .await
            .unwrap());
        assert!(svc
            .is_bypassed("g1", "ch-1", bot_id, &[], BypassScope::Honeypot)
            .await
            .unwrap());

        assert_eq!(svc.list_entries("g1", None).await.unwrap().len(), 2);
        assert!(svc
            .remove_entry(
                "g1",
                BypassTargetKind::Role,
                role_id,
                BypassScope::LinkFilter
            )
            .await
            .unwrap());
        assert_eq!(svc.list_entries("g1", None).await.unwrap().len(), 1);
    }

    #[test]
    fn extract_subcommand_handles_top_level_and_groups() {
        let top = vec![CommandOption {
            name: "panel".to_string(),
            value: CommandOptionValue::SubCommand(vec![]),
        }];
        let (grp, sub, opts) = extract_subcommand(&top).unwrap();
        assert_eq!(grp, None);
        assert_eq!(sub, "panel");
        assert!(opts.is_empty());

        let grouped = vec![CommandOption {
            name: "file-filter".to_string(),
            value: CommandOptionValue::SubCommandGroup(vec![CommandOption {
                name: "allow-ext".to_string(),
                value: CommandOptionValue::SubCommand(vec![CommandOption {
                    name: "extension".to_string(),
                    value: CommandOptionValue::String(".pdf".to_string()),
                }]),
            }]),
        }];
        let (grp2, sub2, opts2) = extract_subcommand(&grouped).unwrap();
        assert_eq!(grp2, Some("file-filter"));
        assert_eq!(sub2, "allow-ext");
        assert_eq!(get_str_opt(opts2, "extension"), Some(".pdf"));
    }

    #[test]
    fn antiraid_sliding_window_evicts_expired_joins() {
        use chrono::TimeZone;
        let db = SqliteDb::open(":memory:").unwrap();
        db.migrate().unwrap();
        let repo = Arc::new(SecurityRepo::new(db));
        let queue = Arc::new(crate::bot::ApiQueue::for_tests());
        let base = Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap();
        let svc = AntiRaidService::with_clock(repo, queue, None, None, Arc::new(move || base));
        let win = Duration::seconds(60);
        assert_eq!(svc.record_join_and_count("g1", base, win), 1);
        assert_eq!(
            svc.record_join_and_count("g1", base + Duration::seconds(30), win),
            2
        );
        assert_eq!(
            svc.record_join_and_count("g1", base + Duration::seconds(59), win),
            3
        );
        // At +61s, the t=0 entry is evicted; t=30s and t=59s remain + new entry = 3.
        assert_eq!(
            svc.record_join_and_count("g1", base + Duration::seconds(61), win),
            3
        );
        // At +130s, all earlier entries are evicted; only new entry remains = 1.
        assert_eq!(
            svc.record_join_and_count("g1", base + Duration::seconds(130), win),
            1
        );
    }

    #[test]
    fn gate2_regressions_empty_allowlist_control_chars_percent_dots_and_nested_links() {
        let mut s = SecuritySettings::default_for("g1");
        s.allowed_extensions.clear();
        assert!(effective_allowed_extensions(&s).is_empty());
        assert!(check_filename("photo.png", &effective_allowed_extensions(&s)).is_err());

        let defaults: Vec<String> = DEFAULT_ALLOWED_EXTENSIONS
            .iter()
            .map(|x| (*x).to_string())
            .collect();
        for bad in [
            "evil.exe\0.png",
            "evil.exe\t.png",
            "evil.exe\u{200b}.png",
            "evil.exe\u{202e}gnp.png",
        ] {
            assert!(
                check_filename(bad, &defaults).is_err(),
                "expected {bad:?} rejected"
            );
        }

        let ls = link_settings();
        for bad_url in [
            "https://cdn.example.org/payload%2E7z%2Eexe",
            "https://cdn.example.org/dropper%2Eexe",
            "[[discord.com](https://evil.com/login)]",
            "[prefix [discord.com](https://evil.com/login)]",
            "[outer [discord.com](https://evil.com/login)](https://google.com)",
        ] {
            assert!(
                check_content_links(bad_url, &ls).blocked,
                "expected {bad_url} blocked"
            );
        }
    }

    #[test]
    fn pure_non_ascii_homograph_skeleton_checks_phishing_brands_and_extras() {
        let s = link_settings();
        // Pure Cyrillic label (`ԁіѕсогԁ` -> `discord`) with non-protected TLD `.xyz` (not mixed-script)
        let cyrillic_brand =
            "https://\u{0501}\u{0456}\u{0455}\u{0441}\u{043E}\u{0433}\u{0501}.xyz/gift";
        let out_brand = check_content_links(cyrillic_brand, &s);
        assert!(
            out_brand.blocked,
            "expected pure-Cyrillic brand homograph blocked: {out_brand:?}"
        );

        // Pure Cyrillic label matching known phishing pattern (`ԁіѕсогԁ` + `-nitro.com` -> wait: `-` and `nitro` are ASCII in same label so mixed-script;
        // use two separate labels: pure Cyrillic label `ԁіѕсогԁ` + `.соm` (`\u{0441}\u{043E}\u{043C}` = `com`?) -> wait `м`->`m`, `о`->`o`, `с`->`c`, so `ԁіѕсогԁ.соm` is pure Cyrillic!)
        let cyrillic_domain = "https://\u{0501}\u{0456}\u{0455}\u{0441}\u{043E}\u{0433}\u{0501}.\u{0441}\u{043E}\u{043C}/claim";
        let out_dom = check_content_links(cyrillic_domain, &s);
        assert!(
            out_dom.blocked,
            "expected pure-Cyrillic discord.com homograph blocked"
        );

        // Extra phishing domain, extra protected brand, and extra dangerous extension via config
        let out_extra_phish = link_filter::check_content_links_with_config(
            "https://custom-scam.example/login",
            &s,
            &["custom-scam.example".to_string()],
            &[],
            &[],
        );
        assert!(out_extra_phish.blocked);

        let out_extra_brand = link_filter::check_content_links_with_config(
            "https://mycorp-secure.xyz/auth",
            &s,
            &[],
            &["mycorp".to_string()],
            &[],
        );
        assert!(!out_extra_brand.blocked);
        let out_extra_brand_exact = link_filter::check_content_links_with_config(
            "https://mycorpp.xyz/auth",
            &s,
            &[],
            &["mycorp".to_string()],
            &[],
        );
        assert!(out_extra_brand_exact.blocked);

        let out_extra_ext = link_filter::check_content_links_with_config(
            "https://cdn.example.org/payload.custombin",
            &s,
            &[],
            &[],
            &["custombin".to_string()],
        );
        assert!(out_extra_ext.blocked);
    }
}
