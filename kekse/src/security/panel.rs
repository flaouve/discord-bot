use std::collections::HashMap;
use std::sync::Arc;

use crate::bot::embed::{channel_status, role_status, sanitize_embed_bounds, status_badge};
use crate::bot::{
    apply_guild_theme, check_bot_hierarchy_over_role, invoker_id, reply_ephemeral, truncate_runes,
    ActionRow, ButtonStyle, ChannelType, Component, DiscordClient, Embed, EmbedField, Interaction,
    InteractionResponse, InteractionResponseData, InteractionResponseType, Permissions,
    SelectMenuKind, SelectOption, TextInputStyle, EPHEMERAL_FLAG,
};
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
        let (tab, iso_mode) = parse_section(section);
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
            .build_section_embed(&interaction.guild_id, &settings, tab, iso_mode, notice)
            .await;
        let components = build_section_components(&settings, tab, iso_mode);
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

    pub(super) async fn build_section_embed(
        &self,
        guild_id: &str,
        s: &SecuritySettings,
        tab: &str,
        iso_mode: &str,
        notice: &str,
    ) -> Embed {
        let description_prefix = if notice.is_empty() {
            String::new()
        } else {
            format!("> {notice}\n\n")
        };

        let (title, body, fields) = match tab {
            "honeypot" => (
                "Security • Honeypot",
                "Catch automated spambots by designating a bait channel no real member should message.",
                vec![
                    EmbedField {
                        name: "Status".to_string(),
                        value: status_badge(s.honeypot_enabled).to_string(),
                        inline: true,
                    },
                    EmbedField {
                        name: "Channel".to_string(),
                        value: channel_status(&s.honeypot_channel_id, "Not configured"),
                        inline: true,
                    },
                    EmbedField {
                        name: "Action".to_string(),
                        value: format!("`{}`", s.honeypot_action),
                        inline: true,
                    },
                    EmbedField {
                        name: "Rule #".to_string(),
                        value: s
                            .honeypot_rule_number
                            .map(|n| format!("Rule {n}"))
                            .unwrap_or_else(|| "None".to_string()),
                        inline: true,
                    },
                    EmbedField {
                        name: "Delete Message Days".to_string(),
                        value: format!("{} day(s)", s.honeypot_delete_days),
                        inline: true,
                    },
                ],
            ),
            "filters" => {
                let exts = if s.allowed_extensions.is_empty() {
                    "(none)".to_string()
                } else {
                    s.allowed_extensions.join(", ")
                };
                let blocked = if s.custom_blocked_domains.is_empty() {
                    "(none)".to_string()
                } else {
                    truncate_runes(&s.custom_blocked_domains.join(", "), 512)
                };
                let allowed = if s.custom_allowed_domains.is_empty() {
                    "(none)".to_string()
                } else {
                    truncate_runes(&s.custom_allowed_domains.join(", "), 512)
                };
                (
                    "Security • Link & File Filters",
                    "Manage security log routing, filter actions, allowed file extensions, and custom domain lists.",
                    vec![
                        EmbedField {
                            name: "Security Log Channel".to_string(),
                            value: channel_status(&s.security_log_channel_id, "Fallback to modlog"),
                            inline: true,
                        },
                        EmbedField {
                            name: "Link Filter".to_string(),
                            value: format!(
                                "{} • Action: `{}`",
                                status_badge(s.link_filter_enabled),
                                s.link_action
                            ),
                            inline: true,
                        },
                        EmbedField {
                            name: "File Filter".to_string(),
                            value: format!(
                                "{} • Action: `{}`",
                                status_badge(s.file_filter_enabled),
                                s.file_action
                            ),
                            inline: true,
                        },
                        EmbedField {
                            name: "Link Guards".to_string(),
                            value: format!(
                                "Phishing: {} | Masked: {} | Malicious URL: {}",
                                status_badge(s.phishing_block_enabled),
                                status_badge(s.masked_link_block_enabled),
                                status_badge(s.malicious_url_ext_block_enabled)
                            ),
                            inline: false,
                        },
                        EmbedField {
                            name: "Allowed File Extensions".to_string(),
                            value: truncate_runes(&format!("`{exts}`"), 1024),
                            inline: false,
                        },
                        EmbedField {
                            name: "Custom Blocked Domains".to_string(),
                            value: blocked,
                            inline: true,
                        },
                        EmbedField {
                            name: "Custom Allowed Domains".to_string(),
                            value: allowed,
                            inline: true,
                        },
                    ],
                )
            }
            "antiraid" => (
                "Security • Anti-Raid (Admin)",
                "Protect against coordinated join raids and brand-new throwaway accounts.",
                vec![
                    EmbedField {
                        name: "Anti-Raid".to_string(),
                        value: status_badge(s.anti_raid_enabled).to_string(),
                        inline: true,
                    },
                    EmbedField {
                        name: "Lockdown".to_string(),
                        value: if s.lockdown_active {
                            "🔴 ACTIVE".to_string()
                        } else {
                            "⚪ Inactive".to_string()
                        },
                        inline: true,
                    },
                    EmbedField {
                        name: "Action".to_string(),
                        value: format!("`{}`", s.anti_raid_action),
                        inline: true,
                    },
                    EmbedField {
                        name: "Min Account Age".to_string(),
                        value: format!("{} day(s)", s.min_account_age_days),
                        inline: true,
                    },
                    EmbedField {
                        name: "Join Rate Limit".to_string(),
                        value: format!("{} joins / {}s", s.join_rate_limit, s.join_rate_window_secs),
                        inline: true,
                    },
                    EmbedField {
                        name: "Timeout Duration".to_string(),
                        value: format!("{}s", s.anti_raid_timeout_secs),
                        inline: true,
                    },
                ],
            ),
            "antinuke" => (
                "Security • Anti-Nuke & Webhooks (Admin)",
                "Defend against mass deletions, mass bans/kicks, and compromised webhook spam.",
                vec![
                    EmbedField {
                        name: "Anti-Nuke".to_string(),
                        value: status_badge(s.anti_nuke_enabled).to_string(),
                        inline: true,
                    },
                    EmbedField {
                        name: "Webhook Guard".to_string(),
                        value: status_badge(s.webhook_protection_enabled).to_string(),
                        inline: true,
                    },
                    EmbedField {
                        name: "Auto-Restore".to_string(),
                        value: status_badge(s.anti_nuke_auto_restore).to_string(),
                        inline: true,
                    },
                    EmbedField {
                        name: "Channel Delete Limit".to_string(),
                        value: format!(
                            "{} / {}s",
                            s.channel_delete_limit, s.channel_delete_window_secs
                        ),
                        inline: true,
                    },
                    EmbedField {
                        name: "Role Delete Limit".to_string(),
                        value: format!("{} / {}s", s.role_delete_limit, s.role_delete_window_secs),
                        inline: true,
                    },
                    EmbedField {
                        name: "Ban / Kick Limits".to_string(),
                        value: format!(
                            "Ban: {}/{}s • Kick: {}/{}s",
                            s.ban_limit, s.ban_window_secs, s.kick_limit, s.kick_window_secs
                        ),
                        inline: true,
                    },
                    EmbedField {
                        name: "Webhook Spam Limits".to_string(),
                        value: format!(
                            "{} mentions • {} msgs / {}s",
                            s.webhook_spam_mention_limit,
                            s.webhook_spam_msg_limit,
                            s.webhook_spam_window_secs
                        ),
                        inline: false,
                    },
                ],
            ),
            "isolation" => {
                let q_channels = format_channel_list(&s.quarantine_channel_ids);
                let j_channels = format_channel_list(&s.jail_channel_ids);
                let mode_label = if iso_mode == "jail" {
                    "Jail"
                } else {
                    "Quarantine"
                };
                (
                    "Security • Quarantine & Jail",
                    "Configure restricted roles and allowed channels. Currently editing the selected isolation mode.",
                    vec![
                        EmbedField {
                            name: "Active Edit Target".to_string(),
                            value: format!("**{mode_label}**"),
                            inline: false,
                        },
                        EmbedField {
                            name: "Quarantine Role".to_string(),
                            value: role_status(&s.quarantine_role_id),
                            inline: true,
                        },
                        EmbedField {
                            name: "Quarantine Allowed Rooms".to_string(),
                            value: q_channels,
                            inline: true,
                        },
                        EmbedField {
                            name: "Jail Role".to_string(),
                            value: role_status(&s.jail_role_id),
                            inline: true,
                        },
                        EmbedField {
                            name: "Jail Allowed Rooms".to_string(),
                            value: j_channels,
                            inline: true,
                        },
                    ],
                )
            }
            _ => {
                let exts = if s.allowed_extensions.is_empty() {
                    "(none)".to_string()
                } else {
                    s.allowed_extensions.join(", ")
                };
                let lockdown_str = if s.lockdown_active {
                    "🔴 ACTIVE"
                } else {
                    "⚪ Inactive"
                };
                (
                    "Security Control Center",
                    "Configure automated security protections for this server using the tabs and quick toggles below.",
                    vec![
                        EmbedField {
                            name: "Security Log".to_string(),
                            value: channel_status(&s.security_log_channel_id, "Fallback to modlog"),
                            inline: true,
                        },
                        EmbedField {
                            name: "Honeypot".to_string(),
                            value: truncate_runes(
                                &format!(
                                    "{} • {} • `{}`",
                                    status_badge(s.honeypot_enabled),
                                    channel_status(&s.honeypot_channel_id, "Not set"),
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
                                    "{} • Phishing: {} | Masked: {} | Malicious URL: {}\nAction: `{}` • Blocked: {} • Allowed: {}",
                                    status_badge(s.link_filter_enabled),
                                    status_badge(s.phishing_block_enabled),
                                    status_badge(s.masked_link_block_enabled),
                                    status_badge(s.malicious_url_ext_block_enabled),
                                    s.link_action,
                                    s.custom_blocked_domains.len(),
                                    s.custom_allowed_domains.len()
                                ),
                                1024,
                            ),
                            inline: false,
                        },
                        EmbedField {
                            name: "File Filter".to_string(),
                            value: truncate_runes(
                                &format!(
                                    "{} • Action: `{}`\nAllowed: `{}`",
                                    status_badge(s.file_filter_enabled),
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
                                    "{} • Age: {}d • Rate: {}/{}s • Action: `{}` • Lockdown: {}",
                                    status_badge(s.anti_raid_enabled),
                                    s.min_account_age_days,
                                    s.join_rate_limit,
                                    s.join_rate_window_secs,
                                    s.anti_raid_action,
                                    lockdown_str
                                ),
                                1024,
                            ),
                            inline: false,
                        },
                        EmbedField {
                            name: "Anti-Nuke & Webhooks".to_string(),
                            value: format!(
                                "Anti-Nuke: {} • Webhook Guard: {} • Auto-Restore: {}",
                                status_badge(s.anti_nuke_enabled),
                                status_badge(s.webhook_protection_enabled),
                                status_badge(s.anti_nuke_auto_restore)
                            ),
                            inline: false,
                        },
                        EmbedField {
                            name: "Quarantine & Jail".to_string(),
                            value: format!(
                                "Quarantine: {} ({} rooms) • Jail: {} ({} rooms)",
                                role_status(&s.quarantine_role_id),
                                s.quarantine_channel_ids.len(),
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
                reply_ephemeral(client.as_ref(), &interaction, "Please select a role.").await;
                return;
            };
            if role_id == &guild_id {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    "Cannot assign @everyone as an isolation role.",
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
                        format!("Set Jail role to <@&{role_id}>.")
                    } else {
                        s.quarantine_role_id = role_id.clone();
                        format!("Set Quarantine role to <@&{role_id}>.")
                    }
                },
            )
            .await;
            return;
        }

        if let Some(mode) = action.strip_prefix("iso_ch:") {
            let target_mode = normalize_iso_mode(mode);
            let Some(ch_id) = data.values.first() else {
                reply_ephemeral(client.as_ref(), &interaction, "Please select a channel.").await;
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
                        "Jail"
                    } else {
                        "Quarantine"
                    };
                    if let Some(pos) = list.iter().position(|id| id == &ch_id) {
                        list.remove(pos);
                        format!("Removed <#{ch_id}> from {label} allowed rooms.")
                    } else {
                        list.push(ch_id.clone());
                        format!("Added <#{ch_id}> to {label} allowed rooms.")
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
                        "Cleared Jail role.".to_string()
                    } else {
                        s.quarantine_role_id.clear();
                        "Cleared Quarantine role.".to_string()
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
                        "Cleared Jail allowed rooms.".to_string()
                    } else {
                        s.quarantine_channel_ids.clear();
                        "Cleared Quarantine allowed rooms.".to_string()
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
                        "Administrator or server owner permission is required for Anti-Raid and Anti-Nuke settings.",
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
                open_file_exts_modal(client.as_ref(), &interaction, &current).await;
            }
            "file_exts_reset" => {
                self.toggle_field_at(client.as_ref(), &interaction, "overview", |s| {
                    s.allowed_extensions = DEFAULT_ALLOWED_EXTENSIONS
                        .iter()
                        .map(|ext| (*ext).to_string())
                        .collect();
                    "Reset allowed file extensions to defaults.".to_string()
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
                open_domains_modal(client.as_ref(), &interaction, &blocked, &allowed).await;
            }
            "hp_modal" => {
                let (rule_num, del_days) = self
                    .security
                    .get_settings(&guild_id)
                    .await
                    .map(|s| (s.honeypot_rule_number, s.honeypot_delete_days))
                    .unwrap_or((None, 1));
                open_honeypot_modal(client.as_ref(), &interaction, rule_num, del_days).await;
            }
            "ar_modal" => {
                if !require_admin(&client, &interaction, &actor_id).await {
                    return;
                }
                if let Ok(s) = self.security.get_settings(&guild_id).await {
                    open_antiraid_modal(client.as_ref(), &interaction, &s).await;
                }
            }
            "an_modal" => {
                if !require_admin(&client, &interaction, &actor_id).await {
                    return;
                }
                if let Ok(s) = self.security.get_settings(&guild_id).await {
                    open_antinuke_modal(client.as_ref(), &interaction, &s).await;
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
                        "Honeypot disabled.",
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
                            self.open_panel_at(
                                client.as_ref(),
                                &interaction,
                                target_tab,
                                true,
                                &format!("Honeypot enabled in <#{cid}>."),
                            )
                            .await;
                        }
                        Err(err) => reply_ephemeral(client.as_ref(), &interaction, &err).await,
                    }
                }
            }
            "hp_ch" => {
                let Some(ch_id) = data.values.first() else {
                    reply_ephemeral(client.as_ref(), &interaction, "Please select a channel.")
                        .await;
                    return;
                };
                let ch_id = ch_id.clone();
                self.toggle_field_at(client.as_ref(), &interaction, "honeypot", move |s| {
                    s.honeypot_channel_id = ch_id.clone();
                    format!("Set Honeypot channel to <#{ch_id}>.")
                })
                .await;
            }
            "hp_action" => {
                let Some(act) = data.values.first() else {
                    return;
                };
                if !matches!(act.as_str(), "quarantine" | "kick" | "rule_ban") {
                    reply_ephemeral(client.as_ref(), &interaction, "Invalid honeypot action.")
                        .await;
                    return;
                }
                let act = act.clone();
                self.toggle_field_at(client.as_ref(), &interaction, "honeypot", move |s| {
                    s.honeypot_action = act.clone();
                    format!("Set Honeypot action to `{act}`.")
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
                        self.open_panel_at(
                            client.as_ref(),
                            &interaction,
                            "honeypot",
                            true,
                            &format!("Auto-created and enabled Honeypot in <#{cid}>."),
                        )
                        .await;
                    }
                    Err(err) => reply_ephemeral(client.as_ref(), &interaction, &err).await,
                }
            }
            "log_ch" => {
                let Some(ch_id) = data.values.first() else {
                    reply_ephemeral(client.as_ref(), &interaction, "Please select a channel.")
                        .await;
                    return;
                };
                let ch_id = ch_id.clone();
                self.toggle_field_at(client.as_ref(), &interaction, "filters", move |s| {
                    s.security_log_channel_id = ch_id.clone();
                    format!("Set Security Log channel to <#{ch_id}>.")
                })
                .await;
            }
            "log_ch_clear" => {
                self.toggle_field_at(client.as_ref(), &interaction, "filters", |s| {
                    s.security_log_channel_id.clear();
                    "Cleared Security Log channel (will fall back to modlog).".to_string()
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
                    reply_ephemeral(client.as_ref(), &interaction, "Invalid filter action.").await;
                    return;
                }
                let act = act.clone();
                self.toggle_field_at(client.as_ref(), &interaction, "filters", move |s| {
                    s.link_action = act.clone();
                    s.file_action = act.clone();
                    format!("Set Link & File filter action to `{act}`.")
                })
                .await;
            }
            "toggle_link" | "f_toggle_link" => {
                let tab = if action == "f_toggle_link" {
                    "filters"
                } else {
                    "overview"
                };
                self.toggle_field_at(client.as_ref(), &interaction, tab, |s| {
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
            "toggle_file" | "f_toggle_file" => {
                let tab = if action == "f_toggle_file" {
                    "filters"
                } else {
                    "overview"
                };
                self.toggle_field_at(client.as_ref(), &interaction, tab, |s| {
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
            "toggle_phishing" => {
                self.toggle_field_at(client.as_ref(), &interaction, "overview", |s| {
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
                self.toggle_field_at(client.as_ref(), &interaction, "overview", |s| {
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
                self.toggle_field_at(client.as_ref(), &interaction, "overview", |s| {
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
            "toggle_antiraid" => {
                if !require_admin(&client, &interaction, &actor_id).await {
                    return;
                }
                self.toggle_field_at(client.as_ref(), &interaction, "overview", |s| {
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
            "ar_action" => {
                if !require_admin(&client, &interaction, &actor_id).await {
                    return;
                }
                let Some(act) = data.values.first() else {
                    return;
                };
                if !matches!(act.as_str(), "quarantine" | "timeout" | "kick" | "lockdown") {
                    reply_ephemeral(client.as_ref(), &interaction, "Invalid anti-raid action.")
                        .await;
                    return;
                }
                let act = act.clone();
                self.toggle_field_at(client.as_ref(), &interaction, "antiraid", move |s| {
                    s.anti_raid_action = act.clone();
                    format!("Set Anti-Raid action to `{act}`.")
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
                self.toggle_field_at(client.as_ref(), &interaction, "antinuke", |s| {
                    s.anti_nuke_enabled = !s.anti_nuke_enabled;
                    format!(
                        "Anti-Nuke {}.",
                        if s.anti_nuke_enabled {
                            "enabled"
                        } else {
                            "disabled"
                        }
                    )
                })
                .await;
            }
            "toggle_webhook" => {
                if !require_admin(&client, &interaction, &actor_id).await {
                    return;
                }
                self.toggle_field_at(client.as_ref(), &interaction, "antinuke", |s| {
                    s.webhook_protection_enabled = !s.webhook_protection_enabled;
                    format!(
                        "Webhook Guard {}.",
                        if s.webhook_protection_enabled {
                            "enabled"
                        } else {
                            "disabled"
                        }
                    )
                })
                .await;
            }
            "toggle_autorestore" => {
                if !require_admin(&client, &interaction, &actor_id).await {
                    return;
                }
                self.toggle_field_at(client.as_ref(), &interaction, "antinuke", |s| {
                    s.anti_nuke_auto_restore = !s.anti_nuke_auto_restore;
                    format!(
                        "Auto-Restore {}.",
                        if s.anti_nuke_auto_restore {
                            "enabled"
                        } else {
                            "disabled"
                        }
                    )
                })
                .await;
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

    pub(super) async fn handle_security_modal_inner(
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
                let parsed_display = parsed.join(", ");
                self.toggle_field_at(client.as_ref(), &interaction, "overview", move |s| {
                    s.allowed_extensions = parsed;
                    format!("Updated allowed extensions: `{parsed_display}`")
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
                                "Rule number must be a positive integer or empty.",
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
                            "Delete days must be an integer between 0 and 7.",
                        )
                        .await;
                        return;
                    }
                };
                self.toggle_field_at(client.as_ref(), &interaction, "honeypot", move |s| {
                    s.honeypot_rule_number = rule_number;
                    s.honeypot_delete_days = delete_days;
                    format!(
                        "Updated Honeypot rule ({}) & delete days ({delete_days}d).",
                        rule_number
                            .map(|n| n.to_string())
                            .unwrap_or_else(|| "none".to_string())
                    )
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
                    format!("Updated custom domains ({b_len} blocked, {a_len} allowed).")
                })
                .await;
            }
            "antiraid" => {
                if !require_admin(&client, &interaction, &actor_id).await {
                    return;
                }
                let age = match parse_min_int(&fields, "min_account_age_days", 0) {
                    Ok(v) => v,
                    Err(e) => {
                        reply_ephemeral(client.as_ref(), &interaction, &e).await;
                        return;
                    }
                };
                let limit = match parse_min_int(&fields, "join_rate_limit", 1) {
                    Ok(v) => v,
                    Err(e) => {
                        reply_ephemeral(client.as_ref(), &interaction, &e).await;
                        return;
                    }
                };
                let window = match parse_min_int(&fields, "join_rate_window_secs", 1) {
                    Ok(v) => v,
                    Err(e) => {
                        reply_ephemeral(client.as_ref(), &interaction, &e).await;
                        return;
                    }
                };
                let timeout = match parse_min_int(&fields, "timeout_secs", 1) {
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
                    format!(
                        "Updated Anti-Raid thresholds (age {age}d, rate {limit}/{window}s, timeout {timeout}s)."
                    )
                })
                .await;
            }
            "antinuke" => {
                if !require_admin(&client, &interaction, &actor_id).await {
                    return;
                }
                let (ch_lim, ch_win) = match parse_slash_pair(
                    fields
                        .get("channel_delete")
                        .map(String::as_str)
                        .unwrap_or(""),
                    "channel_delete",
                ) {
                    Ok(v) => v,
                    Err(e) => {
                        reply_ephemeral(client.as_ref(), &interaction, &e).await;
                        return;
                    }
                };
                let (role_lim, role_win) = match parse_slash_pair(
                    fields.get("role_delete").map(String::as_str).unwrap_or(""),
                    "role_delete",
                ) {
                    Ok(v) => v,
                    Err(e) => {
                        reply_ephemeral(client.as_ref(), &interaction, &e).await;
                        return;
                    }
                };
                let (ban_lim, kick_lim, bk_win) = match parse_slash_triple(
                    fields.get("ban_kick").map(String::as_str).unwrap_or(""),
                    "ban_kick",
                ) {
                    Ok(v) => v,
                    Err(e) => {
                        reply_ephemeral(client.as_ref(), &interaction, &e).await;
                        return;
                    }
                };
                let (wh_mention, wh_msg, wh_win) = match parse_slash_triple(
                    fields.get("webhook_spam").map(String::as_str).unwrap_or(""),
                    "webhook_spam",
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
                    "Updated Anti-Nuke & Webhook thresholds.".to_string()
                })
                .await;
            }
            _ => {
                reply_ephemeral(client.as_ref(), &interaction, "Unknown security modal.").await;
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
        reply_ephemeral(
            client.as_ref(),
            interaction,
            "Administrator or server owner permission is required for this action.",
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

fn format_channel_list(ids: &[String]) -> String {
    if ids.is_empty() {
        "⚪ None configured".to_string()
    } else {
        let joined = ids
            .iter()
            .map(|id| format!("<#{id}>"))
            .collect::<Vec<_>>()
            .join(", ");
        truncate_runes(&joined, 1024)
    }
}

fn on_off_short(b: bool) -> &'static str {
    if b {
        "ON"
    } else {
        "OFF"
    }
}

fn back_to_settings_button() -> Component {
    Component::Button {
        custom_id: BACK_TO_SETTINGS_ID.to_string(),
        label: "Back to Settings".to_string(),
        style: ButtonStyle::Secondary,
        disabled: false,
        url: None,
    }
}

fn tab_select_row(active_tab: &str) -> ActionRow {
    let tabs = [
        (
            "overview",
            "Overview",
            "Summary of all security protections",
        ),
        (
            "honeypot",
            "Honeypot",
            "Bait channel & automated trap action",
        ),
        (
            "filters",
            "Filters",
            "Security log, links, files & custom domains",
        ),
        ("antiraid", "Anti-Raid", "Admin: join rate, age & lockdown"),
        (
            "antinuke",
            "Anti-Nuke",
            "Admin: mass delete/ban & webhook guard",
        ),
        (
            "isolation",
            "Quarantine & Jail",
            "Restricted roles & allowed rooms",
        ),
    ];
    ActionRow {
        components: vec![Component::SelectMenu {
            kind: SelectMenuKind::String,
            custom_id: format!("{SECURITY_UI_PREFIX}tab"),
            placeholder: "Choose a security section...".to_string(),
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

fn build_section_components(s: &SecuritySettings, tab: &str, iso_mode: &str) -> Vec<ActionRow> {
    let mut rows = vec![tab_select_row(tab)];

    match tab {
        "honeypot" => {
            rows.push(ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::Channel,
                    custom_id: format!("{SECURITY_UI_PREFIX}hp_ch"),
                    placeholder: "Select Honeypot channel...".to_string(),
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
                    placeholder: "Select Honeypot action...".to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options: [
                        (
                            "quarantine",
                            "Quarantine",
                            "Isolate member with quarantine role",
                        ),
                        ("kick", "Kick", "Kick member from the server"),
                        ("rule_ban", "Rule Ban", "Ban member citing configured rule"),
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
                        custom_id: format!("{SECURITY_UI_PREFIX}hp_modal"),
                        label: "Rule & Delete Days".to_string(),
                        style: ButtonStyle::Primary,
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}hp_autocreate"),
                        label: "Auto-Create #honeypot".to_string(),
                        style: ButtonStyle::Primary,
                        disabled: false,
                        url: None,
                    },
                    back_to_settings_button(),
                ],
            });
        }
        "filters" => {
            rows.push(ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::Channel,
                    custom_id: format!("{SECURITY_UI_PREFIX}log_ch"),
                    placeholder: "Select Security Log channel...".to_string(),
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
                    placeholder: "Set action for Link & File filters...".to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options: [
                        (
                            "delete_only",
                            "Delete Only",
                            "Remove offending message only",
                        ),
                        (
                            "delete_warn",
                            "Delete + Warn",
                            "Delete message and issue warning",
                        ),
                        (
                            "delete_timeout",
                            "Delete + Timeout",
                            "Delete and time out author",
                        ),
                        (
                            "delete_quarantine",
                            "Delete + Quarantine",
                            "Delete and quarantine author",
                        ),
                        (
                            "escalation",
                            "Delete + Escalation",
                            "Delete and add escalation points",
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
                        label: format!("Link: {}", on_off_short(s.link_filter_enabled)),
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
                        label: format!("File: {}", on_off_short(s.file_filter_enabled)),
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
                        label: "Edit Allowed Exts".to_string(),
                        style: ButtonStyle::Primary,
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}domains_modal"),
                        label: "Custom Domains".to_string(),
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
                        label: "Clear Log Channel".to_string(),
                        style: ButtonStyle::Secondary,
                        disabled: s.security_log_channel_id.is_empty(),
                        url: None,
                    },
                    back_to_settings_button(),
                ],
            });
        }
        "antiraid" => {
            rows.push(ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::String,
                    custom_id: format!("{SECURITY_UI_PREFIX}ar_action"),
                    placeholder: "Select Anti-Raid action...".to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options: [
                        ("quarantine", "Quarantine", "Isolate joining accounts"),
                        ("timeout", "Timeout", "Time out joining accounts"),
                        ("kick", "Kick", "Kick joining accounts"),
                        ("lockdown", "Lockdown", "Lock server channels on raid"),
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
                        custom_id: format!("{SECURITY_UI_PREFIX}ar_modal"),
                        label: "Edit Thresholds".to_string(),
                        style: ButtonStyle::Primary,
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}unlock_lockdown"),
                        label: "Unlock Lockdown".to_string(),
                        style: if s.lockdown_active {
                            ButtonStyle::Danger
                        } else {
                            ButtonStyle::Secondary
                        },
                        disabled: !s.lockdown_active,
                        url: None,
                    },
                    back_to_settings_button(),
                ],
            });
        }
        "antinuke" => {
            rows.push(ActionRow {
                components: vec![
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}toggle_antinuke"),
                        label: format!("Anti-Nuke: {}", on_off_short(s.anti_nuke_enabled)),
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
                            "Webhook Guard: {}",
                            on_off_short(s.webhook_protection_enabled)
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
                        label: format!("Auto-Restore: {}", on_off_short(s.anti_nuke_auto_restore)),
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
                        label: "Edit Thresholds".to_string(),
                        style: ButtonStyle::Primary,
                        disabled: false,
                        url: None,
                    },
                    back_to_settings_button(),
                ],
            });
        }
        "isolation" => {
            let (switch_target, switch_label, mode_label) = if iso_mode == "jail" {
                ("quarantine", "Switch to Quarantine", "Jail")
            } else {
                ("jail", "Switch to Jail", "Quarantine")
            };
            rows.push(ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::Role,
                    custom_id: format!("{SECURITY_UI_PREFIX}iso_role:{iso_mode}"),
                    placeholder: format!("Select {mode_label} role..."),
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
                    placeholder: format!("Toggle {mode_label} allowed channel..."),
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
                        label: "Clear Role".to_string(),
                        style: ButtonStyle::Secondary,
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}iso_clear_ch:{iso_mode}"),
                        label: "Clear Allowed Rooms".to_string(),
                        style: ButtonStyle::Secondary,
                        disabled: false,
                        url: None,
                    },
                    back_to_settings_button(),
                ],
            });
        }
        _ => {
            rows.push(ActionRow {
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
                        custom_id: format!("{SECURITY_UI_PREFIX}toggle_antinuke"),
                        label: format!("Anti-Nuke: {}", on_off_short(s.anti_nuke_enabled)),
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
            });
            rows.push(ActionRow {
                components: vec![
                    Component::Button {
                        custom_id: format!("{SECURITY_UI_PREFIX}unlock_lockdown"),
                        label: "Unlock Lockdown".to_string(),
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
                        label: "Refresh".to_string(),
                        style: ButtonStyle::Primary,
                        disabled: false,
                        url: None,
                    },
                    back_to_settings_button(),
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

async fn open_honeypot_modal(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    rule_number: Option<i64>,
    delete_days: i64,
) {
    let resp = InteractionResponse {
        kind: InteractionResponseType::Modal,
        data: Some(InteractionResponseData {
            custom_id: format!("{SECURITY_MODAL_PREFIX}honeypot_cfg"),
            title: "Honeypot Configuration".to_string(),
            components: vec![
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "rule_number".to_string(),
                        label: "Rule Number (optional, >= 1)".to_string(),
                        style: TextInputStyle::Short,
                        placeholder: "e.g. 3".to_string(),
                        value: rule_number.map(|n| n.to_string()).unwrap_or_default(),
                        required: false,
                        min_length: None,
                        max_length: Some(4),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "delete_days".to_string(),
                        label: "Delete Message Days (0-7)".to_string(),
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
) {
    let resp = InteractionResponse {
        kind: InteractionResponseType::Modal,
        data: Some(InteractionResponseData {
            custom_id: format!("{SECURITY_MODAL_PREFIX}domains"),
            title: "Custom Domain Lists".to_string(),
            components: vec![
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "blocked_domains".to_string(),
                        label: "Blocked Domains (comma-separated)".to_string(),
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
                        label: "Allowed Domains (comma-separated)".to_string(),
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
) {
    let resp = InteractionResponse {
        kind: InteractionResponseType::Modal,
        data: Some(InteractionResponseData {
            custom_id: format!("{SECURITY_MODAL_PREFIX}antiraid"),
            title: "Anti-Raid Thresholds".to_string(),
            components: vec![
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "min_account_age_days".to_string(),
                        label: "Min Account Age (days, >= 0)".to_string(),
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
                        label: "Join Rate Limit (joins, >= 1)".to_string(),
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
                        label: "Join Rate Window (seconds, >= 1)".to_string(),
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
                        label: "Timeout Duration (seconds, >= 1)".to_string(),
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
) {
    let resp = InteractionResponse {
        kind: InteractionResponseType::Modal,
        data: Some(InteractionResponseData {
            custom_id: format!("{SECURITY_MODAL_PREFIX}antinuke"),
            title: "Anti-Nuke & Webhook Thresholds".to_string(),
            components: vec![
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "channel_delete".to_string(),
                        label: "Channel Delete (limit/window_s)".to_string(),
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
                        label: "Role Delete (limit/window_s)".to_string(),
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
                        label: "Ban/Kick (ban/kick/window_s)".to_string(),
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
                        label: "Webhook Spam (mentions/msgs/window_s)".to_string(),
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

fn parse_min_int(fields: &HashMap<String, String>, key: &str, min: i64) -> Result<i64, String> {
    let raw = fields.get(key).map(|s| s.trim()).unwrap_or("");
    match raw.parse::<i64>() {
        Ok(v) if v >= min => Ok(v),
        _ => Err(format!("`{key}` must be an integer >= {min}.")),
    }
}

fn parse_slash_pair(raw: &str, label: &str) -> Result<(i64, i64), String> {
    let parts: Vec<&str> = raw.split('/').map(str::trim).collect();
    if parts.len() != 2 {
        return Err(format!(
            "`{label}` must use `limit/window_s` format (e.g. `3/10`)."
        ));
    }
    let a = parts[0]
        .parse::<i64>()
        .ok()
        .filter(|&v| v >= 1)
        .ok_or_else(|| format!("`{label}` limit must be an integer >= 1."))?;
    let b = parts[1]
        .parse::<i64>()
        .ok()
        .filter(|&v| v >= 1)
        .ok_or_else(|| format!("`{label}` window_s must be an integer >= 1."))?;
    Ok((a, b))
}

fn parse_slash_triple(raw: &str, label: &str) -> Result<(i64, i64, i64), String> {
    let parts: Vec<&str> = raw.split('/').map(str::trim).collect();
    if parts.len() != 3 {
        return Err(format!(
            "`{label}` must use `a/b/window_s` format (e.g. `5/5/10`)."
        ));
    }
    let a = parts[0]
        .parse::<i64>()
        .ok()
        .filter(|&v| v >= 1)
        .ok_or_else(|| format!("`{label}` values must be integers >= 1."))?;
    let b = parts[1]
        .parse::<i64>()
        .ok()
        .filter(|&v| v >= 1)
        .ok_or_else(|| format!("`{label}` values must be integers >= 1."))?;
    let c = parts[2]
        .parse::<i64>()
        .ok()
        .filter(|&v| v >= 1)
        .ok_or_else(|| format!("`{label}` values must be integers >= 1."))?;
    Ok((a, b, c))
}
