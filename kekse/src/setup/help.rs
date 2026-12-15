use std::sync::Arc;

use crate::bot::client::DiscordClient;
use crate::bot::embed::{apply_guild_theme, DEFAULT_EMBED_COLOR};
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
            description: "Here is an overview of all available commands.".to_string(),
            fields: vec![
                EmbedField {
                    name: "Moderation".to_string(),
                    value: "`/ban` `/unban` `/kick` `/timeout` `/untimeout` `/warn` `/warnings`"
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
                    value: "`/help`".to_string(),
                    inline: false,
                },
            ],
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &theme.embed_color,
            &theme.embed_footer,
            DEFAULT_EMBED_COLOR,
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
