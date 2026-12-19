use std::collections::HashMap;
use std::sync::Arc;

use tracing::error;

use crate::bot::client::DiscordClient;
use crate::bot::embed::{apply_guild_theme, truncate_runes, DEFAULT_EMBED_COLOR};
use crate::bot::router::{has_permission, reply_ephemeral};
use crate::bot::types::{
    ActionRow, ButtonStyle, CommandOption, CommandOptionValue, Component, Embed, EmbedFooter,
    Interaction, InteractionResponse, InteractionResponseData, InteractionResponseType,
    Permissions, SelectMenuKind, SelectOption, TextInputStyle, EPHEMERAL_FLAG,
};
use crate::store::{GuildRepo, GuildSettings, Rule, RuleRepo, StoreError};

pub const RULES_UI_PREFIX: &str = "rules_ui:";
pub const RULES_MODAL_PREFIX: &str = "rules_modal:";
const MAX_SELECT_OPTIONS: usize = 25;
const MAX_EMBED_TITLE_CHARS: usize = 256;
const MAX_EMBED_DESCRIPTION_CHARS: usize = 4096;
const MAX_EMBED_FOOTER_CHARS: usize = 2048;
const MAX_EMBED_TOTAL_CHARS: usize = 6000;

#[derive(Clone, Debug)]
pub struct RulesService {
    rules: Arc<RuleRepo>,
    guilds: Arc<GuildRepo>,
    default_embed_color: u32,
}

impl RulesService {
    pub fn new(rules: Arc<RuleRepo>, guilds: Arc<GuildRepo>) -> Self {
        Self::with_embed_color(rules, guilds, DEFAULT_EMBED_COLOR)
    }

    pub fn with_embed_color(
        rules: Arc<RuleRepo>,
        guilds: Arc<GuildRepo>,
        default_embed_color: u32,
    ) -> Self {
        Self {
            rules,
            guilds,
            default_embed_color,
        }
    }

    pub async fn handle_rules(&self, client: &dyn DiscordClient, interaction: &Interaction) {
        if interaction.guild_id.is_empty() {
            return;
        }
        let Some(data) = interaction.application_command_data() else {
            return;
        };

        match data.subcommand() {
            None => self.view_rules(client, interaction, &[]).await,
            Some(("view", opts)) => self.view_rules(client, interaction, opts).await,
            Some((_, _)) => {
                reply_ephemeral(client, interaction, "Unknown rules subcommand.").await;
            }
        }
    }

    pub async fn handle_rules_manage(&self, client: &dyn DiscordClient, interaction: &Interaction) {
        if interaction.guild_id.is_empty() {
            return;
        }
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client,
                interaction,
                "You do not have permission to manage server rules.",
            )
            .await;
            return;
        }
        self.open_manage_panel(client, interaction, false, "").await;
    }

    async fn view_rules(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        opts: &[CommandOption],
    ) {
        let is_public = bool_option(opts, "public");
        let flags = if is_public { 0 } else { EPHEMERAL_FLAG };

        let theme = self.load_theme(&interaction.guild_id).await;

        if let Some(num) = int_option(opts, "number") {
            if num < 1 {
                reply_ephemeral(client, interaction, "Rule number must be at least 1.").await;
                return;
            }
            match self.rules.get(&interaction.guild_id, num).await {
                Ok(rule) => {
                    let mut embed = Embed {
                        title: format!("Rule #{}", rule.number),
                        description: rule.text,
                        ..Default::default()
                    };
                    apply_guild_theme(
                        &mut embed,
                        &theme.embed_color,
                        &theme.embed_footer,
                        self.default_embed_color,
                    );
                    enforce_rules_embed_bounds(&mut embed);
                    reply_embed_with_components(client, interaction, embed, Vec::new(), flags)
                        .await;
                }
                Err(StoreError::RuleNotFound) => {
                    reply_ephemeral(client, interaction, &format!("Rule #{num} does not exist."))
                        .await;
                }
                Err(_) => {
                    reply_ephemeral(client, interaction, "Failed to load rule.").await;
                }
            }
            return;
        }

        let list = match self.rules.list(&interaction.guild_id).await {
            Ok(list) => list,
            Err(_) => {
                reply_ephemeral(client, interaction, "Failed to load server rules.").await;
                return;
            }
        };

        let title = rules_title(&theme);

        if list.is_empty() {
            let mut embed = Embed {
                title,
                description: "No server rules have been configured yet.\nUse `/rules-manage` to create your first server rule.".to_string(),
                ..Default::default()
            };
            apply_guild_theme(
                &mut embed,
                &theme.embed_color,
                &theme.embed_footer,
                self.default_embed_color,
            );
            enforce_rules_embed_bounds(&mut embed);
            reply_embed_with_components(client, interaction, embed, Vec::new(), EPHEMERAL_FLAG)
                .await;
            return;
        }

        let mut body = String::new();
        for r in &list {
            body.push_str(&format!("**{}.** {}\n", r.number, r.text));
        }

        let mut embed = Embed {
            title: truncate_runes(&title, MAX_EMBED_TITLE_CHARS),
            description: truncate_runes(body.trim(), MAX_EMBED_DESCRIPTION_CHARS),
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &theme.embed_color,
            &theme.embed_footer,
            self.default_embed_color,
        );
        apply_rule_count_footer(&mut embed, list.len());
        enforce_rules_embed_bounds(&mut embed);

        reply_embed_with_components(client, interaction, embed, Vec::new(), flags).await;
    }

    pub async fn handle_rules_component(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
    ) {
        if interaction.guild_id.is_empty() {
            return;
        }
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client,
                interaction,
                "You do not have permission to manage server rules.",
            )
            .await;
            return;
        }

        let Some(data) = interaction.message_component_data() else {
            return;
        };
        let action = data
            .custom_id
            .strip_prefix(RULES_UI_PREFIX)
            .unwrap_or(&data.custom_id);
        match action {
            "manage" => {
                self.open_manage_panel(client, interaction, true, "").await;
            }
            "view" => {
                self.update_to_view_panel(client, interaction).await;
            }
            "add_modal" => {
                open_add_rule_modal(client, interaction).await;
            }
            "remove_modal" => {
                open_remove_rule_modal(client, interaction).await;
            }
            "remove_select" => {
                let Some(first) = data.values.first() else {
                    self.open_manage_panel(
                        client,
                        interaction,
                        true,
                        "Please select a rule to remove.",
                    )
                    .await;
                    return;
                };
                let Ok(num) = first.trim().parse::<i64>() else {
                    self.open_manage_panel(
                        client,
                        interaction,
                        true,
                        "Invalid rule number selected.",
                    )
                    .await;
                    return;
                };
                if num < 1 {
                    self.open_manage_panel(
                        client,
                        interaction,
                        true,
                        "Invalid rule number selected.",
                    )
                    .await;
                    return;
                }
                match self.rules.remove(&interaction.guild_id, num).await {
                    Ok(()) => {
                        self.open_manage_panel(
                            client,
                            interaction,
                            true,
                            &format!("Removed rule **#{num}**."),
                        )
                        .await;
                    }
                    Err(StoreError::RuleNotFound) => {
                        self.open_manage_panel(
                            client,
                            interaction,
                            true,
                            &format!("Rule #{num} does not exist."),
                        )
                        .await;
                    }
                    Err(_) => {
                        reply_ephemeral(client, interaction, "Failed to remove rule.").await;
                    }
                }
            }
            _ => {
                reply_ephemeral(client, interaction, "Unknown rules action.").await;
            }
        }
    }

    pub async fn handle_rules_modal(&self, client: &dyn DiscordClient, interaction: &Interaction) {
        if interaction.guild_id.is_empty() {
            return;
        }
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client,
                interaction,
                "You do not have permission to manage server rules.",
            )
            .await;
            return;
        }

        let Some(data) = interaction.modal_submit_data() else {
            reply_ephemeral(client, interaction, "Invalid modal submission.").await;
            return;
        };

        let fields = modal_field_values(&data.components);
        let action = data
            .custom_id
            .strip_prefix(RULES_MODAL_PREFIX)
            .unwrap_or(&data.custom_id);

        match action {
            "add" => {
                let text = fields
                    .get("text")
                    .map(|s| s.trim())
                    .unwrap_or_default()
                    .to_string();
                if text.is_empty() {
                    reply_ephemeral(client, interaction, "Rule text cannot be empty.").await;
                    return;
                }
                let num_raw = fields.get("number").map(|s| s.trim()).unwrap_or_default();
                let res = if !num_raw.is_empty() {
                    let Ok(num) = num_raw.parse::<i64>() else {
                        reply_ephemeral(
                            client,
                            interaction,
                            "Rule number must be a positive integer (>= 1).",
                        )
                        .await;
                        return;
                    };
                    if num < 1 {
                        reply_ephemeral(
                            client,
                            interaction,
                            "Rule number must be a positive integer (>= 1).",
                        )
                        .await;
                        return;
                    }
                    self.rules.set(&interaction.guild_id, num, &text).await
                } else {
                    self.rules.add_auto(&interaction.guild_id, &text).await
                };

                match res {
                    Ok(rule) => {
                        self.open_manage_panel(
                            client,
                            interaction,
                            true,
                            &format!("Saved rule **#{}**.", rule.number),
                        )
                        .await;
                    }
                    Err(_) => {
                        reply_ephemeral(client, interaction, "Failed to save rule.").await;
                    }
                }
            }
            "remove" => {
                let num_raw = fields.get("number").map(|s| s.trim()).unwrap_or_default();
                let Ok(num) = num_raw.parse::<i64>() else {
                    reply_ephemeral(
                        client,
                        interaction,
                        "Please provide a valid rule number (>= 1).",
                    )
                    .await;
                    return;
                };
                if num < 1 {
                    reply_ephemeral(
                        client,
                        interaction,
                        "Please provide a valid rule number (>= 1).",
                    )
                    .await;
                    return;
                }
                match self.rules.remove(&interaction.guild_id, num).await {
                    Ok(()) => {
                        self.open_manage_panel(
                            client,
                            interaction,
                            true,
                            &format!("Removed rule **#{num}**."),
                        )
                        .await;
                    }
                    Err(StoreError::RuleNotFound) => {
                        reply_ephemeral(
                            client,
                            interaction,
                            &format!("Rule #{num} does not exist."),
                        )
                        .await;
                    }
                    Err(_) => {
                        reply_ephemeral(client, interaction, "Failed to remove rule.").await;
                    }
                }
            }
            _ => {
                reply_ephemeral(client, interaction, "Unknown rules modal.").await;
            }
        }
    }

    async fn open_manage_panel(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        update: bool,
        notice: &str,
    ) {
        let list = match self.rules.list(&interaction.guild_id).await {
            Ok(list) => list,
            Err(_) => {
                reply_ephemeral(client, interaction, "Failed to load server rules.").await;
                return;
            }
        };
        let theme = self.load_theme(&interaction.guild_id).await;
        let (embed, comps) = build_manage_panel(&theme, &list, notice, self.default_embed_color);
        if update {
            update_embed_with_components(client, interaction, embed, comps).await;
            return;
        }
        reply_embed_with_components(client, interaction, embed, comps, EPHEMERAL_FLAG).await;
    }

    async fn update_to_view_panel(&self, client: &dyn DiscordClient, interaction: &Interaction) {
        let list = match self.rules.list(&interaction.guild_id).await {
            Ok(list) => list,
            Err(_) => {
                reply_ephemeral(client, interaction, "Failed to load server rules.").await;
                return;
            }
        };
        let theme = self.load_theme(&interaction.guild_id).await;
        let title = rules_title(&theme);

        let embed = if list.is_empty() {
            let mut e = Embed {
                title,
                description: "No server rules have been configured yet.\nUse `/rules-manage` to create your first server rule.".to_string(),
                ..Default::default()
            };
            apply_guild_theme(
                &mut e,
                &theme.embed_color,
                &theme.embed_footer,
                self.default_embed_color,
            );
            enforce_rules_embed_bounds(&mut e);
            e
        } else {
            let mut body = String::new();
            for r in &list {
                body.push_str(&format!("**{}.** {}\n", r.number, r.text));
            }
            let mut e = Embed {
                title: truncate_runes(&title, MAX_EMBED_TITLE_CHARS),
                description: truncate_runes(body.trim(), MAX_EMBED_DESCRIPTION_CHARS),
                ..Default::default()
            };
            apply_guild_theme(
                &mut e,
                &theme.embed_color,
                &theme.embed_footer,
                self.default_embed_color,
            );
            apply_rule_count_footer(&mut e, list.len());
            enforce_rules_embed_bounds(&mut e);
            e
        };

        update_embed_with_components(client, interaction, embed, manage_shortcut_row()).await;
    }

    async fn load_theme(&self, guild_id: &str) -> GuildSettings {
        if guild_id.is_empty() {
            return GuildSettings::default();
        }
        self.guilds.get(guild_id).await.unwrap_or_default()
    }
}

fn rules_title(theme: &GuildSettings) -> String {
    let trimmed = theme.rules_title.trim();
    if trimmed.is_empty() {
        "Server Rules".to_string()
    } else {
        trimmed.to_string()
    }
}

fn rule_count_label(n: usize) -> String {
    if n == 1 {
        "1 rule".to_string()
    } else {
        format!("{n} rules")
    }
}

fn apply_rule_count_footer(embed: &mut Embed, count: usize) {
    let count_label = rule_count_label(count);
    if let Some(footer) = embed.footer.as_mut() {
        if !footer.text.trim().is_empty() {
            footer.text = truncate_runes(&format!("{count_label} • {}", footer.text), 2048);
            return;
        }
    }
    embed.footer = Some(EmbedFooter {
        text: count_label,
        icon_url: String::new(),
    });
}

fn manage_shortcut_row() -> Vec<ActionRow> {
    vec![ActionRow {
        components: vec![Component::Button {
            custom_id: format!("{RULES_UI_PREFIX}manage"),
            label: "Manage Rules".to_string(),
            style: ButtonStyle::Secondary,
            disabled: false,
            url: None,
        }],
    }]
}

fn build_manage_panel(
    theme: &GuildSettings,
    list: &[Rule],
    notice: &str,
    default_embed_color: u32,
) -> (Embed, Vec<ActionRow>) {
    let status_line = if list.is_empty() {
        "⚪ No rules configured yet.".to_string()
    } else {
        format!("🟢 **{}** configured.", rule_count_label(list.len()))
    };

    let mut body = status_line;
    if !notice.is_empty() {
        body.push_str("\n\n> ");
        body.push_str(notice);
    }
    if !list.is_empty() {
        body.push_str("\n\n");
        for r in list {
            body.push_str(&format!("**{}.** {}\n", r.number, r.text));
        }
    } else {
        body.push_str("\n\nClick **Add / Edit Rule** below to create your first server rule.");
    }

    let title = rules_title(theme);
    let mut embed = Embed {
        title: truncate_runes(&format!("{title} — Manager"), MAX_EMBED_TITLE_CHARS),
        description: truncate_runes(body.trim(), MAX_EMBED_DESCRIPTION_CHARS),
        ..Default::default()
    };
    apply_guild_theme(
        &mut embed,
        &theme.embed_color,
        &theme.embed_footer,
        default_embed_color,
    );
    enforce_rules_embed_bounds(&mut embed);

    let mut components = Vec::new();
    if !list.is_empty() && list.len() <= MAX_SELECT_OPTIONS {
        let opts = list
            .iter()
            .map(|r| SelectOption {
                label: truncate_runes(
                    &format!("#{} — {}", r.number, truncate_rule_label(&r.text, 80)),
                    100,
                ),
                value: r.number.to_string(),
                description: String::new(),
                default: false,
            })
            .collect();
        components.push(ActionRow {
            components: vec![Component::SelectMenu {
                kind: SelectMenuKind::String,
                custom_id: format!("{RULES_UI_PREFIX}remove_select"),
                placeholder: "Select a rule to remove...".to_string(),
                min_values: None,
                max_values: None,
                options: opts,
                channel_types: Vec::new(),
                disabled: false,
            }],
        });
    }

    let mut buttons = vec![Component::Button {
        custom_id: format!("{RULES_UI_PREFIX}add_modal"),
        label: "Add / Edit Rule".to_string(),
        style: ButtonStyle::Primary,
        disabled: false,
        url: None,
    }];
    if list.len() > MAX_SELECT_OPTIONS {
        buttons.push(Component::Button {
            custom_id: format!("{RULES_UI_PREFIX}remove_modal"),
            label: "Remove by #".to_string(),
            style: ButtonStyle::Danger,
            disabled: false,
            url: None,
        });
    }
    buttons.push(Component::Button {
        custom_id: format!("{RULES_UI_PREFIX}view"),
        label: "Back to View".to_string(),
        style: ButtonStyle::Secondary,
        disabled: false,
        url: None,
    });

    components.push(ActionRow {
        components: buttons,
    });
    (embed, components)
}

fn enforce_rules_embed_bounds(embed: &mut Embed) {
    embed.title = truncate_runes(&embed.title, MAX_EMBED_TITLE_CHARS);
    embed.description = truncate_runes(&embed.description, MAX_EMBED_DESCRIPTION_CHARS);
    if let Some(footer) = &mut embed.footer {
        footer.text = truncate_runes(&footer.text, MAX_EMBED_FOOTER_CHARS);
    }

    fn total_chars(embed: &Embed) -> usize {
        let mut total = embed.title.chars().count() + embed.description.chars().count();
        for f in &embed.fields {
            total += f.name.chars().count() + f.value.chars().count();
        }
        if let Some(footer) = &embed.footer {
            total += footer.text.chars().count();
        }
        total
    }

    fn trim_chars(s: &mut String, excess: &mut usize) {
        if *excess == 0 || s.is_empty() {
            return;
        }
        let before = s.chars().count();
        let target = before.saturating_sub(*excess);
        *s = truncate_runes(s, target);
        let after = s.chars().count();
        *excess = excess.saturating_sub(before - after);
    }

    let mut excess = total_chars(embed).saturating_sub(MAX_EMBED_TOTAL_CHARS);
    if excess == 0 {
        return;
    }
    trim_chars(&mut embed.description, &mut excess);
    if let Some(footer) = &mut embed.footer {
        trim_chars(&mut footer.text, &mut excess);
    }
    trim_chars(&mut embed.title, &mut excess);
}

fn truncate_rule_label(s: &str, max_len: usize) -> String {
    let normalized = s.replace('\n', " ");
    truncate_runes(normalized.trim(), max_len)
}

async fn open_add_rule_modal(client: &dyn DiscordClient, interaction: &Interaction) {
    let resp = InteractionResponse {
        kind: InteractionResponseType::Modal,
        data: Some(InteractionResponseData {
            custom_id: format!("{RULES_MODAL_PREFIX}add"),
            title: "Add or Edit Rule".to_string(),
            components: vec![
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "number".to_string(),
                        label: "Rule Number (optional, leave empty = auto)".to_string(),
                        style: TextInputStyle::Short,
                        placeholder: "e.g. 1".to_string(),
                        value: String::new(),
                        required: false,
                        min_length: None,
                        max_length: Some(6),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "text".to_string(),
                        label: "Rule Text".to_string(),
                        style: TextInputStyle::Paragraph,
                        placeholder: "Describe the server rule...".to_string(),
                        value: String::new(),
                        required: true,
                        min_length: None,
                        max_length: Some(1000),
                    }],
                },
            ],
            ..Default::default()
        }),
    };
    if let Err(err) = client.interaction_respond(interaction, resp).await {
        error!(error = %err, "failed to open add rule modal");
    }
}

async fn open_remove_rule_modal(client: &dyn DiscordClient, interaction: &Interaction) {
    let resp = InteractionResponse {
        kind: InteractionResponseType::Modal,
        data: Some(InteractionResponseData {
            custom_id: format!("{RULES_MODAL_PREFIX}remove"),
            title: "Remove Rule".to_string(),
            components: vec![ActionRow {
                components: vec![Component::TextInput {
                    custom_id: "number".to_string(),
                    label: "Rule Number to Remove".to_string(),
                    style: TextInputStyle::Short,
                    placeholder: "e.g. 1".to_string(),
                    value: String::new(),
                    required: true,
                    min_length: None,
                    max_length: Some(6),
                }],
            }],
            ..Default::default()
        }),
    };
    if let Err(err) = client.interaction_respond(interaction, resp).await {
        error!(error = %err, "failed to open remove rule modal");
    }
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

fn bool_option(opts: &[CommandOption], name: &str) -> bool {
    opts.iter()
        .find(|o| o.name == name)
        .is_some_and(|o| matches!(o.value, CommandOptionValue::Boolean(true)))
}

fn int_option(opts: &[CommandOption], name: &str) -> Option<i64> {
    opts.iter()
        .find(|o| o.name == name)
        .and_then(|o| match o.value {
            CommandOptionValue::Integer(v) => Some(v),
            _ => None,
        })
}

async fn reply_embed_with_components(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    embed: Embed,
    components: Vec<ActionRow>,
    flags: u64,
) {
    let resp = InteractionResponse {
        kind: InteractionResponseType::ChannelMessageWithSource,
        data: Some(InteractionResponseData {
            embeds: vec![embed],
            components,
            flags,
            ..Default::default()
        }),
    };
    if let Err(err) = client.interaction_respond(interaction, resp).await {
        error!(error = %err, "failed to send rules embed response");
    }
}

async fn update_embed_with_components(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    embed: Embed,
    components: Vec<ActionRow>,
) {
    let resp = InteractionResponse {
        kind: InteractionResponseType::UpdateMessage,
        data: Some(InteractionResponseData {
            embeds: vec![embed],
            components,
            ..Default::default()
        }),
    };
    if let Err(err) = client.interaction_respond(interaction, resp).await {
        error!(error = %err, "failed to update rules embed response");
    }
}
