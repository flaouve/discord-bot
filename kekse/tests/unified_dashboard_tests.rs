mod common;

use std::collections::HashMap;
use std::sync::Arc;

use common::{open_memory_db, FakeClient};
use kekse_bot::bot::{
    ActionRow, ApplicationCommandData, CommandOption, CommandOptionValue, Component, Embed,
    Interaction, InteractionData, InteractionResponseType, InteractionType, Member,
    MessageComponentData, Permissions, User, EPHEMERAL_FLAG,
};
use kekse_bot::build_app;
use kekse_bot::store::{
    GuildSettings, NewSnapshot, NewTicketCategory, SnapshotPeriod, WhitelistEntry,
};

fn slash_cmd(
    guild_id: &str,
    user_id: &str,
    perms: u64,
    name: &str,
    options: Vec<CommandOption>,
) -> Interaction {
    Interaction {
        id: format!("cmd-{name}-{user_id}"),
        token: String::new(),
        kind: InteractionType::ApplicationCommand,
        guild_id: guild_id.to_string(),
        channel_id: "ch-1".to_string(),
        member: Some(Member {
            guild_id: guild_id.to_string(),
            permissions: perms,
            user: Some(User {
                id: user_id.to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        user: None,
        message: None,
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            id: "cmd-id".to_string(),
            name: name.to_string(),
            options,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn component_click(
    guild_id: &str,
    user_id: &str,
    perms: u64,
    custom_id: &str,
    values: Vec<String>,
) -> Interaction {
    Interaction {
        id: format!("comp-{custom_id}-{user_id}"),
        token: String::new(),
        kind: InteractionType::MessageComponent,
        guild_id: guild_id.to_string(),
        channel_id: "ch-1".to_string(),
        member: Some(Member {
            guild_id: guild_id.to_string(),
            permissions: perms,
            user: Some(User {
                id: user_id.to_string(),
                ..Default::default()
            }),
            ..Default::default()
        }),
        user: None,
        message: None,
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: custom_id.to_string(),
            component_type: if values.is_empty() { 2 } else { 3 },
            values,
        }),
        ..Default::default()
    }
}

fn fake_client_with_members() -> Arc<FakeClient> {
    let client = Arc::new(FakeClient::new("bot-1"));
    {
        let mut st = client.state.lock().unwrap();
        st.guild_names
            .insert("guild-1".to_string(), "Kekse Test Guild".to_string());
        st.guild_owners
            .insert("guild-1".to_string(), "owner-1".to_string());
        st.member_permissions.insert(
            ("guild-1".to_string(), "admin-1".to_string()),
            Ok(Permissions::ADMINISTRATOR),
        );
        st.member_permissions.insert(
            ("guild-1".to_string(), "mod-1".to_string()),
            Ok(Permissions::MANAGE_GUILD),
        );
        st.member_permissions
            .insert(("guild-1".to_string(), "member-1".to_string()), Ok(0));
    }
    client
}

fn has_button(rows: &[ActionRow], custom_id: &str) -> bool {
    rows.iter().any(|row| {
        row.components.iter().any(|c| match c {
            Component::Button { custom_id: id, .. } => id == custom_id,
            _ => false,
        })
    })
}

fn find_select_option_values(rows: &[ActionRow], custom_id: &str) -> Option<Vec<String>> {
    for row in rows {
        for c in &row.components {
            if let Component::SelectMenu {
                custom_id: id,
                options,
                ..
            } = c
            {
                if id == custom_id {
                    return Some(options.iter().map(|o| o.value.clone()).collect());
                }
            }
        }
    }
    None
}

fn assert_discord_limits(embed: &Embed, rows: &[ActionRow]) {
    assert!(rows.len() <= 5, "too many ActionRows: {}", rows.len());
    for row in rows {
        let has_select = row
            .components
            .iter()
            .any(|c| matches!(c, Component::SelectMenu { .. }));
        if has_select {
            assert_eq!(
                row.components.len(),
                1,
                "SelectMenu must be sole component in row"
            );
            if let Component::SelectMenu { options, .. } = &row.components[0] {
                assert!(
                    options.len() <= 25,
                    "too many SelectOptions: {}",
                    options.len()
                );
            }
        } else {
            assert!(
                row.components.len() <= 5,
                "too many buttons in row: {}",
                row.components.len()
            );
        }
    }
    assert!(embed.fields.len() <= 25, "too many embed fields");
    let total = embed.title.chars().count()
        + embed.description.chars().count()
        + embed
            .fields
            .iter()
            .map(|f| f.name.chars().count() + f.value.chars().count())
            .sum::<usize>()
        + embed
            .footer
            .as_ref()
            .map(|f| f.text.chars().count())
            .unwrap_or(0);
    assert!(total <= 6000, "embed total too large: {total}");
}

fn assert_themed(embed: &Embed) {
    assert_eq!(
        embed.color,
        Some(0x12AB34),
        "expected guild theme color on {:?}",
        embed.title
    );
    assert_eq!(
        embed.footer.as_ref().map(|f| f.text.as_str()),
        Some("Unified Footer"),
        "expected guild theme footer on {:?}",
        embed.title
    );
}

#[tokio::test]
async fn settings_round_trip_navigation_across_all_new_features() {
    let db = open_memory_db();
    let app = build_app(db, "Kekse");
    let client = fake_client_with_members();

    app.guilds
        .upsert(GuildSettings {
            guild_id: "guild-1".to_string(),
            embed_color: "#12AB34".to_string(),
            embed_footer: "Unified Footer".to_string(),
            ..Default::default()
        })
        .await
        .unwrap();

    // Open /settings Overview
    app.router
        .handle_interaction(
            client.clone(),
            slash_cmd(
                "guild-1",
                "admin-1",
                Permissions::ADMINISTRATOR,
                "settings",
                vec![],
            ),
        )
        .await;
    let resp = client.responses().pop().unwrap();
    assert_eq!(
        resp.resp.kind,
        InteractionResponseType::ChannelMessageWithSource
    );
    let data = resp.resp.data.unwrap();
    assert_eq!(data.flags, EPHEMERAL_FLAG);
    let ov_embed = &data.embeds[0];
    assert_themed(ov_embed);
    assert_discord_limits(ov_embed, &data.components);

    // Original Row 1 buttons preserved
    for id in [
        "settings_ui:nav:moderation",
        "settings_ui:nav:onboarding",
        "settings_ui:nav:appearance",
        "settings_ui:nav:profile",
        "settings_ui:nav:logging",
    ] {
        assert!(
            has_button(&data.components, id),
            "missing original button {id}"
        );
    }

    // Row 2 nav_select contains all 6 feature sections
    let select_vals = find_select_option_values(&data.components, "settings_ui:nav_select")
        .expect("expected settings_ui:nav_select on overview");
    for sec in [
        "security",
        "bypass",
        "escalation",
        "tickets",
        "snapshots",
        "templates",
    ] {
        assert!(
            select_vals.contains(&sec.to_string()),
            "missing nav_select option {sec}"
        );
    }

    // Row 3 quick-access buttons
    for id in [
        "settings_ui:nav:security",
        "settings_ui:nav:bypass",
        "settings_ui:nav:escalation",
        "settings_ui:nav:tickets",
        "settings_ui:nav:snapshots",
    ] {
        assert!(
            has_button(&data.components, id),
            "missing quick-access button {id}"
        );
    }

    // Round-trip through all 6 feature panels via settings_ui:nav:* and back
    let sections = [
        ("security", "Security"),
        ("bypass", "Bypass"),
        ("escalation", "Escalation"),
        ("tickets", "Ticket"),
        ("snapshots", "Snapshot"),
        ("templates", "Template"),
    ];
    for (sec, expected_title_substr) in sections {
        app.router
            .handle_interaction(
                client.clone(),
                component_click(
                    "guild-1",
                    "admin-1",
                    Permissions::ADMINISTRATOR,
                    &format!("settings_ui:nav:{sec}"),
                    vec![],
                ),
            )
            .await;
        let r = client.responses().pop().unwrap();
        assert_eq!(
            r.resp.kind,
            InteractionResponseType::UpdateMessage,
            "expected UpdateMessage for {sec}"
        );
        let d = r.resp.data.unwrap();
        assert_themed(&d.embeds[0]);
        assert!(
            d.embeds[0].title.contains(expected_title_substr),
            "expected title for {sec} to contain {expected_title_substr:?}, got {:?}",
            d.embeds[0].title
        );
        assert_discord_limits(&d.embeds[0], &d.components);
        assert!(
            has_button(&d.components, "settings_ui:nav:overview"),
            "missing Back to Settings button on {sec}"
        );

        // Back to Overview
        app.router
            .handle_interaction(
                client.clone(),
                component_click(
                    "guild-1",
                    "admin-1",
                    Permissions::ADMINISTRATOR,
                    "settings_ui:nav:overview",
                    vec![],
                ),
            )
            .await;
        let back = client.responses().pop().unwrap();
        assert_eq!(back.resp.kind, InteractionResponseType::UpdateMessage);
        assert_eq!(
            back.resp.data.unwrap().embeds[0].title,
            "Kekse Settings — Overview"
        );
    }

    // Navigate via settings_ui:nav_select
    for (sec, expected_title_substr) in sections {
        app.router
            .handle_interaction(
                client.clone(),
                component_click(
                    "guild-1",
                    "admin-1",
                    Permissions::ADMINISTRATOR,
                    "settings_ui:nav_select",
                    vec![sec.to_string()],
                ),
            )
            .await;
        let r = client.responses().pop().unwrap();
        assert_eq!(r.resp.kind, InteractionResponseType::UpdateMessage);
        let d = r.resp.data.unwrap();
        assert_themed(&d.embeds[0]);
        assert!(
            d.embeds[0].title.contains(expected_title_substr),
            "nav_select {sec}: got title {:?}",
            d.embeds[0].title
        );
    }

    // Navigate directly via /settings section:<sec>
    for (sec, expected_title_substr) in sections {
        app.router
            .handle_interaction(
                client.clone(),
                slash_cmd(
                    "guild-1",
                    "admin-1",
                    Permissions::ADMINISTRATOR,
                    "settings",
                    vec![CommandOption {
                        name: "section".to_string(),
                        value: CommandOptionValue::String(sec.to_string()),
                    }],
                ),
            )
            .await;
        let r = client.responses().pop().unwrap();
        assert_eq!(
            r.resp.kind,
            InteractionResponseType::ChannelMessageWithSource
        );
        let d = r.resp.data.unwrap();
        assert_eq!(d.flags, EPHEMERAL_FLAG);
        assert_themed(&d.embeds[0]);
        assert!(
            d.embeds[0].title.contains(expected_title_substr),
            "/settings section:{sec}: got title {:?}",
            d.embeds[0].title
        );
    }
}

#[tokio::test]
async fn settings_snapshots_and_templates_require_admin_or_owner() {
    let db = open_memory_db();
    let app = build_app(db, "Kekse");
    let client = fake_client_with_members();

    // Non-admin with MANAGE_GUILD is rejected for snapshots & templates across all 3 entrypoints
    for sec in ["snapshots", "templates"] {
        // 1. /settings section:<sec>
        app.router
            .handle_interaction(
                client.clone(),
                slash_cmd(
                    "guild-1",
                    "mod-1",
                    Permissions::MANAGE_GUILD,
                    "settings",
                    vec![CommandOption {
                        name: "section".to_string(),
                        value: CommandOptionValue::String(sec.to_string()),
                    }],
                ),
            )
            .await;
        let r1 = client.responses().pop().unwrap().resp.data.unwrap();
        assert_eq!(r1.flags, EPHEMERAL_FLAG);
        assert!(
            r1.embeds.is_empty(),
            "non-admin should be rejected for /settings section:{sec}"
        );

        // 2. settings_ui:nav:<sec>
        app.router
            .handle_interaction(
                client.clone(),
                component_click(
                    "guild-1",
                    "mod-1",
                    Permissions::MANAGE_GUILD,
                    &format!("settings_ui:nav:{sec}"),
                    vec![],
                ),
            )
            .await;
        let r2 = client.responses().pop().unwrap().resp.data.unwrap();
        assert_eq!(r2.flags, EPHEMERAL_FLAG);
        assert!(
            r2.embeds.is_empty(),
            "non-admin should be rejected for settings_ui:nav:{sec}"
        );

        // 3. settings_ui:nav_select
        app.router
            .handle_interaction(
                client.clone(),
                component_click(
                    "guild-1",
                    "mod-1",
                    Permissions::MANAGE_GUILD,
                    "settings_ui:nav_select",
                    vec![sec.to_string()],
                ),
            )
            .await;
        let r3 = client.responses().pop().unwrap().resp.data.unwrap();
        assert_eq!(r3.flags, EPHEMERAL_FLAG);
        assert!(
            r3.embeds.is_empty(),
            "non-admin should be rejected for nav_select {sec}"
        );
    }
}

#[tokio::test]
async fn settings_overview_live_summary_counts_update_after_db_edits() {
    let db = open_memory_db();
    let app = build_app(db, "Kekse");
    let client = fake_client_with_members();

    // Update security settings (enable honeypot, anti-nuke, lockdown, escalation)
    let mut sec = app.security_repo.get_settings("guild-1").await.unwrap();
    sec.honeypot_enabled = true;
    sec.link_filter_enabled = true;
    sec.anti_nuke_enabled = true;
    sec.lockdown_active = true;
    sec.escalation_enabled = true;
    app.security_repo.upsert_settings(sec).await.unwrap();

    // Add 1 bypass entry
    app.security_repo
        .add_whitelist(WhitelistEntry {
            guild_id: "guild-1".to_string(),
            target_kind: "user".to_string(),
            target_id: "user-99".to_string(),
            scope: "link_filter".to_string(),
            added_by: "admin-1".to_string(),
            created_at_ms: 1000,
        })
        .await
        .unwrap();

    // Add 1 escalation tier
    app.escalation_repo
        .upsert_tier("guild-1", 10, "timeout", 600, None)
        .await
        .unwrap();

    // Add 2 ticket categories
    app.tickets_repo
        .upsert_category(
            NewTicketCategory {
                guild_id: "guild-1".to_string(),
                slug: "general".to_string(),
                name: "General".to_string(),
                description: "General help".to_string(),
                staff_role_ids: vec![],
                log_channel_id: String::new(),
                parent_category_id: "cat-1".to_string(),
                questions: vec![],
                enabled: true,
            },
            1000,
        )
        .await
        .unwrap();
    app.tickets_repo
        .upsert_category(
            NewTicketCategory {
                guild_id: "guild-1".to_string(),
                slug: "billing".to_string(),
                name: "Billing".to_string(),
                description: "Billing help".to_string(),
                staff_role_ids: vec![],
                log_channel_id: String::new(),
                parent_category_id: "cat-1".to_string(),
                questions: vec![],
                enabled: true,
            },
            1000,
        )
        .await
        .unwrap();

    // Save 1 snapshot
    app.snapshots_repo
        .save_snapshot_with_retention(
            NewSnapshot {
                guild_id: "guild-1".to_string(),
                period: SnapshotPeriod::Manual,
                label: "baseline".to_string(),
                created_by: "admin-1".to_string(),
                data_json: "{}".to_string(),
                role_count: 1,
                channel_count: 2,
            },
            1000,
        )
        .await
        .unwrap();

    app.router
        .handle_interaction(
            client.clone(),
            slash_cmd(
                "guild-1",
                "admin-1",
                Permissions::ADMINISTRATOR,
                "settings",
                vec![],
            ),
        )
        .await;
    let emb = &client.responses().pop().unwrap().resp.data.unwrap().embeds[0];
    let fields: HashMap<&str, &str> = emb
        .fields
        .iter()
        .map(|f| (f.name.as_str(), f.value.as_str()))
        .collect();

    let sec_val = fields
        .get("Security & Protection")
        .expect("missing Security & Protection field");
    assert!(
        sec_val.contains("🔴"),
        "expected lockdown badge in {sec_val:?}"
    );
    assert!(
        sec_val.contains("1"),
        "expected bypass count 1 in {sec_val:?}"
    );

    let esc_tkt_val = fields
        .get("Escalation & Tickets")
        .expect("missing Escalation & Tickets field");
    assert!(
        esc_tkt_val.contains("🟢"),
        "expected escalation enabled badge in {esc_tkt_val:?}"
    );
    assert!(
        esc_tkt_val.contains("2"),
        "expected 2 ticket categories in {esc_tkt_val:?}"
    );
    assert!(
        esc_tkt_val.contains("1"),
        "expected 1 escalation tier in {esc_tkt_val:?}"
    );

    let snap_val = fields
        .get("Snapshots & Templates")
        .expect("missing Snapshots & Templates field");
    assert!(
        snap_val.contains("1/"),
        "expected snapshot count 1/ in {snap_val:?}"
    );
    assert!(
        snap_val.contains("13"),
        "expected 13 templates in {snap_val:?}"
    );
}

#[tokio::test]
async fn setup_wizard_finish_links_security_and_templates() {
    let db = open_memory_db();
    let app = build_app(db, "Kekse");
    let client = fake_client_with_members();

    app.guilds
        .upsert(GuildSettings {
            guild_id: "guild-1".to_string(),
            embed_color: "#12AB34".to_string(),
            embed_footer: "Unified Footer".to_string(),
            ..Default::default()
        })
        .await
        .unwrap();

    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                "guild-1",
                "admin-1",
                Permissions::ADMINISTRATOR,
                "setup_wiz:finish",
                vec![],
            ),
        )
        .await;
    let resp = client.responses().pop().unwrap();
    assert_eq!(resp.resp.kind, InteractionResponseType::UpdateMessage);
    let data = resp.resp.data.unwrap();
    assert_themed(&data.embeds[0]);
    assert_discord_limits(&data.embeds[0], &data.components);
    assert!(
        data.embeds[0]
            .fields
            .iter()
            .any(|f| f.name == "Protection & Management"),
        "expected Protection & Management field on setup finish"
    );
    assert!(has_button(&data.components, "settings_ui:nav:overview"));
    assert!(has_button(&data.components, "settings_ui:nav:security"));
    assert!(has_button(&data.components, "settings_ui:nav:templates"));
}

#[tokio::test]
async fn help_preserves_all_eight_fields_and_mentions_unified_settings() {
    let db = open_memory_db();
    let app = build_app(db, "Kekse");
    let client = fake_client_with_members();

    app.router
        .handle_interaction(
            client.clone(),
            slash_cmd("guild-1", "member-1", 0, "help", vec![]),
        )
        .await;
    let emb = &client.responses().pop().unwrap().resp.data.unwrap().embeds[0];
    assert_eq!(emb.fields.len(), 11);
    assert!(emb.description.contains("/settings"));
    assert!(emb.description.to_lowercase().contains("security"));
    assert!(emb.description.to_lowercase().contains("templates"));
}

#[tokio::test]
async fn settings_overview_includes_confessions_summary() {
    let db = open_memory_db();
    let app = build_app(db, "Kekse");
    let client = fake_client_with_members();

    app.fun_repo
        .upsert_confession_settings(kekse_bot::store::ConfessionSettings {
            guild_id: "guild-1".to_string(),
            channel_id: "conf-ch-1".to_string(),
            approval_channel_id: "conf-app-1".to_string(),
            require_approval: true,
            allow_replies: true,
            next_number: 1,
        })
        .await
        .unwrap();

    app.router
        .handle_interaction(
            client.clone(),
            slash_cmd(
                "guild-1",
                "admin-1",
                Permissions::ADMINISTRATOR,
                "settings",
                vec![],
            ),
        )
        .await;
    let emb = &client.responses().pop().unwrap().resp.data.unwrap().embeds[0];
    let conf_field = emb
        .fields
        .iter()
        .find(|f| f.name == "Confessions")
        .expect("missing Confessions field on overview");
    assert!(conf_field.value.contains("<#conf-ch-1>"));
    assert!(conf_field.value.contains("🟢"));
}

#[tokio::test]
async fn settings_confessions_section_controls_and_fail_closed_validation() {
    let db = open_memory_db();
    let app = build_app(db, "Kekse");
    let client = fake_client_with_members();

    {
        let mut st = client.state.lock().unwrap();
        let entry = st.channels.entry("guild-1".to_string()).or_default();
        for id in ["conf-pub", "conf-app"] {
            entry.push(kekse_bot::bot::ChannelInfo {
                id: id.to_string(),
                guild_id: "guild-1".to_string(),
                name: id.to_string(),
                kind: kekse_bot::bot::ChannelType::GuildText,
                ..Default::default()
            });
        }
        st.channel_guilds
            .insert("foreign-ch".to_string(), Ok("other-guild".to_string()));
        st.channel_guilds.insert(
            "api-err-ch".to_string(),
            Err(kekse_bot::bot::client::DiscordError::Api(
                "forbidden".to_string(),
            )),
        );
    }

    // Open /settings section:confessions
    app.router
        .handle_interaction(
            client.clone(),
            slash_cmd(
                "guild-1",
                "admin-1",
                Permissions::ADMINISTRATOR,
                "settings",
                vec![CommandOption {
                    name: "section".to_string(),
                    value: CommandOptionValue::String("confessions".to_string()),
                }],
            ),
        )
        .await;
    let data = client.responses().pop().unwrap().resp.data.unwrap();
    assert_discord_limits(&data.embeds[0], &data.components);
    assert!(data.embeds[0].title.contains("Confessions"));
    assert!(has_button(
        &data.components,
        "settings_ui:confess_toggle_approval"
    ));
    assert!(has_button(
        &data.components,
        "settings_ui:confess_toggle_replies"
    ));
    assert!(has_button(
        &data.components,
        "settings_ui:confess_clear_approval"
    ));

    // Toggle approval rejected when approval channel is empty
    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                "guild-1",
                "admin-1",
                Permissions::MANAGE_GUILD,
                "settings_ui:confess_toggle_approval",
                vec![],
            ),
        )
        .await;
    let resp = client.responses().pop().unwrap().resp;
    assert_eq!(resp.kind, InteractionResponseType::ChannelMessageWithSource);
    let data = resp.data.unwrap();
    assert_eq!(data.flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);
    assert!(data.content.to_lowercase().contains("approval channel"));
    assert!(
        !app.fun_repo
            .get_confession_settings("guild-1")
            .await
            .unwrap()
            .require_approval
    );

    // Select valid public channel
    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                "guild-1",
                "admin-1",
                Permissions::MANAGE_GUILD,
                "settings_ui:confess_ch",
                vec!["conf-pub".to_string()],
            ),
        )
        .await;
    assert_eq!(
        app.fun_repo
            .get_confession_settings("guild-1")
            .await
            .unwrap()
            .channel_id,
        "conf-pub"
    );

    // Cross-guild public channel rejected
    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                "guild-1",
                "admin-1",
                Permissions::MANAGE_GUILD,
                "settings_ui:confess_ch",
                vec!["foreign-ch".to_string()],
            ),
        )
        .await;
    let resp = client.responses().pop().unwrap().resp;
    assert_eq!(resp.kind, InteractionResponseType::ChannelMessageWithSource);
    assert_eq!(
        app.fun_repo
            .get_confession_settings("guild-1")
            .await
            .unwrap()
            .channel_id,
        "conf-pub"
    );

    // API Err on approval channel fails closed (not saved)
    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                "guild-1",
                "admin-1",
                Permissions::MANAGE_GUILD,
                "settings_ui:confess_approval_ch",
                vec!["api-err-ch".to_string()],
            ),
        )
        .await;
    let resp = client.responses().pop().unwrap().resp;
    assert_eq!(resp.kind, InteractionResponseType::ChannelMessageWithSource);
    assert!(
        app.fun_repo
            .get_confession_settings("guild-1")
            .await
            .unwrap()
            .approval_channel_id
            .is_empty(),
        "API error during channel_guild_id must fail closed"
    );

    // Select valid approval channel and enable approval mode
    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                "guild-1",
                "admin-1",
                Permissions::MANAGE_GUILD,
                "settings_ui:confess_approval_ch",
                vec!["conf-app".to_string()],
            ),
        )
        .await;
    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                "guild-1",
                "admin-1",
                Permissions::MANAGE_GUILD,
                "settings_ui:confess_toggle_approval",
                vec![],
            ),
        )
        .await;
    let cfg = app
        .fun_repo
        .get_confession_settings("guild-1")
        .await
        .unwrap();
    assert_eq!(cfg.approval_channel_id, "conf-app");
    assert!(cfg.require_approval);

    // Toggle replies off then on
    let initial_replies = cfg.allow_replies;
    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                "guild-1",
                "admin-1",
                Permissions::MANAGE_GUILD,
                "settings_ui:confess_toggle_replies",
                vec![],
            ),
        )
        .await;
    assert_eq!(
        app.fun_repo
            .get_confession_settings("guild-1")
            .await
            .unwrap()
            .allow_replies,
        !initial_replies
    );

    // Clear approval resets both approval_channel_id and require_approval
    app.router
        .handle_interaction(
            client.clone(),
            component_click(
                "guild-1",
                "admin-1",
                Permissions::MANAGE_GUILD,
                "settings_ui:confess_clear_approval",
                vec![],
            ),
        )
        .await;
    let cfg = app
        .fun_repo
        .get_confession_settings("guild-1")
        .await
        .unwrap();
    assert!(cfg.approval_channel_id.is_empty());
    assert!(!cfg.require_approval);
}

#[tokio::test]
async fn confess_config_returns_open_in_settings_button() {
    let db = open_memory_db();
    let app = build_app(db, "Kekse");
    let client = fake_client_with_members();

    {
        let mut st = client.state.lock().unwrap();
        st.channels
            .entry("guild-1".to_string())
            .or_default()
            .push(kekse_bot::bot::ChannelInfo {
                id: "conf-pub".to_string(),
                guild_id: "guild-1".to_string(),
                name: "confessions".to_string(),
                kind: kekse_bot::bot::ChannelType::GuildText,
                ..Default::default()
            });
    }

    app.router
        .handle_interaction(
            client.clone(),
            slash_cmd(
                "guild-1",
                "admin-1",
                Permissions::ADMINISTRATOR,
                "confess-config",
                vec![CommandOption {
                    name: "channel".to_string(),
                    value: CommandOptionValue::Channel("conf-pub".to_string()),
                }],
            ),
        )
        .await;

    let data = client.responses().pop().unwrap().resp.data.unwrap();
    assert!(has_button(&data.components, "settings_ui:nav:confessions"));
}
