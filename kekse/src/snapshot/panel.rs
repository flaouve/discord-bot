use std::collections::HashMap;
use std::sync::Arc;

use crate::bot::embed::sanitize_embed_bounds;
use crate::bot::{
    apply_guild_theme, check_invoker_admin_or_owner, defer_ephemeral, invoker_id, reply_ephemeral,
    reply_or_edit, truncate_runes, ActionRow, ButtonStyle, ChannelType, Component, DiscordClient,
    Embed, EmbedField, Interaction, InteractionResponse, InteractionResponseData,
    InteractionResponseType, ModalInputValue, SelectMenuKind, SelectOption, TextInputStyle,
    EPHEMERAL_FLAG,
};
use crate::i18n::{pick, Locale};
use crate::store::{SnapshotPeriod, SnapshotQuota, SnapshotSummary};

use super::templates::{
    all_templates, custom_template_display_name, find_template, is_everyone_or_target_role,
    TemplateApplyPayload, TemplateDefinition, TEMPLATE_CONFIRM_ACTION,
};
use super::{
    parse_template_code, DiscordTemplateData, SnapshotRestorePayload, SnapshotService,
    TemplateService, SNAPSHOT_CONFIRM_ACTION,
};

pub const SNAPSHOT_UI_PREFIX: &str = "snap_ui:";
pub const SNAPSHOT_MODAL_PREFIX: &str = "snap_modal:";
pub const TEMPLATE_UI_PREFIX: &str = "tpl_ui:";
pub const TEMPLATE_MODAL_PREFIX: &str = "tpl_modal:";

const BACK_TO_SETTINGS_ID: &str = "settings_ui:nav:overview";

impl SnapshotService {
    /// Open or refresh the interactive Snapshot Manager panel.
    pub async fn open_panel(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        update: bool,
        notice: &str,
    ) {
        if interaction.guild_id.is_empty() {
            return;
        }
        let locale = Locale::from_interaction(interaction);
        let actor_id = invoker_id(interaction);
        if let Err(err) =
            check_invoker_admin_or_owner(client, &interaction.guild_id, &actor_id).await
        {
            reply_ephemeral(client, interaction, &err).await;
            return;
        }

        let list = match self.snapshots.list(&interaction.guild_id).await {
            Ok(v) => v,
            Err(err) => {
                let msg = match locale {
                    Locale::En => format!("Failed to list snapshots: {err}"),
                    Locale::Tr => format!("Anlık görüntüler listelenemedi: {err}"),
                    Locale::De => format!("Snapshots konnten nicht aufgelistet werden: {err}"),
                };
                reply_ephemeral(client, interaction, &msg).await;
                return;
            }
        };

        let quotas = self
            .snapshots
            .get_quotas(&interaction.guild_id)
            .await
            .unwrap_or_else(|_| SnapshotQuota::default_for(&interaction.guild_id));
        let theme = self
            .guilds
            .get(&interaction.guild_id)
            .await
            .unwrap_or_default();

        let global_limit = self.snapshots.global_limit();
        let embed = self.build_panel_embed(
            &list,
            &quotas,
            global_limit,
            &theme.embed_color,
            &theme.embed_footer,
            notice,
            locale,
        );
        let components = build_snapshot_components(&list, locale);

        let kind = if update {
            InteractionResponseType::UpdateMessage
        } else {
            InteractionResponseType::ChannelMessageWithSource
        };
        let _ = client
            .interaction_respond(
                interaction,
                InteractionResponse {
                    kind,
                    data: Some(InteractionResponseData {
                        embeds: vec![embed],
                        components,
                        flags: EPHEMERAL_FLAG,
                        ..Default::default()
                    }),
                },
            )
            .await;
    }

    #[allow(clippy::too_many_arguments)]
    fn build_panel_embed(
        &self,
        list: &[SnapshotSummary],
        quotas: &SnapshotQuota,
        global_limit: usize,
        embed_color: &str,
        embed_footer: &str,
        notice: &str,
        locale: Locale,
    ) -> Embed {
        let status_value = if list.is_empty() {
            pick(
                locale,
                "⚪ No snapshots saved yet",
                "⚪ Henüz kayıtlı anlık görüntü yok",
                "⚪ Noch keine Snapshots gespeichert",
            )
            .to_string()
        } else {
            match locale {
                Locale::En => format!("🟢 **{}** snapshot(s) stored", list.len()),
                Locale::Tr => format!("🟢 **{}** anlık görüntü kayıtlı", list.len()),
                Locale::De => format!("🟢 **{}** Snapshot(s) gespeichert", list.len()),
            }
        };
        let mut desc = String::new();
        if !notice.trim().is_empty() {
            desc.push_str(&format!("> {}\n\n", notice.trim()));
        }

        if list.is_empty() {
            desc.push_str(pick(
                locale,
                "No snapshots saved yet. Click **Create Snapshot** or use `/snapshot create` to create one.",
                "Henüz kayıtlı anlık görüntü yok. Oluşturmak için **Yedek Oluştur**'a tıklayın veya `/snapshot create` kullanın.",
                "Noch keine Snapshots gespeichert. Klicke auf **Snapshot erstellen** oder nutze `/snapshot create`.",
            ));
        } else {
            let mut lines = Vec::new();
            for s in list.iter().take(self.list_display_limit) {
                let ts_secs = s.created_at_ms / 1000;
                let lbl = if s.label.is_empty() {
                    pick(locale, "unlabeled", "etiketsiz", "ohne Label")
                } else {
                    s.label.as_str()
                };
                let line = match locale {
                    Locale::En => format!(
                        "**#{}** `[{}]` **{}** — {} roles, {} channels (<t:{}:R>)",
                        s.id,
                        s.period.as_str(),
                        lbl,
                        s.role_count,
                        s.channel_count,
                        ts_secs
                    ),
                    Locale::Tr => format!(
                        "**#{}** `[{}]` **{}** — {} rol, {} kanal (<t:{}:R>)",
                        s.id,
                        s.period.as_str(),
                        lbl,
                        s.role_count,
                        s.channel_count,
                        ts_secs
                    ),
                    Locale::De => format!(
                        "**#{}** `[{}]` **{}** — {} Rollen, {} Kanäle (<t:{}:R>)",
                        s.id,
                        s.period.as_str(),
                        lbl,
                        s.role_count,
                        s.channel_count,
                        ts_secs
                    ),
                };
                lines.push(line);
            }
            desc.push_str(&lines.join("\n"));
        }

        let allocated =
            quotas.hourly_quota + quotas.daily_quota + quotas.weekly_quota + quotas.yearly_quota;

        let mut embed = Embed {
            title: match locale {
                Locale::En => format!("Server Snapshots ({}/{})", list.len(), global_limit),
                Locale::Tr => {
                    format!("Sunucu Anlık Görüntüleri ({}/{})", list.len(), global_limit)
                }
                Locale::De => format!("Server-Snapshots ({}/{})", list.len(), global_limit),
            },
            description: truncate_runes(&desc, 4000),
            fields: vec![
                EmbedField {
                    name: pick(locale, "Status", "Durum", "Status").to_string(),
                    value: status_value,
                    inline: false,
                },
                EmbedField {
                    name: pick(
                        locale,
                        "Configured Quotas",
                        "Yapılandırılan Kotalar",
                        "Konfigurierte Limits",
                    )
                    .to_string(),
                    value: match locale {
                        Locale::En => format!(
                            "Hourly: **{}** | Daily: **{}** | Weekly: **{}** | Yearly: **{}** (allocated: {}/{})",
                            quotas.hourly_quota,
                            quotas.daily_quota,
                            quotas.weekly_quota,
                            quotas.yearly_quota,
                            allocated,
                            global_limit
                        ),
                        Locale::Tr => format!(
                            "Saatlik: **{}** | Günlük: **{}** | Haftalık: **{}** | Yıllık: **{}** (ayrılan: {}/{})",
                            quotas.hourly_quota,
                            quotas.daily_quota,
                            quotas.weekly_quota,
                            quotas.yearly_quota,
                            allocated,
                            global_limit
                        ),
                        Locale::De => format!(
                            "Stündlich: **{}** | Täglich: **{}** | Wöchentlich: **{}** | Jährlich: **{}** (zugewiesen: {}/{})",
                            quotas.hourly_quota,
                            quotas.daily_quota,
                            quotas.weekly_quota,
                            quotas.yearly_quota,
                            allocated,
                            global_limit
                        ),
                    },
                    inline: false,
                },
            ],
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            embed_color,
            embed_footer,
            self.default_embed_color,
        );
        sanitize_embed_bounds(&mut embed);
        embed
    }

    pub(crate) async fn prompt_restore_by_id(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        actor_id: &str,
        snapshot_id: i64,
    ) {
        let locale = Locale::from_interaction(interaction);
        let record = match self.snapshots.get(&interaction.guild_id, snapshot_id).await {
            Ok(Some(rec)) => rec,
            Ok(None) => {
                let msg = match locale {
                    Locale::En => format!("Snapshot #{snapshot_id} was not found for this server."),
                    Locale::Tr => {
                        format!("#{snapshot_id} numaralı anlık görüntü bu sunucuda bulunamadı.")
                    }
                    Locale::De => {
                        format!("Snapshot #{snapshot_id} wurde für diesen Server nicht gefunden.")
                    }
                };
                reply_ephemeral(client, interaction, &msg).await;
                return;
            }
            Err(err) => {
                let msg = match locale {
                    Locale::En => format!("Failed to load snapshot #{snapshot_id}: {err}"),
                    Locale::Tr => format!("#{snapshot_id} numaralı anlık görüntü yüklenemedi: {err}"),
                    Locale::De => {
                        format!("Snapshot #{snapshot_id} konnte nicht geladen werden: {err}")
                    }
                };
                reply_ephemeral(client, interaction, &msg).await;
                return;
            }
        };

        let payload_json = match serde_json::to_string(&SnapshotRestorePayload { snapshot_id }) {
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

        let label = if record.label.is_empty() {
            pick(locale, "unlabeled", "etiketsiz", "ohne Label")
        } else {
            &record.label
        };
        let desc = match locale {
            Locale::En => format!(
                "Are you sure you want to restore snapshot **#{}** (`{}` — {} roles, {} channels)?\n\n**Warning:** All existing channels and non-managed roles below the bot will be deleted and recreated.",
                record.id, label, record.role_count, record.channel_count
            ),
            Locale::Tr => format!(
                "**#{}** (`{}` — {} rol, {} kanal) anlık görüntüsünü geri yüklemek istediğinizden emin misiniz?\n\n**Uyarı:** Botun altındaki tüm mevcut kanallar ve yönetilmeyen roller silinip yeniden oluşturulacaktır.",
                record.id, label, record.role_count, record.channel_count
            ),
            Locale::De => format!(
                "Möchtest du Snapshot **#{}** (`{}` — {} Rollen, {} Kanäle) wirklich wiederherstellen?\n\n**Warnung:** Alle vorhandenen Kanäle und nicht verwalteten Rollen unterhalb des Bots werden gelöscht und neu erstellt.",
                record.id, label, record.role_count, record.channel_count
            ),
        };
        let title = pick(
            locale,
            "Confirm Snapshot Restore",
            "Anlık Görüntü Geri Yüklemeyi Onayla",
            "Snapshot-Wiederherstellung bestätigen",
        );

        match self
            .confirmations
            .create_prompt(
                &interaction.guild_id,
                actor_id,
                SNAPSHOT_CONFIRM_ACTION,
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

    pub async fn handle_snapshot_component(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        if interaction.guild_id.is_empty() {
            return;
        }
        let locale = Locale::from_interaction(&interaction);
        let actor_id = invoker_id(&interaction);
        if let Err(err) =
            check_invoker_admin_or_owner(client.as_ref(), &interaction.guild_id, &actor_id).await
        {
            reply_ephemeral(client.as_ref(), &interaction, &err).await;
            return;
        }

        let Some(data) = interaction.message_component_data() else {
            return;
        };
        let action = data
            .custom_id
            .strip_prefix(SNAPSHOT_UI_PREFIX)
            .unwrap_or(&data.custom_id);

        match action {
            "refresh" => {
                self.open_panel(
                    client.as_ref(),
                    &interaction,
                    true,
                    pick(
                        locale,
                        "Refreshed snapshots.",
                        "Anlık görüntüler yenilendi.",
                        "Snapshots aktualisiert.",
                    ),
                )
                .await;
            }
            "create_modal" => {
                let _ = client
                    .interaction_respond(
                        &interaction,
                        InteractionResponse {
                            kind: InteractionResponseType::Modal,
                            data: Some(InteractionResponseData {
                                custom_id: format!("{SNAPSHOT_MODAL_PREFIX}create"),
                                title: pick(
                                    locale,
                                    "Create Server Snapshot",
                                    "Sunucu Yedeği Oluştur",
                                    "Server-Snapshot erstellen",
                                )
                                .to_string(),
                                components: vec![ActionRow {
                                    components: vec![Component::TextInput {
                                        custom_id: "label".to_string(),
                                        label: pick(
                                            locale,
                                            "Snapshot Label (optional)",
                                            "Yedek Etiketi (isteğe bağlı)",
                                            "Snapshot-Label (optional)",
                                        )
                                        .to_string(),
                                        style: TextInputStyle::Short,
                                        value: String::new(),
                                        placeholder: "manual".to_string(),
                                        required: false,
                                        min_length: None,
                                        max_length: Some(100),
                                    }],
                                }],
                                ..Default::default()
                            }),
                        },
                    )
                    .await;
            }
            "quotas_modal" => {
                let quotas = self
                    .snapshots
                    .get_quotas(&interaction.guild_id)
                    .await
                    .unwrap_or_else(|_| SnapshotQuota::default_for(&interaction.guild_id));
                let _ = client
                    .interaction_respond(
                        &interaction,
                        InteractionResponse {
                            kind: InteractionResponseType::Modal,
                            data: Some(InteractionResponseData {
                                custom_id: format!("{SNAPSHOT_MODAL_PREFIX}quotas"),
                                title: pick(
                                    locale,
                                    "Edit Snapshot Quotas",
                                    "Yedek Kotalarını Düzenle",
                                    "Snapshot-Limits bearbeiten",
                                )
                                .to_string(),
                                components: vec![
                                    quota_input(
                                        "hourly",
                                        pick(
                                            locale,
                                            "Hourly Quota",
                                            "Saatlik Kota",
                                            "Stündliches Limit",
                                        ),
                                        quotas.hourly_quota,
                                    ),
                                    quota_input(
                                        "daily",
                                        pick(
                                            locale,
                                            "Daily Quota",
                                            "Günlük Kota",
                                            "Tägliches Limit",
                                        ),
                                        quotas.daily_quota,
                                    ),
                                    quota_input(
                                        "weekly",
                                        pick(
                                            locale,
                                            "Weekly Quota",
                                            "Haftalık Kota",
                                            "Wöchentliches Limit",
                                        ),
                                        quotas.weekly_quota,
                                    ),
                                    quota_input(
                                        "yearly",
                                        pick(
                                            locale,
                                            "Yearly Quota",
                                            "Yıllık Kota",
                                            "Jährliches Limit",
                                        ),
                                        quotas.yearly_quota,
                                    ),
                                ],
                                ..Default::default()
                            }),
                        },
                    )
                    .await;
            }
            "restore_select" => {
                let Some(raw_id) = data.values.first() else {
                    self.open_panel(
                        client.as_ref(),
                        &interaction,
                        true,
                        pick(
                            locale,
                            "No snapshot selected.",
                            "Anlık görüntü seçilmedi.",
                            "Kein Snapshot ausgewählt.",
                        ),
                    )
                    .await;
                    return;
                };
                let Ok(snapshot_id) = raw_id.trim().parse::<i64>() else {
                    self.open_panel(
                        client.as_ref(),
                        &interaction,
                        true,
                        pick(
                            locale,
                            "Invalid snapshot selection.",
                            "Geçersiz anlık görüntü seçimi.",
                            "Ungültige Snapshot-Auswahl.",
                        ),
                    )
                    .await;
                    return;
                };
                self.prompt_restore_by_id(client.as_ref(), &interaction, &actor_id, snapshot_id)
                    .await;
            }
            _ => {
                self.open_panel(client.as_ref(), &interaction, true, "")
                    .await;
            }
        }
    }

    pub async fn handle_snapshot_modal(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        if interaction.guild_id.is_empty() {
            return;
        }
        let locale = Locale::from_interaction(&interaction);
        let actor_id = invoker_id(&interaction);
        if let Err(err) =
            check_invoker_admin_or_owner(client.as_ref(), &interaction.guild_id, &actor_id).await
        {
            reply_ephemeral(client.as_ref(), &interaction, &err).await;
            return;
        }

        let Some(data) = interaction.modal_submit_data() else {
            return;
        };
        let action = data
            .custom_id
            .strip_prefix(SNAPSHOT_MODAL_PREFIX)
            .unwrap_or(&data.custom_id);
        let fields = modal_field_values(&data.components);

        match action {
            "create" => {
                let deferred = defer_ephemeral(&client, &interaction).await;
                let raw_label = fields.get("label").map(|s| s.trim()).unwrap_or("");
                let effective_label = if raw_label.is_empty() {
                    "manual"
                } else {
                    raw_label
                };
                match self
                    .create_snapshot(
                        client.clone(),
                        &interaction.guild_id,
                        SnapshotPeriod::Manual,
                        effective_label,
                        &actor_id,
                    )
                    .await
                {
                    Ok(rec) => {
                        let msg = match locale {
                            Locale::En => format!(
                                "🟢 Snapshot **#{}** created (`{}`): {} role(s), {} channel(s). Click **Refresh** on the panel to view it.",
                                rec.id, rec.label, rec.role_count, rec.channel_count
                            ),
                            Locale::Tr => format!(
                                "🟢 Anlık görüntü **#{}** oluşturuldu (`{}`): {} rol, {} kanal. Görmek için panelde **Yenile**'ye tıklayın.",
                                rec.id, rec.label, rec.role_count, rec.channel_count
                            ),
                            Locale::De => format!(
                                "🟢 Snapshot **#{}** erstellt (`{}`): {} Rolle(n), {} Kanal/Kanäle. Klicke im Panel auf **Aktualisieren**, um ihn zu sehen.",
                                rec.id, rec.label, rec.role_count, rec.channel_count
                            ),
                        };
                        reply_or_edit(&client, &interaction, deferred, &msg).await;
                    }
                    Err(err) => {
                        reply_or_edit(&client, &interaction, deferred, &err).await;
                    }
                }
            }
            "quotas" => {
                let parse_field = |key: &str| -> Result<i64, String> {
                    let raw = fields.get(key).map(|s| s.trim()).unwrap_or("");
                    let v = raw.parse::<i64>().map_err(|_| match locale {
                        Locale::En => {
                            format!("Invalid `{key}` quota: must be a non-negative integer.")
                        }
                        Locale::Tr => {
                            format!("Geçersiz `{key}` kotası: negatif olmayan bir tam sayı olmalıdır.")
                        }
                        Locale::De => {
                            format!("Ungültiges `{key}`-Limit: muss eine nicht-negative Ganzzahl sein.")
                        }
                    })?;
                    if v < 0 {
                        return Err(match locale {
                            Locale::En => format!("Invalid `{key}` quota: must be >= 0."),
                            Locale::Tr => format!("Geçersiz `{key}` kotası: >= 0 olmalıdır."),
                            Locale::De => format!("Ungültiges `{key}`-Limit: muss >= 0 sein."),
                        });
                    }
                    Ok(v)
                };

                let parsed = (|| -> Result<SnapshotQuota, String> {
                    let hourly = parse_field("hourly")?;
                    let daily = parse_field("daily")?;
                    let weekly = parse_field("weekly")?;
                    let yearly = parse_field("yearly")?;
                    Ok(SnapshotQuota {
                        guild_id: interaction.guild_id.clone(),
                        hourly_quota: hourly,
                        daily_quota: daily,
                        weekly_quota: weekly,
                        yearly_quota: yearly,
                    })
                })();

                match parsed {
                    Ok(quota) => {
                        let sum = quota.hourly_quota
                            + quota.daily_quota
                            + quota.weekly_quota
                            + quota.yearly_quota;
                        let global_limit = self.snapshots.global_limit() as i64;
                        if sum > global_limit {
                            let notice = match locale {
                                Locale::En => format!(
                                    "Invalid snapshot quotas: total allocated ({sum}) exceeds global cap ({global_limit})."
                                ),
                                Locale::Tr => format!(
                                    "Geçersiz anlık görüntü kotaları: toplam ayrılan ({sum}) genel sınırı ({global_limit}) aşıyor."
                                ),
                                Locale::De => format!(
                                    "Ungültige Snapshot-Limits: Gesamtmenge ({sum}) überschreitet das globale Limit ({global_limit})."
                                ),
                            };
                            self.open_panel(client.as_ref(), &interaction, true, &notice)
                                .await;
                            return;
                        }
                        match self.snapshots.set_quotas(quota.clone()).await {
                            Ok(()) => {
                                let notice = match locale {
                                    Locale::En => format!(
                                        "Updated snapshot quotas — Hourly: **{}**, Daily: **{}**, Weekly: **{}**, Yearly: **{}** (allocated: {}/{}).",
                                        quota.hourly_quota,
                                        quota.daily_quota,
                                        quota.weekly_quota,
                                        quota.yearly_quota,
                                        sum,
                                        global_limit
                                    ),
                                    Locale::Tr => format!(
                                        "Anlık görüntü kotaları güncellendi — Saatlik: **{}**, Günlük: **{}**, Haftalık: **{}**, Yıllık: **{}** (ayrılan: {}/{}).",
                                        quota.hourly_quota,
                                        quota.daily_quota,
                                        quota.weekly_quota,
                                        quota.yearly_quota,
                                        sum,
                                        global_limit
                                    ),
                                    Locale::De => format!(
                                        "Snapshot-Limits aktualisiert — Stündlich: **{}**, Täglich: **{}**, Wöchentlich: **{}**, Jährlich: **{}** (zugewiesen: {}/{}).",
                                        quota.hourly_quota,
                                        quota.daily_quota,
                                        quota.weekly_quota,
                                        quota.yearly_quota,
                                        sum,
                                        global_limit
                                    ),
                                };
                                self.open_panel(client.as_ref(), &interaction, true, &notice)
                                    .await;
                            }
                            Err(err) => {
                                let notice = match locale {
                                    Locale::En => format!("Invalid snapshot quotas: {err}"),
                                    Locale::Tr => format!("Geçersiz anlık görüntü kotaları: {err}"),
                                    Locale::De => format!("Ungültige Snapshot-Limits: {err}"),
                                };
                                self.open_panel(client.as_ref(), &interaction, true, &notice)
                                    .await;
                            }
                        }
                    }
                    Err(err) => {
                        self.open_panel(client.as_ref(), &interaction, true, &err)
                            .await;
                    }
                }
            }
            _ => {
                self.open_panel(client.as_ref(), &interaction, true, "")
                    .await;
            }
        }
    }
}

fn quota_input(custom_id: &str, label: &str, current: i64) -> ActionRow {
    ActionRow {
        components: vec![Component::TextInput {
            custom_id: custom_id.to_string(),
            label: label.to_string(),
            style: TextInputStyle::Short,
            value: current.to_string(),
            placeholder: "0".to_string(),
            required: true,
            min_length: Some(1),
            max_length: Some(4),
        }],
    }
}

fn build_snapshot_components(list: &[SnapshotSummary], locale: Locale) -> Vec<ActionRow> {
    let mut rows = Vec::new();
    if !list.is_empty() {
        let options = list
            .iter()
            .take(25)
            .map(|s| {
                let lbl = if s.label.is_empty() {
                    pick(locale, "unlabeled", "etiketsiz", "ohne Label")
                } else {
                    s.label.as_str()
                };
                let desc = match locale {
                    Locale::En => format!(
                        "[{}] {} roles, {} channels",
                        s.period.as_str(),
                        s.role_count,
                        s.channel_count
                    ),
                    Locale::Tr => format!(
                        "[{}] {} rol, {} kanal",
                        s.period.as_str(),
                        s.role_count,
                        s.channel_count
                    ),
                    Locale::De => format!(
                        "[{}] {} Rollen, {} Kanäle",
                        s.period.as_str(),
                        s.role_count,
                        s.channel_count
                    ),
                };
                SelectOption {
                    label: truncate_runes(&format!("#{} {}", s.id, lbl), 100),
                    value: s.id.to_string(),
                    description: truncate_runes(&desc, 100),
                    default: false,
                }
            })
            .collect();
        rows.push(ActionRow {
            components: vec![Component::SelectMenu {
                custom_id: format!("{SNAPSHOT_UI_PREFIX}restore_select"),
                kind: SelectMenuKind::String,
                placeholder: pick(
                    locale,
                    "Select a snapshot to restore...",
                    "Geri yüklenecek yedeği seçin...",
                    "Snapshot zur Wiederherstellung auswählen...",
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

    rows.push(ActionRow {
        components: vec![
            Component::Button {
                custom_id: format!("{SNAPSHOT_UI_PREFIX}create_modal"),
                label: pick(
                    locale,
                    "Create Snapshot",
                    "Yedek Oluştur",
                    "Snapshot erstellen",
                )
                .to_string(),
                style: ButtonStyle::Primary,
                url: None,
                disabled: false,
            },
            Component::Button {
                custom_id: format!("{SNAPSHOT_UI_PREFIX}quotas_modal"),
                label: pick(
                    locale,
                    "Edit Quotas",
                    "Kotaları Düzenle",
                    "Limits bearbeiten",
                )
                .to_string(),
                style: ButtonStyle::Secondary,
                url: None,
                disabled: false,
            },
            Component::Button {
                custom_id: format!("{SNAPSHOT_UI_PREFIX}refresh"),
                label: pick(locale, "Refresh", "Yenile", "Aktualisieren").to_string(),
                style: ButtonStyle::Secondary,
                url: None,
                disabled: false,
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
                url: None,
                disabled: false,
            },
        ],
    });

    rows
}

impl TemplateService {
    /// Open or refresh the interactive Template Gallery panel.
    pub async fn open_panel(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        update: bool,
        notice: &str,
    ) {
        if interaction.guild_id.is_empty() {
            return;
        }
        let locale = Locale::from_interaction(interaction);
        let actor_id = invoker_id(interaction);
        if let Err(err) =
            check_invoker_admin_or_owner(client, &interaction.guild_id, &actor_id).await
        {
            reply_ephemeral(client, interaction, &err).await;
            return;
        }

        let templates = all_templates();
        let theme = self
            .guilds
            .get(&interaction.guild_id)
            .await
            .unwrap_or_default();

        let mut fields = Vec::with_capacity(templates.len());
        let mut options = Vec::with_capacity(templates.len());
        for tpl in &templates {
            fields.push(EmbedField {
                name: format!("{} (`{}`)", tpl.name, tpl.key),
                value: match locale {
                    Locale::En => format!(
                        "{}\nRoles: {} | Channels: {}",
                        tpl.description,
                        tpl.roles.len(),
                        tpl.channels.len()
                    ),
                    Locale::Tr => format!(
                        "{}\nRoller: {} | Kanallar: {}",
                        tpl.description,
                        tpl.roles.len(),
                        tpl.channels.len()
                    ),
                    Locale::De => format!(
                        "{}\nRollen: {} | Kanäle: {}",
                        tpl.description,
                        tpl.roles.len(),
                        tpl.channels.len()
                    ),
                },
                inline: false,
            });
            let opt_desc = match locale {
                Locale::En => format!(
                    "{} roles • {} channels",
                    tpl.roles.len(),
                    tpl.channels.len()
                ),
                Locale::Tr => format!(
                    "{} rol • {} kanal",
                    tpl.roles.len(),
                    tpl.channels.len()
                ),
                Locale::De => format!(
                    "{} Rollen • {} Kanäle",
                    tpl.roles.len(),
                    tpl.channels.len()
                ),
            };
            options.push(SelectOption {
                label: truncate_runes(tpl.name, 100),
                value: tpl.key.to_string(),
                description: truncate_runes(&opt_desc, 100),
                default: false,
            });
        }

        let mut desc = String::new();
        if !notice.trim().is_empty() {
            desc.push_str(&format!("> {}\n\n", notice.trim()));
        }
        desc.push_str(pick(
            locale,
            "Select a template below to preview its roles and channels, or use `/template apply name:<template>` (a safety snapshot is always taken first).",
            "Rollerini ve kanallarını önizlemek için aşağıdan bir şablon seçin veya `/template apply name:<şablon>` kullanın (önce her zaman güvenlik yedeği alınır).",
            "Wähle unten eine Vorlage für eine Vorschau aus oder nutze `/template apply name:<Vorlage>` (es wird immer zuerst ein Sicherheits-Snapshot erstellt).",
        ));

        let mut embed = Embed {
            title: match locale {
                Locale::En => format!("Available Server Templates ({})", templates.len()),
                Locale::Tr => format!("Kullanılabilir Sunucu Şablonları ({})", templates.len()),
                Locale::De => format!("Verfügbare Server-Vorlagen ({})", templates.len()),
            },
            description: desc,
            fields,
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &theme.embed_color,
            &theme.embed_footer,
            self.default_embed_color,
        );
        sanitize_embed_bounds(&mut embed);

        let components = vec![
            ActionRow {
                components: vec![Component::SelectMenu {
                    custom_id: format!("{TEMPLATE_UI_PREFIX}select"),
                    kind: SelectMenuKind::String,
                    placeholder: pick(
                        locale,
                        "Select a template to preview...",
                        "Önizlemek için bir şablon seçin...",
                        "Vorlage für Vorschau auswählen...",
                    )
                    .to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options,
                    channel_types: vec![],
                    disabled: false,
                }],
            },
            ActionRow {
                components: vec![
                    Component::Button {
                        custom_id: format!("{TEMPLATE_UI_PREFIX}custom_modal"),
                        label: pick(
                            locale,
                            "Custom Template (Link)",
                            "Özel Şablon (Bağlantı)",
                            "Eigene Vorlage (Link)",
                        )
                        .to_string(),
                        style: ButtonStyle::Primary,
                        url: None,
                        disabled: false,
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
                        url: None,
                        disabled: false,
                    },
                ],
            },
        ];

        let kind = if update {
            InteractionResponseType::UpdateMessage
        } else {
            InteractionResponseType::ChannelMessageWithSource
        };
        let _ = client
            .interaction_respond(
                interaction,
                InteractionResponse {
                    kind,
                    data: Some(InteractionResponseData {
                        embeds: vec![embed],
                        components,
                        flags: EPHEMERAL_FLAG,
                        ..Default::default()
                    }),
                },
            )
            .await;
    }

    async fn open_preview(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        tpl: &TemplateDefinition,
    ) {
        let locale = Locale::from_interaction(interaction);
        let theme = self
            .guilds
            .get(&interaction.guild_id)
            .await
            .unwrap_or_default();

        let none_lbl = pick(locale, "None", "Yok", "Keine");
        let role_names: Vec<&str> = tpl.roles.iter().rev().map(|r| r.name).collect();
        let role_list = if role_names.is_empty() {
            none_lbl.to_string()
        } else {
            role_names.join(", ")
        };
        let cat_list = if tpl.categories.is_empty() {
            none_lbl.to_string()
        } else {
            tpl.categories.join(", ")
        };

        let mut embed = Embed {
            title: match locale {
                Locale::En => format!("Template Preview — {}", tpl.name),
                Locale::Tr => format!("Şablon Önizlemesi — {}", tpl.name),
                Locale::De => format!("Vorlagenvorschau — {}", tpl.name),
            },
            description: match locale {
                Locale::En => format!(
                    "{}\n\n**Safety Notice:** An automatic safety snapshot is always taken before applying a template.",
                    tpl.description
                ),
                Locale::Tr => format!(
                    "{}\n\n**Güvenlik Uyarısı:** Şablon uygulanmadan önce her zaman otomatik bir güvenlik yedeği alınır.",
                    tpl.description
                ),
                Locale::De => format!(
                    "{}\n\n**Sicherheitshinweis:** Vor dem Anwenden einer Vorlage wird immer automatisch ein Sicherheits-Snapshot erstellt.",
                    tpl.description
                ),
            },
            fields: vec![
                EmbedField {
                    name: match locale {
                        Locale::En => format!("Roles ({})", tpl.roles.len()),
                        Locale::Tr => format!("Roller ({})", tpl.roles.len()),
                        Locale::De => format!("Rollen ({})", tpl.roles.len()),
                    },
                    value: truncate_runes(&role_list, 1024),
                    inline: false,
                },
                EmbedField {
                    name: match locale {
                        Locale::En => format!("Categories ({})", tpl.categories.len()),
                        Locale::Tr => format!("Kategoriler ({})", tpl.categories.len()),
                        Locale::De => format!("Kategorien ({})", tpl.categories.len()),
                    },
                    value: truncate_runes(&cat_list, 1024),
                    inline: false,
                },
                EmbedField {
                    name: pick(locale, "Channels", "Kanallar", "Kanäle").to_string(),
                    value: match locale {
                        Locale::En => format!("{} channel(s) will be created.", tpl.channels.len()),
                        Locale::Tr => format!("{} kanal oluşturulacak.", tpl.channels.len()),
                        Locale::De => format!("{} Kanal/Kanäle werden erstellt.", tpl.channels.len()),
                    },
                    inline: false,
                },
            ],
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &theme.embed_color,
            &theme.embed_footer,
            self.default_embed_color,
        );
        sanitize_embed_bounds(&mut embed);

        let components = vec![ActionRow {
            components: vec![
                Component::Button {
                    custom_id: format!("{TEMPLATE_UI_PREFIX}apply:{}", tpl.key),
                    label: pick(
                        locale,
                        "Apply Template",
                        "Şablonu Uygula",
                        "Vorlage anwenden",
                    )
                    .to_string(),
                    style: ButtonStyle::Danger,
                    url: None,
                    disabled: false,
                },
                Component::Button {
                    custom_id: format!("{TEMPLATE_UI_PREFIX}list"),
                    label: pick(
                        locale,
                        "All Templates",
                        "Tüm Şablonlar",
                        "Alle Vorlagen",
                    )
                    .to_string(),
                    style: ButtonStyle::Secondary,
                    url: None,
                    disabled: false,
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
                    url: None,
                    disabled: false,
                },
            ],
        }];

        let _ = client
            .interaction_respond(
                interaction,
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
            .await;
    }

    pub(crate) async fn prompt_apply_by_key(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        actor_id: &str,
        raw_name: &str,
    ) {
        self.prompt_apply_by_key_with_style(
            client,
            interaction,
            actor_id,
            raw_name,
            super::templates::TemplateStyle::Emoji,
        )
        .await;
    }

    pub(crate) async fn prompt_apply_by_key_with_style(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        actor_id: &str,
        raw_name: &str,
        style: super::templates::TemplateStyle,
    ) {
        let locale = Locale::from_interaction(interaction);
        let Some(tpl) = super::templates::find_template_with_style(raw_name, style) else {
            let safe_name = crate::bot::truncate_runes(&raw_name.replace('`', "'"), 64);
            let msg = match locale {
                Locale::En => format!(
                    "Unknown template `{safe_name}`. Use `/template list` to view available templates."
                ),
                Locale::Tr => format!(
                    "Bilinmeyen şablon `{safe_name}`. Mevcut şablonları görmek için `/template list` kullanın."
                ),
                Locale::De => format!(
                    "Unbekannte Vorlage `{safe_name}`. Nutze `/template list`, um verfügbare Vorlagen anzuzeigen."
                ),
            };
            reply_ephemeral(client, interaction, &msg).await;
            return;
        };

        let payload_json = match serde_json::to_string(&TemplateApplyPayload {
            template_key: tpl.key.to_string(),
            style,
            custom_code: None,
            custom_template: None,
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

        let style_label = style.display_name_loc(locale);
        let desc = match locale {
            Locale::En => format!(
                "Apply template **{}** (`{}`)?\n{}\n**Style:** {}\n\n**What will happen:**\n1. An automatic **safety snapshot** will be taken first (aborts if snapshot fails).\n2. All existing channels and removable roles will be deleted.\n3. {} roles and {} channels will be created.",
                tpl.name, tpl.key, tpl.description, style_label, tpl.roles.len(), tpl.channels.len()
            ),
            Locale::Tr => format!(
                "**{}** (`{}`) şablonu uygulansın mı?\n{}\n**Stil:** {}\n\n**Ne olacak:**\n1. Önce otomatik bir **güvenlik yedeği** alınacak (başarısız olursa iptal edilir).\n2. Tüm mevcut kanallar ve kaldırılabilir roller silinecek.\n3. {} rol ve {} kanal oluşturulacak.",
                tpl.name, tpl.key, tpl.description, style_label, tpl.roles.len(), tpl.channels.len()
            ),
            Locale::De => format!(
                "Vorlage **{}** (`{}`) anwenden?\n{}\n**Stil:** {}\n\n**Was passieren wird:**\n1. Zuerst wird automatisch ein **Sicherheits-Snapshot** erstellt (Abbruch bei Fehler).\n2. Alle vorhandenen Kanäle und entfernbaren Rollen werden gelöscht.\n3. {} Rollen und {} Kanäle werden erstellt.",
                tpl.name, tpl.key, tpl.description, style_label, tpl.roles.len(), tpl.channels.len()
            ),
        };
        let title = pick(
            locale,
            "Confirm Server Template Apply",
            "Sunucu Şablonu Uygulamayı Onayla",
            "Server-Vorlage bestätigen",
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

    pub async fn handle_template_component(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        if interaction.guild_id.is_empty() {
            return;
        }
        let locale = Locale::from_interaction(&interaction);
        let actor_id = invoker_id(&interaction);
        if let Err(err) =
            check_invoker_admin_or_owner(client.as_ref(), &interaction.guild_id, &actor_id).await
        {
            reply_ephemeral(client.as_ref(), &interaction, &err).await;
            return;
        }

        let Some(data) = interaction.message_component_data() else {
            return;
        };
        let action = data
            .custom_id
            .strip_prefix(TEMPLATE_UI_PREFIX)
            .unwrap_or(&data.custom_id);

        if action == "list" {
            self.open_panel(client.as_ref(), &interaction, true, "")
                .await;
            return;
        }

        if action == "select" {
            let Some(key) = data.values.first() else {
                self.open_panel(
                    client.as_ref(),
                    &interaction,
                    true,
                    pick(
                        locale,
                        "No template selected.",
                        "Şablon seçilmedi.",
                        "Keine Vorlage ausgewählt.",
                    ),
                )
                .await;
                return;
            };
            let Some(tpl) = find_template(key) else {
                let msg = match locale {
                    Locale::En => format!("Unknown template `{key}`."),
                    Locale::Tr => format!("Bilinmeyen şablon `{key}`."),
                    Locale::De => format!("Unbekannte Vorlage `{key}`."),
                };
                self.open_panel(client.as_ref(), &interaction, true, &msg)
                    .await;
                return;
            };
            self.open_preview(client.as_ref(), &interaction, &tpl).await;
            return;
        }

        if let Some(key) = action.strip_prefix("apply:") {
            self.prompt_apply_by_key(client.as_ref(), &interaction, &actor_id, key)
                .await;
            return;
        }

        if action == "custom_modal" {
            self.open_custom_modal(client.as_ref(), &interaction).await;
            return;
        }

        if let Some(code) = action.strip_prefix("custom_apply:") {
            self.prompt_custom_template(client.as_ref(), &interaction, &actor_id, code)
                .await;
            return;
        }

        self.open_panel(client.as_ref(), &interaction, true, "")
            .await;
    }

    async fn open_custom_modal(&self, client: &dyn DiscordClient, interaction: &Interaction) {
        let locale = Locale::from_interaction(interaction);
        let _ = client
            .interaction_respond(
                interaction,
                InteractionResponse {
                    kind: InteractionResponseType::Modal,
                    data: Some(InteractionResponseData {
                        custom_id: format!("{TEMPLATE_MODAL_PREFIX}custom"),
                        title: pick(
                            locale,
                            "Custom Discord Template",
                            "Özel Discord Şablonu",
                            "Eigene Discord-Vorlage",
                        )
                        .to_string(),
                        components: vec![ActionRow {
                            components: vec![Component::TextInput {
                                custom_id: "template_link".to_string(),
                                label: pick(
                                    locale,
                                    "Discord Template Link or Code",
                                    "Discord Şablon Bağlantısı veya Kodu",
                                    "Discord-Vorlagenlink oder Code",
                                )
                                .to_string(),
                                style: TextInputStyle::Short,
                                value: String::new(),
                                placeholder: "https://discord.new/8Cs5nqcZ8ytv".to_string(),
                                required: true,
                                min_length: Some(4),
                                max_length: Some(128),
                            }],
                        }],
                        ..Default::default()
                    }),
                },
            )
            .await;
    }

    async fn open_custom_preview(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        tpl: &DiscordTemplateData,
    ) {
        let locale = Locale::from_interaction(interaction);
        let theme = self
            .guilds
            .get(&interaction.guild_id)
            .await
            .unwrap_or_default();

        let none_lbl = pick(locale, "None", "Yok", "Keine");
        let role_names: Vec<&str> = tpl
            .snapshot
            .roles
            .iter()
            .rev()
            .filter(|r| {
                !is_everyone_or_target_role(r, &tpl.snapshot.guild_id, &interaction.guild_id)
                    && !r.managed
            })
            .map(|r| r.name.as_str())
            .collect();
        let role_list = if role_names.is_empty() {
            none_lbl.to_string()
        } else {
            role_names.join(", ")
        };

        let cat_names: Vec<&str> = tpl
            .snapshot
            .channels
            .iter()
            .filter(|ch| ch.kind == ChannelType::GuildCategory)
            .map(|ch| ch.name.as_str())
            .collect();
        let cat_list = if cat_names.is_empty() {
            none_lbl.to_string()
        } else {
            cat_names.join(", ")
        };

        let tpl_name = custom_template_display_name(tpl);
        let code_label = pick(locale, "Code", "Kod", "Code");
        let desc_prefix = if tpl.description.trim().is_empty() {
            format!("{code_label}: `custom:{}`", tpl.code)
        } else {
            format!(
                "{}\n{code_label}: `custom:{}`",
                tpl.description.trim(),
                tpl.code
            )
        };

        let mut embed = Embed {
            title: match locale {
                Locale::En => format!("Custom Template Preview — {tpl_name}"),
                Locale::Tr => format!("Özel Şablon Önizlemesi — {tpl_name}"),
                Locale::De => format!("Vorschau eigene Vorlage — {tpl_name}"),
            },
            description: match locale {
                Locale::En => format!(
                    "{desc_prefix}\n\n**Safety Notice:** An automatic safety snapshot is always taken before applying a template."
                ),
                Locale::Tr => format!(
                    "{desc_prefix}\n\n**Güvenlik Uyarısı:** Şablon uygulanmadan önce her zaman otomatik bir güvenlik yedeği alınır."
                ),
                Locale::De => format!(
                    "{desc_prefix}\n\n**Sicherheitshinweis:** Vor dem Anwenden einer Vorlage wird immer automatisch ein Sicherheits-Snapshot erstellt."
                ),
            },
            fields: vec![
                EmbedField {
                    name: match locale {
                        Locale::En => format!("Roles ({})", role_names.len()),
                        Locale::Tr => format!("Roller ({})", role_names.len()),
                        Locale::De => format!("Rollen ({})", role_names.len()),
                    },
                    value: truncate_runes(&role_list, 1024),
                    inline: false,
                },
                EmbedField {
                    name: match locale {
                        Locale::En => format!("Categories ({})", cat_names.len()),
                        Locale::Tr => format!("Kategoriler ({})", cat_names.len()),
                        Locale::De => format!("Kategorien ({})", cat_names.len()),
                    },
                    value: truncate_runes(&cat_list, 1024),
                    inline: false,
                },
                EmbedField {
                    name: pick(locale, "Channels", "Kanallar", "Kanäle").to_string(),
                    value: match locale {
                        Locale::En => format!(
                            "{} channel(s) will be created.",
                            tpl.snapshot.channels.len()
                        ),
                        Locale::Tr => {
                            format!("{} kanal oluşturulacak.", tpl.snapshot.channels.len())
                        }
                        Locale::De => format!(
                            "{} Kanal/Kanäle werden erstellt.",
                            tpl.snapshot.channels.len()
                        ),
                    },
                    inline: false,
                },
            ],
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &theme.embed_color,
            &theme.embed_footer,
            self.default_embed_color,
        );
        sanitize_embed_bounds(&mut embed);

        let components = vec![ActionRow {
            components: vec![
                Component::Button {
                    custom_id: format!("{TEMPLATE_UI_PREFIX}custom_apply:{}", tpl.code),
                    label: pick(
                        locale,
                        "Apply Custom Template",
                        "Özel Şablonu Uygula",
                        "Eigene Vorlage anwenden",
                    )
                    .to_string(),
                    style: ButtonStyle::Danger,
                    url: None,
                    disabled: false,
                },
                Component::Button {
                    custom_id: format!("{TEMPLATE_UI_PREFIX}list"),
                    label: pick(
                        locale,
                        "All Templates",
                        "Tüm Şablonlar",
                        "Alle Vorlagen",
                    )
                    .to_string(),
                    style: ButtonStyle::Secondary,
                    url: None,
                    disabled: false,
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
                    url: None,
                    disabled: false,
                },
            ],
        }];

        let _ = client
            .interaction_respond(
                interaction,
                InteractionResponse {
                    kind: InteractionResponseType::ChannelMessageWithSource,
                    data: Some(InteractionResponseData {
                        embeds: vec![embed],
                        components,
                        flags: EPHEMERAL_FLAG,
                        ..Default::default()
                    }),
                },
            )
            .await;
    }

    /// Handles submissions from the custom template modal (`tpl_modal:*`).
    pub async fn handle_template_modal(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        if interaction.guild_id.is_empty() {
            return;
        }
        let locale = Locale::from_interaction(&interaction);
        let actor_id = invoker_id(&interaction);
        if let Err(err) =
            check_invoker_admin_or_owner(client.as_ref(), &interaction.guild_id, &actor_id).await
        {
            reply_ephemeral(client.as_ref(), &interaction, &err).await;
            return;
        }

        let Some(data) = interaction.modal_submit_data() else {
            return;
        };
        let action = data
            .custom_id
            .strip_prefix(TEMPLATE_MODAL_PREFIX)
            .unwrap_or(&data.custom_id);
        let fields = modal_field_values(&data.components);

        match action {
            "custom" => {
                let raw_link = fields
                    .get("template_link")
                    .map(String::as_str)
                    .unwrap_or("");
                let code = match parse_template_code(raw_link) {
                    Ok(c) => c,
                    Err(err) => {
                        reply_ephemeral(client.as_ref(), &interaction, &err).await;
                        return;
                    }
                };

                match client.fetch_discord_template(&code).await {
                    Ok(tpl) => {
                        self.open_custom_preview(client.as_ref(), &interaction, &tpl)
                            .await;
                    }
                    Err(err) => {
                        let msg = match locale {
                            Locale::En => format!("Failed to load Discord template `{code}`: {err}"),
                            Locale::Tr => format!("Discord şablonu `{code}` yüklenemedi: {err}"),
                            Locale::De => {
                                format!("Discord-Vorlage `{code}` konnte nicht geladen werden: {err}")
                            }
                        };
                        reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                    }
                }
            }
            _ => {
                self.open_panel(client.as_ref(), &interaction, false, "")
                    .await;
            }
        }
    }
}

fn modal_field_values(rows: &[Vec<ModalInputValue>]) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for row in rows {
        for item in row {
            map.insert(item.custom_id.clone(), item.value.clone());
        }
    }
    map
}
