mod common;

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use common::{open_memory_db, FakeClient};
use kekse_bot::bot::{
    ActionRow, ApplicationCommandData, ButtonStyle, CommandOption, CommandOptionValue, Component,
    Embed, Interaction, InteractionData, InteractionResponse, InteractionResponseData,
    InteractionResponseType, InteractionType, Member, MessageComponentData, ModalInputValue,
    ModalSubmitData, Permissions, SelectMenuKind, User, EPHEMERAL_FLAG,
};
use kekse_bot::build_app;
use kekse_bot::escalation::{EscalationService, ESC_MODAL_PREFIX, ESC_UI_PREFIX};
use kekse_bot::logging::LoggingService;
use kekse_bot::moderation::ModerationService;
use kekse_bot::store::{
    EscalationRepo, GuildRepo, GuildSettings, LogRepo, RuleRepo, SecurityRepo, TimedBanRepo,
    WarningRepo,
};

const GUILD_ID: &str = "100000000000000030";
const BOT_ID: &str = "100000000000000031";
const ADMIN_ID: &str = "100000000000000032";
const USER_ID: &str = "100000000000000033";
const CH_GENERAL: &str = "200000000000000030";

struct TestHarness {
    client: Arc<FakeClient>,
    esc_svc: Arc<EscalationService>,
    security: Arc<SecurityRepo>,
    escalation: Arc<EscalationRepo>,
    clock_ms: Arc<AtomicI64>,
}

async fn setup_harness() -> TestHarness {
    let db = open_memory_db();
    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let warnings = Arc::new(WarningRepo::new(db.clone()));
    let rules = Arc::new(RuleRepo::new(db.clone()));
    let logs = Arc::new(LogRepo::new(db.clone()));
    let timed_bans = Arc::new(TimedBanRepo::new(db.clone()));
    let security = Arc::new(SecurityRepo::new(db.clone()));
    let escalation = Arc::new(EscalationRepo::new(db.clone()));

    guilds
        .upsert(GuildSettings {
            guild_id: GUILD_ID.to_string(),
            embed_color: "#12AB34".to_string(),
            embed_footer: "Custom Escalation Footer".to_string(),
            ..Default::default()
        })
        .await
        .unwrap();

    rules.set(GUILD_ID, 1, "No spam").await.unwrap();
    rules.set(GUILD_ID, 2, "No harassment").await.unwrap();

    let log_svc = Arc::new(LoggingService::new(
        logs,
        guilds.clone(),
        Some(timed_bans.clone()),
    ));
    let mod_svc = Arc::new(ModerationService::with_deps(
        Some(guilds.clone()),
        Some(warnings),
        Some(rules.clone()),
        Some(timed_bans),
        Some(log_svc),
    ));

    let clock_ms = Arc::new(AtomicI64::new(1_700_000_000_000));
    let clock_ref = Arc::clone(&clock_ms);
    let esc_svc = Arc::new(
        EscalationService::with_clock(
            security.clone(),
            escalation.clone(),
            rules.clone(),
            mod_svc,
            None,
            None,
            Arc::new(move || clock_ref.load(Ordering::SeqCst)),
        )
        .with_theme(guilds.clone(), 0x5865F2),
    );

    let client = Arc::new(FakeClient::new(BOT_ID));
    TestHarness {
        client,
        esc_svc,
        security,
        escalation,
        clock_ms,
    }
}

fn make_member(user_id: &str, perms: u64) -> Member {
    Member {
        guild_id: GUILD_ID.to_string(),
        user: Some(User {
            id: user_id.to_string(),
            username: format!("user_{user_id}"),
            ..Default::default()
        }),
        permissions: perms,
        ..Default::default()
    }
}

fn slash_cmd(user_id: &str, perms: u64, options: Vec<CommandOption>) -> Interaction {
    Interaction {
        id: "ix-cmd-1".to_string(),
        token: "tok".to_string(),
        guild_id: GUILD_ID.to_string(),
        channel_id: CH_GENERAL.to_string(),
        kind: InteractionType::ApplicationCommand,
        member: Some(make_member(user_id, perms)),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: "escalation".to_string(),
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

fn opt_user(name: &str, uid: &str) -> CommandOption {
    CommandOption {
        name: name.to_string(),
        value: CommandOptionValue::User(uid.to_string()),
    }
}

fn comp_ix(user_id: &str, perms: u64, custom_id: &str, values: Vec<&str>) -> Interaction {
    Interaction {
        id: "ix-comp-1".to_string(),
        token: "tok".to_string(),
        guild_id: GUILD_ID.to_string(),
        channel_id: CH_GENERAL.to_string(),
        kind: InteractionType::MessageComponent,
        member: Some(make_member(user_id, perms)),
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: custom_id.to_string(),
            values: values.into_iter().map(str::to_string).collect(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn modal_ix(user_id: &str, perms: u64, custom_id: &str, fields: Vec<(&str, &str)>) -> Interaction {
    let components = fields
        .into_iter()
        .map(|(id, val)| {
            vec![ModalInputValue {
                custom_id: id.to_string(),
                value: val.to_string(),
            }]
        })
        .collect();
    Interaction {
        id: "ix-modal-1".to_string(),
        token: "tok".to_string(),
        guild_id: GUILD_ID.to_string(),
        channel_id: CH_GENERAL.to_string(),
        kind: InteractionType::ModalSubmit,
        member: Some(make_member(user_id, perms)),
        data: InteractionData::ModalSubmit(ModalSubmitData {
            custom_id: custom_id.to_string(),
            components,
        }),
        ..Default::default()
    }
}

fn last_response(client: &FakeClient) -> InteractionResponse {
    client
        .responses()
        .last()
        .map(|r| r.resp.clone())
        .expect("expected interaction response")
}

fn response_count(client: &FakeClient) -> usize {
    client.responses().len()
}

fn assert_discord_bounds(data: &InteractionResponseData, is_modal: bool) {
    assert!(
        data.components.len() <= 5,
        "too many ActionRows: {}",
        data.components.len()
    );
    if is_modal {
        assert!(
            data.custom_id.chars().count() <= 100,
            "modal custom_id too long: {}",
            data.custom_id
        );
        let mut total_inputs = 0;
        for row in &data.components {
            assert_eq!(row.components.len(), 1, "modal row must have 1 TextInput");
            if let Component::TextInput {
                custom_id, label, ..
            } = &row.components[0]
            {
                total_inputs += 1;
                assert!(
                    custom_id.chars().count() <= 100,
                    "input custom_id too long: {custom_id}"
                );
                assert!(
                    label.chars().count() <= 45,
                    "modal label > 45 chars ({}): {label}",
                    label.chars().count()
                );
            } else {
                panic!("modal component must be TextInput");
            }
        }
        assert!(total_inputs <= 5, "too many modal inputs: {total_inputs}");
        return;
    }

    for row in &data.components {
        let mut buttons = 0;
        let mut selects = 0;
        for comp in &row.components {
            match comp {
                Component::Button { custom_id, .. } => {
                    buttons += 1;
                    assert!(
                        custom_id.chars().count() <= 100,
                        "button custom_id too long: {custom_id}"
                    );
                }
                Component::SelectMenu {
                    custom_id, options, ..
                } => {
                    selects += 1;
                    assert!(
                        custom_id.chars().count() <= 100,
                        "select custom_id too long: {custom_id}"
                    );
                    assert!(
                        options.len() <= 25,
                        "too many select options: {}",
                        options.len()
                    );
                }
                Component::TextInput { .. } => panic!("TextInput not allowed in message"),
            }
        }
        if selects > 0 {
            assert_eq!(
                row.components.len(),
                1,
                "SelectMenu must be sole component in row"
            );
        }
        assert!(buttons <= 5, "too many buttons in row: {buttons}");
    }

    for embed in &data.embeds {
        assert!(embed.title.chars().count() <= 256);
        assert!(embed.description.chars().count() <= 4096);
        assert!(embed.fields.len() <= 25);
        let mut total = embed.title.chars().count() + embed.description.chars().count();
        for f in &embed.fields {
            assert!(f.name.chars().count() <= 256);
            assert!(f.value.chars().count() <= 1024);
            total += f.name.chars().count() + f.value.chars().count();
        }
        if let Some(footer) = &embed.footer {
            assert!(footer.text.chars().count() <= 2048);
            total += footer.text.chars().count();
        }
        assert!(total <= 6000, "embed total > 6000 chars: {total}");
    }
}

fn collect_buttons(rows: &[ActionRow]) -> Vec<(String, String, ButtonStyle)> {
    let mut out = vec![];
    for row in rows {
        for c in &row.components {
            if let Component::Button {
                custom_id,
                label,
                style,
                ..
            } = c
            {
                out.push((custom_id.clone(), label.clone(), *style));
            }
        }
    }
    out
}

fn collect_selects(rows: &[ActionRow]) -> Vec<(String, SelectMenuKind, usize)> {
    let mut out = vec![];
    for row in rows {
        for c in &row.components {
            if let Component::SelectMenu {
                custom_id,
                kind,
                options,
                ..
            } = c
            {
                out.push((custom_id.clone(), *kind, options.len()));
            }
        }
    }
    out
}

#[tokio::test]
async fn panel_entry_points_open_themed_dashboard_without_defer() {
    let h = setup_harness().await;

    // 1. /escalation (no subcommand)
    h.esc_svc
        .handle_escalation_cmd(
            h.client.clone(),
            slash_cmd(ADMIN_ID, Permissions::MANAGE_GUILD, vec![]),
        )
        .await;
    assert_eq!(response_count(&h.client), 1);
    let resp = last_response(&h.client);
    assert_eq!(resp.kind, InteractionResponseType::ChannelMessageWithSource);
    let data = resp.data.as_ref().unwrap();
    assert_eq!(data.flags, EPHEMERAL_FLAG);
    assert_discord_bounds(data, false);
    let embed: &Embed = &data.embeds[0];
    assert_eq!(embed.title, "Escalation — Manager");
    assert_eq!(embed.color, Some(0x12AB34));
    assert_eq!(
        embed.footer.as_ref().map(|f| f.text.as_str()),
        Some("Custom Escalation Footer")
    );
    let buttons = collect_buttons(&data.components);
    assert!(buttons
        .iter()
        .any(|(id, label, style)| id == "settings_ui:nav:overview"
            && label == "Back to Settings"
            && *style == ButtonStyle::Secondary));

    // 2. /escalation panel
    h.esc_svc
        .handle_escalation_cmd(
            h.client.clone(),
            slash_cmd(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                vec![subcmd("panel", vec![])],
            ),
        )
        .await;
    assert_eq!(response_count(&h.client), 2);
    assert_eq!(
        last_response(&h.client).kind,
        InteractionResponseType::ChannelMessageWithSource
    );

    // 3. /escalation status (without user)
    h.esc_svc
        .handle_escalation_cmd(
            h.client.clone(),
            slash_cmd(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                vec![subcmd("status", vec![])],
            ),
        )
        .await;
    assert_eq!(response_count(&h.client), 3);
    assert_eq!(
        last_response(&h.client).kind,
        InteractionResponseType::ChannelMessageWithSource
    );

    // 4. /escalation status user:<id> MUST still defer + reply with "**{points}** decayed points"
    h.esc_svc
        .handle_escalation_cmd(
            h.client.clone(),
            slash_cmd(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                vec![subcmd("status", vec![opt_user("user", USER_ID)])],
            ),
        )
        .await;
    assert_eq!(
        last_response(&h.client).kind,
        InteractionResponseType::DeferredChannelMessageWithSource
    );
    let edit_text = h
        .client
        .edits()
        .last()
        .map(|e| e.content.clone())
        .unwrap_or_default();
    assert!(edit_text.contains("**0** decayed points"));
}

#[tokio::test]
async fn toggle_config_rules_tiers_and_inspection_flows() {
    let h = setup_harness().await;

    // Toggle ON
    h.esc_svc
        .handle_escalation_component(
            h.client.clone(),
            comp_ix(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                &format!("{ESC_UI_PREFIX}toggle"),
                vec![],
            ),
        )
        .await;
    let resp = last_response(&h.client);
    assert_eq!(resp.kind, InteractionResponseType::UpdateMessage);
    let data = resp.data.as_ref().unwrap();
    assert_discord_bounds(data, false);
    assert!(data.embeds[0].description.starts_with("> "));
    assert!(
        h.security
            .get_settings(GUILD_ID)
            .await
            .unwrap()
            .escalation_enabled
    );

    // Open config modal
    h.esc_svc
        .handle_escalation_component(
            h.client.clone(),
            comp_ix(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                &format!("{ESC_UI_PREFIX}config_modal"),
                vec![],
            ),
        )
        .await;
    let modal_resp = last_response(&h.client);
    assert_eq!(modal_resp.kind, InteractionResponseType::Modal);
    let modal_data = modal_resp.data.as_ref().unwrap();
    assert_eq!(modal_data.custom_id, format!("{ESC_MODAL_PREFIX}config"));
    assert_discord_bounds(modal_data, true);

    // Submit invalid config (negative decay) -> ephemeral error, settings unchanged
    h.esc_svc
        .handle_escalation_modal(
            h.client.clone(),
            modal_ix(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                &format!("{ESC_MODAL_PREFIX}config"),
                vec![("decay_per_day", "-5"), ("default_rule_number", "1")],
            ),
        )
        .await;
    let err_resp = last_response(&h.client);
    assert_eq!(
        err_resp.kind,
        InteractionResponseType::ChannelMessageWithSource
    );
    assert_eq!(
        h.security
            .get_settings(GUILD_ID)
            .await
            .unwrap()
            .escalation_decay_per_day,
        0
    );

    // Submit invalid config (non-existent default rule 99) -> error
    h.esc_svc
        .handle_escalation_modal(
            h.client.clone(),
            modal_ix(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                &format!("{ESC_MODAL_PREFIX}config"),
                vec![("decay_per_day", "3"), ("default_rule_number", "99")],
            ),
        )
        .await;
    assert_eq!(
        last_response(&h.client).kind,
        InteractionResponseType::ChannelMessageWithSource
    );

    // Submit valid config
    h.esc_svc
        .handle_escalation_modal(
            h.client.clone(),
            modal_ix(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                &format!("{ESC_MODAL_PREFIX}config"),
                vec![("decay_per_day", "3"), ("default_rule_number", "1")],
            ),
        )
        .await;
    let ok_resp = last_response(&h.client);
    assert_eq!(ok_resp.kind, InteractionResponseType::UpdateMessage);
    assert_discord_bounds(ok_resp.data.as_ref().unwrap(), false);
    let saved = h.security.get_settings(GUILD_ID).await.unwrap();
    assert_eq!(saved.escalation_decay_per_day, 3);
    assert_eq!(saved.default_filter_rule_number, Some(1));

    // Rule pick -> opens modal esc_modal:rule_pts:2
    h.esc_svc
        .handle_escalation_component(
            h.client.clone(),
            comp_ix(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                &format!("{ESC_UI_PREFIX}rule_pick"),
                vec!["2"],
            ),
        )
        .await;
    let rule_modal = last_response(&h.client);
    assert_eq!(rule_modal.kind, InteractionResponseType::Modal);
    let rule_modal_data = rule_modal.data.as_ref().unwrap();
    assert_eq!(
        rule_modal_data.custom_id,
        format!("{ESC_MODAL_PREFIX}rule_pts:2")
    );
    assert_discord_bounds(rule_modal_data, true);

    // Submit esc_modal:rule_pts:2
    h.esc_svc
        .handle_escalation_modal(
            h.client.clone(),
            modal_ix(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                &format!("{ESC_MODAL_PREFIX}rule_pts:2"),
                vec![("points", "15")],
            ),
        )
        .await;
    assert_eq!(
        last_response(&h.client).kind,
        InteractionResponseType::UpdateMessage
    );
    assert_eq!(
        h.escalation.get_rule_points(GUILD_ID, 2).await.unwrap(),
        Some(15)
    );

    // Open rule_modal button & submit esc_modal:rule_pts
    h.esc_svc
        .handle_escalation_component(
            h.client.clone(),
            comp_ix(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                &format!("{ESC_UI_PREFIX}rule_modal"),
                vec![],
            ),
        )
        .await;
    assert_eq!(
        last_response(&h.client).kind,
        InteractionResponseType::Modal
    );
    assert_discord_bounds(last_response(&h.client).data.as_ref().unwrap(), true);

    h.esc_svc
        .handle_escalation_modal(
            h.client.clone(),
            modal_ix(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                &format!("{ESC_MODAL_PREFIX}rule_pts"),
                vec![("rule_number", "1"), ("points", "10")],
            ),
        )
        .await;
    assert_eq!(
        h.escalation.get_rule_points(GUILD_ID, 1).await.unwrap(),
        Some(10)
    );

    // Open add_tier modal & test validation + valid tiers (warn, timeout, jail, rule_ban)
    h.esc_svc
        .handle_escalation_component(
            h.client.clone(),
            comp_ix(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                &format!("{ESC_UI_PREFIX}tier_modal"),
                vec![],
            ),
        )
        .await;
    assert_eq!(
        last_response(&h.client).kind,
        InteractionResponseType::Modal
    );
    assert_discord_bounds(last_response(&h.client).data.as_ref().unwrap(), true);

    // Invalid timeout (missing duration)
    h.esc_svc
        .handle_escalation_modal(
            h.client.clone(),
            modal_ix(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                &format!("{ESC_MODAL_PREFIX}add_tier"),
                vec![
                    ("threshold_points", "10"),
                    ("action", "timeout"),
                    ("duration", ""),
                    ("rule_number", ""),
                ],
            ),
        )
        .await;
    assert_eq!(
        last_response(&h.client).kind,
        InteractionResponseType::ChannelMessageWithSource
    );

    // Invalid timeout (29d > 28d)
    h.esc_svc
        .handle_escalation_modal(
            h.client.clone(),
            modal_ix(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                &format!("{ESC_MODAL_PREFIX}add_tier"),
                vec![
                    ("threshold_points", "10"),
                    ("action", "timeout"),
                    ("duration", "29d"),
                    ("rule_number", ""),
                ],
            ),
        )
        .await;
    assert_eq!(
        last_response(&h.client).kind,
        InteractionResponseType::ChannelMessageWithSource
    );

    // Invalid rule_ban (missing rule_number)
    h.esc_svc
        .handle_escalation_modal(
            h.client.clone(),
            modal_ix(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                &format!("{ESC_MODAL_PREFIX}add_tier"),
                vec![
                    ("threshold_points", "30"),
                    ("action", "rule_ban"),
                    ("duration", ""),
                    ("rule_number", ""),
                ],
            ),
        )
        .await;
    assert_eq!(
        last_response(&h.client).kind,
        InteractionResponseType::ChannelMessageWithSource
    );

    // Valid warn, timeout, jail, rule_ban
    for (thresh, action, dur, rn) in [
        ("5", "warn", "", ""),
        ("10", "timeout", "1h", ""),
        ("20", "jail", "", ""),
        ("30", "rule_ban", "", "1"),
    ] {
        h.esc_svc
            .handle_escalation_modal(
                h.client.clone(),
                modal_ix(
                    ADMIN_ID,
                    Permissions::MANAGE_GUILD,
                    &format!("{ESC_MODAL_PREFIX}add_tier"),
                    vec![
                        ("threshold_points", thresh),
                        ("action", action),
                        ("duration", dur),
                        ("rule_number", rn),
                    ],
                ),
            )
            .await;
        assert_eq!(
            last_response(&h.client).kind,
            InteractionResponseType::UpdateMessage
        );
    }
    assert_eq!(h.escalation.list_tiers(GUILD_ID).await.unwrap().len(), 4);

    // Remove tier 20 via StringSelectMenu
    h.esc_svc
        .handle_escalation_component(
            h.client.clone(),
            comp_ix(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                &format!("{ESC_UI_PREFIX}remove_tier"),
                vec!["20"],
            ),
        )
        .await;
    let rm_resp = last_response(&h.client);
    assert_eq!(rm_resp.kind, InteractionResponseType::UpdateMessage);
    assert_discord_bounds(rm_resp.data.as_ref().unwrap(), false);
    assert_eq!(h.escalation.list_tiers(GUILD_ID).await.unwrap().len(), 3);

    // Inspect user via native UserSelectMenu
    let now = h.clock_ms.load(Ordering::SeqCst);
    h.escalation
        .set_user_points(GUILD_ID, USER_ID, 8, now)
        .await
        .unwrap();

    h.esc_svc
        .handle_escalation_component(
            h.client.clone(),
            comp_ix(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                &format!("{ESC_UI_PREFIX}inspect_user"),
                vec![USER_ID],
            ),
        )
        .await;
    let insp_resp = last_response(&h.client);
    assert_eq!(insp_resp.kind, InteractionResponseType::UpdateMessage);
    let insp_data = insp_resp.data.as_ref().unwrap();
    assert_discord_bounds(insp_data, false);
    let selects = collect_selects(&insp_data.components);
    assert!(selects
        .iter()
        .any(|(id, kind, _)| id == "esc_ui:inspect_user" && *kind == SelectMenuKind::User));
    assert!(insp_data.embeds[0]
        .fields
        .iter()
        .any(|f| f.name == "Inspected Member" && f.value.contains("8")));
    let buttons = collect_buttons(&insp_data.components);
    assert!(buttons.iter().any(
        |(id, _, style)| id == &format!("esc_ui:reset_user:{USER_ID}")
            && *style == ButtonStyle::Danger
    ));
    assert!(buttons.iter().any(|(id, _, _)| id == "esc_ui:refresh"));

    // Reset user points
    h.esc_svc
        .handle_escalation_component(
            h.client.clone(),
            comp_ix(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                &format!("{ESC_UI_PREFIX}reset_user:{USER_ID}"),
                vec![],
            ),
        )
        .await;
    let reset_resp = last_response(&h.client);
    assert_eq!(reset_resp.kind, InteractionResponseType::UpdateMessage);
    assert_eq!(
        h.escalation
            .get_user_points_decayed(GUILD_ID, USER_ID, 3, now)
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn permission_denied_for_non_manager_and_router_wiring() {
    let h = setup_harness().await;
    let no_perm = Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES;

    // Slash command denied
    h.esc_svc
        .handle_escalation_cmd(
            h.client.clone(),
            slash_cmd(USER_ID, no_perm, vec![subcmd("panel", vec![])]),
        )
        .await;
    assert!(last_response(&h.client)
        .data
        .as_ref()
        .unwrap()
        .content
        .contains("Manage Server"));

    // Component denied
    h.esc_svc
        .handle_escalation_component(
            h.client.clone(),
            comp_ix(USER_ID, no_perm, &format!("{ESC_UI_PREFIX}toggle"), vec![]),
        )
        .await;
    assert!(last_response(&h.client)
        .data
        .as_ref()
        .unwrap()
        .content
        .contains("Manage Server"));

    // Modal denied
    h.esc_svc
        .handle_escalation_modal(
            h.client.clone(),
            modal_ix(
                USER_ID,
                no_perm,
                &format!("{ESC_MODAL_PREFIX}config"),
                vec![("decay_per_day", "1")],
            ),
        )
        .await;
    assert!(last_response(&h.client)
        .data
        .as_ref()
        .unwrap()
        .content
        .contains("Manage Server"));

    // Verify full WiredApp router dispatches esc_ui: and esc_modal: and /escalation panel
    let db = open_memory_db();
    let app = build_app(db, "Kekse");
    let client = Arc::new(FakeClient::new(BOT_ID));
    app.router
        .handle_interaction(
            client.clone(),
            slash_cmd(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                vec![subcmd("panel", vec![])],
            ),
        )
        .await;
    assert_eq!(
        last_response(&client).kind,
        InteractionResponseType::ChannelMessageWithSource
    );
    app.router
        .handle_interaction(
            client.clone(),
            comp_ix(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                &format!("{ESC_UI_PREFIX}toggle"),
                vec![],
            ),
        )
        .await;
    assert_eq!(
        last_response(&client).kind,
        InteractionResponseType::UpdateMessage
    );
}

#[tokio::test]
async fn invalid_config_and_rule_points_modals_do_not_corrupt_state() {
    let h = setup_harness().await;

    // Seed valid config and rule points first
    h.esc_svc
        .handle_escalation_modal(
            h.client.clone(),
            modal_ix(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                &format!("{ESC_MODAL_PREFIX}config"),
                vec![("decay_per_day", "4"), ("default_rule_number", "1")],
            ),
        )
        .await;
    assert_eq!(
        last_response(&h.client).kind,
        InteractionResponseType::UpdateMessage
    );

    h.esc_svc
        .handle_escalation_modal(
            h.client.clone(),
            modal_ix(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                &format!("{ESC_MODAL_PREFIX}rule_pts:1"),
                vec![("points", "12")],
            ),
        )
        .await;
    assert_eq!(
        last_response(&h.client).kind,
        InteractionResponseType::UpdateMessage
    );

    // 1. Submit non-numeric decay_per_day in config modal
    h.esc_svc
        .handle_escalation_modal(
            h.client.clone(),
            modal_ix(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                &format!("{ESC_MODAL_PREFIX}config"),
                vec![("decay_per_day", "abc"), ("default_rule_number", "2")],
            ),
        )
        .await;
    let cfg_err = last_response(&h.client);
    assert_eq!(
        cfg_err.kind,
        InteractionResponseType::ChannelMessageWithSource
    );
    let cfg_err_data = cfg_err.data.as_ref().unwrap();
    assert_eq!(cfg_err_data.flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);
    assert!(!cfg_err_data.content.is_empty());

    // Existing config remains unchanged
    let settings = h.security.get_settings(GUILD_ID).await.unwrap();
    assert_eq!(settings.escalation_decay_per_day, 4);
    assert_eq!(settings.default_filter_rule_number, Some(1));

    // 2. Submit non-numeric points in rule_pts:1 modal
    h.esc_svc
        .handle_escalation_modal(
            h.client.clone(),
            modal_ix(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                &format!("{ESC_MODAL_PREFIX}rule_pts:1"),
                vec![("points", "not_a_number")],
            ),
        )
        .await;
    let pts_err = last_response(&h.client);
    assert_eq!(
        pts_err.kind,
        InteractionResponseType::ChannelMessageWithSource
    );
    let pts_err_data = pts_err.data.as_ref().unwrap();
    assert_eq!(pts_err_data.flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);
    assert!(!pts_err_data.content.is_empty());

    // Existing rule points remain unchanged
    assert_eq!(
        h.escalation.get_rule_points(GUILD_ID, 1).await.unwrap(),
        Some(12)
    );

    // 3. Submit non-numeric points in generic rule_pts modal
    h.esc_svc
        .handle_escalation_modal(
            h.client.clone(),
            modal_ix(
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                &format!("{ESC_MODAL_PREFIX}rule_pts"),
                vec![("rule_number", "1"), ("points", "xyz")],
            ),
        )
        .await;
    let gen_err = last_response(&h.client);
    assert_eq!(
        gen_err.kind,
        InteractionResponseType::ChannelMessageWithSource
    );
    assert!(!gen_err.data.as_ref().unwrap().content.is_empty());
    assert_eq!(
        h.escalation.get_rule_points(GUILD_ID, 1).await.unwrap(),
        Some(12)
    );
}
