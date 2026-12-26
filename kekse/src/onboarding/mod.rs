pub mod service;

use std::sync::Arc;

use crate::bot::embed::DEFAULT_EMBED_COLOR;
use crate::bot::permissions::invoker_id;
use crate::bot::router::{reply_ephemeral, Router};
use crate::bot::types::{CommandDef, CommandOptionDef, CommandOptionType, Permissions};
use crate::config::ModerationConfig;
use crate::i18n::{tr_de_loc, Locale};
use crate::store::GuildRepo;

pub use service::{OnboardingService, ROLE_TOGGLE_PREFIX};

/// Registers the `/rolemenu` slash command, the `role_toggle:` component handler,
/// and the `member_add` hook on `router`.
/// Never registers `/welcome` or `/autorole`.
pub fn register(router: &Router, guilds: Arc<GuildRepo>) {
    register_with_config(
        router,
        guilds,
        &ModerationConfig::default(),
        DEFAULT_EMBED_COLOR,
    );
}

pub fn register_with_config(
    router: &Router,
    guilds: Arc<GuildRepo>,
    cfg: &ModerationConfig,
    default_embed_color: u32,
) {
    let svc = Arc::new(OnboardingService::with_config(
        guilds,
        cfg,
        default_embed_color,
    ));

    let cmd = CommandDef {
        name: "rolemenu".to_string(),
        description: "Post a button-based self-assignable role menu in the current channel"
            .to_string(),
        description_localizations: tr_de_loc(
            "Bu kanalda düğme tabanlı kendi kendine alınabilir rol menüsü paylaş",
            "Poste ein button-basiertes Rollenmenü in diesem Kanal",
        ),
        default_member_permissions: Some(Permissions::MANAGE_ROLES),
        options: vec![
            CommandOptionDef {
                kind: CommandOptionType::String,
                name: "roles".to_string(),
                description: "Comma-separated role IDs or mentions".to_string(),
                description_localizations: tr_de_loc(
                    "Virgülle ayrılmış rol kimlikleri veya etiketleri",
                    "Kommagetrennte Rollen-IDs oder Erwähnungen",
                ),
                required: true,
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::String,
                name: "title".to_string(),
                description: "Title for the role menu embed".to_string(),
                description_localizations: tr_de_loc(
                    "Rol menüsü kartının başlığı",
                    "Titel für das Rollenmenü-Embed",
                ),
                required: false,
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    let svc_cmd = svc.clone();
    router.register_command(
        cmd,
        Permissions::MANAGE_ROLES,
        move |client, interaction| {
            let svc = svc_cmd.clone();
            Box::pin(async move {
                let Some(data) = interaction.application_command_data() else {
                    return;
                };
                let title = data.get_string("title").unwrap_or("");
                let roles = data.get_string("roles").unwrap_or("");
                let invoker = invoker_id(&interaction);
                let locale = Locale::from_interaction(&interaction);
                let res = svc
                    .create_role_menu_for_guild_with_invoker_locale(
                        client.as_ref(),
                        &interaction.guild_id,
                        &invoker,
                        &interaction.channel_id,
                        title,
                        roles,
                        locale,
                    )
                    .await;
                let text = match res {
                    Ok(msg) | Err(msg) => msg,
                };
                reply_ephemeral(client.as_ref(), &interaction, &text).await;
            })
        },
    );

    let svc_comp = svc.clone();
    router.register_component_with_perm(ROLE_TOGGLE_PREFIX, 0, true, move |client, interaction| {
        let svc = svc_comp.clone();
        Box::pin(async move {
            svc.handle_role_toggle(client.as_ref(), &interaction).await;
        })
    });

    let svc_member = svc;
    router.register_member_add(move |client, event| {
        let svc = svc_member.clone();
        Box::pin(async move {
            svc.handle_member_add(client.as_ref(), &event).await;
        })
    });
}
