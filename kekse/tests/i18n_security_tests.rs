mod common;

use std::sync::Arc;

use common::{open_memory_db, FakeClient};
use kekse_bot::bot::{
    ActionRow, ApplicationCommandData, ChannelInfo, ChannelType, CommandOption, CommandOptionValue,
    Component, Embed, GuildRoleDetails, Interaction, InteractionData, InteractionResponse,
    InteractionResponseType, InteractionType, Member, MessageComponentData, Permissions, User,
};
use kekse_bot::security::bypass::BYPASS_UI_PREFIX;
use kekse_bot::security::SECURITY_UI_PREFIX;
use kekse_bot::store::GuildSettings;
use kekse_bot::{build_app, WiredApp};

const GUILD_ID: &str = "100000000000000001";
const OWNER_ID: &str = "100000000000000002";
const BOT_ID: &str = "100000000000000003";
const ADMIN_ID: &str = "100000000000000004";
const MOD_ID: &str = "100000000000000005";
const USER_ID: &str = "100000000000000006";

const GENERAL_CH: &str = "200000000000000001";
const LOG_CH: &str = "200000000000000002";
const TRUSTED_ROLE: &str = "300000000000000001";

fn setup_client() -> Arc<FakeClient> {
    let client = Arc::new(FakeClient::new(BOT_ID));
    {
        let mut st = client.state.lock().unwrap();
        st.guild_names
            .insert(GUILD_ID.to_string(), "Security i18n Guild".to_string());
        st.guild_owners
            .insert(GUILD_ID.to_string(), OWNER_ID.to_string());
        st.channel_names
            .insert(GENERAL_CH.to_string(), "general".to_string());
        st.channel_names
            .insert(LOG_CH.to_string(), "security-log".to_string());

        st.member_permissions.insert(
            (GUILD_ID.to_string(), BOT_ID.to_string()),
            Ok(Permissions::ALL),
        );
        st.member_permissions.insert(
            (GUILD_ID.to_string(), ADMIN_ID.to_string()),
            Ok(Permissions::ADMINISTRATOR),
        );
        st.member_permissions.insert(
            (GUILD_ID.to_string(), MOD_ID.to_string()),
            Ok(Permissions::MANAGE_GUILD | Permissions::MODERATE_MEMBERS),
        );
        st.member_permissions.insert(
            (GUILD_ID.to_string(), USER_ID.to_string()),
            Ok(Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES),
        );

        st.channels.insert(
            GUILD_ID.to_string(),
            vec![
                ChannelInfo {
                    id: GENERAL_CH.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "general".to_string(),
                    kind: ChannelType::GuildText,
                    position: 0,
                    ..Default::default()
                },
                ChannelInfo {
                    id: LOG_CH.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "security-log".to_string(),
                    kind: ChannelType::GuildText,
                    position: 1,
                    ..Default::default()
                },
            ],
        );
        st.guild_roles.insert(
            GUILD_ID.to_string(),
            vec![
                GuildRoleDetails {
                    id: GUILD_ID.to_string(),
                    name: "@everyone".to_string(),
                    position: 0,
                    permissions: Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES,
                    ..Default::default()
                },
                GuildRoleDetails {
                    id: TRUSTED_ROLE.to_string(),
                    name: "Trusted".to_string(),
                    position: 10,
                    ..Default::default()
                },
            ],
        );
    }
    client
}

async fn setup_app() -> WiredApp {
    let db = open_memory_db();
    let app = build_app(db, "Kekse");
    app.guilds
        .upsert(GuildSettings {
            guild_id: GUILD_ID.to_string(),
            ..Default::default()
        })
        .await
        .unwrap();
    app
}

fn slash_loc(
    actor_id: &str,
    perms: u64,
    guild_id: &str,
    locale: &str,
    name: &str,
    options: Vec<CommandOption>,
) -> Interaction {
    Interaction {
        id: "int-slash".to_string(),
        kind: InteractionType::ApplicationCommand,
        guild_id: guild_id.to_string(),
        channel_id: GENERAL_CH.to_string(),
        locale: locale.to_string(),
        member: Some(Member {
            user: Some(User {
                id: actor_id.to_string(),
                username: format!("u-{actor_id}"),
                ..Default::default()
            }),
            permissions: perms,
            ..Default::default()
        }),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            id: "cmd-1".to_string(),
            name: name.to_string(),
            options,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn comp_loc(
    actor_id: &str,
    perms: u64,
    locale: &str,
    custom_id: &str,
    values: Vec<&str>,
) -> Interaction {
    Interaction {
        id: "int-comp".to_string(),
        kind: InteractionType::MessageComponent,
        guild_id: GUILD_ID.to_string(),
        channel_id: GENERAL_CH.to_string(),
        locale: locale.to_string(),
        member: Some(Member {
            user: Some(User {
                id: actor_id.to_string(),
                username: format!("u-{actor_id}"),
                ..Default::default()
            }),
            permissions: perms,
            ..Default::default()
        }),
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: custom_id.to_string(),
            component_type: 0,
            values: values.into_iter().map(str::to_string).collect(),
        }),
        ..Default::default()
    }
}

fn subcmd(name: &str, opts: Vec<CommandOption>) -> CommandOption {
    CommandOption {
        name: name.to_string(),
        value: CommandOptionValue::SubCommand(opts),
    }
}

fn subcmd_group(group: &str, sub: &str, opts: Vec<CommandOption>) -> CommandOption {
    CommandOption {
        name: group.to_string(),
        value: CommandOptionValue::SubCommandGroup(vec![subcmd(sub, opts)]),
    }
}

fn opt_str(name: &str, value: &str) -> CommandOption {
    CommandOption {
        name: name.to_string(),
        value: CommandOptionValue::String(value.to_string()),
    }
}

fn opt_channel(name: &str, value: &str) -> CommandOption {
    CommandOption {
        name: name.to_string(),
        value: CommandOptionValue::Channel(value.to_string()),
    }
}

fn opt_bool(name: &str, value: bool) -> CommandOption {
    CommandOption {
        name: name.to_string(),
        value: CommandOptionValue::Boolean(value),
    }
}

fn last_response(client: &FakeClient) -> InteractionResponse {
    client
        .responses()
        .pop()
        .expect("expected interaction response")
        .resp
}

fn response_content(resp: &InteractionResponse) -> String {
    resp.data
        .as_ref()
        .map(|d| d.content.clone())
        .unwrap_or_default()
}

fn first_embed(resp: &InteractionResponse) -> Embed {
    resp.data
        .as_ref()
        .and_then(|d| d.embeds.first().cloned())
        .expect("expected embed")
}

fn response_rows(resp: &InteractionResponse) -> Vec<ActionRow> {
    resp.data
        .as_ref()
        .map(|d| d.components.clone())
        .unwrap_or_default()
}

fn assert_discord_bounds(resp: &InteractionResponse) {
    let Some(data) = resp.data.as_ref() else {
        return;
    };
    if resp.kind == InteractionResponseType::Modal {
        assert!(
            data.title.chars().count() <= 45,
            "modal title too long ({}): {}",
            data.title.chars().count(),
            data.title
        );
    }
    for embed in &data.embeds {
        assert!(
            embed.title.chars().count() <= 256,
            "embed title too long: {}",
            embed.title
        );
        for f in &embed.fields {
            assert!(
                f.name.chars().count() <= 256,
                "field name too long: {}",
                f.name
            );
        }
    }
    for row in &data.components {
        for comp in &row.components {
            match comp {
                Component::Button { label, .. } => {
                    assert!(
                        label.chars().count() <= 80,
                        "button label too long ({}): {}",
                        label.chars().count(),
                        label
                    );
                }
                Component::SelectMenu {
                    options,
                    placeholder,
                    ..
                } => {
                    assert!(
                        placeholder.chars().count() <= 150,
                        "placeholder too long: {placeholder}"
                    );
                    for opt in options {
                        assert!(
                            opt.label.chars().count() <= 100,
                            "option label too long: {}",
                            opt.label
                        );
                    }
                }
                Component::TextInput { label, .. } => {
                    assert!(
                        label.chars().count() <= 45,
                        "text input label too long: {label}"
                    );
                }
            }
        }
    }
}

#[tokio::test]
async fn security_errors_and_permissions_are_localized() {
    let app = setup_app().await;
    let client = setup_client();

    // DM error
    app.router
        .handle_interaction(
            client.clone(),
            slash_loc(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "",
                "tr",
                "security",
                vec![],
            ),
        )
        .await;
    assert_eq!(
        response_content(&last_response(&client)),
        "Bu komut yalnızca bir sunucu içinde kullanılabilir."
    );

    app.router
        .handle_interaction(
            client.clone(),
            slash_loc(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "",
                "de-AT",
                "security",
                vec![],
            ),
        )
        .await;
    assert_eq!(
        response_content(&last_response(&client)),
        "Dieser Befehl kann nur innerhalb eines Servers verwendet werden."
    );

    // Permission error
    app.router
        .handle_interaction(
            client.clone(),
            slash_loc(
                USER_ID,
                Permissions::SEND_MESSAGES,
                GUILD_ID,
                "tr",
                "security",
                vec![],
            ),
        )
        .await;
    assert_eq!(
        response_content(&last_response(&client)),
        "Bu komutu kullanmak için yetkin yok."
    );

    app.router
        .handle_interaction(
            client.clone(),
            slash_loc(
                USER_ID,
                Permissions::SEND_MESSAGES,
                GUILD_ID,
                "de-CH",
                "security",
                vec![],
            ),
        )
        .await;
    assert_eq!(
        response_content(&last_response(&client)),
        "Du hast keine Berechtigung, diesen Befehl zu verwenden."
    );

    // Fallback English (empty locale) stays verbatim
    app.router
        .handle_interaction(
            client.clone(),
            slash_loc(
                USER_ID,
                Permissions::SEND_MESSAGES,
                GUILD_ID,
                "",
                "security",
                vec![],
            ),
        )
        .await;
    assert_eq!(
        response_content(&last_response(&client)),
        "You do not have permission to use this command."
    );

    // Anti-raid config requires admin
    app.router
        .handle_interaction(
            client.clone(),
            slash_loc(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                GUILD_ID,
                "tr",
                "security",
                vec![subcmd_group(
                    "antiraid",
                    "config",
                    vec![opt_bool("enabled", true)],
                )],
            ),
        )
        .await;
    assert!(response_content(&last_response(&client)).contains("Yönetici"));

    app.router
        .handle_interaction(
            client.clone(),
            slash_loc(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                GUILD_ID,
                "de",
                "security",
                vec![subcmd_group(
                    "antiraid",
                    "config",
                    vec![opt_bool("enabled", true)],
                )],
            ),
        )
        .await;
    assert!(response_content(&last_response(&client)).contains("Administrator"));
}

#[tokio::test]
async fn security_panel_and_tabs_localized_across_en_tr_de() {
    let app = setup_app().await;
    let client = setup_client();

    // Open overview panel in Turkish
    app.router
        .handle_interaction(
            client.clone(),
            slash_loc(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                GUILD_ID,
                "tr",
                "security",
                vec![subcmd("panel", vec![])],
            ),
        )
        .await;
    let tr_panel = last_response(&client);
    assert_discord_bounds(&tr_panel);
    let tr_embed = first_embed(&tr_panel);
    assert_eq!(tr_embed.title, "Güvenlik Kontrol Merkezi");
    assert!(tr_embed.description.contains("güvenlik"));

    // Cross-locale: German user clicks honeypot tab on Turkish panel
    app.router
        .handle_interaction(
            client.clone(),
            comp_loc(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "de-DE",
                &format!("{SECURITY_UI_PREFIX}tab"),
                vec!["honeypot"],
            ),
        )
        .await;
    let de_hp = last_response(&client);
    assert_discord_bounds(&de_hp);
    assert_eq!(first_embed(&de_hp).title, "Sicherheit • Honeypot");

    // Check remaining tabs in both tr and de for translations and Discord bounds
    for tab in ["honeypot", "filters", "antiraid", "antinuke", "isolation"] {
        for loc in ["tr", "de", "en"] {
            app.router
                .handle_interaction(
                    client.clone(),
                    comp_loc(
                        ADMIN_ID,
                        Permissions::ADMINISTRATOR,
                        loc,
                        &format!("{SECURITY_UI_PREFIX}tab"),
                        vec![tab],
                    ),
                )
                .await;
            let resp = last_response(&client);
            assert_discord_bounds(&resp);
            let title = first_embed(&resp).title;
            match loc {
                "tr" => assert!(
                    title.starts_with("Güvenlik"),
                    "expected Turkish title for tab {tab}, got: {title}"
                ),
                "de" => assert!(
                    title.starts_with("Sicherheit"),
                    "expected German title for tab {tab}, got: {title}"
                ),
                _ => assert!(
                    title.starts_with("Security"),
                    "expected English title for tab {tab}, got: {title}"
                ),
            }
        }
    }

    // Check modals in tr and de
    for modal_btn in [
        "file_exts_modal",
        "domains_modal",
        "hp_modal",
        "ar_modal",
        "an_modal",
    ] {
        for loc in ["tr", "de"] {
            app.router
                .handle_interaction(
                    client.clone(),
                    comp_loc(
                        ADMIN_ID,
                        Permissions::ADMINISTRATOR,
                        loc,
                        &format!("{SECURITY_UI_PREFIX}{modal_btn}"),
                        vec![],
                    ),
                )
                .await;
            let resp = last_response(&client);
            assert_eq!(resp.kind, InteractionResponseType::Modal);
            assert_discord_bounds(&resp);
        }
    }

    // Log channel confirmation localized
    app.router
        .handle_interaction(
            client.clone(),
            slash_loc(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                GUILD_ID,
                "tr",
                "security",
                vec![subcmd("log-channel", vec![opt_channel("channel", LOG_CH)])],
            ),
        )
        .await;
    assert!(response_content(&last_response(&client)).contains("Güvenlik günlük kanalı"));

    app.router
        .handle_interaction(
            client.clone(),
            slash_loc(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                GUILD_ID,
                "de",
                "security",
                vec![subcmd("log-channel", vec![opt_channel("channel", LOG_CH)])],
            ),
        )
        .await;
    assert!(response_content(&last_response(&client)).contains("Sicherheits-Log-Kanal"));
}

#[tokio::test]
async fn bypass_commands_and_panel_localized_across_en_tr_de() {
    let app = setup_app().await;
    let client = setup_client();

    // DM error
    app.router
        .handle_interaction(
            client.clone(),
            slash_loc(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "",
                "de",
                "bypass",
                vec![],
            ),
        )
        .await;
    assert_eq!(
        response_content(&last_response(&client)),
        "Dieser Befehl kann nur innerhalb eines Servers verwendet werden."
    );

    // Permission error
    app.router
        .handle_interaction(
            client.clone(),
            slash_loc(
                USER_ID,
                Permissions::SEND_MESSAGES,
                GUILD_ID,
                "tr",
                "bypass",
                vec![subcmd("list", vec![])],
            ),
        )
        .await;
    assert!(response_content(&last_response(&client)).contains("Sunucuyu Yönet"));

    // Invalid scope
    app.router
        .handle_interaction(
            client.clone(),
            slash_loc(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                GUILD_ID,
                "de",
                "bypass",
                vec![subcmd("list", vec![opt_str("scope", "bogus")])],
            ),
        )
        .await;
    assert!(response_content(&last_response(&client)).contains("Ungültiger Bypass-Bereich"));

    // Panel in tr and de
    app.router
        .handle_interaction(
            client.clone(),
            slash_loc(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                GUILD_ID,
                "tr",
                "bypass",
                vec![subcmd("panel", vec![])],
            ),
        )
        .await;
    let tr_resp = last_response(&client);
    assert_discord_bounds(&tr_resp);
    assert_eq!(first_embed(&tr_resp).title, "Güvenlik İstisna Listesi");
    assert!(first_embed(&tr_resp).description.contains("istisna"));

    app.router
        .handle_interaction(
            client.clone(),
            comp_loc(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "de-AT",
                &format!("{BYPASS_UI_PREFIX}scope"),
                vec!["link_filter"],
            ),
        )
        .await;
    let de_resp = last_response(&client);
    assert_discord_bounds(&de_resp);
    assert_eq!(
        first_embed(&de_resp).title,
        "Sicherheits-Bypass-Liste (link_filter)"
    );
    let rows = response_rows(&de_resp);
    assert!(!rows.is_empty());

    // Add and remove in Turkish
    app.router
        .handle_interaction(
            client.clone(),
            slash_loc(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                GUILD_ID,
                "tr",
                "bypass",
                vec![subcmd(
                    "add",
                    vec![
                        opt_str("scope", "link_filter"),
                        opt_str("role", TRUSTED_ROLE),
                    ],
                )],
            ),
        )
        .await;
    assert!(response_content(&last_response(&client)).contains("eklendi"));

    app.router
        .handle_interaction(
            client.clone(),
            slash_loc(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                GUILD_ID,
                "tr",
                "bypass",
                vec![subcmd(
                    "remove",
                    vec![
                        opt_str("scope", "link_filter"),
                        opt_str("role", TRUSTED_ROLE),
                    ],
                )],
            ),
        )
        .await;
    assert!(response_content(&last_response(&client)).contains("kaldırıldı"));

    // Fallback English stays verbatim
    app.router
        .handle_interaction(
            client.clone(),
            slash_loc(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                GUILD_ID,
                "",
                "bypass",
                vec![subcmd("panel", vec![])],
            ),
        )
        .await;
    assert_eq!(
        first_embed(&last_response(&client)).title,
        "Security Bypass List"
    );
}

#[tokio::test]
async fn security_and_bypass_guild_only_guards_are_localized() {
    let app = kekse_bot::build_app(open_memory_db(), "Kekse");
    let client = Arc::new(FakeClient::new(BOT_ID));

    for (loc, expected) in [
        ("tr", "sunucuda"),
        ("de", "Servers"),
        ("en-US", "inside a server"),
    ] {
        app.security_svc
            .handle_security(
                client.clone(),
                slash_loc(ADMIN_ID, 0, "", loc, "security", vec![]),
            )
            .await;
        assert!(
            response_content(&last_response(&client)).contains(expected),
            "security DM guard for locale {loc} did not contain {expected:?}: {}",
            response_content(&last_response(&client))
        );

        app.security_svc
            .handle_bypass(
                client.clone(),
                slash_loc(ADMIN_ID, 0, "", loc, "bypass", vec![]),
            )
            .await;
        assert!(
            response_content(&last_response(&client)).contains(expected),
            "bypass DM guard for locale {loc} did not contain {expected:?}: {}",
            response_content(&last_response(&client))
        );
    }
}
