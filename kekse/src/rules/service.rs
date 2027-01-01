use std::collections::HashMap;
use std::sync::Arc;

use tracing::error;

use crate::bot::client::DiscordClient;
use crate::bot::embed::{apply_guild_theme, truncate_runes, DEFAULT_EMBED_COLOR};
use crate::bot::router::{has_permission, reply_ephemeral};
use crate::bot::types::{
    ActionRow, ButtonStyle, ChannelType, CommandOption, CommandOptionValue, Component, Embed,
    EmbedFooter, Interaction, InteractionResponse, InteractionResponseData,
    InteractionResponseType, Permissions, SelectMenuKind, SelectOption, TextInputStyle,
    EPHEMERAL_FLAG,
};
use crate::i18n::{pick, Locale};
use crate::store::{GuildRepo, GuildSettings, Rule, RuleRepo, StoreError};

pub const RULES_UI_PREFIX: &str = "rules_ui:";
pub const RULES_MODAL_PREFIX: &str = "rules_modal:";
const MAX_SELECT_OPTIONS: usize = 25;
const MAX_EMBED_TITLE_CHARS: usize = 256;
const MAX_EMBED_DESCRIPTION_CHARS: usize = 4096;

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
                let locale = Locale::from_interaction(interaction);
                reply_ephemeral(
                    client,
                    interaction,
                    pick(
                        locale,
                        "Unknown rules subcommand.",
                        "Bilinmeyen kurallar alt komutu.",
                        "Unbekannter Regel-Unterbefehl.",
                    ),
                )
                .await;
            }
        }
    }

    pub async fn handle_rules_manage(&self, client: &dyn DiscordClient, interaction: &Interaction) {
        if interaction.guild_id.is_empty() {
            return;
        }
        let locale = Locale::from_interaction(interaction);
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client,
                interaction,
                pick(
                    locale,
                    "You do not have permission to manage server rules.",
                    "Sunucu kurallarını yönetme yetkiniz yok.",
                    "Du hast keine Berechtigung, Serverregeln zu verwalten.",
                ),
            )
            .await;
            return;
        }
        let sub = interaction
            .application_command_data()
            .and_then(|d| d.subcommand());
        match sub {
            None | Some(("manage", _)) => {
                self.open_manage_panel(client, interaction, false, "").await;
            }
            Some(("sync", opts)) => {
                self.handle_sync(client, interaction, opts, false).await;
            }
            Some((_, _)) => {
                reply_ephemeral(
                    client,
                    interaction,
                    pick(
                        locale,
                        "Unknown rules management subcommand.",
                        "Bilinmeyen kurallar yönetim alt komutu.",
                        "Unbekannter Regelverwaltungs-Unterbefehl.",
                    ),
                )
                .await;
            }
        }
    }

    async fn view_rules(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        opts: &[CommandOption],
    ) {
        let locale = Locale::from_interaction(interaction);
        let is_public = bool_option(opts, "public");
        let flags = if is_public { 0 } else { EPHEMERAL_FLAG };

        let theme = self.load_theme(&interaction.guild_id).await;

        if let Some(num) = int_option(opts, "number") {
            if num < 1 {
                reply_ephemeral(
                    client,
                    interaction,
                    pick(
                        locale,
                        "Rule number must be at least 1.",
                        "Kural numarası en az 1 olmalıdır.",
                        "Die Regelnummer muss mindestens 1 sein.",
                    ),
                )
                .await;
                return;
            }
            match self.rules.get(&interaction.guild_id, num).await {
                Ok(rule) => {
                    let mut embed = Embed {
                        title: format!(
                            "{} #{}",
                            pick(locale, "Rule", "Kural", "Regel"),
                            rule.number
                        ),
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
                    let msg = match locale {
                        Locale::En => format!("Rule #{num} does not exist."),
                        Locale::Tr => format!("#{num} numaralı kural bulunamadı."),
                        Locale::De => format!("Regel #{num} existiert nicht."),
                    };
                    reply_ephemeral(client, interaction, &msg).await;
                }
                Err(_) => {
                    reply_ephemeral(
                        client,
                        interaction,
                        pick(
                            locale,
                            "Failed to load rule.",
                            "Kural yüklenemedi.",
                            "Regel konnte nicht geladen werden.",
                        ),
                    )
                    .await;
                }
            }
            return;
        }

        let list = match self.rules.list(&interaction.guild_id).await {
            Ok(list) => list,
            Err(_) => {
                reply_ephemeral(
                    client,
                    interaction,
                    pick(
                        locale,
                        "Failed to load server rules.",
                        "Sunucu kuralları yüklenemedi.",
                        "Serverregeln konnten nicht geladen werden.",
                    ),
                )
                .await;
                return;
            }
        };

        let title = rules_title_localized(&theme, locale);

        if list.is_empty() {
            let mut embed = Embed {
                title,
                description: pick(
                    locale,
                    "No server rules have been configured yet.\nUse `/rules-manage` to create your first server rule.",
                    "Henüz sunucu kuralı ayarlanmadı.\nİlk sunucu kuralınızı oluşturmak için `/rules-manage` kullanın.",
                    "Noch keine Serverregeln eingerichtet.\nNutze `/rules-manage`, um deine erste Serverregel zu erstellen.",
                )
                .to_string(),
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
        apply_rule_count_footer_localized(&mut embed, list.len(), locale);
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
        let locale = Locale::from_interaction(interaction);
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client,
                interaction,
                pick(
                    locale,
                    "You do not have permission to manage server rules.",
                    "Sunucu kurallarını yönetme yetkiniz yok.",
                    "Du hast keine Berechtigung, Serverregeln zu verwalten.",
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
            .strip_prefix(RULES_UI_PREFIX)
            .unwrap_or(&data.custom_id);
        match action {
            "manage" => {
                self.open_manage_panel(client, interaction, true, "").await;
            }
            "view" => {
                self.update_to_view_panel(client, interaction).await;
            }
            "sync" => {
                self.handle_sync(client, interaction, &[], true).await;
            }
            "sync_channel" => {
                let channel_id = data.values.first().map(|s| s.trim()).unwrap_or_default();
                if channel_id.is_empty() {
                    self.prompt_sync_channel(
                        client,
                        interaction,
                        true,
                        pick(
                            locale,
                            "Please select a channel to sync rules from.",
                            "Lütfen kuralların eşitleneceği bir kanal seçin.",
                            "Bitte wähle einen Kanal zum Synchronisieren der Regeln aus.",
                        ),
                    )
                    .await;
                    return;
                }
                self.sync_from_channel(client, interaction, channel_id, true)
                    .await;
            }
            "add_modal" => {
                open_add_rule_modal(client, interaction, locale).await;
            }
            "remove_modal" => {
                open_remove_rule_modal(client, interaction, locale).await;
            }
            "remove_select" => {
                let Some(first) = data.values.first() else {
                    self.open_manage_panel(
                        client,
                        interaction,
                        true,
                        pick(
                            locale,
                            "Please select a rule to remove.",
                            "Lütfen kaldırılacak bir kural seçin.",
                            "Bitte wähle eine Regel zum Entfernen aus.",
                        ),
                    )
                    .await;
                    return;
                };
                let Ok(num) = first.trim().parse::<i64>() else {
                    self.open_manage_panel(
                        client,
                        interaction,
                        true,
                        pick(
                            locale,
                            "Invalid rule number selected.",
                            "Geçersiz kural numarası seçildi.",
                            "Ungültige Regelnummer ausgewählt.",
                        ),
                    )
                    .await;
                    return;
                };
                if num < 1 {
                    self.open_manage_panel(
                        client,
                        interaction,
                        true,
                        pick(
                            locale,
                            "Invalid rule number selected.",
                            "Geçersiz kural numarası seçildi.",
                            "Ungültige Regelnummer ausgewählt.",
                        ),
                    )
                    .await;
                    return;
                }
                match self.rules.remove(&interaction.guild_id, num).await {
                    Ok(()) => {
                        let notice = match locale {
                            Locale::En => format!("Removed rule **#{num}**."),
                            Locale::Tr => format!("**#{num}** numaralı kural kaldırıldı."),
                            Locale::De => format!("Regel **#{num}** entfernt."),
                        };
                        self.open_manage_panel(client, interaction, true, &notice)
                            .await;
                    }
                    Err(StoreError::RuleNotFound) => {
                        let notice = match locale {
                            Locale::En => format!("Rule #{num} does not exist."),
                            Locale::Tr => format!("#{num} numaralı kural bulunamadı."),
                            Locale::De => format!("Regel #{num} existiert nicht."),
                        };
                        self.open_manage_panel(client, interaction, true, &notice)
                            .await;
                    }
                    Err(err) => {
                        tracing::warn!(guild_id = %interaction.guild_id, error = %err, "failed to remove rule via panel");
                        reply_ephemeral(
                            client,
                            interaction,
                            pick(
                                locale,
                                "Failed to remove rule.",
                                "Kural kaldırılamadı.",
                                "Regel konnte nicht entfernt werden.",
                            ),
                        )
                        .await;
                    }
                }
            }
            _ => {
                reply_ephemeral(
                    client,
                    interaction,
                    pick(
                        locale,
                        "Unknown rules action.",
                        "Bilinmeyen kurallar işlemi.",
                        "Unbekannte Regel-Aktion.",
                    ),
                )
                .await;
            }
        }
    }

    pub async fn handle_rules_modal(&self, client: &dyn DiscordClient, interaction: &Interaction) {
        if interaction.guild_id.is_empty() {
            return;
        }
        let locale = Locale::from_interaction(interaction);
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client,
                interaction,
                pick(
                    locale,
                    "You do not have permission to manage server rules.",
                    "Sunucu kurallarını yönetme yetkiniz yok.",
                    "Du hast keine Berechtigung, Serverregeln zu verwalten.",
                ),
            )
            .await;
            return;
        }

        let Some(data) = interaction.modal_submit_data() else {
            reply_ephemeral(
                client,
                interaction,
                pick(
                    locale,
                    "Invalid modal submission.",
                    "Geçersiz form gönderimi.",
                    "Ungültige Formular-Übermittlung.",
                ),
            )
            .await;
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
                    reply_ephemeral(
                        client,
                        interaction,
                        pick(
                            locale,
                            "Rule text cannot be empty.",
                            "Kural metni boş olamaz.",
                            "Der Regeltext darf nicht leer sein.",
                        ),
                    )
                    .await;
                    return;
                }
                let num_raw = fields.get("number").map(|s| s.trim()).unwrap_or_default();
                let res = if !num_raw.is_empty() {
                    let Ok(num) = num_raw.parse::<i64>() else {
                        reply_ephemeral(
                            client,
                            interaction,
                            pick(
                                locale,
                                "Rule number must be a positive integer (>= 1).",
                                "Kural numarası pozitif bir tam sayı olmalıdır (>= 1).",
                                "Die Regelnummer muss eine positive ganze Zahl sein (>= 1).",
                            ),
                        )
                        .await;
                        return;
                    };
                    if num < 1 {
                        reply_ephemeral(
                            client,
                            interaction,
                            pick(
                                locale,
                                "Rule number must be a positive integer (>= 1).",
                                "Kural numarası pozitif bir tam sayı olmalıdır (>= 1).",
                                "Die Regelnummer muss eine positive ganze Zahl sein (>= 1).",
                            ),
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
                        let notice = match locale {
                            Locale::En => format!("Saved rule **#{}**.", rule.number),
                            Locale::Tr => {
                                format!("**#{}** numaralı kural kaydedildi.", rule.number)
                            }
                            Locale::De => format!("Regel **#{}** gespeichert.", rule.number),
                        };
                        self.open_manage_panel(client, interaction, true, &notice)
                            .await;
                    }
                    Err(err) => {
                        tracing::warn!(guild_id = %interaction.guild_id, error = %err, "failed to save rule via panel");
                        reply_ephemeral(
                            client,
                            interaction,
                            pick(
                                locale,
                                "Failed to save rule.",
                                "Kural kaydedilemedi.",
                                "Regel konnte nicht gespeichert werden.",
                            ),
                        )
                        .await;
                    }
                }
            }
            "remove" => {
                let num_raw = fields.get("number").map(|s| s.trim()).unwrap_or_default();
                let Ok(num) = num_raw.parse::<i64>() else {
                    reply_ephemeral(
                        client,
                        interaction,
                        pick(
                            locale,
                            "Please provide a valid rule number (>= 1).",
                            "Lütfen geçerli bir kural numarası girin (>= 1).",
                            "Bitte gib eine gültige Regelnummer an (>= 1).",
                        ),
                    )
                    .await;
                    return;
                };
                if num < 1 {
                    reply_ephemeral(
                        client,
                        interaction,
                        pick(
                            locale,
                            "Please provide a valid rule number (>= 1).",
                            "Lütfen geçerli bir kural numarası girin (>= 1).",
                            "Bitte gib eine gültige Regelnummer an (>= 1).",
                        ),
                    )
                    .await;
                    return;
                }
                match self.rules.remove(&interaction.guild_id, num).await {
                    Ok(()) => {
                        let notice = match locale {
                            Locale::En => format!("Removed rule **#{num}**."),
                            Locale::Tr => format!("**#{num}** numaralı kural kaldırıldı."),
                            Locale::De => format!("Regel **#{num}** entfernt."),
                        };
                        self.open_manage_panel(client, interaction, true, &notice)
                            .await;
                    }
                    Err(StoreError::RuleNotFound) => {
                        let msg = match locale {
                            Locale::En => format!("Rule #{num} does not exist."),
                            Locale::Tr => format!("#{num} numaralı kural bulunamadı."),
                            Locale::De => format!("Regel #{num} existiert nicht."),
                        };
                        reply_ephemeral(client, interaction, &msg).await;
                    }
                    Err(err) => {
                        tracing::warn!(guild_id = %interaction.guild_id, error = %err, "failed to remove rule via panel");
                        reply_ephemeral(
                            client,
                            interaction,
                            pick(
                                locale,
                                "Failed to remove rule.",
                                "Kural kaldırılamadı.",
                                "Regel konnte nicht entfernt werden.",
                            ),
                        )
                        .await;
                    }
                }
            }
            _ => {
                reply_ephemeral(
                    client,
                    interaction,
                    pick(
                        locale,
                        "Unknown rules modal.",
                        "Bilinmeyen kurallar formu.",
                        "Unbekanntes Regel-Formular.",
                    ),
                )
                .await;
            }
        }
    }

    async fn handle_sync(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        opts: &[CommandOption],
        update: bool,
    ) {
        let locale = Locale::from_interaction(interaction);
        if let Some(cid) = channel_option(opts, "channel") {
            let cid = cid.trim();
            if !cid.is_empty() {
                self.sync_from_channel(client, interaction, cid, update)
                    .await;
                return;
            }
        }

        match client.guild_rules_channel_id(&interaction.guild_id).await {
            Ok(Some(cid)) if !cid.trim().is_empty() => {
                self.sync_from_channel(client, interaction, cid.trim(), update)
                    .await;
            }
            Ok(None) | Ok(Some(_)) => {
                self.prompt_sync_channel(client, interaction, update, "")
                    .await;
            }
            Err(err) => {
                tracing::warn!(guild_id = %interaction.guild_id, error = %err, "failed to look up guild rules channel");
                reply_ephemeral(
                    client,
                    interaction,
                    pick(
                        locale,
                        "Failed to detect the server's rules channel.",
                        "Sunucunun kurallar kanalı tespit edilemedi.",
                        "Der Regelkanal des Servers konnte nicht ermittelt werden.",
                    ),
                )
                .await;
            }
        }
    }

    async fn prompt_sync_channel(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        update: bool,
        notice: &str,
    ) {
        let locale = Locale::from_interaction(interaction);
        let theme = self.load_theme(&interaction.guild_id).await;
        let title = rules_title_localized(&theme, locale);
        let suffix = pick(
            locale,
            "Sync Rules",
            "Kuralları Eşitle",
            "Regeln synchronisieren",
        );

        let mut body = pick(
            locale,
            "This server does not have a Community rules channel configured.\nPlease select your rules channel below to sync rules.",
            "Bu sunucuda bir Topluluk kurallar kanalı ayarlanmamış.\nKuralları eşitlemek için aşağıdan kurallar kanalınızı seçin.",
            "Für diesen Server ist kein Community-Regelkanal eingerichtet.\nBitte wähle unten deinen Regelkanal aus, um die Regeln zu synchronisieren.",
        )
        .to_string();
        if !notice.is_empty() {
            body.push_str("\n\n> ");
            body.push_str(notice);
        }

        let mut embed = Embed {
            title: truncate_runes(&format!("{title} — {suffix}"), MAX_EMBED_TITLE_CHARS),
            description: truncate_runes(&body, MAX_EMBED_DESCRIPTION_CHARS),
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &theme.embed_color,
            &theme.embed_footer,
            self.default_embed_color,
        );
        enforce_rules_embed_bounds(&mut embed);

        let components = vec![
            ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::Channel,
                    custom_id: format!("{RULES_UI_PREFIX}sync_channel"),
                    placeholder: pick(
                        locale,
                        "Select your rules channel...",
                        "Kurallar kanalınızı seçin...",
                        "Regelkanal auswählen...",
                    )
                    .to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options: Vec::new(),
                    channel_types: vec![ChannelType::GuildText, ChannelType::GuildNews],
                    disabled: false,
                }],
            },
            ActionRow {
                components: vec![Component::Button {
                    custom_id: format!("{RULES_UI_PREFIX}manage"),
                    label: pick(
                        locale,
                        "Back to Manager",
                        "Yöneticiye Dön",
                        "Zurück zur Verwaltung",
                    )
                    .to_string(),
                    style: ButtonStyle::Secondary,
                    disabled: false,
                    url: None,
                }],
            },
        ];

        if update {
            update_embed_with_components(client, interaction, embed, components).await;
            return;
        }
        reply_embed_with_components(client, interaction, embed, components, EPHEMERAL_FLAG).await;
    }

    async fn sync_from_channel(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        channel_id: &str,
        update: bool,
    ) {
        let locale = Locale::from_interaction(interaction);
        match client.channel_guild_id(channel_id).await {
            Ok(guild_id) if guild_id == interaction.guild_id => {}
            Ok(_) => {
                let notice = pick(
                    locale,
                    "Selected channel does not belong to this server.",
                    "Seçilen kanal bu sunucuya ait değil.",
                    "Der ausgewählte Kanal gehört nicht zu diesem Server.",
                );
                self.open_manage_panel(client, interaction, update, notice)
                    .await;
                return;
            }
            Err(err) => {
                tracing::warn!(
                    guild_id = %interaction.guild_id,
                    channel_id = %channel_id,
                    error = %err,
                    "failed to verify rules channel guild ownership"
                );
                let notice = match locale {
                    Locale::En => format!("Could not verify access to <#{channel_id}>."),
                    Locale::Tr => format!("<#{channel_id}> kanalına erişim doğrulanamadı."),
                    Locale::De => {
                        format!("Zugriff auf <#{channel_id}> konnte nicht überprüft werden.")
                    }
                };
                self.open_manage_panel(client, interaction, update, &notice)
                    .await;
                return;
            }
        }

        let messages = match client.channel_messages_list(channel_id, 100).await {
            Ok(msgs) => msgs,
            Err(err) => {
                tracing::warn!(
                    guild_id = %interaction.guild_id,
                    channel_id = %channel_id,
                    error = %err,
                    "failed to fetch messages from rules channel"
                );
                let notice = match locale {
                    Locale::En => format!("Could not read messages from <#{channel_id}>."),
                    Locale::Tr => format!("<#{channel_id}> kanalındaki mesajlar okunamadı."),
                    Locale::De => {
                        format!("Nachrichten aus <#{channel_id}> konnten nicht gelesen werden.")
                    }
                };
                self.open_manage_panel(client, interaction, update, &notice)
                    .await;
                return;
            }
        };

        let combined = crate::rules::parser::combine_channel_messages(&messages);
        let parsed = crate::rules::parser::parse_rules(&combined);
        if parsed.is_empty() {
            let notice = match locale {
                Locale::En => format!(
                    "No rules could be parsed from <#{channel_id}>. Existing rules were left unchanged."
                ),
                Locale::Tr => format!(
                    "<#{channel_id}> kanalından kural ayrıştırılamadı. Mevcut kurallar değiştirilmedi."
                ),
                Locale::De => format!(
                    "Aus <#{channel_id}> konnten keine Regeln erkannt werden. Bestehende Regeln blieben unverändert."
                ),
            };
            self.open_manage_panel(client, interaction, update, &notice)
                .await;
            return;
        }

        match self.rules.replace_all(&interaction.guild_id, &parsed).await {
            Ok(saved) => {
                let count = rule_count_label_localized(saved.len(), locale);
                let notice = match locale {
                    Locale::En => format!("Synced **{count}** from <#{channel_id}>."),
                    Locale::Tr => format!("<#{channel_id}> kanalından **{count}** eşitlendi."),
                    Locale::De => format!("**{count}** aus <#{channel_id}> synchronisiert."),
                };
                self.open_manage_panel(client, interaction, update, &notice)
                    .await;
            }
            Err(err) => {
                tracing::warn!(
                    guild_id = %interaction.guild_id,
                    channel_id = %channel_id,
                    error = %err,
                    "failed to save synced rules"
                );
                reply_ephemeral(
                    client,
                    interaction,
                    pick(
                        locale,
                        "Failed to save synced rules.",
                        "Eşitlenen kurallar kaydedilemedi.",
                        "Synchronisierte Regeln konnten nicht gespeichert werden.",
                    ),
                )
                .await;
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
        let locale = Locale::from_interaction(interaction);
        let list = match self.rules.list(&interaction.guild_id).await {
            Ok(list) => list,
            Err(_) => {
                reply_ephemeral(
                    client,
                    interaction,
                    pick(
                        locale,
                        "Failed to load server rules.",
                        "Sunucu kuralları yüklenemedi.",
                        "Serverregeln konnten nicht geladen werden.",
                    ),
                )
                .await;
                return;
            }
        };
        let theme = self.load_theme(&interaction.guild_id).await;
        let (embed, comps) =
            build_manage_panel(&theme, &list, notice, self.default_embed_color, locale);
        if update {
            update_embed_with_components(client, interaction, embed, comps).await;
            return;
        }
        reply_embed_with_components(client, interaction, embed, comps, EPHEMERAL_FLAG).await;
    }

    async fn update_to_view_panel(&self, client: &dyn DiscordClient, interaction: &Interaction) {
        let locale = Locale::from_interaction(interaction);
        let list = match self.rules.list(&interaction.guild_id).await {
            Ok(list) => list,
            Err(_) => {
                reply_ephemeral(
                    client,
                    interaction,
                    pick(
                        locale,
                        "Failed to load server rules.",
                        "Sunucu kuralları yüklenemedi.",
                        "Serverregeln konnten nicht geladen werden.",
                    ),
                )
                .await;
                return;
            }
        };
        let theme = self.load_theme(&interaction.guild_id).await;
        let title = rules_title_localized(&theme, locale);

        let embed = if list.is_empty() {
            let mut e = Embed {
                title,
                description: pick(
                    locale,
                    "No server rules have been configured yet.\nUse `/rules-manage` to create your first server rule.",
                    "Henüz sunucu kuralı ayarlanmadı.\nİlk sunucu kuralınızı oluşturmak için `/rules-manage` kullanın.",
                    "Noch keine Serverregeln eingerichtet.\nNutze `/rules-manage`, um deine erste Serverregel zu erstellen.",
                )
                .to_string(),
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
            apply_rule_count_footer_localized(&mut e, list.len(), locale);
            enforce_rules_embed_bounds(&mut e);
            e
        };

        update_embed_with_components(client, interaction, embed, manage_shortcut_row(locale)).await;
    }

    async fn load_theme(&self, guild_id: &str) -> GuildSettings {
        if guild_id.is_empty() {
            return GuildSettings::default();
        }
        self.guilds.get(guild_id).await.unwrap_or_default()
    }
}

fn rules_title_localized(theme: &GuildSettings, locale: Locale) -> String {
    let trimmed = theme.rules_title.trim();
    if trimmed.is_empty() {
        pick(locale, "Server Rules", "Sunucu Kuralları", "Serverregeln").to_string()
    } else {
        trimmed.to_string()
    }
}

fn rule_count_label_localized(n: usize, locale: Locale) -> String {
    match locale {
        Locale::En => {
            if n == 1 {
                "1 rule".to_string()
            } else {
                format!("{n} rules")
            }
        }
        Locale::Tr => format!("{n} kural"),
        Locale::De => {
            if n == 1 {
                "1 Regel".to_string()
            } else {
                format!("{n} Regeln")
            }
        }
    }
}

fn apply_rule_count_footer_localized(embed: &mut Embed, count: usize, locale: Locale) {
    let count_label = rule_count_label_localized(count, locale);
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

fn manage_shortcut_row(locale: Locale) -> Vec<ActionRow> {
    vec![ActionRow {
        components: vec![Component::Button {
            custom_id: format!("{RULES_UI_PREFIX}manage"),
            label: pick(
                locale,
                "Manage Rules",
                "Kuralları Yönet",
                "Regeln verwalten",
            )
            .to_string(),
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
    locale: Locale,
) -> (Embed, Vec<ActionRow>) {
    let status_line = if list.is_empty() {
        pick(
            locale,
            "⚪ No rules configured yet.",
            "⚪ Henüz kural ayarlanmadı.",
            "⚪ Noch keine Regeln eingerichtet.",
        )
        .to_string()
    } else {
        let count = rule_count_label_localized(list.len(), locale);
        match locale {
            Locale::En => format!("🟢 **{count}** configured."),
            Locale::Tr => format!("🟢 **{count}** ayarlandı."),
            Locale::De => format!("🟢 **{count}** eingerichtet."),
        }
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
        body.push_str(pick(
            locale,
            "\n\nClick **Add / Edit Rule** below to create your first server rule.",
            "\n\nİlk sunucu kuralınızı oluşturmak için aşağıdan **Kural Ekle / Düzenle** düğmesine tıklayın.",
            "\n\nKlicke unten auf **Regel hinzufügen / ändern**, um deine erste Serverregel zu erstellen.",
        ));
    }

    let title = rules_title_localized(theme, locale);
    let mgr_suffix = pick(locale, "Manager", "Yönetici", "Verwaltung");
    let mut embed = Embed {
        title: truncate_runes(&format!("{title} — {mgr_suffix}"), MAX_EMBED_TITLE_CHARS),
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
                placeholder: pick(
                    locale,
                    "Select a rule to remove...",
                    "Kaldırılacak bir kural seçin...",
                    "Regel zum Entfernen wählen...",
                )
                .to_string(),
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
        label: pick(
            locale,
            "Add / Edit Rule",
            "Kural Ekle / Düzenle",
            "Regel hinzufügen / ändern",
        )
        .to_string(),
        style: ButtonStyle::Primary,
        disabled: false,
        url: None,
    }];
    if list.len() > MAX_SELECT_OPTIONS {
        buttons.push(Component::Button {
            custom_id: format!("{RULES_UI_PREFIX}remove_modal"),
            label: pick(locale, "Remove by #", "No ile Kaldır", "Nach # entfernen").to_string(),
            style: ButtonStyle::Danger,
            disabled: false,
            url: None,
        });
    }
    buttons.push(Component::Button {
        custom_id: format!("{RULES_UI_PREFIX}sync"),
        label: pick(
            locale,
            "Sync Rules",
            "Kuralları Eşitle",
            "Regeln synchronisieren",
        )
        .to_string(),
        style: ButtonStyle::Secondary,
        disabled: false,
        url: None,
    });
    buttons.push(Component::Button {
        custom_id: format!("{RULES_UI_PREFIX}view"),
        label: pick(locale, "Back to View", "Görünüme Dön", "Zurück zur Ansicht").to_string(),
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
    crate::bot::embed::sanitize_embed_bounds_with_order(
        embed,
        crate::bot::embed::EmbedTrimOrder::DescriptionFirst,
    );
}

fn truncate_rule_label(s: &str, max_len: usize) -> String {
    let normalized = s.replace('\n', " ");
    truncate_runes(normalized.trim(), max_len)
}

async fn open_add_rule_modal(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    locale: Locale,
) {
    let resp = InteractionResponse {
        kind: InteractionResponseType::Modal,
        data: Some(InteractionResponseData {
            custom_id: format!("{RULES_MODAL_PREFIX}add"),
            title: pick(
                locale,
                "Add or Edit Rule",
                "Kural Ekle veya Düzenle",
                "Regel hinzufügen oder ändern",
            )
            .to_string(),
            components: vec![
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "number".to_string(),
                        label: pick(
                            locale,
                            "Rule Number (optional, leave empty = auto)",
                            "Kural No (isteğe bağlı, boş = otomatik)",
                            "Regelnummer (optional, leer = automatisch)",
                        )
                        .to_string(),
                        style: TextInputStyle::Short,
                        placeholder: pick(locale, "e.g. 1", "örn. 1", "z. B. 1").to_string(),
                        value: String::new(),
                        required: false,
                        min_length: None,
                        max_length: Some(6),
                    }],
                },
                ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "text".to_string(),
                        label: pick(locale, "Rule Text", "Kural Metni", "Regeltext").to_string(),
                        style: TextInputStyle::Paragraph,
                        placeholder: pick(
                            locale,
                            "Describe the server rule...",
                            "Sunucu kuralını açıklayın...",
                            "Beschreibe die Serverregel...",
                        )
                        .to_string(),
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

async fn open_remove_rule_modal(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    locale: Locale,
) {
    let resp = InteractionResponse {
        kind: InteractionResponseType::Modal,
        data: Some(InteractionResponseData {
            custom_id: format!("{RULES_MODAL_PREFIX}remove"),
            title: pick(locale, "Remove Rule", "Kuralı Kaldır", "Regel entfernen").to_string(),
            components: vec![ActionRow {
                components: vec![Component::TextInput {
                    custom_id: "number".to_string(),
                    label: pick(
                        locale,
                        "Rule Number to Remove",
                        "Kaldırılacak Kural Numarası",
                        "Zu entfernende Regelnummer",
                    )
                    .to_string(),
                    style: TextInputStyle::Short,
                    placeholder: pick(locale, "e.g. 1", "örn. 1", "z. B. 1").to_string(),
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

fn channel_option(opts: &[CommandOption], name: &str) -> Option<String> {
    opts.iter()
        .find(|o| o.name == name)
        .and_then(|o| match &o.value {
            CommandOptionValue::Channel(id) => Some(id.clone()),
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
