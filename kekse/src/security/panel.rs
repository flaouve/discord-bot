use std::collections::HashMap;
use std::sync::Arc;

use crate::bot::embed::{channel_status, role_status, sanitize_embed_bounds, status_badge};
use crate::bot::{
    apply_guild_theme, check_bot_hierarchy_over_role, invoker_id, reply_ephemeral, truncate_runes,
    ActionRow, ButtonStyle, ChannelType, Component, DiscordClient, Embed, EmbedField, Interaction,
    InteractionResponse, InteractionResponseData, InteractionResponseType, Permissions,
    SelectMenuKind, SelectOption, TextInputStyle, EPHEMERAL_FLAG,
};
use crate::i18n::{pick, Locale};
use crate::store::{BypassScope, SecuritySettings, DEFAULT_ALLOWED_EXTENSIONS};

use super::link_filter::normalize_domain_entry;
use super::{
    has_security_perm, modal_field_values, parse_extension_list, SecurityService,
    SECURITY_MODAL_PREFIX, SECURITY_UI_PREFIX,
};

const BACK_TO_SETTINGS_ID: &str = "settings_ui:nav:overview";

impl SecurityService {
    pub async fn open_bypass_panel(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        scope: Option<BypassScope>,
        update: bool,
        notice: &str,
    ) {
        self.bypass
            .open_bypass_panel(client, interaction, scope, update, notice)
            .await;
    }

    pub async fn open_panel_at(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        section: &str,
        update: bool,
        notice: &str,
    ) {
        let locale = Locale::from_interaction(interaction);
        let (tab, iso_mode) = parse_section(section);
        let settings = match self.security.get_settings(&interaction.guild_id).await {
            Ok(s) => s,
            Err(err) => {
                let msg = match locale {
                    Locale::En => format!("Failed to load security settings: {err}"),
                    Locale::Tr => format!("Güvenlik ayarları yüklenemedi: {err}"),
                    Locale::De => {
                        format!("Sicherheitseinstellungen konnten nicht geladen werden: {err}")
                    }
                };
                reply_ephemeral(client, interaction, &msg).await;
                return;
            }
        };

        let embed = self
            .build_section_embed_loc(
                &interaction.guild_id,
                &settings,
                tab,
                iso_mode,
                notice,
                locale,
            )
            .await;
        let components = build_section_components_loc(&settings, tab, iso_mode, locale);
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

    pub(super) async fn open_panel(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        update: bool,
        notice: &str,
    ) {
        self.open_panel_at(client, interaction, "overview", update, notice)
            .await;
    }

    #[allow(dead_code)]
    pub(super) async fn build_section_embed(
        &self,
        guild_id: &str,
        s: &SecuritySettings,
        tab: &str,
        iso_mode: &str,
        notice: &str,
    ) -> Embed {
        self.build_section_embed_loc(guild_id, s, tab, iso_mode, notice, Locale::En)
            .await
    }

    pub(super) async fn build_section_embed_loc(
        &self,
        guild_id: &str,
        s: &SecuritySettings,
        tab: &str,
        iso_mode: &str,
        notice: &str,
        locale: Locale,
    ) -> Embed {
        let description_prefix = if notice.is_empty() {
            String::new()
        } else {
            format!("> {notice}\n\n")
        };

        let none_text = pick(locale, "(none)", "(yok)", "(keine)");
        let not_configured = pick(
            locale,
            "Not configured",
            "Yapılandırılmadı",
            "Nicht konfiguriert",
        );
        let fallback_modlog = pick(
            locale,
            "Fallback to modlog",
            "Modlog'a geri dön",
            "Fallback auf Modlog",
        );
        let lockdown_active = pick(locale, "🔴 ACTIVE", "🔴 AKTİF", "🔴 AKTIV");
        let lockdown_inactive = pick(locale, "⚪ Inactive", "⚪ Pasif", "⚪ Inaktiv");

        let (title, body, fields) = match tab {
            "honeypot" => (
                pick(
                    locale,
                    "Security • Honeypot",
                    "Güvenlik • Honeypot",
                    "Sicherheit • Honeypot",
                ),
                pick(
                    locale,
                    "Catch automated spambots by designating a bait channel no real member should message.",
                    "Gerçek üyelerin yazmaması gereken bir tuzak kanal belirleyerek otomatik spambotları yakalayın.",
                    "Fange automatisierte Spambots, indem du einen Köderkanal festlegst, in dem kein echtes Mitglied schreiben sollte.",
                ),
                vec![
                    EmbedField {
                        name: pick(locale, "Status", "Durum", "Status").to_string(),
                        value: status_badge_loc(s.honeypot_enabled, locale).to_string(),
                        inline: true,
                    },
                    EmbedField {
                        name: pick(locale, "Channel", "Kanal", "Kanal").to_string(),
                        value: channel_status(&s.honeypot_channel_id, not_configured),
                        inline: true,
                    },
                    EmbedField {
                        name: pick(locale, "Action", "Eylem", "Aktion").to_string(),
                        value: format!("`{}`", s.honeypot_action),
                        inline: true,
                    },
                    EmbedField {
                        name: pick(locale, "Rule #", "Kural #", "Regel #").to_string(),
                        value: s
                            .honeypot_rule_number
                            .map(|n| match locale {
                                Locale::En => format!("Rule {n}"),
                                Locale::Tr => format!("Kural {n}"),
                                Locale::De => format!("Regel {n}"),
                            })
                            .unwrap_or_else(|| pick(locale, "None", "Yok", "Keine").to_string()),
                        inline: true,
                    },
                    EmbedField {
                        name: pick(
                            locale,
                            "Delete Message Days",
                            "Mesaj Silme Günü",
                            "Nachrichten löschen (Tage)",
                        )
                        .to_string(),
                        value: match locale {
                            Locale::En => format!("{} day(s)", s.honeypot_delete_days),
                            Locale::Tr => format!("{} gün", s.honeypot_delete_days),
                            Locale::De => format!("{} Tag(e)", s.honeypot_delete_days),
                        },
                        inline: true,
                    },
                ],
            ),
            "filters" => {
                let exts = if s.allowed_extensions.is_empty() {
                    none_text.to_string()
                } else {
                    s.allowed_extensions.join(", ")
                };
                let blocked = if s.custom_blocked_domains.is_empty() {
                    none_text.to_string()
                } else {
                    truncate_runes(&s.custom_blocked_domains.join(", "), 512)
                };
                let allowed = if s.custom_allowed_domains.is_empty() {
                    none_text.to_string()
                } else {
                    truncate_runes(&s.custom_allowed_domains.join(", "), 512)
                };
                (
                    pick(
                        locale,
                        "Security • Link & File Filters",
                        "Güvenlik • Bağlantı & Dosya Filtreleri",
                        "Sicherheit • Link- & Dateifilter",
                    ),
                    pick(
                        locale,
                        "Manage security log routing, filter actions, allowed file extensions, and custom domain lists.",
                        "Güvenlik günlüğü yönlendirmesini, filtre eylemlerini, izin verilen dosya uzantılarını ve özel alan adı listelerini yönetin.",
                        "Verwalte Sicherheits-Log-Kanal, Filteraktionen, erlaubte Dateiendungen und benutzerdefinierte Domainlisten.",
                    ),
                    vec![
                        EmbedField {
                            name: pick(
                                locale,
                                "Security Log Channel",
                                "Güvenlik Günlük Kanalı",
                                "Sicherheits-Log-Kanal",
                            )
                            .to_string(),
                            value: channel_status(&s.security_log_channel_id, fallback_modlog),
                            inline: true,
                        },
                        EmbedField {
                            name: pick(locale, "Link Filter", "Bağlantı Filtresi", "Link-Filter")
                                .to_string(),
                            value: format!(
                                "{} • {}: `{}`",
                                status_badge_loc(s.link_filter_enabled, locale),
                                pick(locale, "Action", "Eylem", "Aktion"),
                                s.link_action
                            ),
                            inline: true,
                        },
                        EmbedField {
                            name: pick(locale, "File Filter", "Dosya Filtresi", "Dateifilter")
                                .to_string(),
                            value: format!(
                                "{} • {}: `{}`",
                                status_badge_loc(s.file_filter_enabled, locale),
                                pick(locale, "Action", "Eylem", "Aktion"),
                                s.file_action
                            ),
                            inline: true,
                        },
                        EmbedField {
                            name: pick(
                                locale,
                                "Link Guards",
                                "Bağlantı Korumaları",
                                "Link-Schutzmodule",
                            )
                            .to_string(),
                            value: format!(
                                "{}: {} | {}: {} | {}: {}",
                                pick(locale, "Phishing", "Oltalama", "Phishing"),
                                status_badge_loc(s.phishing_block_enabled, locale),
                                pick(locale, "Masked", "Maskeli", "Maskiert"),
                                status_badge_loc(s.masked_link_block_enabled, locale),
                                pick(locale, "Malicious URL", "Zararlı URL", "Schädliche URL"),
                                status_badge_loc(s.malicious_url_ext_block_enabled, locale)
                            ),
                            inline: false,
                        },
                        EmbedField {
                            name: pick(
                                locale,
                                "Allowed File Extensions",
                                "İzin Verilen Dosya Uzantıları",
                                "Erlaubte Dateiendungen",
                            )
                            .to_string(),
                            value: truncate_runes(&format!("`{exts}`"), 1024),
                            inline: false,
                        },
                        EmbedField {
                            name: pick(
                                locale,
                                "Custom Blocked Domains",
                                "Özel Engellenen Alan Adları",
                                "Blockierte Domains",
                            )
                            .to_string(),
                            value: blocked,
                            inline: true,
                        },
                        EmbedField {
                            name: pick(
                                locale,
                                "Custom Allowed Domains",
                                "Özel İzin Verilen Alan Adları",
                                "Erlaubte Domains",
                            )
                            .to_string(),
                            value: allowed,
                            inline: true,
                        },
                    ],
                )
            }
            "antiraid" => (
                pick(
                    locale,
                    "Security • Anti-Raid (Admin)",
                    "Güvenlik • Baskın Koruması (Yönetici)",
                    "Sicherheit • Anti-Raid (Admin)",
                ),
                pick(
                    locale,
                    "Protect against coordinated join raids and brand-new throwaway accounts.",
                    "Koordineli katılım baskınlarına ve yeni açılmış sahte hesaplara karşı koruma sağlayın.",
                    "Schütze den Server vor koordinierten Join-Raids und brandneuen Wegwerf-Konten.",
                ),
                vec![
                    EmbedField {
                        name: pick(locale, "Anti-Raid", "Baskın Koruması", "Anti-Raid").to_string(),
                        value: status_badge_loc(s.anti_raid_enabled, locale).to_string(),
                        inline: true,
                    },
                    EmbedField {
                        name: pick(locale, "Lockdown", "Kilitleme", "Sperre").to_string(),
                        value: if s.lockdown_active {
                            lockdown_active.to_string()
                        } else {
                            lockdown_inactive.to_string()
                        },
                        inline: true,
                    },
                    EmbedField {
                        name: pick(locale, "Action", "Eylem", "Aktion").to_string(),
                        value: format!("`{}`", s.anti_raid_action),
                        inline: true,
                    },
                    EmbedField {
                        name: pick(
                            locale,
                            "Min Account Age",
                            "Min. Hesap Yaşı",
                            "Min. Kontoalter",
                        )
                        .to_string(),
                        value: match locale {
                            Locale::En => format!("{} day(s)", s.min_account_age_days),
                            Locale::Tr => format!("{} gün", s.min_account_age_days),
                            Locale::De => format!("{} Tag(e)", s.min_account_age_days),
                        },
                        inline: true,
                    },
                    EmbedField {
                        name: pick(
                            locale,
                            "Join Rate Limit",
                            "Katılım Hız Sınırı",
                            "Beitritts-Ratenlimit",
                        )
                        .to_string(),
                        value: match locale {
                            Locale::En => {
                                format!("{} joins / {}s", s.join_rate_limit, s.join_rate_window_secs)
                            }
                            Locale::Tr => format!(
                                "{} katılım / {}sn",
                                s.join_rate_limit, s.join_rate_window_secs
                            ),
                            Locale::De => format!(
                                "{} Beitritte / {}s",
                                s.join_rate_limit, s.join_rate_window_secs
                            ),
                        },
                        inline: true,
                    },
                    EmbedField {
                        name: pick(
                            locale,
                            "Timeout Duration",
                            "Zaman Aşımı Süresi",
                            "Timeout-Dauer",
                        )
                        .to_string(),
                        value: format!("{}s", s.anti_raid_timeout_secs),
                        inline: true,
                    },
                ],
            ),
            "antinuke" => (
                pick(
                    locale,
                    "Security • Anti-Nuke & Webhooks (Admin)",
                    "Güvenlik • Anti-Nuke & Webhook'lar (Yönetici)",
                    "Sicherheit • Anti-Nuke & Webhooks (Admin)",
                ),
                pick(
                    locale,
                    "Defend against mass deletions, mass bans/kicks, and compromised webhook spam.",
                    "Toplu silme, toplu yasaklama/atma ve ele geçirilen webhook spam'ine karşı koruma sağlayın.",
                    "Schütze vor Massenlöschungen, Massen-Banns/Kicks und kompromittiertem Webhook-Spam.",
                ),
                vec![
                    EmbedField {
                        name: pick(locale, "Anti-Nuke", "Anti-Nuke", "Anti-Nuke").to_string(),
                        value: status_badge_loc(s.anti_nuke_enabled, locale).to_string(),
                        inline: true,
                    },
                    EmbedField {
                        name: pick(locale, "Webhook Guard", "Webhook Koruması", "Webhook-Schutz")
                            .to_string(),
                        value: status_badge_loc(s.webhook_protection_enabled, locale).to_string(),
                        inline: true,
                    },
                    EmbedField {
                        name: pick(
                            locale,
                            "Auto-Restore",
                            "Otomatik Geri Yükleme",
                            "Auto-Wiederherstellung",
                        )
                        .to_string(),
                        value: status_badge_loc(s.anti_nuke_auto_restore, locale).to_string(),
                        inline: true,
                    },
                    EmbedField {
                        name: pick(
                            locale,
                            "Channel Delete Limit",
                            "Kanal Silme Sınırı",
                            "Kanal-Löschlimit",
                        )
                        .to_string(),
                        value: format!(
                            "{} / {}s",
                            s.channel_delete_limit, s.channel_delete_window_secs
                        ),
                        inline: true,
                    },
                    EmbedField {
                        name: pick(
                            locale,
                            "Role Delete Limit",
                            "Rol Silme Sınırı",
                            "Rollen-Löschlimit",
                        )
                        .to_string(),
                        value: format!("{} / {}s", s.role_delete_limit, s.role_delete_window_secs),
                        inline: true,
                    },
                    EmbedField {
                        name: pick(
                            locale,
                            "Ban / Kick Limits",
                            "Yasaklama / Atma Sınırları",
                            "Bann- / Kick-Limits",
                        )
                        .to_string(),
                        value: format!(
                            "Ban: {}/{}s • Kick: {}/{}s",
                            s.ban_limit, s.ban_window_secs, s.kick_limit, s.kick_window_secs
                        ),
                        inline: true,
                    },
                    EmbedField {
                        name: pick(
                            locale,
                            "Webhook Spam Limits",
                            "Webhook Spam Sınırları",
                            "Webhook-Spam-Limits",
                        )
                        .to_string(),
                        value: match locale {
                            Locale::En => format!(
                                "{} mentions • {} msgs / {}s",
                                s.webhook_spam_mention_limit,
                                s.webhook_spam_msg_limit,
                                s.webhook_spam_window_secs
                            ),
                            Locale::Tr => format!(
                                "{} etiket • {} mesaj / {}sn",
                                s.webhook_spam_mention_limit,
                                s.webhook_spam_msg_limit,
                                s.webhook_spam_window_secs
                            ),
                            Locale::De => format!(
                                "{} Erwähnungen • {} Nachr. / {}s",
                                s.webhook_spam_mention_limit,
                                s.webhook_spam_msg_limit,
                                s.webhook_spam_window_secs
                            ),
                        },
                        inline: false,
                    },
                ],
            ),
            "isolation" => {
                let q_channels = format_channel_list_loc(&s.quarantine_channel_ids, locale);
                let j_channels = format_channel_list_loc(&s.jail_channel_ids, locale);
                let mode_label = if iso_mode == "jail" {
                    pick(locale, "Jail", "Hapis", "Gefängnis")
                } else {
                    pick(locale, "Quarantine", "Karantina", "Quarantäne")
                };
                (
                    pick(
                        locale,
                        "Security • Quarantine & Jail",
                        "Güvenlik • Karantina & Hapis",
                        "Sicherheit • Quarantäne & Gefängnis",
                    ),
                    pick(
                        locale,
                        "Configure restricted roles and allowed channels. Currently editing the selected isolation mode.",
                        "Kısıtlı rolleri ve izin verilen kanalları yapılandırın. Şu anda seçili izolasyon modu düzenleniyor.",
                        "Konfiguriere eingeschränkte Rollen und erlaubte Kanäle. Derzeit wird der ausgewählte Isolationsmodus bearbeitet.",
                    ),
                    vec![
                        EmbedField {
                            name: pick(
                                locale,
                                "Active Edit Target",
                                "Aktif Düzenleme Hedefi",
                                "Aktives Bearbeitungsziel",
                            )
                            .to_string(),
                            value: format!("**{mode_label}**"),
                            inline: false,
                        },
                        EmbedField {
                            name: pick(
                                locale,
                                "Quarantine Role",
                                "Karantina Rolü",
                                "Quarantäne-Rolle",
                            )
                            .to_string(),
                            value: role_status(&s.quarantine_role_id),
                            inline: true,
                        },
                        EmbedField {
                            name: pick(
                                locale,
                                "Quarantine Allowed Rooms",
                                "Karantina İzinli Odalar",
                                "Quarantäne erlaubte Räume",
                            )
                            .to_string(),
                            value: q_channels,
                            inline: true,
                        },
                        EmbedField {
                            name: pick(locale, "Jail Role", "Hapis Rolü", "Gefängnis-Rolle")
                                .to_string(),
                            value: role_status(&s.jail_role_id),
                            inline: true,
                        },
                        EmbedField {
                            name: pick(
                                locale,
                                "Jail Allowed Rooms",
                                "Hapis İzinli Odalar",
                                "Gefängnis erlaubte Räume",
                            )
                            .to_string(),
                            value: j_channels,
                            inline: true,
                        },
                    ],
                )
            }
            _ => {
                let exts = if s.allowed_extensions.is_empty() {
                    none_text.to_string()
                } else {
                    s.allowed_extensions.join(", ")
                };
                let lockdown_str = if s.lockdown_active {
                    lockdown_active
                } else {
                    lockdown_inactive
                };
                let rooms_word = pick(locale, "rooms", "oda", "Räume");
                (
                    pick(
                        locale,
                        "Security Control Center",
                        "Güvenlik Kontrol Merkezi",
                        "Sicherheits-Kontrollzentrum",
                    ),
                    pick(
                        locale,
                        "Configure automated security protections for this server using the tabs and quick toggles below.",
                        "Aşağıdaki sekmeleri ve hızlı düğmeleri kullanarak bu sunucu için otomatik güvenlik korumalarını yapılandırın.",
                        "Konfiguriere automatisierte Schutzmaßnahmen für diesen Server über die Tabs und Schnellschalter unten.",
                    ),
                    vec![
                        EmbedField {
                            name: pick(locale, "Security Log", "Güvenlik Günlüğü", "Sicherheits-Log")
                                .to_string(),
                            value: channel_status(&s.security_log_channel_id, fallback_modlog),
                            inline: true,
                        },
                        EmbedField {
                            name: pick(locale, "Honeypot", "Honeypot", "Honeypot").to_string(),
                            value: truncate_runes(
                                &format!(
                                    "{} • {} • `{}`",
                                    status_badge_loc(s.honeypot_enabled, locale),
                                    channel_status(
                                        &s.honeypot_channel_id,
                                        pick(locale, "Not set", "Ayarlanmadı", "Nicht gesetzt")
                                    ),
                                    s.honeypot_action
                                ),
                                1024,
                            ),
                            inline: false,
                        },
                        EmbedField {
                            name: pick(locale, "Link Filter", "Bağlantı Filtresi", "Link-Filter")
                                .to_string(),
                            value: truncate_runes(
                                &format!(
                                    "{} • {}: {} | {}: {} | {}: {}\n{}: `{}` • {}: {} • {}: {}",
                                    status_badge_loc(s.link_filter_enabled, locale),
                                    pick(locale, "Phishing", "Oltalama", "Phishing"),
                                    status_badge_loc(s.phishing_block_enabled, locale),
                                    pick(locale, "Masked", "Maskeli", "Maskiert"),
                                    status_badge_loc(s.masked_link_block_enabled, locale),
                                    pick(locale, "Malicious URL", "Zararlı URL", "Schädliche URL"),
                                    status_badge_loc(s.malicious_url_ext_block_enabled, locale),
                                    pick(locale, "Action", "Eylem", "Aktion"),
                                    s.link_action,
                                    pick(locale, "Blocked", "Engelli", "Blockiert"),
                                    s.custom_blocked_domains.len(),
                                    pick(locale, "Allowed", "İzinli", "Erlaubt"),
                                    s.custom_allowed_domains.len()
                                ),
                                1024,
                            ),
                            inline: false,
                        },
                        EmbedField {
                            name: pick(locale, "File Filter", "Dosya Filtresi", "Dateifilter")
                                .to_string(),
                            value: truncate_runes(
                                &format!(
                                    "{} • {}: `{}`\n{}: `{}`",
                                    status_badge_loc(s.file_filter_enabled, locale),
                                    pick(locale, "Action", "Eylem", "Aktion"),
                                    s.file_action,
                                    pick(locale, "Allowed", "İzinli", "Erlaubt"),
                                    exts
                                ),
                                1024,
                            ),
                            inline: false,
                        },
                        EmbedField {
                            name: pick(locale, "Anti-Raid", "Baskın Koruması", "Anti-Raid")
                                .to_string(),
                            value: truncate_runes(
                                &format!(
                                    "{} • {}: {}d • {}: {}/{}s • {}: `{}` • {}: {}",
                                    status_badge_loc(s.anti_raid_enabled, locale),
                                    pick(locale, "Age", "Yaş", "Alter"),
                                    s.min_account_age_days,
                                    pick(locale, "Rate", "Hız", "Rate"),
                                    s.join_rate_limit,
                                    s.join_rate_window_secs,
                                    pick(locale, "Action", "Eylem", "Aktion"),
                                    s.anti_raid_action,
                                    pick(locale, "Lockdown", "Kilitleme", "Sperre"),
                                    lockdown_str
                                ),
                                1024,
                            ),
                            inline: false,
                        },
                        EmbedField {
                            name: pick(
                                locale,
                                "Anti-Nuke & Webhooks",
                                "Anti-Nuke & Webhook'lar",
                                "Anti-Nuke & Webhooks",
                            )
                            .to_string(),
                            value: format!(
                                "Anti-Nuke: {} • {}: {} • {}: {}",
                                status_badge_loc(s.anti_nuke_enabled, locale),
                                pick(locale, "Webhook Guard", "Webhook Koruması", "Webhook-Schutz"),
                                status_badge_loc(s.webhook_protection_enabled, locale),
                                pick(locale, "Auto-Restore", "Otomatik Geri Yükleme", "Auto-Restore"),
                                status_badge_loc(s.anti_nuke_auto_restore, locale)
                            ),
                            inline: false,
                        },
                        EmbedField {
                            name: pick(
                                locale,
                                "Quarantine & Jail",
                                "Karantina & Hapis",
                                "Quarantäne & Gefängnis",
                            )
                            .to_string(),
                            value: format!(
                                "{}: {} ({} {rooms_word}) • {}: {} ({} {rooms_word})",
                                pick(locale, "Quarantine", "Karantina", "Quarantäne"),
                                role_status(&s.quarantine_role_id),
                                s.quarantine_channel_ids.len(),
                                pick(locale, "Jail", "Hapis", "Gefängnis"),
                                role_status(&s.jail_role_id),
                                s.jail_channel_ids.len()
                            ),
                            inline: false,
                        },
                    ],
                )
            }
        };

        let mut embed = Embed {
            title: title.to_string(),
            description: truncate_runes(&format!("{description_prefix}{body}"), 4096),
            fields,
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

    pub(super) async fn handle_security_component_inner(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        if interaction.guild_id.is_empty() {
            return;
        }
        let locale = Locale::from_interaction(&interaction);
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
                pick(
                    locale,
                    "You do not have permission to manage security settings.",
                    "Güvenlik ayarlarını yönetme yetkin yok.",
                    "Du hast keine Berechtigung, Sicherheitseinstellungen zu verwalten.",
                ),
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

        if let Some(mode) = action.strip_prefix("iso_mode:") {
            let target_mode = normalize_iso_mode(mode);
            self.open_panel_at(
                client.as_ref(),
                &interaction,
                &format!("isolation:{target_mode}"),
                true,
                "",
            )
            .await;
            return;
        }

        if let Some(mode) = action.strip_prefix("iso_role:") {
            let target_mode = normalize_iso_mode(mode);
            let Some(role_id) = data.values.first() else {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Please select a role.",
                        "Lütfen bir rol seçin.",
                        "Bitte wähle eine Rolle aus.",
                    ),
                )
                .await;
                return;
            };
            if role_id == &guild_id {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Cannot assign @everyone as an isolation role.",
                        "@everyone rolü izolasyon rolü olarak atanamaz.",
                        "@everyone kann nicht als Isolationsrolle zugewiesen werden.",
                    ),
                )
                .await;
                return;
            }
            if let Err(err) =
                check_bot_hierarchy_over_role(client.as_ref(), &guild_id, role_id).await
            {
                reply_ephemeral(client.as_ref(), &interaction, &err.to_string()).await;
                return;
            }
            let role_id = role_id.clone();
            self.toggle_field_at(
                client.as_ref(),
                &interaction,
                &format!("isolation:{target_mode}"),
                move |s| {
                    if target_mode == "jail" {
                        s.jail_role_id = role_id.clone();
                        match locale {
                            Locale::En => format!("Set Jail role to <@&{role_id}>."),
                            Locale::Tr => format!("Hapis rolü <@&{role_id}> olarak ayarlandı."),
                            Locale::De => format!("Gefängnis-Rolle auf <@&{role_id}> gesetzt."),
                        }
                    } else {
                        s.quarantine_role_id = role_id.clone();
                        match locale {
                            Locale::En => format!("Set Quarantine role to <@&{role_id}>."),
                            Locale::Tr => format!("Karantina rolü <@&{role_id}> olarak ayarlandı."),
                            Locale::De => format!("Quarantäne-Rolle auf <@&{role_id}> gesetzt."),
                        }
                    }
                },
            )
            .await;
            return;
        }

        if let Some(mode) = action.strip_prefix("iso_ch:") {
            let target_mode = normalize_iso_mode(mode);
            let Some(ch_id) = data.values.first() else {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Please select a channel.",
                        "Lütfen bir kanal seçin.",
                        "Bitte wähle einen Kanal aus.",
                    ),
                )
                .await;
                return;
            };
            let ch_id = ch_id.clone();
            self.toggle_field_at(
                client.as_ref(),
                &interaction,
                &format!("isolation:{target_mode}"),
                move |s| {
                    let list = if target_mode == "jail" {
                        &mut s.jail_channel_ids
                    } else {
                        &mut s.quarantine_channel_ids
                    };
                    let label = if target_mode == "jail" {
                        pick(locale, "Jail", "Hapis", "Gefängnis")
                    } else {
                        pick(locale, "Quarantine", "Karantina", "Quarantäne")
                    };
                    if let Some(pos) = list.iter().position(|id| id == &ch_id) {
                        list.remove(pos);
                        match locale {
                            Locale::En => format!("Removed <#{ch_id}> from {label} allowed rooms."),
                            Locale::Tr => {
                                format!("<#{ch_id}> {label} izinli odalardan kaldırıldı.")
                            }
                            Locale::De => {
                                format!("<#{ch_id}> aus den erlaubten {label}-Räumen entfernt.")
                            }
                        }
                    } else {
                        list.push(ch_id.clone());
                        match locale {
                            Locale::En => format!("Added <#{ch_id}> to {label} allowed rooms."),
                            Locale::Tr => format!("<#{ch_id}> {label} izinli odalara eklendi."),
                            Locale::De => {
                                format!("<#{ch_id}> zu den erlaubten {label}-Räumen hinzugefügt.")
                            }
                        }
                    }
                },
            )
            .await;
            return;
        }

        if let Some(mode) = action.strip_prefix("iso_clear_role:") {
            let target_mode = normalize_iso_mode(mode);
            self.toggle_field_at(
                client.as_ref(),
                &interaction,
                &format!("isolation:{target_mode}"),
                move |s| {
                    if target_mode == "jail" {
                        s.jail_role_id.clear();
                        pick(
                            locale,
                            "Cleared Jail role.",
                            "Hapis rolü temizlendi.",
                            "Gefängnis-Rolle gelöscht.",
                        )
                        .to_string()
                    } else {
                        s.quarantine_role_id.clear();
                        pick(
                            locale,
                            "Cleared Quarantine role.",
                            "Karantina rolü temizlendi.",
                            "Quarantäne-Rolle gelöscht.",
                        )
                        .to_string()
                    }
                },
            )
            .await;
            return;
        }

        if let Some(mode) = action.strip_prefix("iso_clear_ch:") {
            let target_mode = normalize_iso_mode(mode);
            self.toggle_field_at(
                client.as_ref(),
                &interaction,
                &format!("isolation:{target_mode}"),
                move |s| {
                    if target_mode == "jail" {
                        s.jail_channel_ids.clear();
                        pick(
                            locale,
                            "Cleared Jail allowed rooms.",
                            "Hapis izinli odalar temizlendi.",
                            "Erlaubte Gefängnis-Räume gelöscht.",
                        )
                        .to_string()
                    } else {
                        s.quarantine_channel_ids.clear();
                        pick(
                            locale,
                            "Cleared Quarantine allowed rooms.",
                            "Karantina izinli odalar temizlendi.",
                            "Erlaubte Quarantäne-Räume gelöscht.",
                        )
                        .to_string()
                    }
                },
            )
            .await;
            return;
        }

        match action {
            "tab" => {
                let target = data
                    .values
                    .first()
                    .map(String::as_str)
                    .unwrap_or("overview");
                if matches!(target, "antiraid" | "antinuke")
                    && !has_security_perm(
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
                        pick(
                            locale,
                            "Administrator or server owner permission is required for Anti-Raid and Anti-Nuke settings.",
                            "Baskın Koruması ve Anti-Nuke ayarları için Yönetici veya sunucu sahibi yetkisi gereklidir.",
                            "Für Anti-Raid- und Anti-Nuke-Einstellungen ist Administrator- oder Serverinhaber-Berechtigung erforderlich.",
                        ),
                    )
                    .await;
                    return;
                }
                self.open_panel_at(client.as_ref(), &interaction, target, true, "")
                    .await;
            }
            "refresh" => {
                self.open_panel_at(client.as_ref(), &interaction, "overview", true, "")
                    .await;
            }
            "file_exts_modal" => {
                let current = self
                    .security
                    .get_settings(&guild_id)
                    .await
                    .map(|s| s.allowed_extensions.join(", "))
                    .unwrap_or_else(|_| DEFAULT_ALLOWED_EXTENSIONS.join(", "));
                open_file_exts_modal(client.as_ref(), &interaction, &current, locale).await;
            }
            "file_exts_reset" => {
                self.toggle_field_at(client.as_ref(), &interaction, "overview", move |s| {
                    s.allowed_extensions = DEFAULT_ALLOWED_EXTENSIONS
                        .iter()
                        .map(|ext| (*ext).to_string())
                        .collect();
                    pick(
                        locale,
                        "Reset allowed file extensions to defaults.",
                        "İzin verilen dosya uzantıları varsayılanlara sıfırlandı.",
                        "Erlaubte Dateiendungen auf Standardwerte zurückgesetzt.",
                    )
                    .to_string()
                })
                .await;
            }
            "domains_modal" => {
                let (blocked, allowed) = self
                    .security
                    .get_settings(&guild_id)
                    .await
                    .map(|s| {
                        (
                            s.custom_blocked_domains.join(", "),
                            s.custom_allowed_domains.join(", "),
                        )
                    })
                    .unwrap_or_default();
                open_domains_modal(client.as_ref(), &interaction, &blocked, &allowed, locale).await;
            }
            "hp_modal" => {
                let (rule_num, del_days) = self
                    .security
                    .get_settings(&guild_id)
                    .await
                    .map(|s| (s.honeypot_rule_number, s.honeypot_delete_days))
                    .unwrap_or((None, 1));
                open_honeypot_modal(client.as_ref(), &interaction, rule_num, del_days, locale)
                    .await;
            }
            "ar_modal" => {
                if !require_admin(&client, &interaction, &actor_id).await {
                    return;
                }
                if let Ok(s) = self.security.get_settings(&guild_id).await {
                    open_antiraid_modal(client.as_ref(), &interaction, &s, locale).await;
                }
            }
            "an_modal" => {
                if !require_admin(&client, &interaction, &actor_id).await {
                    return;
                }
                if let Ok(s) = self.security.get_settings(&guild_id).await {
                    open_antinuke_modal(client.as_ref(), &interaction, &s, locale).await;
                }
            }
            "toggle_honeypot" | "hp_toggle" => {
                let target_tab = if action == "hp_toggle" {
                    "honeypot"
                } else {
                    "overview"
                };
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
                    self.open_panel_at(
                        client.as_ref(),
                        &interaction,
                        target_tab,
                        true,
                        pick(
                            locale,
                            "Honeypot disabled.",
                            "Honeypot devre dışı bırakıldı.",
                            "Honeypot deaktiviert.",
                        ),
                    )
                    .await;
                } else {
                    let act = if settings.honeypot_action.is_empty() {
                        "quarantine"
                    } else {
                        settings.honeypot_action.as_str()
                    };
                    let ch_opt = if settings.honeypot_channel_id.is_empty() {
                        None
                    } else {
                        Some(settings.honeypot_channel_id.clone())
                    };
                    match self
                        .honeypot
                        .enable(
                            client.clone(),
                            &guild_id,
                            &actor_id,
                            ch_opt,
                            act,
                            settings.honeypot_rule_number,
                            Some(settings.honeypot_delete_days),
                        )
                        .await
                    {
                        Ok((cid, _)) => {
                            let notice = match locale {
                                Locale::En => format!("Honeypot enabled in <#{cid}>."),
                                Locale::Tr => {
                                    format!("Honeypot <#{cid}> kanalında etkinleştirildi.")
                                }
                                Locale::De => format!("Honeypot in <#{cid}> aktiviert."),
                            };
                            self.open_panel_at(
                                client.as_ref(),
                                &interaction,
                                target_tab,
                                true,
                                &notice,
                            )
                            .await;
                        }
                        Err(err) => reply_ephemeral(client.as_ref(), &interaction, &err).await,
                    }
                }
            }
            "hp_ch" => {
                let Some(ch_id) = data.values.first() else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Please select a channel.",
                            "Lütfen bir kanal seçin.",
                            "Bitte wähle einen Kanal aus.",
                        ),
                    )
                    .await;
                    return;
                };
                let ch_id = ch_id.clone();
                self.toggle_field_at(client.as_ref(), &interaction, "honeypot", move |s| {
                    s.honeypot_channel_id = ch_id.clone();
                    match locale {
                        Locale::En => format!("Set Honeypot channel to <#{ch_id}>."),
                        Locale::Tr => format!("Honeypot kanalı <#{ch_id}> olarak ayarlandı."),
                        Locale::De => format!("Honeypot-Kanal auf <#{ch_id}> gesetzt."),
                    }
                })
                .await;
            }
            "hp_action" => {
                let Some(act) = data.values.first() else {
                    return;
                };
                if !matches!(act.as_str(), "quarantine" | "kick" | "rule_ban") {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Invalid honeypot action.",
                            "Geçersiz honeypot eylemi.",
                            "Ungültige Honeypot-Aktion.",
                        ),
                    )
                    .await;
                    return;
                }
                let act = act.clone();
                self.toggle_field_at(client.as_ref(), &interaction, "honeypot", move |s| {
                    s.honeypot_action = act.clone();
                    match locale {
                        Locale::En => format!("Set Honeypot action to `{act}`."),
                        Locale::Tr => format!("Honeypot eylemi `{act}` olarak ayarlandı."),
                        Locale::De => format!("Honeypot-Aktion auf `{act}` gesetzt."),
                    }
                })
                .await;
            }
            "hp_autocreate" => {
                let settings = match self.security.get_settings(&guild_id).await {
                    Ok(s) => s,
                    Err(err) => {
                        reply_ephemeral(client.as_ref(), &interaction, &err.to_string()).await;
                        return;
                    }
                };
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
                        let notice = match locale {
                            Locale::En => format!("Auto-created and enabled Honeypot in <#{cid}>."),
                            Locale::Tr => {
                                format!("Honeypot <#{cid}> kanalında otomatik oluşturuldu ve etkinleştirildi.")
                            }
                            Locale::De => {
                                format!("Honeypot in <#{cid}> automatisch erstellt und aktiviert.")
                            }
                        };
                        self.open_panel_at(
                            client.as_ref(),
                            &interaction,
                            "honeypot",
                            true,
                            &notice,
                        )
                        .await;
                    }
                    Err(err) => reply_ephemeral(client.as_ref(), &interaction, &err).await,
                }
            }
            "log_ch" => {
                let Some(ch_id) = data.values.first() else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Please select a channel.",
                            "Lütfen bir kanal seçin.",
                            "Bitte wähle einen Kanal aus.",
                        ),
                    )
                    .await;
                    return;
                };
                let ch_id = ch_id.clone();
                self.toggle_field_at(client.as_ref(), &interaction, "filters", move |s| {
                    s.security_log_channel_id = ch_id.clone();
                    match locale {
                        Locale::En => format!("Set Security Log channel to <#{ch_id}>."),
                        Locale::Tr => {
                            format!("Güvenlik günlük kanalı <#{ch_id}> olarak ayarlandı.")
                        }
                        Locale::De => format!("Sicherheits-Log-Kanal auf <#{ch_id}> gesetzt."),
                    }
                })
                .await;
            }
            "log_ch_clear" => {
                self.toggle_field_at(client.as_ref(), &interaction, "filters", move |s| {
                    s.security_log_channel_id.clear();
                    pick(
                        locale,
                        "Cleared Security Log channel (will fall back to modlog).",
                        "Güvenlik günlük kanalı temizlendi (modlog'a geri dönülecek).",
                        "Sicherheits-Log-Kanal gelöscht (Fallback auf Modlog).",
                    )
                    .to_string()
                })
                .await;
            }
            "filter_action" => {
                let Some(act) = data.values.first() else {
                    return;
                };
                if !matches!(
                    act.as_str(),
                    "delete_only"
                        | "delete_warn"
                        | "delete_timeout"
                        | "delete_quarantine"
                        | "escalation"
                ) {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Invalid filter action.",
                            "Geçersiz filtre eylemi.",
                            "Ungültige Filteraktion.",
                        ),
                    )
                    .await;
                    return;
                }
                let act = act.clone();
                self.toggle_field_at(client.as_ref(), &interaction, "filters", move |s| {
                    s.link_action = act.clone();
                    s.file_action = act.clone();
                    match locale {
                        Locale::En => format!("Set Link & File filter action to `{act}`."),
                        Locale::Tr => {
                            format!("Bağlantı & Dosya filtresi eylemi `{act}` olarak ayarlandı.")
                        }
                        Locale::De => format!("Link- & Dateifilter-Aktion auf `{act}` gesetzt."),
                    }
                })
                .await;
            }
            "toggle_link" | "f_toggle_link" => {
                let tab = if action == "f_toggle_link" {
                    "filters"
                } else {
                    "overview"
                };
                self.toggle_field_at(client.as_ref(), &interaction, tab, move |s| {
                    s.link_filter_enabled = !s.link_filter_enabled;
                    format_toggle_notice(
                        locale,
                        pick(locale, "Link filter", "Bağlantı filtresi", "Link-Filter"),
                        s.link_filter_enabled,
                    )
                })
                .await;
            }
            "toggle_file" | "f_toggle_file" => {
                let tab = if action == "f_toggle_file" {
                    "filters"
                } else {
                    "overview"
                };
                self.toggle_field_at(client.as_ref(), &interaction, tab, move |s| {
                    s.file_filter_enabled = !s.file_filter_enabled;
                    format_toggle_notice(
                        locale,
                        pick(
                            locale,
                            "File extension allowlist filter",
                            "Dosya uzantısı izin listesi filtresi",
                            "Dateiendungs-Freigabefilter",
                        ),
                        s.file_filter_enabled,
                    )
                })
                .await;
            }
            "toggle_phishing" => {
                self.toggle_field_at(client.as_ref(), &interaction, "overview", move |s| {
                    s.phishing_block_enabled = !s.phishing_block_enabled;
                    format_toggle_notice(
                        locale,
                        pick(
                            locale,
                            "Phishing protection",
                            "Oltalama koruması",
                            "Phishing-Schutz",
                        ),
                        s.phishing_block_enabled,
                    )
                })
                .await;
            }
            "toggle_masked" => {
                self.toggle_field_at(client.as_ref(), &interaction, "overview", move |s| {
                    s.masked_link_block_enabled = !s.masked_link_block_enabled;
                    format_toggle_notice(
                        locale,
                        pick(
                            locale,
                            "Masked link protection",
                            "Maskeli bağlantı koruması",
                            "Schutz vor maskierten Links",
                        ),
                        s.masked_link_block_enabled,
                    )
                })
                .await;
            }
            "toggle_malicious_url" => {
                self.toggle_field_at(client.as_ref(), &interaction, "overview", move |s| {
                    s.malicious_url_ext_block_enabled = !s.malicious_url_ext_block_enabled;
                    format_toggle_notice(
                        locale,
                        pick(
                            locale,
                            "Malicious URL extension filter",
                            "Zararlı URL uzantı filtresi",
                            "Filter für schädliche URL-Endungen",
                        ),
                        s.malicious_url_ext_block_enabled,
                    )
                })
                .await;
            }
            "toggle_antiraid" => {
                if !require_admin(&client, &interaction, &actor_id).await {
                    return;
                }
                self.toggle_field_at(client.as_ref(), &interaction, "overview", move |s| {
                    s.anti_raid_enabled = !s.anti_raid_enabled;
                    format_toggle_notice(
                        locale,
                        pick(locale, "Anti-Raid", "Baskın Koruması", "Anti-Raid"),
                        s.anti_raid_enabled,
                    )
                })
                .await;
            }
            "ar_action" => {
                if !require_admin(&client, &interaction, &actor_id).await {
                    return;
                }
                let Some(act) = data.values.first() else {
                    return;
                };
                if !matches!(act.as_str(), "quarantine" | "timeout" | "kick" | "lockdown") {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Invalid anti-raid action.",
                            "Geçersiz baskın koruması eylemi.",
                            "Ungültige Anti-Raid-Aktion.",
                        ),
                    )
                    .await;
                    return;
                }
                let act = act.clone();
                self.toggle_field_at(client.as_ref(), &interaction, "antiraid", move |s| {
                    s.anti_raid_action = act.clone();
                    match locale {
                        Locale::En => format!("Set Anti-Raid action to `{act}`."),
                        Locale::Tr => format!("Baskın koruması eylemi `{act}` olarak ayarlandı."),
                        Locale::De => format!("Anti-Raid-Aktion auf `{act}` gesetzt."),
                    }
                })
                .await;
            }
            "unlock_lockdown" => {
                if !require_admin(&client, &interaction, &actor_id).await {
                    return;
                }
                match self
                    .antiraid
                    .unlock_lockdown(client.clone(), &guild_id, &actor_id)
                    .await
                {
                    Ok(msg) => {
                        self.open_panel_at(client.as_ref(), &interaction, "overview", true, &msg)
                            .await;
                    }
                    Err(err) => reply_ephemeral(client.as_ref(), &interaction, &err).await,
                }
            }
            "toggle_antinuke" => {
                if !require_admin(&client, &interaction, &actor_id).await {
                    return;
                }
                self.toggle_field_at(client.as_ref(), &interaction, "antinuke", move |s| {
                    s.anti_nuke_enabled = !s.anti_nuke_enabled;
                    format_toggle_notice(locale, "Anti-Nuke", s.anti_nuke_enabled)
                })
                .await;
            }
            "toggle_webhook" => {
                if !require_admin(&client, &interaction, &actor_id).await {
                    return;
                }
                self.toggle_field_at(client.as_ref(), &interaction, "antinuke", move |s| {
                    s.webhook_protection_enabled = !s.webhook_protection_enabled;
                    format_toggle_notice(
                        locale,
                        pick(
                            locale,
                            "Webhook Guard",
                            "Webhook Koruması",
                            "Webhook-Schutz",
                        ),
                        s.webhook_protection_enabled,
                    )
                })
                .await;
            }
            "toggle_autorestore" => {
                if !require_admin(&client, &interaction, &actor_id).await {
                    return;
                }
                self.toggle_field_at(client.as_ref(), &interaction, "antinuke", move |s| {
                    s.anti_nuke_auto_restore = !s.anti_nuke_auto_restore;
                    format_toggle_notice(
                        locale,
                        pick(
                            locale,
                            "Auto-Restore",
                            "Otomatik Geri Yükleme",
                            "Auto-Wiederherstellung",
                        ),
                        s.anti_nuke_auto_restore,
                    )
                })
                .await;
            }
            _ => {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Unknown security panel action.",
                        "Bilinmeyen güvenlik paneli eylemi.",
                        "Unbekannte Sicherheits-Panel-Aktion.",
                    ),
                )
                .await;
            }
        }
    }

    pub(super) async fn handle_security_modal_inner(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        if interaction.guild_id.is_empty() {
            return;
        }
        let locale = Locale::from_interaction(&interaction);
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
                pick(
                    locale,
                    "You do not have permission to manage security settings.",
                    "Güvenlik ayarlarını yönetme yetkin yok.",
                    "Du hast keine Berechtigung, Sicherheitseinstellungen zu verwalten.",
                ),
            )
            .await;
            return;
        }

        let Some(data) = interaction.modal_submit_data() else {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Invalid modal submission.",
                    "Geçersiz form gönderimi.",
                    "Ungültige Formularübermittlung.",
                ),
            )
            .await;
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
                let parsed_display = parsed.join(", ");
                self.toggle_field_at(client.as_ref(), &interaction, "overview", move |s| {
                    s.allowed_extensions = parsed;
                    match locale {
                        Locale::En => format!("Updated allowed extensions: `{parsed_display}`"),
                        Locale::Tr => {
                            format!("İzin verilen uzantılar güncellendi: `{parsed_display}`")
                        }
                        Locale::De => {
                            format!("Erlaubte Dateiendungen aktualisiert: `{parsed_display}`")
                        }
                    }
                })
                .await;
            }
            "honeypot_cfg" => {
                let rule_raw = fields.get("rule_number").map(|s| s.trim()).unwrap_or("");
                let rule_number = if rule_raw.is_empty() {
                    None
                } else {
                    match rule_raw.parse::<i64>() {
                        Ok(n) if n >= 1 => Some(n),
                        _ => {
                            reply_ephemeral(
                                client.as_ref(),
                                &interaction,
                                pick(
                                    locale,
                                    "Rule number must be a positive integer or empty.",
                                    "Kural numarası pozitif bir tam sayı veya boş olmalıdır.",
                                    "Die Regelnummer muss eine positive Ganzzahl oder leer sein.",
                                ),
                            )
                            .await;
                            return;
                        }
                    }
                };
                let days_raw = fields.get("delete_days").map(|s| s.trim()).unwrap_or("1");
                let delete_days = match days_raw.parse::<i64>() {
                    Ok(d) if (0..=7).contains(&d) => d,
                    _ => {
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            pick(
                                locale,
                                "Delete days must be an integer between 0 and 7.",
                                "Mesaj silme günü 0 ile 7 arasında bir tam sayı olmalıdır.",
                                "Löschtage müssen eine Ganzzahl zwischen 0 und 7 sein.",
                            ),
                        )
                        .await;
                        return;
                    }
                };
                self.toggle_field_at(client.as_ref(), &interaction, "honeypot", move |s| {
                    s.honeypot_rule_number = rule_number;
                    s.honeypot_delete_days = delete_days;
                    let rn = rule_number
                        .map(|n| n.to_string())
                        .unwrap_or_else(|| pick(locale, "none", "yok", "keine").to_string());
                    match locale {
                        Locale::En => {
                            format!("Updated Honeypot rule ({rn}) & delete days ({delete_days}d).")
                        }
                        Locale::Tr => {
                            format!("Honeypot kuralı ({rn}) ve silme günü ({delete_days}g) güncellendi.")
                        }
                        Locale::De => {
                            format!("Honeypot-Regel ({rn}) & Löschtage ({delete_days}T) aktualisiert.")
                        }
                    }
                })
                .await;
            }
            "domains" => {
                let blocked_raw = fields
                    .get("blocked_domains")
                    .map(String::as_str)
                    .unwrap_or("");
                let allowed_raw = fields
                    .get("allowed_domains")
                    .map(String::as_str)
                    .unwrap_or("");
                let blocked = match parse_domain_list(blocked_raw) {
                    Ok(v) => v,
                    Err(e) => {
                        reply_ephemeral(client.as_ref(), &interaction, &e).await;
                        return;
                    }
                };
                let allowed = match parse_domain_list(allowed_raw) {
                    Ok(v) => v,
                    Err(e) => {
                        reply_ephemeral(client.as_ref(), &interaction, &e).await;
                        return;
                    }
                };
                let b_len = blocked.len();
                let a_len = allowed.len();
                self.toggle_field_at(client.as_ref(), &interaction, "filters", move |s| {
                    s.custom_blocked_domains = blocked;
                    s.custom_allowed_domains = allowed;
                    match locale {
                        Locale::En => {
                            format!("Updated custom domains ({b_len} blocked, {a_len} allowed).")
                        }
                        Locale::Tr => {
                            format!("Özel alan adları güncellendi ({b_len} engelli, {a_len} izinli).")
                        }
                        Locale::De => {
                            format!("Benutzerdefinierte Domains aktualisiert ({b_len} blockiert, {a_len} erlaubt).")
                        }
                    }
                })
                .await;
            }
            "antiraid" => {
                if !require_admin(&client, &interaction, &actor_id).await {
                    return;
                }
                let age = match parse_min_int_loc(&fields, "min_account_age_days", 0, locale) {
                    Ok(v) => v,
                    Err(e) => {
                        reply_ephemeral(client.as_ref(), &interaction, &e).await;
                        return;
                    }
                };
                let limit = match parse_min_int_loc(&fields, "join_rate_limit", 1, locale) {
                    Ok(v) => v,
                    Err(e) => {
                        reply_ephemeral(client.as_ref(), &interaction, &e).await;
                        return;
                    }
                };
                let window = match parse_min_int_loc(&fields, "join_rate_window_secs", 1, locale) {
                    Ok(v) => v,
                    Err(e) => {
                        reply_ephemeral(client.as_ref(), &interaction, &e).await;
                        return;
                    }
                };
                let timeout = match parse_min_int_loc(&fields, "timeout_secs", 1, locale) {
                    Ok(v) => v,
                    Err(e) => {
                        reply_ephemeral(client.as_ref(), &interaction, &e).await;
                        return;
                    }
                };
                self.toggle_field_at(client.as_ref(), &interaction, "antiraid", move |s| {
                    s.min_account_age_days = age;
                    s.join_rate_limit = limit;
                    s.join_rate_window_secs = window;
                    s.anti_raid_timeout_secs = timeout;
                    match locale {
                        Locale::En => format!(
                            "Updated Anti-Raid thresholds (age {age}d, rate {limit}/{window}s, timeout {timeout}s)."
                        ),
                        Locale::Tr => format!(
                            "Baskın Koruması eşikleri güncellendi (yaş {age}g, hız {limit}/{window}sn, zaman aşımı {timeout}sn)."
                        ),
                        Locale::De => format!(
                            "Anti-Raid-Schwellenwerte aktualisiert (Alter {age}T, Rate {limit}/{window}s, Timeout {timeout}s)."
                        ),
                    }
                })
                .await;
            }
            "antinuke" => {
                if !require_admin(&client, &interaction, &actor_id).await {
                    return;
                }
                let (ch_lim, ch_win) = match parse_slash_pair_loc(
                    fields
                        .get("channel_delete")
                        .map(String::as_str)
                        .unwrap_or(""),
                    "channel_delete",
                    locale,
                ) {
                    Ok(v) => v,
                    Err(e) => {
                        reply_ephemeral(client.as_ref(), &interaction, &e).await;
                        return;
                    }
                };
                let (role_lim, role_win) = match parse_slash_pair_loc(
                    fields.get("role_delete").map(String::as_str).unwrap_or(""),
                    "role_delete",
                    locale,
                ) {
                    Ok(v) => v,
                    Err(e) => {
                        reply_ephemeral(client.as_ref(), &interaction, &e).await;
                        return;
                    }
                };
                let (ban_lim, kick_lim, bk_win) = match parse_slash_triple_loc(
                    fields.get("ban_kick").map(String::as_str).unwrap_or(""),
                    "ban_kick",
                    locale,
                ) {
                    Ok(v) => v,
                    Err(e) => {
                        reply_ephemeral(client.as_ref(), &interaction, &e).await;
                        return;
                    }
                };
                let (wh_mention, wh_msg, wh_win) = match parse_slash_triple_loc(
                    fields.get("webhook_spam").map(String::as_str).unwrap_or(""),
                    "webhook_spam",
                    locale,
                ) {
                    Ok(v) => v,
                    Err(e) => {
                        reply_ephemeral(client.as_ref(), &interaction, &e).await;
                        return;
                    }
                };
                self.toggle_field_at(client.as_ref(), &interaction, "antinuke", move |s| {
                    s.channel_delete_limit = ch_lim;
                    s.channel_delete_window_secs = ch_win;
                    s.role_delete_limit = role_lim;
                    s.role_delete_window_secs = role_win;
                    s.ban_limit = ban_lim;
                    s.kick_limit = kick_lim;
                    s.ban_window_secs = bk_win;
                    s.kick_window_secs = bk_win;
                    s.webhook_spam_mention_limit = wh_mention;
                    s.webhook_spam_msg_limit = wh_msg;
                    s.webhook_spam_window_secs = wh_win;
                    pick(
                        locale,
                        "Updated Anti-Nuke & Webhook thresholds.",
                        "Anti-Nuke ve Webhook eşikleri güncellendi.",
                        "Anti-Nuke- & Webhook-Schwellenwerte aktualisiert.",
                    )
                    .to_string()
                })
                .await;
            }
            _ => {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Unknown security modal.",
                        "Bilinmeyen güvenlik formu.",
                        "Unbekanntes Sicherheitsformular.",
                    ),
                )
                .await;
            }
        }
    }

    async fn toggle_field_at<F>(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        section: &str,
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
        self.open_panel_at(client, interaction, section, true, &notice)
            .await;
    }
}

async fn require_admin(
    client: &Arc<dyn DiscordClient>,
    interaction: &Interaction,
    actor_id: &str,
) -> bool {
    if has_security_perm(
        client.as_ref(),
        interaction,
        actor_id,
        Permissions::ADMINISTRATOR,
    )
    .await
    {
        true
    } else {
        let locale = Locale::from_interaction(interaction);
        reply_ephemeral(
            client.as_ref(),
            interaction,
            pick(
                locale,
                "Administrator or server owner permission is required for this action.",
                "Bu işlem için Yönetici veya sunucu sahibi yetkisi gereklidir.",
                "Für diese Aktion ist Administrator- oder Serverinhaber-Berechtigung erforderlich.",
            ),
        )
        .await;
        false
    }
}

fn parse_section(section: &str) -> (&str, &str) {
    if let Some(mode) = section.strip_prefix("isolation:") {
        ("isolation", normalize_iso_mode(mode))
    } else {
        match section {
            "honeypot" | "filters" | "antiraid" | "antinuke" | "isolation" => {
                (section, "quarantine")
            }
            _ => ("overview", "quarantine"),
        }
    }
}

fn normalize_iso_mode(mode: &str) -> &'static str {
    if mode == "jail" {
        "jail"
    } else {
        "quarantine"
    }
}

fn status_badge_loc(enabled: bool, locale: Locale) -> &'static str {
    if locale == Locale::En {
        return status_badge(enabled);
    }
    match (enabled, locale) {
        (true, Locale::Tr) => "🟢 Açık",
        (false, Locale::Tr) => "🔴 Kapalı",
        (true, Locale::De) => "🟢 An",
        (false, Locale::De) => "🔴 Aus",
        _ => status_badge(enabled),
    }
}

fn format_toggle_notice(locale: Locale, label: &str, enabled: bool) -> String {
    match (locale, enabled) {
        (Locale::En, true) => format!("{label} enabled."),
        (Locale::En, false) => format!("{label} disabled."),
        (Locale::Tr, true) => format!("{label} etkinleştirildi."),
        (Locale::Tr, false) => format!("{label} devre dışı bırakıldı."),
        (Locale::De, true) => format!("{label} aktiviert."),
        (Locale::De, false) => format!("{label} deaktiviert."),
    }
}

fn format_channel_list_loc(ids: &[String], locale: Locale) -> String {
    if ids.is_empty() {
        pick(
            locale,
            "⚪ None configured",
            "⚪ Yapılandırılmadı",
            "⚪ Keine konfiguriert",
        )
        .to_string()
    } else {
        let joined = ids
            .iter()
            .map(|id| format!("<#{id}>"))
            .collect::<Vec<_>>()
            .join(", ");
        truncate_runes(&joined, 1024)
    }
}

fn on_off_short_loc(b: bool, locale: Locale) -> &'static str {
    if b {
        pick(locale, "ON", "AÇIK", "AN")
    } else {
        pick(locale, "OFF", "KAPALI", "AUS")
    }
}

fn back_to_settings_button_loc(locale: Locale) -> Component {
    Component::Button {
        custom_id: BACK_TO_SETTINGS_ID.to_string(),
        label: pick(
            locale,
            "Back to Settings",
            "Ayarlara Dön",
            "Zurück zu Einstellungen",
        )
        .to_string(),
        style: ButtonStyle::Secondary,
        disabled: false,
        url: None,
    }
}

fn tab_select_row_loc(active_tab: &str, locale: Locale) -> ActionRow {
    let tabs = [
        (
            "overview",
            pick(locale, "Overview", "Genel Bakış", "Übersicht"),
            pick(
                locale,
                "Summary of all security protections",
                "Tüm güvenlik korumalarının özeti",
                "Zusammenfassung aller Schutzmaßnahmen",
            ),
        ),
        (
            "honeypot",
            pick(locale, "Honeypot", "Honeypot", "Honeypot"),
            pick(
                locale,
                "Bait channel & automated trap action",
                "Tuzak kanal ve otomatik işlem",
                "Köderkanal & automatische Fallenaktion",
            ),
        ),
        (
            "filters",
            pick(locale, "Filters", "Filtreler", "Filter"),
            pick(
                locale,
                "Security log, links, files & custom domains",
                "Günlük, bağlantı, dosya & özel alan adları",
                "Sicherheits-Log, Links, Dateien & Domains",
            ),
        ),
        (
            "antiraid",
            pick(locale, "Anti-Raid", "Baskın Koruması", "Anti-Raid"),
            pick(
                locale,
                "Admin: join rate, age & lockdown",
                "Yönetici: katılım hızı, yaş & kilitleme",
                "Admin: Beitrittsrate, Alter & Sperre",
            ),
        ),
        (
            "antinuke",
            pick(locale, "Anti-Nuke", "Anti-Nuke", "Anti-Nuke"),
            pick(
                locale,
                "Admin: mass delete/ban & webhook guard",
                "Yönetici: toplu silme/yasaklama & webhook",
                "Admin: Massenlöschung/Bann & Webhook-Schutz",
            ),
        ),
        (
            "isolation",
            pick(
                locale,
                "Quarantine & Jail",
                "Karantina & Hapis",
                "Quarantäne & Gefängnis",
            ),
            pick(
                locale,
                "Restricted roles & allowed rooms",
                "Kısıtlı roller ve izinli odalar",
                "Eingeschränkte Rollen & erlaubte Räume",
            ),
        ),
    ];
    ActionRow {
        components: vec![Component::SelectMenu {
            kind: SelectMenuKind::String,
            custom_id: format!("{SECURITY_UI_PREFIX}tab"),
            placeholder: pick(
                locale,
                "Choose a security section...",
                "Bir güvenlik bölümü seçin...",
                "Wähle einen Sicherheitsbereich...",
            )
            .to_string(),
            min_values: Some(1),
            max_values: Some(1),
            options: tabs
                .iter()
                .map(|(val, label, desc)| SelectOption {
                    label: (*label).to_string(),
                    value: (*val).to_string(),
                    description: (*desc).to_string(),
                    default: *val == active_tab,
                })
                .collect(),
            channel_types: Vec::new(),
            disabled: false,
        }],
    }
}

fn build_section_components_loc(
    s: &SecuritySettings,
    tab: &str,
    iso_mode: &str,
    locale: Locale,
) -> Vec<ActionRow> {
    let mut rows = vec![tab_select_row_loc(tab, locale)];

    match tab {
        "honeypot" => {
            rows.push(ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::Channel,
                    custom_id: format!("{SECURITY_UI_PREFIX}hp_ch"),
                    placeholder: pick(
                        locale,
                        "Select Honeypot channel...",
                        "Honeypot kanalını seçin...",
                        "Honeypot-Kanal auswählen...",
                    )
                    .to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options: Vec::new(),
                    channel_types: vec![ChannelType::GuildText],
                    disabled: false,
                }],
            });
            rows.push(ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::String,
                    custom_id: format!("{SECURITY_UI_PREFIX}hp_action"),
                    placeholder: pick(
                        locale,
                        "Select Honeypot action...",
                        "Honeypot eylemini seçin...",
                        "Honeypot-Aktion auswählen...",
                    )
                    .to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options: [
                        (
                            "quarantine",
                            pick(locale, "Quarantine", "Karantina", "Quarantäne"),
                            pick(
                                locale,
                                "Isolate member with quarantine role",
                                "Üyeyi karantina rolüyle izole et",
                                "Mitglied mit Quarantäne-Rolle isolieren",
                            ),
                        ),
                        (
                            "kick",
                            pick(locale, "Kick", "At", "Kicken"),
                            pick(
                                locale,
                                "Kick member from the server",
                                "Üyeyi sunucudan at",
                                "Mitglied vom Server kicken",
                            ),
                        ),
                        (
                            "rule_ban",
                            pick(locale, "Rule Ban", "Kural Yasağı", "Regel-Bann"),
                            pick(
                                locale,
                                "Ban member citing configured rule",
                                "Ayarlı kuralı belirterek yasakla",
                                "Mitglied mit konfigurierter Regel bannen",
                            ),
                        ),
                    ]
                    .iter()
                    .map(|(v, l, d)| SelectOption {
                        label: (*l).to_string(),
                        value: (*v).to_string(),
                        description: (*d).to_string(),
                        default: s.honeypot_action == *v,
                    })
                    .collect(),
                    channel_types: Vec::new(),
                    disabled: false,
                }],
            });
            rows.push(ActionRow {
                components: vec![
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}hp_toggle"),
                        label: format!(
                            "Honeypot: {}",
                            on_off_short_loc(s.honeypot_enabled, locale)
                        ),
                        style: if s.honeypot_enabled {
                            ButtonStyle::Success
                        } else {
                            ButtonStyle::Secondary
                        },
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}hp_modal"),
                        label: pick(
                            locale,
                            "Rule & Delete Days",
                            "Kural & Silme Günü",
                            "Regel & Löschtage",
                        )
                        .to_string(),
                        style: ButtonStyle::Primary,
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}hp_autocreate"),
                        label: pick(
                            locale,
                            "Auto-Create #honeypot",
                            "Otomatik #honeypot Oluştur",
                            "#honeypot automatisch erstellen",
                        )
                        .to_string(),
                        style: ButtonStyle::Primary,
                        disabled: false,
                        url: None,
                    },
                    back_to_settings_button_loc(locale),
                ],
            });
        }
        "filters" => {
            rows.push(ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::Channel,
                    custom_id: format!("{SECURITY_UI_PREFIX}log_ch"),
                    placeholder: pick(
                        locale,
                        "Select Security Log channel...",
                        "Güvenlik günlük kanalını seçin...",
                        "Sicherheits-Log-Kanal auswählen...",
                    )
                    .to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options: Vec::new(),
                    channel_types: vec![ChannelType::GuildText],
                    disabled: false,
                }],
            });
            rows.push(ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::String,
                    custom_id: format!("{SECURITY_UI_PREFIX}filter_action"),
                    placeholder: pick(
                        locale,
                        "Set action for Link & File filters...",
                        "Bağlantı & Dosya filtresi eylemini seçin...",
                        "Aktion für Link- & Dateifilter festlegen...",
                    )
                    .to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options: [
                        (
                            "delete_only",
                            pick(locale, "Delete Only", "Sadece Sil", "Nur löschen"),
                            pick(
                                locale,
                                "Remove offending message only",
                                "Yalnızca ihlal eden mesajı sil",
                                "Nur die verstoßende Nachricht entfernen",
                            ),
                        ),
                        (
                            "delete_warn",
                            pick(locale, "Delete + Warn", "Sil + Uyar", "Löschen + Warnen"),
                            pick(
                                locale,
                                "Delete message and issue warning",
                                "Mesajı sil ve uyarı ver",
                                "Nachricht löschen und verwarnen",
                            ),
                        ),
                        (
                            "delete_timeout",
                            pick(
                                locale,
                                "Delete + Timeout",
                                "Sil + Zaman Aşımı",
                                "Löschen + Timeout",
                            ),
                            pick(
                                locale,
                                "Delete and time out author",
                                "Mesajı sil ve yazara zaman aşımı uygula",
                                "Nachricht löschen und Autor in Timeout setzen",
                            ),
                        ),
                        (
                            "delete_quarantine",
                            pick(
                                locale,
                                "Delete + Quarantine",
                                "Sil + Karantina",
                                "Löschen + Quarantäne",
                            ),
                            pick(
                                locale,
                                "Delete and quarantine author",
                                "Mesajı sil ve yazarı karantinaya al",
                                "Nachricht löschen und Autor in Quarantäne setzen",
                            ),
                        ),
                        (
                            "escalation",
                            pick(
                                locale,
                                "Delete + Escalation",
                                "Sil + Kademeli Ceza",
                                "Löschen + Eskalation",
                            ),
                            pick(
                                locale,
                                "Delete and add escalation points",
                                "Mesajı sil ve ihlal puanı ekle",
                                "Nachricht löschen und Eskalationspunkte vergeben",
                            ),
                        ),
                    ]
                    .iter()
                    .map(|(v, l, d)| SelectOption {
                        label: (*l).to_string(),
                        value: (*v).to_string(),
                        description: (*d).to_string(),
                        default: s.link_action == *v && s.file_action == *v,
                    })
                    .collect(),
                    channel_types: Vec::new(),
                    disabled: false,
                }],
            });
            rows.push(ActionRow {
                components: vec![
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}f_toggle_link"),
                        label: format!(
                            "{}: {}",
                            pick(locale, "Link", "Bağlantı", "Link"),
                            on_off_short_loc(s.link_filter_enabled, locale)
                        ),
                        style: if s.link_filter_enabled {
                            ButtonStyle::Success
                        } else {
                            ButtonStyle::Secondary
                        },
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}f_toggle_file"),
                        label: format!(
                            "{}: {}",
                            pick(locale, "File", "Dosya", "Datei"),
                            on_off_short_loc(s.file_filter_enabled, locale)
                        ),
                        style: if s.file_filter_enabled {
                            ButtonStyle::Success
                        } else {
                            ButtonStyle::Secondary
                        },
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}file_exts_modal"),
                        label: pick(
                            locale,
                            "Edit Allowed Exts",
                            "Uzantıları Düzenle",
                            "Endungen bearbeiten",
                        )
                        .to_string(),
                        style: ButtonStyle::Primary,
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}domains_modal"),
                        label: pick(
                            locale,
                            "Custom Domains",
                            "Özel Alan Adları",
                            "Eigene Domains",
                        )
                        .to_string(),
                        style: ButtonStyle::Primary,
                        disabled: false,
                        url: None,
                    },
                ],
            });
            rows.push(ActionRow {
                components: vec![
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}log_ch_clear"),
                        label: pick(
                            locale,
                            "Clear Log Channel",
                            "Günlük Kanalını Temizle",
                            "Log-Kanal löschen",
                        )
                        .to_string(),
                        style: ButtonStyle::Secondary,
                        disabled: s.security_log_channel_id.is_empty(),
                        url: None,
                    },
                    back_to_settings_button_loc(locale),
                ],
            });
        }
        "antiraid" => {
            rows.push(ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::String,
                    custom_id: format!("{SECURITY_UI_PREFIX}ar_action"),
                    placeholder: pick(
                        locale,
                        "Select Anti-Raid action...",
                        "Baskın koruması eylemini seçin...",
                        "Anti-Raid-Aktion auswählen...",
                    )
                    .to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options: [
                        (
                            "quarantine",
                            pick(locale, "Quarantine", "Karantina", "Quarantäne"),
                            pick(
                                locale,
                                "Isolate joining accounts",
                                "Katılan hesapları izole et",
                                "Beitretende Konten isolieren",
                            ),
                        ),
                        (
                            "timeout",
                            pick(locale, "Timeout", "Zaman Aşımı", "Timeout"),
                            pick(
                                locale,
                                "Time out joining accounts",
                                "Katılan hesaplara zaman aşımı uygula",
                                "Beitretende Konten in Timeout setzen",
                            ),
                        ),
                        (
                            "kick",
                            pick(locale, "Kick", "At", "Kicken"),
                            pick(
                                locale,
                                "Kick joining accounts",
                                "Katılan hesapları at",
                                "Beitretende Konten kicken",
                            ),
                        ),
                        (
                            "lockdown",
                            pick(locale, "Lockdown", "Kilitleme", "Sperre"),
                            pick(
                                locale,
                                "Lock server channels on raid",
                                "Baskında sunucu kanallarını kilitle",
                                "Serverkanäle bei Raid sperren",
                            ),
                        ),
                    ]
                    .iter()
                    .map(|(v, l, d)| SelectOption {
                        label: (*l).to_string(),
                        value: (*v).to_string(),
                        description: (*d).to_string(),
                        default: s.anti_raid_action == *v,
                    })
                    .collect(),
                    channel_types: Vec::new(),
                    disabled: false,
                }],
            });
            rows.push(ActionRow {
                components: vec![
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}toggle_antiraid"),
                        label: format!(
                            "{}: {}",
                            pick(locale, "Anti-Raid", "Baskın Koruması", "Anti-Raid"),
                            on_off_short_loc(s.anti_raid_enabled, locale)
                        ),
                        style: if s.anti_raid_enabled {
                            ButtonStyle::Success
                        } else {
                            ButtonStyle::Secondary
                        },
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}ar_modal"),
                        label: pick(
                            locale,
                            "Edit Thresholds",
                            "Eşikleri Düzenle",
                            "Schwellenwerte ändern",
                        )
                        .to_string(),
                        style: ButtonStyle::Primary,
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}unlock_lockdown"),
                        label: pick(
                            locale,
                            "Unlock Lockdown",
                            "Kilidi Kaldır",
                            "Sperre aufheben",
                        )
                        .to_string(),
                        style: if s.lockdown_active {
                            ButtonStyle::Danger
                        } else {
                            ButtonStyle::Secondary
                        },
                        disabled: !s.lockdown_active,
                        url: None,
                    },
                    back_to_settings_button_loc(locale),
                ],
            });
        }
        "antinuke" => {
            rows.push(ActionRow {
                components: vec![
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}toggle_antinuke"),
                        label: format!(
                            "Anti-Nuke: {}",
                            on_off_short_loc(s.anti_nuke_enabled, locale)
                        ),
                        style: if s.anti_nuke_enabled {
                            ButtonStyle::Success
                        } else {
                            ButtonStyle::Secondary
                        },
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}toggle_webhook"),
                        label: format!(
                            "{}: {}",
                            pick(
                                locale,
                                "Webhook Guard",
                                "Webhook Koruması",
                                "Webhook-Schutz"
                            ),
                            on_off_short_loc(s.webhook_protection_enabled, locale)
                        ),
                        style: if s.webhook_protection_enabled {
                            ButtonStyle::Success
                        } else {
                            ButtonStyle::Secondary
                        },
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}toggle_autorestore"),
                        label: format!(
                            "{}: {}",
                            pick(locale, "Auto-Restore", "Oto Geri Yükle", "Auto-Restore"),
                            on_off_short_loc(s.anti_nuke_auto_restore, locale)
                        ),
                        style: if s.anti_nuke_auto_restore {
                            ButtonStyle::Success
                        } else {
                            ButtonStyle::Secondary
                        },
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}an_modal"),
                        label: pick(
                            locale,
                            "Edit Thresholds",
                            "Eşikleri Düzenle",
                            "Schwellenwerte ändern",
                        )
                        .to_string(),
                        style: ButtonStyle::Primary,
                        disabled: false,
                        url: None,
                    },
                    back_to_settings_button_loc(locale),
                ],
            });
        }
        "isolation" => {
            let (switch_target, switch_label, mode_label) = if iso_mode == "jail" {
                (
                    "quarantine",
                    pick(
                        locale,
                        "Switch to Quarantine",
                        "Karantinaya Geç",
                        "Zu Quarantäne wechseln",
                    ),
                    pick(locale, "Jail", "Hapis", "Gefängnis"),
                )
            } else {
                (
                    "jail",
                    pick(
                        locale,
                        "Switch to Jail",
                        "Hapse Geç",
                        "Zu Gefängnis wechseln",
                    ),
                    pick(locale, "Quarantine", "Karantina", "Quarantäne"),
                )
            };
            rows.push(ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::Role,
                    custom_id: format!("{SECURITY_UI_PREFIX}iso_role:{iso_mode}"),
                    placeholder: match locale {
                        Locale::En => format!("Select {mode_label} role..."),
                        Locale::Tr => format!("{mode_label} rolünü seçin..."),
                        Locale::De => format!("{mode_label}-Rolle auswählen..."),
                    },
                    min_values: Some(1),
                    max_values: Some(1),
                    options: Vec::new(),
                    channel_types: Vec::new(),
                    disabled: false,
                }],
            });
            rows.push(ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::Channel,
                    custom_id: format!("{SECURITY_UI_PREFIX}iso_ch:{iso_mode}"),
                    placeholder: match locale {
                        Locale::En => format!("Toggle {mode_label} allowed channel..."),
                        Locale::Tr => format!("{mode_label} izinli kanalını aç/kapat..."),
                        Locale::De => format!("Erlaubten {mode_label}-Kanal umschalten..."),
                    },
                    min_values: Some(1),
                    max_values: Some(1),
                    options: Vec::new(),
                    channel_types: vec![ChannelType::GuildText],
                    disabled: false,
                }],
            });
            rows.push(ActionRow {
                components: vec![
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}iso_mode:{switch_target}"),
                        label: switch_label.to_string(),
                        style: ButtonStyle::Primary,
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}iso_clear_role:{iso_mode}"),
                        label: pick(locale, "Clear Role", "Rolü Temizle", "Rolle löschen")
                            .to_string(),
                        style: ButtonStyle::Secondary,
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}iso_clear_ch:{iso_mode}"),
                        label: pick(
                            locale,
                            "Clear Allowed Rooms",
                            "İzinli Odaları Temizle",
                            "Erlaubte Räume löschen",
                        )
                        .to_string(),
                        style: ButtonStyle::Secondary,
                        disabled: false,
                        url: None,
                    },
                    back_to_settings_button_loc(locale),
                ],
            });
        }
        _ => {
            rows.push(ActionRow {
                components: vec![
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}toggle_honeypot"),
                        label: format!(
                            "Honeypot: {}",
                            on_off_short_loc(s.honeypot_enabled, locale)
                        ),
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
                        label: format!(
                            "{}: {}",
                            pick(locale, "Link Filter", "Bağlantı", "Link-Filter"),
                            on_off_short_loc(s.link_filter_enabled, locale)
                        ),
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
                        label: format!(
                            "{}: {}",
                            pick(locale, "File Filter", "Dosya", "Dateifilter"),
                            on_off_short_loc(s.file_filter_enabled, locale)
                        ),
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
                        label: format!(
                            "{}: {}",
                            pick(locale, "Anti-Raid", "Baskın", "Anti-Raid"),
                            on_off_short_loc(s.anti_raid_enabled, locale)
                        ),
                        style: if s.anti_raid_enabled {
                            ButtonStyle::Success
                        } else {
                            ButtonStyle::Secondary
                        },
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}toggle_antinuke"),
                        label: format!(
                            "Anti-Nuke: {}",
                            on_off_short_loc(s.anti_nuke_enabled, locale)
                        ),
                        style: if s.anti_nuke_enabled {
                            ButtonStyle::Success
                        } else {
                            ButtonStyle::Secondary
                        },
                        disabled: false,
                        url: None,
                    },
                ],
            });
            rows.push(ActionRow {
                components: vec![
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}file_exts_modal"),
                        label: pick(
                            locale,
                            "Edit Allowed Exts",
                            "Uzantıları Düzenle",
                            "Endungen bearbeiten",
                        )
                        .to_string(),
                        style: ButtonStyle::Primary,
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}file_exts_reset"),
                        label: pick(
                            locale,
                            "Reset Default Exts",
                            "Varsayılanlara Sıfırla",
                            "Standard-Endungen",
                        )
                        .to_string(),
                        style: ButtonStyle::Secondary,
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}toggle_phishing"),
                        label: format!(
                            "{}: {}",
                            pick(locale, "Phishing", "Oltalama", "Phishing"),
                            on_off_short_loc(s.phishing_block_enabled, locale)
                        ),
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
                        label: format!(
                            "{}: {}",
                            pick(locale, "Masked", "Maskeli", "Maskiert"),
                            on_off_short_loc(s.masked_link_block_enabled, locale)
                        ),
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
                            "{}: {}",
                            pick(locale, "Malicious URLs", "Zararlı URL", "Schädliche URLs"),
                            on_off_short_loc(s.malicious_url_ext_block_enabled, locale)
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
            });
            rows.push(ActionRow {
                components: vec![
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}unlock_lockdown"),
                        label: pick(
                            locale,
                            "Unlock Lockdown",
                            "Kilidi Kaldır",
                            "Sperre aufheben",
                        )
                        .to_string(),
                        style: if s.lockdown_active {
                            ButtonStyle::Danger
                        } else {
                            ButtonStyle::Secondary
                        },
                        disabled: !s.lockdown_active,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}refresh"),
                        label: pick(locale, "Refresh", "Yenile", "Aktualisieren").to_string(),
                        style: ButtonStyle::Primary,
                        disabled: false,
                        url: None,
                    },
                    back_to_settings_button_loc(locale),
                ],
            });
        }
    }

    rows
}

async fn open_file_exts_modal(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    current_exts: &str,
    locale: Locale,
) {
    let resp = InteractionResponse {
        kind: InteractionResponseType::Modal,
        data: Some(InteractionResponseData {
            custom_id: format!("{SECURITY_MODAL_PREFIX}file_exts"),
            title: pick(
                locale,
                "Allowed File Extensions",
                "İzin Verilen Dosya Uzantıları",
                "Erlaubte Dateiendungen",
            )
            .to_string(),
            components: vec![ActionRow {
                components: vec![Component::TextInput {
                    custom_id: "extensions".to_string(),
                    label: pick(
                        locale,
                        "Comma-separated extensions (.png, .jpg)",
                        "Virgülle ayrılmış uzantılar (.png, .jpg)",
                        "Kommagetrennte Endungen (.png, .jpg)",
                    )
                    .to_string(),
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

async fn open_honeypot_modal(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    rule_number: Option<i64>,
    delete_days: i64,
    locale: Locale,
) {
    let resp = InteractionResponse {
        kind: InteractionResponseType::Modal,
        data: Some(InteractionResponseData {
            custom_id: format!("{SECURITY_MODAL_PREFIX}honeypot_cfg"),
            title: pick(
                locale,
                "Honeypot Configuration",
                "Honeypot Yapılandırması",
                "Honeypot-Konfiguration",
            )
            .to_string(),
            components: vec![
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "rule_number".to_string(),
                        label: pick(
                            locale,
                            "Rule Number (optional, >= 1)",
                            "Kural Numarası (isteğe bağlı, >= 1)",
                            "Regelnummer (optional, >= 1)",
                        )
                        .to_string(),
                        style: TextInputStyle::Short,
                        placeholder: pick(locale, "e.g. 3", "örn. 3", "z. B. 3").to_string(),
                        value: rule_number.map(|n| n.to_string()).unwrap_or_default(),
                        required: false,
                        min_length: None,
                        max_length: Some(4),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "delete_days".to_string(),
                        label: pick(
                            locale,
                            "Delete Message Days (0-7)",
                            "Mesaj Silme Günü (0-7)",
                            "Nachrichten löschen (Tage, 0-7)",
                        )
                        .to_string(),
                        style: TextInputStyle::Short,
                        placeholder: "1".to_string(),
                        value: delete_days.to_string(),
                        required: true,
                        min_length: Some(1),
                        max_length: Some(1),
                    }],
                },
            ],
            ..Default::default()
        }),
    };
    let _ = client.interaction_respond(interaction, resp).await;
}

async fn open_domains_modal(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    blocked: &str,
    allowed: &str,
    locale: Locale,
) {
    let resp = InteractionResponse {
        kind: InteractionResponseType::Modal,
        data: Some(InteractionResponseData {
            custom_id: format!("{SECURITY_MODAL_PREFIX}domains"),
            title: pick(
                locale,
                "Custom Domain Lists",
                "Özel Alan Adı Listeleri",
                "Benutzerdefinierte Domainlisten",
            )
            .to_string(),
            components: vec![
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "blocked_domains".to_string(),
                        label: pick(
                            locale,
                            "Blocked Domains (comma-separated)",
                            "Engellenen Alan Adları (virgülle)",
                            "Blockierte Domains (kommagetrennt)",
                        )
                        .to_string(),
                        style: TextInputStyle::Paragraph,
                        placeholder: "evil.example, scam.test".to_string(),
                        value: truncate_runes(blocked, 1000),
                        required: false,
                        min_length: None,
                        max_length: Some(1000),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "allowed_domains".to_string(),
                        label: pick(
                            locale,
                            "Allowed Domains (comma-separated)",
                            "İzin Verilen Alan Adları (virgülle)",
                            "Erlaubte Domains (kommagetrennt)",
                        )
                        .to_string(),
                        style: TextInputStyle::Paragraph,
                        placeholder: "docs.example, trusted.org".to_string(),
                        value: truncate_runes(allowed, 1000),
                        required: false,
                        min_length: None,
                        max_length: Some(1000),
                    }],
                },
            ],
            ..Default::default()
        }),
    };
    let _ = client.interaction_respond(interaction, resp).await;
}

async fn open_antiraid_modal(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    s: &SecuritySettings,
    locale: Locale,
) {
    let resp = InteractionResponse {
        kind: InteractionResponseType::Modal,
        data: Some(InteractionResponseData {
            custom_id: format!("{SECURITY_MODAL_PREFIX}antiraid"),
            title: pick(
                locale,
                "Anti-Raid Thresholds",
                "Baskın Koruması Eşikleri",
                "Anti-Raid-Schwellenwerte",
            )
            .to_string(),
            components: vec![
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "min_account_age_days".to_string(),
                        label: pick(
                            locale,
                            "Min Account Age (days, >= 0)",
                            "Min. Hesap Yaşı (gün, >= 0)",
                            "Min. Kontoalter (Tage, >= 0)",
                        )
                        .to_string(),
                        style: TextInputStyle::Short,
                        placeholder: "14".to_string(),
                        value: s.min_account_age_days.to_string(),
                        required: true,
                        min_length: Some(1),
                        max_length: Some(5),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "join_rate_limit".to_string(),
                        label: pick(
                            locale,
                            "Join Rate Limit (joins, >= 1)",
                            "Katılım Hız Sınırı (>= 1)",
                            "Beitritts-Limit (Beitritte, >= 1)",
                        )
                        .to_string(),
                        style: TextInputStyle::Short,
                        placeholder: "10".to_string(),
                        value: s.join_rate_limit.to_string(),
                        required: true,
                        min_length: Some(1),
                        max_length: Some(5),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "join_rate_window_secs".to_string(),
                        label: pick(
                            locale,
                            "Join Rate Window (seconds, >= 1)",
                            "Katılım Penceresi (saniye, >= 1)",
                            "Beitritts-Zeitfenster (Sek., >= 1)",
                        )
                        .to_string(),
                        style: TextInputStyle::Short,
                        placeholder: "10".to_string(),
                        value: s.join_rate_window_secs.to_string(),
                        required: true,
                        min_length: Some(1),
                        max_length: Some(6),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "timeout_secs".to_string(),
                        label: pick(
                            locale,
                            "Timeout Duration (seconds, >= 1)",
                            "Zaman Aşımı Süresi (saniye, >= 1)",
                            "Timeout-Dauer (Sek., >= 1)",
                        )
                        .to_string(),
                        style: TextInputStyle::Short,
                        placeholder: "3600".to_string(),
                        value: s.anti_raid_timeout_secs.to_string(),
                        required: true,
                        min_length: Some(1),
                        max_length: Some(7),
                    }],
                },
            ],
            ..Default::default()
        }),
    };
    let _ = client.interaction_respond(interaction, resp).await;
}

async fn open_antinuke_modal(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    s: &SecuritySettings,
    locale: Locale,
) {
    let resp = InteractionResponse {
        kind: InteractionResponseType::Modal,
        data: Some(InteractionResponseData {
            custom_id: format!("{SECURITY_MODAL_PREFIX}antinuke"),
            title: pick(
                locale,
                "Anti-Nuke & Webhook Thresholds",
                "Anti-Nuke & Webhook Eşikleri",
                "Anti-Nuke- & Webhook-Schwellenwerte",
            )
            .to_string(),
            components: vec![
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "channel_delete".to_string(),
                        label: pick(
                            locale,
                            "Channel Delete (limit/window_s)",
                            "Kanal Silme (sınır/süre_sn)",
                            "Kanal-Löschung (Limit/Fenster_s)",
                        )
                        .to_string(),
                        style: TextInputStyle::Short,
                        placeholder: "3/10".to_string(),
                        value: format!(
                            "{}/{}",
                            s.channel_delete_limit, s.channel_delete_window_secs
                        ),
                        required: true,
                        min_length: Some(3),
                        max_length: Some(20),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "role_delete".to_string(),
                        label: pick(
                            locale,
                            "Role Delete (limit/window_s)",
                            "Rol Silme (sınır/süre_sn)",
                            "Rollen-Löschung (Limit/Fenster_s)",
                        )
                        .to_string(),
                        style: TextInputStyle::Short,
                        placeholder: "3/10".to_string(),
                        value: format!("{}/{}", s.role_delete_limit, s.role_delete_window_secs),
                        required: true,
                        min_length: Some(3),
                        max_length: Some(20),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "ban_kick".to_string(),
                        label: pick(
                            locale,
                            "Ban/Kick (ban/kick/window_s)",
                            "Yasakla/At (ban/kick/süre_sn)",
                            "Bann/Kick (Bann/Kick/Fenster_s)",
                        )
                        .to_string(),
                        style: TextInputStyle::Short,
                        placeholder: "5/5/10".to_string(),
                        value: format!("{}/{}/{}", s.ban_limit, s.kick_limit, s.ban_window_secs),
                        required: true,
                        min_length: Some(5),
                        max_length: Some(30),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "webhook_spam".to_string(),
                        label: pick(
                            locale,
                            "Webhook Spam (mentions/msgs/window_s)",
                            "Webhook Spam (etiket/mesaj/süre_sn)",
                            "Webhook-Spam (Erwähn./Nachr./Sek.)",
                        )
                        .to_string(),
                        style: TextInputStyle::Short,
                        placeholder: "3/5/10".to_string(),
                        value: format!(
                            "{}/{}/{}",
                            s.webhook_spam_mention_limit,
                            s.webhook_spam_msg_limit,
                            s.webhook_spam_window_secs
                        ),
                        required: true,
                        min_length: Some(5),
                        max_length: Some(30),
                    }],
                },
            ],
            ..Default::default()
        }),
    };
    let _ = client.interaction_respond(interaction, resp).await;
}

fn parse_domain_list(raw: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for part in raw.split([',', '\n']) {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        let norm = normalize_domain_entry(trimmed)?;
        if !norm.is_empty() && !out.contains(&norm) {
            out.push(norm);
        }
    }
    Ok(out)
}

fn parse_min_int_loc(
    fields: &HashMap<String, String>,
    key: &str,
    min: i64,
    locale: Locale,
) -> Result<i64, String> {
    let raw = fields.get(key).map(|s| s.trim()).unwrap_or("");
    match raw.parse::<i64>() {
        Ok(v) if v >= min => Ok(v),
        _ => Err(match locale {
            Locale::En => format!("`{key}` must be an integer >= {min}."),
            Locale::Tr => format!("`{key}` >= {min} olan bir tam sayı olmalıdır."),
            Locale::De => format!("`{key}` muss eine Ganzzahl >= {min} sein."),
        }),
    }
}

fn parse_slash_pair_loc(raw: &str, label: &str, locale: Locale) -> Result<(i64, i64), String> {
    let parts: Vec<&str> = raw.split('/').map(str::trim).collect();
    if parts.len() != 2 {
        return Err(match locale {
            Locale::En => format!("`{label}` must use `limit/window_s` format (e.g. `3/10`)."),
            Locale::Tr => format!("`{label}` `limit/window_s` biçiminde olmalıdır (örn. `3/10`)."),
            Locale::De => {
                format!("`{label}` muss das Format `limit/window_s` verwenden (z. B. `3/10`).")
            }
        });
    }
    let a = parts[0]
        .parse::<i64>()
        .ok()
        .filter(|&v| v >= 1)
        .ok_or_else(|| match locale {
            Locale::En => format!("`{label}` limit must be an integer >= 1."),
            Locale::Tr => format!("`{label}` sınırı >= 1 olan bir tam sayı olmalıdır."),
            Locale::De => format!("`{label}`-Limit muss eine Ganzzahl >= 1 sein."),
        })?;
    let b = parts[1]
        .parse::<i64>()
        .ok()
        .filter(|&v| v >= 1)
        .ok_or_else(|| match locale {
            Locale::En => format!("`{label}` window_s must be an integer >= 1."),
            Locale::Tr => format!("`{label}` pencere süresi >= 1 olan bir tam sayı olmalıdır."),
            Locale::De => format!("`{label}`-Zeitfenster muss eine Ganzzahl >= 1 sein."),
        })?;
    Ok((a, b))
}

fn parse_slash_triple_loc(
    raw: &str,
    label: &str,
    locale: Locale,
) -> Result<(i64, i64, i64), String> {
    let parts: Vec<&str> = raw.split('/').map(str::trim).collect();
    if parts.len() != 3 {
        return Err(match locale {
            Locale::En => format!("`{label}` must use `a/b/window_s` format (e.g. `5/5/10`)."),
            Locale::Tr => format!("`{label}` `a/b/window_s` biçiminde olmalıdır (örn. `5/5/10`)."),
            Locale::De => {
                format!("`{label}` muss das Format `a/b/window_s` verwenden (z. B. `5/5/10`).")
            }
        });
    }
    let err_msg = match locale {
        Locale::En => format!("`{label}` values must be integers >= 1."),
        Locale::Tr => format!("`{label}` değerleri >= 1 olan tam sayılar olmalıdır."),
        Locale::De => format!("`{label}`-Werte müssen Ganzzahlen >= 1 sein."),
    };
    let a = parts[0]
        .parse::<i64>()
        .ok()
        .filter(|&v| v >= 1)
        .ok_or_else(|| err_msg.clone())?;
    let b = parts[1]
        .parse::<i64>()
        .ok()
        .filter(|&v| v >= 1)
        .ok_or_else(|| err_msg.clone())?;
    let c = parts[2]
        .parse::<i64>()
        .ok()
        .filter(|&v| v >= 1)
        .ok_or(err_msg)?;
    Ok((a, b, c))
}
