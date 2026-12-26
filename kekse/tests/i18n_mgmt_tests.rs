mod common;

use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use common::{open_memory_db, FakeClient};
use kekse_bot::bot::{
    ApiQueue, ApplicationCommandData, CommandOption, CommandOptionValue, Component,
    GuildRoleDetails, Interaction, InteractionData, InteractionType, Member, MessageComponentData,
    ModalInputValue, ModalSubmitData, Permissions, User,
};
use kekse_bot::escalation::{EscalationService, ESC_MODAL_PREFIX, ESC_UI_PREFIX};
use kekse_bot::logging::LoggingService;
use kekse_bot::moderation::ModerationService;
use kekse_bot::quarantine::QuarantineService;
use kekse_bot::store::{
    EscalationRepo, GuildRepo, GuildSettings, LogRepo, RestrictedKind, RuleRepo, SecurityRepo,
    TimedBanRepo, WarningRepo,
};

const GUILD_ID: &str = "100000000000000060";
const OWNER_ID: &str = "100000000000000061";
const BOT_ID: &str = "100000000000000062";
const ADMIN_ID: &str = "100000000000000063";
const USER_ID: &str = "100000000000000064";
const CH_GENERAL: &str = "200000000000000060";

struct MgmtHarness {
    client: Arc<FakeClient>,
    quarantine: Arc<QuarantineService>,
    esc_svc: Arc<EscalationService>,
    security: Arc<SecurityRepo>,
}

async fn setup_harness() -> MgmtHarness {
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
            ..Default::default()
        })
        .await
        .unwrap();
    rules.set(GUILD_ID, 1, "No spam").await.unwrap();
    rules.set(GUILD_ID, 2, "No harassment").await.unwrap();

    let client = Arc::new(FakeClient::new(BOT_ID));
    {
        let mut st = client.state.lock().unwrap();
        st.guild_names
            .insert(GUILD_ID.to_string(), "Test Guild".to_string());
        st.guild_owners
            .insert(GUILD_ID.to_string(), OWNER_ID.to_string());
        st.member_positions
            .insert((GUILD_ID.to_string(), BOT_ID.to_string()), Ok((50, true)));
        st.member_positions
            .insert((GUILD_ID.to_string(), ADMIN_ID.to_string()), Ok((40, true)));
        st.member_positions
            .insert((GUILD_ID.to_string(), USER_ID.to_string()), Ok((10, false)));
        st.member_permissions.insert(
            (GUILD_ID.to_string(), BOT_ID.to_string()),
            Ok(Permissions::ALL),
        );
        st.guild_roles.insert(
            GUILD_ID.to_string(),
            vec![GuildRoleDetails {
                id: GUILD_ID.to_string(),
                name: "@everyone".to_string(),
                position: 0,
                permissions: Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES,
                ..Default::default()
            }],
        );
    }

    let api_queue = Arc::new(ApiQueue::for_tests());
    let quarantine = Arc::new(QuarantineService::new(
        security.clone(),
        Some(rules.clone()),
        api_queue,
        None,
        None,
    ));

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
            escalation,
            rules,
            mod_svc,
            None,
            None,
            Arc::new(move || clock_ref.load(Ordering::SeqCst)),
        )
        .with_theme(guilds, 0x5865F2),
    );

    MgmtHarness {
        client,
        quarantine,
        esc_svc,
        security,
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

fn cmd_ix(
    name: &str,
    user_id: &str,
    perms: u64,
    locale: &str,
    options: Vec<CommandOption>,
) -> Interaction {
    Interaction {
        id: "ix-cmd".to_string(),
        token: "tok".to_string(),
        guild_id: GUILD_ID.to_string(),
        channel_id: CH_GENERAL.to_string(),
        locale: locale.to_string(),
        kind: InteractionType::ApplicationCommand,
        member: Some(make_member(user_id, perms)),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: name.to_string(),
            options,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn comp_ix(custom_id: &str, locale: &str, values: Vec<&str>) -> Interaction {
    Interaction {
        id: "ix-comp".to_string(),
        token: "tok".to_string(),
        guild_id: GUILD_ID.to_string(),
        channel_id: CH_GENERAL.to_string(),
        locale: locale.to_string(),
        kind: InteractionType::MessageComponent,
        member: Some(make_member(ADMIN_ID, Permissions::ADMINISTRATOR)),
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: custom_id.to_string(),
            values: values.into_iter().map(str::to_string).collect(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn modal_ix(custom_id: &str, locale: &str, fields: Vec<(&str, &str)>) -> Interaction {
    Interaction {
        id: "ix-modal".to_string(),
        token: "tok".to_string(),
        guild_id: GUILD_ID.to_string(),
        channel_id: CH_GENERAL.to_string(),
        locale: locale.to_string(),
        kind: InteractionType::ModalSubmit,
        member: Some(make_member(ADMIN_ID, Permissions::ADMINISTRATOR)),
        data: InteractionData::ModalSubmit(ModalSubmitData {
            custom_id: custom_id.to_string(),
            components: fields
                .into_iter()
                .map(|(k, v)| {
                    vec![ModalInputValue {
                        custom_id: k.to_string(),
                        value: v.to_string(),
                    }]
                })
                .collect(),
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

fn opt_int(name: &str, v: i64) -> CommandOption {
    CommandOption {
        name: name.to_string(),
        value: CommandOptionValue::Integer(v),
    }
}

fn opt_str(name: &str, v: &str) -> CommandOption {
    CommandOption {
        name: name.to_string(),
        value: CommandOptionValue::String(v.to_string()),
    }
}

fn opt_bool(name: &str, v: bool) -> CommandOption {
    CommandOption {
        name: name.to_string(),
        value: CommandOptionValue::Boolean(v),
    }
}

fn last_reply_content(client: &FakeClient) -> String {
    let st = client.state.lock().unwrap();
    if let Some(last) = st.edits.last() {
        return last.content.clone();
    }
    st.responses
        .last()
        .and_then(|r| r.resp.data.as_ref())
        .map(|d| d.content.clone())
        .unwrap_or_default()
}

fn clear_responses(client: &FakeClient) {
    let mut st = client.state.lock().unwrap();
    st.responses.clear();
    st.edits.clear();
}

#[tokio::test]
async fn quarantine_and_unquarantine_localize_en_tr_de_ch() {
    let h = setup_harness().await;

    // Missing permission replies
    for (locale, expected) in [
        (
            "",
            "You need Moderate Members permission to use this command.",
        ),
        ("tr", "Üyeleri Yönet"),
        ("de-CH", "Mitglieder moderieren"),
    ] {
        clear_responses(&h.client);
        h.quarantine
            .handle_quarantine_cmd(
                h.client.clone(),
                cmd_ix("quarantine", USER_ID, 0, locale, vec![]),
                RestrictedKind::Quarantine,
            )
            .await;
        let msg = last_reply_content(&h.client);
        assert!(
            msg.contains(expected),
            "quarantine perm locale={locale}: got `{msg}`"
        );
    }

    // Apply & release in EN, TR, DE-CH
    for (locale, applied_sub, released_sub) in [
        ("", "Quarantine applied to", "Released <@"),
        ("tr", "Karantina uygulandı", "çıkarıldı"),
        ("de-CH", "Quarantäne wurde auf", "entlassen"),
    ] {
        clear_responses(&h.client);
        h.quarantine
            .handle_quarantine_cmd(
                h.client.clone(),
                cmd_ix(
                    "quarantine",
                    ADMIN_ID,
                    Permissions::MODERATE_MEMBERS,
                    locale,
                    vec![opt_user("user", USER_ID)],
                ),
                RestrictedKind::Quarantine,
            )
            .await;
        let apply_msg = last_reply_content(&h.client);
        assert!(
            apply_msg.contains(applied_sub),
            "quarantine apply locale={locale}: got `{apply_msg}`"
        );

        clear_responses(&h.client);
        h.quarantine
            .handle_release_cmd(
                h.client.clone(),
                cmd_ix(
                    "unquarantine",
                    ADMIN_ID,
                    Permissions::MODERATE_MEMBERS,
                    locale,
                    vec![opt_user("user", USER_ID)],
                ),
                RestrictedKind::Quarantine,
            )
            .await;
        let release_msg = last_reply_content(&h.client);
        assert!(
            release_msg.contains(released_sub),
            "unquarantine release locale={locale}: got `{release_msg}`"
        );
    }

    // Self-target error & not-in-quarantine error
    clear_responses(&h.client);
    h.quarantine
        .handle_quarantine_cmd(
            h.client.clone(),
            cmd_ix(
                "quarantine",
                ADMIN_ID,
                Permissions::MODERATE_MEMBERS,
                "tr",
                vec![opt_user("user", ADMIN_ID)],
            ),
            RestrictedKind::Quarantine,
        )
        .await;
    assert!(
        last_reply_content(&h.client).contains("Kendinizi veya botu"),
        "tr self-target: {}",
        last_reply_content(&h.client)
    );

    clear_responses(&h.client);
    h.quarantine
        .handle_release_cmd(
            h.client.clone(),
            cmd_ix(
                "unquarantine",
                ADMIN_ID,
                Permissions::MODERATE_MEMBERS,
                "de-CH",
                vec![opt_user("user", USER_ID)],
            ),
            RestrictedKind::Quarantine,
        )
        .await;
    assert!(
        last_reply_content(&h.client).contains("derzeit nicht"),
        "de-CH not in quarantine: {}",
        last_reply_content(&h.client)
    );
}

#[tokio::test]
async fn jail_and_unjail_localize_en_tr_de_ch() {
    let h = setup_harness().await;

    for (locale, applied_sub, released_sub) in [
        ("", "Jail applied to", "Released <@"),
        ("tr", "Hapis uygulandı", "hapisten çıkarıldı"),
        ("de-CH", "Gefängnis wurde auf", "Gefängnis entlassen"),
    ] {
        clear_responses(&h.client);
        h.quarantine
            .handle_quarantine_cmd(
                h.client.clone(),
                cmd_ix(
                    "jail",
                    ADMIN_ID,
                    Permissions::MODERATE_MEMBERS,
                    locale,
                    vec![opt_user("user", USER_ID)],
                ),
                RestrictedKind::Jail,
            )
            .await;
        let apply_msg = last_reply_content(&h.client);
        assert!(
            apply_msg.contains(applied_sub),
            "jail apply locale={locale}: got `{apply_msg}`"
        );

        clear_responses(&h.client);
        h.quarantine
            .handle_release_cmd(
                h.client.clone(),
                cmd_ix(
                    "unjail",
                    ADMIN_ID,
                    Permissions::MODERATE_MEMBERS,
                    locale,
                    vec![opt_user("user", USER_ID)],
                ),
                RestrictedKind::Jail,
            )
            .await;
        let release_msg = last_reply_content(&h.client);
        assert!(
            release_msg.contains(released_sub),
            "unjail release locale={locale}: got `{release_msg}`"
        );
    }
}

#[tokio::test]
async fn escalation_commands_localize_en_tr_de_ch() {
    let h = setup_harness().await;

    // Missing permission
    for (locale, expected) in [
        (
            "",
            "You need Manage Server or Administrator permission to manage escalation.",
        ),
        ("tr", "Sunucuyu Yönet"),
        ("de-CH", "Server verwalten"),
    ] {
        clear_responses(&h.client);
        h.esc_svc
            .handle_escalation_cmd(
                h.client.clone(),
                cmd_ix("escalation", USER_ID, 0, locale, vec![]),
            )
            .await;
        let msg = last_reply_content(&h.client);
        assert!(
            msg.contains(expected),
            "escalation perm locale={locale}: got `{msg}`"
        );
    }

    // Subcommands in EN, TR, DE-CH
    for (locale, rule_sub, tier_sub, cfg_sub, status_sub, reset_sub, rem_sub) in [
        (
            "",
            "now awards **5** escalation points",
            "Saved escalation tier at **10** points",
            "Escalation config updated",
            "Escalation status for <@",
            "Reset escalation points",
            "Removed escalation tier at **10** points",
        ),
        (
            "tr",
            "**5** kademeli ceza puanı",
            "**10** puanda kademeli ceza seviyesi",
            "Kademeli ceza yapılandırması güncellendi",
            "kademeli ceza durumu:",
            "puanları **0** olarak sıfırlandı",
            "**10** puandaki kademeli ceza seviyesi kaldırıldı",
        ),
        (
            "de-CH",
            "vergibt nun **5** Eskalationspunkte",
            "Eskalationsstufe bei **10** Punkten gespeichert",
            "Eskalationskonfiguration aktualisiert",
            "Eskalationsstatus für <@",
            "auf **0** zurückgesetzt",
            "Eskalationsstufe bei **10** Punkten entfernt",
        ),
    ] {
        clear_responses(&h.client);
        h.esc_svc
            .handle_escalation_cmd(
                h.client.clone(),
                cmd_ix(
                    "escalation",
                    ADMIN_ID,
                    Permissions::MANAGE_GUILD,
                    locale,
                    vec![subcmd(
                        "set-rule",
                        vec![opt_int("rule_number", 1), opt_int("points", 5)],
                    )],
                ),
            )
            .await;
        let msg = last_reply_content(&h.client);
        assert!(msg.contains(rule_sub), "set-rule {locale}: {msg}");

        clear_responses(&h.client);
        h.esc_svc
            .handle_escalation_cmd(
                h.client.clone(),
                cmd_ix(
                    "escalation",
                    ADMIN_ID,
                    Permissions::MANAGE_GUILD,
                    locale,
                    vec![subcmd(
                        "add-tier",
                        vec![
                            opt_int("threshold_points", 10),
                            opt_str("action", "timeout"),
                            opt_str("duration", "1h"),
                        ],
                    )],
                ),
            )
            .await;
        let msg = last_reply_content(&h.client);
        assert!(msg.contains(tier_sub), "add-tier {locale}: {msg}");

        clear_responses(&h.client);
        h.esc_svc
            .handle_escalation_cmd(
                h.client.clone(),
                cmd_ix(
                    "escalation",
                    ADMIN_ID,
                    Permissions::MANAGE_GUILD,
                    locale,
                    vec![subcmd(
                        "config",
                        vec![opt_bool("enabled", true), opt_int("decay_per_day", 2)],
                    )],
                ),
            )
            .await;
        let msg = last_reply_content(&h.client);
        assert!(msg.contains(cfg_sub), "config {locale}: {msg}");

        clear_responses(&h.client);
        h.esc_svc
            .handle_escalation_cmd(
                h.client.clone(),
                cmd_ix(
                    "escalation",
                    ADMIN_ID,
                    Permissions::MANAGE_GUILD,
                    locale,
                    vec![subcmd("status", vec![opt_user("user", USER_ID)])],
                ),
            )
            .await;
        let msg = last_reply_content(&h.client);
        assert!(msg.contains(status_sub), "status {locale}: {msg}");

        clear_responses(&h.client);
        h.esc_svc
            .handle_escalation_cmd(
                h.client.clone(),
                cmd_ix(
                    "escalation",
                    ADMIN_ID,
                    Permissions::MANAGE_GUILD,
                    locale,
                    vec![subcmd("reset", vec![opt_user("user", USER_ID)])],
                ),
            )
            .await;
        let msg = last_reply_content(&h.client);
        assert!(msg.contains(reset_sub), "reset {locale}: {msg}");

        clear_responses(&h.client);
        h.esc_svc
            .handle_escalation_cmd(
                h.client.clone(),
                cmd_ix(
                    "escalation",
                    ADMIN_ID,
                    Permissions::MANAGE_GUILD,
                    locale,
                    vec![subcmd("remove-tier", vec![opt_int("threshold_points", 10)])],
                ),
            )
            .await;
        let msg = last_reply_content(&h.client);
        assert!(msg.contains(rem_sub), "remove-tier {locale}: {msg}");
    }
}

#[tokio::test]
async fn escalation_panel_components_and_modals_localize_en_tr_de_ch() {
    let h = setup_harness().await;

    for (locale, title_expected, edit_cfg_label) in [
        ("", "Escalation — Manager", "Edit Config"),
        ("tr", "Kademeli Ceza — Yönetici", "Yapılandır"),
        ("de-CH", "Eskalation — Verwaltung", "Konfigurieren"),
    ] {
        clear_responses(&h.client);
        h.esc_svc
            .handle_escalation_cmd(
                h.client.clone(),
                cmd_ix(
                    "escalation",
                    ADMIN_ID,
                    Permissions::MANAGE_GUILD,
                    locale,
                    vec![subcmd("panel", vec![])],
                ),
            )
            .await;
        let st = h.client.state.lock().unwrap();
        let resp = st.responses.last().expect("panel response");
        let data = resp.resp.data.as_ref().expect("panel data");
        let embed = data.embeds.first().expect("panel embed");
        assert_eq!(embed.title, title_expected, "panel title {locale}");

        let mut labels = Vec::new();
        for row in &data.components {
            for comp in &row.components {
                if let Component::Button { label, .. } = comp {
                    assert!(
                        label.chars().count() <= 80,
                        "button label too long: {label}"
                    );
                    labels.push(label.clone());
                }
            }
        }
        assert!(
            labels.iter().any(|l| l == edit_cfg_label),
            "expected button `{edit_cfg_label}` in {labels:?} for locale={locale}"
        );
    }

    // German user clicks toggle button
    clear_responses(&h.client);
    h.esc_svc
        .handle_escalation_component(
            h.client.clone(),
            comp_ix(&format!("{ESC_UI_PREFIX}toggle"), "de-CH", vec![]),
        )
        .await;
    {
        let st = h.client.state.lock().unwrap();
        let data = st.responses.last().unwrap().resp.data.as_ref().unwrap();
        assert!(
            data.embeds[0].description.contains("Eskalation ist jetzt"),
            "de-CH toggle desc: {}",
            data.embeds[0].description
        );
    }

    // Modal titles in tr and de-CH (all <= 45 chars)
    for (action, locale, expected_title) in [
        ("config_modal", "tr", "Kademeli Ceza Yapılandırması"),
        ("config_modal", "de-CH", "Eskalationskonfiguration"),
        ("rule_modal", "tr", "Kural Puanı Ayarla"),
        ("rule_modal", "de-CH", "Regelpunkte festlegen"),
        ("tier_modal", "tr", "Seviye Ekle / Düzenle"),
        ("tier_modal", "de-CH", "Stufe hinzufügen / ändern"),
    ] {
        clear_responses(&h.client);
        h.esc_svc
            .handle_escalation_component(
                h.client.clone(),
                comp_ix(&format!("{ESC_UI_PREFIX}{action}"), locale, vec![]),
            )
            .await;
        let st = h.client.state.lock().unwrap();
        let data = st.responses.last().unwrap().resp.data.as_ref().unwrap();
        assert_eq!(data.title, expected_title, "modal {action} {locale}");
        assert!(
            data.title.chars().count() <= 45,
            "modal title too long: {}",
            data.title
        );
    }

    // Invalid config modal submit in tr and de-CH
    for (locale, expected) in [
        ("tr", "decay_per_day >= 0 olmalıdır."),
        ("de-CH", "decay_per_day muss >= 0 sein."),
    ] {
        clear_responses(&h.client);
        h.esc_svc
            .handle_escalation_modal(
                h.client.clone(),
                modal_ix(
                    &format!("{ESC_MODAL_PREFIX}config"),
                    locale,
                    vec![("decay_per_day", "-1")],
                ),
            )
            .await;
        assert_eq!(last_reply_content(&h.client), expected);
    }
}

#[tokio::test]
async fn infract_localizes_en_tr_de_ch() {
    let h = setup_harness().await;

    // Missing perm
    for (locale, expected) in [
        (
            "",
            "You need Moderate Members permission to issue infractions.",
        ),
        ("tr", "Üyeleri Yönet"),
        ("de-CH", "Mitglieder moderieren"),
    ] {
        clear_responses(&h.client);
        h.esc_svc
            .handle_infract_cmd(
                h.client.clone(),
                cmd_ix("infract", USER_ID, 0, locale, vec![]),
            )
            .await;
        assert!(
            last_reply_content(&h.client).contains(expected),
            "infract perm {locale}: {}",
            last_reply_content(&h.client)
        );
    }

    // Disabled escalation
    for (locale, expected) in [
        ("", "Escalation is currently disabled."),
        ("tr", "şu anda devre dışı"),
        ("de-CH", "derzeit deaktiviert"),
    ] {
        clear_responses(&h.client);
        h.esc_svc
            .handle_infract_cmd(
                h.client.clone(),
                cmd_ix(
                    "infract",
                    ADMIN_ID,
                    Permissions::MODERATE_MEMBERS,
                    locale,
                    vec![opt_user("user", USER_ID), opt_int("rule_number", 1)],
                ),
            )
            .await;
        assert!(
            last_reply_content(&h.client).contains(expected),
            "infract disabled {locale}: {}",
            last_reply_content(&h.client)
        );
    }

    // Enable escalation, test no-points-configured
    let mut settings = h.security.get_settings(GUILD_ID).await.unwrap();
    settings.escalation_enabled = true;
    h.security.upsert_settings(settings).await.unwrap();

    for (locale, expected) in [
        ("tr", "puanı yapılandırılmamış"),
        ("de-CH", "keine Eskalationspunkte"),
    ] {
        clear_responses(&h.client);
        h.esc_svc
            .handle_infract_cmd(
                h.client.clone(),
                cmd_ix(
                    "infract",
                    ADMIN_ID,
                    Permissions::MODERATE_MEMBERS,
                    locale,
                    vec![opt_user("user", USER_ID), opt_int("rule_number", 1)],
                ),
            )
            .await;
        assert!(
            last_reply_content(&h.client).contains(expected),
            "infract no pts {locale}: {}",
            last_reply_content(&h.client)
        );
    }

    // Configure rule 1 points and test success in EN, TR, DE-CH
    h.esc_svc
        .handle_escalation_cmd(
            h.client.clone(),
            cmd_ix(
                "escalation",
                ADMIN_ID,
                Permissions::MANAGE_GUILD,
                "",
                vec![subcmd(
                    "set-rule",
                    vec![opt_int("rule_number", 1), opt_int("points", 3)],
                )],
            ),
        )
        .await;

    for (locale, expected) in [
        ("", "Recorded +3 escalation points"),
        ("tr", "+3 kademeli ceza puanı kaydedildi"),
        ("de-CH", "+3 Eskalationspunkte für"),
    ] {
        clear_responses(&h.client);
        h.esc_svc
            .handle_infract_cmd(
                h.client.clone(),
                cmd_ix(
                    "infract",
                    ADMIN_ID,
                    Permissions::MODERATE_MEMBERS,
                    locale,
                    vec![opt_user("user", USER_ID), opt_int("rule_number", 1)],
                ),
            )
            .await;
        assert!(
            last_reply_content(&h.client).contains(expected),
            "infract success {locale}: {}",
            last_reply_content(&h.client)
        );
    }
}
