mod common;

use std::sync::Arc;

use common::{open_memory_db, FakeClient};
use kekse_bot::bot::{
    ActionRow, ApplicationCommandData, ButtonStyle, ChannelInfo, ChannelType, CommandOption,
    CommandOptionValue, Component, Embed, GuildRoleDetails, Interaction, InteractionData,
    InteractionResponse, InteractionResponseType, InteractionType, Member, MessageComponentData,
    ModalInputValue, ModalSubmitData, Permissions, SelectMenuKind, User,
};
use kekse_bot::security::bypass::BYPASS_UI_PREFIX;
use kekse_bot::security::{SECURITY_MODAL_PREFIX, SECURITY_UI_PREFIX};
use kekse_bot::store::{BypassScope, BypassTargetKind, GuildSettings};
use kekse_bot::{build_app, WiredApp};

const GUILD_ID: &str = "100000000000000001";
const OWNER_ID: &str = "100000000000000002";
const BOT_ID: &str = "100000000000000003";
const ADMIN_ID: &str = "100000000000000004";
const MOD_ID: &str = "100000000000000005";
const USER_ID: &str = "100000000000000006";

const GENERAL_CH: &str = "200000000000000001";
const LOG_CH: &str = "200000000000000002";
const HP_CH: &str = "200000000000000003";
const JAIL_CH: &str = "200000000000000004";

const TRUSTED_ROLE: &str = "300000000000000001";
const QUARANTINE_ROLE: &str = "300000000000000002";
const JAIL_ROLE: &str = "300000000000000003";
const HIGH_ROLE: &str = "300000000000000004";

const THEME_COLOR_HEX: &str = "#12AB34";
const THEME_COLOR_U32: u32 = 0x12AB34;
const THEME_FOOTER: &str = "Kekse Custom Footer";

fn setup_client() -> Arc<FakeClient> {
    let client = Arc::new(FakeClient::new(BOT_ID));
    {
        let mut st = client.state.lock().unwrap();
        st.guild_names
            .insert(GUILD_ID.to_string(), "Security UI Guild".to_string());
        st.guild_owners
            .insert(GUILD_ID.to_string(), OWNER_ID.to_string());
        st.channel_names
            .insert(GENERAL_CH.to_string(), "general".to_string());
        st.channel_names
            .insert(LOG_CH.to_string(), "security-log".to_string());
        st.channel_names
            .insert(HP_CH.to_string(), "honeypot".to_string());
        st.channel_names
            .insert(JAIL_CH.to_string(), "jail-chat".to_string());

        st.member_positions
            .insert((GUILD_ID.to_string(), BOT_ID.to_string()), Ok((50, true)));
        st.member_positions
            .insert((GUILD_ID.to_string(), ADMIN_ID.to_string()), Ok((40, true)));
        st.member_positions
            .insert((GUILD_ID.to_string(), MOD_ID.to_string()), Ok((20, false)));
        st.member_positions
            .insert((GUILD_ID.to_string(), USER_ID.to_string()), Ok((5, false)));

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
                ChannelInfo {
                    id: HP_CH.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "honeypot".to_string(),
                    kind: ChannelType::GuildText,
                    position: 2,
                    ..Default::default()
                },
                ChannelInfo {
                    id: JAIL_CH.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "jail-chat".to_string(),
                    kind: ChannelType::GuildText,
                    position: 3,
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
                GuildRoleDetails {
                    id: QUARANTINE_ROLE.to_string(),
                    name: "Quarantine".to_string(),
                    position: 15,
                    ..Default::default()
                },
                GuildRoleDetails {
                    id: JAIL_ROLE.to_string(),
                    name: "Jail".to_string(),
                    position: 16,
                    ..Default::default()
                },
                GuildRoleDetails {
                    id: HIGH_ROLE.to_string(),
                    name: "AboveBot".to_string(),
                    position: 80,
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
            embed_color: THEME_COLOR_HEX.to_string(),
            embed_footer: THEME_FOOTER.to_string(),
            ..Default::default()
        })
        .await
        .unwrap();
    app
}

fn slash(actor_id: &str, perms: u64, name: &str, options: Vec<CommandOption>) -> Interaction {
    Interaction {
        id: "int-slash".to_string(),
        kind: InteractionType::ApplicationCommand,
        guild_id: GUILD_ID.to_string(),
        channel_id: GENERAL_CH.to_string(),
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

fn subcmd(name: &str, opts: Vec<CommandOption>) -> CommandOption {
    CommandOption {
        name: name.to_string(),
        value: CommandOptionValue::SubCommand(opts),
    }
}

fn opt_str(name: &str, value: &str) -> CommandOption {
    CommandOption {
        name: name.to_string(),
        value: CommandOptionValue::String(value.to_string()),
    }
}

fn component_click(actor_id: &str, perms: u64, custom_id: &str) -> Interaction {
    component_select(actor_id, perms, custom_id, vec![])
}

fn component_select(actor_id: &str, perms: u64, custom_id: &str, values: Vec<&str>) -> Interaction {
    Interaction {
        id: "int-comp".to_string(),
        kind: InteractionType::MessageComponent,
        guild_id: GUILD_ID.to_string(),
        channel_id: GENERAL_CH.to_string(),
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

fn modal_submit(
    actor_id: &str,
    perms: u64,
    custom_id: &str,
    pairs: &[(&str, &str)],
) -> Interaction {
    Interaction {
        id: "int-modal".to_string(),
        kind: InteractionType::ModalSubmit,
        guild_id: GUILD_ID.to_string(),
        channel_id: GENERAL_CH.to_string(),
        member: Some(Member {
            user: Some(User {
                id: actor_id.to_string(),
                username: format!("u-{actor_id}"),
                ..Default::default()
            }),
            permissions: perms,
            ..Default::default()
        }),
        data: InteractionData::ModalSubmit(ModalSubmitData {
            custom_id: custom_id.to_string(),
            components: pairs
                .iter()
                .map(|(k, v)| {
                    vec![ModalInputValue {
                        custom_id: (*k).to_string(),
                        value: (*v).to_string(),
                    }]
                })
                .collect(),
        }),
        ..Default::default()
    }
}

fn last_resp(client: &FakeClient) -> InteractionResponse {
    client.responses().pop().expect("expected response").resp
}

fn assert_embed_limits(embed: &Embed) {
    assert!(embed.title.chars().count() <= 256, "title too long");
    assert!(embed.description.chars().count() <= 4096, "desc too long");
    assert!(embed.fields.len() <= 25, "too many fields");
    let mut total = embed.title.chars().count() + embed.description.chars().count();
    for f in &embed.fields {
        assert!(f.name.chars().count() <= 256, "field name too long");
        assert!(f.value.chars().count() <= 1024, "field value too long");
        total += f.name.chars().count() + f.value.chars().count();
    }
    if let Some(ft) = &embed.footer {
        assert!(ft.text.chars().count() <= 2048, "footer too long");
        total += ft.text.chars().count();
    }
    assert!(total <= 6000, "embed total {total} > 6000");
}

fn assert_component_limits(rows: &[ActionRow], is_modal: bool) {
    assert!(rows.len() <= 5, "too many action rows: {}", rows.len());
    let mut text_inputs = 0;
    for row in rows {
        assert!(!row.components.is_empty(), "empty action row");
        if is_modal {
            assert_eq!(row.components.len(), 1, "modal row must have 1 component");
        }
        let has_select = row
            .components
            .iter()
            .any(|c| matches!(c, Component::SelectMenu { .. }));
        if has_select {
            assert_eq!(
                row.components.len(),
                1,
                "select menu must be sole component in row"
            );
        } else if !is_modal {
            assert!(
                row.components.len() <= 5,
                "too many buttons in row: {}",
                row.components.len()
            );
        }
        for c in &row.components {
            match c {
                Component::Button { custom_id, .. } => {
                    if !custom_id.is_empty() {
                        assert!(custom_id.len() <= 100, "button custom_id > 100");
                    }
                }
                Component::SelectMenu {
                    custom_id, options, ..
                } => {
                    assert!(custom_id.len() <= 100, "select custom_id > 100");
                    assert!(options.len() <= 25, "select options > 25");
                }
                Component::TextInput {
                    custom_id, label, ..
                } => {
                    text_inputs += 1;
                    assert!(custom_id.len() <= 100, "text input custom_id > 100");
                    assert!(
                        label.chars().count() <= 45,
                        "modal label '{label}' > 45 chars"
                    );
                }
            }
        }
    }
    if is_modal {
        assert!(text_inputs <= 5, "modal has > 5 text inputs");
    }
}

fn collect_custom_ids(rows: &[ActionRow]) -> Vec<String> {
    let mut out = Vec::new();
    for row in rows {
        for c in &row.components {
            match c {
                Component::Button { custom_id, .. }
                | Component::SelectMenu { custom_id, .. }
                | Component::TextInput { custom_id, .. } => {
                    out.push(custom_id.clone());
                }
            }
        }
    }
    out
}

fn assert_has_back_to_settings(rows: &[ActionRow]) {
    let found = rows.iter().flat_map(|r| &r.components).any(|c| {
        matches!(
            c,
            Component::Button {
                custom_id,
                label,
                style: ButtonStyle::Secondary,
                ..
            } if custom_id == "settings_ui:nav:overview" && label == "Back to Settings"
        )
    });
    assert!(found, "panel must have Secondary 'Back to Settings' button");
}

fn assert_themed(embed: &Embed) {
    assert_eq!(embed.color, Some(THEME_COLOR_U32));
    assert_eq!(
        embed.footer.as_ref().map(|f| f.text.as_str()),
        Some(THEME_FOOTER)
    );
}

#[tokio::test]
async fn security_overview_preserves_legacy_ids_theme_and_limits() {
    let app = setup_app().await;
    let client = setup_client();

    app.router
        .handle_interaction(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "security",
                vec![subcmd("panel", vec![])],
            ),
        )
        .await;

    let resp = last_resp(&client);
    assert_eq!(resp.kind, InteractionResponseType::ChannelMessageWithSource);
    let data = resp.data.unwrap();
    assert_embed_limits(&data.embeds[0]);
    assert_themed(&data.embeds[0]);
    assert_component_limits(&data.components, false);
    assert_has_back_to_settings(&data.components);
    assert_eq!(data.components.len(), 4, "overview should have 4 rows");

    let ids = collect_custom_ids(&data.components);
    for required in [
        "security_ui:tab",
        "security_ui:toggle_honeypot",
        "security_ui:toggle_link",
        "security_ui:toggle_file",
        "security_ui:toggle_antiraid",
        "security_ui:toggle_antinuke",
        "security_ui:file_exts_modal",
        "security_ui:file_exts_reset",
        "security_ui:toggle_phishing",
        "security_ui:toggle_masked",
        "security_ui:toggle_malicious_url",
        "security_ui:unlock_lockdown",
        "security_ui:refresh",
        "settings_ui:nav:overview",
    ] {
        assert!(
            ids.iter().any(|i| i == required),
            "missing custom_id {required} in {ids:?}"
        );
    }

    // Tab select must have all 6 sections
    match &data.components[0].components[0] {
        Component::SelectMenu {
            kind,
            custom_id,
            options,
            ..
        } => {
            assert_eq!(*kind, SelectMenuKind::String);
            assert_eq!(custom_id, "security_ui:tab");
            let vals: Vec<&str> = options.iter().map(|o| o.value.as_str()).collect();
            assert_eq!(
                vals,
                vec![
                    "overview",
                    "honeypot",
                    "filters",
                    "antiraid",
                    "antinuke",
                    "isolation"
                ]
            );
        }
        other => panic!("expected StringSelectMenu in row 1, got {other:?}"),
    }

    // Verify file_exts modal refreshes panel IN-PLACE (UpdateMessage)
    app.router
        .handle_interaction(
            client.clone(),
            modal_submit(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                &format!("{SECURITY_MODAL_PREFIX}file_exts"),
                &[("extensions", ".png, .pdf")],
            ),
        )
        .await;
    let upd = last_resp(&client);
    assert_eq!(
        upd.kind,
        InteractionResponseType::UpdateMessage,
        "security_modal:file_exts must refresh in-place"
    );
    let upd_data = upd.data.unwrap();
    assert!(upd_data.embeds[0].description.starts_with("> "));
    assert_embed_limits(&upd_data.embeds[0]);
    assert_themed(&upd_data.embeds[0]);
}

#[tokio::test]
async fn security_honeypot_and_filters_tabs_update_settings() {
    let app = setup_app().await;
    let client = setup_client();

    // Open honeypot tab
    app.router
        .handle_interaction(
            client.clone(),
            component_select(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{SECURITY_UI_PREFIX}tab"),
                vec!["honeypot"],
            ),
        )
        .await;
    let hp_resp = last_resp(&client);
    assert_eq!(hp_resp.kind, InteractionResponseType::UpdateMessage);
    let hp_data = hp_resp.data.unwrap();
    assert_embed_limits(&hp_data.embeds[0]);
    assert_themed(&hp_data.embeds[0]);
    assert_component_limits(&hp_data.components, false);
    assert_has_back_to_settings(&hp_data.components);
    let hp_ids = collect_custom_ids(&hp_data.components);
    for id in [
        "security_ui:hp_ch",
        "security_ui:hp_action",
        "security_ui:hp_toggle",
        "security_ui:hp_modal",
        "security_ui:hp_autocreate",
    ] {
        assert!(hp_ids.iter().any(|x| x == id), "missing {id}");
    }

    // Set honeypot channel & action
    app.router
        .handle_interaction(
            client.clone(),
            component_select(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{SECURITY_UI_PREFIX}hp_ch"),
                vec![HP_CH],
            ),
        )
        .await;
    let _ = last_resp(&client);
    app.router
        .handle_interaction(
            client.clone(),
            component_select(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{SECURITY_UI_PREFIX}hp_action"),
                vec!["rule_ban"],
            ),
        )
        .await;
    let _ = last_resp(&client);

    // Open honeypot modal & submit rule + delete_days
    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{SECURITY_UI_PREFIX}hp_modal"),
            ),
        )
        .await;
    let m = last_resp(&client);
    assert_eq!(m.kind, InteractionResponseType::Modal);
    assert_component_limits(&m.data.unwrap().components, true);

    app.router
        .handle_interaction(
            client.clone(),
            modal_submit(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{SECURITY_MODAL_PREFIX}honeypot_cfg"),
                &[("rule_number", "3"), ("delete_days", "5")],
            ),
        )
        .await;
    let hp_after_modal = last_resp(&client);
    assert_eq!(hp_after_modal.kind, InteractionResponseType::UpdateMessage);
    let sec = app.security_repo.get_settings(GUILD_ID).await.unwrap();
    assert_eq!(sec.honeypot_channel_id, HP_CH);
    assert_eq!(sec.honeypot_action, "rule_ban");
    assert_eq!(sec.honeypot_rule_number, Some(3));
    assert_eq!(sec.honeypot_delete_days, 5);

    // Open filters tab
    app.router
        .handle_interaction(
            client.clone(),
            component_select(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{SECURITY_UI_PREFIX}tab"),
                vec!["filters"],
            ),
        )
        .await;
    let f_resp = last_resp(&client);
    assert_eq!(f_resp.kind, InteractionResponseType::UpdateMessage);
    let f_data = f_resp.data.unwrap();
    assert_embed_limits(&f_data.embeds[0]);
    assert_themed(&f_data.embeds[0]);
    assert_component_limits(&f_data.components, false);
    assert_has_back_to_settings(&f_data.components);

    // Set security log channel, filter action, and custom domains modal
    app.router
        .handle_interaction(
            client.clone(),
            component_select(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{SECURITY_UI_PREFIX}log_ch"),
                vec![LOG_CH],
            ),
        )
        .await;
    let _ = last_resp(&client);

    app.router
        .handle_interaction(
            client.clone(),
            component_select(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{SECURITY_UI_PREFIX}filter_action"),
                vec!["delete_quarantine"],
            ),
        )
        .await;
    let _ = last_resp(&client);

    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{SECURITY_UI_PREFIX}domains_modal"),
            ),
        )
        .await;
    let dm = last_resp(&client);
    assert_eq!(dm.kind, InteractionResponseType::Modal);
    assert_component_limits(&dm.data.unwrap().components, true);

    app.router
        .handle_interaction(
            client.clone(),
            modal_submit(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{SECURITY_MODAL_PREFIX}domains"),
                &[
                    ("blocked_domains", "evil.example, scam.test"),
                    ("allowed_domains", "docs.example"),
                ],
            ),
        )
        .await;
    let _ = last_resp(&client);

    let sec = app.security_repo.get_settings(GUILD_ID).await.unwrap();
    assert_eq!(sec.security_log_channel_id, LOG_CH);
    assert_eq!(sec.link_action, "delete_quarantine");
    assert_eq!(sec.file_action, "delete_quarantine");
    assert_eq!(
        sec.custom_blocked_domains,
        vec!["evil.example", "scam.test"]
    );
    assert_eq!(sec.custom_allowed_domains, vec!["docs.example"]);

    // Clear log channel
    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{SECURITY_UI_PREFIX}log_ch_clear"),
            ),
        )
        .await;
    let _ = last_resp(&client);
    let sec = app.security_repo.get_settings(GUILD_ID).await.unwrap();
    assert!(sec.security_log_channel_id.is_empty());
}

#[tokio::test]
async fn security_antiraid_and_antinuke_tabs_are_admin_gated_and_validate_modals() {
    let app = setup_app().await;
    let client = setup_client();

    // Non-admin (MANAGE_GUILD only) cannot open antiraid/antinuke or toggle antinuke
    for cid in [
        "security_ui:toggle_antinuke",
        "security_ui:toggle_webhook",
        "security_ui:toggle_autorestore",
    ] {
        app.router
            .handle_interaction(
                client.clone(),
                component_click(MOD_ID, Permissions::MANAGE_GUILD, cid),
            )
            .await;
        let r = last_resp(&client);
        assert_eq!(r.kind, InteractionResponseType::ChannelMessageWithSource);
        assert!(r.data.unwrap().content.to_lowercase().contains("admin"));
    }

    for tab in ["antiraid", "antinuke"] {
        app.router
            .handle_interaction(
                client.clone(),
                component_select(
                    MOD_ID,
                    Permissions::MANAGE_GUILD,
                    &format!("{SECURITY_UI_PREFIX}tab"),
                    vec![tab],
                ),
            )
            .await;
        let r = last_resp(&client);
        assert_eq!(r.kind, InteractionResponseType::ChannelMessageWithSource);
        assert!(r.data.unwrap().content.to_lowercase().contains("admin"));
    }

    // Admin opens antiraid tab
    app.router
        .handle_interaction(
            client.clone(),
            component_select(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                &format!("{SECURITY_UI_PREFIX}tab"),
                vec!["antiraid"],
            ),
        )
        .await;
    let ar = last_resp(&client);
    assert_eq!(ar.kind, InteractionResponseType::UpdateMessage);
    let ar_data = ar.data.unwrap();
    assert_embed_limits(&ar_data.embeds[0]);
    assert_themed(&ar_data.embeds[0]);
    assert_component_limits(&ar_data.components, false);
    assert_has_back_to_settings(&ar_data.components);

    // Open antiraid modal, check limits, submit valid values
    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                &format!("{SECURITY_UI_PREFIX}ar_modal"),
            ),
        )
        .await;
    let ar_m = last_resp(&client);
    assert_eq!(ar_m.kind, InteractionResponseType::Modal);
    assert_component_limits(&ar_m.data.unwrap().components, true);

    app.router
        .handle_interaction(
            client.clone(),
            modal_submit(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                &format!("{SECURITY_MODAL_PREFIX}antiraid"),
                &[
                    ("min_account_age_days", "21"),
                    ("join_rate_limit", "8"),
                    ("join_rate_window_secs", "30"),
                    ("timeout_secs", "900"),
                ],
            ),
        )
        .await;
    let _ = last_resp(&client);
    let sec = app.security_repo.get_settings(GUILD_ID).await.unwrap();
    assert_eq!(sec.min_account_age_days, 21);
    assert_eq!(sec.join_rate_limit, 8);
    assert_eq!(sec.join_rate_window_secs, 30);
    assert_eq!(sec.anti_raid_timeout_secs, 900);

    // Admin opens antinuke tab and toggles all 3 flags
    app.router
        .handle_interaction(
            client.clone(),
            component_select(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                &format!("{SECURITY_UI_PREFIX}tab"),
                vec!["antinuke"],
            ),
        )
        .await;
    let an = last_resp(&client);
    assert_eq!(an.kind, InteractionResponseType::UpdateMessage);
    let an_data = an.data.unwrap();
    assert_embed_limits(&an_data.embeds[0]);
    assert_themed(&an_data.embeds[0]);
    assert_component_limits(&an_data.components, false);
    assert_has_back_to_settings(&an_data.components);

    let before = app.security_repo.get_settings(GUILD_ID).await.unwrap();
    for cid in [
        "security_ui:toggle_antinuke",
        "security_ui:toggle_webhook",
        "security_ui:toggle_autorestore",
    ] {
        app.router
            .handle_interaction(
                client.clone(),
                component_click(ADMIN_ID, Permissions::ADMINISTRATOR, cid),
            )
            .await;
        let _ = last_resp(&client);
    }
    let after = app.security_repo.get_settings(GUILD_ID).await.unwrap();
    assert_ne!(after.anti_nuke_enabled, before.anti_nuke_enabled);
    assert_ne!(
        after.webhook_protection_enabled,
        before.webhook_protection_enabled
    );
    assert_ne!(after.anti_nuke_auto_restore, before.anti_nuke_auto_restore);

    // Open antinuke modal, check limits
    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                &format!("{SECURITY_UI_PREFIX}an_modal"),
            ),
        )
        .await;
    let an_m = last_resp(&client);
    assert_eq!(an_m.kind, InteractionResponseType::Modal);
    assert_component_limits(&an_m.data.unwrap().components, true);

    // Reject invalid antinuke thresholds (0 / malformed)
    app.router
        .handle_interaction(
            client.clone(),
            modal_submit(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                &format!("{SECURITY_MODAL_PREFIX}antinuke"),
                &[
                    ("channel_delete", "0/10"),
                    ("role_delete", "3/10"),
                    ("ban_kick", "5/5/10"),
                    ("webhook_spam", "3/5/10"),
                ],
            ),
        )
        .await;
    let rej = last_resp(&client);
    assert_eq!(rej.kind, InteractionResponseType::ChannelMessageWithSource);

    // Accept valid antinuke thresholds
    app.router
        .handle_interaction(
            client.clone(),
            modal_submit(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                &format!("{SECURITY_MODAL_PREFIX}antinuke"),
                &[
                    ("channel_delete", "2/15"),
                    ("role_delete", "4/20"),
                    ("ban_kick", "6/7/30"),
                    ("webhook_spam", "3/8/12"),
                ],
            ),
        )
        .await;
    let ok = last_resp(&client);
    assert_eq!(ok.kind, InteractionResponseType::UpdateMessage);
    let sec = app.security_repo.get_settings(GUILD_ID).await.unwrap();
    assert_eq!(sec.channel_delete_limit, 2);
    assert_eq!(sec.channel_delete_window_secs, 15);
    assert_eq!(sec.role_delete_limit, 4);
    assert_eq!(sec.role_delete_window_secs, 20);
    assert_eq!(sec.ban_limit, 6);
    assert_eq!(sec.kick_limit, 7);
    assert_eq!(sec.ban_window_secs, 30);
    assert_eq!(sec.kick_window_secs, 30);
    assert_eq!(sec.webhook_spam_mention_limit, 3);
    assert_eq!(sec.webhook_spam_msg_limit, 8);
    assert_eq!(sec.webhook_spam_window_secs, 12);
}

#[tokio::test]
async fn security_isolation_tab_configures_quarantine_and_jail_with_hierarchy_guard() {
    let app = setup_app().await;
    let client = setup_client();

    // Open isolation tab (quarantine mode default)
    app.router
        .handle_interaction(
            client.clone(),
            component_select(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{SECURITY_UI_PREFIX}tab"),
                vec!["isolation"],
            ),
        )
        .await;
    let iso = last_resp(&client);
    assert_eq!(iso.kind, InteractionResponseType::UpdateMessage);
    let iso_data = iso.data.unwrap();
    assert_embed_limits(&iso_data.embeds[0]);
    assert_themed(&iso_data.embeds[0]);
    assert_component_limits(&iso_data.components, false);
    assert_has_back_to_settings(&iso_data.components);

    // Hierarchy guard rejects role above bot
    app.router
        .handle_interaction(
            client.clone(),
            component_select(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{SECURITY_UI_PREFIX}iso_role:quarantine"),
                vec![HIGH_ROLE],
            ),
        )
        .await;
    let rej = last_resp(&client);
    assert_eq!(rej.kind, InteractionResponseType::ChannelMessageWithSource);
    let sec = app.security_repo.get_settings(GUILD_ID).await.unwrap();
    assert!(sec.quarantine_role_id.is_empty());

    // Valid quarantine role & channel toggle
    app.router
        .handle_interaction(
            client.clone(),
            component_select(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{SECURITY_UI_PREFIX}iso_role:quarantine"),
                vec![QUARANTINE_ROLE],
            ),
        )
        .await;
    let _ = last_resp(&client);
    app.router
        .handle_interaction(
            client.clone(),
            component_select(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{SECURITY_UI_PREFIX}iso_ch:quarantine"),
                vec![GENERAL_CH],
            ),
        )
        .await;
    let _ = last_resp(&client);
    let sec = app.security_repo.get_settings(GUILD_ID).await.unwrap();
    assert_eq!(sec.quarantine_role_id, QUARANTINE_ROLE);
    assert_eq!(sec.quarantine_channel_ids, vec![GENERAL_CH]);

    // Toggling same channel removes it
    app.router
        .handle_interaction(
            client.clone(),
            component_select(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{SECURITY_UI_PREFIX}iso_ch:quarantine"),
                vec![GENERAL_CH],
            ),
        )
        .await;
    let _ = last_resp(&client);
    let sec = app.security_repo.get_settings(GUILD_ID).await.unwrap();
    assert!(sec.quarantine_channel_ids.is_empty());

    // Switch to jail mode and configure role + channel
    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{SECURITY_UI_PREFIX}iso_mode:jail"),
            ),
        )
        .await;
    let j = last_resp(&client);
    assert_eq!(j.kind, InteractionResponseType::UpdateMessage);
    let j_ids = collect_custom_ids(&j.data.unwrap().components);
    assert!(j_ids.iter().any(|x| x == "security_ui:iso_role:jail"));
    assert!(j_ids.iter().any(|x| x == "security_ui:iso_ch:jail"));
    assert!(j_ids.iter().any(|x| x == "security_ui:iso_mode:quarantine"));

    app.router
        .handle_interaction(
            client.clone(),
            component_select(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{SECURITY_UI_PREFIX}iso_role:jail"),
                vec![JAIL_ROLE],
            ),
        )
        .await;
    let _ = last_resp(&client);
    app.router
        .handle_interaction(
            client.clone(),
            component_select(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{SECURITY_UI_PREFIX}iso_ch:jail"),
                vec![JAIL_CH],
            ),
        )
        .await;
    let _ = last_resp(&client);
    let sec = app.security_repo.get_settings(GUILD_ID).await.unwrap();
    assert_eq!(sec.jail_role_id, JAIL_ROLE);
    assert_eq!(sec.jail_channel_ids, vec![JAIL_CH]);
}

#[tokio::test]
async fn bypass_interactive_manager_toggles_and_enforces_scope_permissions() {
    let app = setup_app().await;
    let client = setup_client();

    // /bypass panel opens themed interactive manager
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                "bypass",
                vec![subcmd("panel", vec![])],
            ),
        )
        .await;
    let p = last_resp(&client);
    assert_eq!(p.kind, InteractionResponseType::ChannelMessageWithSource);
    let p_data = p.data.unwrap();
    assert_embed_limits(&p_data.embeds[0]);
    assert_themed(&p_data.embeds[0]);
    assert_component_limits(&p_data.components, false);
    assert_has_back_to_settings(&p_data.components);
    assert_eq!(p_data.components.len(), 5);

    // /bypass list also attaches interactive manager components
    app.router
        .handle_interaction(
            client.clone(),
            slash(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                "bypass",
                vec![subcmd("list", vec![opt_str("scope", "link_filter")])],
            ),
        )
        .await;
    let lst = last_resp(&client);
    assert_component_limits(&lst.data.as_ref().unwrap().components, false);
    assert_has_back_to_settings(&lst.data.as_ref().unwrap().components);

    // Mod (MANAGE_GUILD only) CANNOT toggle privileged scopes (all, anti_nuke, webhook)
    for priv_scope in ["all", "anti_nuke", "webhook"] {
        app.router
            .handle_interaction(
                client.clone(),
                component_select(
                    MOD_ID,
                    Permissions::MANAGE_GUILD,
                    &format!("{BYPASS_UI_PREFIX}toggle_role:{priv_scope}"),
                    vec![TRUSTED_ROLE],
                ),
            )
            .await;
        let rej = last_resp(&client);
        assert_eq!(rej.kind, InteractionResponseType::ChannelMessageWithSource);
        assert!(rej.data.unwrap().content.to_lowercase().contains("admin"));
    }

    // Reject @everyone role bypass toggle
    app.router
        .handle_interaction(
            client.clone(),
            component_select(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                &format!("{BYPASS_UI_PREFIX}toggle_role:link_filter"),
                vec![GUILD_ID],
            ),
        )
        .await;
    let ev = last_resp(&client);
    assert_eq!(ev.kind, InteractionResponseType::ChannelMessageWithSource);

    // Mod CAN toggle role, channel, and user on link_filter scope (add then remove)
    app.router
        .handle_interaction(
            client.clone(),
            component_select(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{BYPASS_UI_PREFIX}toggle_role:link_filter"),
                vec![TRUSTED_ROLE],
            ),
        )
        .await;
    let _ = last_resp(&client);
    app.router
        .handle_interaction(
            client.clone(),
            component_select(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{BYPASS_UI_PREFIX}toggle_ch:link_filter"),
                vec![GENERAL_CH],
            ),
        )
        .await;
    let _ = last_resp(&client);
    app.router
        .handle_interaction(
            client.clone(),
            component_select(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{BYPASS_UI_PREFIX}toggle_user:link_filter"),
                vec![USER_ID],
            ),
        )
        .await;
    let _ = last_resp(&client);

    let entries = app
        .security_svc
        .bypass()
        .list_entries(GUILD_ID, Some(BypassScope::LinkFilter))
        .await
        .unwrap();
    assert_eq!(entries.len(), 3);

    // Toggle role again -> removes it
    app.router
        .handle_interaction(
            client.clone(),
            component_select(
                MOD_ID,
                Permissions::MANAGE_GUILD,
                &format!("{BYPASS_UI_PREFIX}toggle_role:link_filter"),
                vec![TRUSTED_ROLE],
            ),
        )
        .await;
    let _ = last_resp(&client);
    let entries = app
        .security_svc
        .bypass()
        .list_entries(GUILD_ID, Some(BypassScope::LinkFilter))
        .await
        .unwrap();
    assert_eq!(entries.len(), 2);
    assert!(!entries
        .iter()
        .any(|e| e.target_kind == BypassTargetKind::Role.as_str() && e.target_id == TRUSTED_ROLE));

    // Scope selector switches view in-place
    app.router
        .handle_interaction(
            client.clone(),
            component_select(
                ADMIN_ID,
                Permissions::ADMINISTRATOR,
                &format!("{BYPASS_UI_PREFIX}scope"),
                vec!["anti_nuke"],
            ),
        )
        .await;
    let sw = last_resp(&client);
    assert_eq!(sw.kind, InteractionResponseType::UpdateMessage);
    let sw_ids = collect_custom_ids(&sw.data.unwrap().components);
    assert!(sw_ids
        .iter()
        .any(|x| x == "bypass_ui:toggle_role:anti_nuke"));
}

#[tokio::test]
async fn bare_bypass_command_rejects_user_without_manage_guild() {
    let app = setup_app().await;
    let client = setup_client();

    app.router
        .handle_interaction(
            client.clone(),
            slash(
                USER_ID,
                Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES,
                "bypass",
                vec![],
            ),
        )
        .await;

    let resp = last_resp(&client);
    let data = resp.data.expect("expected ephemeral rejection data");
    assert!(
        data.embeds.is_empty(),
        "unauthorized user must not see panel"
    );
    assert_eq!(
        data.content,
        "You need Manage Server permission to manage bypass entries."
    );
}
