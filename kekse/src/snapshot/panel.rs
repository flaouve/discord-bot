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
                reply_ephemeral(
                    client,
                    interaction,
                    &format!("Failed to list snapshots: {err}"),
                )
                .await;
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
        );
        let components = build_snapshot_components(&list);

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

    fn build_panel_embed(
        &self,
        list: &[SnapshotSummary],
        quotas: &SnapshotQuota,
        global_limit: usize,
        embed_color: &str,
        embed_footer: &str,
        notice: &str,
    ) -> Embed {
        let status_value = if list.is_empty() {
            "⚪ No snapshots saved yet".to_string()
        } else {
            format!("🟢 **{}** snapshot(s) stored", list.len())
        };
        let mut desc = String::new();
        if !notice.trim().is_empty() {
            desc.push_str(&format!("> {}\n\n", notice.trim()));
        }

        if list.is_empty() {
            desc.push_str(
                "No snapshots saved yet. Click **Create Snapshot** or use `/snapshot create` to create one.",
            );
        } else {
            let mut lines = Vec::new();
            for s in list.iter().take(self.list_display_limit) {
                let ts_secs = s.created_at_ms / 1000;
                let lbl = if s.label.is_empty() {
                    "unlabeled"
                } else {
                    s.label.as_str()
                };
                lines.push(format!(
                    "**#{}** `[{}]` **{}** — {} roles, {} channels (<t:{}:R>)",
                    s.id,
                    s.period.as_str(),
                    lbl,
                    s.role_count,
                    s.channel_count,
                    ts_secs
                ));
            }
            desc.push_str(&lines.join("\n"));
        }

        let allocated =
            quotas.hourly_quota + quotas.daily_quota + quotas.weekly_quota + quotas.yearly_quota;

        let mut embed = Embed {
            title: format!("Server Snapshots ({}/{})", list.len(), global_limit),
            description: truncate_runes(&desc, 4000),
            fields: vec![
                EmbedField {
                    name: "Status".to_string(),
                    value: status_value,
                    inline: false,
                },
                EmbedField {
                    name: "Configured Quotas".to_string(),
                    value: format!(
                        "Hourly: **{}** | Daily: **{}** | Weekly: **{}** | Yearly: **{}** (allocated: {}/{})",
                        quotas.hourly_quota,
                        quotas.daily_quota,
                        quotas.weekly_quota,
                        quotas.yearly_quota,
                        allocated,
                        global_limit
                    ),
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
        let record = match self.snapshots.get(&interaction.guild_id, snapshot_id).await {
            Ok(Some(rec)) => rec,
            Ok(None) => {
                reply_ephemeral(
                    client,
                    interaction,
                    &format!("Snapshot #{snapshot_id} was not found for this server."),
                )
                .await;
                return;
            }
            Err(err) => {
                reply_ephemeral(
                    client,
                    interaction,
                    &format!("Failed to load snapshot #{snapshot_id}: {err}"),
                )
                .await;
                return;
            }
        };

        let payload_json = match serde_json::to_string(&SnapshotRestorePayload { snapshot_id }) {
            Ok(j) => j,
            Err(err) => {
                reply_ephemeral(
                    client,
                    interaction,
                    &format!("Failed to serialize confirmation payload: {err}"),
                )
                .await;
                return;
            }
        };

        let desc = format!(
            "Are you sure you want to restore snapshot **#{}** (`{}` — {} roles, {} channels)?\n\n**Warning:** All existing channels and non-managed roles below the bot will be deleted and recreated.",
            record.id,
            if record.label.is_empty() {
                "unlabeled"
            } else {
                &record.label
            },
            record.role_count,
            record.channel_count
        );

        match self
            .confirmations
            .create_prompt(
                &interaction.guild_id,
                actor_id,
                SNAPSHOT_CONFIRM_ACTION,
                &payload_json,
                "Confirm Snapshot Restore",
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
                self.open_panel(client.as_ref(), &interaction, true, "Refreshed snapshots.")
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
                                title: "Create Server Snapshot".to_string(),
                                components: vec![ActionRow {
                                    components: vec![Component::TextInput {
                                        custom_id: "label".to_string(),
                                        label: "Snapshot Label (optional)".to_string(),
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
                                title: "Edit Snapshot Quotas".to_string(),
                                components: vec![
                                    quota_input("hourly", "Hourly Quota", quotas.hourly_quota),
                                    quota_input("daily", "Daily Quota", quotas.daily_quota),
                                    quota_input("weekly", "Weekly Quota", quotas.weekly_quota),
                                    quota_input("yearly", "Yearly Quota", quotas.yearly_quota),
                                ],
                                ..Default::default()
                            }),
                        },
                    )
                    .await;
            }
            "restore_select" => {
                let Some(raw_id) = data.values.first() else {
                    self.open_panel(client.as_ref(), &interaction, true, "No snapshot selected.")
                        .await;
                    return;
                };
                let Ok(snapshot_id) = raw_id.trim().parse::<i64>() else {
                    self.open_panel(
                        client.as_ref(),
                        &interaction,
                        true,
                        "Invalid snapshot selection.",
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
                        let msg = format!(
                            "🟢 Snapshot **#{}** created (`{}`): {} role(s), {} channel(s). Click **Refresh** on the panel to view it.",
                            rec.id, rec.label, rec.role_count, rec.channel_count
                        );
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
                    let v = raw.parse::<i64>().map_err(|_| {
                        format!("Invalid `{key}` quota: must be a non-negative integer.")
                    })?;
                    if v < 0 {
                        return Err(format!("Invalid `{key}` quota: must be >= 0."));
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
                            let notice = format!(
                                "Invalid snapshot quotas: total allocated ({sum}) exceeds global cap ({global_limit})."
                            );
                            self.open_panel(client.as_ref(), &interaction, true, &notice)
                                .await;
                            return;
                        }
                        match self.snapshots.set_quotas(quota.clone()).await {
                            Ok(()) => {
                                let notice = format!(
                                    "Updated snapshot quotas — Hourly: **{}**, Daily: **{}**, Weekly: **{}**, Yearly: **{}** (allocated: {}/{}).",
                                    quota.hourly_quota,
                                    quota.daily_quota,
                                    quota.weekly_quota,
                                    quota.yearly_quota,
                                    sum,
                                    global_limit
                                );
                                self.open_panel(client.as_ref(), &interaction, true, &notice)
                                    .await;
                            }
                            Err(err) => {
                                self.open_panel(
                                    client.as_ref(),
                                    &interaction,
                                    true,
                                    &format!("Invalid snapshot quotas: {err}"),
                                )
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

fn build_snapshot_components(list: &[SnapshotSummary]) -> Vec<ActionRow> {
    let mut rows = Vec::new();
    if !list.is_empty() {
        let options = list
            .iter()
            .take(25)
            .map(|s| {
                let lbl = if s.label.is_empty() {
                    "unlabeled"
                } else {
                    s.label.as_str()
                };
                SelectOption {
                    label: truncate_runes(&format!("#{} {}", s.id, lbl), 100),
                    value: s.id.to_string(),
                    description: truncate_runes(
                        &format!(
                            "[{}] {} roles, {} channels",
                            s.period.as_str(),
                            s.role_count,
                            s.channel_count
                        ),
                        100,
                    ),
                    default: false,
                }
            })
            .collect();
        rows.push(ActionRow {
            components: vec![Component::SelectMenu {
                custom_id: format!("{SNAPSHOT_UI_PREFIX}restore_select"),
                kind: SelectMenuKind::String,
                placeholder: "Select a snapshot to restore...".to_string(),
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
                label: "Create Snapshot".to_string(),
                style: ButtonStyle::Primary,
                url: None,
                disabled: false,
            },
            Component::Button {
                custom_id: format!("{SNAPSHOT_UI_PREFIX}quotas_modal"),
                label: "Edit Quotas".to_string(),
                style: ButtonStyle::Secondary,
                url: None,
                disabled: false,
            },
            Component::Button {
                custom_id: format!("{SNAPSHOT_UI_PREFIX}refresh"),
                label: "Refresh".to_string(),
                style: ButtonStyle::Secondary,
                url: None,
                disabled: false,
            },
            Component::Button {
                custom_id: BACK_TO_SETTINGS_ID.to_string(),
                label: "Back to Settings".to_string(),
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
                value: format!(
                    "{}\nRoles: {} | Channels: {}",
                    tpl.description,
                    tpl.roles.len(),
                    tpl.channels.len()
                ),
                inline: false,
            });
            options.push(SelectOption {
                label: truncate_runes(tpl.name, 100),
                value: tpl.key.to_string(),
                description: truncate_runes(
                    &format!(
                        "{} roles • {} channels",
                        tpl.roles.len(),
                        tpl.channels.len()
                    ),
                    100,
                ),
                default: false,
            });
        }

        let mut desc = String::new();
        if !notice.trim().is_empty() {
            desc.push_str(&format!("> {}\n\n", notice.trim()));
        }
        desc.push_str("Select a template below to preview its roles and channels, or use `/template apply name:<template>` (a safety snapshot is always taken first).");

        let mut embed = Embed {
            title: format!("Available Server Templates ({})", templates.len()),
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
                    placeholder: "Select a template to preview...".to_string(),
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
                        label: "Custom Template (Link)".to_string(),
                        style: ButtonStyle::Primary,
                        url: None,
                        disabled: false,
                    },
                    Component::Button {
                        custom_id: BACK_TO_SETTINGS_ID.to_string(),
                        label: "Back to Settings".to_string(),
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
        let theme = self
            .guilds
            .get(&interaction.guild_id)
            .await
            .unwrap_or_default();

        let role_names: Vec<&str> = tpl.roles.iter().rev().map(|r| r.name).collect();
        let role_list = if role_names.is_empty() {
            "None".to_string()
        } else {
            role_names.join(", ")
        };
        let cat_list = if tpl.categories.is_empty() {
            "None".to_string()
        } else {
            tpl.categories.join(", ")
        };

        let mut embed = Embed {
            title: format!("Template Preview — {}", tpl.name),
            description: format!(
                "{}\n\n**Safety Notice:** An automatic safety snapshot is always taken before applying a template.",
                tpl.description
            ),
            fields: vec![
                EmbedField {
                    name: format!("Roles ({})", tpl.roles.len()),
                    value: truncate_runes(&role_list, 1024),
                    inline: false,
                },
                EmbedField {
                    name: format!("Categories ({})", tpl.categories.len()),
                    value: truncate_runes(&cat_list, 1024),
                    inline: false,
                },
                EmbedField {
                    name: "Channels".to_string(),
                    value: format!("{} channel(s) will be created.", tpl.channels.len()),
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
                    label: "Apply Template".to_string(),
                    style: ButtonStyle::Danger,
                    url: None,
                    disabled: false,
                },
                Component::Button {
                    custom_id: format!("{TEMPLATE_UI_PREFIX}list"),
                    label: "All Templates".to_string(),
                    style: ButtonStyle::Secondary,
                    url: None,
                    disabled: false,
                },
                Component::Button {
                    custom_id: BACK_TO_SETTINGS_ID.to_string(),
                    label: "Back to Settings".to_string(),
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
        let Some(tpl) = find_template(raw_name) else {
            reply_ephemeral(
                client,
                interaction,
                &format!(
                    "Unknown template `{raw_name}`. Use `/template list` to view available templates."
                ),
            )
            .await;
            return;
        };

        let payload_json = match serde_json::to_string(&TemplateApplyPayload {
            template_key: tpl.key.to_string(),
            custom_code: None,
            custom_template: None,
        }) {
            Ok(j) => j,
            Err(err) => {
                reply_ephemeral(
                    client,
                    interaction,
                    &format!("Failed to serialize confirmation payload: {err}"),
                )
                .await;
                return;
            }
        };

        let desc = format!(
            "Apply template **{}** (`{}`)?\n{}\n\n**What will happen:**\n1. An automatic **safety snapshot** will be taken first (aborts if snapshot fails).\n2. All existing channels and removable roles will be deleted.\n3. {} roles and {} channels will be created.",
            tpl.name,
            tpl.key,
            tpl.description,
            tpl.roles.len(),
            tpl.channels.len()
        );

        match self
            .confirmations
            .create_prompt(
                &interaction.guild_id,
                actor_id,
                TEMPLATE_CONFIRM_ACTION,
                &payload_json,
                "Confirm Server Template Apply",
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
                self.open_panel(client.as_ref(), &interaction, true, "No template selected.")
                    .await;
                return;
            };
            let Some(tpl) = find_template(key) else {
                self.open_panel(
                    client.as_ref(),
                    &interaction,
                    true,
                    &format!("Unknown template `{key}`."),
                )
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
        let _ = client
            .interaction_respond(
                interaction,
                InteractionResponse {
                    kind: InteractionResponseType::Modal,
                    data: Some(InteractionResponseData {
                        custom_id: format!("{TEMPLATE_MODAL_PREFIX}custom"),
                        title: "Custom Discord Template".to_string(),
                        components: vec![ActionRow {
                            components: vec![Component::TextInput {
                                custom_id: "template_link".to_string(),
                                label: "Discord Template Link or Code".to_string(),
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
        let theme = self
            .guilds
            .get(&interaction.guild_id)
            .await
            .unwrap_or_default();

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
            "None".to_string()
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
            "None".to_string()
        } else {
            cat_names.join(", ")
        };

        let tpl_name = custom_template_display_name(tpl);
        let desc_prefix = if tpl.description.trim().is_empty() {
            format!("Code: `custom:{}`", tpl.code)
        } else {
            format!("{}\nCode: `custom:{}`", tpl.description.trim(), tpl.code)
        };

        let mut embed = Embed {
            title: format!("Custom Template Preview — {tpl_name}"),
            description: format!(
                "{desc_prefix}\n\n**Safety Notice:** An automatic safety snapshot is always taken before applying a template."
            ),
            fields: vec![
                EmbedField {
                    name: format!("Roles ({})", role_names.len()),
                    value: truncate_runes(&role_list, 1024),
                    inline: false,
                },
                EmbedField {
                    name: format!("Categories ({})", cat_names.len()),
                    value: truncate_runes(&cat_list, 1024),
                    inline: false,
                },
                EmbedField {
                    name: "Channels".to_string(),
                    value: format!(
                        "{} channel(s) will be created.",
                        tpl.snapshot.channels.len()
                    ),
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
                    label: "Apply Custom Template".to_string(),
                    style: ButtonStyle::Danger,
                    url: None,
                    disabled: false,
                },
                Component::Button {
                    custom_id: format!("{TEMPLATE_UI_PREFIX}list"),
                    label: "All Templates".to_string(),
                    style: ButtonStyle::Secondary,
                    url: None,
                    disabled: false,
                },
                Component::Button {
                    custom_id: BACK_TO_SETTINGS_ID.to_string(),
                    label: "Back to Settings".to_string(),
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
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            &format!("Failed to load Discord template `{code}`: {err}"),
                        )
                        .await;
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
