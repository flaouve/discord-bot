use std::sync::Arc;

use crate::bot::{reply_ephemeral, DiscordClient, Interaction};
use crate::i18n::{pick, Locale};

use super::ButtonRoleService;

impl ButtonRoleService {
    pub(crate) async fn open_manage_panel(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        let locale = Locale::from_interaction(&interaction);
        reply_ephemeral(
            client.as_ref(),
            &interaction,
            pick(
                locale,
                "Button role manager panel is ready to be configured.",
                "Buton rol yöneticisi paneli yapılandırılmaya hazır.",
                "Das Rollen-Button-Manager-Panel ist bereit zur Konfiguration.",
            ),
        )
        .await;
    }

    pub(crate) async fn handle_manager_component(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        let actor_id = crate::bot::invoker_id(&interaction);
        if let Err(err) = self
            .check_guild_owner_only(client.as_ref(), &interaction.guild_id, &actor_id)
            .await
        {
            reply_ephemeral(client.as_ref(), &interaction, &err).await;
            return;
        }
        let locale = Locale::from_interaction(&interaction);
        reply_ephemeral(
            client.as_ref(),
            &interaction,
            pick(
                locale,
                "Button role manager control is not yet implemented.",
                "Buton rol yöneticisi kontrolü henüz uygulanmadı.",
                "Diese Rollen-Button-Manager-Steuerung ist noch nicht implementiert.",
            ),
        )
        .await;
    }

    pub(crate) async fn handle_manager_modal(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        let actor_id = crate::bot::invoker_id(&interaction);
        if let Err(err) = self
            .check_guild_owner_only(client.as_ref(), &interaction.guild_id, &actor_id)
            .await
        {
            reply_ephemeral(client.as_ref(), &interaction, &err).await;
            return;
        }
        let locale = Locale::from_interaction(&interaction);
        reply_ephemeral(
            client.as_ref(),
            &interaction,
            pick(
                locale,
                "Button role manager modal is not yet implemented.",
                "Buton rol yöneticisi formu henüz uygulanmadı.",
                "Dieses Rollen-Button-Manager-Formular ist noch nicht implementiert.",
            ),
        )
        .await;
    }
}
