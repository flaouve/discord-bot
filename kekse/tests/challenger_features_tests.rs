mod common;

use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use common::{open_memory_db, FakeClient};
use kekse_bot::bot::client::{DiscordClient, DiscordError};
use kekse_bot::bot::embed::{parse_hex_color, truncate_runes, DEFAULT_EMBED_COLOR};
use kekse_bot::bot::permissions::{
    is_dangerous_role_permission, is_valid_snowflake, validate_assignable_role,
    DANGEROUS_ROLE_PERMISSIONS,
};
use kekse_bot::bot::router::Router;
use kekse_bot::bot::serenity_adapter::{
    from_serenity_interaction, from_serenity_member, from_serenity_user, to_serenity_action_row,
    to_serenity_command, to_serenity_embed, to_serenity_interaction_response, SerenityAdapter,
};
use kekse_bot::bot::types::{
    ActionRow, ApplicationCommandData, AutocompleteChoice, ButtonStyle, ChannelType, CommandChoice,
    CommandDef, CommandOption, CommandOptionDef, CommandOptionType, CommandOptionValue, Component,
    Embed, EmbedField, EmbedFooter, EmbedThumbnail, Interaction, InteractionContextType,
    InteractionData, InteractionResponse, InteractionResponseData, InteractionResponseType,
    InteractionType, Member, Message, MessageComponentData, ModalInputValue, ModalSubmitData,
    Permissions, RoleInfo, SelectMenuKind, SelectOption, TextInputStyle, User, EPHEMERAL_FLAG,
};
use kekse_bot::onboarding;
use kekse_bot::rules;
use kekse_bot::setup;
use kekse_bot::store::{
    all_categories, all_events, GuildRepo, GuildSettings, LogRepo, RoutingMode, RuleRepo,
};
use serenity::all::{
    ChannelId, ChannelType as SChannelType, Guild, GuildChannel, GuildCreateEvent, GuildId,
    Interaction as SInteraction, Member as SMember, Permissions as SPermissions, ReadyEvent, Role,
    RoleId, User as SUser, UserId,
};
use serenity::cache::{Cache, CacheUpdate};

fn make_full_router() -> (
    Router,
    Arc<GuildRepo>,
    Arc<RuleRepo>,
    Arc<LogRepo>,
    Arc<FakeClient>,
) {
    let db = open_memory_db();
    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let rules_repo = Arc::new(RuleRepo::new(db.clone()));
    let logs = Arc::new(LogRepo::new(db));
    let router = Router::new();
    onboarding::register(&router, guilds.clone());
    rules::register(&router, rules_repo.clone(), guilds.clone());
    setup::register_with_logs(&router, guilds.clone(), Some(logs.clone()), "Kekse");

    let client = Arc::new(FakeClient::new("100000000000000001"));
    {
        let mut st = client.state.lock().unwrap();
        st.guild_names
            .insert("900000000000000001".to_string(), "Test Guild".to_string());
        st.channel_guilds
            .insert("ch-1".to_string(), Ok("900000000000000001".to_string()));
        st.guild_owners.insert(
            "900000000000000001".to_string(),
            "800000000000000001".to_string(),
        );
        st.member_positions.insert(
            (
                "900000000000000001".to_string(),
                "100000000000000001".to_string(),
            ),
            Ok((100, true)),
        );
        st.member_positions.insert(
            (
                "900000000000000001".to_string(),
                "700000000000000001".to_string(),
            ),
            Ok((50, false)),
        );
    }
    (router, guilds, rules_repo, logs, client)
}

fn assert_strict_discord_response_bounds(label: &str, resp: &InteractionResponse) {
    let data = resp
        .data
        .as_ref()
        .unwrap_or_else(|| panic!("{label}: missing response data"));

    if resp.kind == InteractionResponseType::Modal {
        assert!(
            data.title.chars().count() <= 45,
            "{label}: modal title exceeds 45 chars: {}",
            data.title.chars().count()
        );
        assert!(
            data.custom_id.chars().count() <= 100,
            "{label}: modal custom_id exceeds 100 chars: {}",
            data.custom_id.chars().count()
        );
        assert!(
            data.components.len() <= 5,
            "{label}: modal rows {} > 5",
            data.components.len()
        );
        for (r_idx, row) in data.components.iter().enumerate() {
            for comp in &row.components {
                if let Component::TextInput {
                    custom_id,
                    label: ti_label,
                    placeholder,
                    value,
                    ..
                } = comp
                {
                    assert!(
                        ti_label.chars().count() <= 45,
                        "{label} row {r_idx}: text input label {:?} exceeds 45 chars ({})",
                        ti_label,
                        ti_label.chars().count()
                    );
                    assert!(
                        custom_id.chars().count() <= 100,
                        "{label} row {r_idx}: text input custom_id exceeds 100 chars"
                    );
                    assert!(
                        placeholder.chars().count() <= 100,
                        "{label} row {r_idx}: text input placeholder exceeds 100 chars"
                    );
                    assert!(
                        value.chars().count() <= 4000,
                        "{label} row {r_idx}: text input value exceeds 4000 chars"
                    );
                }
            }
        }
        return;
    }

    assert!(
        data.components.len() <= 5,
        "{label}: action rows {} > 5",
        data.components.len()
    );
    for (r_idx, row) in data.components.iter().enumerate() {
        assert!(
            row.components.len() <= 5,
            "{label} row {r_idx}: components {} > 5",
            row.components.len()
        );
        for comp in &row.components {
            match comp {
                Component::Button {
                    custom_id,
                    label: btn_label,
                    ..
                } => {
                    assert!(
                        custom_id.chars().count() <= 100,
                        "{label} row {r_idx}: button custom_id {:?} exceeds 100 chars",
                        custom_id
                    );
                    assert!(
                        btn_label.chars().count() <= 80,
                        "{label} row {r_idx}: button label {:?} exceeds 80 chars",
                        btn_label
                    );
                }
                Component::SelectMenu {
                    custom_id,
                    placeholder,
                    options,
                    ..
                } => {
                    assert!(
                        custom_id.chars().count() <= 100,
                        "{label} row {r_idx}: select custom_id {:?} exceeds 100 chars",
                        custom_id
                    );
                    assert!(
                        placeholder.chars().count() <= 100,
                        "{label} row {r_idx}: select placeholder {:?} exceeds 100 chars",
                        placeholder
                    );
                    assert!(
                        options.len() <= 25,
                        "{label} row {r_idx}: select options {} > 25",
                        options.len()
                    );
                    for opt in options {
                        assert!(
                            opt.label.chars().count() <= 100,
                            "{label} row {r_idx}: option label {:?} exceeds 100 chars",
                            opt.label
                        );
                        assert!(
                            opt.value.chars().count() <= 100,
                            "{label} row {r_idx}: option value {:?} exceeds 100 chars",
                            opt.value
                        );
                        assert!(
                            opt.description.chars().count() <= 100,
                            "{label} row {r_idx}: option description {:?} exceeds 100 chars",
                            opt.description
                        );
                    }
                }
                Component::TextInput { .. } => {}
            }
        }
    }

    for (e_idx, e) in data.embeds.iter().enumerate() {
        assert_strict_embed_bounds(&format!("{label} embed[{e_idx}]"), e);
    }
}

fn assert_strict_embed_bounds(label: &str, e: &Embed) {
    assert!(
        e.title.chars().count() <= 256,
        "{label}: title {} chars > 256",
        e.title.chars().count()
    );
    assert!(
        e.description.chars().count() <= 4096,
        "{label}: description {} chars > 4096",
        e.description.chars().count()
    );
    assert!(
        e.fields.len() <= 25,
        "{label}: fields {} > 25",
        e.fields.len()
    );
    let mut total_chars = e.title.chars().count() + e.description.chars().count();
    let mut total_bytes = e.title.len() + e.description.len();
    for (i, f) in e.fields.iter().enumerate() {
        assert!(
            f.name.chars().count() <= 256,
            "{label}: field[{i}].name {} chars > 256",
            f.name.chars().count()
        );
        assert!(
            f.value.chars().count() <= 1024,
            "{label}: field[{i}].value {} chars > 1024",
            f.value.chars().count()
        );
        total_chars += f.name.chars().count() + f.value.chars().count();
        total_bytes += f.name.len() + f.value.len();
    }
    if let Some(footer) = &e.footer {
        assert!(
            footer.text.chars().count() <= 2048,
            "{label}: footer {} chars > 2048",
            footer.text.chars().count()
        );
        total_chars += footer.text.chars().count();
        total_bytes += footer.text.len();
    }
    assert!(
        total_chars <= 6000,
        "{label}: total embed chars {total_chars} > 6000 (bytes={total_bytes})"
    );
}

#[tokio::test]
async fn challenger_router_and_dm_safety() {
    let (router, _, _, _, client) = make_full_router();
    let ac_calls = Arc::new(AtomicUsize::new(0));
    let ac_clone = ac_calls.clone();
    router.register_autocomplete_with_perm(
        "settings",
        Permissions::MANAGE_GUILD,
        true,
        move |_, _| {
            let ac = ac_clone.clone();
            Box::pin(async move {
                ac.fetch_add(1, Ordering::SeqCst);
            })
        },
    );

    // 1. DM /help succeeds ephemerally even with empty guild_id and member=None
    router
        .handle_interaction(
            client.clone(),
            Interaction {
                id: "int-dm-help".to_string(),
                kind: InteractionType::ApplicationCommand,
                guild_id: String::new(),
                channel_id: "dm-1".to_string(),
                member: None,
                user: Some(User {
                    id: "5001".to_string(),
                    ..Default::default()
                }),
                data: InteractionData::ApplicationCommand(ApplicationCommandData {
                    name: "help".to_string(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    let resps = client.responses();
    assert_eq!(resps.len(), 1);
    let help_data = resps[0].resp.data.as_ref().unwrap();
    assert_eq!(help_data.flags, EPHEMERAL_FLAG);
    assert_eq!(help_data.embeds.len(), 1);
    assert_eq!(help_data.embeds[0].title, "Kekse Help");

    // 2. DM /settings (empty guild_id, member=None) rejected
    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::ApplicationCommand,
                guild_id: String::new(),
                member: None,
                user: Some(User {
                    id: "5001".to_string(),
                    ..Default::default()
                }),
                data: InteractionData::ApplicationCommand(ApplicationCommandData {
                    name: "settings".to_string(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    assert_eq!(
        client
            .responses()
            .last()
            .unwrap()
            .resp
            .data
            .as_ref()
            .unwrap()
            .content,
        "This command can only be used inside a server."
    );

    // 3. Guild command with guild_id set but member=None also rejected
    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::ApplicationCommand,
                guild_id: "900000000000000001".to_string(),
                member: None,
                data: InteractionData::ApplicationCommand(ApplicationCommandData {
                    name: "settings".to_string(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    assert_eq!(
        client
            .responses()
            .last()
            .unwrap()
            .resp
            .data
            .as_ref()
            .unwrap()
            .content,
        "This command can only be used inside a server."
    );

    // 4. DM component and guild component with missing member
    for (guild_id, member) in [
        ("", None),
        (
            "",
            Some(Member {
                permissions: Permissions::ADMINISTRATOR,
                ..Default::default()
            }),
        ),
        ("900000000000000001", None),
    ] {
        router
            .handle_interaction(
                client.clone(),
                Interaction {
                    kind: InteractionType::MessageComponent,
                    guild_id: guild_id.to_string(),
                    member,
                    data: InteractionData::MessageComponent(MessageComponentData {
                        custom_id: "settings_ui:nav:overview".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            )
            .await;
        assert_eq!(
            client
                .responses()
                .last()
                .unwrap()
                .resp
                .data
                .as_ref()
                .unwrap()
                .content,
            "This interaction can only be used inside a server."
        );
    }

    // 5. DM modal and guild modal with missing member
    for (guild_id, member) in [("", None), ("900000000000000001", None)] {
        router
            .handle_interaction(
                client.clone(),
                Interaction {
                    kind: InteractionType::ModalSubmit,
                    guild_id: guild_id.to_string(),
                    member,
                    data: InteractionData::ModalSubmit(ModalSubmitData {
                        custom_id: "settings_modal:appearance".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            )
            .await;
        assert_eq!(
            client
                .responses()
                .last()
                .unwrap()
                .resp
                .data
                .as_ref()
                .unwrap()
                .content,
            "This form can only be submitted inside a server."
        );
    }

    // 6. Autocomplete in DM or without permission must not invoke handler
    for (guild_id, member) in [
        ("", None),
        ("900000000000000001", None),
        (
            "900000000000000001",
            Some(Member {
                permissions: Permissions::SEND_MESSAGES,
                ..Default::default()
            }),
        ),
    ] {
        router
            .handle_interaction(
                client.clone(),
                Interaction {
                    kind: InteractionType::Autocomplete,
                    guild_id: guild_id.to_string(),
                    member,
                    data: InteractionData::Autocomplete(ApplicationCommandData {
                        name: "settings".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            )
            .await;
    }
    assert_eq!(ac_calls.load(Ordering::SeqCst), 0);

    // 7. Unknown command, unknown component, unknown modal, unknown autocomplete
    let before = client.responses().len();
    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::ApplicationCommand,
                guild_id: "900000000000000001".to_string(),
                member: Some(Member::default()),
                data: InteractionData::ApplicationCommand(ApplicationCommandData {
                    name: "nonexistent_cmd".to_string(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    assert_eq!(client.responses().len(), before + 1);
    assert_eq!(
        client.responses()[before]
            .resp
            .data
            .as_ref()
            .unwrap()
            .content,
        "Unknown command."
    );

    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::MessageComponent,
                guild_id: "900000000000000001".to_string(),
                member: Some(Member::default()),
                data: InteractionData::MessageComponent(MessageComponentData {
                    custom_id: "unknown_prefix:123".to_string(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    assert_eq!(client.responses().len(), before + 1);

    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::ModalSubmit,
                guild_id: "900000000000000001".to_string(),
                member: Some(Member::default()),
                data: InteractionData::ModalSubmit(ModalSubmitData {
                    custom_id: "unknown_modal:123".to_string(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    assert_eq!(client.responses().len(), before + 2);
    assert_eq!(
        client.responses()[before + 1]
            .resp
            .data
            .as_ref()
            .unwrap()
            .content,
        "Unknown modal."
    );

    // 8. Missing permissions on components and modals
    for comp_id in [
        "settings_ui:nav:overview",
        "settings_log:mode:moderation:mod_ban",
        "setup_wiz:step:2",
        "rules_ui:add_modal",
    ] {
        router
            .handle_interaction(
                client.clone(),
                Interaction {
                    kind: InteractionType::MessageComponent,
                    guild_id: "900000000000000001".to_string(),
                    member: Some(Member {
                        permissions: Permissions::SEND_MESSAGES,
                        user: Some(User {
                            id: "5002".to_string(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    }),
                    data: InteractionData::MessageComponent(MessageComponentData {
                        custom_id: comp_id.to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            )
            .await;
        assert_eq!(
            client
                .responses()
                .last()
                .unwrap()
                .resp
                .data
                .as_ref()
                .unwrap()
                .content,
            "You do not have permission to use this control."
        );
    }

    for modal_id in [
        "settings_modal:appearance",
        "setup_wiz_modal:profile",
        "rules_modal:add",
    ] {
        router
            .handle_interaction(
                client.clone(),
                Interaction {
                    kind: InteractionType::ModalSubmit,
                    guild_id: "900000000000000001".to_string(),
                    member: Some(Member {
                        permissions: Permissions::SEND_MESSAGES,
                        user: Some(User {
                            id: "5002".to_string(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    }),
                    data: InteractionData::ModalSubmit(ModalSubmitData {
                        custom_id: modal_id.to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            )
            .await;
        assert_eq!(
            client
                .responses()
                .last()
                .unwrap()
                .resp
                .data
                .as_ref()
                .unwrap()
                .content,
            "You do not have permission to submit this form."
        );
    }
}

#[tokio::test]
async fn challenger_snowflake_and_role_safety() {
    // 1. Snowflake boundary checks
    assert!(!is_valid_snowflake(""));
    assert!(!is_valid_snowflake("0"));
    assert!(!is_valid_snowflake("000"));
    assert!(is_valid_snowflake("1"));
    assert!(is_valid_snowflake("18446744073709551615")); // u64::MAX (20 digits)
    assert!(!is_valid_snowflake("18446744073709551616")); // u64::MAX + 1
    assert!(!is_valid_snowflake("100000000000000000000")); // 21 digits
    assert!(!is_valid_snowflake("000000000000000000001")); // 21 digits with leading zeros
    assert!(!is_valid_snowflake("-123"));
    assert!(!is_valid_snowflake(" 123"));
    assert!(!is_valid_snowflake("123 "));
    assert!(!is_valid_snowflake("0x123"));
    assert!(!is_valid_snowflake("1_000"));
    // Leading '+' MUST be rejected (Discord snowflakes are strictly digits; Go strconv.ParseUint rejects '+').
    assert!(
        !is_valid_snowflake("+123456"),
        "leading '+' must NOT be accepted as a valid snowflake"
    );
    assert!(
        !is_valid_snowflake("+1"),
        "leading '+' must NOT be accepted as a valid snowflake"
    );

    let (router, _, _, _, client) = make_full_router();
    let guild_id = "900000000000000001";
    let invoker = "700000000000000001";

    // Leading '+' in /rolemenu and role_toggle: must be rejected
    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::ApplicationCommand,
                guild_id: guild_id.to_string(),
                channel_id: "ch-1".to_string(),
                member: Some(Member {
                    permissions: Permissions::MANAGE_ROLES,
                    user: Some(User {
                        id: invoker.to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                data: InteractionData::ApplicationCommand(ApplicationCommandData {
                    name: "rolemenu".to_string(),
                    options: vec![CommandOption {
                        name: "roles".to_string(),
                        value: CommandOptionValue::String("+200000000000000001".to_string()),
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    assert!(
        client.complex_messages().is_empty(),
        "leading '+' role ID must be rejected in /rolemenu"
    );

    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::MessageComponent,
                guild_id: guild_id.to_string(),
                member: Some(Member {
                    user: Some(User {
                        id: "5001".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                data: InteractionData::MessageComponent(MessageComponentData {
                    custom_id: "role_toggle:+200000000000000001".to_string(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    assert!(
        client.role_adds().is_empty(),
        "leading '+' role ID must be rejected in role_toggle:"
    );

    // 2. @everyone (role_id == guild_id) rejected
    let err = validate_assignable_role(client.as_ref(), guild_id, invoker, guild_id)
        .await
        .unwrap_err();
    assert!(err.contains("@everyone"), "got {err:?}");

    // 3. Managed role rejected
    client.state.lock().unwrap().roles.insert(
        (guild_id.to_string(), "300000000000000001".to_string()),
        Ok(RoleInfo {
            id: "300000000000000001".to_string(),
            name: "Bot Role".to_string(),
            position: 1,
            managed: true,
            permissions: 0,
        }),
    );
    let err = validate_assignable_role(client.as_ref(), guild_id, invoker, "300000000000000001")
        .await
        .unwrap_err();
    assert!(err.contains("managed"), "got {err:?}");

    // 4. Every individual DANGEROUS_ROLE_PERMISSIONS bit rejected
    let dangerous_bits = [
        ("ADMINISTRATOR", Permissions::ADMINISTRATOR),
        ("MANAGE_GUILD", Permissions::MANAGE_GUILD),
        ("MANAGE_ROLES", Permissions::MANAGE_ROLES),
        ("BAN_MEMBERS", Permissions::BAN_MEMBERS),
        ("KICK_MEMBERS", Permissions::KICK_MEMBERS),
        ("MANAGE_CHANNELS", Permissions::MANAGE_CHANNELS),
        ("MANAGE_WEBHOOKS", Permissions::MANAGE_WEBHOOKS),
        ("MENTION_EVERYONE", Permissions::MENTION_EVERYONE),
        ("MODERATE_MEMBERS", Permissions::MODERATE_MEMBERS),
    ];
    let mut combined = 0u64;
    for (idx, (name, bit)) in dangerous_bits.iter().enumerate() {
        combined |= *bit;
        assert!(
            is_dangerous_role_permission(*bit),
            "bit {name} should be dangerous"
        );
        let rid = format!("40000000000000000{}", idx + 1);
        client.state.lock().unwrap().roles.insert(
            (guild_id.to_string(), rid.clone()),
            Ok(RoleInfo {
                id: rid.clone(),
                name: name.to_string(),
                position: 1,
                managed: false,
                permissions: *bit,
            }),
        );
        let err = validate_assignable_role(client.as_ref(), guild_id, invoker, &rid)
            .await
            .unwrap_err();
        assert!(
            err.contains("privileged permissions"),
            "expected privileged permissions rejection for {name}, got {err:?}"
        );

        // Also test role_toggle: rejects dangerous role
        let adds_before = client.role_adds().len();
        router
            .handle_interaction(
                client.clone(),
                Interaction {
                    kind: InteractionType::MessageComponent,
                    guild_id: guild_id.to_string(),
                    member: Some(Member {
                        user: Some(User {
                            id: "5001".to_string(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    }),
                    data: InteractionData::MessageComponent(MessageComponentData {
                        custom_id: format!("role_toggle:{rid}"),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            )
            .await;
        assert_eq!(
            client.role_adds().len(),
            adds_before,
            "role_toggle must reject {name}"
        );
    }
    assert_eq!(combined, DANGEROUS_ROLE_PERMISSIONS);

    // Safe permissions allowed
    let safe_perms =
        Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES | Permissions::EMBED_LINKS;
    assert!(!is_dangerous_role_permission(safe_perms));
    client.state.lock().unwrap().roles.insert(
        (guild_id.to_string(), "499999999999999999".to_string()),
        Ok(RoleInfo {
            id: "499999999999999999".to_string(),
            name: "Member".to_string(),
            position: 1,
            managed: false,
            permissions: safe_perms,
        }),
    );
    assert!(
        validate_assignable_role(client.as_ref(), guild_id, invoker, "499999999999999999")
            .await
            .is_ok()
    );

    // 5. Forged role_toggle: custom IDs not present in message components
    for forged_id in [
        "role_toggle:499999999999999999",
        "role_toggle:",
        "role_toggle:0",
    ] {
        let adds_before = client.role_adds().len();
        router
            .handle_interaction(
                client.clone(),
                Interaction {
                    kind: InteractionType::MessageComponent,
                    guild_id: guild_id.to_string(),
                    member: Some(Member {
                        user: Some(User {
                            id: "5001".to_string(),
                            ..Default::default()
                        }),
                        ..Default::default()
                    }),
                    message: Some(Message {
                        components: vec![ActionRow {
                            components: vec![
                                Component::Button {
                                    custom_id: "role_toggle:1001".to_string(),
                                    label: "Role 1001".to_string(),
                                    style: ButtonStyle::Primary,
                                    disabled: false,
                                    url: None,
                                },
                                Component::SelectMenu {
                                    kind: SelectMenuKind::String,
                                    custom_id: "role_toggle:499999999999999999".to_string(),
                                    placeholder: "fake".to_string(),
                                    min_values: None,
                                    max_values: None,
                                    options: vec![],
                                    channel_types: vec![],
                                    disabled: false,
                                },
                            ],
                        }],
                        ..Default::default()
                    }),
                    data: InteractionData::MessageComponent(MessageComponentData {
                        custom_id: forged_id.to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            )
            .await;
        assert_eq!(
            client.role_adds().len(),
            adds_before,
            "forged button {forged_id:?} must not add role"
        );
    }

    // 6. >25 roles in /rolemenu rejected; exactly 25 roles (even with duplicates) succeeds across 5 rows
    let roles_26: Vec<String> = (1..=26)
        .map(|n| format!("6000000000000000{n:02}"))
        .collect();
    let complexes_before = client.complex_messages().len();
    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::ApplicationCommand,
                guild_id: guild_id.to_string(),
                channel_id: "ch-1".to_string(),
                member: Some(Member {
                    permissions: Permissions::MANAGE_ROLES,
                    user: Some(User {
                        id: invoker.to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                data: InteractionData::ApplicationCommand(ApplicationCommandData {
                    name: "rolemenu".to_string(),
                    options: vec![CommandOption {
                        name: "roles".to_string(),
                        value: CommandOptionValue::String(roles_26.join(",")),
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    assert_eq!(client.complex_messages().len(), complexes_before);
    assert!(client
        .responses()
        .last()
        .unwrap()
        .resp
        .data
        .as_ref()
        .unwrap()
        .content
        .contains("at most 25"));

    // 25 unique roles + duplicate -> succeeds with 5 ActionRows x 5 buttons
    let mut roles_25_dup = roles_26[..25].to_vec();
    roles_25_dup.push(roles_26[0].clone());
    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::ApplicationCommand,
                guild_id: guild_id.to_string(),
                channel_id: "ch-1".to_string(),
                member: Some(Member {
                    permissions: Permissions::MANAGE_ROLES,
                    user: Some(User {
                        id: invoker.to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                data: InteractionData::ApplicationCommand(ApplicationCommandData {
                    name: "rolemenu".to_string(),
                    options: vec![CommandOption {
                        name: "roles".to_string(),
                        value: CommandOptionValue::String(roles_25_dup.join(", ")),
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    assert_eq!(client.complex_messages().len(), complexes_before + 1);
    let sent = &client.complex_messages()[complexes_before];
    assert_eq!(sent.data.components.len(), 5);
    for row in &sent.data.components {
        assert_eq!(row.components.len(), 5);
    }
    assert_strict_embed_bounds("rolemenu 25 roles", &sent.data.embeds[0]);
}

#[tokio::test]
async fn challenger_hex_color_embed_bounds_and_unicode() {
    // 1. parse_hex_color edge cases
    assert_eq!(
        parse_hex_color("", DEFAULT_EMBED_COLOR),
        Ok(DEFAULT_EMBED_COLOR)
    );
    assert_eq!(parse_hex_color("  \t\n ", 0x112233), Ok(0x112233));
    assert_eq!(parse_hex_color("#5865F2", 0), Ok(0x5865F2));
    assert_eq!(parse_hex_color("5865f2", 0), Ok(0x5865F2));
    assert_eq!(parse_hex_color("  #00ff0a  ", 0), Ok(0x00FF0A));

    for bad in [
        "+5865F2", "-5865F2", "0x5865F2", "#12345", "#1234567", "gggggg", "##5865F2", "#5865F+",
        "#58 5F2", "123",
    ] {
        assert!(
            parse_hex_color(bad, DEFAULT_EMBED_COLOR).is_err(),
            "parse_hex_color({bad:?}) should fail"
        );
    }

    // 2. /embed \n expansion + mention suppression + oversized Turkish/emoji text
    let (router, guilds, _, _, client) = make_full_router();
    let guild_id = "900000000000000001";
    guilds
        .upsert(GuildSettings {
            guild_id: guild_id.to_string(),
            embed_color: "#ABCDEF".to_string(),
            embed_footer: "Şğüİöç🚀".repeat(500),
            ..Default::default()
        })
        .await
        .unwrap();

    // Invalid color override rejected
    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::ApplicationCommand,
                guild_id: guild_id.to_string(),
                channel_id: "ch-1".to_string(),
                member: Some(Member {
                    permissions: Permissions::MANAGE_GUILD,
                    user: Some(User {
                        id: "700000000000000001".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                data: InteractionData::ApplicationCommand(ApplicationCommandData {
                    name: "embed".to_string(),
                    options: vec![
                        CommandOption {
                            name: "title".to_string(),
                            value: CommandOptionValue::String("T".to_string()),
                        },
                        CommandOption {
                            name: "description".to_string(),
                            value: CommandOptionValue::String("D".to_string()),
                        },
                        CommandOption {
                            name: "color".to_string(),
                            value: CommandOptionValue::String("+5865F2".to_string()),
                        },
                    ],
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    assert!(client.complex_messages().is_empty());

    // Valid oversized Turkish + emoji with \n expansion and mention suppression
    let big_title = "BaşlıkŞğüİöç🚀 ".repeat(40);
    let big_desc = format!(
        r"@everyone @here <@&123>\n{}",
        "AçıklamaŞğüİöç🎉 ".repeat(400)
    );
    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::ApplicationCommand,
                guild_id: guild_id.to_string(),
                channel_id: "ch-1".to_string(),
                member: Some(Member {
                    permissions: Permissions::MANAGE_GUILD,
                    user: Some(User {
                        id: "700000000000000001".to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                data: InteractionData::ApplicationCommand(ApplicationCommandData {
                    name: "embed".to_string(),
                    options: vec![
                        CommandOption {
                            name: "title".to_string(),
                            value: CommandOptionValue::String(big_title),
                        },
                        CommandOption {
                            name: "description".to_string(),
                            value: CommandOptionValue::String(big_desc),
                        },
                    ],
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;

    let sent = client.complex_messages();
    assert_eq!(sent.len(), 1);
    assert!(sent[0].data.suppress_mentions);
    let emb = &sent[0].data.embeds[0];
    assert!(emb.description.contains('\n'));
    assert!(!emb.description.contains(r"\n"));
    assert_strict_embed_bounds("oversized /embed", emb);
}

#[tokio::test]
async fn challenger_rules_scale_and_embed_bounds() {
    let (router, guilds, rules_repo, _logs, client) = make_full_router();
    let guild_id = "900000000000000001";
    let admin = Member {
        guild_id: guild_id.to_string(),
        permissions: Permissions::MANAGE_GUILD,
        user: Some(User {
            id: "700000000000000001".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    };

    // Configure huge Unicode guild name + huge theme fields
    client
        .state
        .lock()
        .unwrap()
        .guild_names
        .insert(guild_id.to_string(), "SunucuŞğüİöç🚀 ".repeat(150));

    guilds
        .upsert(GuildSettings {
            guild_id: guild_id.to_string(),
            embed_color: "#224466".to_string(),
            embed_footer: "AltbilgiŞğüİöç🚀".repeat(15),
            rules_title: "KurallarŞğüİöç🚀".repeat(8),
            welcome_title: "HoşgeldinizŞğüİöç🚀".repeat(8),
            modlog_title: "ModerasyonŞğüİöç🚀".repeat(8),
            bot_nickname: "Botİsmi".repeat(4),
            ..Default::default()
        })
        .await
        .unwrap();

    // 1. /rules-manage at 25 rules (remove_select) vs 26 rules (remove_modal)
    for n in 1..=25 {
        rules_repo
            .set(
                guild_id,
                n,
                &format!("Kural {n}: {}", "Şğüİöç🚀".repeat(30)),
            )
            .await
            .unwrap();
    }

    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::ApplicationCommand,
                guild_id: guild_id.to_string(),
                member: Some(admin.clone()),
                data: InteractionData::ApplicationCommand(ApplicationCommandData {
                    name: "rules-manage".to_string(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    let resps25 = client.responses();
    let r25 = &resps25.last().unwrap().resp;
    assert_strict_discord_response_bounds("/rules-manage 25 rules", r25);
    let r25_data = r25.data.as_ref().unwrap();
    assert_eq!(r25_data.components.len(), 2);
    match &r25_data.components[0].components[0] {
        Component::SelectMenu {
            custom_id, options, ..
        } => {
            assert_eq!(custom_id, "rules_ui:remove_select");
            assert_eq!(options.len(), 25);
        }
        other => panic!("expected remove_select at 25 rules, got {other:?}"),
    }

    // Add 26th rule -> switches to remove_modal button and omits remove_select
    rules_repo.set(guild_id, 26, "Rule 26 extra").await.unwrap();
    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::ApplicationCommand,
                guild_id: guild_id.to_string(),
                member: Some(admin.clone()),
                data: InteractionData::ApplicationCommand(ApplicationCommandData {
                    name: "rules-manage".to_string(),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    let resps26 = client.responses();
    let r26 = &resps26.last().unwrap().resp;
    assert_strict_discord_response_bounds("/rules-manage 26 rules", r26);
    let r26_data = r26.data.as_ref().unwrap();
    assert_eq!(r26_data.components.len(), 1);
    assert!(r26_data.components[0].components.iter().any(
        |c| matches!(c, Component::Button { custom_id, .. } if custom_id == "rules_ui:remove_modal")
    ));

    // Check /rules view with oversized rules + oversized title + oversized footer
    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::ApplicationCommand,
                guild_id: guild_id.to_string(),
                member: Some(admin.clone()),
                data: InteractionData::ApplicationCommand(ApplicationCommandData {
                    name: "rules".to_string(),
                    options: vec![CommandOption {
                        name: "view".to_string(),
                        value: CommandOptionValue::SubCommand(vec![]),
                    }],
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .await;
    let resps_view = client.responses();
    let r_view = &resps_view.last().unwrap().resp;
    assert_strict_discord_response_bounds("/rules view at scale", r_view);

    // Open rules_ui:add_modal and rules_ui:remove_modal -> check modal label <= 45 chars
    for cid in ["rules_ui:add_modal", "rules_ui:remove_modal"] {
        router
            .handle_interaction(
                client.clone(),
                Interaction {
                    kind: InteractionType::MessageComponent,
                    guild_id: guild_id.to_string(),
                    member: Some(admin.clone()),
                    data: InteractionData::MessageComponent(MessageComponentData {
                        custom_id: cid.to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            )
            .await;
        assert_strict_discord_response_bounds(cid, &client.responses().last().unwrap().resp);
    }

    // Remove rule 26 via rules_modal:remove -> transitions back to remove_select
    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::ModalSubmit,
                guild_id: guild_id.to_string(),
                member: Some(admin.clone()),
                data: InteractionData::ModalSubmit(ModalSubmitData {
                    custom_id: "rules_modal:remove".to_string(),
                    components: vec![vec![ModalInputValue {
                        custom_id: "number".to_string(),
                        value: "26".to_string(),
                    }]],
                }),
                ..Default::default()
            },
        )
        .await;
    let resps_del = client.responses();
    let r_after_del = &resps_del.last().unwrap().resp;
    assert_strict_discord_response_bounds("rules_modal:remove -> 25", r_after_del);
    assert_eq!(r_after_del.data.as_ref().unwrap().components.len(), 2);

    // Malformed rule modal & select inputs must not panic
    for (num, text) in [
        ("", "   "),
        ("0", "Valid"),
        ("-5", "Valid"),
        ("abc", "Valid"),
    ] {
        router
            .handle_interaction(
                client.clone(),
                Interaction {
                    kind: InteractionType::ModalSubmit,
                    guild_id: guild_id.to_string(),
                    member: Some(admin.clone()),
                    data: InteractionData::ModalSubmit(ModalSubmitData {
                        custom_id: "rules_modal:add".to_string(),
                        components: vec![vec![
                            ModalInputValue {
                                custom_id: "number".to_string(),
                                value: num.to_string(),
                            },
                            ModalInputValue {
                                custom_id: "text".to_string(),
                                value: text.to_string(),
                            },
                        ]],
                    }),
                    ..Default::default()
                },
            )
            .await;
    }
}

#[tokio::test]
async fn challenger_setup_wizard_and_log_panel_scale_and_bounds() {
    let (router, guilds, _, logs, client) = make_full_router();
    let guild_id = "900000000000000001";
    let admin = Member {
        guild_id: guild_id.to_string(),
        permissions: Permissions::MANAGE_GUILD,
        user: Some(User {
            id: "700000000000000001".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    };

    client
        .state
        .lock()
        .unwrap()
        .guild_names
        .insert(guild_id.to_string(), "SunucuŞğüİöç🚀 ".repeat(150));

    guilds
        .upsert(GuildSettings {
            guild_id: guild_id.to_string(),
            embed_color: "#224466".to_string(),
            embed_footer: "AltbilgiŞğüİöç🚀".repeat(15),
            rules_title: "KurallarŞğüİöç🚀".repeat(8),
            welcome_title: "HoşgeldinizŞğüİöç🚀".repeat(8),
            modlog_title: "ModerasyonŞğüİöç🚀".repeat(8),
            bot_nickname: "Botİsmi".repeat(4),
            ..Default::default()
        })
        .await
        .unwrap();

    // 2. /setup wizard navigation, skip, invalid steps, modals with blank/whitespace/oversized inputs
    for step_cid in [
        "setup_wiz:skip:2",
        "setup_wiz:step:3",
        "setup_wiz:step:2",
        "setup_wiz:skip:4",
        "setup_wiz:step:99",
        "setup_wiz:step:abc",
        "setup_wiz:finish",
    ] {
        router
            .handle_interaction(
                client.clone(),
                Interaction {
                    kind: InteractionType::MessageComponent,
                    guild_id: guild_id.to_string(),
                    member: Some(admin.clone()),
                    data: InteractionData::MessageComponent(MessageComponentData {
                        custom_id: step_cid.to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            )
            .await;
        assert_strict_discord_response_bounds(step_cid, &client.responses().last().unwrap().resp);
    }

    for modal_open_cid in [
        "setup_wiz:welcome_modal",
        "setup_wiz:app_modal",
        "setup_wiz:prof_modal",
        "settings_ui:onb_msg_modal",
        "settings_ui:app_modal",
        "settings_ui:prof_modal",
    ] {
        router
            .handle_interaction(
                client.clone(),
                Interaction {
                    kind: InteractionType::MessageComponent,
                    guild_id: guild_id.to_string(),
                    member: Some(admin.clone()),
                    data: InteractionData::MessageComponent(MessageComponentData {
                        custom_id: modal_open_cid.to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            )
            .await;
        assert_strict_discord_response_bounds(
            modal_open_cid,
            &client.responses().last().unwrap().resp,
        );
    }

    // Blank/whitespace setup wizard modal submissions clear values cleanly & stay within bounds
    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::ModalSubmit,
                guild_id: guild_id.to_string(),
                member: Some(admin.clone()),
                data: InteractionData::ModalSubmit(ModalSubmitData {
                    custom_id: "setup_wiz_modal:welcome_msg".to_string(),
                    components: vec![vec![ModalInputValue {
                        custom_id: "welcome_message".to_string(),
                        value: "   ".to_string(),
                    }]],
                }),
                ..Default::default()
            },
        )
        .await;
    assert_strict_discord_response_bounds(
        "setup_wiz_modal:welcome_msg blank",
        &client.responses().last().unwrap().resp,
    );

    // Oversized Unicode welcome_msg + appearance + profile
    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::ModalSubmit,
                guild_id: guild_id.to_string(),
                member: Some(admin.clone()),
                data: InteractionData::ModalSubmit(ModalSubmitData {
                    custom_id: "setup_wiz_modal:welcome_msg".to_string(),
                    components: vec![vec![ModalInputValue {
                        custom_id: "welcome_message".to_string(),
                        value: "Hoşgeldin {user} {server} 🚀 ".repeat(200),
                    }]],
                }),
                ..Default::default()
            },
        )
        .await;
    assert_strict_discord_response_bounds(
        "setup_wiz_modal:welcome_msg oversized",
        &client.responses().last().unwrap().resp,
    );

    // Blank appearance modal clears theme; invalid color rejected; blank profile resets nickname
    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::ModalSubmit,
                guild_id: guild_id.to_string(),
                member: Some(admin.clone()),
                data: InteractionData::ModalSubmit(ModalSubmitData {
                    custom_id: "setup_wiz_modal:appearance".to_string(),
                    components: vec![vec![
                        ModalInputValue {
                            custom_id: "color".to_string(),
                            value: "   ".to_string(),
                        },
                        ModalInputValue {
                            custom_id: "footer".to_string(),
                            value: "  ".to_string(),
                        },
                        ModalInputValue {
                            custom_id: "welcome_title".to_string(),
                            value: "".to_string(),
                        },
                        ModalInputValue {
                            custom_id: "rules_title".to_string(),
                            value: " ".to_string(),
                        },
                        ModalInputValue {
                            custom_id: "modlog_title".to_string(),
                            value: "".to_string(),
                        },
                    ]],
                }),
                ..Default::default()
            },
        )
        .await;
    let cleared = guilds.get(guild_id).await.unwrap();
    assert_eq!(cleared.embed_color, "");
    assert_eq!(cleared.embed_footer, "");

    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::ModalSubmit,
                guild_id: guild_id.to_string(),
                member: Some(admin.clone()),
                data: InteractionData::ModalSubmit(ModalSubmitData {
                    custom_id: "setup_wiz_modal:appearance".to_string(),
                    components: vec![vec![ModalInputValue {
                        custom_id: "color".to_string(),
                        value: "0x5865F2".to_string(),
                    }]],
                }),
                ..Default::default()
            },
        )
        .await;
    assert!(client
        .responses()
        .last()
        .unwrap()
        .resp
        .data
        .as_ref()
        .unwrap()
        .content
        .contains("6-digit hex"));

    router
        .handle_interaction(
            client.clone(),
            Interaction {
                kind: InteractionType::ModalSubmit,
                guild_id: guild_id.to_string(),
                member: Some(admin.clone()),
                data: InteractionData::ModalSubmit(ModalSubmitData {
                    custom_id: "setup_wiz_modal:profile".to_string(),
                    components: vec![vec![ModalInputValue {
                        custom_id: "nickname".to_string(),
                        value: "   ".to_string(),
                    }]],
                }),
                ..Default::default()
            },
        )
        .await;
    assert_eq!(client.nicknames().last().unwrap().nickname, "");
    assert_eq!(guilds.get(guild_id).await.unwrap().bot_nickname, "");

    // Now upgrade embed_footer & titles to oversized 3000-char Unicode to stress log_panel & wizard embeds
    guilds
        .upsert(GuildSettings {
            guild_id: guild_id.to_string(),
            embed_color: "#224466".to_string(),
            embed_footer: "AltbilgiŞğüİöç🚀 ".repeat(300),
            rules_title: "KurallarŞğüİöç🚀 ".repeat(50),
            welcome_title: "HoşgeldinizŞğüİöç🚀 ".repeat(50),
            modlog_title: "ModerasyonŞğüİöç🚀 ".repeat(50),
            bot_nickname: "BotİsmiŞğüİöç🚀".repeat(100),
            ..Default::default()
        })
        .await
        .unwrap();

    // 3. settings_log: across all 12 categories & all 3 routing modes with 77 channels configured
    for &cat in all_categories() {
        logs.set_category_enabled(guild_id, cat, true)
            .await
            .unwrap();
        logs.set_category_channel(guild_id, cat, "18446744073709551615")
            .await
            .unwrap();
    }
    for &ev in all_events() {
        logs.set_event_channel(guild_id, ev, "18446744073709551614")
            .await
            .unwrap();
    }

    let mut seen_events = HashSet::new();
    for mode in [
        RoutingMode::Single,
        RoutingMode::PerCategory,
        RoutingMode::PerEvent,
    ] {
        logs.set_routing_mode(guild_id, mode).await.unwrap();
        for &cat in all_categories() {
            router
                .handle_interaction(
                    client.clone(),
                    Interaction {
                        kind: InteractionType::MessageComponent,
                        guild_id: guild_id.to_string(),
                        member: Some(admin.clone()),
                        data: InteractionData::MessageComponent(MessageComponentData {
                            custom_id: "settings_log:cat".to_string(),
                            values: vec![cat.as_str().to_string()],
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                )
                .await;
            let resps_log = client.responses();
            let resp = &resps_log.last().unwrap().resp;
            assert_strict_discord_response_bounds(&format!("log_panel {mode}/{cat}"), resp);

            if mode == RoutingMode::PerEvent {
                let d = resp.data.as_ref().unwrap();
                if let Component::SelectMenu { options, .. } = &d.components[1].components[0] {
                    for opt in options {
                        seen_events.insert(opt.value.clone());
                    }
                }
            }
        }
    }
    assert_eq!(seen_events.len(), 77);
}

#[tokio::test]
async fn challenger_serenity_adapter_nil_guards_and_conversions() {
    let empty = SerenityAdapter::empty();
    assert_eq!(empty.bot_user_id(), "");
    assert_eq!(empty.guild_name("123"), "");
    assert_eq!(empty.channel_name("123"), "");
    assert_eq!(empty.role_name("123", "456"), "");

    // All async methods must return Err(DiscordError::NilSession) cleanly for valid IDs when uninitialized
    assert_eq!(
        empty
            .interaction_respond(
                &Interaction {
                    id: "123".to_string(),
                    ..Default::default()
                },
                InteractionResponse {
                    kind: InteractionResponseType::ChannelMessageWithSource,
                    data: None,
                },
            )
            .await,
        Err(DiscordError::NilSession)
    );
    assert_eq!(
        empty
            .interaction_response_edit(&Interaction::default(), "hi")
            .await,
        Err(DiscordError::NilSession)
    );
    assert_eq!(
        empty
            .followup_message_create(&Interaction::default(), true, "hi")
            .await,
        Err(DiscordError::NilSession)
    );
    assert_eq!(
        empty.channel_message_send("123", "hi").await,
        Err(DiscordError::NilSession)
    );
    assert_eq!(
        empty
            .channel_message_send_embed("123", Embed::default())
            .await,
        Err(DiscordError::NilSession)
    );
    assert_eq!(
        empty
            .channel_message_send_complex("123", Default::default())
            .await,
        Err(DiscordError::NilSession)
    );
    assert_eq!(
        empty
            .guild_ban_create_with_reason("123", "456", "reason", 1)
            .await,
        Err(DiscordError::NilSession)
    );
    assert_eq!(
        empty.guild_ban_delete("123", "456").await,
        Err(DiscordError::NilSession)
    );
    assert_eq!(
        empty
            .guild_member_delete_with_reason("123", "456", "reason")
            .await,
        Err(DiscordError::NilSession)
    );
    assert_eq!(
        empty.guild_member_timeout("123", "456", None).await,
        Err(DiscordError::NilSession)
    );
    assert_eq!(
        empty.guild_member_role_add("123", "456", "789").await,
        Err(DiscordError::NilSession)
    );
    assert_eq!(
        empty.guild_member_role_remove("123", "456", "789").await,
        Err(DiscordError::NilSession)
    );
    assert_eq!(
        empty.member_has_role("123", "456", "789").await,
        Err(DiscordError::NilSession)
    );
    assert_eq!(
        empty.guild_member_nickname("123", "@me", "nick").await,
        Err(DiscordError::NilSession)
    );
    assert_eq!(
        empty.guild_owner_id("123").await,
        Err(DiscordError::NilSession)
    );
    assert_eq!(
        empty.member_highest_role_position("123", "456").await,
        Err(DiscordError::NilSession)
    );
    assert_eq!(
        empty.guild_member_permissions("123", "456").await,
        Err(DiscordError::NilSession)
    );
    assert_eq!(
        empty.role_info("123", "789").await,
        Err(DiscordError::NilSession)
    );
    assert_eq!(
        empty.channel_guild_id("123").await,
        Err(DiscordError::NilSession)
    );
    assert_eq!(
        empty.user_channel_permissions("456", "123").await,
        Err(DiscordError::NilSession)
    );

    // Populated cache adapter resolves owner, permissions, role_info, channel_guild_id, member_has_role without HTTP
    let cache = Arc::new(Cache::default());
    let mut guild = Guild::default();
    guild.id = GuildId::new(42);
    guild.owner_id = UserId::new(100);
    guild.name = "Cached Guild".to_string();

    let mut everyone = Role::default();
    everyone.id = RoleId::new(42);
    everyone.guild_id = GuildId::new(42);
    everyone.name = "@everyone".to_string();
    everyone.position = 0;
    everyone.permissions = SPermissions::VIEW_CHANNEL | SPermissions::SEND_MESSAGES;
    guild.roles.insert(everyone.id, everyone);

    let mut mod_role = Role::default();
    mod_role.id = RoleId::new(242);
    mod_role.guild_id = GuildId::new(42);
    mod_role.name = "Mod".to_string();
    mod_role.position = 5;
    mod_role.permissions = SPermissions::MANAGE_GUILD;
    guild.roles.insert(mod_role.id, mod_role);

    let mut ch = GuildChannel::default();
    ch.id = ChannelId::new(142);
    ch.guild_id = GuildId::new(42);
    ch.name = "general".to_string();
    ch.kind = SChannelType::Text;
    guild.channels.insert(ch.id, ch);

    let mut member = SMember::default();
    member.guild_id = GuildId::new(42);
    member.user = SUser::default();
    member.user.id = UserId::new(200);
    member.user.name = "alice".to_string();
    member.roles = vec![RoleId::new(242)];
    guild.members.insert(member.user.id, member.clone());

    let mut guild_ev: GuildCreateEvent =
        serde_json::from_value(serde_json::to_value(&guild).unwrap()).unwrap();
    guild_ev.update(&cache);

    let mut ready_ev: ReadyEvent = serde_json::from_value(serde_json::json!({
        "v": 10,
        "user": { "id": "99", "username": "kekse", "discriminator": "0", "bot": true },
        "guilds": [],
        "session_id": "s",
        "resume_gateway_url": "wss://example.com",
        "application": { "id": "99", "flags": 0 }
    }))
    .unwrap();
    ready_ev.update(&cache);

    let cached_adapter = SerenityAdapter::from_cache(cache);
    assert_eq!(cached_adapter.guild_owner_id("42").await.unwrap(), "100");
    assert_eq!(cached_adapter.channel_guild_id("142").await.unwrap(), "42");
    assert!(cached_adapter
        .member_has_role("42", "200", "242")
        .await
        .unwrap());
    assert!(!cached_adapter
        .member_has_role("42", "200", "999")
        .await
        .unwrap());
    assert_eq!(
        cached_adapter
            .member_highest_role_position("42", "200")
            .await
            .unwrap(),
        (5, false)
    );
    let perms = cached_adapter
        .guild_member_permissions("42", "200")
        .await
        .unwrap();
    assert_eq!(perms & Permissions::MANAGE_GUILD, Permissions::MANAGE_GUILD);
    let ri = cached_adapter.role_info("42", "242").await.unwrap();
    assert_eq!(ri.name, "Mod");
    assert_eq!(ri.position, 5);
    assert!(cached_adapter
        .user_channel_permissions("200", "142")
        .await
        .is_ok());
    assert_eq!(cached_adapter.guild_name("+42"), "");
    assert_eq!(
        cached_adapter.channel_guild_id("+142").await,
        Err(DiscordError::InvalidSnowflake("+142".to_string()))
    );

    // Conversion smoke tests (no panics on edge DTO variants)
    let _ = to_serenity_embed(Embed {
        title: "T".to_string(),
        description: "D".to_string(),
        color: Some(0x5865F2),
        fields: vec![EmbedField {
            name: "F".to_string(),
            value: "V".to_string(),
            inline: true,
        }],
        footer: Some(EmbedFooter {
            text: "Foot".to_string(),
            icon_url: String::new(),
        }),
        thumbnail: Some(EmbedThumbnail { url: String::new() }),
        timestamp: Some("not-a-timestamp".to_string()),
        ..Default::default()
    });
    let _ = to_serenity_action_row(ActionRow {
        components: vec![Component::Button {
            custom_id: String::new(),
            label: "Link".to_string(),
            style: ButtonStyle::Link,
            disabled: true,
            url: Some("https://example.com".to_string()),
        }],
    });
    let _ = to_serenity_action_row(ActionRow {
        components: vec![Component::SelectMenu {
            kind: SelectMenuKind::Channel,
            custom_id: "ch".to_string(),
            placeholder: "Pick".to_string(),
            min_values: Some(1),
            max_values: Some(1),
            options: vec![SelectOption {
                label: "A".to_string(),
                value: "a".to_string(),
                description: "desc".to_string(),
                default: true,
            }],
            channel_types: vec![ChannelType::GuildMedia, ChannelType::GuildText],
            disabled: false,
        }],
    });
    let _ = to_serenity_action_row(ActionRow {
        components: vec![Component::TextInput {
            custom_id: "ti".to_string(),
            label: "Label".to_string(),
            style: TextInputStyle::Paragraph,
            placeholder: "P".to_string(),
            value: "V".to_string(),
            required: false,
            min_length: Some(1),
            max_length: Some(10),
        }],
    });
    let _ = to_serenity_interaction_response(InteractionResponse {
        kind: InteractionResponseType::ApplicationCommandAutocompleteResult,
        data: Some(InteractionResponseData {
            choices: vec![AutocompleteChoice {
                name: "n".to_string(),
                value: "v".to_string(),
            }],
            ..Default::default()
        }),
    });
    let _ = to_serenity_interaction_response(InteractionResponse {
        kind: InteractionResponseType::DeferredUpdateMessage,
        data: None,
    });
    let _ = to_serenity_command(&CommandDef {
        name: "test".to_string(),
        description: "desc".to_string(),
        default_member_permissions: Some(Permissions::MANAGE_GUILD),
        dm_permission: Some(false),
        contexts: Some(vec![InteractionContextType::Guild]),
        options: vec![CommandOptionDef {
            kind: CommandOptionType::Integer,
            name: "num".to_string(),
            description: "n".to_string(),
            min_value: Some(-1),
            max_value: Some(10),
            choices: vec![CommandChoice {
                name: "one".to_string(),
                value: "1".to_string(),
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    });
    let su = from_serenity_user(&member.user);
    assert_eq!(su.id, "200");
    let sm = from_serenity_member(&member);
    assert_eq!(sm.roles, vec!["242"]);
    let ping: SInteraction = serde_json::from_value(serde_json::json!({
        "id": "1",
        "application_id": "2",
        "type": 1,
        "token": "tok",
        "version": 1
    }))
    .unwrap();
    assert!(from_serenity_interaction(&ping).is_none());
    let _ = truncate_runes("abc", 0);
}
