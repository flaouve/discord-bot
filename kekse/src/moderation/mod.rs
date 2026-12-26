pub mod duration;
pub mod service;

pub use duration::{format_duration, parse_duration, DurationError};
pub use service::{
    resolve_rule_reason_with_repo, validate_moderation_target,
    validate_moderation_target_with_options, ModerationError, ModerationService,
    DEFAULT_CLEAR_COUNT, MAX_CLEAR_COUNT,
};

use std::sync::Arc;

use tracing::error;

use crate::bot::{
    defer_ephemeral, invoker_id, reply_or_edit, CommandDef, CommandOptionDef, CommandOptionType,
    DiscordClient, Embed, Interaction, InteractionContextType, InteractionResponse,
    InteractionResponseData, InteractionResponseType, ModAuditLogger, Permissions, Router,
    DEFAULT_EMBED_COLOR, EPHEMERAL_FLAG,
};
use crate::config::ModerationConfig;
use crate::i18n::{pick, tr_de_loc, Locale};
use crate::store::{GuildRepo, RuleRepo, TimedBanRepo, WarningRepo};

pub fn register(
    router: &Router,
    guilds: Arc<GuildRepo>,
    warnings: Arc<WarningRepo>,
    rules: Arc<RuleRepo>,
) {
    register_with_deps(router, guilds, warnings, rules, None, None);
}

pub fn register_with_deps(
    router: &Router,
    guilds: Arc<GuildRepo>,
    warnings: Arc<WarningRepo>,
    rules: Arc<RuleRepo>,
    timed_bans: Option<Arc<TimedBanRepo>>,
    audit: Option<Arc<dyn ModAuditLogger>>,
) -> Arc<ModerationService> {
    register_with_config(
        router,
        guilds,
        warnings,
        rules,
        timed_bans,
        audit,
        &ModerationConfig::default(),
        DEFAULT_EMBED_COLOR,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn register_with_config(
    router: &Router,
    guilds: Arc<GuildRepo>,
    warnings: Arc<WarningRepo>,
    rules: Arc<RuleRepo>,
    timed_bans: Option<Arc<TimedBanRepo>>,
    audit: Option<Arc<dyn ModAuditLogger>>,
    cfg: &ModerationConfig,
    default_embed_color: u32,
) -> Arc<ModerationService> {
    let svc = Arc::new(ModerationService::with_config(
        Some(guilds),
        Some(warnings),
        Some(rules),
        timed_bans,
        audit,
        cfg,
        default_embed_color,
    ));

    let guild_ctx = Some(vec![InteractionContextType::Guild]);

    // /ban
    {
        let svc = svc.clone();
        router.register_command(
            CommandDef {
                name: "ban".to_string(),
                description: "Ban a member from the server".to_string(),
                description_localizations: tr_de_loc(
                    "Bir üyeyi sunucudan yasakla",
                    "Ein Mitglied vom Server sperren",
                ),
                default_member_permissions: Some(Permissions::BAN_MEMBERS),
                dm_permission: Some(false),
                contexts: guild_ctx.clone(),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::User,
                        name: "user".to_string(),
                        description: "Member to ban".to_string(),
                        description_localizations: tr_de_loc(
                            "Yasaklanacak üye",
                            "Zu sperrendes Mitglied",
                        ),
                        required: true,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::Integer,
                        name: "rule_number".to_string(),
                        description: "Server rule number violated (from /rules)".to_string(),
                        description_localizations: tr_de_loc(
                            "İhlal edilen sunucu kuralı numarası (/rules)",
                            "Nummer der verletzten Serverregel (/rules)",
                        ),
                        required: true,
                        min_value: Some(1),
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "reason".to_string(),
                        description: "Additional reason for the ban".to_string(),
                        description_localizations: tr_de_loc(
                            "Yasaklama için ek sebep",
                            "Zusätzlicher Grund für die Sperre",
                        ),
                        required: false,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::Integer,
                        name: "delete_days".to_string(),
                        description: "Days of message history to delete (0-7)".to_string(),
                        description_localizations: tr_de_loc(
                            "Silinecek mesaj geçmişi günü (0-7)",
                            "Tage an Nachrichtenverlauf zum Löschen (0-7)",
                        ),
                        required: false,
                        min_value: Some(0),
                        max_value: Some(7),
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "duration".to_string(),
                        description: "Ban duration (e.g. 4d, 5h, 30m; omit for permanent)"
                            .to_string(),
                        description_localizations: tr_de_loc(
                            "Yasak süresi (örn. 4d, 5h, 30m; kalıcı için boş bırakın)",
                            "Sperrdauer (z. B. 4d, 5h, 30m; leer für dauerhaft)",
                        ),
                        required: false,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            Permissions::BAN_MEMBERS,
            move |client: Arc<dyn DiscordClient>, interaction: Interaction| {
                let svc = svc.clone();
                Box::pin(async move {
                    let deferred = defer_ephemeral(&client, &interaction).await;
                    let res = if let Some(data) = interaction.application_command_data() {
                        let mod_id = invoker_id(&interaction);
                        let target_id = data.get_user_id("user").unwrap_or_default().to_string();
                        let rule_number = data.get_int("rule_number").unwrap_or(0);
                        let reason = data.get_string("reason").unwrap_or_default().to_string();
                        let delete_days = data.get_int("delete_days").unwrap_or(0);
                        let duration = data.get_string("duration").unwrap_or_default().to_string();
                        svc.ban(
                            client.clone(),
                            &interaction.guild_id,
                            &mod_id,
                            &target_id,
                            rule_number,
                            &reason,
                            delete_days,
                            &duration,
                        )
                        .await
                    } else {
                        Err(service::ModerationError(
                            "target user is required".to_string(),
                        ))
                    };
                    reply_result_deferred(&client, &interaction, deferred, res).await;
                })
            },
        );
    }

    // /unban
    {
        let svc = svc.clone();
        router.register_command(
            CommandDef {
                name: "unban".to_string(),
                description: "Unban a user from the server".to_string(),
                description_localizations: tr_de_loc(
                    "Bir kullanıcının sunucu yasağını kaldır",
                    "Sperre eines Benutzers aufheben",
                ),
                default_member_permissions: Some(Permissions::BAN_MEMBERS),
                dm_permission: Some(false),
                contexts: guild_ctx.clone(),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::User,
                        name: "user".to_string(),
                        description: "User to unban".to_string(),
                        description_localizations: tr_de_loc(
                            "Yasağı kaldırılacak kullanıcı",
                            "Zu entsperrender Benutzer",
                        ),
                        required: true,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "reason".to_string(),
                        description: "Reason for unbanning the user".to_string(),
                        description_localizations: tr_de_loc(
                            "Yasağı kaldırma sebebi",
                            "Grund für die Entsperrung",
                        ),
                        required: false,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            Permissions::BAN_MEMBERS,
            move |client: Arc<dyn DiscordClient>, interaction: Interaction| {
                let svc = svc.clone();
                Box::pin(async move {
                    let deferred = defer_ephemeral(&client, &interaction).await;
                    let res = if let Some(data) = interaction.application_command_data() {
                        let mod_id = invoker_id(&interaction);
                        let target_id = data.get_user_id("user").unwrap_or_default().to_string();
                        let reason = data.get_string("reason").unwrap_or_default().to_string();
                        svc.unban(
                            client.clone(),
                            &interaction.guild_id,
                            &mod_id,
                            &target_id,
                            &reason,
                        )
                        .await
                    } else {
                        Err(service::ModerationError(
                            "target user is required".to_string(),
                        ))
                    };
                    reply_result_deferred(&client, &interaction, deferred, res).await;
                })
            },
        );
    }

    // /kick
    {
        let svc = svc.clone();
        router.register_command(
            CommandDef {
                name: "kick".to_string(),
                description: "Kick a member from the server".to_string(),
                description_localizations: tr_de_loc(
                    "Bir üyeyi sunucudan at",
                    "Ein Mitglied vom Server kicken",
                ),
                default_member_permissions: Some(Permissions::KICK_MEMBERS),
                dm_permission: Some(false),
                contexts: guild_ctx.clone(),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::User,
                        name: "user".to_string(),
                        description: "Member to kick".to_string(),
                        description_localizations: tr_de_loc(
                            "Sunucudan atılacak üye",
                            "Zu kickendes Mitglied",
                        ),
                        required: true,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::Integer,
                        name: "rule_number".to_string(),
                        description: "Server rule number violated (from /rules)".to_string(),
                        description_localizations: tr_de_loc(
                            "İhlal edilen sunucu kuralı numarası (/rules)",
                            "Nummer der verletzten Serverregel (/rules)",
                        ),
                        required: true,
                        min_value: Some(1),
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "reason".to_string(),
                        description: "Additional reason for the kick".to_string(),
                        description_localizations: tr_de_loc(
                            "Sunucudan atma için ek sebep",
                            "Zusätzlicher Grund für den Kick",
                        ),
                        required: false,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            Permissions::KICK_MEMBERS,
            move |client: Arc<dyn DiscordClient>, interaction: Interaction| {
                let svc = svc.clone();
                Box::pin(async move {
                    let deferred = defer_ephemeral(&client, &interaction).await;
                    let res = if let Some(data) = interaction.application_command_data() {
                        let mod_id = invoker_id(&interaction);
                        let target_id = data.get_user_id("user").unwrap_or_default().to_string();
                        let rule_number = data.get_int("rule_number").unwrap_or(0);
                        let reason = data.get_string("reason").unwrap_or_default().to_string();
                        svc.kick(
                            client.clone(),
                            &interaction.guild_id,
                            &mod_id,
                            &target_id,
                            rule_number,
                            &reason,
                        )
                        .await
                    } else {
                        Err(service::ModerationError(
                            "target user is required".to_string(),
                        ))
                    };
                    reply_result_deferred(&client, &interaction, deferred, res).await;
                })
            },
        );
    }

    // /timeout
    {
        let svc = svc.clone();
        router.register_command(
            CommandDef {
                name: "timeout".to_string(),
                description: "Timeout a member for a duration (e.g. 10m, 2h)".to_string(),
                description_localizations: tr_de_loc(
                    "Bir üyeyi belirli bir süre sustur (örn. 10m, 2h)",
                    "Ein Mitglied für eine bestimmte Dauer stummschalten (z. B. 10m, 2h)",
                ),
                default_member_permissions: Some(Permissions::MODERATE_MEMBERS),
                dm_permission: Some(false),
                contexts: guild_ctx.clone(),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::User,
                        name: "user".to_string(),
                        description: "Member to timeout".to_string(),
                        description_localizations: tr_de_loc(
                            "Susturulacak üye",
                            "Mitglied für Timeout",
                        ),
                        required: true,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "duration".to_string(),
                        description: "Timeout duration (e.g. 10m, 2h, 4d; max 28d)".to_string(),
                        description_localizations: tr_de_loc(
                            "Susturma süresi (örn. 10m, 2h, 4d; en fazla 28d)",
                            "Timeout-Dauer (z. B. 10m, 2h, 4d; max. 28d)",
                        ),
                        required: true,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::Integer,
                        name: "rule_number".to_string(),
                        description: "Server rule number violated (from /rules)".to_string(),
                        description_localizations: tr_de_loc(
                            "İhlal edilen sunucu kuralı numarası (/rules)",
                            "Nummer der verletzten Serverregel (/rules)",
                        ),
                        required: true,
                        min_value: Some(1),
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "reason".to_string(),
                        description: "Additional reason for the timeout".to_string(),
                        description_localizations: tr_de_loc(
                            "Susturma için ek sebep",
                            "Zusätzlicher Grund für das Timeout",
                        ),
                        required: false,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            Permissions::MODERATE_MEMBERS,
            move |client: Arc<dyn DiscordClient>, interaction: Interaction| {
                let svc = svc.clone();
                Box::pin(async move {
                    let deferred = defer_ephemeral(&client, &interaction).await;
                    let res = if let Some(data) = interaction.application_command_data() {
                        let mod_id = invoker_id(&interaction);
                        let target_id = data.get_user_id("user").unwrap_or_default().to_string();
                        let duration = data.get_string("duration").unwrap_or_default().to_string();
                        let rule_number = data.get_int("rule_number").unwrap_or(0);
                        let reason = data.get_string("reason").unwrap_or_default().to_string();
                        svc.timeout(
                            client.clone(),
                            &interaction.guild_id,
                            &mod_id,
                            &target_id,
                            &duration,
                            rule_number,
                            &reason,
                        )
                        .await
                    } else {
                        Err(service::ModerationError(
                            "target user is required".to_string(),
                        ))
                    };
                    reply_result_deferred(&client, &interaction, deferred, res).await;
                })
            },
        );
    }

    // /untimeout
    {
        let svc = svc.clone();
        router.register_command(
            CommandDef {
                name: "untimeout".to_string(),
                description: "Remove an active timeout from a member".to_string(),
                description_localizations: tr_de_loc(
                    "Bir üyenin aktif susturmasını kaldır",
                    "Aktives Timeout eines Mitglieds aufheben",
                ),
                default_member_permissions: Some(Permissions::MODERATE_MEMBERS),
                dm_permission: Some(false),
                contexts: guild_ctx.clone(),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::User,
                        name: "user".to_string(),
                        description: "Member whose timeout to remove".to_string(),
                        description_localizations: tr_de_loc(
                            "Susturması kaldırılacak üye",
                            "Mitglied, dessen Timeout aufgehoben wird",
                        ),
                        required: true,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "reason".to_string(),
                        description: "Reason for removing the timeout".to_string(),
                        description_localizations: tr_de_loc(
                            "Susturmayı kaldırma sebebi",
                            "Grund für die Aufhebung des Timeouts",
                        ),
                        required: false,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            Permissions::MODERATE_MEMBERS,
            move |client: Arc<dyn DiscordClient>, interaction: Interaction| {
                let svc = svc.clone();
                Box::pin(async move {
                    let deferred = defer_ephemeral(&client, &interaction).await;
                    let res = if let Some(data) = interaction.application_command_data() {
                        let mod_id = invoker_id(&interaction);
                        let target_id = data.get_user_id("user").unwrap_or_default().to_string();
                        let reason = data.get_string("reason").unwrap_or_default().to_string();
                        svc.untimeout(
                            client.clone(),
                            &interaction.guild_id,
                            &mod_id,
                            &target_id,
                            &reason,
                        )
                        .await
                    } else {
                        Err(service::ModerationError(
                            "target user is required".to_string(),
                        ))
                    };
                    reply_result_deferred(&client, &interaction, deferred, res).await;
                })
            },
        );
    }

    // /warn
    {
        let svc = svc.clone();
        router.register_command(
            CommandDef {
                name: "warn".to_string(),
                description: "Issue a warning to a member".to_string(),
                description_localizations: tr_de_loc(
                    "Bir üyeye uyarı ver",
                    "Ein Mitglied verwarnen",
                ),
                default_member_permissions: Some(Permissions::MODERATE_MEMBERS),
                dm_permission: Some(false),
                contexts: guild_ctx.clone(),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::User,
                        name: "user".to_string(),
                        description: "Member to warn".to_string(),
                        description_localizations: tr_de_loc(
                            "Uyarılacak üye",
                            "Zu verwarnendes Mitglied",
                        ),
                        required: true,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::Integer,
                        name: "rule_number".to_string(),
                        description: "Server rule number violated (from /rules)".to_string(),
                        description_localizations: tr_de_loc(
                            "İhlal edilen sunucu kuralı numarası (/rules)",
                            "Nummer der verletzten Serverregel (/rules)",
                        ),
                        required: true,
                        min_value: Some(1),
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "reason".to_string(),
                        description: "Additional reason for the warning".to_string(),
                        description_localizations: tr_de_loc(
                            "Uyarı için ek sebep",
                            "Zusätzlicher Grund für die Verwarnung",
                        ),
                        required: false,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            Permissions::MODERATE_MEMBERS,
            move |client: Arc<dyn DiscordClient>, interaction: Interaction| {
                let svc = svc.clone();
                Box::pin(async move {
                    let deferred = defer_ephemeral(&client, &interaction).await;
                    let res = if let Some(data) = interaction.application_command_data() {
                        let mod_id = invoker_id(&interaction);
                        let target_id = data.get_user_id("user").unwrap_or_default().to_string();
                        let rule_number = data.get_int("rule_number").unwrap_or(0);
                        let reason = data.get_string("reason").unwrap_or_default().to_string();
                        svc.warn(
                            client.clone(),
                            &interaction.guild_id,
                            &mod_id,
                            &target_id,
                            rule_number,
                            &reason,
                        )
                        .await
                    } else {
                        Err(service::ModerationError(
                            "target user is required".to_string(),
                        ))
                    };
                    reply_result_deferred(&client, &interaction, deferred, res).await;
                })
            },
        );
    }

    // /warnings
    {
        let svc = svc.clone();
        router.register_command(
            CommandDef {
                name: "warnings".to_string(),
                description: "List recent warnings for a member".to_string(),
                description_localizations: tr_de_loc(
                    "Bir üyenin son uyarılarını listele",
                    "Letzte Verwarnungen eines Mitglieds anzeigen",
                ),
                default_member_permissions: Some(Permissions::MODERATE_MEMBERS),
                dm_permission: Some(false),
                contexts: guild_ctx.clone(),
                options: vec![CommandOptionDef {
                    kind: CommandOptionType::User,
                    name: "user".to_string(),
                    description: "Member whose warnings to view".to_string(),
                    description_localizations: tr_de_loc(
                        "Uyarıları görüntülenecek üye",
                        "Mitglied, dessen Verwarnungen angezeigt werden",
                    ),
                    required: true,
                    ..Default::default()
                }],
                ..Default::default()
            },
            Permissions::MODERATE_MEMBERS,
            move |client: Arc<dyn DiscordClient>, interaction: Interaction| {
                let svc = svc.clone();
                Box::pin(async move {
                    let deferred = defer_ephemeral(&client, &interaction).await;
                    let res = if let Some(data) = interaction.application_command_data() {
                        let target_id = data.get_user_id("user").unwrap_or_default().to_string();
                        svc.list_warnings(&interaction.guild_id, &target_id).await
                    } else {
                        Err(service::ModerationError(
                            "target user is required".to_string(),
                        ))
                    };
                    reply_result_deferred(&client, &interaction, deferred, res).await;
                })
            },
        );
    }

    // /clear
    {
        let svc = svc.clone();
        router.register_command(
            CommandDef {
                name: "clear".to_string(),
                description: "Delete messages in this channel (defaults to 10)".to_string(),
                description_localizations: tr_de_loc(
                    "Bu kanaldaki mesajları sil (varsayılan: 10)",
                    "Nachrichten in diesem Kanal löschen (Standard: 10)",
                ),
                default_member_permissions: Some(Permissions::MANAGE_MESSAGES),
                dm_permission: Some(false),
                contexts: guild_ctx,
                options: vec![CommandOptionDef {
                    kind: CommandOptionType::Integer,
                    name: "number".to_string(),
                    description: "Number of messages to delete (1-100, default: 10)".to_string(),
                    description_localizations: tr_de_loc(
                        "Silinecek mesaj sayısı (1-100, varsayılan: 10)",
                        "Anzahl zu löschender Nachrichten (1-100, Standard: 10)",
                    ),
                    required: false,
                    min_value: Some(1),
                    max_value: Some(MAX_CLEAR_COUNT),
                    ..Default::default()
                }],
                ..Default::default()
            },
            Permissions::MANAGE_MESSAGES,
            move |client: Arc<dyn DiscordClient>, interaction: Interaction| {
                let svc = svc.clone();
                Box::pin(async move {
                    let deferred = defer_ephemeral(&client, &interaction).await;
                    let mod_id = invoker_id(&interaction);
                    let count = interaction
                        .application_command_data()
                        .and_then(|data| data.get_int("number"));
                    let res = svc
                        .clear_messages(
                            client.clone(),
                            &interaction.guild_id,
                            &interaction.channel_id,
                            &mod_id,
                            count,
                        )
                        .await;
                    reply_embed_deferred(&client, &interaction, deferred, res).await;
                })
            },
        );
    }

    svc
}

async fn reply_result_deferred(
    client: &Arc<dyn DiscordClient>,
    interaction: &Interaction,
    deferred: bool,
    res: Result<String, ModerationError>,
) {
    let locale = Locale::from_interaction(interaction);
    let raw = match res {
        Ok(msg) => msg,
        Err(err) => err.to_string(),
    };
    let text = localize_moderation_text(locale, &raw);
    reply_or_edit(client, interaction, deferred, &text).await;
}

async fn reply_embed_deferred(
    client: &Arc<dyn DiscordClient>,
    interaction: &Interaction,
    deferred: bool,
    res: Result<Embed, ModerationError>,
) {
    let locale = Locale::from_interaction(interaction);
    let embed = match res {
        Ok(embed) => localize_clear_embed(locale, embed),
        Err(err) => Embed {
            title: pick(
                locale,
                "Clear Failed",
                "Temizleme Başarısız",
                "Löschen fehlgeschlagen",
            )
            .to_string(),
            description: localize_moderation_text(locale, &err.to_string()),
            color: Some(0xED4245),
            ..Default::default()
        },
    };
    if deferred {
        if let Err(err) = client
            .interaction_response_edit_complex(
                interaction,
                InteractionResponseData {
                    embeds: vec![embed],
                    ..Default::default()
                },
            )
            .await
        {
            error!(error = %err, "failed to edit interaction response with embed");
        }
    } else {
        let resp = InteractionResponse {
            kind: InteractionResponseType::ChannelMessageWithSource,
            data: Some(InteractionResponseData {
                embeds: vec![embed],
                flags: EPHEMERAL_FLAG,
                ..Default::default()
            }),
        };
        if let Err(err) = client.interaction_respond(interaction, resp).await {
            error!(error = %err, "failed to send embed interaction response");
        }
    }
}

fn localize_moderation_text(locale: Locale, text: &str) -> String {
    if locale == Locale::En {
        return text.to_string();
    }
    if locale == Locale::De {
        return localize_moderation_text_de(text);
    }

    match text {
        "target user is required" => return "Hedef kullanıcı gereklidir.".to_string(),
        "you cannot target yourself or the bot" => {
            return "Kendinizi veya botu hedef alamazsınız.".to_string();
        }
        "duration must be positive and at most 28 days (e.g. 10m, 2h, 4d)" => {
            return "Süre pozitif olmalı ve en fazla 28 gün olmalıdır (örn. 10m, 2h, 4d)."
                .to_string();
        }
        "delete_days must be between 0 and 7" => {
            return "delete_days değeri 0 ile 7 arasında olmalıdır.".to_string();
        }
        "server context is required" => {
            return "Bu komut bir sunucu içinde kullanılmalıdır.".to_string();
        }
        "channel context is required" => return "Kanal bilgisi gereklidir.".to_string(),
        "bot lacks the Manage Messages permission in this channel" => {
            return "Botun bu kanalda Mesajları Yönet izni yok.".to_string();
        }
        "timed bans repository is not configured" => {
            return "Süreli yasak deposu yapılandırılmamış.".to_string();
        }
        "warnings repository is not configured" => {
            return "Uyarı deposu yapılandırılmamış.".to_string();
        }
        "rule_number is required and must be >= 1" => {
            return "rule_number gereklidir ve en az 1 olmalıdır.".to_string();
        }
        "rules repository is not configured" => {
            return "Kurallar deposu yapılandırılmamış.".to_string();
        }
        _ => {}
    }

    if let Some(rest) = text.strip_prefix("rule #") {
        if let Some(num) = rest.strip_suffix(
            " does not exist; use /rules view to see available rules or /rules-manage to create one",
        ) {
            return format!(
                "#{num} numaralı kural bulunamadı; mevcut kuralları görmek için /rules view veya oluşturmak için /rules-manage kullanın."
            );
        }
    }
    if let Some(rest) = text.strip_prefix("failed to verify rule #") {
        if let Some((num, err)) = rest.split_once(": ") {
            return format!("#{num} numaralı kural doğrulanamadı: {err}");
        }
        return format!("Kural doğrulanamadı: {rest}");
    }

    if let Some(max) = text.strip_prefix("number must be between 1 and ") {
        return format!("Sayı 1 ile {max} arasında olmalıdır.");
    }
    if let Some(target) = text
        .strip_prefix("No warnings found for ")
        .and_then(|s| s.strip_suffix('.'))
    {
        return format!("{target} için uyarı bulunamadı.");
    }
    if let Some(rest) = text.strip_prefix("Recent warnings for ") {
        if let Some((target, lines)) = rest.split_once(":\n") {
            return format!("{target} için son uyarılar:\n{lines}");
        }
    }
    if let Some(target) = text
        .strip_prefix("User ")
        .and_then(|s| s.strip_suffix(" is not currently banned."))
    {
        return format!("{target} şu anda yasaklı değil.");
    }
    if let Some(rest) = text.strip_prefix("Banned ") {
        return format!("Yasaklandı: {rest}");
    }
    if let Some(rest) = text.strip_prefix("Unbanned ") {
        return format!("Yasağı kaldırıldı: {rest}");
    }
    if let Some(rest) = text.strip_prefix("Kicked ") {
        return format!("Sunucudan atıldı: {rest}");
    }
    if let Some(rest) = text.strip_prefix("Timed out ") {
        return format!("Susturuldu: {rest}");
    }
    if let Some(rest) = text.strip_prefix("Removed timeout for ") {
        return format!("Susturma kaldırıldı: {rest}");
    }
    if let Some(rest) = text.strip_prefix("Warned ") {
        return format!("Uyarıldı: {rest}");
    }
    if let Some(rest) = text.strip_prefix("failed to ban user: ") {
        return format!("Kullanıcı yasaklanamadı: {rest}");
    }
    if let Some(rest) = text.strip_prefix("failed to unban user: ") {
        return format!("Kullanıcının yasağı kaldırılamadı: {rest}");
    }
    if let Some(rest) = text.strip_prefix("failed to kick user: ") {
        return format!("Kullanıcı sunucudan atılamadı: {rest}");
    }
    if let Some(rest) = text.strip_prefix("failed to timeout user: ") {
        return format!("Kullanıcı susturulamadı: {rest}");
    }
    if let Some(rest) = text.strip_prefix("failed to remove timeout: ") {
        return format!("Susturma kaldırılamadı: {rest}");
    }
    if let Some(rest) = text.strip_prefix("failed to record warning: ") {
        return format!("Uyarı kaydedilemedi: {rest}");
    }
    if let Some(rest) = text.strip_prefix("failed to fetch warnings: ") {
        return format!("Uyarılar getirilemedi: {rest}");
    }
    if let Some(rest) = text.strip_prefix("failed to fetch messages: ") {
        return format!("Mesajlar getirilemedi: {rest}");
    }
    if let Some(rest) = text.strip_prefix("failed to delete messages: ") {
        return format!("Mesajlar silinemedi: {rest}");
    }
    if let Some(rest) = text.strip_prefix("failed to verify bot permissions: ") {
        return format!("Bot izinleri doğrulanamadı: {rest}");
    }

    text.to_string()
}

fn localize_moderation_text_de(text: &str) -> String {
    match text {
        "target user is required" => return "Ein Zielbenutzer ist erforderlich.".to_string(),
        "you cannot target yourself or the bot" => {
            return "Du kannst dich nicht selbst oder den Bot auswählen.".to_string();
        }
        "duration must be positive and at most 28 days (e.g. 10m, 2h, 4d)" => {
            return "Die Dauer muss positiv und höchstens 28 Tage lang sein (z. B. 10m, 2h, 4d)."
                .to_string();
        }
        "delete_days must be between 0 and 7" => {
            return "delete_days muss zwischen 0 und 7 liegen.".to_string();
        }
        "server context is required" => {
            return "Dieser Befehl muss in einem Server verwendet werden.".to_string();
        }
        "channel context is required" => return "Kanalkontext ist erforderlich.".to_string(),
        "bot lacks the Manage Messages permission in this channel" => {
            return "Dem Bot fehlt in diesem Kanal die Berechtigung Nachrichten verwalten."
                .to_string();
        }
        "timed bans repository is not configured" => {
            return "Der Speicher für zeitlich begrenzte Sperren ist nicht konfiguriert."
                .to_string();
        }
        "warnings repository is not configured" => {
            return "Der Verwarnungsspeicher ist nicht konfiguriert.".to_string();
        }
        "rule_number is required and must be >= 1" => {
            return "rule_number ist erforderlich und muss mindestens 1 sein.".to_string();
        }
        "rules repository is not configured" => {
            return "Der Regelspeicher ist nicht konfiguriert.".to_string();
        }
        _ => {}
    }

    if let Some(rest) = text.strip_prefix("rule #") {
        if let Some(num) = rest.strip_suffix(
            " does not exist; use /rules view to see available rules or /rules-manage to create one",
        ) {
            return format!(
                "Regel #{num} existiert nicht; nutze /rules view für vorhandene Regeln oder /rules-manage zum Erstellen."
            );
        }
    }
    if let Some(rest) = text.strip_prefix("failed to verify rule #") {
        if let Some((num, err)) = rest.split_once(": ") {
            return format!("Regel #{num} konnte nicht geprüft werden: {err}");
        }
        return format!("Regel konnte nicht geprüft werden: {rest}");
    }

    if let Some(max) = text.strip_prefix("number must be between 1 and ") {
        return format!("Die Zahl muss zwischen 1 und {max} liegen.");
    }
    if let Some(target) = text
        .strip_prefix("No warnings found for ")
        .and_then(|s| s.strip_suffix('.'))
    {
        return format!("Keine Verwarnungen für {target} gefunden.");
    }
    if let Some(rest) = text.strip_prefix("Recent warnings for ") {
        if let Some((target, lines)) = rest.split_once(":\n") {
            return format!("Letzte Verwarnungen für {target}:\n{lines}");
        }
    }
    if let Some(target) = text
        .strip_prefix("User ")
        .and_then(|s| s.strip_suffix(" is not currently banned."))
    {
        return format!("{target} ist derzeit nicht gesperrt.");
    }
    if let Some(rest) = text.strip_prefix("Banned ") {
        return format!("Gesperrt: {rest}");
    }
    if let Some(rest) = text.strip_prefix("Unbanned ") {
        return format!("Entsperrt: {rest}");
    }
    if let Some(rest) = text.strip_prefix("Kicked ") {
        return format!("Gekickt: {rest}");
    }
    if let Some(rest) = text.strip_prefix("Timed out ") {
        return format!("Timeout vergeben: {rest}");
    }
    if let Some(rest) = text.strip_prefix("Removed timeout for ") {
        return format!("Timeout entfernt: {rest}");
    }
    if let Some(rest) = text.strip_prefix("Warned ") {
        return format!("Verwarnt: {rest}");
    }
    if let Some(rest) = text.strip_prefix("failed to ban user: ") {
        return format!("Benutzer konnte nicht gesperrt werden: {rest}");
    }
    if let Some(rest) = text.strip_prefix("failed to unban user: ") {
        return format!("Sperre konnte nicht aufgehoben werden: {rest}");
    }
    if let Some(rest) = text.strip_prefix("failed to kick user: ") {
        return format!("Benutzer konnte nicht gekickt werden: {rest}");
    }
    if let Some(rest) = text.strip_prefix("failed to timeout user: ") {
        return format!("Timeout konnte nicht vergeben werden: {rest}");
    }
    if let Some(rest) = text.strip_prefix("failed to remove timeout: ") {
        return format!("Timeout konnte nicht entfernt werden: {rest}");
    }
    if let Some(rest) = text.strip_prefix("failed to record warning: ") {
        return format!("Verwarnung konnte nicht gespeichert werden: {rest}");
    }
    if let Some(rest) = text.strip_prefix("failed to fetch warnings: ") {
        return format!("Verwarnungen konnten nicht geladen werden: {rest}");
    }
    if let Some(rest) = text.strip_prefix("failed to fetch messages: ") {
        return format!("Nachrichten konnten nicht geladen werden: {rest}");
    }
    if let Some(rest) = text.strip_prefix("failed to delete messages: ") {
        return format!("Nachrichten konnten nicht gelöscht werden: {rest}");
    }
    if let Some(rest) = text.strip_prefix("failed to verify bot permissions: ") {
        return format!("Bot-Berechtigungen konnten nicht geprüft werden: {rest}");
    }

    text.to_string()
}

fn localize_clear_embed(locale: Locale, mut embed: Embed) -> Embed {
    if locale == Locale::En {
        return embed;
    }
    if locale == Locale::De {
        if embed.title == "Messages Cleared" {
            embed.title = "Nachrichten gelöscht".to_string();
        }
        if let Some(ch) = embed
            .description
            .strip_prefix("No messages were found to delete in ")
            .and_then(|s| s.strip_suffix('.'))
        {
            embed.description = format!("In {ch} wurden keine Nachrichten zum Löschen gefunden.");
        } else if let Some(rest) = embed.description.strip_prefix("Deleted **") {
            if let Some((count, ch_rest)) = rest.split_once("** message(s) in ") {
                let ch = ch_rest.trim_end_matches('.');
                embed.description = format!("**{count}** Nachricht(en) in {ch} gelöscht.");
            }
        }
        for field in &mut embed.fields {
            field.name = match field.name.as_str() {
                "Channel" => "Kanal".to_string(),
                "Deleted" => "Gelöscht".to_string(),
                "Moderator" => "Moderator".to_string(),
                _ => field.name.clone(),
            };
        }
        return embed;
    }
    if embed.title == "Messages Cleared" {
        embed.title = "Mesajlar Temizlendi".to_string();
    }
    if let Some(ch) = embed
        .description
        .strip_prefix("No messages were found to delete in ")
        .and_then(|s| s.strip_suffix('.'))
    {
        embed.description = format!("{ch} kanalında silinecek mesaj bulunamadı.");
    } else if let Some(rest) = embed.description.strip_prefix("Deleted **") {
        if let Some((count, ch_rest)) = rest.split_once("** message(s) in ") {
            let ch = ch_rest.trim_end_matches('.');
            embed.description = format!("{ch} kanalında **{count}** mesaj silindi.");
        }
    }
    for field in &mut embed.fields {
        field.name = match field.name.as_str() {
            "Channel" => "Kanal".to_string(),
            "Deleted" => "Silinen".to_string(),
            "Moderator" => "Moderatör".to_string(),
            _ => field.name.clone(),
        };
    }
    embed
}
