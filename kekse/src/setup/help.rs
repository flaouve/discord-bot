use std::sync::Arc;

use crate::bot::client::DiscordClient;
use crate::bot::embed::{apply_guild_theme, sanitize_embed_bounds};
use crate::bot::types::{
    Embed, EmbedField, Interaction, InteractionResponse, InteractionResponseData,
    InteractionResponseType, EPHEMERAL_FLAG,
};
use crate::i18n::{pick, Locale};

use super::service::SetupService;

impl SetupService {
    /// Responds ephemerally with a themed overview of categorized commands.
    pub async fn help(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        let locale = Locale::from_interaction(&interaction);
        let theme = if !interaction.guild_id.is_empty() {
            self.load_guild_settings_best_effort(&interaction.guild_id)
                .await
        } else {
            Default::default()
        };

        let mut embed = Embed {
            title: format!("{} {}", self.bot_name, pick(locale, "Help", "Yardım", "Hilfe")),
            description: pick(
                locale,
                "Here is an overview of all available commands. Use `/settings` for unified interactive management of core settings, security filters, anti-nuke, bypass, escalation, tickets, snapshots, and server templates.",
                "İşte kullanılabilir komutların genel özeti. Temel ayarlar, güvenlik filtreleri, anti-nuke, bypass, kademeli ceza, destek biletleri, anlık görüntüler ve sunucu şablonlarının etkileşimli yönetimi için `/settings` kullanın.",
                "Hier ist eine Übersicht aller verfügbaren Befehle. Nutze `/settings` für die einheitliche interaktive Verwaltung von Grundeinstellungen, Sicherheitsfiltern, Anti-Nuke, Bypass, Eskalation, Tickets, Snapshots und Server-Vorlagen.",
            )
            .to_string(),
            fields: vec![
                EmbedField {
                    name: pick(locale, "Moderation", "Moderasyon", "Moderation").to_string(),
                    value: "`/ban` `/unban` `/kick` `/timeout` `/untimeout` `/warn` `/warnings` `/clear`"
                        .to_string(),
                    inline: false,
                },
                EmbedField {
                    name: pick(locale, "Rules", "Kurallar", "Regeln").to_string(),
                    value: "`/rules view` `/rules-manage`".to_string(),
                    inline: false,
                },
                EmbedField {
                    name: pick(locale, "Onboarding & Roles", "Karşılama ve Roller", "Begrüßung & Rollen").to_string(),
                    value: "`/rolemenu` `/roles` `/tempvoice`".to_string(),
                    inline: false,
                },
                EmbedField {
                    name: pick(locale, "Settings & Setup", "Ayarlar ve Kurulum", "Einstellungen & Einrichtung").to_string(),
                    value: "`/settings` `/setup` `/embed`".to_string(),
                    inline: false,
                },
                EmbedField {
                    name: pick(locale, "Utility", "Yardımcı", "Nützliches").to_string(),
                    value: "`/help` `/feedback` `/math solve` `/math learn` `/calc solve` `/calc learn`".to_string(),
                    inline: false,
                },
                EmbedField {
                    name: pick(locale, "Security & Anti-Raid", "Güvenlik ve Anti-Raid", "Sicherheit & Anti-Raid").to_string(),
                    value: "`/security` `/bypass`".to_string(),
                    inline: false,
                },
                EmbedField {
                    name: pick(locale, "Anti-Nuke & Escalation", "Anti-Nuke ve Kademeli Ceza", "Anti-Nuke & Eskalation")
                        .to_string(),
                    value:
                        "`/quarantine` `/unquarantine` `/jail` `/unjail` `/escalation` `/infract`"
                            .to_string(),
                    inline: false,
                },
                EmbedField {
                    name: pick(
                        locale,
                        "Tickets, Snapshots & Templates",
                        "Biletler, Anlık Görüntüler ve Şablonlar",
                        "Tickets, Snapshots & Vorlagen",
                    )
                    .to_string(),
                    value: "`/ticket` `/snapshot` `/template`".to_string(),
                    inline: false,
                },
                EmbedField {
                    name: pick(locale, "Interactive & Social", "Etkileşimli ve Sosyal", "Interaktiv & Sozial").to_string(),
                    value: "`/interactive` `/profile` `/marriage` `/vibe` `/confess` `/confess-config`"
                        .to_string(),
                    inline: false,
                },
                EmbedField {
                    name: pick(locale, "Visual & GIF Tools", "Görsel ve GIF Araçları", "Bild- & GIF-Werkzeuge").to_string(),
                    value: pick(
                        locale,
                        "`/pet` `/wanted` `/jailpic` `/quote` `/trigger` `/bonkify` `/blur` `/pixelate` `/invert` (plus right-click `Quote Message`)",
                        "`/pet` `/wanted` `/jailpic` `/quote` `/trigger` `/bonkify` `/blur` `/pixelate` `/invert` (ayrıca sağ tık `Quote Message`)",
                        "`/pet` `/wanted` `/jailpic` `/quote` `/trigger` `/bonkify` `/blur` `/pixelate` `/invert` (sowie Rechtsklick `Quote Message`)",
                    )
                    .to_string(),
                    inline: false,
                },
                EmbedField {
                    name: pick(locale, "Chance & Mini Games", "Şans ve Mini Oyunlar", "Glück & Minispiele").to_string(),
                    value: "`/coin` `/dice` `/try` `/8ball` `/roulette` `/rps` `/tictactoe` `/connect4` `/truthordare` `/wouldyourather` `/guess`"
                        .to_string(),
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

        let _ = client
            .interaction_respond(
                &interaction,
                InteractionResponse {
                    kind: InteractionResponseType::ChannelMessageWithSource,
                    data: Some(InteractionResponseData {
                        embeds: vec![embed],
                        flags: EPHEMERAL_FLAG,
                        ..Default::default()
                    }),
                },
            )
            .await;
    }
}
