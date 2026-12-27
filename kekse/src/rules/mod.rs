pub mod parser;
pub mod service;

use std::sync::Arc;

use crate::bot::embed::DEFAULT_EMBED_COLOR;
use crate::bot::router::Router;
use crate::bot::types::{
    ChannelType, CommandDef, CommandOptionDef, CommandOptionType, Permissions,
};
use crate::i18n::tr_de_loc;
use crate::store::{GuildRepo, RuleRepo};

pub use service::{RulesService, RULES_MODAL_PREFIX, RULES_UI_PREFIX};

/// Registers `/rules` (public view), `/rules-manage` (Manage Server / Admin),
/// the `rules_ui:` component handler, and the `rules_modal:` modal handler on `router`.
pub fn register(router: &Router, rules: Arc<RuleRepo>, guilds: Arc<GuildRepo>) {
    register_with_color(router, rules, guilds, DEFAULT_EMBED_COLOR);
}

pub fn register_with_color(
    router: &Router,
    rules: Arc<RuleRepo>,
    guilds: Arc<GuildRepo>,
    default_embed_color: u32,
) {
    let svc = Arc::new(RulesService::with_embed_color(
        rules,
        guilds,
        default_embed_color,
    ));

    let rules_cmd = CommandDef {
        name: "rules".to_string(),
        description: "View server rules".to_string(),
        description_localizations: tr_de_loc(
            "Sunucu kurallarını görüntüle",
            "Serverregeln anzeigen",
        ),
        default_member_permissions: None,
        options: vec![CommandOptionDef {
            kind: CommandOptionType::SubCommand,
            name: "view".to_string(),
            description: "View server rules (all or a specific rule number)".to_string(),
            description_localizations: tr_de_loc(
                "Sunucu kurallarını görüntüle (tümü veya belirli bir kural numarası)",
                "Serverregeln anzeigen (alle oder eine bestimmte Regelnummer)",
            ),
            options: vec![
                CommandOptionDef {
                    kind: CommandOptionType::Integer,
                    name: "number".to_string(),
                    description: "Specific rule number to view".to_string(),
                    description_localizations: tr_de_loc(
                        "Görüntülenecek kural numarası",
                        "Anzuzeigende Regelnummer",
                    ),
                    min_value: Some(1),
                    ..Default::default()
                },
                CommandOptionDef {
                    kind: CommandOptionType::Boolean,
                    name: "public".to_string(),
                    description:
                        "Show publicly in the channel (default: false, only visible to you)"
                            .to_string(),
                    description_localizations: tr_de_loc(
                        "Kanalda herkese açık göster (varsayılan: hayır, yalnızca size görünür)",
                        "Öffentlich im Kanal anzeigen (Standard: nein, nur für dich sichtbar)",
                    ),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }],
        ..Default::default()
    };

    let svc_rules = svc.clone();
    router.register_command(rules_cmd, 0, move |client, interaction| {
        let svc = svc_rules.clone();
        Box::pin(async move {
            svc.handle_rules(client.as_ref(), &interaction).await;
        })
    });

    let manage_cmd = CommandDef {
        name: "rules-manage".to_string(),
        description: "Open the interactive server rules manager".to_string(),
        description_localizations: tr_de_loc(
            "Etkileşimli sunucu kuralları yöneticisini aç",
            "Öffne die interaktive Serverregel-Verwaltung",
        ),
        default_member_permissions: Some(Permissions::MANAGE_GUILD),
        options: vec![
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "manage".to_string(),
                description: "Open the interactive server rules manager".to_string(),
                description_localizations: tr_de_loc(
                    "Etkileşimli sunucu kuralları yöneticisini aç",
                    "Öffne die interaktive Serverregel-Verwaltung",
                ),
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::SubCommand,
                name: "sync".to_string(),
                description: "Sync server rules from the rules channel".to_string(),
                description_localizations: tr_de_loc(
                    "Sunucu kurallarını kurallar kanalından eşitle",
                    "Serverregeln aus dem Regelkanal synchronisieren",
                ),
                options: vec![CommandOptionDef {
                    kind: CommandOptionType::Channel,
                    name: "channel".to_string(),
                    description:
                        "Channel to sync rules from (defaults to Community rules channel)"
                            .to_string(),
                    description_localizations: tr_de_loc(
                        "Kuralların eşitleneceği kanal (varsayılan: Topluluk kurallar kanalı)",
                        "Kanal zum Synchronisieren der Regeln (Standard: Community-Regelkanal)",
                    ),
                    required: false,
                    channel_types: vec![ChannelType::GuildText, ChannelType::GuildNews],
                    ..Default::default()
                }],
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    let svc_manage = svc.clone();
    router.register_command(
        manage_cmd,
        Permissions::MANAGE_GUILD,
        move |client, interaction| {
            let svc = svc_manage.clone();
            Box::pin(async move {
                svc.handle_rules_manage(client.as_ref(), &interaction).await;
            })
        },
    );

    let svc_comp = svc.clone();
    router.register_component_with_perm(
        RULES_UI_PREFIX,
        Permissions::MANAGE_GUILD,
        true,
        move |client, interaction| {
            let svc = svc_comp.clone();
            Box::pin(async move {
                svc.handle_rules_component(client.as_ref(), &interaction)
                    .await;
            })
        },
    );

    let svc_modal = svc;
    router.register_modal_with_perm(
        RULES_MODAL_PREFIX,
        Permissions::MANAGE_GUILD,
        true,
        move |client, interaction| {
            let svc = svc_modal.clone();
            Box::pin(async move {
                svc.handle_rules_modal(client.as_ref(), &interaction).await;
            })
        },
    );
}
