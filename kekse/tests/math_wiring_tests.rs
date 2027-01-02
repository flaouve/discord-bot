mod common;

use std::sync::Arc;

use common::{open_memory_db, FakeClient};
use kekse_bot::bot::types::{
    ApplicationCommandData, CommandKind, CommandOption, CommandOptionType, CommandOptionValue,
    InstallationContextType, Interaction, InteractionContextType, InteractionData, InteractionType,
    User, EPHEMERAL_FLAG,
};
use kekse_bot::config::Config;
use kekse_bot::store::GuildSettings;
use kekse_bot::{build_app, build_app_from_config};

fn make_cmd_interaction(
    name: &str,
    guild_id: &str,
    locale: &str,
    options: Vec<CommandOption>,
) -> Interaction {
    Interaction {
        id: format!("i-{name}"),
        token: format!("t-{name}"),
        kind: InteractionType::ApplicationCommand,
        guild_id: guild_id.to_string(),
        channel_id: "c1".to_string(),
        locale: locale.to_string(),
        user: Some(User {
            id: "u1".to_string(),
            username: "tester".to_string(),
            ..Default::default()
        }),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: name.to_string(),
            options,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn subcmd(name: &str, options: Vec<CommandOption>) -> CommandOption {
    CommandOption {
        name: name.to_string(),
        value: CommandOptionValue::SubCommand(options),
    }
}

fn opt_str(name: &str, val: &str) -> CommandOption {
    CommandOption {
        name: name.to_string(),
        value: CommandOptionValue::String(val.to_string()),
    }
}

fn opt_bool(name: &str, val: bool) -> CommandOption {
    CommandOption {
        name: name.to_string(),
        value: CommandOptionValue::Boolean(val),
    }
}

#[test]
fn math_and_calc_registered_in_both_builders_with_dm_support() {
    for (label, app) in [
        ("build_app", build_app(open_memory_db(), "Kekse")),
        (
            "build_app_from_config",
            build_app_from_config(open_memory_db(), &Config::default()),
        ),
    ] {
        let _ = &app.math_svc;

        let cmds = app.router.commands();
        for name in ["math", "calc"] {
            let cmd = cmds
                .iter()
                .find(|c| c.name == name)
                .unwrap_or_else(|| panic!("{label}: missing /{name}"));
            assert_eq!(cmd.kind, CommandKind::ChatInput);
            assert_eq!(
                cmd.dm_permission,
                Some(true),
                "{label}: /{name} dm_permission"
            );
            let ctxs = cmd.contexts.as_ref().expect("contexts set");
            assert!(
                ctxs.contains(&InteractionContextType::Guild)
                    && ctxs.contains(&InteractionContextType::BotDm)
                    && ctxs.contains(&InteractionContextType::PrivateChannel),
                "{label}: /{name} must support Guild, BotDm, PrivateChannel"
            );
            let installs = cmd
                .integration_types
                .as_ref()
                .expect("integration_types set");
            assert!(
                installs.contains(&InstallationContextType::Guild)
                    && installs.contains(&InstallationContextType::User),
                "{label}: /{name} must support Guild and User integration types"
            );
            assert_eq!(
                cmd.options.len(),
                2,
                "{label}: /{name} should have 2 subcommands"
            );
            for sub_name in ["solve", "learn"] {
                let sub = cmd
                    .options
                    .iter()
                    .find(|o| o.name == sub_name)
                    .unwrap_or_else(|| panic!("{label}: /{name} missing subcommand {sub_name}"));
                assert_eq!(sub.kind, CommandOptionType::SubCommand);
                let opt_names: Vec<&str> = sub.options.iter().map(|o| o.name.as_str()).collect();
                assert!(
                    opt_names.contains(&"expression"),
                    "{label}: /{name} {sub_name} missing expression"
                );
                assert!(
                    opt_names.contains(&"angle"),
                    "{label}: /{name} {sub_name} missing angle"
                );
                assert!(
                    opt_names.contains(&"ephemeral"),
                    "{label}: /{name} {sub_name} missing ephemeral"
                );
                assert!(
                    opt_names.contains(&"graph"),
                    "{label}: /{name} {sub_name} missing graph"
                );
            }
        }
    }
}

#[tokio::test]
async fn math_solve_basic_expression_returns_public_embed() {
    let app = build_app(open_memory_db(), "Kekse");
    let client = Arc::new(FakeClient::new("bot1"));
    let ix = make_cmd_interaction(
        "math",
        "g1",
        "en-US",
        vec![subcmd("solve", vec![opt_str("expression", "2+2")])],
    );

    app.router.handle_interaction(client.clone(), ix).await;

    let resps = client.responses();
    assert_eq!(resps.len(), 1);
    let data = resps[0].resp.data.as_ref().expect("response data");
    assert_eq!(data.flags, 0, "default response must be public");
    assert_eq!(data.embeds.len(), 1);
    let embed = &data.embeds[0];
    assert!(embed
        .fields
        .iter()
        .any(|f| f.name == "Expression" && f.value.contains("2+2")));
    assert!(embed
        .fields
        .iter()
        .any(|f| f.name == "Result" && f.value.contains('4')));
}

#[tokio::test]
async fn math_learn_returns_step_by_step_embed_in_en_tr_de() {
    let app = build_app(open_memory_db(), "Kekse");

    for (locale, expected_steps_field, expected_result_field) in [
        ("en-US", "Steps", "Result"),
        ("tr", "Adımlar", "Sonuç"),
        ("de", "Schritte", "Ergebnis"),
    ] {
        let client = Arc::new(FakeClient::new("bot1"));
        let ix = make_cmd_interaction(
            "math",
            "g1",
            locale,
            vec![subcmd("learn", vec![opt_str("expression", "2+3*4")])],
        );

        app.router.handle_interaction(client.clone(), ix).await;

        let resps = client.responses();
        assert_eq!(resps.len(), 1, "locale {locale}");
        let data = resps[0].resp.data.as_ref().expect("response data");
        assert_eq!(data.flags, 0, "learn default must be public");
        let embed = &data.embeds[0];
        let steps_field = embed
            .fields
            .iter()
            .find(|f| f.name == expected_steps_field)
            .unwrap_or_else(|| {
                panic!(
                    "locale {locale}: missing {expected_steps_field} in {:?}",
                    embed.fields
                )
            });
        assert!(
            steps_field.value.contains("1.") && steps_field.value.contains("3 * 4 = 12"),
            "locale {locale}: unexpected steps {:?}",
            steps_field.value
        );
        assert!(
            steps_field.value.contains("2.") && steps_field.value.contains("2 + 12 = 14"),
            "locale {locale}: unexpected steps {:?}",
            steps_field.value
        );
        assert!(embed
            .fields
            .iter()
            .any(|f| f.name == expected_result_field && f.value.contains("14")));
    }
}

#[tokio::test]
async fn calc_learn_works_in_dm_with_deg_and_ephemeral() {
    let app = build_app(open_memory_db(), "Kekse");
    let client = Arc::new(FakeClient::new("bot1"));
    let ix = make_cmd_interaction(
        "calc",
        "",
        "en-US",
        vec![subcmd(
            "learn",
            vec![
                opt_str("expression", "x=30; sin(x) + 1"),
                opt_str("angle", "deg"),
                opt_bool("ephemeral", true),
            ],
        )],
    );

    app.router.handle_interaction(client.clone(), ix).await;

    let resps = client.responses();
    assert_eq!(resps.len(), 1);
    let data = resps[0].resp.data.as_ref().expect("response data");
    assert_eq!(data.flags, EPHEMERAL_FLAG);
    let embed = &data.embeds[0];
    let steps_field = embed
        .fields
        .iter()
        .find(|f| f.name == "Steps")
        .expect("Steps field");
    assert!(
        steps_field.value.contains("x = 30"),
        "{}",
        steps_field.value
    );
    assert!(
        steps_field.value.contains("sin(30°) = 0.5"),
        "{}",
        steps_field.value
    );
    assert!(embed
        .fields
        .iter()
        .any(|f| f.name == "Result" && f.value.contains("1.5")));
}

#[tokio::test]
async fn calc_deg_ephemeral_returns_ephemeral_embed() {
    let app = build_app(open_memory_db(), "Kekse");
    let client = Arc::new(FakeClient::new("bot1"));
    let ix = make_cmd_interaction(
        "calc",
        "g1",
        "en-US",
        vec![subcmd(
            "solve",
            vec![
                opt_str("expression", "sin(30)"),
                opt_str("angle", "deg"),
                opt_bool("ephemeral", true),
            ],
        )],
    );

    app.router.handle_interaction(client.clone(), ix).await;

    let resps = client.responses();
    assert_eq!(resps.len(), 1);
    let data = resps[0].resp.data.as_ref().expect("response data");
    assert_eq!(data.flags, EPHEMERAL_FLAG);
    assert_eq!(data.embeds.len(), 1);
    let embed = &data.embeds[0];
    assert!(embed
        .fields
        .iter()
        .any(|f| f.name == "Result" && f.value.contains("0.5")));
}

#[tokio::test]
async fn math_works_in_dm() {
    let app = build_app(open_memory_db(), "Kekse");
    let client = Arc::new(FakeClient::new("bot1"));
    let ix = make_cmd_interaction(
        "math",
        "",
        "en-US",
        vec![subcmd("solve", vec![opt_str("expression", "6*7")])],
    );

    app.router.handle_interaction(client.clone(), ix).await;

    let resps = client.responses();
    assert_eq!(resps.len(), 1);
    let data = resps[0].resp.data.as_ref().expect("response data");
    assert_eq!(data.flags, 0);
    assert!(data.embeds[0]
        .fields
        .iter()
        .any(|f| f.name == "Result" && f.value.contains("42")));
}

#[tokio::test]
async fn invalid_operator_returns_localized_ephemeral_error_in_en_tr_de() {
    let app = build_app(open_memory_db(), "Kekse");

    for (locale, expected_title_part) in [("en-US", "error"), ("tr", "hata"), ("de", "fehler")] {
        let client = Arc::new(FakeClient::new("bot1"));
        let ix = make_cmd_interaction(
            "math",
            "g1",
            locale,
            vec![subcmd("learn", vec![opt_str("expression", "4-*7")])],
        );

        app.router.handle_interaction(client.clone(), ix).await;

        let resps = client.responses();
        assert_eq!(resps.len(), 1, "locale {locale}");
        let data = resps[0].resp.data.as_ref().expect("response data");
        assert_eq!(
            data.flags, EPHEMERAL_FLAG,
            "error must be ephemeral for {locale}"
        );
        assert_eq!(data.embeds.len(), 1);
        let embed = &data.embeds[0];
        assert_eq!(embed.color, Some(0xE74C3C), "error color must be red");
        assert!(
            embed.title.to_lowercase().contains(expected_title_part),
            "locale {locale}: title {:?} should contain {:?}",
            embed.title,
            expected_title_part
        );
        assert!(
            !embed.description.is_empty(),
            "locale {locale}: error description must not be empty"
        );
    }
}

#[tokio::test]
async fn matrix_result_is_formatted_in_code_block() {
    let app = build_app(open_memory_db(), "Kekse");
    let client = Arc::new(FakeClient::new("bot1"));
    let ix = make_cmd_interaction(
        "math",
        "g1",
        "en-US",
        vec![subcmd(
            "solve",
            vec![opt_str("expression", "[[1,2],[3,4]]")],
        )],
    );

    app.router.handle_interaction(client.clone(), ix).await;

    let resps = client.responses();
    assert_eq!(resps.len(), 1);
    let data = resps[0].resp.data.as_ref().expect("response data");
    let result_field = data.embeds[0]
        .fields
        .iter()
        .find(|f| f.name == "Result")
        .expect("Result field");
    assert!(
        result_field.value.contains("```"),
        "matrix result should be in a monospace code block, got {:?}",
        result_field.value
    );
}

#[tokio::test]
async fn guild_theme_color_and_footer_applied() {
    let app = build_app(open_memory_db(), "Kekse");
    app.guilds
        .upsert(GuildSettings {
            guild_id: "g42".to_string(),
            embed_color: "#12AB34".to_string(),
            embed_footer: "Custom Math Footer".to_string(),
            ..Default::default()
        })
        .await
        .expect("upsert guild settings");

    let client = Arc::new(FakeClient::new("bot1"));
    let ix = make_cmd_interaction(
        "math",
        "g42",
        "en-US",
        vec![subcmd("solve", vec![opt_str("expression", "3+4")])],
    );

    app.router.handle_interaction(client.clone(), ix).await;

    let resps = client.responses();
    assert_eq!(resps.len(), 1);
    let embed = &resps[0].resp.data.as_ref().unwrap().embeds[0];
    assert_eq!(embed.color, Some(0x12AB34));
    assert_eq!(
        embed.footer.as_ref().map(|f| f.text.as_str()),
        Some("Custom Math Footer")
    );
}

#[tokio::test]
async fn help_lists_math_and_calc_under_utility() {
    let app = build_app(open_memory_db(), "Kekse");
    let client = Arc::new(FakeClient::new("bot1"));
    let ix = make_cmd_interaction("help", "g1", "en-US", vec![]);

    app.router.handle_interaction(client.clone(), ix).await;

    let resps = client.responses();
    assert_eq!(resps.len(), 1);
    let embed = &resps[0].resp.data.as_ref().unwrap().embeds[0];
    let utility = embed
        .fields
        .iter()
        .find(|f| f.name == "Utility")
        .expect("Utility field in /help");
    assert!(
        utility.value.contains("/math"),
        "Utility: {:?}",
        utility.value
    );
    assert!(
        utility.value.contains("/calc"),
        "Utility: {:?}",
        utility.value
    );
}

#[tokio::test]
async fn math_graph_true_returns_only_graph_image_attachment() {
    let app = build_app(open_memory_db(), "Kekse");
    let client = Arc::new(FakeClient::new("bot1"));
    let ix = make_cmd_interaction(
        "math",
        "g1",
        "tr",
        vec![subcmd(
            "learn",
            vec![
                opt_str("expression", "f(x) = x^2 - 4"),
                opt_bool("graph", true),
            ],
        )],
    );

    app.router.handle_interaction(client.clone(), ix).await;

    let resps = client.responses();
    assert_eq!(resps.len(), 1);
    let data = resps[0].resp.data.as_ref().expect("response data");
    assert_eq!(data.flags, 0, "default graph response must be public");
    assert_eq!(data.files.len(), 1, "expected 1 PNG attachment");
    assert_eq!(data.files[0].0, "graph.png");
    assert!(data.files[0]
        .1
        .starts_with(&[137, 80, 78, 71, 13, 10, 26, 10]));

    let embed = &data.embeds[0];
    assert!(
        embed.fields.is_empty(),
        "graph:true must show only the graph, got fields: {:?}",
        embed.fields
    );
    assert_eq!(
        embed.image.as_ref().map(|i| i.url.as_str()),
        Some("attachment://graph.png")
    );
}
