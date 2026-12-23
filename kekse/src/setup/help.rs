use std::sync::Arc;

use crate::bot::client::DiscordClient;
use crate::bot::embed::apply_guild_theme;
use crate::bot::types::{
    Embed, EmbedField, Interaction, InteractionResponse, InteractionResponseData,
    InteractionResponseType, EPHEMERAL_FLAG,
};

use super::service::SetupService;

impl SetupService {
    /// Responds ephemerally with a themed overview of categorized commands.
    pub async fn help(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        let theme = if !interaction.guild_id.is_empty() {
            self.load_guild_settings_best_effort(&interaction.guild_id)
                .await
        } else {
            Default::default()
        };

        let mut embed = Embed {
            title: format!("{} Help", self.bot_name),
            description: "Here is an overview of all available commands. Use `/settings` for unified interactive management of core settings, security filters, anti-nuke, bypass, escalation, tickets, snapshots, and server templates.".to_string(),
            fields: vec![
                EmbedField {
                    name: "Moderation".to_string(),
                    value: "`/ban` `/unban` `/kick` `/timeout` `/untimeout` `/warn` `/warnings` `/clear`"
                        .to_string(),
                    inline: false,
                },
                EmbedField {
                    name: "Rules".to_string(),
                    value: "`/rules view` `/rules-manage`".to_string(),
                    inline: false,
                },
                EmbedField {
                    name: "Onboarding & Roles".to_string(),
                    value: "`/rolemenu`".to_string(),
                    inline: false,
                },
                EmbedField {
                    name: "Settings & Setup".to_string(),
                    value: "`/settings` `/setup` `/embed`".to_string(),
                    inline: false,
                },
                EmbedField {
                    name: "Utility".to_string(),
                    value: "`/help` `/feedback`".to_string(),
                    inline: false,
                },
                EmbedField {
                    name: "Security & Anti-Raid".to_string(),
                    value: "`/security` `/bypass`".to_string(),
                    inline: false,
                },
                EmbedField {
                    name: "Anti-Nuke & Escalation".to_string(),
                    value:
                        "`/quarantine` `/unquarantine` `/jail` `/unjail` `/escalation` `/infract`"
                            .to_string(),
                    inline: false,
                },
                EmbedField {
                    name: "Tickets, Snapshots & Templates".to_string(),
                    value: "`/ticket` `/snapshot` `/template`".to_string(),
                    inline: false,
                },
                EmbedField {
                    name: "Interactive & Social".to_string(),
                    value: "`/interactive` `/profile` `/marriage` `/vibe` `/confess` `/confess-config`"
                        .to_string(),
                    inline: false,
                },
                EmbedField {
                    name: "Visual & GIF Tools".to_string(),
                    value: "`/pet` `/wanted` `/jailpic` `/quote` `/trigger` `/bonkify` `/blur` `/pixelate` `/invert` (plus right-click `Quote Message`)"
                        .to_string(),
                    inline: false,
                },
                EmbedField {
                    name: "Chance & Mini Games".to_string(),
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
