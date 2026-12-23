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
                default_member_permissions: Some(Permissions::BAN_MEMBERS),
                dm_permission: Some(false),
                contexts: guild_ctx.clone(),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::User,
                        name: "user".to_string(),
                        description: "Member to ban".to_string(),
                        required: true,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::Integer,
                        name: "rule_number".to_string(),
                        description: "Server rule number violated (from /rules)".to_string(),
                        required: true,
                        min_value: Some(1),
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "reason".to_string(),
                        description: "Additional reason for the ban".to_string(),
                        required: false,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::Integer,
                        name: "delete_days".to_string(),
                        description: "Days of message history to delete (0-7)".to_string(),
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
                default_member_permissions: Some(Permissions::BAN_MEMBERS),
                dm_permission: Some(false),
                contexts: guild_ctx.clone(),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::User,
                        name: "user".to_string(),
                        description: "User to unban".to_string(),
                        required: true,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "reason".to_string(),
                        description: "Reason for unbanning the user".to_string(),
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
                default_member_permissions: Some(Permissions::KICK_MEMBERS),
                dm_permission: Some(false),
                contexts: guild_ctx.clone(),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::User,
                        name: "user".to_string(),
                        description: "Member to kick".to_string(),
                        required: true,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::Integer,
                        name: "rule_number".to_string(),
                        description: "Server rule number violated (from /rules)".to_string(),
                        required: true,
                        min_value: Some(1),
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "reason".to_string(),
                        description: "Additional reason for the kick".to_string(),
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
                default_member_permissions: Some(Permissions::MODERATE_MEMBERS),
                dm_permission: Some(false),
                contexts: guild_ctx.clone(),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::User,
                        name: "user".to_string(),
                        description: "Member to timeout".to_string(),
                        required: true,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "duration".to_string(),
                        description: "Timeout duration (e.g. 10m, 2h, 4d; max 28d)".to_string(),
                        required: true,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::Integer,
                        name: "rule_number".to_string(),
                        description: "Server rule number violated (from /rules)".to_string(),
                        required: true,
                        min_value: Some(1),
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "reason".to_string(),
                        description: "Additional reason for the timeout".to_string(),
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
                default_member_permissions: Some(Permissions::MODERATE_MEMBERS),
                dm_permission: Some(false),
                contexts: guild_ctx.clone(),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::User,
                        name: "user".to_string(),
                        description: "Member whose timeout to remove".to_string(),
                        required: true,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "reason".to_string(),
                        description: "Reason for removing the timeout".to_string(),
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
                default_member_permissions: Some(Permissions::MODERATE_MEMBERS),
                dm_permission: Some(false),
                contexts: guild_ctx.clone(),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::User,
                        name: "user".to_string(),
                        description: "Member to warn".to_string(),
                        required: true,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::Integer,
                        name: "rule_number".to_string(),
                        description: "Server rule number violated (from /rules)".to_string(),
                        required: true,
                        min_value: Some(1),
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "reason".to_string(),
                        description: "Additional reason for the warning".to_string(),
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
                default_member_permissions: Some(Permissions::MODERATE_MEMBERS),
                dm_permission: Some(false),
                contexts: guild_ctx.clone(),
                options: vec![CommandOptionDef {
                    kind: CommandOptionType::User,
                    name: "user".to_string(),
                    description: "Member whose warnings to view".to_string(),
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
                default_member_permissions: Some(Permissions::MANAGE_MESSAGES),
                dm_permission: Some(false),
                contexts: guild_ctx,
                options: vec![CommandOptionDef {
                    kind: CommandOptionType::Integer,
                    name: "number".to_string(),
                    description: "Number of messages to delete (1-100, default: 10)".to_string(),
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
    let text = match res {
        Ok(msg) => msg,
        Err(err) => err.to_string(),
    };
    reply_or_edit(client, interaction, deferred, &text).await;
}

async fn reply_embed_deferred(
    client: &Arc<dyn DiscordClient>,
    interaction: &Interaction,
    deferred: bool,
    res: Result<Embed, ModerationError>,
) {
    let embed = match res {
        Ok(embed) => embed,
        Err(err) => Embed {
            title: "Clear Failed".to_string(),
            description: err.to_string(),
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
