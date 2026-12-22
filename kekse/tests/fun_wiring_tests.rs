mod common;

use std::sync::Arc;

use common::{open_memory_db, FakeClient};
use kekse_bot::bot::types::{
    ApplicationCommandData, CommandKind, InstallationContextType, Interaction,
    InteractionContextType, InteractionData, InteractionType, User,
};
use kekse_bot::config::Config;
use kekse_bot::{build_app, build_app_from_config};

fn assert_all_contexts(cmd: &kekse_bot::bot::CommandDef) {
    let ctxs = cmd
        .contexts
        .as_ref()
        .unwrap_or_else(|| panic!("{} missing contexts", cmd.name));
    assert!(
        ctxs.contains(&InteractionContextType::Guild)
            && ctxs.contains(&InteractionContextType::BotDm)
            && ctxs.contains(&InteractionContextType::PrivateChannel),
        "{} must support Guild, BotDm, and PrivateChannel, got {ctxs:?}",
        cmd.name
    );
    let installs = cmd
        .integration_types
        .as_ref()
        .unwrap_or_else(|| panic!("{} missing integration_types", cmd.name));
    assert!(
        installs.contains(&InstallationContextType::Guild)
            && installs.contains(&InstallationContextType::User),
        "{} must support Guild and User integration types, got {installs:?}",
        cmd.name
    );
}

fn assert_guild_only(cmd: &kekse_bot::bot::CommandDef) {
    assert_eq!(
        cmd.dm_permission,
        Some(false),
        "{} must disable DMs",
        cmd.name
    );
    assert_eq!(
        cmd.contexts.as_deref(),
        Some(&[InteractionContextType::Guild][..]),
        "{} must be Guild-only",
        cmd.name
    );
}

#[test]
fn build_app_and_build_app_from_config_register_all_fun_commands() {
    let multi_ctx_cmds = [
        "interactive",
        "profile",
        "marriage",
        "vibe",
        "pet",
        "wanted",
        "jailpic",
        "quote",
        "Quote Message",
        "trigger",
        "bonkify",
        "blur",
        "pixelate",
        "invert",
        "coin",
        "dice",
        "try",
        "8ball",
        "roulette",
        "rps",
        "tictactoe",
        "connect4",
        "truthordare",
        "wouldyourather",
        "guess",
    ];

    for (label, app) in [
        ("build_app", build_app(open_memory_db(), "Kekse")),
        (
            "build_app_from_config",
            build_app_from_config(open_memory_db(), &Config::default()),
        ),
    ] {
        let cmds = app.router.commands();

        let mut seen_names = std::collections::HashSet::new();
        for c in &cmds {
            assert!(
                seen_names.insert(c.name.as_str()),
                "{label}: duplicate command name {:?}",
                c.name
            );
        }

        for name in multi_ctx_cmds {
            let cmd = cmds
                .iter()
                .find(|c| c.name == name)
                .unwrap_or_else(|| panic!("{label}: missing command {name:?}"));
            assert_all_contexts(cmd);
            if name == "Quote Message" {
                assert_eq!(cmd.kind, CommandKind::Message);
                assert!(cmd.description.is_empty());
            } else {
                assert_eq!(cmd.kind, CommandKind::ChatInput);
            }
        }

        // Moderation /jail stays untouched and guild-only alongside fun /jailpic.
        let mod_jail = cmds
            .iter()
            .find(|c| c.name == "jail")
            .unwrap_or_else(|| panic!("{label}: missing moderation /jail"));
        assert_guild_only(mod_jail);

        // /confess and /confess-config are guild-only.
        for name in ["confess", "confess-config"] {
            let cmd = cmds
                .iter()
                .find(|c| c.name == name)
                .unwrap_or_else(|| panic!("{label}: missing guild-only command {name:?}"));
            assert_guild_only(cmd);
        }

        // Check Discord global command limits (100 ChatInput, 5 Message).
        let chat_count = cmds
            .iter()
            .filter(|c| c.kind == CommandKind::ChatInput)
            .count();
        let msg_count = cmds
            .iter()
            .filter(|c| c.kind == CommandKind::Message)
            .count();
        assert!(
            chat_count <= 100,
            "{label}: too many ChatInput commands ({chat_count})"
        );
        assert!(
            msg_count <= 5,
            "{label}: too many Message commands ({msg_count})"
        );
    }
}

#[tokio::test]
async fn help_lists_all_new_fun_categories_and_preserves_existing_ones() {
    let app = build_app_from_config(open_memory_db(), &Config::default());
    let client = Arc::new(FakeClient::new("bot-1"));

    app.router
        .handle_interaction(
            client.clone(),
            Interaction {
                id: "int-help".to_string(),
                kind: InteractionType::ApplicationCommand,
                user: Some(User {
                    id: "u-1".to_string(),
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
    let embed = &resps[0].resp.data.as_ref().unwrap().embeds[0];

    let expected_fields = [
        ("Moderation", "/ban"),
        ("Rules", "/rules-manage"),
        ("Onboarding & Roles", "/rolemenu"),
        ("Settings & Setup", "/settings"),
        ("Utility", "/feedback"),
        ("Security & Anti-Raid", "/security"),
        ("Anti-Nuke & Escalation", "/jail"),
        ("Tickets, Snapshots & Templates", "/ticket"),
        ("Interactive & Social", "/confess-config"),
        ("Visual & GIF Tools", "/jailpic"),
        ("Chance & Mini Games", "/connect4"),
    ];
    for (field_name, needle) in expected_fields {
        let field = embed
            .fields
            .iter()
            .find(|f| f.name == field_name)
            .unwrap_or_else(|| panic!("missing /help field {field_name:?}"));
        assert!(
            field.value.contains(needle),
            "field {field_name:?} expected to contain {needle:?}, got {:?}",
            field.value
        );
    }
    let visual = embed
        .fields
        .iter()
        .find(|f| f.name == "Visual & GIF Tools")
        .unwrap();
    assert!(visual.value.contains("Quote Message"));
}
