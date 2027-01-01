use std::collections::HashMap;
use std::sync::Arc;

use chrono::Duration as ChronoDuration;

use crate::bot::embed::{sanitize_embed_bounds, status_badge};
use crate::bot::{
    apply_guild_theme, has_permission, is_valid_snowflake, reply_ephemeral, truncate_runes,
    ActionRow, ButtonStyle, Component, DiscordClient, Embed, EmbedField, Interaction,
    InteractionResponse, InteractionResponseData, InteractionResponseType, ModalInputValue,
    Permissions, SelectMenuKind, SelectOption, TextInputStyle, EPHEMERAL_FLAG,
};
use crate::i18n::{pick, Locale};
use crate::moderation::{format_duration, parse_duration};
use crate::store::{EscalationTier, Rule, RuleEscalationPoints, SecuritySettings};

use super::{EscalationService, ESC_MODAL_PREFIX, ESC_UI_PREFIX, MAX_TIMEOUT_SECS};

const BACK_TO_SETTINGS_ID: &str = "settings_ui:nav:overview";

impl EscalationService {
    /// Open or refresh the interactive Escalation Manager panel.
    pub async fn open_panel(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        update: bool,
        notice: &str,
    ) {
        self.open_panel_with_user(client, interaction, update, notice, None)
            .await;
    }

    /// Open or refresh the interactive Escalation Manager panel with an optional inspected member.
    pub async fn open_panel_with_user(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        update: bool,
        notice: &str,
        inspect_user_id: Option<&str>,
    ) {
        let guild_id = &interaction.guild_id;
        let locale = Locale::from_interaction(interaction);
        let settings = match self.security.get_settings(guild_id).await {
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
        let rule_points = match self.escalation.list_rule_points(guild_id).await {
            Ok(r) => r,
            Err(err) => {
                let msg = match locale {
                    Locale::En => format!("Failed to load rule escalation points: {err}"),
                    Locale::Tr => format!("Kural kademeli ceza puanları yüklenemedi: {err}"),
                    Locale::De => {
                        format!("Regel-Eskalationspunkte konnten nicht geladen werden: {err}")
                    }
                };
                reply_ephemeral(client, interaction, &msg).await;
                return;
            }
        };
        let tiers = match self.escalation.list_tiers(guild_id).await {
            Ok(t) => t,
            Err(err) => {
                let msg = match locale {
                    Locale::En => format!("Failed to load escalation tiers: {err}"),
                    Locale::Tr => format!("Kademeli ceza seviyeleri yüklenemedi: {err}"),
                    Locale::De => {
                        format!("Eskalationsstufen konnten nicht geladen werden: {err}")
                    }
                };
                reply_ephemeral(client, interaction, &msg).await;
                return;
            }
        };
        let rules = self.rules.list(guild_id).await.unwrap_or_default();

        let inspected = if let Some(uid) = inspect_user_id {
            match self
                .escalation
                .get_user_points_decayed(
                    guild_id,
                    uid,
                    settings.escalation_decay_per_day,
                    (self.clock)(),
                )
                .await
            {
                Ok(pts) => Some((uid.to_string(), pts)),
                Err(err) => {
                    let msg = match locale {
                        Locale::En => format!("Failed to load member escalation points: {err}"),
                        Locale::Tr => format!("Üye kademeli ceza puanları yüklenemedi: {err}"),
                        Locale::De => {
                            format!(
                                "Mitglieder-Eskalationspunkte konnten nicht geladen werden: {err}"
                            )
                        }
                    };
                    reply_ephemeral(client, interaction, &msg).await;
                    return;
                }
            }
        } else {
            None
        };

        let embed = self
            .build_panel_embed(
                guild_id,
                &settings,
                &rule_points,
                &tiers,
                inspected.as_ref().map(|(u, p)| (u.as_str(), *p)),
                notice,
                locale,
            )
            .await;

        let components = build_panel_components(
            &settings,
            &rules,
            &rule_points,
            &tiers,
            inspect_user_id,
            locale,
        );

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

    /// Handle `esc_ui:` component interactions.
    pub async fn handle_escalation_component(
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
                    "You need Manage Server or Administrator permission to manage escalation.",
                    "Kademeli cezayı yönetmek için Sunucuyu Yönet veya Yönetici iznine ihtiyacınız var.",
                    "Du benötigst die Berechtigung Server verwalten oder Administrator, um die Eskalation zu verwalten.",
                ),
            )
            .await;
            return;
        }
        let Some(data) = interaction.message_component_data() else {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Invalid component interaction.",
                    "Geçersiz bileşen etkileşimi.",
                    "Ungültige Komponenten-Interaktion.",
                ),
            )
            .await;
            return;
        };
        let action = data
            .custom_id
            .strip_prefix(ESC_UI_PREFIX)
            .unwrap_or(&data.custom_id);
        let guild_id = interaction.guild_id.clone();

        if let Some(uid) = action.strip_prefix("reset_user:") {
            if uid.is_empty() || !is_valid_snowflake(uid) {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Invalid target user ID.",
                        "Geçersiz hedef kullanıcı kimliği.",
                        "Ungültige Zielbenutzer-ID.",
                    ),
                )
                .await;
                return;
            }
            if let Err(err) = self
                .escalation
                .set_user_points(&guild_id, uid, 0, (self.clock)())
                .await
            {
                let msg = match locale {
                    Locale::En => format!("Failed to reset user points: {err}"),
                    Locale::Tr => format!("Kullanıcı puanları sıfırlanamadı: {err}"),
                    Locale::De => {
                        format!("Benutzerpunkte konnten nicht zurückgesetzt werden: {err}")
                    }
                };
                reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                return;
            }
            let notice = match locale {
                Locale::En => format!("Reset escalation points for <@{uid}> to **0**."),
                Locale::Tr => {
                    format!("<@{uid}> kademeli ceza puanları **0** olarak sıfırlandı.")
                }
                Locale::De => {
                    format!("Eskalationspunkte für <@{uid}> auf **0** zurückgesetzt.")
                }
            };
            self.open_panel_with_user(client.as_ref(), &interaction, true, &notice, Some(uid))
                .await;
            return;
        }

        match action {
            "toggle" => {
                let mut settings = match self.security.get_settings(&guild_id).await {
                    Ok(s) => s,
                    Err(err) => {
                        let msg = match locale {
                            Locale::En => format!("Failed to load security settings: {err}"),
                            Locale::Tr => format!("Güvenlik ayarları yüklenemedi: {err}"),
                            Locale::De => format!(
                                "Sicherheitseinstellungen konnten nicht geladen werden: {err}"
                            ),
                        };
                        reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                        return;
                    }
                };
                settings.escalation_enabled = !settings.escalation_enabled;
                let enabled = settings.escalation_enabled;
                if let Err(err) = self.security.upsert_settings(settings).await {
                    let msg = match locale {
                        Locale::En => format!("Failed to save escalation config: {err}"),
                        Locale::Tr => format!("Kademeli ceza yapılandırması kaydedilemedi: {err}"),
                        Locale::De => format!(
                            "Eskalationskonfiguration konnte nicht gespeichert werden: {err}"
                        ),
                    };
                    reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                    return;
                }
                let notice = match locale {
                    Locale::En => format!("Escalation is now {}.", status_badge(enabled)),
                    Locale::Tr => {
                        format!("Kademeli ceza şimdi {}.", status_badge_loc(enabled, locale))
                    }
                    Locale::De => {
                        format!(
                            "Eskalation ist jetzt {}.",
                            status_badge_loc(enabled, locale)
                        )
                    }
                };
                self.open_panel(client.as_ref(), &interaction, true, &notice)
                    .await;
            }
            "config_modal" => {
                let settings = match self.security.get_settings(&guild_id).await {
                    Ok(s) => s,
                    Err(err) => {
                        let msg = match locale {
                            Locale::En => format!("Failed to load security settings: {err}"),
                            Locale::Tr => format!("Güvenlik ayarları yüklenemedi: {err}"),
                            Locale::De => format!(
                                "Sicherheitseinstellungen konnten nicht geladen werden: {err}"
                            ),
                        };
                        reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                        return;
                    }
                };
                open_config_modal(client.as_ref(), &interaction, &settings, locale).await;
            }
            "rule_modal" => {
                open_rule_points_modal(client.as_ref(), &interaction, None, None, locale).await;
            }
            "rule_pick" => {
                let Some(raw) = data.values.first() else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "No rule selected.",
                            "Kural seçilmedi.",
                            "Keine Regel ausgewählt.",
                        ),
                    )
                    .await;
                    return;
                };
                let Ok(rule_num) = raw.trim().parse::<i64>() else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Invalid rule number.",
                            "Geçersiz kural numarası.",
                            "Ungültige Regelnummer.",
                        ),
                    )
                    .await;
                    return;
                };
                let current_pts = self
                    .escalation
                    .get_rule_points(&guild_id, rule_num)
                    .await
                    .ok()
                    .flatten();
                open_rule_points_modal(
                    client.as_ref(),
                    &interaction,
                    Some(rule_num),
                    current_pts,
                    locale,
                )
                .await;
            }
            "tier_modal" => {
                open_add_tier_modal(client.as_ref(), &interaction, locale).await;
            }
            "remove_tier" => {
                let Some(raw) = data.values.first() else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "No tier selected.",
                            "Seviye seçilmedi.",
                            "Keine Stufe ausgewählt.",
                        ),
                    )
                    .await;
                    return;
                };
                let Ok(threshold) = raw.trim().parse::<i64>() else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Invalid tier threshold.",
                            "Geçersiz seviye eşiği.",
                            "Ungültige Stufenschwelle.",
                        ),
                    )
                    .await;
                    return;
                };
                match self.escalation.remove_tier(&guild_id, threshold).await {
                    Ok(true) => {
                        let notice = match locale {
                            Locale::En => {
                                format!("Removed escalation tier at **{threshold}** points.")
                            }
                            Locale::Tr => format!(
                                "**{threshold}** puandaki kademeli ceza seviyesi kaldırıldı."
                            ),
                            Locale::De => {
                                format!("Eskalationsstufe bei **{threshold}** Punkten entfernt.")
                            }
                        };
                        self.open_panel(client.as_ref(), &interaction, true, &notice)
                            .await;
                    }
                    Ok(false) => {
                        let notice = match locale {
                            Locale::En => {
                                format!("No escalation tier exists at **{threshold}** points.")
                            }
                            Locale::Tr => {
                                format!("**{threshold}** puanda kademeli ceza seviyesi bulunmuyor.")
                            }
                            Locale::De => format!(
                                "Keine Eskalationsstufe bei **{threshold}** Punkten vorhanden."
                            ),
                        };
                        self.open_panel(client.as_ref(), &interaction, true, &notice)
                            .await;
                    }
                    Err(err) => {
                        let msg = match locale {
                            Locale::En => format!("Failed to remove escalation tier: {err}"),
                            Locale::Tr => format!("Kademeli ceza seviyesi kaldırılamadı: {err}"),
                            Locale::De => {
                                format!("Eskalationsstufe konnte nicht entfernt werden: {err}")
                            }
                        };
                        reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                    }
                }
            }
            "inspect_user" => {
                let Some(uid) = data.values.first() else {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "No user selected.",
                            "Kullanıcı seçilmedi.",
                            "Kein Benutzer ausgewählt.",
                        ),
                    )
                    .await;
                    return;
                };
                self.open_panel_with_user(client.as_ref(), &interaction, true, "", Some(uid))
                    .await;
            }
            "refresh" => {
                self.open_panel(client.as_ref(), &interaction, true, "")
                    .await;
            }
            _ => {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Unknown escalation action.",
                        "Bilinmeyen kademeli ceza işlemi.",
                        "Unbekannte Eskalationsaktion.",
                    ),
                )
                .await;
            }
        }
    }

    /// Handle `esc_modal:` modal submissions.
    pub async fn handle_escalation_modal(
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
                    "You need Manage Server or Administrator permission to manage escalation.",
                    "Kademeli cezayı yönetmek için Sunucuyu Yönet veya Yönetici iznine ihtiyacınız var.",
                    "Du benötigst die Berechtigung Server verwalten oder Administrator, um die Eskalation zu verwalten.",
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
            .strip_prefix(ESC_MODAL_PREFIX)
            .unwrap_or(&data.custom_id);
        let fields = modal_field_values(&data.components);
        let guild_id = interaction.guild_id.clone();

        if action == "config" {
            self.submit_config_modal(client.as_ref(), &interaction, &guild_id, &fields, locale)
                .await;
            return;
        }
        if action == "rule_pts" || action.starts_with("rule_pts:") {
            let preset_rule = action
                .strip_prefix("rule_pts:")
                .and_then(|s| s.trim().parse::<i64>().ok());
            self.submit_rule_pts_modal(
                client.as_ref(),
                &interaction,
                &guild_id,
                preset_rule,
                &fields,
                locale,
            )
            .await;
            return;
        }
        if action == "add_tier" {
            self.submit_add_tier_modal(client.as_ref(), &interaction, &guild_id, &fields, locale)
                .await;
            return;
        }

        reply_ephemeral(
            client.as_ref(),
            &interaction,
            pick(
                locale,
                "Unknown escalation modal submission.",
                "Bilinmeyen kademeli ceza form gönderimi.",
                "Unbekannte Eskalations-Formularübermittlung.",
            ),
        )
        .await;
    }

    async fn submit_config_modal(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        guild_id: &str,
        fields: &HashMap<String, String>,
        locale: Locale,
    ) {
        let decay_raw = fields.get("decay_per_day").map(|s| s.trim()).unwrap_or("");
        let decay: i64 = match decay_raw.parse::<i64>() {
            Ok(v) if v >= 0 => v,
            _ => {
                reply_ephemeral(
                    client,
                    interaction,
                    pick(
                        locale,
                        "decay_per_day must be >= 0.",
                        "decay_per_day >= 0 olmalıdır.",
                        "decay_per_day muss >= 0 sein.",
                    ),
                )
                .await;
                return;
            }
        };

        let rule_raw = fields
            .get("default_rule_number")
            .map(|s| s.trim())
            .unwrap_or("");
        let default_rule = if rule_raw.is_empty() {
            None
        } else {
            let rn = match rule_raw.parse::<i64>() {
                Ok(v) if v >= 1 => v,
                _ => {
                    reply_ephemeral(
                        client,
                        interaction,
                        pick(
                            locale,
                            "default_rule_number must be >= 1.",
                            "default_rule_number >= 1 olmalıdır.",
                            "default_rule_number muss >= 1 sein.",
                        ),
                    )
                    .await;
                    return;
                }
            };
            if let Err(err) = self.validate_rule_exists(guild_id, rn, locale).await {
                reply_ephemeral(client, interaction, &err).await;
                return;
            }
            Some(rn)
        };

        let mut settings = match self.security.get_settings(guild_id).await {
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
        settings.escalation_decay_per_day = decay;
        settings.default_filter_rule_number = default_rule;

        if let Err(err) = self.security.upsert_settings(settings).await {
            let msg = match locale {
                Locale::En => format!("Failed to save escalation config: {err}"),
                Locale::Tr => format!("Kademeli ceza yapılandırması kaydedilemedi: {err}"),
                Locale::De => {
                    format!("Eskalationskonfiguration konnte nicht gespeichert werden: {err}")
                }
            };
            reply_ephemeral(client, interaction, &msg).await;
            return;
        }

        let rule_str = default_rule
            .map(|r| format!("#{r}"))
            .unwrap_or_else(|| pick(locale, "none", "yok", "keine").to_string());
        let notice = match locale {
            Locale::En => {
                format!("Updated config: decay `{decay}` pts/day, default rule `{rule_str}`.")
            }
            Locale::Tr => format!(
                "Yapılandırma güncellendi: düşüş `{decay}` puan/gün, varsayılan kural `{rule_str}`."
            ),
            Locale::De => format!(
                "Konfiguration aktualisiert: Abbau `{decay}` Pkt./Tag, Standardregel `{rule_str}`."
            ),
        };
        self.open_panel(client, interaction, true, &notice).await;
    }

    async fn submit_rule_pts_modal(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        guild_id: &str,
        preset_rule: Option<i64>,
        fields: &HashMap<String, String>,
        locale: Locale,
    ) {
        let rule_number = match preset_rule {
            Some(rn) => rn,
            None => {
                let raw = fields.get("rule_number").map(|s| s.trim()).unwrap_or("");
                match raw.parse::<i64>() {
                    Ok(v) if v >= 1 => v,
                    _ => {
                        reply_ephemeral(
                            client,
                            interaction,
                            pick(
                                locale,
                                "rule_number must be >= 1.",
                                "rule_number >= 1 olmalıdır.",
                                "rule_number muss >= 1 sein.",
                            ),
                        )
                        .await;
                        return;
                    }
                }
            }
        };
        if rule_number < 1 {
            reply_ephemeral(
                client,
                interaction,
                pick(
                    locale,
                    "rule_number must be >= 1.",
                    "rule_number >= 1 olmalıdır.",
                    "rule_number muss >= 1 sein.",
                ),
            )
            .await;
            return;
        }

        let pts_raw = fields.get("points").map(|s| s.trim()).unwrap_or("");
        let points = match pts_raw.parse::<i64>() {
            Ok(v) if v >= 0 => v,
            _ => {
                reply_ephemeral(
                    client,
                    interaction,
                    pick(
                        locale,
                        "points must be >= 0.",
                        "points >= 0 olmalıdır.",
                        "points muss >= 0 sein.",
                    ),
                )
                .await;
                return;
            }
        };

        if let Err(err) = self
            .validate_rule_exists(guild_id, rule_number, locale)
            .await
        {
            reply_ephemeral(client, interaction, &err).await;
            return;
        }

        if let Err(err) = self
            .escalation
            .set_rule_points(guild_id, rule_number, points)
            .await
        {
            let msg = match locale {
                Locale::En => format!("Failed to save rule escalation points: {err}"),
                Locale::Tr => format!("Kural kademeli ceza puanları kaydedilemedi: {err}"),
                Locale::De => {
                    format!("Regel-Eskalationspunkte konnten nicht gespeichert werden: {err}")
                }
            };
            reply_ephemeral(client, interaction, &msg).await;
            return;
        }

        let notice = match locale {
            Locale::En => {
                format!("Rule **#{rule_number}** now awards **{points}** escalation points.")
            }
            Locale::Tr => {
                format!("Kural **#{rule_number}** artık **{points}** kademeli ceza puanı veriyor.")
            }
            Locale::De => {
                format!("Regel **#{rule_number}** vergibt nun **{points}** Eskalationspunkte.")
            }
        };
        self.open_panel(client, interaction, true, &notice).await;
    }

    async fn submit_add_tier_modal(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        guild_id: &str,
        fields: &HashMap<String, String>,
        locale: Locale,
    ) {
        let thresh_raw = fields
            .get("threshold_points")
            .map(|s| s.trim())
            .unwrap_or("");
        let threshold_points = match thresh_raw.parse::<i64>() {
            Ok(v) if v >= 1 => v,
            _ => {
                reply_ephemeral(
                    client,
                    interaction,
                    pick(
                        locale,
                        "threshold_points must be >= 1.",
                        "threshold_points >= 1 olmalıdır.",
                        "threshold_points muss >= 1 sein.",
                    ),
                )
                .await;
                return;
            }
        };

        let action = fields
            .get("action")
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();
        let duration_raw = fields.get("duration").map(|s| s.trim()).unwrap_or("");
        let rule_raw = fields.get("rule_number").map(|s| s.trim()).unwrap_or("");

        let rule_number = if rule_raw.is_empty() {
            None
        } else {
            match rule_raw.parse::<i64>() {
                Ok(v) if v >= 1 => Some(v),
                _ => {
                    reply_ephemeral(
                        client,
                        interaction,
                        pick(
                            locale,
                            "rule_number must be >= 1.",
                            "rule_number >= 1 olmalıdır.",
                            "rule_number muss >= 1 sein.",
                        ),
                    )
                    .await;
                    return;
                }
            }
        };

        let mut duration_secs: i64 = 0;
        match action.as_str() {
            "warn" | "jail" => {}
            "timeout" => {
                if duration_raw.is_empty() {
                    reply_ephemeral(
                        client,
                        interaction,
                        pick(
                            locale,
                            "duration is required for timeout tier (e.g. 10m, 2h, 1d).",
                            "timeout seviyesi için duration gereklidir (örn. 10m, 2h, 1d).",
                            "duration ist für eine Timeout-Stufe erforderlich (z.B. 10m, 2h, 1d).",
                        ),
                    )
                    .await;
                    return;
                }
                let dur = match parse_duration(duration_raw) {
                    Ok(d) => d,
                    Err(e) => {
                        let msg = match locale {
                            Locale::En => format!("Invalid timeout duration: {e}"),
                            Locale::Tr => format!("Geçersiz zamanaşımı süresi: {e}"),
                            Locale::De => format!("Ungültige Timeout-Dauer: {e}"),
                        };
                        reply_ephemeral(client, interaction, &msg).await;
                        return;
                    }
                };
                let secs = dur.num_seconds();
                if secs <= 0 || secs > MAX_TIMEOUT_SECS {
                    reply_ephemeral(
                        client,
                        interaction,
                        pick(
                            locale,
                            "Timeout duration must be between 1s and 28d.",
                            "Zamanaşımı süresi 1s ile 28d arasında olmalıdır.",
                            "Die Timeout-Dauer muss zwischen 1s und 28d liegen.",
                        ),
                    )
                    .await;
                    return;
                }
                duration_secs = secs;
            }
            "rule_ban" => {
                let Some(rn) = rule_number else {
                    reply_ephemeral(
                        client,
                        interaction,
                        pick(
                            locale,
                            "rule_number is required for action `rule_ban`.",
                            "`rule_ban` işlemi için rule_number gereklidir.",
                            "rule_number ist für die Aktion `rule_ban` erforderlich.",
                        ),
                    )
                    .await;
                    return;
                };
                if let Err(err) = self.validate_rule_exists(guild_id, rn, locale).await {
                    reply_ephemeral(client, interaction, &err).await;
                    return;
                }
            }
            _ => {
                reply_ephemeral(
                    client,
                    interaction,
                    pick(
                        locale,
                        "Invalid action. Expected one of: warn, timeout, jail, rule_ban.",
                        "Geçersiz işlem. Beklenenler: warn, timeout, jail, rule_ban.",
                        "Ungültige Aktion. Erwartet: warn, timeout, jail, rule_ban.",
                    ),
                )
                .await;
                return;
            }
        }

        if action != "rule_ban" {
            if let Some(rn) = rule_number {
                if let Err(err) = self.validate_rule_exists(guild_id, rn, locale).await {
                    reply_ephemeral(client, interaction, &err).await;
                    return;
                }
            }
        }

        if let Err(err) = self
            .escalation
            .upsert_tier(
                guild_id,
                threshold_points,
                &action,
                duration_secs,
                rule_number,
            )
            .await
        {
            let msg = match locale {
                Locale::En => format!("Failed to save escalation tier: {err}"),
                Locale::Tr => format!("Kademeli ceza seviyesi kaydedilemedi: {err}"),
                Locale::De => format!("Eskalationsstufe konnte nicht gespeichert werden: {err}"),
            };
            reply_ephemeral(client, interaction, &msg).await;
            return;
        }

        let extra = format_tier_extra(&action, duration_secs, rule_number, locale);
        let notice = match locale {
            Locale::En => format!(
                "Saved escalation tier at **{threshold_points}** points -> `{action}`{extra}."
            ),
            Locale::Tr => format!(
                "**{threshold_points}** puanda kademeli ceza seviyesi kaydedildi -> `{action}`{extra}."
            ),
            Locale::De => format!(
                "Eskalationsstufe bei **{threshold_points}** Punkten gespeichert -> `{action}`{extra}."
            ),
        };
        self.open_panel(client, interaction, true, &notice).await;
    }

    #[allow(clippy::too_many_arguments)]
    async fn build_panel_embed(
        &self,
        guild_id: &str,
        settings: &SecuritySettings,
        rule_points: &[RuleEscalationPoints],
        tiers: &[EscalationTier],
        inspected: Option<(&str, i64)>,
        notice: &str,
        locale: Locale,
    ) -> Embed {
        let prefix = if notice.is_empty() {
            String::new()
        } else {
            format!("> {notice}\n\n")
        };
        let description = format!(
            "{prefix}{}",
            pick(
                locale,
                "Configure rule infraction points, daily decay, and automatic punishment tiers.",
                "Kural ihlal puanlarını, günlük düşüşü ve otomatik ceza seviyelerini yapılandırın.",
                "Konfiguriere Regelverstoßpunkte, täglichen Abbau und automatische Strafstufen.",
            )
        );

        let default_rule_val = settings
            .default_filter_rule_number
            .map(|r| format!("🟢 #{r}"))
            .unwrap_or_else(|| {
                pick(
                    locale,
                    "⚪ Not set",
                    "⚪ Ayarlanmadı",
                    "⚪ Nicht festgelegt",
                )
                .to_string()
            });

        let rule_points_val = if rule_points.is_empty() {
            pick(
                locale,
                "⚪ None configured",
                "⚪ Yapılandırılmadı",
                "⚪ Keine konfiguriert",
            )
            .to_string()
        } else {
            let lines: Vec<String> = rule_points
                .iter()
                .map(|rp| {
                    format!(
                        "• {} **#{}**: **{}** {}",
                        pick(locale, "Rule", "Kural", "Regel"),
                        rp.rule_number,
                        rp.points,
                        pick(locale, "pts", "puan", "Pkt.")
                    )
                })
                .collect();
            truncate_runes(&lines.join("\n"), 1024)
        };

        let tiers_val = if tiers.is_empty() {
            pick(
                locale,
                "⚪ None configured",
                "⚪ Yapılandırılmadı",
                "⚪ Keine konfiguriert",
            )
            .to_string()
        } else {
            let lines: Vec<String> = tiers
                .iter()
                .map(|t| {
                    let extra =
                        format_tier_extra(&t.action, t.duration_secs, t.rule_number, locale);
                    format!(
                        "• **{}** {} → `{}`{extra}",
                        t.threshold_points,
                        pick(locale, "pts", "puan", "Pkt."),
                        t.action
                    )
                })
                .collect();
            truncate_runes(&lines.join("\n"), 1024)
        };

        let mut fields = vec![
            EmbedField {
                name: pick(locale, "Status", "Durum", "Status").to_string(),
                value: status_badge_loc(settings.escalation_enabled, locale).to_string(),
                inline: true,
            },
            EmbedField {
                name: pick(locale, "Decay", "Düşüş", "Abbau").to_string(),
                value: format!(
                    "{} {}",
                    settings.escalation_decay_per_day,
                    pick(locale, "pts/day", "puan/gün", "Pkt./Tag")
                ),
                inline: true,
            },
            EmbedField {
                name: pick(
                    locale,
                    "Default Filter Rule",
                    "Varsayılan Filtre Kuralı",
                    "Standard-Filterregel",
                )
                .to_string(),
                value: default_rule_val,
                inline: true,
            },
            EmbedField {
                name: pick(locale, "Rule Points", "Kural Puanları", "Regelpunkte").to_string(),
                value: rule_points_val,
                inline: false,
            },
            EmbedField {
                name: pick(locale, "Punishment Tiers", "Ceza Seviyeleri", "Strafstufen")
                    .to_string(),
                value: tiers_val,
                inline: false,
            },
        ];

        if let Some((uid, pts)) = inspected {
            let next_str = match (locale, tiers.iter().find(|t| t.threshold_points > pts)) {
                (Locale::En, Some(t)) => {
                    format!("Next tier: `{}` at {} pts", t.action, t.threshold_points)
                }
                (Locale::En, None) if !tiers.is_empty() => "At or above maximum tier.".to_string(),
                (Locale::En, None) => "No tiers configured.".to_string(),
                (Locale::Tr, Some(t)) => {
                    format!(
                        "Sonraki seviye: `{}` ({} puan)",
                        t.action, t.threshold_points
                    )
                }
                (Locale::Tr, None) if !tiers.is_empty() => {
                    "Maksimum seviyede veya üzerinde.".to_string()
                }
                (Locale::Tr, None) => "Yapılandırılmış seviye yok.".to_string(),
                (Locale::De, Some(t)) => {
                    format!(
                        "Nächste Stufe: `{}` bei {} Pkt.",
                        t.action, t.threshold_points
                    )
                }
                (Locale::De, None) if !tiers.is_empty() => {
                    "Auf oder über der höchsten Stufe.".to_string()
                }
                (Locale::De, None) => "Keine Stufen konfiguriert.".to_string(),
            };
            let val = match locale {
                Locale::En => format!("<@{uid}>: **{pts}** decayed points\n{next_str}"),
                Locale::Tr => format!("<@{uid}>: **{pts}** güncel puan\n{next_str}"),
                Locale::De => format!("<@{uid}>: **{pts}** verfallene Punkte\n{next_str}"),
            };
            fields.push(EmbedField {
                name: pick(
                    locale,
                    "Inspected Member",
                    "İncelenen Üye",
                    "Überprüftes Mitglied",
                )
                .to_string(),
                value: val,
                inline: false,
            });
        }

        let mut embed = Embed {
            title: pick(
                locale,
                "Escalation — Manager",
                "Kademeli Ceza — Yönetici",
                "Eskalation — Verwaltung",
            )
            .to_string(),
            description,
            fields,
            ..Default::default()
        };

        if let Some(guilds) = &self.guilds {
            if let Ok(theme) = guilds.get(guild_id).await {
                apply_guild_theme(
                    &mut embed,
                    &theme.embed_color,
                    &theme.embed_footer,
                    self.default_embed_color,
                );
            } else {
                apply_guild_theme(&mut embed, "", "", self.default_embed_color);
            }
        } else {
            apply_guild_theme(&mut embed, "", "", self.default_embed_color);
        }

        sanitize_embed_bounds(&mut embed);
        embed
    }
}

fn build_panel_components(
    settings: &SecuritySettings,
    rules: &[Rule],
    rule_points: &[RuleEscalationPoints],
    tiers: &[EscalationTier],
    inspect_user_id: Option<&str>,
    locale: Locale,
) -> Vec<ActionRow> {
    let mut rows = Vec::new();

    // Row 1: Remove tier select (if tiers 1..=25)
    if !tiers.is_empty() {
        let options: Vec<SelectOption> = tiers
            .iter()
            .take(25)
            .map(|t| {
                let extra = format_tier_extra(&t.action, t.duration_secs, t.rule_number, locale);
                SelectOption {
                    label: truncate_runes(
                        &format!(
                            "{} {} -> {}{extra}",
                            t.threshold_points,
                            pick(locale, "pts", "puan", "Pkt."),
                            t.action
                        ),
                        100,
                    ),
                    value: t.threshold_points.to_string(),
                    description: pick(
                        locale,
                        "Remove this punishment tier",
                        "Bu ceza seviyesini kaldır",
                        "Diese Strafstufe entfernen",
                    )
                    .to_string(),
                    default: false,
                }
            })
            .collect();
        rows.push(ActionRow {
            components: vec![Component::SelectMenu {
                kind: SelectMenuKind::String,
                custom_id: format!("{ESC_UI_PREFIX}remove_tier"),
                placeholder: pick(
                    locale,
                    "Remove a punishment tier...",
                    "Bir ceza seviyesini kaldır...",
                    "Strafstufe entfernen...",
                )
                .to_string(),
                min_values: Some(1),
                max_values: Some(1),
                options,
                channel_types: vec![],
                disabled: false,
            }],
        });
    }

    // Row 2: Pick rule to edit points (if server rules 1..=25)
    if !rules.is_empty() {
        let pts_map: HashMap<i64, i64> = rule_points
            .iter()
            .map(|rp| (rp.rule_number, rp.points))
            .collect();
        let options: Vec<SelectOption> = rules
            .iter()
            .take(25)
            .map(|r| {
                let pts = pts_map.get(&r.number).copied().unwrap_or(0);
                SelectOption {
                    label: truncate_runes(
                        &format!(
                            "{} #{} ({pts} {})",
                            pick(locale, "Rule", "Kural", "Regel"),
                            r.number,
                            pick(locale, "pts", "puan", "Pkt.")
                        ),
                        100,
                    ),
                    value: r.number.to_string(),
                    description: truncate_runes(&r.text, 100),
                    default: false,
                }
            })
            .collect();
        rows.push(ActionRow {
            components: vec![Component::SelectMenu {
                kind: SelectMenuKind::String,
                custom_id: format!("{ESC_UI_PREFIX}rule_pick"),
                placeholder: pick(
                    locale,
                    "Select a rule to set points...",
                    "Puan ayarlamak için kural seç...",
                    "Regel für Punkte auswählen...",
                )
                .to_string(),
                min_values: Some(1),
                max_values: Some(1),
                options,
                channel_types: vec![],
                disabled: false,
            }],
        });
    }

    // Row 3: Native UserSelectMenu to inspect a member
    rows.push(ActionRow {
        components: vec![Component::SelectMenu {
            kind: SelectMenuKind::User,
            custom_id: format!("{ESC_UI_PREFIX}inspect_user"),
            placeholder: pick(
                locale,
                "Inspect a member's decayed points...",
                "Bir üyenin güncel puanlarını incele...",
                "Verfallene Punkte eines Mitglieds prüfen...",
            )
            .to_string(),
            min_values: Some(1),
            max_values: Some(1),
            options: vec![],
            channel_types: vec![],
            disabled: false,
        }],
    });

    // Row 4: Action buttons
    let toggle_label = if settings.escalation_enabled {
        pick(
            locale,
            "Escalation: ON",
            "Kademeli Ceza: AÇIK",
            "Eskalation: AN",
        )
    } else {
        pick(
            locale,
            "Escalation: OFF",
            "Kademeli Ceza: KAPALI",
            "Eskalation: AUS",
        )
    };
    let toggle_style = if settings.escalation_enabled {
        ButtonStyle::Success
    } else {
        ButtonStyle::Secondary
    };
    rows.push(ActionRow {
        components: vec![
            Component::Button {
                custom_id: format!("{ESC_UI_PREFIX}toggle"),
                label: toggle_label.to_string(),
                style: toggle_style,
                disabled: false,
                url: None,
            },
            Component::Button {
                custom_id: format!("{ESC_UI_PREFIX}config_modal"),
                label: pick(locale, "Edit Config", "Yapılandır", "Konfigurieren").to_string(),
                style: ButtonStyle::Primary,
                disabled: false,
                url: None,
            },
            Component::Button {
                custom_id: format!("{ESC_UI_PREFIX}rule_modal"),
                label: pick(
                    locale,
                    "Set Rule Points",
                    "Kural Puanı Ayarla",
                    "Regelpunkte festlegen",
                )
                .to_string(),
                style: ButtonStyle::Primary,
                disabled: false,
                url: None,
            },
            Component::Button {
                custom_id: format!("{ESC_UI_PREFIX}tier_modal"),
                label: pick(
                    locale,
                    "Add / Edit Tier",
                    "Seviye Ekle / Düzenle",
                    "Stufe hinzufügen / ändern",
                )
                .to_string(),
                style: ButtonStyle::Primary,
                disabled: false,
                url: None,
            },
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
            },
        ],
    });

    // Row 5 (only when inspecting a user)
    if let Some(uid) = inspect_user_id {
        rows.push(ActionRow {
            components: vec![
                Component::Button {
                    custom_id: format!("{ESC_UI_PREFIX}reset_user:{uid}"),
                    label: pick(
                        locale,
                        "Reset Points",
                        "Puanları Sıfırla",
                        "Punkte zurücksetzen",
                    )
                    .to_string(),
                    style: ButtonStyle::Danger,
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    custom_id: format!("{ESC_UI_PREFIX}refresh"),
                    label: pick(
                        locale,
                        "Clear Inspection",
                        "İncelemeyi Temizle",
                        "Prüfung leeren",
                    )
                    .to_string(),
                    style: ButtonStyle::Secondary,
                    disabled: false,
                    url: None,
                },
            ],
        });
    }

    rows
}

async fn open_config_modal(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    settings: &SecuritySettings,
    locale: Locale,
) {
    let resp = InteractionResponse {
        kind: InteractionResponseType::Modal,
        data: Some(InteractionResponseData {
            custom_id: format!("{ESC_MODAL_PREFIX}config"),
            title: pick(
                locale,
                "Escalation Configuration",
                "Kademeli Ceza Yapılandırması",
                "Eskalationskonfiguration",
            )
            .to_string(),
            components: vec![
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "decay_per_day".to_string(),
                        label: pick(
                            locale,
                            "Decay Points Per Day (>= 0)",
                            "Günlük Düşüş Puanı (>= 0)",
                            "Abbau-Punkte pro Tag (>= 0)",
                        )
                        .to_string(),
                        style: TextInputStyle::Short,
                        placeholder: pick(locale, "e.g. 5", "örn. 5", "z.B. 5").to_string(),
                        value: settings.escalation_decay_per_day.to_string(),
                        required: true,
                        min_length: Some(1),
                        max_length: Some(6),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "default_rule_number".to_string(),
                        label: pick(
                            locale,
                            "Default Filter Rule # (optional)",
                            "Varsayılan Filtre Kural # (isteğe bağlı)",
                            "Standard-Filterregel # (optional)",
                        )
                        .to_string(),
                        style: TextInputStyle::Short,
                        placeholder: pick(
                            locale,
                            "e.g. 1 (leave blank to keep/clear)",
                            "örn. 1 (boş bırakılabilir)",
                            "z.B. 1 (leer lassen zum Behalten/Leeren)",
                        )
                        .to_string(),
                        value: settings
                            .default_filter_rule_number
                            .map(|r| r.to_string())
                            .unwrap_or_default(),
                        required: false,
                        min_length: None,
                        max_length: Some(5),
                    }],
                },
            ],
            ..Default::default()
        }),
    };
    let _ = client.interaction_respond(interaction, resp).await;
}

async fn open_rule_points_modal(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    preset_rule: Option<i64>,
    current_points: Option<i64>,
    locale: Locale,
) {
    let (custom_id, title, mut rows) = match preset_rule {
        Some(rn) => (
            format!("{ESC_MODAL_PREFIX}rule_pts:{rn}"),
            match locale {
                Locale::En => format!("Rule #{rn} Escalation Points"),
                Locale::Tr => format!("Kural #{rn} Puan Ayarı"),
                Locale::De => format!("Regel #{rn} Eskalationspunkte"),
            },
            Vec::new(),
        ),
        None => (
            format!("{ESC_MODAL_PREFIX}rule_pts"),
            pick(
                locale,
                "Set Rule Escalation Points",
                "Kural Puanı Ayarla",
                "Regelpunkte festlegen",
            )
            .to_string(),
            vec![ActionRow {
                components: vec![Component::TextInput {
                    custom_id: "rule_number".to_string(),
                    label: pick(
                        locale,
                        "Rule Number (>= 1)",
                        "Kural Numarası (>= 1)",
                        "Regelnummer (>= 1)",
                    )
                    .to_string(),
                    style: TextInputStyle::Short,
                    placeholder: pick(locale, "e.g. 1", "örn. 1", "z.B. 1").to_string(),
                    value: String::new(),
                    required: true,
                    min_length: Some(1),
                    max_length: Some(5),
                }],
            }],
        ),
    };

    rows.push(ActionRow {
        components: vec![Component::TextInput {
            custom_id: "points".to_string(),
            label: pick(
                locale,
                "Points Per Violation (>= 0)",
                "İhlal Başına Puan (>= 0)",
                "Punkte pro Verstoß (>= 0)",
            )
            .to_string(),
            style: TextInputStyle::Short,
            placeholder: pick(locale, "e.g. 10", "örn. 10", "z.B. 10").to_string(),
            value: current_points.map(|p| p.to_string()).unwrap_or_default(),
            required: true,
            min_length: Some(1),
            max_length: Some(6),
        }],
    });

    let resp = InteractionResponse {
        kind: InteractionResponseType::Modal,
        data: Some(InteractionResponseData {
            custom_id,
            title,
            components: rows,
            ..Default::default()
        }),
    };
    let _ = client.interaction_respond(interaction, resp).await;
}

async fn open_add_tier_modal(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    locale: Locale,
) {
    let resp = InteractionResponse {
        kind: InteractionResponseType::Modal,
        data: Some(InteractionResponseData {
            custom_id: format!("{ESC_MODAL_PREFIX}add_tier"),
            title: pick(
                locale,
                "Add / Edit Escalation Tier",
                "Seviye Ekle / Düzenle",
                "Stufe hinzufügen / ändern",
            )
            .to_string(),
            components: vec![
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "threshold_points".to_string(),
                        label: pick(
                            locale,
                            "Threshold Points (>= 1)",
                            "Eşik Puanı (>= 1)",
                            "Schwellenpunkte (>= 1)",
                        )
                        .to_string(),
                        style: TextInputStyle::Short,
                        placeholder: pick(locale, "e.g. 20", "örn. 20", "z.B. 20").to_string(),
                        value: String::new(),
                        required: true,
                        min_length: Some(1),
                        max_length: Some(6),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "action".to_string(),
                        label: pick(
                            locale,
                            "Action (warn/timeout/jail/rule_ban)",
                            "İşlem (warn/timeout/jail/rule_ban)",
                            "Aktion (warn/timeout/jail/rule_ban)",
                        )
                        .to_string(),
                        style: TextInputStyle::Short,
                        placeholder: pick(
                            locale,
                            "warn, timeout, jail, or rule_ban",
                            "warn, timeout, jail veya rule_ban",
                            "warn, timeout, jail oder rule_ban",
                        )
                        .to_string(),
                        value: String::new(),
                        required: true,
                        min_length: Some(4),
                        max_length: Some(16),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "duration".to_string(),
                        label: pick(
                            locale,
                            "Timeout Duration (e.g. 10m, 1h, 1d)",
                            "Zamanaşımı Süresi (örn. 10m, 1h, 1d)",
                            "Timeout-Dauer (z.B. 10m, 1h, 1d)",
                        )
                        .to_string(),
                        style: TextInputStyle::Short,
                        placeholder: pick(
                            locale,
                            "Required for timeout (1s..=28d)",
                            "timeout için gerekli (1s..=28d)",
                            "Erforderlich für Timeout (1s..=28d)",
                        )
                        .to_string(),
                        value: String::new(),
                        required: false,
                        min_length: None,
                        max_length: Some(20),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "rule_number".to_string(),
                        label: pick(
                            locale,
                            "Rule # (required for rule_ban)",
                            "Kural # (rule_ban için gerekli)",
                            "Regel # (erforderlich für rule_ban)",
                        )
                        .to_string(),
                        style: TextInputStyle::Short,
                        placeholder: pick(locale, "e.g. 1", "örn. 1", "z.B. 1").to_string(),
                        value: String::new(),
                        required: false,
                        min_length: None,
                        max_length: Some(5),
                    }],
                },
            ],
            ..Default::default()
        }),
    };
    let _ = client.interaction_respond(interaction, resp).await;
}

fn format_tier_extra(
    action: &str,
    duration_secs: i64,
    rule_number: Option<i64>,
    locale: Locale,
) -> String {
    match action {
        "timeout" => format!(
            " ({})",
            format_duration(ChronoDuration::seconds(duration_secs))
        ),
        "rule_ban" => format!(
            " ({} #{})",
            pick(locale, "Rule", "Kural", "Regel"),
            rule_number.unwrap_or(0)
        ),
        _ => String::new(),
    }
}

fn status_badge_loc(enabled: bool, locale: Locale) -> &'static str {
    match locale {
        Locale::En => status_badge(enabled),
        Locale::Tr => {
            if enabled {
                "🟢 Etkin"
            } else {
                "⚪ Devre Dışı"
            }
        }
        Locale::De => {
            if enabled {
                "🟢 Aktiv"
            } else {
                "⚪ Deaktiviert"
            }
        }
    }
}

fn modal_field_values(rows: &[Vec<ModalInputValue>]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for row in rows {
        for item in row {
            out.insert(item.custom_id.clone(), item.value.clone());
        }
    }
    out
}
