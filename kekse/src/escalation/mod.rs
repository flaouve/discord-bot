mod panel;

use std::sync::Arc;

use async_trait::async_trait;
use chrono::{Duration as ChronoDuration, Utc};
use tracing::error;

use crate::bot::{
    defer_ephemeral, has_permission, invoker_id, is_valid_snowflake, log_enforcement_error,
    reply_ephemeral, reply_or_edit, truncate_runes, CommandChoice, CommandDef, CommandOption,
    CommandOptionDef, CommandOptionType, CommandOptionValue, DiscordClient, EscalationTrigger,
    Interaction, InteractionContextType, ModAuditEntry, ModAuditLogger, Permissions,
    QuarantineEnforcer, Router, DEFAULT_EMBED_COLOR,
};
use crate::i18n::tr_de_loc;
use crate::moderation::{
    format_duration, parse_duration, resolve_rule_reason_with_repo,
    validate_moderation_target_with_options, ModerationService,
};
use crate::store::{
    compute_decayed_points, EscalationRepo, EscalationTier, GuildRepo, RuleRepo, SecurityRepo,
    StoreError,
};

pub const ESC_UI_PREFIX: &str = "esc_ui:";
pub const ESC_MODAL_PREFIX: &str = "esc_modal:";

pub type MsClockFn = Arc<dyn Fn() -> i64 + Send + Sync>;

pub(super) const MAX_TIMEOUT_SECS: i64 = 28 * 86_400;

pub fn select_escalation_tier(
    tiers: &[EscalationTier],
    decayed_prev: i64,
    new_points: i64,
) -> Option<&EscalationTier> {
    if tiers.is_empty() {
        return None;
    }
    let crossed = tiers
        .iter()
        .filter(|t| t.threshold_points <= new_points && t.threshold_points > decayed_prev)
        .max_by_key(|t| t.threshold_points);
    if crossed.is_some() {
        return crossed;
    }
    let max_tier = tiers.iter().max_by_key(|t| t.threshold_points)?;
    if decayed_prev >= max_tier.threshold_points && new_points >= max_tier.threshold_points {
        Some(max_tier)
    } else {
        None
    }
}

pub struct EscalationService {
    security: Arc<SecurityRepo>,
    escalation: Arc<EscalationRepo>,
    rules: Arc<RuleRepo>,
    mod_svc: Arc<ModerationService>,
    quarantine: Option<Arc<dyn QuarantineEnforcer>>,
    audit: Option<Arc<dyn ModAuditLogger>>,
    clock: MsClockFn,
    guilds: Option<Arc<GuildRepo>>,
    default_embed_color: u32,
}

impl EscalationService {
    pub fn new(
        security: Arc<SecurityRepo>,
        escalation: Arc<EscalationRepo>,
        rules: Arc<RuleRepo>,
        mod_svc: Arc<ModerationService>,
        quarantine: Option<Arc<dyn QuarantineEnforcer>>,
        audit: Option<Arc<dyn ModAuditLogger>>,
    ) -> Self {
        Self::with_clock(
            security,
            escalation,
            rules,
            mod_svc,
            quarantine,
            audit,
            Arc::new(|| Utc::now().timestamp_millis()),
        )
    }

    pub fn with_clock(
        security: Arc<SecurityRepo>,
        escalation: Arc<EscalationRepo>,
        rules: Arc<RuleRepo>,
        mod_svc: Arc<ModerationService>,
        quarantine: Option<Arc<dyn QuarantineEnforcer>>,
        audit: Option<Arc<dyn ModAuditLogger>>,
        clock: MsClockFn,
    ) -> Self {
        Self {
            security,
            escalation,
            rules,
            mod_svc,
            quarantine,
            audit,
            clock,
            guilds: None,
            default_embed_color: DEFAULT_EMBED_COLOR,
        }
    }

    pub fn with_theme(mut self, guilds: Arc<GuildRepo>, default_embed_color: u32) -> Self {
        self.guilds = Some(guilds);
        self.default_embed_color = default_embed_color;
        self
    }

    pub async fn handle_escalation_cmd(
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
        let Some(data) = interaction.application_command_data() else {
            reply_ephemeral(client.as_ref(), &interaction, "Invalid command payload.").await;
            return;
        };

        let Some((sub, opts)) = data.subcommand() else {
            self.open_panel(client.as_ref(), &interaction, false, "")
                .await;
            return;
        };
        if sub == "panel" || (sub == "status" && sub_user_id(opts, "user").is_none()) {
            self.open_panel(client.as_ref(), &interaction, false, "")
                .await;
            return;
        }

        let deferred = defer_ephemeral(&client, &interaction).await;

        let guild_id = &interaction.guild_id;
        let msg = match sub {
            "set-rule" => self.cmd_set_rule(guild_id, opts).await,
            "add-tier" => self.cmd_add_tier(guild_id, opts).await,
            "remove-tier" => self.cmd_remove_tier(guild_id, opts).await,
            "config" => self.cmd_config(guild_id, opts).await,
            "status" => self.cmd_status(guild_id, opts).await,
            "reset" => self.cmd_reset(guild_id, opts).await,
            _ => Err("Unknown /escalation subcommand.".to_string()),
        };

        let text = match msg {
            Ok(s) => s,
            Err(e) => e,
        };
        reply_or_edit(&client, &interaction, deferred, &text).await;
    }

    pub async fn handle_infract_cmd(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        if interaction.guild_id.is_empty() {
            return;
        }
        if !has_permission(interaction.member.as_ref(), Permissions::MODERATE_MEMBERS) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "You need Moderate Members permission to issue infractions.",
            )
            .await;
            return;
        }
        let deferred = defer_ephemeral(&client, &interaction).await;
        let Some(data) = interaction.application_command_data() else {
            reply_or_edit(&client, &interaction, deferred, "Invalid command payload.").await;
            return;
        };

        let actor_id = invoker_id(&interaction);
        let target_id = data.get_user_id("user").unwrap_or_default().to_string();
        let rule_number = data.get_int("rule_number").unwrap_or(0);
        let reason = data
            .get_string("reason")
            .unwrap_or_default()
            .trim()
            .to_string();

        if let Err(err) = validate_moderation_target_with_options(
            client.as_ref(),
            &interaction.guild_id,
            &actor_id,
            &target_id,
            0,
            true,
            false,
        )
        .await
        {
            reply_or_edit(&client, &interaction, deferred, &err.to_string()).await;
            return;
        }

        let settings = match self.security.get_settings(&interaction.guild_id).await {
            Ok(s) => s,
            Err(err) => {
                reply_or_edit(
                    &client,
                    &interaction,
                    deferred,
                    &format!("Failed to load security settings: {err}"),
                )
                .await;
                return;
            }
        };
        if !settings.escalation_enabled {
            reply_or_edit(
                &client,
                &interaction,
                deferred,
                "Escalation is currently disabled. Enable it with `/escalation config enabled:true`.",
            )
            .await;
            return;
        }

        match self
            .process_violation(
                client.clone(),
                &interaction.guild_id,
                &target_id,
                &actor_id,
                rule_number,
                &reason,
            )
            .await
        {
            Ok(ViolationOutcome::Disabled) => {
                reply_or_edit(
                    &client,
                    &interaction,
                    deferred,
                    "Escalation is currently disabled.",
                )
                .await;
            }
            Ok(ViolationOutcome::NoPointsConfigured) => {
                reply_or_edit(
                    &client,
                    &interaction,
                    deferred,
                    &format!(
                        "Rule #{rule_number} has no escalation points configured. Use `/escalation set-rule` first."
                    ),
                )
                .await;
            }
            Ok(ViolationOutcome::PointsAdded {
                added,
                new_points,
                tier_summary,
            }) => {
                let text = match tier_summary {
                    Some(summary) => format!(
                        "Recorded +{added} escalation points for <@{target_id}> (total: {new_points}).\n{summary}"
                    ),
                    None => format!(
                        "Recorded +{added} escalation points for <@{target_id}> (total: {new_points}). No tier threshold triggered."
                    ),
                };
                reply_or_edit(&client, &interaction, deferred, &text).await;
            }
            Err(err) => {
                reply_or_edit(&client, &interaction, deferred, &err).await;
            }
        }
    }

    async fn cmd_set_rule(&self, guild_id: &str, opts: &[CommandOption]) -> Result<String, String> {
        let rule_number = sub_int(opts, "rule_number")
            .ok_or_else(|| "rule_number is required and must be >= 1.".to_string())?;
        let points = sub_int(opts, "points")
            .ok_or_else(|| "points is required and must be >= 0.".to_string())?;

        if rule_number < 1 {
            return Err("rule_number must be >= 1.".to_string());
        }
        if points < 0 {
            return Err("points must be >= 0.".to_string());
        }

        self.validate_rule_exists(guild_id, rule_number).await?;
        self.escalation
            .set_rule_points(guild_id, rule_number, points)
            .await
            .map_err(|e| format!("Failed to save rule escalation points: {e}"))?;

        Ok(format!(
            "Rule **#{rule_number}** now awards **{points}** escalation points."
        ))
    }

    async fn cmd_add_tier(&self, guild_id: &str, opts: &[CommandOption]) -> Result<String, String> {
        let threshold_points = sub_int(opts, "threshold_points")
            .ok_or_else(|| "threshold_points is required and must be >= 1.".to_string())?;
        if threshold_points < 1 {
            return Err("threshold_points must be >= 1.".to_string());
        }
        let action = sub_string(opts, "action")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let duration_raw = sub_string(opts, "duration").unwrap_or_default().trim();
        let rule_number = sub_int(opts, "rule_number");

        let mut duration_secs: i64 = 0;
        match action.as_str() {
            "warn" | "jail" => {}
            "timeout" => {
                if duration_raw.is_empty() {
                    return Err(
                        "duration is required for timeout tier (e.g. 10m, 2h, 1d).".to_string()
                    );
                }
                let dur = parse_duration(duration_raw)
                    .map_err(|e| format!("Invalid timeout duration: {e}"))?;
                let secs = dur.num_seconds();
                if secs <= 0 || secs > MAX_TIMEOUT_SECS {
                    return Err("Timeout duration must be between 1s and 28d.".to_string());
                }
                duration_secs = secs;
            }
            "rule_ban" => {
                let rn = rule_number
                    .ok_or_else(|| "rule_number is required for action `rule_ban`.".to_string())?;
                if rn < 1 {
                    return Err("rule_number must be >= 1.".to_string());
                }
                self.validate_rule_exists(guild_id, rn).await?;
            }
            _ => {
                return Err(
                    "Invalid action. Expected one of: warn, timeout, jail, rule_ban.".to_string(),
                );
            }
        }

        if action != "rule_ban" {
            if let Some(rn) = rule_number {
                if rn < 1 {
                    return Err("rule_number must be >= 1.".to_string());
                }
                self.validate_rule_exists(guild_id, rn).await?;
            }
        }

        self.escalation
            .upsert_tier(
                guild_id,
                threshold_points,
                &action,
                duration_secs,
                rule_number,
            )
            .await
            .map_err(|e| format!("Failed to save escalation tier: {e}"))?;

        let extra = match action.as_str() {
            "timeout" => format!(
                " ({})",
                format_duration(ChronoDuration::seconds(duration_secs))
            ),
            "rule_ban" => format!(" (Rule #{})", rule_number.unwrap_or(0)),
            _ => String::new(),
        };
        Ok(format!(
            "Saved escalation tier at **{threshold_points}** points -> `{action}`{extra}."
        ))
    }

    async fn cmd_remove_tier(
        &self,
        guild_id: &str,
        opts: &[CommandOption],
    ) -> Result<String, String> {
        let threshold_points = sub_int(opts, "threshold_points")
            .ok_or_else(|| "threshold_points is required.".to_string())?;
        let removed = self
            .escalation
            .remove_tier(guild_id, threshold_points)
            .await
            .map_err(|e| format!("Failed to remove escalation tier: {e}"))?;
        if removed {
            Ok(format!(
                "Removed escalation tier at **{threshold_points}** points."
            ))
        } else {
            Err(format!(
                "No escalation tier exists at **{threshold_points}** points."
            ))
        }
    }

    async fn cmd_config(&self, guild_id: &str, opts: &[CommandOption]) -> Result<String, String> {
        let mut settings = self
            .security
            .get_settings(guild_id)
            .await
            .map_err(|e| format!("Failed to load security settings: {e}"))?;

        if let Some(enabled) = sub_bool(opts, "enabled") {
            settings.escalation_enabled = enabled;
        }
        if let Some(decay) = sub_int(opts, "decay_per_day") {
            if decay < 0 {
                return Err("decay_per_day must be >= 0.".to_string());
            }
            settings.escalation_decay_per_day = decay;
        }
        if let Some(rn) = sub_int(opts, "default_rule_number") {
            if rn < 1 {
                return Err("default_rule_number must be >= 1.".to_string());
            }
            self.validate_rule_exists(guild_id, rn).await?;
            settings.default_filter_rule_number = Some(rn);
        }

        let enabled = settings.escalation_enabled;
        let decay = settings.escalation_decay_per_day;
        let default_rule = settings.default_filter_rule_number;

        self.security
            .upsert_settings(settings)
            .await
            .map_err(|e| format!("Failed to save escalation config: {e}"))?;

        Ok(format!(
            "Escalation config updated: enabled=`{enabled}`, decay_per_day=`{decay}`, default_filter_rule=`{}`.",
            default_rule
                .map(|r| format!("#{r}"))
                .unwrap_or_else(|| "none".to_string())
        ))
    }

    async fn cmd_status(&self, guild_id: &str, opts: &[CommandOption]) -> Result<String, String> {
        let settings = self
            .security
            .get_settings(guild_id)
            .await
            .map_err(|e| format!("Failed to load security settings: {e}"))?;
        let now_ms = (self.clock)();

        if let Some(user_id) = sub_user_id(opts, "user") {
            let points = self
                .escalation
                .get_user_points_decayed(
                    guild_id,
                    user_id,
                    settings.escalation_decay_per_day,
                    now_ms,
                )
                .await
                .map_err(|e| format!("Failed to load user escalation points: {e}"))?;
            let tiers = self
                .escalation
                .list_tiers(guild_id)
                .await
                .map_err(|e| format!("Failed to load escalation tiers: {e}"))?;
            let next_tier = tiers.iter().find(|t| t.threshold_points > points);
            let next_str = match next_tier {
                Some(t) => format!("Next tier: `{}` at {} pts", t.action, t.threshold_points),
                None if !tiers.is_empty() => "At or above maximum tier.".to_string(),
                None => "No tiers configured.".to_string(),
            };
            return Ok(format!(
                "Escalation status for <@{user_id}>: **{points}** decayed points (decay: {}/day). {next_str}",
                settings.escalation_decay_per_day
            ));
        }

        let rules_pts = self
            .escalation
            .list_rule_points(guild_id)
            .await
            .map_err(|e| format!("Failed to load rule points: {e}"))?;
        let tiers = self
            .escalation
            .list_tiers(guild_id)
            .await
            .map_err(|e| format!("Failed to load escalation tiers: {e}"))?;

        let mut out = format!(
            "**Escalation Configuration**\nEnabled: `{}` | Decay: `{}` pts/day | Default Filter Rule: `{}`\n",
            settings.escalation_enabled,
            settings.escalation_decay_per_day,
            settings
                .default_filter_rule_number
                .map(|r| format!("#{r}"))
                .unwrap_or_else(|| "none".to_string())
        );

        out.push_str("\n**Rule Points:**\n");
        if rules_pts.is_empty() {
            out.push_str("- (none configured)\n");
        } else {
            for rp in &rules_pts {
                out.push_str(&format!("- Rule #{}: {} pts\n", rp.rule_number, rp.points));
            }
        }

        out.push_str("\n**Tiers:**\n");
        if tiers.is_empty() {
            out.push_str("- (none configured)\n");
        } else {
            for t in &tiers {
                let extra = match t.action.as_str() {
                    "timeout" => format!(
                        " ({})",
                        format_duration(ChronoDuration::seconds(t.duration_secs))
                    ),
                    "rule_ban" => format!(" (Rule #{})", t.rule_number.unwrap_or(0)),
                    _ => String::new(),
                };
                out.push_str(&format!(
                    "- {} pts -> `{}`{}\n",
                    t.threshold_points, t.action, extra
                ));
            }
        }

        Ok(truncate_runes(out.trim(), 2000))
    }

    async fn cmd_reset(&self, guild_id: &str, opts: &[CommandOption]) -> Result<String, String> {
        let user_id =
            sub_user_id(opts, "user").ok_or_else(|| "Target user is required.".to_string())?;
        let now_ms = (self.clock)();
        self.escalation
            .set_user_points(guild_id, user_id, 0, now_ms)
            .await
            .map_err(|e| format!("Failed to reset user points: {e}"))?;
        Ok(format!(
            "Reset escalation points for <@{user_id}> to **0**."
        ))
    }

    pub(super) async fn validate_rule_exists(
        &self,
        guild_id: &str,
        rule_number: i64,
    ) -> Result<(), String> {
        match self.rules.get(guild_id, rule_number).await {
            Ok(_) => Ok(()),
            Err(StoreError::RuleNotFound) => Err(format!(
                "Rule #{rule_number} does not exist; use `/rules view` or `/rules-manage` first."
            )),
            Err(err) => Err(format!("Failed to validate rule #{rule_number}: {err}")),
        }
    }

    async fn process_violation(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        user_id: &str,
        actor_id: &str,
        rule_number: i64,
        reason: &str,
    ) -> Result<ViolationOutcome, String> {
        if guild_id.is_empty() || user_id.is_empty() {
            return Err("Guild and user ID are required.".to_string());
        }
        let settings = self
            .security
            .get_settings(guild_id)
            .await
            .map_err(|e| format!("Failed to load security settings: {e}"))?;
        if !settings.escalation_enabled {
            return Ok(ViolationOutcome::Disabled);
        }

        self.validate_rule_exists(guild_id, rule_number).await?;

        let points = self
            .escalation
            .get_rule_points(guild_id, rule_number)
            .await
            .map_err(|e| format!("Failed to lookup rule points: {e}"))?
            .unwrap_or(0);
        if points <= 0 {
            return Ok(ViolationOutcome::NoPointsConfigured);
        }

        let now_ms = (self.clock)();
        let (decayed_prev, new_points) = self
            .escalation
            .add_user_points_atomic(
                guild_id,
                user_id,
                points,
                settings.escalation_decay_per_day,
                now_ms,
            )
            .await
            .map_err(|e| format!("Failed to update user escalation points: {e}"))?;

        let tiers = self
            .escalation
            .list_tiers(guild_id)
            .await
            .map_err(|e| format!("Failed to load escalation tiers: {e}"))?;

        let selected = select_escalation_tier(&tiers, decayed_prev, new_points).cloned();
        let Some(tier) = selected else {
            return Ok(ViolationOutcome::PointsAdded {
                added: points,
                new_points,
                tier_summary: None,
            });
        };

        let effective_mod_id = if is_valid_snowflake(actor_id) {
            actor_id.to_string()
        } else {
            let bot_id = client.bot_user_id();
            if !bot_id.is_empty() {
                bot_id
            } else {
                "system".to_string()
            }
        };
        let trimmed_reason = reason.trim();
        let esc_reason = if trimmed_reason.is_empty() {
            format!(
                "Escalation threshold {} pts reached (Rule #{rule_number}, total {new_points} pts)",
                tier.threshold_points
            )
        } else {
            format!(
                "{trimmed_reason} [Escalation: {} pts tier, total {new_points} pts]",
                tier.threshold_points
            )
        };

        let tier_result = match tier.action.as_str() {
            "warn" => self
                .mod_svc
                .warn(
                    Arc::clone(&client),
                    guild_id,
                    &effective_mod_id,
                    user_id,
                    rule_number,
                    &esc_reason,
                )
                .await
                .map_err(|e| e.to_string()),
            "timeout" => {
                let dur_str = format_duration(ChronoDuration::seconds(tier.duration_secs.max(1)));
                self.mod_svc
                    .timeout(
                        Arc::clone(&client),
                        guild_id,
                        &effective_mod_id,
                        user_id,
                        &dur_str,
                        rule_number,
                        &esc_reason,
                    )
                    .await
                    .map_err(|e| e.to_string())
            }
            "jail" => {
                if let Some(q) = self.quarantine.as_ref() {
                    match resolve_rule_reason_with_repo(
                        Some(&self.rules),
                        guild_id,
                        rule_number,
                        &esc_reason,
                    )
                    .await
                    {
                        Ok(full_reason) => {
                            q.apply_jail(
                                Arc::clone(&client),
                                guild_id,
                                user_id,
                                &effective_mod_id,
                                &full_reason,
                            )
                            .await
                        }
                        Err(e) => Err(e.to_string()),
                    }
                } else {
                    Err("Quarantine enforcer is not configured for jail tier.".to_string())
                }
            }
            "rule_ban" => {
                let ban_rule = tier.rule_number.unwrap_or(rule_number);
                self.mod_svc
                    .ban(
                        Arc::clone(&client),
                        guild_id,
                        &effective_mod_id,
                        user_id,
                        ban_rule,
                        &esc_reason,
                        0,
                        "",
                    )
                    .await
                    .map_err(|e| e.to_string())
            }
            other => {
                error!(guild_id, action = other, "unknown escalation tier action");
                return Err(format!("Unknown escalation tier action: {other}"));
            }
        };

        let action_summary = match tier_result {
            Ok(summary) => summary,
            Err(err) => {
                let lower = err.to_ascii_lowercase();
                let ev_type = if lower.contains("hierarchy")
                    || lower.contains("administrator")
                    || lower.contains("owner")
                    || lower.contains("higher role")
                {
                    "bot_hierarchy_error"
                } else {
                    "bot_permission_error"
                };
                log_enforcement_error(
                    self.audit.as_ref(),
                    Arc::clone(&client),
                    guild_id,
                    ev_type,
                    &format!("Escalation ({})", tier.action),
                    user_id,
                    &err,
                )
                .await;
                return Ok(ViolationOutcome::PointsAdded {
                    added: points,
                    new_points,
                    tier_summary: Some(format!("Tier `{}` failed: {err}", tier.action)),
                });
            }
        };

        if let Some(audit) = &self.audit {
            audit
                .log_bot_action(
                    client,
                    ModAuditEntry {
                        guild_id: guild_id.to_string(),
                        event_type: "bot_escalation".to_string(),
                        action: format!("Escalation ({})", tier.action),
                        target_id: user_id.to_string(),
                        moderator_id: effective_mod_id,
                        reason: esc_reason,
                        details: format!(
                            "Rule #{rule_number} (+{points} pts) | {decayed_prev} -> {new_points} pts (threshold {})",
                            tier.threshold_points
                        ),
                    },
                )
                .await;
        }

        Ok(ViolationOutcome::PointsAdded {
            added: points,
            new_points,
            tier_summary: Some(action_summary),
        })
    }

    pub fn preview_decayed_points(
        stored: i64,
        updated_at_ms: i64,
        decay_per_day: i64,
        now_ms: i64,
    ) -> i64 {
        compute_decayed_points(stored, updated_at_ms, decay_per_day, now_ms)
    }
}

enum ViolationOutcome {
    Disabled,
    NoPointsConfigured,
    PointsAdded {
        added: i64,
        new_points: i64,
        tier_summary: Option<String>,
    },
}

#[async_trait]
impl EscalationTrigger for EscalationService {
    async fn record_rule_violation(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        user_id: &str,
        actor_id: &str,
        rule_number: i64,
        reason: &str,
    ) -> Result<Option<String>, String> {
        match self
            .process_violation(client, guild_id, user_id, actor_id, rule_number, reason)
            .await?
        {
            ViolationOutcome::Disabled | ViolationOutcome::NoPointsConfigured => Ok(None),
            ViolationOutcome::PointsAdded { tier_summary, .. } => Ok(tier_summary),
        }
    }
}

fn sub_string<'a>(opts: &'a [CommandOption], name: &str) -> Option<&'a str> {
    opts.iter()
        .find(|o| o.name == name)
        .and_then(|o| match &o.value {
            CommandOptionValue::String(s) => Some(s.as_str()),
            _ => None,
        })
}

fn sub_int(opts: &[CommandOption], name: &str) -> Option<i64> {
    opts.iter()
        .find(|o| o.name == name)
        .and_then(|o| match o.value {
            CommandOptionValue::Integer(v) => Some(v),
            _ => None,
        })
}

fn sub_bool(opts: &[CommandOption], name: &str) -> Option<bool> {
    opts.iter()
        .find(|o| o.name == name)
        .and_then(|o| match o.value {
            CommandOptionValue::Boolean(v) => Some(v),
            _ => None,
        })
}

fn sub_user_id<'a>(opts: &'a [CommandOption], name: &str) -> Option<&'a str> {
    opts.iter()
        .find(|o| o.name == name)
        .and_then(|o| match &o.value {
            CommandOptionValue::User(s) => Some(s.as_str()),
            _ => None,
        })
}

pub fn register(
    router: &Router,
    security: Arc<SecurityRepo>,
    escalation: Arc<EscalationRepo>,
    rules: Arc<RuleRepo>,
    mod_svc: Arc<ModerationService>,
    quarantine: Option<Arc<dyn QuarantineEnforcer>>,
    audit: Option<Arc<dyn ModAuditLogger>>,
) -> Arc<EscalationService> {
    let svc = Arc::new(EscalationService::new(
        security, escalation, rules, mod_svc, quarantine, audit,
    ));
    register_service(router, svc)
}

#[allow(clippy::too_many_arguments)]
pub fn register_with_theme(
    router: &Router,
    security: Arc<SecurityRepo>,
    escalation: Arc<EscalationRepo>,
    rules: Arc<RuleRepo>,
    mod_svc: Arc<ModerationService>,
    quarantine: Option<Arc<dyn QuarantineEnforcer>>,
    audit: Option<Arc<dyn ModAuditLogger>>,
    guilds: Arc<GuildRepo>,
    default_embed_color: u32,
) -> Arc<EscalationService> {
    let svc = Arc::new(
        EscalationService::new(security, escalation, rules, mod_svc, quarantine, audit)
            .with_theme(guilds, default_embed_color),
    );
    register_service(router, svc)
}

fn register_service(router: &Router, svc: Arc<EscalationService>) -> Arc<EscalationService> {
    let guild_ctx = Some(vec![InteractionContextType::Guild]);

    // /escalation
    {
        let s = Arc::clone(&svc);
        router.register_command(
            CommandDef {
                name: "escalation".to_string(),
                description: "Configure rule infraction points, decay, and escalation tiers"
                    .to_string(),
                description_localizations: tr_de_loc(
                    "Kural ihlal puanlarını, düşüşü ve kademeli ceza seviyelerini yapılandır",
                    "Regelverstoßpunkte, Abbau und Eskalationsstufen konfigurieren",
                ),
                default_member_permissions: Some(Permissions::MANAGE_GUILD),
                dm_permission: Some(false),
                contexts: guild_ctx.clone(),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::SubCommand,
                        name: "panel".to_string(),
                        description: "Open the interactive escalation manager".to_string(),
                        options: vec![],
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::SubCommand,
                        name: "set-rule".to_string(),
                        description: "Assign escalation points to a server rule".to_string(),
                        options: vec![
                            CommandOptionDef {
                                kind: CommandOptionType::Integer,
                                name: "rule_number".to_string(),
                                description: "Rule number (from /rules)".to_string(),
                                required: true,
                                min_value: Some(1),
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::Integer,
                                name: "points".to_string(),
                                description: "Points awarded per violation (>= 0)".to_string(),
                                required: true,
                                min_value: Some(0),
                                ..Default::default()
                            },
                        ],
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::SubCommand,
                        name: "add-tier".to_string(),
                        description: "Add or update an escalation punishment tier".to_string(),
                        options: vec![
                            CommandOptionDef {
                                kind: CommandOptionType::Integer,
                                name: "threshold_points".to_string(),
                                description: "Point threshold to trigger this tier (>= 1)"
                                    .to_string(),
                                required: true,
                                min_value: Some(1),
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::String,
                                name: "action".to_string(),
                                description: "Punishment action".to_string(),
                                required: true,
                                choices: vec![
                                    CommandChoice {
                                        name: "Warn".to_string(),
                                        value: "warn".to_string(),
                                        ..Default::default()
                                    },
                                    CommandChoice {
                                        name: "Timeout".to_string(),
                                        value: "timeout".to_string(),
                                        ..Default::default()
                                    },
                                    CommandChoice {
                                        name: "Jail".to_string(),
                                        value: "jail".to_string(),
                                        ..Default::default()
                                    },
                                    CommandChoice {
                                        name: "Rule Ban".to_string(),
                                        value: "rule_ban".to_string(),
                                        ..Default::default()
                                    },
                                ],
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::String,
                                name: "duration".to_string(),
                                description: "Timeout duration (required for timeout, e.g. 1h)"
                                    .to_string(),
                                required: false,
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::Integer,
                                name: "rule_number".to_string(),
                                description: "Rule number for rule_ban".to_string(),
                                required: false,
                                min_value: Some(1),
                                ..Default::default()
                            },
                        ],
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::SubCommand,
                        name: "remove-tier".to_string(),
                        description: "Remove an escalation tier by threshold".to_string(),
                        options: vec![CommandOptionDef {
                            kind: CommandOptionType::Integer,
                            name: "threshold_points".to_string(),
                            description: "Threshold points of the tier to remove".to_string(),
                            required: true,
                            min_value: Some(1),
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::SubCommand,
                        name: "config".to_string(),
                        description: "Configure escalation toggle, daily decay, and default rule"
                            .to_string(),
                        options: vec![
                            CommandOptionDef {
                                kind: CommandOptionType::Boolean,
                                name: "enabled".to_string(),
                                description: "Enable or disable automatic escalation".to_string(),
                                required: false,
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::Integer,
                                name: "decay_per_day".to_string(),
                                description: "Points decayed per full 24h day (>= 0)".to_string(),
                                required: false,
                                min_value: Some(0),
                                ..Default::default()
                            },
                            CommandOptionDef {
                                kind: CommandOptionType::Integer,
                                name: "default_rule_number".to_string(),
                                description: "Default rule number used by filter escalation"
                                    .to_string(),
                                required: false,
                                min_value: Some(1),
                                ..Default::default()
                            },
                        ],
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::SubCommand,
                        name: "status".to_string(),
                        description: "View escalation configuration or a user's decayed points"
                            .to_string(),
                        options: vec![CommandOptionDef {
                            kind: CommandOptionType::User,
                            name: "user".to_string(),
                            description: "Optional member whose decayed points to inspect"
                                .to_string(),
                            required: false,
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::SubCommand,
                        name: "reset".to_string(),
                        description: "Reset a member's escalation points to 0".to_string(),
                        options: vec![CommandOptionDef {
                            kind: CommandOptionType::User,
                            name: "user".to_string(),
                            description: "Member whose escalation points to reset".to_string(),
                            required: true,
                            ..Default::default()
                        }],
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            Permissions::MANAGE_GUILD,
            move |client, interaction| {
                let s = Arc::clone(&s);
                Box::pin(async move {
                    s.handle_escalation_cmd(client, interaction).await;
                })
            },
        );
    }

    // /infract
    {
        let s = Arc::clone(&svc);
        router.register_command(
            CommandDef {
                name: "infract".to_string(),
                description: "Record a rule violation infraction and trigger escalation"
                    .to_string(),
                description_localizations: tr_de_loc(
                    "Bir kural ihlali kaydet ve kademeli cezayı tetikle",
                    "Einen Regelverstoß erfassen und die Eskalation auslösen",
                ),
                default_member_permissions: Some(Permissions::MODERATE_MEMBERS),
                dm_permission: Some(false),
                contexts: guild_ctx,
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::User,
                        name: "user".to_string(),
                        description: "Member who violated the rule".to_string(),
                        required: true,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::Integer,
                        name: "rule_number".to_string(),
                        description: "Server rule number violated (from /rules)".to_string(),
                        required: true,
                        min_value: Some(1),
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "reason".to_string(),
                        description: "Additional reason for the infraction".to_string(),
                        required: false,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            Permissions::MODERATE_MEMBERS,
            move |client, interaction| {
                let s = Arc::clone(&s);
                Box::pin(async move {
                    s.handle_infract_cmd(client, interaction).await;
                })
            },
        );
    }

    // esc_ui:
    {
        let s = Arc::clone(&svc);
        router.register_component_with_perm(
            ESC_UI_PREFIX,
            Permissions::MANAGE_GUILD,
            true,
            move |client, interaction| {
                let s = Arc::clone(&s);
                Box::pin(async move {
                    s.handle_escalation_component(client, interaction).await;
                })
            },
        );
    }

    // esc_modal:
    {
        let s = Arc::clone(&svc);
        router.register_modal_with_perm(
            ESC_MODAL_PREFIX,
            Permissions::MANAGE_GUILD,
            true,
            move |client, interaction| {
                let s = Arc::clone(&s);
                Box::pin(async move {
                    s.handle_escalation_modal(client, interaction).await;
                })
            },
        );
    }

    svc
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tier(threshold_points: i64, action: &str) -> EscalationTier {
        EscalationTier {
            id: threshold_points,
            guild_id: "g1".to_string(),
            threshold_points,
            action: action.to_string(),
            duration_secs: 0,
            rule_number: None,
        }
    }

    #[test]
    fn tier_crossing_and_max_tier_repeat_semantics() {
        let tiers = vec![tier(5, "warn"), tier(10, "timeout"), tier(20, "rule_ban")];

        // 0 -> 4: no tier
        assert!(select_escalation_tier(&tiers, 0, 4).is_none());
        // 0 -> 5: crosses 5
        assert_eq!(
            select_escalation_tier(&tiers, 0, 5).map(|t| t.threshold_points),
            Some(5)
        );
        // 4 -> 12: crosses both 5 and 10, picks highest crossed (10)
        assert_eq!(
            select_escalation_tier(&tiers, 4, 12).map(|t| t.threshold_points),
            Some(10)
        );
        // 12 -> 14: already >= 10, didn't cross 20 -> no tier
        assert!(select_escalation_tier(&tiers, 12, 14).is_none());
        // 20 -> 25: already >= max tier (20) -> repeats max tier
        assert_eq!(
            select_escalation_tier(&tiers, 20, 25).map(|t| t.threshold_points),
            Some(20)
        );
    }

    #[test]
    fn decay_formula_matches_integer_days() {
        let day = 86_400_000_i64;
        assert_eq!(
            EscalationService::preview_decayed_points(10, 1000, 2, 1000 + day - 1),
            10
        );
        assert_eq!(
            EscalationService::preview_decayed_points(10, 1000, 2, 1000 + day),
            8
        );
        assert_eq!(
            EscalationService::preview_decayed_points(10, 1000, 2, 1000 + 6 * day),
            0
        );
    }
}
