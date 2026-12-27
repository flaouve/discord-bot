pub mod help;
pub mod log_panel;
pub mod service;
pub mod settings_panel;
pub mod wizard;

pub use service::{SetupFeatureDeps, SetupService};

use std::sync::Arc;

use crate::bot::embed::DEFAULT_EMBED_COLOR;
use crate::bot::router::Router;
use crate::bot::types::{
    ChannelType, CommandChoice, CommandDef, CommandOptionDef, CommandOptionType, Permissions,
};
use crate::i18n::tr_de_loc;
use crate::store::{GuildRepo, LogRepo};

use self::log_panel::SETTINGS_LOG_PREFIX;
use self::settings_panel::{SETTINGS_MODAL_PREFIX, SETTINGS_UI_PREFIX};
use self::wizard::{SETUP_WIZ_MODAL_PREFIX, SETUP_WIZ_PREFIX};

/// Registers /setup, /settings, /embed, /help, and interactive panel/wizard handlers on the router.
pub fn register(
    router: &Router,
    guilds: Arc<GuildRepo>,
    bot_name: impl Into<String>,
) -> Arc<SetupService> {
    register_with_logs(router, guilds, None, bot_name)
}

/// Registers /setup, /settings, /embed, /help, and settings_ui:, settings_log:, settings_modal:,
/// setup_wiz:, and setup_wiz_modal: interactive handlers on the router.
pub fn register_with_logs(
    router: &Router,
    guilds: Arc<GuildRepo>,
    logs: Option<Arc<LogRepo>>,
    bot_name: impl Into<String>,
) -> Arc<SetupService> {
    register_with_config(router, guilds, logs, bot_name, DEFAULT_EMBED_COLOR)
}

pub fn register_with_config(
    router: &Router,
    guilds: Arc<GuildRepo>,
    logs: Option<Arc<LogRepo>>,
    bot_name: impl Into<String>,
    default_embed_color: u32,
) -> Arc<SetupService> {
    let svc = Arc::new(SetupService::new_with_config(
        guilds,
        logs,
        bot_name,
        default_embed_color,
    ));
    let manage_guild_perm = Permissions::MANAGE_GUILD;

    {
        let s = svc.clone();
        router.register_command(
            CommandDef {
                name: "setup".to_string(),
                description: "Launch the interactive 4-step server setup wizard".to_string(),
                description_localizations: tr_de_loc(
                    "Etkileşimli 4 adımlı sunucu kurulum sihirbazını başlat",
                    "Starte den interaktiven 4-Schritte-Einrichtungsassistenten",
                ),
                default_member_permissions: Some(manage_guild_perm),
                ..Default::default()
            },
            manage_guild_perm,
            move |client, interaction| {
                let s = s.clone();
                Box::pin(async move { s.setup(client, interaction).await })
            },
        );
    }

    {
        let s = svc.clone();
        router.register_command(
            CommandDef {
                name: "settings".to_string(),
                description: "Open the interactive server settings dashboard".to_string(),
                description_localizations: tr_de_loc(
                    "Etkileşimli sunucu ayarları panelini aç",
                    "Öffne das interaktive Server-Einstellungspanel",
                ),
                default_member_permissions: Some(manage_guild_perm),
                options: vec![CommandOptionDef {
                    kind: CommandOptionType::String,
                    name: "section".to_string(),
                    description: "Settings section to open directly".to_string(),
                    description_localizations: tr_de_loc(
                        "Doğrudan açılacak ayarlar bölümü",
                        "Direkt zu öffnender Einstellungsbereich",
                    ),
                    required: false,
                    choices: vec![
                        CommandChoice {
                            name: "Overview".to_string(),
                            value: "overview".to_string(),
                            ..Default::default()
                        },
                        CommandChoice {
                            name: "Moderation".to_string(),
                            value: "moderation".to_string(),
                            ..Default::default()
                        },
                        CommandChoice {
                            name: "Onboarding".to_string(),
                            value: "onboarding".to_string(),
                            ..Default::default()
                        },
                        CommandChoice {
                            name: "Appearance".to_string(),
                            value: "appearance".to_string(),
                            ..Default::default()
                        },
                        CommandChoice {
                            name: "Bot Profile".to_string(),
                            value: "profile".to_string(),
                            ..Default::default()
                        },
                        CommandChoice {
                            name: "Event Logging".to_string(),
                            value: "logging".to_string(),
                            ..Default::default()
                        },
                        CommandChoice {
                            name: "Security & Filters".to_string(),
                            value: "security".to_string(),
                            ..Default::default()
                        },
                        CommandChoice {
                            name: "Security Bypass".to_string(),
                            value: "bypass".to_string(),
                            ..Default::default()
                        },
                        CommandChoice {
                            name: "Escalation".to_string(),
                            value: "escalation".to_string(),
                            ..Default::default()
                        },
                        CommandChoice {
                            name: "Support Tickets".to_string(),
                            value: "tickets".to_string(),
                            ..Default::default()
                        },
                        CommandChoice {
                            name: "Server Snapshots".to_string(),
                            value: "snapshots".to_string(),
                            ..Default::default()
                        },
                        CommandChoice {
                            name: "Server Templates".to_string(),
                            value: "templates".to_string(),
                            ..Default::default()
                        },
                        CommandChoice {
                            name: "Button Roles".to_string(),
                            value: "roles".to_string(),
                            ..Default::default()
                        },
                        CommandChoice {
                            name: "Feedback".to_string(),
                            value: "feedback".to_string(),
                            ..Default::default()
                        },
                        CommandChoice {
                            name: "TempVoice".to_string(),
                            value: "tempvoice".to_string(),
                            ..Default::default()
                        },
                        CommandChoice {
                            name: "Confessions".to_string(),
                            value: "confessions".to_string(),
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                }],
                ..Default::default()
            },
            manage_guild_perm,
            move |client, interaction| {
                let s = s.clone();
                Box::pin(async move { s.handle_settings(client, interaction).await })
            },
        );
    }

    {
        let s = svc.clone();
        router.register_component_with_perm(
            SETTINGS_UI_PREFIX,
            manage_guild_perm,
            true,
            move |client, interaction| {
                let s = s.clone();
                Box::pin(async move { s.handle_settings_component(client, interaction).await })
            },
        );
    }

    {
        let s = svc.clone();
        router.register_component_with_perm(
            SETTINGS_LOG_PREFIX,
            manage_guild_perm,
            true,
            move |client, interaction| {
                let s = s.clone();
                Box::pin(async move { s.handle_log_component(client, interaction).await })
            },
        );
    }

    {
        let s = svc.clone();
        router.register_modal_with_perm(
            SETTINGS_MODAL_PREFIX,
            manage_guild_perm,
            true,
            move |client, interaction| {
                let s = s.clone();
                Box::pin(async move { s.handle_settings_modal(client, interaction).await })
            },
        );
    }

    {
        let s = svc.clone();
        router.register_component_with_perm(
            SETUP_WIZ_PREFIX,
            manage_guild_perm,
            true,
            move |client, interaction| {
                let s = s.clone();
                Box::pin(async move { s.handle_wizard_component(client, interaction).await })
            },
        );
    }

    {
        let s = svc.clone();
        router.register_modal_with_perm(
            SETUP_WIZ_MODAL_PREFIX,
            manage_guild_perm,
            true,
            move |client, interaction| {
                let s = s.clone();
                Box::pin(async move { s.handle_wizard_modal(client, interaction).await })
            },
        );
    }

    {
        let s = svc.clone();
        router.register_command(
            CommandDef {
                name: "embed".to_string(),
                description: "Send a custom announcement embed to a channel".to_string(),
                description_localizations: tr_de_loc(
                    "Bir kanala özel duyuru gömüsü gönder",
                    "Sende ein benutzerdefiniertes Ankündigungs-Embed in einen Kanal",
                ),
                default_member_permissions: Some(manage_guild_perm),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "title".to_string(),
                        description: "Embed title".to_string(),
                        description_localizations: tr_de_loc("Gömü başlığı", "Embed-Titel"),
                        required: true,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "description".to_string(),
                        description: r"Embed body (use \n for new lines)".to_string(),
                        description_localizations: tr_de_loc(
                            r"Gömü metni (yeni satır için \n kullanın)",
                            r"Embed-Text (\n für Zeilenumbrüche)",
                        ),
                        required: true,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::Channel,
                        name: "channel".to_string(),
                        description: "Target channel (defaults to current channel)".to_string(),
                        description_localizations: tr_de_loc(
                            "Hedef kanal (varsayılan: bu kanal)",
                            "Zielkanal (Standard: aktueller Kanal)",
                        ),
                        channel_types: vec![ChannelType::GuildText],
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "color".to_string(),
                        description:
                            "Hex color override (e.g. #FF5733; defaults to server embed color)"
                                .to_string(),
                        description_localizations: tr_de_loc(
                            "Özel hex renk (örn. #FF5733; varsayılan: sunucu rengi)",
                            "Hex-Farbe überschreiben (z. B. #FF5733)",
                        ),
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "footer".to_string(),
                        description: "Footer override (defaults to server embed footer)"
                            .to_string(),
                        description_localizations: tr_de_loc(
                            "Alt bilgi metni (varsayılan: sunucu alt bilgisi)",
                            "Fußzeile überschreiben (Standard: Server-Fußzeile)",
                        ),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            manage_guild_perm,
            move |client, interaction| {
                let s = s.clone();
                Box::pin(async move { s.send_announcement_embed(client, interaction).await })
            },
        );
    }

    {
        let s = svc.clone();
        router.register_command(
            CommandDef {
                name: "help".to_string(),
                description: format!(
                    "Show available {} commands and how to use them",
                    svc.bot_name()
                ),
                description_localizations: tr_de_loc(
                    &format!(
                        "Kullanılabilir {} komutlarını ve nasıl kullanıldıklarını göster",
                        svc.bot_name()
                    ),
                    &format!(
                        "Zeige alle verfügbaren {}-Befehle und ihre Verwendung",
                        svc.bot_name()
                    ),
                ),
                ..Default::default()
            },
            0,
            move |client, interaction| {
                let s = s.clone();
                Box::pin(async move { s.help(client, interaction).await })
            },
        );
    }

    svc
}
