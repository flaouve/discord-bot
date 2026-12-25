use kekse_bot::bot::serenity_adapter::{from_serenity_interaction, to_serenity_command};
use kekse_bot::bot::{
    CommandChoice, CommandDef, CommandKind, CommandOptionDef, CommandOptionType, Interaction,
    InteractionType,
};
use kekse_bot::i18n::{self, tr_loc, Locale};
use serde_json::json;

#[test]
fn locale_from_discord_locale_resolves_en_and_tr() {
    for raw in [
        "", "   ", "en", "en-US", "en-GB", "de", "fr", "troll", "trp", "x-tr",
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
    assert_eq!(i18n::pick(Locale::En, "Hello", "Merhaba"), "Hello");
    assert_eq!(i18n::pick(Locale::Tr, "Hello", "Merhaba"), "Merhaba");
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
    assert_eq!(sev["description_localizations"]["tr"], "Önem düzeyi şğıİöüç");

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
