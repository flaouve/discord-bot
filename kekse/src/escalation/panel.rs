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
        let settings = match self.security.get_settings(guild_id).await {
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
        let rule_points = match self.escalation.list_rule_points(guild_id).await {
            Ok(r) => r,
            Err(err) => {
                reply_ephemeral(
                    client,
                    interaction,
                    &format!("Failed to load rule escalation points: {err}"),
                )
                .await;
                return;
            }
        };
        let tiers = match self.escalation.list_tiers(guild_id).await {
            Ok(t) => t,
            Err(err) => {
                reply_ephemeral(
                    client,
                    interaction,
                    &format!("Failed to load escalation tiers: {err}"),
                )
                .await;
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
                    reply_ephemeral(
                        client,
                        interaction,
                        &format!("Failed to load member escalation points: {err}"),
                    )
                    .await;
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
            )
            .await;

        let components =
            build_panel_components(&settings, &rules, &rule_points, &tiers, inspect_user_id);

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
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "You need Manage Server or Administrator permission to manage escalation.",
            )
            .await;
            return;
        }
        let Some(data) = interaction.message_component_data() else {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "Invalid component interaction.",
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
                reply_ephemeral(client.as_ref(), &interaction, "Invalid target user ID.").await;
                return;
            }
            if let Err(err) = self
                .escalation
                .set_user_points(&guild_id, uid, 0, (self.clock)())
                .await
            {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    &format!("Failed to reset user points: {err}"),
                )
                .await;
                return;
            }
            self.open_panel_with_user(
                client.as_ref(),
                &interaction,
                true,
                &format!("Reset escalation points for <@{uid}> to **0**."),
                Some(uid),
            )
            .await;
            return;
        }

        match action {
            "toggle" => {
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
                settings.escalation_enabled = !settings.escalation_enabled;
                let enabled = settings.escalation_enabled;
                if let Err(err) = self.security.upsert_settings(settings).await {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        &format!("Failed to save escalation config: {err}"),
                    )
                    .await;
                    return;
                }
                self.open_panel(
                    client.as_ref(),
                    &interaction,
                    true,
                    &format!("Escalation is now {}.", status_badge(enabled)),
                )
                .await;
            }
            "config_modal" => {
                let settings = match self.security.get_settings(&guild_id).await {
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
                open_config_modal(client.as_ref(), &interaction, &settings).await;
            }
            "rule_modal" => {
                open_rule_points_modal(client.as_ref(), &interaction, None, None).await;
            }
            "rule_pick" => {
                let Some(raw) = data.values.first() else {
                    reply_ephemeral(client.as_ref(), &interaction, "No rule selected.").await;
                    return;
                };
                let Ok(rule_num) = raw.trim().parse::<i64>() else {
                    reply_ephemeral(client.as_ref(), &interaction, "Invalid rule number.").await;
                    return;
                };
                let current_pts = self
                    .escalation
                    .get_rule_points(&guild_id, rule_num)
                    .await
                    .ok()
                    .flatten();
                open_rule_points_modal(client.as_ref(), &interaction, Some(rule_num), current_pts)
                    .await;
            }
            "tier_modal" => {
                open_add_tier_modal(client.as_ref(), &interaction).await;
            }
            "remove_tier" => {
                let Some(raw) = data.values.first() else {
                    reply_ephemeral(client.as_ref(), &interaction, "No tier selected.").await;
                    return;
                };
                let Ok(threshold) = raw.trim().parse::<i64>() else {
                    reply_ephemeral(client.as_ref(), &interaction, "Invalid tier threshold.")
                        .await;
                    return;
                };
                match self.escalation.remove_tier(&guild_id, threshold).await {
                    Ok(true) => {
                        self.open_panel(
                            client.as_ref(),
                            &interaction,
                            true,
                            &format!("Removed escalation tier at **{threshold}** points."),
                        )
                        .await;
                    }
                    Ok(false) => {
                        self.open_panel(
                            client.as_ref(),
                            &interaction,
                            true,
                            &format!("No escalation tier exists at **{threshold}** points."),
                        )
                        .await;
                    }
                    Err(err) => {
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            &format!("Failed to remove escalation tier: {err}"),
                        )
                        .await;
                    }
                }
            }
            "inspect_user" => {
                let Some(uid) = data.values.first() else {
                    reply_ephemeral(client.as_ref(), &interaction, "No user selected.").await;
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
                    "Unknown escalation action.",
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
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "You need Manage Server or Administrator permission to manage escalation.",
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
            .strip_prefix(ESC_MODAL_PREFIX)
            .unwrap_or(&data.custom_id);
        let fields = modal_field_values(&data.components);
        let guild_id = interaction.guild_id.clone();

        if action == "config" {
            self.submit_config_modal(client.as_ref(), &interaction, &guild_id, &fields)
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
            )
            .await;
            return;
        }
        if action == "add_tier" {
            self.submit_add_tier_modal(client.as_ref(), &interaction, &guild_id, &fields)
                .await;
            return;
        }

        reply_ephemeral(
            client.as_ref(),
            &interaction,
            "Unknown escalation modal submission.",
        )
        .await;
    }

    async fn submit_config_modal(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        guild_id: &str,
        fields: &HashMap<String, String>,
    ) {
        let decay_raw = fields
            .get("decay_per_day")
            .map(|s| s.trim())
            .unwrap_or("");
        let decay: i64 = match decay_raw.parse::<i64>() {
            Ok(v) if v >= 0 => v,
            _ => {
                reply_ephemeral(client, interaction, "decay_per_day must be >= 0.").await;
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
                    reply_ephemeral(client, interaction, "default_rule_number must be >= 1.")
                        .await;
                    return;
                }
            };
            if let Err(err) = self.validate_rule_exists(guild_id, rn).await {
                reply_ephemeral(client, interaction, &err).await;
                return;
            }
            Some(rn)
        };

        let mut settings = match self.security.get_settings(guild_id).await {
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
        settings.escalation_decay_per_day = decay;
        settings.default_filter_rule_number = default_rule;

        if let Err(err) = self.security.upsert_settings(settings).await {
            reply_ephemeral(
                client,
                interaction,
                &format!("Failed to save escalation config: {err}"),
            )
            .await;
            return;
        }

        let rule_str = default_rule
            .map(|r| format!("#{r}"))
            .unwrap_or_else(|| "none".to_string());
        self.open_panel(
            client,
            interaction,
            true,
            &format!("Updated config: decay `{decay}` pts/day, default rule `{rule_str}`."),
        )
        .await;
    }

    async fn submit_rule_pts_modal(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        guild_id: &str,
        preset_rule: Option<i64>,
        fields: &HashMap<String, String>,
    ) {
        let rule_number = match preset_rule {
            Some(rn) => rn,
            None => {
                let raw = fields
                    .get("rule_number")
                    .map(|s| s.trim())
                    .unwrap_or("");
                match raw.parse::<i64>() {
                    Ok(v) if v >= 1 => v,
                    _ => {
                        reply_ephemeral(client, interaction, "rule_number must be >= 1.").await;
                        return;
                    }
                }
            }
        };
        if rule_number < 1 {
            reply_ephemeral(client, interaction, "rule_number must be >= 1.").await;
            return;
        }

        let pts_raw = fields.get("points").map(|s| s.trim()).unwrap_or("");
        let points = match pts_raw.parse::<i64>() {
            Ok(v) if v >= 0 => v,
            _ => {
                reply_ephemeral(client, interaction, "points must be >= 0.").await;
                return;
            }
        };

        if let Err(err) = self.validate_rule_exists(guild_id, rule_number).await {
            reply_ephemeral(client, interaction, &err).await;
            return;
        }

        if let Err(err) = self
            .escalation
            .set_rule_points(guild_id, rule_number, points)
            .await
        {
            reply_ephemeral(
                client,
                interaction,
                &format!("Failed to save rule escalation points: {err}"),
            )
            .await;
            return;
        }

        self.open_panel(
            client,
            interaction,
            true,
            &format!("Rule **#{rule_number}** now awards **{points}** escalation points."),
        )
        .await;
    }

    async fn submit_add_tier_modal(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        guild_id: &str,
        fields: &HashMap<String, String>,
    ) {
        let thresh_raw = fields
            .get("threshold_points")
            .map(|s| s.trim())
            .unwrap_or("");
        let threshold_points = match thresh_raw.parse::<i64>() {
            Ok(v) if v >= 1 => v,
            _ => {
                reply_ephemeral(client, interaction, "threshold_points must be >= 1.").await;
                return;
            }
        };

        let action = fields
            .get("action")
            .map(|s| s.trim().to_ascii_lowercase())
            .unwrap_or_default();
        let duration_raw = fields.get("duration").map(|s| s.trim()).unwrap_or("");
        let rule_raw = fields
            .get("rule_number")
            .map(|s| s.trim())
            .unwrap_or("");

        let rule_number = if rule_raw.is_empty() {
            None
        } else {
            match rule_raw.parse::<i64>() {
                Ok(v) if v >= 1 => Some(v),
                _ => {
                    reply_ephemeral(client, interaction, "rule_number must be >= 1.").await;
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
                        "duration is required for timeout tier (e.g. 10m, 2h, 1d).",
                    )
                    .await;
                    return;
                }
                let dur = match parse_duration(duration_raw) {
                    Ok(d) => d,
                    Err(e) => {
                        reply_ephemeral(
                            client,
                            interaction,
                            &format!("Invalid timeout duration: {e}"),
                        )
                        .await;
                        return;
                    }
                };
                let secs = dur.num_seconds();
                if secs <= 0 || secs > MAX_TIMEOUT_SECS {
                    reply_ephemeral(
                        client,
                        interaction,
                        "Timeout duration must be between 1s and 28d.",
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
                        "rule_number is required for action `rule_ban`.",
                    )
                    .await;
                    return;
                };
                if let Err(err) = self.validate_rule_exists(guild_id, rn).await {
                    reply_ephemeral(client, interaction, &err).await;
                    return;
                }
            }
            _ => {
                reply_ephemeral(
                    client,
                    interaction,
                    "Invalid action. Expected one of: warn, timeout, jail, rule_ban.",
                )
                .await;
                return;
            }
        }

        if action != "rule_ban" {
            if let Some(rn) = rule_number {
                if let Err(err) = self.validate_rule_exists(guild_id, rn).await {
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
            reply_ephemeral(
                client,
                interaction,
                &format!("Failed to save escalation tier: {err}"),
            )
            .await;
            return;
        }

        let extra = format_tier_extra(&action, duration_secs, rule_number);
        self.open_panel(
            client,
            interaction,
            true,
            &format!("Saved escalation tier at **{threshold_points}** points -> `{action}`{extra}."),
        )
        .await;
    }

    async fn build_panel_embed(
        &self,
        guild_id: &str,
        settings: &SecuritySettings,
        rule_points: &[RuleEscalationPoints],
        tiers: &[EscalationTier],
        inspected: Option<(&str, i64)>,
        notice: &str,
    ) -> Embed {
        let prefix = if notice.is_empty() {
            String::new()
        } else {
            format!("> {notice}\n\n")
        };
        let description = format!(
            "{prefix}Configure rule infraction points, daily decay, and automatic punishment tiers."
        );

        let default_rule_val = settings
            .default_filter_rule_number
            .map(|r| format!("🟢 #{r}"))
            .unwrap_or_else(|| "⚪ Not set".to_string());

        let rule_points_val = if rule_points.is_empty() {
            "⚪ None configured".to_string()
        } else {
            let lines: Vec<String> = rule_points
                .iter()
                .map(|rp| format!("• Rule **#{}**: **{}** pts", rp.rule_number, rp.points))
                .collect();
            truncate_runes(&lines.join("\n"), 1024)
        };

        let tiers_val = if tiers.is_empty() {
            "⚪ None configured".to_string()
        } else {
            let lines: Vec<String> = tiers
                .iter()
                .map(|t| {
                    let extra = format_tier_extra(&t.action, t.duration_secs, t.rule_number);
                    format!("• **{}** pts → `{}`{extra}", t.threshold_points, t.action)
                })
                .collect();
            truncate_runes(&lines.join("\n"), 1024)
        };

        let mut fields = vec![
            EmbedField {
                name: "Status".to_string(),
                value: status_badge(settings.escalation_enabled).to_string(),
                inline: true,
            },
            EmbedField {
                name: "Decay".to_string(),
                value: format!("{} pts/day", settings.escalation_decay_per_day),
                inline: true,
            },
            EmbedField {
                name: "Default Filter Rule".to_string(),
                value: default_rule_val,
                inline: true,
            },
            EmbedField {
                name: "Rule Points".to_string(),
                value: rule_points_val,
                inline: false,
            },
            EmbedField {
                name: "Punishment Tiers".to_string(),
                value: tiers_val,
                inline: false,
            },
        ];

        if let Some((uid, pts)) = inspected {
            let next_str = match tiers.iter().find(|t| t.threshold_points > pts) {
                Some(t) => format!("Next tier: `{}` at {} pts", t.action, t.threshold_points),
                None if !tiers.is_empty() => "At or above maximum tier.".to_string(),
                None => "No tiers configured.".to_string(),
            };
            fields.push(EmbedField {
                name: "Inspected Member".to_string(),
                value: format!("<@{uid}>: **{pts}** decayed points\n{next_str}"),
                inline: false,
            });
        }

        let mut embed = Embed {
            title: "Escalation — Manager".to_string(),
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
) -> Vec<ActionRow> {
    let mut rows = Vec::new();

    // Row 1: Remove tier select (if tiers 1..=25)
    if !tiers.is_empty() {
        let options: Vec<SelectOption> = tiers
            .iter()
            .take(25)
            .map(|t| {
                let extra = format_tier_extra(&t.action, t.duration_secs, t.rule_number);
                SelectOption {
                    label: truncate_runes(
                        &format!("{} pts -> {}{extra}", t.threshold_points, t.action),
                        100,
                    ),
                    value: t.threshold_points.to_string(),
                    description: "Remove this punishment tier".to_string(),
                    default: false,
                }
            })
            .collect();
        rows.push(ActionRow {
            components: vec![Component::SelectMenu {
                kind: SelectMenuKind::String,
                custom_id: format!("{ESC_UI_PREFIX}remove_tier"),
                placeholder: "Remove a punishment tier...".to_string(),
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
                    label: truncate_runes(&format!("Rule #{} ({pts} pts)", r.number), 100),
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
                placeholder: "Select a rule to set points...".to_string(),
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
            placeholder: "Inspect a member's decayed points...".to_string(),
            min_values: Some(1),
            max_values: Some(1),
            options: vec![],
            channel_types: vec![],
            disabled: false,
        }],
    });

    // Row 4: Action buttons
    let toggle_label = if settings.escalation_enabled {
        "Escalation: ON"
    } else {
        "Escalation: OFF"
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
                label: "Edit Config".to_string(),
                style: ButtonStyle::Primary,
                disabled: false,
                url: None,
            },
            Component::Button {
                custom_id: format!("{ESC_UI_PREFIX}rule_modal"),
                label: "Set Rule Points".to_string(),
                style: ButtonStyle::Primary,
                disabled: false,
                url: None,
            },
            Component::Button {
                custom_id: format!("{ESC_UI_PREFIX}tier_modal"),
                label: "Add / Edit Tier".to_string(),
                style: ButtonStyle::Primary,
                disabled: false,
                url: None,
            },
            Component::Button {
                custom_id: BACK_TO_SETTINGS_ID.to_string(),
                label: "Back to Settings".to_string(),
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
                    label: "Reset Points".to_string(),
                    style: ButtonStyle::Danger,
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    custom_id: format!("{ESC_UI_PREFIX}refresh"),
                    label: "Clear Inspection".to_string(),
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
) {
    let resp = InteractionResponse {
        kind: InteractionResponseType::Modal,
        data: Some(InteractionResponseData {
            custom_id: format!("{ESC_MODAL_PREFIX}config"),
            title: "Escalation Configuration".to_string(),
            components: vec![
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "decay_per_day".to_string(),
                        label: "Decay Points Per Day (>= 0)".to_string(),
                        style: TextInputStyle::Short,
                        placeholder: "e.g. 5".to_string(),
                        value: settings.escalation_decay_per_day.to_string(),
                        required: true,
                        min_length: Some(1),
                        max_length: Some(6),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "default_rule_number".to_string(),
                        label: "Default Filter Rule # (optional)".to_string(),
                        style: TextInputStyle::Short,
                        placeholder: "e.g. 1 (leave blank to keep/clear)".to_string(),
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
) {
    let (custom_id, title, mut rows) = match preset_rule {
        Some(rn) => (
            format!("{ESC_MODAL_PREFIX}rule_pts:{rn}"),
            format!("Rule #{rn} Escalation Points"),
            Vec::new(),
        ),
        None => (
            format!("{ESC_MODAL_PREFIX}rule_pts"),
            "Set Rule Escalation Points".to_string(),
            vec![ActionRow {
                components: vec![Component::TextInput {
                    custom_id: "rule_number".to_string(),
                    label: "Rule Number (>= 1)".to_string(),
                    style: TextInputStyle::Short,
                    placeholder: "e.g. 1".to_string(),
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
            label: "Points Per Violation (>= 0)".to_string(),
            style: TextInputStyle::Short,
            placeholder: "e.g. 10".to_string(),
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

async fn open_add_tier_modal(client: &dyn DiscordClient, interaction: &Interaction) {
    let resp = InteractionResponse {
        kind: InteractionResponseType::Modal,
        data: Some(InteractionResponseData {
            custom_id: format!("{ESC_MODAL_PREFIX}add_tier"),
            title: "Add / Edit Escalation Tier".to_string(),
            components: vec![
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "threshold_points".to_string(),
                        label: "Threshold Points (>= 1)".to_string(),
                        style: TextInputStyle::Short,
                        placeholder: "e.g. 20".to_string(),
                        value: String::new(),
                        required: true,
                        min_length: Some(1),
                        max_length: Some(6),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "action".to_string(),
                        label: "Action (warn/timeout/jail/rule_ban)".to_string(),
                        style: TextInputStyle::Short,
                        placeholder: "warn, timeout, jail, or rule_ban".to_string(),
                        value: String::new(),
                        required: true,
                        min_length: Some(4),
                        max_length: Some(16),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "duration".to_string(),
                        label: "Timeout Duration (e.g. 10m, 1h, 1d)".to_string(),
                        style: TextInputStyle::Short,
                        placeholder: "Required for timeout (1s..=28d)".to_string(),
                        value: String::new(),
                        required: false,
                        min_length: None,
                        max_length: Some(20),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "rule_number".to_string(),
                        label: "Rule # (required for rule_ban)".to_string(),
                        style: TextInputStyle::Short,
                        placeholder: "e.g. 1".to_string(),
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

fn format_tier_extra(action: &str, duration_secs: i64, rule_number: Option<i64>) -> String {
    match action {
        "timeout" => format!(
            " ({})",
            format_duration(ChronoDuration::seconds(duration_secs))
        ),
        "rule_ban" => format!(" (Rule #{})", rule_number.unwrap_or(0)),
        _ => String::new(),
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
