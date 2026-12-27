mod common;

use std::sync::Arc;

use common::{open_memory_db, FakeClient};
use kekse_bot::bot::router::Router;
use kekse_bot::bot::serenity_adapter::{from_serenity_interaction, to_serenity_command};
use kekse_bot::bot::{
    ApplicationCommandData, CommandChoice, CommandDef, CommandKind, CommandOption,
    CommandOptionDef, CommandOptionType, CommandOptionValue, Interaction, InteractionData,
    InteractionType, Member, MessageComponentData, ModalSubmitData, Permissions, User,
    EPHEMERAL_FLAG,
};
use kekse_bot::i18n::{self, tr_loc, Locale};
use kekse_bot::store::{FeedbackRepo, GuildRepo, RuleRepo, WarningRepo};
use kekse_bot::{feedback, moderation, onboarding, rules, setup};
use serde_json::json;

#[test]
fn locale_from_discord_locale_resolves_en_and_tr() {
    for raw in [
        "", "   ", "en", "en-US", "en-GB", "fr", "troll", "trp", "x-tr",
    ] {
        assert_eq!(
            Locale::from_discord_locale(raw),
            Locale::En,
            "expected Locale::En for {raw:?}"
        );
    }

    for raw in ["tr", "TR", "tr-TR", " tr-tr ", "tr_TR", "Tr-Cy"] {
        assert_eq!(
            Locale::from_discord_locale(raw),
            Locale::Tr,
            "expected Locale::Tr for {raw:?}"
        );
    }
}

#[test]
fn locale_default_and_code() {
    assert_eq!(Locale::default(), Locale::En);
    assert_eq!(Locale::En.code(), "en");
    assert_eq!(Locale::Tr.code(), "tr");
}

#[test]
fn locale_from_interaction_uses_locale_field() {
    let tr_i = Interaction {
        locale: "tr-TR".to_string(),
        ..Default::default()
    };
    assert_eq!(Locale::from_interaction(&tr_i), Locale::Tr);

    let empty_i = Interaction::default();
    assert_eq!(Locale::from_interaction(&empty_i), Locale::En);

    let fr_i = Interaction {
        locale: "fr".to_string(),
        ..Default::default()
    };
    assert_eq!(Locale::from_interaction(&fr_i), Locale::En);
}

#[test]
fn pick_returns_matching_language_and_tr_loc_builds_vec() {
    assert_eq!(i18n::pick(Locale::En, "Hello", "Merhaba", "Hallo"), "Hello");
    assert_eq!(
        i18n::pick(Locale::Tr, "Hello", "Merhaba", "Hallo"),
        "Merhaba"
    );
    assert_eq!(
        tr_loc("Türkçe açıklama şğıİöüç"),
        vec![("tr".to_string(), "Türkçe açıklama şğıİöüç".to_string())]
    );
}

#[test]
fn to_serenity_command_serializes_localizations_and_preserves_defaults() {
    let def = CommandDef {
        name: "warn".to_string(),
        description: "Warn a user".to_string(),
        description_localizations: tr_loc("Bir kullanıcıyı uyar"),
        kind: CommandKind::ChatInput,
        options: vec![CommandOptionDef {
            kind: CommandOptionType::SubCommand,
            name: "add".to_string(),
            description: "Add a warning".to_string(),
            description_localizations: tr_loc("Uyarı ekle"),
            options: vec![CommandOptionDef {
                kind: CommandOptionType::String,
                name: "severity".to_string(),
                description: "Severity level".to_string(),
                description_localizations: tr_loc("Önem düzeyi şğıİöüç"),
                required: true,
                choices: vec![
                    CommandChoice {
                        name: "Low".to_string(),
                        value: "low".to_string(),
                        name_localizations: tr_loc("Düşük"),
                    },
                    CommandChoice {
                        name: "High".to_string(),
                        value: "high".to_string(),
                        name_localizations: Vec::new(),
                    },
                ],
                ..Default::default()
            }],
            ..Default::default()
        }],
        ..Default::default()
    };

    let val = serde_json::to_value(to_serenity_command(&def)).expect("serialize CreateCommand");

    assert_eq!(val["name"], "warn");
    assert_eq!(val["description"], "Warn a user");
    assert_eq!(
        val["description_localizations"]["tr"],
        "Bir kullanıcıyı uyar"
    );

    let sub = &val["options"][0];
    assert_eq!(sub["name"], "add");
    assert_eq!(sub["description"], "Add a warning");
    assert_eq!(sub["description_localizations"]["tr"], "Uyarı ekle");

    let sev = &sub["options"][0];
    assert_eq!(sev["name"], "severity");
    assert_eq!(sev["description"], "Severity level");
    assert_eq!(
        sev["description_localizations"]["tr"],
        "Önem düzeyi şğıİöüç"
    );

    let low = &sev["choices"][0];
    assert_eq!(low["name"], "Low");
    assert_eq!(low["value"], "low");
    assert_eq!(low["name_localizations"]["tr"], "Düşük");

    let high = &sev["choices"][1];
    assert_eq!(high["name"], "High");
    assert_eq!(high["value"], "high");
    assert!(
        high.get("name_localizations").is_none() || high["name_localizations"].is_null(),
        "empty name_localizations should not emit map: {high}"
    );
}

#[test]
fn from_serenity_interaction_preserves_locale_for_command_component_and_modal() {
    let command_json = json!({
        "id": "1001",
        "application_id": "2002",
        "type": 2,
        "token": "tok-cmd",
        "version": 1,
        "channel_id": "3003",
        "locale": "tr",
        "entitlements": [],
        "attachment_size_limit": 0,
        "data": {
            "id": "4004",
            "name": "help",
            "type": 1
        },
        "user": {
            "id": "5005",
            "username": "alice",
            "discriminator": "0"
        }
    });
    let s_cmd: serenity::all::Interaction =
        serde_json::from_value(command_json).expect("deserialize command interaction");
    let cmd = from_serenity_interaction(&s_cmd).expect("convert command interaction");
    assert_eq!(cmd.kind, InteractionType::ApplicationCommand);
    assert_eq!(cmd.locale, "tr");
    assert_eq!(Locale::from_interaction(&cmd), Locale::Tr);

    let component_json = json!({
        "id": "1002",
        "application_id": "2002",
        "type": 3,
        "token": "tok-comp",
        "version": 1,
        "channel_id": "3003",
        "locale": "tr-TR",
        "entitlements": [],
        "attachment_size_limit": 0,
        "data": {
            "custom_id": "btn:ok",
            "component_type": 2
        },
        "message": {
            "id": "6006",
            "channel_id": "3003",
            "content": "hi",
            "timestamp": "2026-01-01T00:00:00+00:00",
            "tts": false,
            "mention_everyone": false,
            "mentions": [],
            "mention_roles": [],
            "attachments": [],
            "embeds": [],
            "pinned": false,
            "type": 0,
            "author": {
                "id": "2002",
                "username": "kekse",
                "discriminator": "0",
                "bot": true
            }
        },
        "user": {
            "id": "5005",
            "username": "alice",
            "discriminator": "0"
        }
    });
    let s_comp: serenity::all::Interaction =
        serde_json::from_value(component_json).expect("deserialize component interaction");
    let comp = from_serenity_interaction(&s_comp).expect("convert component interaction");
    assert_eq!(comp.kind, InteractionType::MessageComponent);
    assert_eq!(comp.locale, "tr-TR");
    assert_eq!(Locale::from_interaction(&comp), Locale::Tr);

    let modal_json = json!({
        "id": "1003",
        "application_id": "2002",
        "type": 5,
        "token": "tok-modal",
        "version": 1,
        "channel_id": "3003",
        "locale": "en-US",
        "entitlements": [],
        "attachment_size_limit": 0,
        "data": {
            "custom_id": "modal:feedback",
            "components": []
        },
        "user": {
            "id": "5005",
            "username": "alice",
            "discriminator": "0"
        }
    });
    let s_modal: serenity::all::Interaction =
        serde_json::from_value(modal_json).expect("deserialize modal interaction");
    let modal = from_serenity_interaction(&s_modal).expect("convert modal interaction");
    assert_eq!(modal.kind, InteractionType::ModalSubmit);
    assert_eq!(modal.locale, "en-US");
    assert_eq!(Locale::from_interaction(&modal), Locale::En);
}

fn cmd_interaction(name: &str, guild_id: &str, perms: u64, locale: &str) -> Interaction {
    Interaction {
        id: "int-cmd".to_string(),
        kind: InteractionType::ApplicationCommand,
        guild_id: guild_id.to_string(),
        channel_id: "ch-1".to_string(),
        locale: locale.to_string(),
        member: if guild_id.is_empty() {
            None
        } else {
            Some(Member {
                guild_id: guild_id.to_string(),
                permissions: perms,
                user: Some(User {
                    id: "u-1".to_string(),
                    ..Default::default()
                }),
                ..Default::default()
            })
        },
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: name.to_string(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn last_response_content(client: &FakeClient) -> (String, u64) {
    let st = client.state.lock().unwrap();
    let resp = st.responses.last().expect("expected interaction response");
    let data = resp.resp.data.as_ref().expect("expected response data");
    (data.content.clone(), data.flags)
}

#[tokio::test]
async fn router_guards_are_localized_for_tr_and_en() {
    let router = Router::new();
    router.register_command(
        CommandDef {
            name: "ban".to_string(),
            description: "Ban".to_string(),
            ..Default::default()
        },
        Permissions::BAN_MEMBERS,
        |_c, _i| Box::pin(async {}),
    );
    router.register_component_with_perm("perm:", Permissions::MANAGE_GUILD, true, |_c, _i| {
        Box::pin(async {})
    });

    // 1. Unknown command
    let client = Arc::new(FakeClient::new("bot-1"));
    router
        .handle_interaction(client.clone(), cmd_interaction("nope", "g-1", 0, "tr"))
        .await;
    let (msg, flags) = last_response_content(&client);
    assert_eq!(flags, EPHEMERAL_FLAG);
    assert_eq!(msg, "Bilinmeyen komut.");

    router
        .handle_interaction(client.clone(), cmd_interaction("nope", "g-1", 0, ""))
        .await;
    let (msg, _) = last_response_content(&client);
    assert_eq!(msg, "Unknown command.");

    // 2. Guild-only command
    router
        .handle_interaction(client.clone(), cmd_interaction("ban", "", 0, "tr-TR"))
        .await;
    let (msg, flags) = last_response_content(&client);
    assert_eq!(flags, EPHEMERAL_FLAG);
    assert_eq!(msg, "Bu komut yalnızca bir sunucu içinde kullanılabilir.");

    router
        .handle_interaction(client.clone(), cmd_interaction("ban", "", 0, "en-US"))
        .await;
    let (msg, _) = last_response_content(&client);
    assert_eq!(msg, "This command can only be used inside a server.");

    // 3. Permission denied (command)
    router
        .handle_interaction(client.clone(), cmd_interaction("ban", "g-1", 0, "tr"))
        .await;
    let (msg, flags) = last_response_content(&client);
    assert_eq!(flags, EPHEMERAL_FLAG);
    assert_eq!(msg, "Bu komutu kullanma izniniz yok.");

    router
        .handle_interaction(client.clone(), cmd_interaction("ban", "g-1", 0, "en-US"))
        .await;
    let (msg, _) = last_response_content(&client);
    assert_eq!(msg, "You do not have permission to use this command.");

    // 4. Component guild-only & permission denied
    let comp_dm_tr = Interaction {
        kind: InteractionType::MessageComponent,
        locale: "tr".to_string(),
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: "perm:1".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    };
    router.handle_interaction(client.clone(), comp_dm_tr).await;
    let (msg, _) = last_response_content(&client);
    assert_eq!(
        msg,
        "Bu etkileşim yalnızca bir sunucu içinde kullanılabilir."
    );

    let comp_noperm_tr = Interaction {
        kind: InteractionType::MessageComponent,
        guild_id: "g-1".to_string(),
        locale: "tr".to_string(),
        member: Some(Member::default()),
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: "perm:1".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    };
    router
        .handle_interaction(client.clone(), comp_noperm_tr)
        .await;
    let (msg, _) = last_response_content(&client);
    assert_eq!(msg, "Bu kontrolü kullanma izniniz yok.");

    // 5. Unknown modal
    let modal_tr = Interaction {
        kind: InteractionType::ModalSubmit,
        guild_id: "g-1".to_string(),
        locale: "tr".to_string(),
        member: Some(Member::default()),
        data: InteractionData::ModalSubmit(ModalSubmitData {
            custom_id: "missing:modal".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    };
    router.handle_interaction(client.clone(), modal_tr).await;
    let (msg, _) = last_response_content(&client);
    assert_eq!(msg, "Bilinmeyen pencere.");
}

#[tokio::test]
async fn help_command_responds_in_caller_locale() {
    let db = open_memory_db();
    let guilds = Arc::new(GuildRepo::new(db));
    let router = Router::new();
    setup::register(&router, guilds, "Kekse");
    let client = Arc::new(FakeClient::new("bot-1"));

    // Turkish
    router
        .handle_interaction(client.clone(), cmd_interaction("help", "g-1", 0, "tr"))
        .await;
    {
        let st = client.state.lock().unwrap();
        let resp = st.responses.last().unwrap();
        let embed = &resp.resp.data.as_ref().unwrap().embeds[0];
        assert!(
            embed.title.contains("Yardım"),
            "expected Turkish title, got: {}",
            embed.title
        );
        assert!(
            embed.description.contains("kullanılabilir komutların"),
            "expected Turkish description, got: {}",
            embed.description
        );
        let field_names: Vec<&str> = embed.fields.iter().map(|f| f.name.as_str()).collect();
        assert!(field_names.contains(&"Moderasyon"), "{field_names:?}");
        assert!(field_names.contains(&"Kurallar"), "{field_names:?}");
        assert!(
            field_names.contains(&"Ayarlar ve Kurulum"),
            "{field_names:?}"
        );
    }

    // English fallback
    for locale in ["", "en-US"] {
        router
            .handle_interaction(client.clone(), cmd_interaction("help", "g-1", 0, locale))
            .await;
        let st = client.state.lock().unwrap();
        let resp = st.responses.last().unwrap();
        let embed = &resp.resp.data.as_ref().unwrap().embeds[0];
        assert!(
            embed.title.contains("Help"),
            "expected English title for {locale:?}, got: {}",
            embed.title
        );
        let field_names: Vec<&str> = embed.fields.iter().map(|f| f.name.as_str()).collect();
        assert!(field_names.contains(&"Moderation"), "{field_names:?}");
        assert!(field_names.contains(&"Rules"), "{field_names:?}");
    }
}

#[tokio::test]
async fn rules_view_empty_responds_in_caller_locale() {
    let db = open_memory_db();
    let rule_repo = Arc::new(RuleRepo::new(db.clone()));
    let guilds = Arc::new(GuildRepo::new(db));
    let router = Router::new();
    rules::register(&router, rule_repo, guilds);
    let client = Arc::new(FakeClient::new("bot-1"));

    let make_rules_view = |locale: &str| Interaction {
        kind: InteractionType::ApplicationCommand,
        guild_id: "g-1".to_string(),
        locale: locale.to_string(),
        member: Some(Member::default()),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: "rules".to_string(),
            options: vec![CommandOption {
                name: "view".to_string(),
                value: CommandOptionValue::SubCommand(vec![]),
            }],
            ..Default::default()
        }),
        ..Default::default()
    };

    router
        .handle_interaction(client.clone(), make_rules_view("tr"))
        .await;
    {
        let st = client.state.lock().unwrap();
        let embed = &st
            .responses
            .last()
            .unwrap()
            .resp
            .data
            .as_ref()
            .unwrap()
            .embeds[0];
        assert_eq!(embed.title, "Sunucu Kuralları");
        assert!(
            embed
                .description
                .contains("Henüz sunucu kuralı ayarlanmadı"),
            "unexpected TR description: {}",
            embed.description
        );
    }

    router
        .handle_interaction(client.clone(), make_rules_view("en-US"))
        .await;
    {
        let st = client.state.lock().unwrap();
        let embed = &st
            .responses
            .last()
            .unwrap()
            .resp
            .data
            .as_ref()
            .unwrap()
            .embeds[0];
        assert_eq!(embed.title, "Server Rules");
        assert!(
            embed
                .description
                .contains("No server rules have been configured yet"),
            "unexpected EN description: {}",
            embed.description
        );
    }
}

#[test]
fn command_defs_include_tr_description_localizations() {
    let db = open_memory_db();
    let rule_repo = Arc::new(RuleRepo::new(db.clone()));
    let guilds = Arc::new(GuildRepo::new(db));
    let router = Router::new();
    setup::register(&router, guilds.clone(), "Kekse");
    rules::register(&router, rule_repo, guilds.clone());
    onboarding::register(&router, guilds);

    let cmds = router.commands();
    for name in ["help", "rules", "rules-manage", "rolemenu"] {
        let def = cmds
            .iter()
            .find(|c| c.name == name)
            .unwrap_or_else(|| panic!("missing command {name}"));
        let tr = def
            .description_localizations
            .iter()
            .find(|(k, _)| k == "tr")
            .map(|(_, v)| v.as_str());
        assert!(
            tr.is_some_and(|v| !v.trim().is_empty()),
            "expected non-empty tr description_localizations for /{name}, got: {:?}",
            def.description_localizations
        );
    }
}

#[tokio::test]
async fn moderation_warnings_empty_and_clear_errors_are_localized() {
    let db = open_memory_db();
    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let warnings = Arc::new(WarningRepo::new(db.clone()));
    let rule_repo = Arc::new(RuleRepo::new(db));
    let router = Router::new();
    moderation::register(&router, guilds, warnings, rule_repo);
    let client = Arc::new(FakeClient::new("bot-1"));

    let make_warnings = |locale: &str| Interaction {
        kind: InteractionType::ApplicationCommand,
        guild_id: "g-1".to_string(),
        channel_id: "ch-1".to_string(),
        locale: locale.to_string(),
        member: Some(Member {
            guild_id: "g-1".to_string(),
            permissions: Permissions::MODERATE_MEMBERS | Permissions::MANAGE_MESSAGES,
            user: Some(User {
                id: "mod-1".to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: "warnings".to_string(),
            options: vec![CommandOption {
                name: "user".to_string(),
                value: CommandOptionValue::User("u-target".to_string()),
            }],
            ..Default::default()
        }),
        ..Default::default()
    };

    router
        .handle_interaction(client.clone(), make_warnings("tr"))
        .await;
    {
        let st = client.state.lock().unwrap();
        let msg_tr = &st.edits.last().expect("expected edited response").content;
        assert!(
            msg_tr.contains("uyarı bulunamadı") && msg_tr.contains("<@u-target>"),
            "expected Turkish empty warnings response, got: {msg_tr}"
        );
    }

    router
        .handle_interaction(client.clone(), make_warnings("en-US"))
        .await;
    {
        let st = client.state.lock().unwrap();
        let msg_en = &st.edits.last().expect("expected edited response").content;
        assert_eq!(msg_en, "No warnings found for <@u-target>.");
    }

    let make_clear = |locale: &str, count: i64| Interaction {
        kind: InteractionType::ApplicationCommand,
        guild_id: "g-1".to_string(),
        channel_id: "ch-1".to_string(),
        locale: locale.to_string(),
        member: Some(Member {
            guild_id: "g-1".to_string(),
            permissions: Permissions::MANAGE_MESSAGES,
            user: Some(User {
                id: "mod-1".to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: "clear".to_string(),
            options: vec![CommandOption {
                name: "number".to_string(),
                value: CommandOptionValue::Integer(count),
            }],
            ..Default::default()
        }),
        ..Default::default()
    };

    router
        .handle_interaction(client.clone(), make_clear("tr", 0))
        .await;
    {
        let st = client.state.lock().unwrap();
        let embed = &st
            .complex_edits
            .last()
            .expect("expected complex edit response")
            .data
            .embeds[0];
        assert_eq!(embed.title, "Temizleme Başarısız");
        assert!(
            embed.description.contains("1 ile 100"),
            "expected Turkish clear count error, got: {}",
            embed.description
        );
    }

    router
        .handle_interaction(client.clone(), make_clear("en-US", 0))
        .await;
    {
        let st = client.state.lock().unwrap();
        let embed = &st
            .complex_edits
            .last()
            .expect("expected complex edit response")
            .data
            .embeds[0];
        assert_eq!(embed.title, "Clear Failed");
        assert!(
            embed.description.contains("between 1 and 100"),
            "expected English clear count error, got: {}",
            embed.description
        );
    }
}

#[test]
fn moderation_and_feedback_command_defs_include_tr_description_localizations() {
    let db = open_memory_db();
    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let warnings = Arc::new(WarningRepo::new(db.clone()));
    let rule_repo = Arc::new(RuleRepo::new(db.clone()));
    let feedback_repo = Arc::new(FeedbackRepo::new(db));
    let router = Router::new();
    moderation::register(&router, guilds.clone(), warnings, rule_repo);
    feedback::register(&router, feedback_repo, guilds, "Kekse");

    let cmds = router.commands();
    for name in [
        "ban",
        "unban",
        "kick",
        "timeout",
        "untimeout",
        "warn",
        "warnings",
        "clear",
        "feedback",
    ] {
        let def = cmds
            .iter()
            .find(|c| c.name == name)
            .unwrap_or_else(|| panic!("missing command {name}"));
        let tr = def
            .description_localizations
            .iter()
            .find(|(k, _)| k == "tr")
            .map(|(_, v)| v.as_str());
        assert!(
            tr.is_some_and(|v| !v.trim().is_empty()),
            "expected non-empty tr description_localizations for /{name}, got: {:?}",
            def.description_localizations
        );
    }
}

#[tokio::test]
async fn feedback_command_modal_and_validation_are_localized() {
    let db = open_memory_db();
    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let feedback_repo = Arc::new(FeedbackRepo::new(db));
    let router = Router::new();
    feedback::register(&router, feedback_repo, guilds, "Kekse");
    let client = Arc::new(FakeClient::new("bot-1"));

    // /feedback chooser
    router
        .handle_interaction(client.clone(), cmd_interaction("feedback", "g-1", 0, "tr"))
        .await;
    {
        let st = client.state.lock().unwrap();
        let data = st.responses.last().unwrap().resp.data.as_ref().unwrap();
        assert_eq!(data.embeds[0].title, "Geri Bildirim Gönder");
        assert!(
            data.embeds[0].description.contains("sunucu"),
            "expected Turkish chooser description, got: {}",
            data.embeds[0].description
        );
    }

    router
        .handle_interaction(
            client.clone(),
            cmd_interaction("feedback", "g-1", 0, "en-US"),
        )
        .await;
    {
        let st = client.state.lock().unwrap();
        let data = st.responses.last().unwrap().resp.data.as_ref().unwrap();
        assert_eq!(data.embeds[0].title, "Send Feedback");
    }

    // feedback_ui:choose:server modal
    let make_choose = |locale: &str| Interaction {
        kind: InteractionType::MessageComponent,
        guild_id: "g-1".to_string(),
        channel_id: "ch-1".to_string(),
        locale: locale.to_string(),
        member: Some(Member::default()),
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: format!("{}choose:server", feedback::FEEDBACK_UI_PREFIX),
            ..Default::default()
        }),
        ..Default::default()
    };

    router
        .handle_interaction(client.clone(), make_choose("tr"))
        .await;
    {
        let st = client.state.lock().unwrap();
        let data = st.responses.last().unwrap().resp.data.as_ref().unwrap();
        assert_eq!(data.title, "Sunucu Geri Bildirimi");
    }

    router
        .handle_interaction(client.clone(), make_choose("en-US"))
        .await;
    {
        let st = client.state.lock().unwrap();
        let data = st.responses.last().unwrap().resp.data.as_ref().unwrap();
        assert_eq!(data.title, "Server Feedback");
    }

    // feedback_modal:submit:bot empty message validation
    let make_modal = |locale: &str| Interaction {
        kind: InteractionType::ModalSubmit,
        guild_id: "g-1".to_string(),
        channel_id: "ch-1".to_string(),
        locale: locale.to_string(),
        member: Some(Member::default()),
        data: InteractionData::ModalSubmit(ModalSubmitData {
            custom_id: format!("{}submit:bot", feedback::FEEDBACK_MODAL_PREFIX),
            ..Default::default()
        }),
        ..Default::default()
    };

    router
        .handle_interaction(client.clone(), make_modal("tr"))
        .await;
    let (msg_tr, _) = last_response_content(&client);
    assert_eq!(msg_tr, "Geri bildirim mesajı boş olamaz.");

    router
        .handle_interaction(client.clone(), make_modal("en-US"))
        .await;
    let (msg_en, _) = last_response_content(&client);
    assert_eq!(msg_en, "Feedback message cannot be empty.");
}

#[test]
fn all_registered_chat_input_commands_have_tr_description_localizations() {
    let db = open_memory_db();
    let app = kekse_bot::build_app(db, "Kekse");

    let mut missing = Vec::new();
    let mut too_long = Vec::new();
    for def in app.router.commands() {
        if def.kind != CommandKind::ChatInput {
            continue;
        }
        let tr = def
            .description_localizations
            .iter()
            .find(|(k, _)| k == "tr")
            .map(|(_, v)| v.trim());
        match tr {
            Some(v) if !v.is_empty() => {
                if v.chars().count() > 100 {
                    too_long.push(format!("/{} ({} chars)", def.name, v.chars().count()));
                }
            }
            _ => missing.push(format!("/{}", def.name)),
        }
    }

    assert!(
        missing.is_empty(),
        "ChatInput commands missing non-empty tr description_localizations: {}",
        missing.join(", ")
    );
    assert!(
        too_long.is_empty(),
        "ChatInput commands with tr description_localizations > 100 chars: {}",
        too_long.join(", ")
    );
}

#[tokio::test]
async fn fun_coin_and_8ball_respond_in_caller_locale() {
    let db = open_memory_db();
    let app = kekse_bot::build_app(db, "Kekse");
    let client = Arc::new(FakeClient::new("bot-1"));

    // /coin in Turkish
    app.router
        .handle_interaction(client.clone(), cmd_interaction("coin", "g-1", 0, "tr"))
        .await;
    {
        let st = client.state.lock().unwrap();
        let data = st.responses.last().unwrap().resp.data.as_ref().unwrap();
        let embed = &data.embeds[0];
        assert_eq!(embed.title, "Yazı Tura");
        assert!(
            embed.description.contains("Yazı") || embed.description.contains("Tura"),
            "expected Turkish coin result, got: {}",
            embed.description
        );
    }

    // /coin in English
    app.router
        .handle_interaction(client.clone(), cmd_interaction("coin", "g-1", 0, "en-US"))
        .await;
    {
        let st = client.state.lock().unwrap();
        let data = st.responses.last().unwrap().resp.data.as_ref().unwrap();
        let embed = &data.embeds[0];
        assert_eq!(embed.title, "Coin Flip");
        assert!(
            embed.description.contains("Heads") || embed.description.contains("Tails"),
            "expected English coin result, got: {}",
            embed.description
        );
    }

    let make_8ball = |locale: &str, question: &str| Interaction {
        kind: InteractionType::ApplicationCommand,
        guild_id: "g-1".to_string(),
        channel_id: "ch-1".to_string(),
        locale: locale.to_string(),
        member: Some(Member {
            guild_id: "g-1".to_string(),
            user: Some(User {
                id: "u-1".to_string(),
                username: "alice".to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: "8ball".to_string(),
            options: vec![CommandOption {
                name: "question".to_string(),
                value: CommandOptionValue::String(question.to_string()),
            }],
            ..Default::default()
        }),
        ..Default::default()
    };

    // /8ball in Turkish
    app.router
        .handle_interaction(client.clone(), make_8ball("tr", "Will it rain?"))
        .await;
    {
        let st = client.state.lock().unwrap();
        let data = st.responses.last().unwrap().resp.data.as_ref().unwrap();
        let embed = &data.embeds[0];
        assert!(
            embed.title.contains("Sihirli 8-Top"),
            "expected Turkish 8ball title, got: {}",
            embed.title
        );
        assert!(
            embed.description.contains("**S:**") && embed.description.contains("**C:**"),
            "expected Turkish Q/A labels, got: {}",
            embed.description
        );
    }

    // /8ball in English
    app.router
        .handle_interaction(client.clone(), make_8ball("en-US", "Will it rain?"))
        .await;
    {
        let st = client.state.lock().unwrap();
        let data = st.responses.last().unwrap().resp.data.as_ref().unwrap();
        let embed = &data.embeds[0];
        assert!(
            embed.title.contains("Magic 8-Ball"),
            "expected English 8ball title, got: {}",
            embed.title
        );
        assert!(
            embed.description.contains("**Q:**") && embed.description.contains("**A:**"),
            "expected English Q/A labels, got: {}",
            embed.description
        );
    }

    // /8ball in German (Austria)
    app.router
        .handle_interaction(client.clone(), make_8ball("de-AT", "Wird es regnen?"))
        .await;
    {
        let st = client.state.lock().unwrap();
        let data = st.responses.last().unwrap().resp.data.as_ref().unwrap();
        let embed = &data.embeds[0];
        assert!(
            embed.title.contains("Magische 8-Kugel"),
            "expected German 8ball title, got: {}",
            embed.title
        );
        assert!(
            embed.description.contains("**F:**") && embed.description.contains("**A:**"),
            "expected German Q/A labels, got: {}",
            embed.description
        );
    }
}

#[test]
fn german_locale_variants_resolve_to_de_and_collisions_fallback_to_en() {
    for raw in ["de", "DE", "de-DE", "de-AT", "de-CH", " de-at ", "de_CH"] {
        assert_eq!(
            Locale::from_discord_locale(raw),
            Locale::De,
            "expected Locale::De for {raw:?}"
        );
    }
    assert_eq!(Locale::De.code(), "de");
    for raw in ["den", "deutsch", "x-de", "de2"] {
        assert_eq!(
            Locale::from_discord_locale(raw),
            Locale::En,
            "expected Locale::En fallback for {raw:?}"
        );
    }
    let interaction_at = Interaction {
        locale: "de-AT".to_string(),
        ..Default::default()
    };
    let interaction_ch = Interaction {
        locale: "de-CH".to_string(),
        ..Default::default()
    };
    assert_eq!(Locale::from_interaction(&interaction_at), Locale::De);
    assert_eq!(Locale::from_interaction(&interaction_ch), Locale::De);
    assert_eq!(i18n::pick(Locale::De, "Hello", "Merhaba", "Hallo"), "Hallo");
}

#[tokio::test]
async fn all_registered_chat_input_commands_have_de_description_localizations() {
    let app = kekse_bot::build_app(open_memory_db(), "Kekse");
    let mut missing = Vec::new();
    let mut too_long = Vec::new();

    for cmd in app.router.commands() {
        if cmd.kind != CommandKind::ChatInput {
            continue;
        }
        match cmd
            .description_localizations
            .iter()
            .find(|(loc, text)| loc == "de" && !text.trim().is_empty())
        {
            Some((_, text)) => {
                if text.chars().count() > 100 {
                    too_long.push(format!("{} ({} chars)", cmd.name, text.chars().count()));
                }
            }
            None => missing.push(cmd.name),
        }
    }

    assert!(
        missing.is_empty(),
        "commands missing non-empty 'de' description_localizations: {missing:?}"
    );
    assert!(
        too_long.is_empty(),
        "commands exceeding 100-char 'de' description_localizations: {too_long:?}"
    );
}

#[tokio::test]
async fn router_help_rules_and_coin_respond_in_german() {
    let app = kekse_bot::build_app(open_memory_db(), "Kekse");
    let client = Arc::new(FakeClient::new("bot-1"));

    // Router unknown command in de-AT
    app.router
        .handle_interaction(
            client.clone(),
            cmd_interaction("does-not-exist", "g-1", 0, "de-AT"),
        )
        .await;
    {
        let st = client.state.lock().unwrap();
        let data = st.responses.last().unwrap().resp.data.as_ref().unwrap();
        assert_eq!(data.content, "Unbekannter Befehl.");
    }

    // /help in de-CH
    app.router
        .handle_interaction(client.clone(), cmd_interaction("help", "g-1", 0, "de-CH"))
        .await;
    {
        let st = client.state.lock().unwrap();
        let data = st.responses.last().unwrap().resp.data.as_ref().unwrap();
        let embed = &data.embeds[0];
        assert!(embed.title.contains("Hilfe"), "got: {}", embed.title);
        assert!(
            embed.fields.iter().any(|f| f.name == "Regeln"),
            "expected German Rules field"
        );
    }

    // /rules view (empty) in de
    let rules_ix = Interaction {
        kind: InteractionType::ApplicationCommand,
        guild_id: "g-1".to_string(),
        channel_id: "ch-1".to_string(),
        locale: "de".to_string(),
        member: Some(Member {
            guild_id: "g-1".to_string(),
            user: Some(User {
                id: "u-1".to_string(),
                username: "alice".to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: "rules".to_string(),
            options: vec![CommandOption {
                name: "view".to_string(),
                value: CommandOptionValue::SubCommand(vec![]),
            }],
            ..Default::default()
        }),
        ..Default::default()
    };
    app.router
        .handle_interaction(client.clone(), rules_ix)
        .await;
    {
        let st = client.state.lock().unwrap();
        let data = st.responses.last().unwrap().resp.data.as_ref().unwrap();
        let embed = &data.embeds[0];
        assert_eq!(embed.title, "Serverregeln");
        assert!(
            embed.description.contains("Noch keine Serverregeln"),
            "got: {}",
            embed.description
        );
    }

    // /coin in de-AT
    app.router
        .handle_interaction(client.clone(), cmd_interaction("coin", "g-1", 0, "de-AT"))
        .await;
    {
        let st = client.state.lock().unwrap();
        let data = st.responses.last().unwrap().resp.data.as_ref().unwrap();
        let embed = &data.embeds[0];
        assert_eq!(embed.title, "Münzwurf");
        assert!(
            embed.description.contains("Kopf") || embed.description.contains("Zahl"),
            "expected German coin result, got: {}",
            embed.description
        );
    }
}

#[tokio::test]
async fn all_description_localizations_fit_discord_100_char_limit() {
    let app = kekse_bot::build_app(open_memory_db(), "Kekse");
    for cmd in app.router.commands() {
        for (loc, desc) in &cmd.description_localizations {
            assert!(
                desc.chars().count() <= 100,
                "command /{} locale {loc} description exceeds 100 chars: {}",
                cmd.name,
                desc.chars().count()
            );
        }
        fn check_opts(cmd_name: &str, opts: &[kekse_bot::bot::CommandOptionDef]) {
            for opt in opts {
                for (loc, desc) in &opt.description_localizations {
                    assert!(
                        desc.chars().count() <= 100,
                        "command /{} option {} locale {loc} description exceeds 100 chars: {}",
                        cmd_name,
                        opt.name,
                        desc.chars().count()
                    );
                }
                check_opts(cmd_name, &opt.options);
            }
        }
        check_opts(&cmd.name, &cmd.options);
    }
}
