use std::sync::Arc;

use tracing::error;

use crate::bot::client::DiscordClient;
use crate::bot::embed::apply_guild_theme;
use crate::bot::router::{has_permission, reply_ephemeral};
use crate::bot::types::{
    ActionRow, ButtonStyle, ChannelType, Component, Embed, EmbedField, Interaction,
    InteractionResponse, InteractionResponseData, InteractionResponseType, Permissions,
    SelectMenuKind, SelectOption, EPHEMERAL_FLAG,
};
use crate::i18n::{pick, Locale};
use crate::store::{
    all_categories, category_label, event_label, events_for_category, GuildSettings, LogCategory,
    LogEventType, LogSettings, RoutingMode,
};

use super::service::{
    category_effective_enabled, format_mode_label_localized, sanitize_embed_bounds,
    truncate_summary, SetupService,
};
use super::settings_panel::SETTINGS_UI_PREFIX;

pub const SETTINGS_LOG_PREFIX: &str = "settings_log:";

impl SetupService {
    pub(crate) async fn open_log_panel(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: &Interaction,
        resp_type: InteractionResponseType,
    ) {
        let locale = Locale::from_interaction(interaction);
        let Some(logs) = &self.logs else {
            reply_ephemeral(
                client.as_ref(),
                interaction,
                pick(
                    locale,
                    "Event logging is not configured.",
                    "Olay kayıt sistemi yapılandırılmamış.",
                    "Ereignisprotokollierung ist nicht eingerichtet.",
                ),
            )
            .await;
            return;
        };

        let cat = LogCategory::Moderation;
        let ev = first_event_for_category(cat);

        let Ok(settings) = logs.get(&interaction.guild_id).await else {
            reply_ephemeral(
                client.as_ref(),
                interaction,
                pick(
                    locale,
                    "Failed to load logging settings.",
                    "Kayıt ayarları yüklenemedi.",
                    "Protokolleinstellungen konnten nicht geladen werden.",
                ),
            )
            .await;
            return;
        };
        let guild_cfg = self
            .load_guild_settings_best_effort(&interaction.guild_id)
            .await;

        let (embed, components) = build_log_panel(
            client.as_ref(),
            &interaction.guild_id,
            &settings,
            &guild_cfg,
            cat,
            ev,
            self.default_embed_color,
            locale,
        );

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
                error = %err,
                "failed to send logging panel response"
            );
        }
    }

    /// Handles interactive component callbacks prefixed with "settings_log:".
    pub async fn handle_log_component(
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
                    "You do not have permission to manage logging settings.",
                    "Kayıt ayarlarını yönetme yetkiniz yok.",
                    "Du hast keine Berechtigung, Protokolleinstellungen zu verwalten.",
                ),
            )
            .await;
            return;
        }
        let Some(logs) = &self.logs else {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Event logging is not configured.",
                    "Olay kayıt sistemi yapılandırılmamış.",
                    "Ereignisprotokollierung ist nicht eingerichtet.",
                ),
            )
            .await;
            return;
        };
        let Some(data) = interaction.message_component_data() else {
            return;
        };

        let trimmed = data
            .custom_id
            .strip_prefix(SETTINGS_LOG_PREFIX)
            .unwrap_or(&data.custom_id);
        let parts: Vec<&str> = trimmed.split(':').collect();
        let action = parts.first().copied().unwrap_or("");

        let mut cat = parse_category(parts.get(1).copied().unwrap_or(""));
        let mut ev = parse_event_for_category(cat, parts.get(2).copied().unwrap_or(""));

        match action {
            "cat" => {
                if let Some(raw) = data.values.first() {
                    let cand_str = raw.trim().to_lowercase();
                    if let Some(cand) = LogCategory::from_str_opt(&cand_str) {
                        cat = cand;
                    }
                }
                ev = first_event_for_category(cat);
            }
            "ev" => {
                if let Some(raw) = data.values.first() {
                    let cand_str = raw.trim().to_lowercase();
                    if let Some(cand) = LogEventType::from_str_opt(&cand_str) {
                        if cand.category() == cat {
                            ev = cand;
                        }
                    }
                }
            }
            "ch" => {
                if let Some(ch_id) = data
                    .values
                    .first()
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty())
                {
                    let Ok(settings) = logs.get(&interaction.guild_id).await else {
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            pick(
                                locale,
                                "Failed to load logging settings.",
                                "Kayıt ayarları yüklenemedi.",
                                "Protokolleinstellungen konnten nicht geladen werden.",
                            ),
                        )
                        .await;
                        return;
                    };
                    match settings.routing_mode {
                        RoutingMode::PerEvent => {
                            if logs
                                .set_event_channel(&interaction.guild_id, ev, ch_id)
                                .await
                                .is_err()
                            {
                                reply_ephemeral(
                                    client.as_ref(),
                                    &interaction,
                                    pick(
                                        locale,
                                        "Failed to update event log channel.",
                                        "Olay kayıt kanalı güncellenemedi.",
                                        "Ereignis-Protokollkanal konnte nicht aktualisiert werden.",
                                    ),
                                )
                                .await;
                                return;
                            }
                        }
                        RoutingMode::PerCategory => {
                            if logs
                                .set_category_channel(&interaction.guild_id, cat, ch_id)
                                .await
                                .is_err()
                            {
                                reply_ephemeral(
                                    client.as_ref(),
                                    &interaction,
                                    pick(
                                        locale,
                                        "Failed to update category log channel.",
                                        "Kategori kayıt kanalı güncellenemedi.",
                                        "Kategorie-Protokollkanal konnte nicht aktualisiert werden.",
                                    ),
                                )
                                .await;
                                return;
                            }
                        }
                        RoutingMode::Single => {
                            if logs
                                .set_single_channel(&interaction.guild_id, ch_id)
                                .await
                                .is_err()
                            {
                                reply_ephemeral(
                                    client.as_ref(),
                                    &interaction,
                                    pick(
                                        locale,
                                        "Failed to update single log channel.",
                                        "Tekil kayıt kanalı güncellenemedi.",
                                        "Einzelner Protokollkanal konnte nicht aktualisiert werden.",
                                    ),
                                )
                                .await;
                                return;
                            }
                        }
                    }
                }
            }
            "cat_toggle" => {
                let Ok(settings) = logs.get(&interaction.guild_id).await else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Failed to load logging settings.",
                            "Kayıt ayarları yüklenemedi.",
                            "Protokolleinstellungen konnten nicht geladen werden.",
                        ),
                    )
                    .await;
                    return;
                };
                let next = !category_effective_enabled(&settings, cat);
                if logs
                    .set_category_enabled(&interaction.guild_id, cat, next)
                    .await
                    .is_err()
                {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Failed to toggle category logging.",
                            "Kategori kaydı değiştirilemedi.",
                            "Kategorie-Protokollierung konnte nicht umgeschaltet werden.",
                        ),
                    )
                    .await;
                    return;
                }
            }
            "ev_toggle" => {
                let Ok(settings) = logs.get(&interaction.guild_id).await else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Failed to load logging settings.",
                            "Kayıt ayarları yüklenemedi.",
                            "Protokolleinstellungen konnten nicht geladen werden.",
                        ),
                    )
                    .await;
                    return;
                };
                let next = !settings.is_event_enabled(ev);
                if logs
                    .set_event_enabled(&interaction.guild_id, ev, next)
                    .await
                    .is_err()
                {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Failed to toggle event logging.",
                            "Olay kaydı değiştirilemedi.",
                            "Ereignis-Protokollierung konnte nicht umgeschaltet werden.",
                        ),
                    )
                    .await;
                    return;
                }
            }
            "mode" => {
                let Ok(settings) = logs.get(&interaction.guild_id).await else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Failed to load logging settings.",
                            "Kayıt ayarları yüklenemedi.",
                            "Protokolleinstellungen konnten nicht geladen werden.",
                        ),
                    )
                    .await;
                    return;
                };
                let next_mode = match settings.routing_mode {
                    RoutingMode::Single => RoutingMode::PerCategory,
                    RoutingMode::PerCategory => RoutingMode::PerEvent,
                    RoutingMode::PerEvent => RoutingMode::Single,
                };
                if logs
                    .set_routing_mode(&interaction.guild_id, next_mode)
                    .await
                    .is_err()
                {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Failed to switch routing mode.",
                            "Yönlendirme modu değiştirilemedi.",
                            "Routing-Modus konnte nicht gewechselt werden.",
                        ),
                    )
                    .await;
                    return;
                }
            }
            "cat_fmt" => {
                let Ok(settings) = logs.get(&interaction.guild_id).await else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Failed to load logging settings.",
                            "Kayıt ayarları yüklenemedi.",
                            "Protokolleinstellungen konnten nicht geladen werden.",
                        ),
                    )
                    .await;
                    return;
                };
                let next = match settings.categories.get(&cat).and_then(|c| c.embed_override) {
                    Some(cur) => !cur,
                    None => !settings.global_embed,
                };
                if logs
                    .set_category_embed(&interaction.guild_id, cat, Some(next))
                    .await
                    .is_err()
                {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Failed to toggle category format.",
                            "Kategori biçimi değiştirilemedi.",
                            "Kategorie-Format konnte nicht umgeschaltet werden.",
                        ),
                    )
                    .await;
                    return;
                }
            }
            "global_fmt" => {
                let Ok(settings) = logs.get(&interaction.guild_id).await else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Failed to load logging settings.",
                            "Kayıt ayarları yüklenemedi.",
                            "Protokolleinstellungen konnten nicht geladen werden.",
                        ),
                    )
                    .await;
                    return;
                };
                if logs
                    .set_global_embed(&interaction.guild_id, !settings.global_embed)
                    .await
                    .is_err()
                {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Failed to toggle global format.",
                            "Genel biçim değiştirilemedi.",
                            "Globales Format konnte nicht umgeschaltet werden.",
                        ),
                    )
                    .await;
                    return;
                }
            }
            "ev_fmt" => {
                let Ok(settings) = logs.get(&interaction.guild_id).await else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Failed to load logging settings.",
                            "Kayıt ayarları yüklenemedi.",
                            "Protokolleinstellungen konnten nicht geladen werden.",
                        ),
                    )
                    .await;
                    return;
                };
                let next = !settings.use_embed(ev);
                if logs
                    .set_event_embed(&interaction.guild_id, ev, Some(next))
                    .await
                    .is_err()
                {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Failed to toggle event format.",
                            "Olay biçimi değiştirilemedi.",
                            "Ereignis-Format konnte nicht umgeschaltet werden.",
                        ),
                    )
                    .await;
                    return;
                }
            }
            "clear_ch" => {
                let Ok(settings) = logs.get(&interaction.guild_id).await else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Failed to load logging settings.",
                            "Kayıt ayarları yüklenemedi.",
                            "Protokolleinstellungen konnten nicht geladen werden.",
                        ),
                    )
                    .await;
                    return;
                };
                match settings.routing_mode {
                    RoutingMode::PerEvent => {
                        if logs
                            .set_event_channel(&interaction.guild_id, ev, "")
                            .await
                            .is_err()
                        {
                            reply_ephemeral(
                                client.as_ref(),
                                &interaction,
                                pick(
                                    locale,
                                    "Failed to clear event log channel.",
                                    "Olay kayıt kanalı temizlenemedi.",
                                    "Ereignis-Protokollkanal konnte nicht geleert werden.",
                                ),
                            )
                            .await;
                            return;
                        }
                    }
                    RoutingMode::PerCategory => {
                        if logs
                            .set_category_channel(&interaction.guild_id, cat, "")
                            .await
                            .is_err()
                        {
                            reply_ephemeral(
                                client.as_ref(),
                                &interaction,
                                pick(
                                    locale,
                                    "Failed to clear category log channel.",
                                    "Kategori kayıt kanalı temizlenemedi.",
                                    "Kategorie-Protokollkanal konnte nicht geleert werden.",
                                ),
                            )
                            .await;
                            return;
                        }
                    }
                    RoutingMode::Single => {
                        if logs
                            .set_single_channel(&interaction.guild_id, "")
                            .await
                            .is_err()
                        {
                            reply_ephemeral(
                                client.as_ref(),
                                &interaction,
                                pick(
                                    locale,
                                    "Failed to clear single log channel.",
                                    "Tekil kayıt kanalı temizlenemedi.",
                                    "Einzelner Protokollkanal konnte nicht geleert werden.",
                                ),
                            )
                            .await;
                            return;
                        }
                    }
                }
            }
            _ => {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Unknown logging panel action.",
                        "Bilinmeyen kayıt paneli işlemi.",
                        "Unbekannte Protokollpanel-Aktion.",
                    ),
                )
                .await;
                return;
            }
        }

        let Ok(updated) = logs.get(&interaction.guild_id).await else {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Updated setting, but failed to reload logging settings.",
                    "Ayar güncellendi ancak kayıt ayarları yeniden yüklenemedi.",
                    "Einstellung aktualisiert, aber Protokolleinstellungen konnten nicht neu geladen werden.",
                ),
            )
            .await;
            return;
        };
        let guild_cfg = self
            .load_guild_settings_best_effort(&interaction.guild_id)
            .await;

        let (embed, components) = build_log_panel(
            client.as_ref(),
            &interaction.guild_id,
            &updated,
            &guild_cfg,
            cat,
            ev,
            self.default_embed_color,
            locale,
        );

        if let Err(err) = client
            .interaction_respond(
                &interaction,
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
                "failed to update logging panel"
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_log_panel(
    client: &dyn DiscordClient,
    guild_id: &str,
    settings: &LogSettings,
    guild_cfg: &GuildSettings,
    cat: LogCategory,
    ev: LogEventType,
    default_embed_color: u32,
    locale: Locale,
) -> (Embed, Vec<ActionRow>) {
    let cat_enabled = category_effective_enabled(settings, cat);
    let ev_enabled = settings.is_event_enabled(ev);

    let cat_embed = category_effective_embed(settings, cat);
    let cat_fmt_suffix = if settings
        .categories
        .get(&cat)
        .and_then(|c| c.embed_override)
        .is_some()
    {
        pick(locale, "override", "özel", "überschrieben")
    } else {
        pick(locale, "inherited", "devralınan", "vererbt")
    };

    let ev_embed = settings.use_embed(ev);
    let ev_fmt_suffix = if settings
        .events
        .get(&ev)
        .and_then(|e| e.embed_override)
        .is_some()
    {
        pick(locale, "override", "özel", "überschrieben")
    } else {
        pick(locale, "inherited", "devralınan", "vererbt")
    };

    let routing_label = match settings.routing_mode {
        RoutingMode::Single => pick(locale, "Single", "Tekil", "Einzeln"),
        RoutingMode::PerCategory => pick(locale, "Per-Cat", "Kategori", "Pro Kat."),
        RoutingMode::PerEvent => pick(locale, "Per-Event", "Olay", "Pro Ereignis"),
    };

    let resolved_ch = settings.resolve_channel_for_event(ev, &guild_cfg.modlog_channel_id);
    let ch_value = if resolved_ch.is_empty() {
        pick(locale, "Not set", "Ayarlanmadı", "Nicht gesetzt").to_string()
    } else {
        let mut s = format!("<#{resolved_ch}>");
        match settings.routing_mode {
            RoutingMode::PerEvent => {
                let ev_empty = settings
                    .events
                    .get(&ev)
                    .map(|e| e.channel_id.is_empty())
                    .unwrap_or(true);
                if ev_empty {
                    let cat_has_ch = settings
                        .categories
                        .get(&cat)
                        .map(|c| !c.channel_id.is_empty())
                        .unwrap_or(false);
                    if cat_has_ch {
                        s.push_str(pick(
                            locale,
                            " (category fallback)",
                            " (kategori yedeği)",
                            " (Kategorie-Fallback)",
                        ));
                    } else if cat == LogCategory::Moderation
                        && !guild_cfg.modlog_channel_id.is_empty()
                    {
                        s.push_str(pick(
                            locale,
                            " (modlog fallback)",
                            " (modlog yedeği)",
                            " (Modlog-Fallback)",
                        ));
                    }
                }
            }
            RoutingMode::PerCategory => {
                let cat_empty = settings
                    .categories
                    .get(&cat)
                    .map(|c| c.channel_id.is_empty())
                    .unwrap_or(true);
                if cat_empty
                    && cat == LogCategory::Moderation
                    && !guild_cfg.modlog_channel_id.is_empty()
                {
                    s.push_str(pick(
                        locale,
                        " (modlog fallback)",
                        " (modlog yedeği)",
                        " (Modlog-Fallback)",
                    ));
                }
            }
            RoutingMode::Single => {
                if settings.single_channel_id.is_empty()
                    && cat == LogCategory::Moderation
                    && !guild_cfg.modlog_channel_id.is_empty()
                {
                    s.push_str(pick(
                        locale,
                        " (modlog fallback)",
                        " (modlog yedeği)",
                        " (Modlog-Fallback)",
                    ));
                }
            }
        }
        s
    };

    let cats = all_categories();
    let mut status_lines = Vec::with_capacity(cats.len());
    for &c in cats {
        let state = on_off_label_localized(category_effective_enabled(settings, c), locale);
        let mut line = format!("• **{}**: {}", category_label(c), state);
        if settings.routing_mode == RoutingMode::PerCategory
            || settings.routing_mode == RoutingMode::PerEvent
        {
            let ch = settings.resolve_channel(c, &guild_cfg.modlog_channel_id);
            if !ch.is_empty() {
                line.push_str(&format!(" → <#{ch}>"));
            }
            if settings.routing_mode == RoutingMode::PerEvent {
                let ev_ch_count = events_for_category(c)
                    .iter()
                    .filter(|cat_ev| {
                        settings
                            .events
                            .get(cat_ev)
                            .is_some_and(|e| !e.channel_id.is_empty())
                    })
                    .count();
                if ev_ch_count > 0 {
                    line.push_str(&format!(" (+{ev_ch_count} ev)"));
                }
            }
        }
        status_lines.push(line);
    }

    let guild_name = client.guild_name(guild_id);
    let mut desc = pick(
        locale,
        "Configure event logging categories, individual events, destination channels, and embed/plain-text format.",
        "Olay kayıt kategorilerini, tekil olayları, hedef kanalları ve gömü/düz metin biçimini yapılandırın.",
        "Konfiguriere Protokollkategorien, einzelne Ereignisse, Zielkanäle und das Embed-/Klartext-Format.",
    )
    .to_string();
    if !guild_name.is_empty() {
        let srv = pick(locale, "Server", "Sunucu", "Server");
        desc = format!("**{srv}:** {guild_name}\n{desc}");
    }

    let status_word = pick(locale, "Status", "Durum", "Status");
    let format_word = pick(locale, "Format", "Biçim", "Format");
    let mut embed = Embed {
        title: pick(
            locale,
            "Event Logging Configuration",
            "Olay Kayıtları Yapılandırması",
            "Ereignisprotokollierung",
        )
        .to_string(),
        description: desc,
        fields: vec![
            EmbedField {
                name: pick(locale, "Routing Mode", "Yönlendirme Modu", "Routing-Modus").to_string(),
                value: format!("`{}`", settings.routing_mode),
                inline: true,
            },
            EmbedField {
                name: pick(locale, "Destination Channel", "Hedef Kanal", "Zielkanal").to_string(),
                value: ch_value,
                inline: true,
            },
            EmbedField {
                name: pick(locale, "Global Format", "Genel Biçim", "Globales Format").to_string(),
                value: format_mode_label_localized(settings.global_embed, locale).to_string(),
                inline: true,
            },
            EmbedField {
                name: pick(
                    locale,
                    "Selected Category",
                    "Seçili Kategori",
                    "Gewählte Kategorie",
                )
                .to_string(),
                value: format!(
                    "**{}** (`{}`)\n{status_word}: **{}** | {format_word}: **{}** ({})",
                    category_label(cat),
                    cat,
                    on_off_label_localized(cat_enabled, locale),
                    format_mode_label_localized(cat_embed, locale),
                    cat_fmt_suffix
                ),
                inline: false,
            },
            EmbedField {
                name: pick(
                    locale,
                    "Selected Event",
                    "Seçili Olay",
                    "Gewähltes Ereignis",
                )
                .to_string(),
                value: format!(
                    "**{}** (`{}`)\n{status_word}: **{}** | {format_word}: **{}** ({})",
                    event_label(ev),
                    ev,
                    on_off_label_localized(ev_enabled, locale),
                    format_mode_label_localized(ev_embed, locale),
                    ev_fmt_suffix
                ),
                inline: false,
            },
            EmbedField {
                name: pick(
                    locale,
                    "All Categories",
                    "Tüm Kategoriler",
                    "Alle Kategorien",
                )
                .to_string(),
                value: status_lines.join("\n"),
                inline: false,
            },
        ],
        ..Default::default()
    };
    apply_guild_theme(
        &mut embed,
        &guild_cfg.embed_color,
        &guild_cfg.embed_footer,
        default_embed_color,
    );
    sanitize_embed_bounds(&mut embed);

    // Row 1: Category StringSelectMenu
    let cat_options: Vec<SelectOption> = cats
        .iter()
        .map(|&c| {
            let state = on_off_label_localized(category_effective_enabled(settings, c), locale);
            SelectOption {
                label: truncate_summary(category_label(c), 100),
                value: truncate_summary(c.as_str(), 100),
                description: truncate_summary(
                    &format!(
                        "{status_word}: {} | {format_word}: {}",
                        state,
                        format_mode_label_localized(category_effective_embed(settings, c), locale)
                    ),
                    100,
                ),
                default: c == cat,
            }
        })
        .collect();

    // Row 2: Event StringSelectMenu
    let ev_options: Vec<SelectOption> = events_for_category(cat)
        .iter()
        .map(|&e| {
            let ev_state = on_off_label_localized(settings.is_event_enabled(e), locale);
            SelectOption {
                label: truncate_summary(event_label(e), 100),
                value: truncate_summary(e.as_str(), 100),
                description: truncate_summary(
                    &format!(
                        "{} — {} ({})",
                        e,
                        ev_state,
                        format_mode_label_localized(settings.use_embed(e), locale)
                    ),
                    100,
                ),
                default: e == ev,
            }
        })
        .collect();

    // Row 3: ChannelSelectMenu placeholder
    let ch_placeholder = match settings.routing_mode {
        RoutingMode::PerEvent => {
            let prefix = pick(
                locale,
                "Set channel for",
                "Kanal ayarla:",
                "Kanal setzen für",
            );
            truncate_summary(&format!("{prefix} {}", event_label(ev)), 100)
        }
        RoutingMode::PerCategory => {
            let prefix = pick(
                locale,
                "Set channel for",
                "Kanal ayarla:",
                "Kanal setzen für",
            );
            truncate_summary(&format!("{prefix} {}", category_label(cat)), 100)
        }
        RoutingMode::Single => pick(
            locale,
            "Set single destination channel for all logs",
            "Tüm kayıtlar için tek hedef kanal ayarla",
            "Einzelnen Zielkanal für alle Protokolle setzen",
        )
        .to_string(),
    };

    let cat_btn_style = if cat_enabled {
        ButtonStyle::Success
    } else {
        ButtonStyle::Secondary
    };
    let ev_btn_style = if ev_enabled {
        ButtonStyle::Success
    } else {
        ButtonStyle::Secondary
    };

    let components = vec![
        ActionRow {
            components: vec![Component::SelectMenu {
                kind: SelectMenuKind::String,
                custom_id: format!("{SETTINGS_LOG_PREFIX}cat"),
                placeholder: pick(
                    locale,
                    "Select log category",
                    "Kayıt kategorisi seçin",
                    "Protokollkategorie wählen",
                )
                .to_string(),
                min_values: None,
                max_values: None,
                options: cat_options,
                channel_types: Vec::new(),
                disabled: false,
            }],
        },
        ActionRow {
            components: vec![Component::SelectMenu {
                kind: SelectMenuKind::String,
                custom_id: format!("{SETTINGS_LOG_PREFIX}ev:{cat}"),
                placeholder: pick(
                    locale,
                    "Select event type",
                    "Olay türü seçin",
                    "Ereignistyp wählen",
                )
                .to_string(),
                min_values: None,
                max_values: None,
                options: ev_options,
                channel_types: Vec::new(),
                disabled: false,
            }],
        },
        ActionRow {
            components: vec![Component::SelectMenu {
                kind: SelectMenuKind::Channel,
                custom_id: format!("{SETTINGS_LOG_PREFIX}ch:{cat}:{ev}"),
                placeholder: ch_placeholder,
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
                    label: format!(
                        "{}: {}",
                        pick(locale, "Category", "Kategori", "Kategorie"),
                        on_off_label_localized(cat_enabled, locale)
                    ),
                    style: cat_btn_style,
                    custom_id: format!("{SETTINGS_LOG_PREFIX}cat_toggle:{cat}:{ev}"),
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    label: format!(
                        "{}: {}",
                        pick(locale, "Event", "Olay", "Ereignis"),
                        on_off_label_localized(ev_enabled, locale)
                    ),
                    style: ev_btn_style,
                    custom_id: format!("{SETTINGS_LOG_PREFIX}ev_toggle:{cat}:{ev}"),
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    label: format!(
                        "{}: {routing_label}",
                        pick(locale, "Routing", "Yönlendirme", "Routing")
                    ),
                    style: ButtonStyle::Primary,
                    custom_id: format!("{SETTINGS_LOG_PREFIX}mode:{cat}:{ev}"),
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    label: format!(
                        "{}: {}",
                        pick(locale, "Cat Format", "Kat. Biçimi", "Kat.-Format"),
                        short_format_label_localized(cat_embed, locale)
                    ),
                    style: ButtonStyle::Primary,
                    custom_id: format!("{SETTINGS_LOG_PREFIX}cat_fmt:{cat}:{ev}"),
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    label: format!(
                        "{}: {}",
                        pick(locale, "Global Format", "Genel Biçim", "Globales Format"),
                        short_format_label_localized(settings.global_embed, locale)
                    ),
                    style: ButtonStyle::Primary,
                    custom_id: format!("{SETTINGS_LOG_PREFIX}global_fmt:{cat}:{ev}"),
                    disabled: false,
                    url: None,
                },
            ],
        },
        ActionRow {
            components: vec![
                Component::Button {
                    label: format!(
                        "{}: {}",
                        pick(locale, "Event Format", "Olay Biçimi", "Ereignis-Format"),
                        short_format_label_localized(ev_embed, locale)
                    ),
                    style: ButtonStyle::Primary,
                    custom_id: format!("{SETTINGS_LOG_PREFIX}ev_fmt:{cat}:{ev}"),
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    label: pick(locale, "Clear Channel", "Kanalı Temizle", "Kanal leeren")
                        .to_string(),
                    style: ButtonStyle::Danger,
                    custom_id: format!("{SETTINGS_LOG_PREFIX}clear_ch:{cat}:{ev}"),
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    label: pick(
                        locale,
                        "Back to Settings",
                        "Ayarlara Dön",
                        "Zurück zu Einstellungen",
                    )
                    .to_string(),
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

fn category_effective_embed(settings: &LogSettings, cat: LogCategory) -> bool {
    if let Some(c) = settings.categories.get(&cat) {
        if let Some(ov) = c.embed_override {
            return ov;
        }
    }
    settings.global_embed
}

fn on_off_label_localized(on: bool, locale: Locale) -> &'static str {
    if on {
        pick(locale, "ON", "AÇIK", "AN")
    } else {
        pick(locale, "OFF", "KAPALI", "AUS")
    }
}

fn short_format_label_localized(embed: bool, locale: Locale) -> &'static str {
    if embed {
        pick(locale, "Embed", "Gömü", "Embed")
    } else {
        pick(locale, "Text", "Metin", "Text")
    }
}

fn first_event_for_category(cat: LogCategory) -> LogEventType {
    events_for_category(cat)
        .first()
        .copied()
        .unwrap_or(LogEventType::ModBan)
}

fn parse_category(raw: &str) -> LogCategory {
    LogCategory::from_str_opt(&raw.trim().to_lowercase()).unwrap_or(LogCategory::Moderation)
}

fn parse_event_for_category(cat: LogCategory, raw: &str) -> LogEventType {
    if let Some(cand) = LogEventType::from_str_opt(&raw.trim().to_lowercase()) {
        if cand.category() == cat {
            return cand;
        }
    }
    first_event_for_category(cat)
}
