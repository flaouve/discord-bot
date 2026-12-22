mod common;

use std::collections::HashSet;
use std::sync::atomic::{AtomicI64, AtomicUsize, Ordering};
use std::sync::Arc;

use chrono::{Duration as ChronoDuration, TimeZone, Utc};
use common::{open_memory_db, FakeClient};
use kekse_bot::antinuke::{
    AntiNukeService, AUDIT_ACTION_CHANNEL_DELETE, AUDIT_ACTION_ROLE_DELETE,
    AUDIT_ACTION_WEBHOOK_CREATE,
};
use kekse_bot::bot::{
    ActiveOperationGuard, ApiQueue, ApplicationCommandData, AttachmentInfo, AuditLogEntryInfo,
    ChannelCreateEvent, ChannelDeleteEvent, ChannelInfo, ChannelType, CommandOption,
    CommandOptionValue, DiscordClient, DiscordError, Embed, GuildBanAddEvent, GuildMemberAdd,
    GuildMemberRemoveEvent, GuildMessageEvent, GuildRoleDetails, Interaction, InteractionData,
    InteractionType, Member, PermissionOverwriteData, Permissions, QuarantineEnforcer, Router,
    User, WebhookInfo, WebhookUpdateEvent,
};
use kekse_bot::logging::LoggingService;
use kekse_bot::quarantine::QuarantineService;
use kekse_bot::security::{
    check_attachments, check_content_links, check_filename, normalize_extension,
    parse_extension_list, AntiRaidService, LinkViolationKind, SecurityService,
};
use kekse_bot::store::{
    BypassScope, GuildRepo, GuildSettings, LogRepo, RestrictedKind, RuleRepo, SecurityRepo,
    SecuritySettings, WarningRepo, WhitelistEntry, DEFAULT_ALLOWED_EXTENSIONS,
};

const GUILD_ID: &str = "100000000000000090";
const OWNER_ID: &str = "100000000000000091";
const BOT_ID: &str = "100000000000000092";
const ADMIN_ID: &str = "100000000000000093";
const MOD_ID: &str = "100000000000000094";
const USER_ID: &str = "100000000000000095";
const ATTACKER_ID: &str = "100000000000000096";
const ADMIN_TARGET_ID: &str = "100000000000000097";

const CH_GENERAL: &str = "200000000000000090";
const CH_VIP: &str = "200000000000000091";
const CH_PRIVATE: &str = "200000000000000092";
const CH_READONLY: &str = "200000000000000093";
const CH_QUARANTINE: &str = "200000000000000094";
const CH_JAIL: &str = "200000000000000095";
const CH_SEC_LOG: &str = "200000000000000096";
const CH_MOD_LOG: &str = "200000000000000097";

const ROLE_1: &str = "300000000000000091";
const ROLE_2: &str = "300000000000000092";
const ROLE_3: &str = "300000000000000093";
const ROLE_DANGER: &str = "300000000000000094";
const ROLE_COSMETIC: &str = "300000000000000095";
const ROLE_QUARANTINE: &str = "300000000000000096";
const ROLE_JAIL: &str = "300000000000000097";

fn all_embeds(client: &FakeClient) -> Vec<(String, Embed)> {
    let mut out: Vec<(String, Embed)> = client
        .embeds()
        .into_iter()
        .map(|e| (e.channel_id, e.embed))
        .collect();
    for cm in client.complex_messages() {
        for emb in cm.data.embeds {
            out.push((cm.channel_id.clone(), emb));
        }
    }
    out
}

fn default_link_settings() -> SecuritySettings {
    let mut s = SecuritySettings::default_for(GUILD_ID);
    s.link_filter_enabled = true;
    s.phishing_block_enabled = true;
    s.masked_link_block_enabled = true;
    s.malicious_url_ext_block_enabled = true;
    s
}

fn default_allowed_exts() -> Vec<String> {
    DEFAULT_ALLOWED_EXTENSIONS
        .iter()
        .map(|s| (*s).to_string())
        .collect()
}

fn snowflake_for_timestamp(dt: chrono::DateTime<Utc>) -> String {
    let ms = u64::try_from(dt.timestamp_millis() - 1_420_070_400_000).unwrap_or(1);
    (ms << 22).to_string()
}

fn slash(invoker_id: &str, perms: u64, cmd: &str, options: Vec<CommandOption>) -> Interaction {
    Interaction {
        id: "int-challenger".to_string(),
        token: "tok-challenger".to_string(),
        kind: InteractionType::ApplicationCommand,
        guild_id: GUILD_ID.to_string(),
        channel_id: CH_GENERAL.to_string(),
        member: Some(Member {
            guild_id: GUILD_ID.to_string(),
            permissions: perms,
            user: Some(User {
                id: invoker_id.to_string(),
                username: format!("u-{invoker_id}"),
                ..Default::default()
            }),
            ..Default::default()
        }),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            id: "cmd".to_string(),
            name: cmd.to_string(),
            options,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn build_rich_client() -> Arc<FakeClient> {
    let client = Arc::new(FakeClient::new(BOT_ID));
    {
        let mut st = client.state.lock().unwrap();
        st.guild_names
            .insert(GUILD_ID.to_string(), "Challenger Guild".to_string());
        st.guild_owners
            .insert(GUILD_ID.to_string(), OWNER_ID.to_string());
        st.channel_names
            .insert(CH_GENERAL.to_string(), "general".to_string());
        st.channel_names
            .insert(CH_VIP.to_string(), "vip".to_string());
        st.channel_names
            .insert(CH_QUARANTINE.to_string(), "quarantine-room".to_string());
        st.channel_names
            .insert(CH_JAIL.to_string(), "jail-appeal".to_string());
        st.channel_names
            .insert(CH_SEC_LOG.to_string(), "security-log".to_string());
        st.channel_names
            .insert(CH_MOD_LOG.to_string(), "mod-log".to_string());

        st.member_positions
            .insert((GUILD_ID.to_string(), BOT_ID.to_string()), Ok((80, true)));
        st.member_positions
            .insert((GUILD_ID.to_string(), ADMIN_ID.to_string()), Ok((60, true)));
        st.member_positions
            .insert((GUILD_ID.to_string(), MOD_ID.to_string()), Ok((40, false)));
        st.member_positions.insert(
            (GUILD_ID.to_string(), ATTACKER_ID.to_string()),
            Ok((30, false)),
        );
        st.member_positions
            .insert((GUILD_ID.to_string(), USER_ID.to_string()), Ok((10, false)));
        st.member_positions.insert(
            (GUILD_ID.to_string(), ADMIN_TARGET_ID.to_string()),
            Ok((10, true)),
        );

        st.member_permissions.insert(
            (GUILD_ID.to_string(), BOT_ID.to_string()),
            Ok(Permissions::ALL),
        );
        st.member_permissions.insert(
            (GUILD_ID.to_string(), MOD_ID.to_string()),
            Ok(Permissions::MODERATE_MEMBERS | Permissions::MANAGE_GUILD),
        );
        st.member_permissions.insert(
            (GUILD_ID.to_string(), ADMIN_TARGET_ID.to_string()),
            Ok(Permissions::ADMINISTRATOR),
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
                    id: ROLE_1.to_string(),
                    name: "RoleOne".to_string(),
                    position: 10,
                    permissions: 0,
                    ..Default::default()
                },
                GuildRoleDetails {
                    id: ROLE_2.to_string(),
                    name: "RoleTwo".to_string(),
                    position: 11,
                    permissions: 0,
                    ..Default::default()
                },
                GuildRoleDetails {
                    id: ROLE_3.to_string(),
                    name: "RoleThree".to_string(),
                    position: 12,
                    permissions: 0,
                    ..Default::default()
                },
                GuildRoleDetails {
                    id: ROLE_DANGER.to_string(),
                    name: "DangerStaff".to_string(),
                    position: 25,
                    permissions: Permissions::MANAGE_CHANNELS
                        | Permissions::MANAGE_ROLES
                        | Permissions::BAN_MEMBERS,
                    ..Default::default()
                },
                GuildRoleDetails {
                    id: ROLE_COSMETIC.to_string(),
                    name: "Cosmetic".to_string(),
                    position: 5,
                    permissions: 0,
                    ..Default::default()
                },
                GuildRoleDetails {
                    id: ROLE_QUARANTINE.to_string(),
                    name: "Quarantined".to_string(),
                    position: 20,
                    permissions: 0,
                    ..Default::default()
                },
                GuildRoleDetails {
                    id: ROLE_JAIL.to_string(),
                    name: "Jailed".to_string(),
                    position: 19,
                    permissions: 0,
                    ..Default::default()
                },
            ],
        );

        st.channels.insert(
            GUILD_ID.to_string(),
            vec![
                ChannelInfo {
                    id: CH_GENERAL.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "general".to_string(),
                    kind: ChannelType::GuildText,
                    position: 0,
                    ..Default::default()
                },
                ChannelInfo {
                    id: CH_VIP.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "vip".to_string(),
                    kind: ChannelType::GuildText,
                    position: 1,
                    permission_overwrites: vec![
                        PermissionOverwriteData {
                            id: GUILD_ID.to_string(),
                            kind: 0,
                            allow: Permissions::EMBED_LINKS,
                            deny: Permissions::VIEW_CHANNEL,
                        },
                        PermissionOverwriteData {
                            id: ROLE_1.to_string(),
                            kind: 0,
                            allow: Permissions::VIEW_CHANNEL | Permissions::SEND_MESSAGES,
                            deny: 0,
                        },
                        PermissionOverwriteData {
                            id: ROLE_2.to_string(),
                            kind: 0,
                            allow: Permissions::MANAGE_MESSAGES,
                            deny: 0,
                        },
                        PermissionOverwriteData {
                            id: ROLE_3.to_string(),
                            kind: 0,
                            allow: 0,
                            deny: Permissions::ATTACH_FILES,
                        },
                    ],
                    ..Default::default()
                },
                ChannelInfo {
                    id: CH_PRIVATE.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "staff-only".to_string(),
                    kind: ChannelType::GuildText,
                    position: 2,
                    permission_overwrites: vec![PermissionOverwriteData {
                        id: GUILD_ID.to_string(),
                        kind: 0,
                        allow: 0,
                        deny: Permissions::VIEW_CHANNEL,
                    }],
                    ..Default::default()
                },
                ChannelInfo {
                    id: CH_READONLY.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "announcements".to_string(),
                    kind: ChannelType::GuildText,
                    position: 3,
                    permission_overwrites: vec![PermissionOverwriteData {
                        id: GUILD_ID.to_string(),
                        kind: 0,
                        allow: Permissions::VIEW_CHANNEL,
                        deny: Permissions::SEND_MESSAGES,
                    }],
                    ..Default::default()
                },
                ChannelInfo {
                    id: CH_QUARANTINE.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "quarantine-room".to_string(),
                    kind: ChannelType::GuildText,
                    position: 4,
                    permission_overwrites: vec![
                        PermissionOverwriteData {
                            id: GUILD_ID.to_string(),
                            kind: 0,
                            allow: Permissions::READ_MESSAGE_HISTORY,
                            deny: 0,
                        },
                        PermissionOverwriteData {
                            id: ROLE_1.to_string(),
                            kind: 0,
                            allow: Permissions::MANAGE_MESSAGES,
                            deny: 0,
                        },
                        PermissionOverwriteData {
                            id: ROLE_2.to_string(),
                            kind: 0,
                            allow: 0,
                            deny: Permissions::EMBED_LINKS,
                        },
                        PermissionOverwriteData {
                            id: ROLE_3.to_string(),
                            kind: 0,
                            allow: Permissions::ATTACH_FILES,
                            deny: 0,
                        },
                    ],
                    ..Default::default()
                },
                ChannelInfo {
                    id: CH_JAIL.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "jail-appeal".to_string(),
                    kind: ChannelType::GuildText,
                    position: 5,
                    ..Default::default()
                },
                ChannelInfo {
                    id: CH_SEC_LOG.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "security-log".to_string(),
                    kind: ChannelType::GuildText,
                    position: 6,
                    ..Default::default()
                },
                ChannelInfo {
                    id: CH_MOD_LOG.to_string(),
                    guild_id: GUILD_ID.to_string(),
                    name: "mod-log".to_string(),
                    kind: ChannelType::GuildText,
                    position: 7,
                    ..Default::default()
                },
            ],
        );
    }
    client
}

// ============================================================================
// 1. Link Filter Evasion Probes
// ============================================================================

#[test]
fn probe_link_filter_mixed_case_schemes_and_userinfo_tricks() {
    let settings = default_link_settings();

    let blocked_cases = [
        (
            "HTTPS://discord-nitro.com/claim",
            LinkViolationKind::Phishing,
        ),
        (
            "hTtPs://steamcommunity.ru/id/fake",
            LinkViolationKind::Phishing,
        ),
        ("HTTP://dlscord.com/gift", LinkViolationKind::Phishing),
        ("HTTP://githbu.com/login", LinkViolationKind::Typosquatting),
        (
            "HTTPS://cdn.example.org/dropper.EXE",
            LinkViolationKind::MaliciousUrlExtension,
        ),
        (
            "[discord.com](HTTPS://evil.com/login)",
            LinkViolationKind::MaskedLinkMismatch,
        ),
        (
            "https://discord.com@evil.com/login",
            LinkViolationKind::Phishing,
        ),
        (
            "HTTPS://discord.com:443@evil.com/auth",
            LinkViolationKind::Phishing,
        ),
        (
            "[discord.com](https://discord.com@evil.com/auth)",
            LinkViolationKind::MaskedLinkMismatch,
        ),
    ];

    for (msg, expected_kind) in blocked_cases {
        let out = check_content_links(msg, &settings);
        assert!(
            out.blocked,
            "expected link filter to block `{msg}`, got allow"
        );
        assert_eq!(
            out.category, expected_kind,
            "unexpected violation kind for `{msg}`: {:?}",
            out
        );
    }

    // Legitimate uppercase scheme to official domain must NOT trigger
    let ok = check_content_links("HTTPS://discord.com/channels/1/2", &settings);
    assert!(
        !ok.blocked,
        "legit HTTPS://discord.com should be allowed: {ok:?}"
    );
}

#[test]
fn probe_link_filter_url_encoded_double_extensions() {
    let settings = default_link_settings();

    let encoded_malicious = [
        "https://cdn.example.org/photo.png%2eexe",
        "https://cdn.example.org/photo.png%2Eexe",
        "https://cdn.example.org/payload%2E7z%2Eexe",
        "https://cdn.example.org/payload%2e7z%2eexe?dl=1",
        "https://cdn.example.org/dropper%2Eexe",
        "https://cdn.example.org/archive.7z%2escr#frag",
        "[safe.png](HTTPS://cdn.example.org/payload%2E7z%2Eexe)",
    ];

    for msg in encoded_malicious {
        let out = check_content_links(msg, &settings);
        assert!(
            out.blocked,
            "expected URL-encoded malicious extension to be blocked for `{msg}`, got {out:?}"
        );
        assert_eq!(
            out.category,
            LinkViolationKind::MaliciousUrlExtension,
            "unexpected category for `{msg}`"
        );
    }
}

#[test]
fn probe_link_filter_trailing_dots_and_ports_in_masked_links() {
    let settings = default_link_settings();

    let mismatches = [
        "[discord.com](https://evil.com:8443/login)",
        "[discord.com:443](https://evil.com:8443/login)",
        "[discord.com.](https://evil.com/login)",
        "[discord.com](https://evil.com.:8443/login)",
        "[portal.co.uk:8080](https://evil.co.uk:8080/pay)",
    ];
    for msg in mismatches {
        let out = check_content_links(msg, &settings);
        assert!(out.blocked, "expected masked link mismatch for `{msg}`");
        assert_eq!(out.category, LinkViolationKind::MaskedLinkMismatch);
    }

    let legit = [
        "[discord.com.](https://discord.com./login)",
        "[support.discord.com:443](https://discord.com:8443/hc)",
        "[portal.co.uk](https://shop.portal.co.uk:8443/home)",
    ];
    for msg in legit {
        let out = check_content_links(msg, &settings);
        assert!(
            !out.blocked,
            "expected legitimate masked link `{msg}` to pass, got {out:?}"
        );
    }
}

#[test]
fn probe_link_filter_multiple_and_nested_markdown_links() {
    let settings = default_link_settings();

    // Multiple links in one message where the first is benign and second is malicious
    let multi_cases = [
        "See [google.com](https://google.com/search) and [discord.com](https://evil.com/login)",
        "[docs](https://example.org) | [paypal.com](https://phish-site.net/verify)",
        "[not a link] check [discord.com](https://evil.com/steal)",
        "First https://example.org/pic.png then [steam](https://steamcommunity.ru/login)",
    ];
    for msg in multi_cases {
        let out = check_content_links(msg, &settings);
        assert!(out.blocked, "expected second link in `{msg}` to be blocked");
    }

    // Nested brackets in markdown masked links: Discord renders the inner `[discord.com](https://evil.com/login)` as clickable!
    let nested_cases = [
        "[[discord.com](https://evil.com/login)]",
        "[prefix [discord.com](https://evil.com/login)]",
        "[[https://discord.com](https://evil.com/login)]",
        "[outer [discord.com](https://evil.com/login)](https://google.com)",
    ];
    for msg in nested_cases {
        let out = check_content_links(msg, &settings);
        assert!(
            out.blocked,
            "expected nested markdown link `{msg}` to be blocked as MaskedLinkMismatch, got {out:?}"
        );
        assert_eq!(out.category, LinkViolationKind::MaskedLinkMismatch);
    }
}

#[test]
fn probe_link_filter_zero_width_and_idn_homograph_domains() {
    let settings = default_link_settings();

    let zero_width_and_homograph = [
        // Zero-width obfuscation in masked display
        "[di\u{200b}scord.com](https://evil.com/login)",
        "[di\u{200c}s\u{200d}c\u{feff}ord.com](https://evil.com/login)",
        // Zero-width obfuscation in phishing / typosquatting URL
        "https://d\u{200b}l\u{200c}scord.com/gift",
        "https://discord\u{200b}-nitro.com/claim",
        // Mixed-script Cyrillic/Latin
        "https://d\u{0456}scord.com/nitro",
        "https://p\u{0430}ypal.com/signin",
        // Pure Cyrillic confusable (`ԁіѕсогԁ.сом`)
        "https://\u{0501}\u{0456}\u{0455}\u{0441}\u{043e}\u{0433}\u{0501}.\u{0441}\u{043e}\u{043c}/nitro",
        // Greek confusable (`discοrd.com`)
        "https://disc\u{03bf}rd.com/gift",
        // Punycode
        "https://xn--discrd-9va.com/gift",
        // Masked homograph mismatch
        "[d\u{0456}scord.com](https://evil.com/login)",
    ];

    for msg in zero_width_and_homograph {
        let out = check_content_links(msg, &settings);
        assert!(
            out.blocked,
            "expected zero-width/homograph `{msg}` to be blocked, got {out:?}"
        );
    }

    // Zero-width stripped from official domain in direct URL resolves cleanly to official discord.com
    let zw_official = check_content_links("https://di\u{200b}scord.com/channels/1/2", &settings);
    assert!(!zw_official.blocked);
}

#[tokio::test]
async fn probe_link_filter_live_service_pipeline_and_update() {
    let db = open_memory_db();
    let client = build_rich_client();
    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let rules = Arc::new(RuleRepo::new(db.clone()));
    let warnings = Arc::new(WarningRepo::new(db.clone()));
    let logs = Arc::new(LogRepo::new(db.clone()));
    let security_repo = Arc::new(SecurityRepo::new(db));

    guilds
        .upsert(GuildSettings {
            guild_id: GUILD_ID.to_string(),
            modlog_channel_id: CH_MOD_LOG.to_string(),
            ..Default::default()
        })
        .await
        .unwrap();

    let mut sec = security_repo.get_settings(GUILD_ID).await.unwrap();
    sec.security_log_channel_id = CH_SEC_LOG.to_string();
    sec.link_filter_enabled = true;
    sec.link_action = "delete_only".to_string();
    security_repo.upsert_settings(sec).await.unwrap();

    let log_svc = Arc::new(LoggingService::new(logs, guilds.clone(), None));
    log_svc.set_security_repo(security_repo.clone());

    let svc = SecurityService::new(
        security_repo.clone(),
        guilds,
        rules,
        Some(warnings),
        Arc::new(ApiQueue::for_tests()),
        None,
        None,
        Some(log_svc),
    );

    // Malicious link in message_create is deleted and logged
    svc.on_message_create(
        client.clone(),
        GuildMessageEvent {
            id: "msg-lf-1".to_string(),
            guild_id: GUILD_ID.to_string(),
            channel_id: CH_GENERAL.to_string(),
            author_id: USER_ID.to_string(),
            content: "Check [google.com](https://google.com) & [discord.com](HTTPS://evil.com:8443/login)".to_string(),
            created_at: Utc::now(),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(client.deleted_messages().len(), 1);
    assert_eq!(client.deleted_messages()[0].message_id, "msg-lf-1");
    assert!(all_embeds(&client).iter().any(
        |(ch, emb)| ch == CH_SEC_LOG && emb.fields.iter().any(|f| f.value == "bot_link_filter")
    ));
}

// ============================================================================
// 2. File Filter Evasion Probes
// ============================================================================

#[test]
fn probe_file_filter_case_trailing_dots_double_ext_and_empty() {
    let allowed = default_allowed_exts();

    // Allowed uppercase / mixed-case & legitimate two-segment names
    for ok in [
        "IMAGE.PNG",
        "Photo.JpEg",
        "banner.WEBP",
        "anim.GiF",
        "  padded.png  ",
        "bat.png",
        "archive.7z.png",
    ] {
        assert!(
            check_filename(ok, &allowed).is_ok(),
            "expected `{ok}` to be allowed"
        );
    }

    // Blocked evasions
    let blocked = [
        "evil.EXE",
        "Payload.ScR",
        "dropper.BaT",
        "file.png.",
        "file.png..",
        "evil.exe.",
        "foo.tar.gz.exe",
        "innocent.bat.png",
        "doc.ps1.jpg",
        "payload.dll.gif",
        "",
        "   ",
        "\t\r\n",
        ".png",
        "noextension",
        "path/to/evil.EXE?token=1",
    ];
    for bad in blocked {
        assert!(
            check_filename(bad, &allowed).is_err(),
            "expected `{bad}` to be rejected"
        );
    }

    // Attachment URL fallback when filename is empty
    let bad_att = [AttachmentInfo {
        id: "a1".to_string(),
        filename: "   ".to_string(),
        url: "https://cdn.discordapp.com/attachments/1/2/evil.EXE?ex=1".to_string(),
        ..Default::default()
    }];
    assert!(check_attachments(&bad_att, &allowed).is_err());

    let empty_att = [AttachmentInfo {
        id: "a2".to_string(),
        filename: String::new(),
        url: String::new(),
        ..Default::default()
    }];
    assert!(check_attachments(&empty_att, &allowed).is_err());

    let ok_att = [AttachmentInfo {
        id: "a3".to_string(),
        filename: String::new(),
        url: "https://cdn.discordapp.com/attachments/1/2/photo.PNG?ex=1".to_string(),
        ..Default::default()
    }];
    assert!(check_attachments(&ok_att, &allowed).is_ok());
}

#[test]
fn probe_file_filter_whitespace_and_control_char_evasions() {
    let allowed = default_allowed_exts();

    // Control characters, NUL bytes, tabs, zero-width & bidi override chars inside filenames
    // must never allow evading double-extension or allowlist checks.
    let deceptive_filenames = [
        "image.p ng",
        "image.png\x07",
        "image.png\x00",
        "evil.exe\x00.png",
        "evil.exe\t.png",
        "evil.exe\n.png",
        "evil.exe\u{200b}.png",
        "evil.exe\u{202e}gnp.png",
        "image\x00.png",
    ];

    for bad in deceptive_filenames {
        assert!(
            check_filename(bad, &allowed).is_err(),
            "expected deceptive control/whitespace filename `{bad:?}` to be rejected"
        );
    }

    // Custom allowlist normalization validation
    assert!(normalize_extension("").is_err());
    assert!(normalize_extension("   ").is_err());
    assert!(normalize_extension("p ng").is_err());
    assert!(normalize_extension("../png").is_err());
    assert!(normalize_extension(".tar.gz").is_err());
    assert_eq!(normalize_extension("PDF").unwrap(), ".pdf");
    let custom = parse_extension_list(".PDF, png ; .txt").unwrap();
    assert_eq!(custom, vec![".pdf", ".png", ".txt"]);
    assert!(check_filename("report.PDF", &custom).is_ok());
    assert!(check_filename("trap.exe.pdf", &custom).is_err());
}

// ============================================================================
// 3. Anti-Raid & Anti-Nuke Concurrency / Boundary Probes
// ============================================================================

#[tokio::test]
async fn probe_antiraid_exact_threshold_and_account_age_boundaries() {
    let db = open_memory_db();
    let client = build_rich_client();
    let security_repo = Arc::new(SecurityRepo::new(db));
    let api_queue = Arc::new(ApiQueue::for_tests());

    let clock_ms = Arc::new(AtomicI64::new(
        Utc.with_ymd_and_hms(2026, 6, 1, 12, 0, 0)
            .unwrap()
            .timestamp_millis(),
    ));
    let clock_c = Arc::clone(&clock_ms);
    let clock = Arc::new(move || {
        Utc.timestamp_millis_opt(clock_c.load(Ordering::SeqCst))
            .unwrap()
    });

    // Default OFF check
    let defaults = security_repo.get_settings(GUILD_ID).await.unwrap();
    assert!(!defaults.anti_raid_enabled);

    let antiraid = AntiRaidService::with_clock(security_repo.clone(), api_queue, None, None, clock);

    // Configure: min_account_age_days=14, join_rate_limit=5, window=60s, action="kick"
    let mut sec = defaults;
    sec.anti_raid_enabled = true;
    sec.min_account_age_days = 14;
    sec.join_rate_limit = 5;
    sec.join_rate_window_secs = 60;
    sec.anti_raid_action = "kick".to_string();
    security_repo.upsert_settings(sec).await.unwrap();

    let now = Utc
        .timestamp_millis_opt(clock_ms.load(Ordering::SeqCst))
        .unwrap();

    // 1. Account age boundary: exactly 14 days old -> NOT triggered; 14 days - 1 second -> triggered
    let exact_14d_uid = snowflake_for_timestamp(now - ChronoDuration::days(14));
    let under_14d_uid =
        snowflake_for_timestamp(now - ChronoDuration::days(14) + ChronoDuration::seconds(1));

    antiraid
        .on_member_add(
            client.clone(),
            GuildMemberAdd {
                guild_id: GUILD_ID.to_string(),
                member: Member {
                    guild_id: GUILD_ID.to_string(),
                    user: Some(User {
                        id: exact_14d_uid.clone(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            },
        )
        .await;
    assert!(
        client.kicks().is_empty(),
        "exact 14d account must not trigger"
    );

    antiraid
        .on_member_add(
            client.clone(),
            GuildMemberAdd {
                guild_id: GUILD_ID.to_string(),
                member: Member {
                    guild_id: GUILD_ID.to_string(),
                    user: Some(User {
                        id: under_14d_uid.clone(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            },
        )
        .await;
    assert_eq!(client.kicks().len(), 1);
    assert_eq!(client.kicks()[0].user_id, under_14d_uid);

    // Advance clock past window so prior 2 joins expire
    clock_ms.fetch_add(65_000, Ordering::SeqCst);
    let now2 = Utc
        .timestamp_millis_opt(clock_ms.load(Ordering::SeqCst))
        .unwrap();
    let old_created = now2 - ChronoDuration::days(60);

    // 2. Join rate exact boundary: limit - 1 (4 joins) must NOT trigger; 5th join (limit) MUST trigger
    for i in 1..=4 {
        let uid = format!("40000000000000000{i}");
        client
            .state
            .lock()
            .unwrap()
            .user_created_at
            .insert(uid.clone(), old_created);
        antiraid
            .on_member_add(
                client.clone(),
                GuildMemberAdd {
                    guild_id: GUILD_ID.to_string(),
                    member: Member {
                        guild_id: GUILD_ID.to_string(),
                        user: Some(User {
                            id: uid,
                            ..Default::default()
                        }),
                        ..Default::default()
                    },
                },
            )
            .await;
    }
    assert_eq!(
        client.kicks().len(),
        1,
        "limit - 1 (4 joins) must not trigger kick"
    );

    let uid_5 = "400000000000000005".to_string();
    client
        .state
        .lock()
        .unwrap()
        .user_created_at
        .insert(uid_5.clone(), old_created);
    antiraid
        .on_member_add(
            client.clone(),
            GuildMemberAdd {
                guild_id: GUILD_ID.to_string(),
                member: Member {
                    guild_id: GUILD_ID.to_string(),
                    user: Some(User {
                        id: uid_5.clone(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            },
        )
        .await;
    assert_eq!(
        client.kicks().len(),
        2,
        "5th join (exact limit) must trigger kick"
    );
    assert_eq!(client.kicks()[1].user_id, uid_5);
}

#[tokio::test]
async fn probe_antiraid_concurrent_join_burst_under_tokio_join_and_lockdown_preservation() {
    let db = open_memory_db();
    let client = build_rich_client();
    let security_repo = Arc::new(SecurityRepo::new(db.clone()));
    let rules = Arc::new(RuleRepo::new(db));
    let api_queue = Arc::new(ApiQueue::for_tests());

    let quarantine = Arc::new(QuarantineService::new(
        security_repo.clone(),
        Some(rules),
        api_queue.clone(),
        None,
        None,
    ));

    let fixed_now = Utc.with_ymd_and_hms(2026, 6, 1, 12, 0, 0).unwrap();
    let antiraid = Arc::new(AntiRaidService::with_clock(
        security_repo.clone(),
        api_queue,
        Some(quarantine.clone()),
        None,
        Arc::new(move || fixed_now),
    ));

    let mut sec = security_repo.get_settings(GUILD_ID).await.unwrap();
    sec.anti_raid_enabled = true;
    sec.min_account_age_days = 14;
    sec.join_rate_limit = 5;
    sec.join_rate_window_secs = 60;
    sec.anti_raid_action = "quarantine".to_string();
    sec.quarantine_role_id = ROLE_QUARANTINE.to_string();
    sec.quarantine_channel_ids = vec![CH_QUARANTINE.to_string()];
    security_repo.upsert_settings(sec).await.unwrap();

    // Prepare 10 mature accounts (age 100d) joining concurrently via tokio::join!
    let old_created = fixed_now - ChronoDuration::days(100);
    let mut uids = Vec::new();
    for i in 0..10 {
        let uid = format!("5000000000000000{i:02}");
        {
            let mut st = client.state.lock().unwrap();
            st.user_created_at.insert(uid.clone(), old_created);
            st.member_positions
                .insert((GUILD_ID.to_string(), uid.clone()), Ok((5, false)));
        }
        uids.push(uid);
    }

    let make_ev = |uid: &str| GuildMemberAdd {
        guild_id: GUILD_ID.to_string(),
        member: Member {
            guild_id: GUILD_ID.to_string(),
            user: Some(User {
                id: uid.to_string(),
                ..Default::default()
            }),
            ..Default::default()
        },
    };

    tokio::join!(
        antiraid.on_member_add(client.clone(), make_ev(&uids[0])),
        antiraid.on_member_add(client.clone(), make_ev(&uids[1])),
        antiraid.on_member_add(client.clone(), make_ev(&uids[2])),
        antiraid.on_member_add(client.clone(), make_ev(&uids[3])),
        antiraid.on_member_add(client.clone(), make_ev(&uids[4])),
        antiraid.on_member_add(client.clone(), make_ev(&uids[5])),
        antiraid.on_member_add(client.clone(), make_ev(&uids[6])),
        antiraid.on_member_add(client.clone(), make_ev(&uids[7])),
        antiraid.on_member_add(client.clone(), make_ev(&uids[8])),
        antiraid.on_member_add(client.clone(), make_ev(&uids[9])),
    );

    let mut restricted_count = 0usize;
    for uid in &uids {
        if security_repo
            .get_restricted(GUILD_ID, uid, "quarantine")
            .await
            .unwrap()
            .is_some()
        {
            restricted_count += 1;
        }
    }
    assert_eq!(
        restricted_count, 6,
        "10 concurrent joins with join_rate_limit=5 must quarantine joins 5..=10 (6 members)"
    );

    // Lockdown must preserve private (CH_PRIVATE) and read-only (CH_READONLY) channels, lock CH_GENERAL, and restore cleanly
    antiraid
        .engage_lockdown(client.clone(), GUILD_ID, ADMIN_ID, "raid burst")
        .await
        .unwrap();
    let sec_locked = security_repo.get_settings(GUILD_ID).await.unwrap();
    assert!(sec_locked.lockdown_active);
    let locked_ids: HashSet<String> = sec_locked
        .lockdown_channel_states
        .iter()
        .map(|s| s.channel_id.clone())
        .collect();
    assert!(locked_ids.contains(CH_GENERAL));
    assert!(!locked_ids.contains(CH_PRIVATE));
    assert!(!locked_ids.contains(CH_READONLY));

    antiraid
        .unlock_lockdown(client.clone(), GUILD_ID, ADMIN_ID)
        .await
        .unwrap();
    let sec_unlocked = security_repo.get_settings(GUILD_ID).await.unwrap();
    assert!(!sec_unlocked.lockdown_active);
    assert!(sec_unlocked.lockdown_channel_states.is_empty());
}

#[tokio::test]
async fn probe_antinuke_exact_threshold_dedup_interleaved_gateway_and_audit_logs() {
    let db = open_memory_db();
    let client = build_rich_client();
    let security_repo = Arc::new(SecurityRepo::new(db));
    let suppression = Arc::new(ActiveOperationGuard::new());
    let api_queue = Arc::new(ApiQueue::for_tests());

    {
        let mut st = client.state.lock().unwrap();
        st.member_roles
            .entry((GUILD_ID.to_string(), ATTACKER_ID.to_string()))
            .or_default()
            .extend([ROLE_DANGER.to_string(), ROLE_COSMETIC.to_string()]);
    }

    let mut sec = security_repo.get_settings(GUILD_ID).await.unwrap();
    sec.anti_nuke_enabled = true;
    sec.webhook_protection_enabled = true;
    sec.anti_nuke_auto_restore = false;
    sec.channel_delete_limit = 3;
    sec.channel_delete_window_secs = 10;
    sec.webhook_spam_msg_limit = 5;
    sec.webhook_spam_mention_limit = 3;
    sec.webhook_spam_window_secs = 10;
    security_repo.upsert_settings(sec).await.unwrap();

    let clock_ms = Arc::new(AtomicI64::new(Utc::now().timestamp_millis()));
    let clock_c = Arc::clone(&clock_ms);
    let clock = Arc::new(move || {
        Utc.timestamp_millis_opt(clock_c.load(Ordering::SeqCst))
            .unwrap()
    });

    let antinuke = Arc::new(AntiNukeService::with_clock(
        security_repo,
        None,
        None,
        suppression,
        api_queue,
        None,
        clock,
    ));
    let router = Router::new();
    antinuke.register_gateway_events(&router);

    let now = Utc
        .timestamp_millis_opt(clock_ms.load(Ordering::SeqCst))
        .unwrap();
    let entry_1 = AuditLogEntryInfo {
        id: "aud-interleave-1".to_string(),
        guild_id: GUILD_ID.to_string(),
        action_type: AUDIT_ACTION_CHANNEL_DELETE,
        user_id: ATTACKER_ID.to_string(),
        target_id: "ch-x1".to_string(),
        created_at: now,
        ..Default::default()
    };
    let entry_2 = AuditLogEntryInfo {
        id: "aud-interleave-2".to_string(),
        guild_id: GUILD_ID.to_string(),
        action_type: AUDIT_ACTION_CHANNEL_DELETE,
        user_id: ATTACKER_ID.to_string(),
        target_id: "ch-x2".to_string(),
        created_at: now - ChronoDuration::seconds(30), // exact 30s boundary (must be accepted)
        ..Default::default()
    };
    let entry_stale = AuditLogEntryInfo {
        id: "aud-interleave-stale".to_string(),
        guild_id: GUILD_ID.to_string(),
        action_type: AUDIT_ACTION_CHANNEL_DELETE,
        user_id: ATTACKER_ID.to_string(),
        target_id: "ch-stale".to_string(),
        created_at: now - ChronoDuration::seconds(31), // 31s > 30s (must be ignored)
        ..Default::default()
    };

    {
        let mut st = client.state.lock().unwrap();
        st.audit_logs.insert(
            GUILD_ID.to_string(),
            vec![entry_1.clone(), entry_2.clone(), entry_stale],
        );
    }

    // Interleave concurrent audit_log_entry + channel_delete fallback polling for the SAME 2 entries (limit - 1)
    let ev_del_1 = ChannelDeleteEvent {
        guild_id: GUILD_ID.to_string(),
        channel_id: "ch-x1".to_string(),
        kind: ChannelType::GuildText,
        name: "x1".to_string(),
    };
    let ev_del_2 = ChannelDeleteEvent {
        guild_id: GUILD_ID.to_string(),
        channel_id: "ch-x2".to_string(),
        kind: ChannelType::GuildText,
        name: "x2".to_string(),
    };

    tokio::join!(
        router.handle_audit_log_entry(client.clone(), entry_1.clone()),
        router.handle_channel_delete(client.clone(), ev_del_1),
        router.handle_audit_log_entry(client.clone(), entry_2.clone()),
        router.handle_channel_delete(client.clone(), ev_del_2),
        router.handle_audit_log_entry(client.clone(), entry_1),
    );

    assert!(
        client.role_removes().is_empty(),
        "2 unique entries (limit - 1) + stale entry must NOT breach limit=3 even with interleaved gateway/audit events"
    );

    // Also probe unrelated role/ban/kick events at limit=1 below threshold (should not cross-contaminate channel_delete counter)
    router
        .handle_audit_log_entry(
            client.clone(),
            AuditLogEntryInfo {
                id: "aud-role-1".to_string(),
                guild_id: GUILD_ID.to_string(),
                action_type: AUDIT_ACTION_ROLE_DELETE,
                user_id: ATTACKER_ID.to_string(),
                target_id: "r1".to_string(),
                created_at: now,
                ..Default::default()
            },
        )
        .await;
    router
        .handle_guild_ban_add(
            client.clone(),
            GuildBanAddEvent {
                guild_id: GUILD_ID.to_string(),
                user: User {
                    id: "v1".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
    router
        .handle_member_remove(
            client.clone(),
            GuildMemberRemoveEvent {
                guild_id: GUILD_ID.to_string(),
                user: User {
                    id: "v2".to_string(),
                    ..Default::default()
                },
            },
        )
        .await;
    assert!(client.role_removes().is_empty());

    // 3rd unique channel_delete (exact limit=3) triggers demotion of ROLE_DANGER (preserving ROLE_COSMETIC)
    router
        .handle_audit_log_entry(
            client.clone(),
            AuditLogEntryInfo {
                id: "aud-interleave-3".to_string(),
                guild_id: GUILD_ID.to_string(),
                action_type: AUDIT_ACTION_CHANNEL_DELETE,
                user_id: ATTACKER_ID.to_string(),
                target_id: "ch-x3".to_string(),
                created_at: now,
                ..Default::default()
            },
        )
        .await;

    let roles = client
        .guild_member_roles_list(GUILD_ID, ATTACKER_ID)
        .await
        .unwrap();
    assert!(!roles.contains(&ROLE_DANGER.to_string()));
    assert!(roles.contains(&ROLE_COSMETIC.to_string()));
}

#[tokio::test]
async fn probe_antinuke_webhook_spam_just_under_vs_at_limit_and_window_expiry() {
    let db = open_memory_db();
    let client = build_rich_client();
    let security_repo = Arc::new(SecurityRepo::new(db));
    let suppression = Arc::new(ActiveOperationGuard::new());
    let api_queue = Arc::new(ApiQueue::for_tests());

    let clock_ms = Arc::new(AtomicI64::new(
        Utc.with_ymd_and_hms(2026, 6, 1, 12, 0, 0)
            .unwrap()
            .timestamp_millis(),
    ));
    let clock_c = Arc::clone(&clock_ms);
    let clock = Arc::new(move || {
        Utc.timestamp_millis_opt(clock_c.load(Ordering::SeqCst))
            .unwrap()
    });

    let mut sec = security_repo.get_settings(GUILD_ID).await.unwrap();
    sec.webhook_protection_enabled = true;
    sec.webhook_spam_msg_limit = 5;
    sec.webhook_spam_mention_limit = 3;
    sec.webhook_spam_window_secs = 10;
    security_repo.upsert_settings(sec).await.unwrap();

    let antinuke = AntiNukeService::with_clock(
        security_repo,
        None,
        None,
        suppression,
        api_queue,
        None,
        clock,
    );

    let make_wh_msg = |id: &str, wh_id: &str, content: &str| GuildMessageEvent {
        id: id.to_string(),
        guild_id: GUILD_ID.to_string(),
        channel_id: CH_GENERAL.to_string(),
        author_id: wh_id.to_string(),
        author_bot: true,
        webhook_id: Some(wh_id.to_string()),
        content: content.to_string(),
        created_at: Utc::now(),
        ..Default::default()
    };

    // 1. Message rate: 4 messages (limit - 1) must NOT trigger; 5th message triggers
    for i in 1..=4 {
        assert!(
            !antinuke
                .inspect_message(
                    client.clone(),
                    &make_wh_msg(&format!("m-{i}"), "wh-rate", "ping")
                )
                .await
        );
    }
    assert!(client.deleted_webhooks().is_empty());

    assert!(
        antinuke
            .inspect_message(client.clone(), &make_wh_msg("m-5", "wh-rate", "ping"))
            .await
    );
    assert_eq!(client.deleted_webhooks(), vec!["wh-rate"]);
    assert_eq!(client.bulk_deleted_messages()[0].message_ids.len(), 5);

    // 2. Mention limit: 2 mentions (limit - 1) must NOT trigger; 3rd mention triggers
    assert!(
        !antinuke
            .inspect_message(
                client.clone(),
                &make_wh_msg("mm-1", "wh-mention", "@everyone @here hello")
            )
            .await
    );
    assert_eq!(client.deleted_webhooks(), vec!["wh-rate"]);
    assert!(
        antinuke
            .inspect_message(
                client.clone(),
                &make_wh_msg("mm-2", "wh-mention", "@here again")
            )
            .await
    );
    assert_eq!(client.deleted_webhooks(), vec!["wh-rate", "wh-mention"]);

    // 3. Window expiry: 4 messages at t=0, advance 11s (> 10s window), 1 message does NOT trigger
    for i in 1..=4 {
        assert!(
            !antinuke
                .inspect_message(
                    client.clone(),
                    &make_wh_msg(&format!("w-{i}"), "wh-win", "ok")
                )
                .await
        );
    }
    clock_ms.fetch_add(11_000, Ordering::SeqCst);
    assert!(
        !antinuke
            .inspect_message(client.clone(), &make_wh_msg("w-5", "wh-win", "ok"))
            .await
    );
    assert_eq!(client.deleted_webhooks(), vec!["wh-rate", "wh-mention"]);

    // 4. Webhook create audit entry without target_id falls back to channel_webhooks_list
    {
        let mut st = client.state.lock().unwrap();
        st.webhooks.insert(
            CH_GENERAL.to_string(),
            vec![WebhookInfo {
                id: "wh-resolved".to_string(),
                guild_id: GUILD_ID.to_string(),
                channel_id: CH_GENERAL.to_string(),
                name: "sneaky".to_string(),
                user_id: Some(ATTACKER_ID.to_string()),
            }],
        );
        st.audit_logs.insert(
            GUILD_ID.to_string(),
            vec![AuditLogEntryInfo {
                id: "aud-wh-fallback".to_string(),
                guild_id: GUILD_ID.to_string(),
                action_type: AUDIT_ACTION_WEBHOOK_CREATE,
                user_id: ATTACKER_ID.to_string(),
                target_id: String::new(),
                created_at: Utc
                    .timestamp_millis_opt(clock_ms.load(Ordering::SeqCst))
                    .unwrap(),
                ..Default::default()
            }],
        );
    }
    antinuke
        .on_webhook_update(
            client.clone(),
            WebhookUpdateEvent {
                guild_id: GUILD_ID.to_string(),
                channel_id: CH_GENERAL.to_string(),
            },
        )
        .await;
    assert!(client
        .deleted_webhooks()
        .contains(&"wh-resolved".to_string()));
}

#[tokio::test]
async fn probe_active_operation_guard_drop_safety_and_api_queue_rate_limits() {
    let db = open_memory_db();
    let client = build_rich_client();
    let security_repo = Arc::new(SecurityRepo::new(db));
    let suppression = Arc::new(ActiveOperationGuard::new());
    let api_queue = Arc::new(ApiQueue::for_tests());

    let mut sec = security_repo.get_settings(GUILD_ID).await.unwrap();
    sec.anti_nuke_enabled = true;
    sec.channel_delete_limit = 1;
    security_repo.upsert_settings(sec).await.unwrap();

    // 1. Early Err return inside spawned async task drops SuppressionGuard cleanly
    let sup_c = Arc::clone(&suppression);
    let early_res: Result<(), &'static str> = async move {
        let _guard = sup_c.try_acquire_restore(GUILD_ID).expect("acquire");
        assert!(sup_c.is_suppressed(GUILD_ID));
        Err("simulated restore error")
    }
    .await;
    assert!(early_res.is_err());
    assert!(!suppression.is_suppressed(GUILD_ID));

    // 2. Task abort drops SuppressionGuard cleanly
    let sup_c = Arc::clone(&suppression);
    let (tx, rx) = tokio::sync::oneshot::channel::<()>();
    let handle = tokio::spawn(async move {
        let _guard = sup_c.try_acquire_restore(GUILD_ID).expect("acquire");
        let _ = tx.send(());
        futures_forever().await;
    });
    rx.await.unwrap();
    assert!(suppression.is_suppressed(GUILD_ID));
    handle.abort();
    let _ = handle.await;
    assert!(
        !suppression.is_suppressed(GUILD_ID),
        "aborted task must drop SuppressionGuard"
    );

    // 3. Task panic drops SuppressionGuard cleanly
    let sup_c = Arc::clone(&suppression);
    let panic_handle = tokio::spawn(async move {
        let _guard = sup_c.try_acquire_restore(GUILD_ID).expect("acquire");
        panic!("boom");
    });
    assert!(panic_handle.await.unwrap_err().is_panic());
    assert!(
        !suppression.is_suppressed(GUILD_ID),
        "panicked task must drop SuppressionGuard"
    );

    // 4. While guard is held, AntiNuke suppresses; once dropped, AntiNuke enforces
    let antinuke = AntiNukeService::new(
        security_repo,
        None,
        None,
        Arc::clone(&suppression),
        Arc::clone(&api_queue),
        None,
    );
    {
        let mut st = client.state.lock().unwrap();
        st.member_roles
            .entry((GUILD_ID.to_string(), ATTACKER_ID.to_string()))
            .or_default()
            .insert(ROLE_DANGER.to_string());
    }
    {
        let _g = suppression.try_acquire_restore(GUILD_ID).unwrap();
        antinuke
            .on_audit_log_entry(
                client.clone(),
                AuditLogEntryInfo {
                    id: "suppressed-1".to_string(),
                    guild_id: GUILD_ID.to_string(),
                    action_type: AUDIT_ACTION_CHANNEL_DELETE,
                    user_id: ATTACKER_ID.to_string(),
                    target_id: "c1".to_string(),
                    created_at: Utc::now(),
                    ..Default::default()
                },
            )
            .await;
        assert!(client.role_removes().is_empty());
    }
    antinuke
        .on_audit_log_entry(
            client.clone(),
            AuditLogEntryInfo {
                id: "unsuppressed-1".to_string(),
                guild_id: GUILD_ID.to_string(),
                action_type: AUDIT_ACTION_CHANNEL_DELETE,
                user_id: ATTACKER_ID.to_string(),
                target_id: "c2".to_string(),
                created_at: Utc::now(),
                ..Default::default()
            },
        )
        .await;
    assert_eq!(client.role_removes().len(), 1);

    // 5. ApiQueue stress: concurrent operations + 429 retry exhaustion
    let active = Arc::new(AtomicUsize::new(0));
    let max_seen = Arc::new(AtomicUsize::new(0));
    let mut futs = Vec::new();
    for i in 0..16 {
        let q = Arc::clone(&api_queue);
        let a = Arc::clone(&active);
        let m = Arc::clone(&max_seen);
        futs.push(tokio::spawn(async move {
            q.run("guild-serial", || {
                let a = Arc::clone(&a);
                let m = Arc::clone(&m);
                async move {
                    let cur = a.fetch_add(1, Ordering::SeqCst) + 1;
                    m.fetch_max(cur, Ordering::SeqCst);
                    tokio::task::yield_now().await;
                    a.fetch_sub(1, Ordering::SeqCst);
                    Ok::<usize, DiscordError>(i)
                }
            })
            .await
            .unwrap()
        }));
    }
    for f in futs {
        let _ = f.await.unwrap();
    }
    assert_eq!(
        max_seen.load(Ordering::SeqCst),
        1,
        "ApiQueue must strictly serialize operations per guild"
    );

    let limited = api_queue
        .run("guild-serial", || async {
            Err::<(), DiscordError>(DiscordError::RateLimited {
                retry_after_ms: 0,
                message: "always 429".to_string(),
            })
        })
        .await;
    assert!(matches!(limited, Err(DiscordError::RateLimited { .. })));
}

async fn futures_forever() {
    std::future::pending::<()>().await;
}

// ============================================================================
// 4. Quarantine Permission Edge-Case Probes
// ============================================================================

#[tokio::test]
async fn probe_quarantine_channel_with_3_roles_and_everyone_custom_overwrites() {
    let db = open_memory_db();
    let client = build_rich_client();
    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let rules = Arc::new(RuleRepo::new(db.clone()));
    let logs = Arc::new(LogRepo::new(db.clone()));
    let security_repo = Arc::new(SecurityRepo::new(db));

    guilds
        .upsert(GuildSettings {
            guild_id: GUILD_ID.to_string(),
            modlog_channel_id: CH_MOD_LOG.to_string(),
            ..Default::default()
        })
        .await
        .unwrap();
    let mut sec = security_repo.get_settings(GUILD_ID).await.unwrap();
    sec.security_log_channel_id = CH_SEC_LOG.to_string();
    sec.quarantine_role_id = ROLE_QUARANTINE.to_string();
    sec.quarantine_channel_ids = vec![CH_QUARANTINE.to_string()];
    security_repo.upsert_settings(sec).await.unwrap();

    {
        let mut st = client.state.lock().unwrap();
        st.member_roles
            .entry((GUILD_ID.to_string(), USER_ID.to_string()))
            .or_default()
            .extend([ROLE_1.to_string(), ROLE_2.to_string(), ROLE_3.to_string()]);
    }

    let q = QuarantineService::new(
        security_repo.clone(),
        Some(rules),
        Arc::new(ApiQueue::for_tests()),
        None,
        None,
    );

    q.apply_quarantine(client.clone(), GUILD_ID, USER_ID, ADMIN_ID, "3-role test")
        .await
        .unwrap();

    let channels = client.guild_channels_list(GUILD_ID).await.unwrap();
    let q_room = channels.iter().find(|c| c.id == CH_QUARANTINE).unwrap();
    let vip_room = channels.iter().find(|c| c.id == CH_VIP).unwrap();

    // Allowed quarantine room preserves @everyone READ_MESSAGE_HISTORY while denying VIEW_CHANNEL,
    // preserves all 3 custom role overwrites, and allows ROLE_QUARANTINE.
    let q_ev = q_room
        .permission_overwrites
        .iter()
        .find(|o| o.kind == 0 && o.id == GUILD_ID)
        .unwrap();
    assert_ne!(q_ev.allow & Permissions::READ_MESSAGE_HISTORY, 0);
    assert_ne!(q_ev.deny & Permissions::VIEW_CHANNEL, 0);
    for (rid, exp_allow, exp_deny) in [
        (ROLE_1, Permissions::MANAGE_MESSAGES, 0),
        (ROLE_2, 0, Permissions::EMBED_LINKS),
        (ROLE_3, Permissions::ATTACH_FILES, 0),
    ] {
        let ow = q_room
            .permission_overwrites
            .iter()
            .find(|o| o.kind == 0 && o.id == rid)
            .expect("custom role overwrite preserved on quarantine room");
        assert_eq!(ow.allow, exp_allow);
        assert_eq!(ow.deny, exp_deny);
    }

    // CH_VIP preserves @everyone and all 3 role overwrites, adds ROLE_QUARANTINE deny,
    // and adds member-level deny for USER_ID (because ROLE_1 had Allow VIEW_CHANNEL | SEND_MESSAGES).
    assert!(vip_room
        .permission_overwrites
        .iter()
        .any(|o| o.kind == 1 && o.id == USER_ID && (o.deny & Permissions::VIEW_CHANNEL) != 0));
    assert!(vip_room
        .permission_overwrites
        .iter()
        .any(|o| o.kind == 0 && o.id == ROLE_1 && (o.allow & Permissions::VIEW_CHANNEL) != 0));
    assert!(vip_room
        .permission_overwrites
        .iter()
        .any(|o| o.kind == 0 && o.id == ROLE_2 && o.allow == Permissions::MANAGE_MESSAGES));
    assert!(vip_room
        .permission_overwrites
        .iter()
        .any(|o| o.kind == 0 && o.id == ROLE_3 && o.deny == Permissions::ATTACH_FILES));

    // Release restores all 3 roles and removes member-level deny
    let router = Router::new();
    let q_reg = kekse_bot::quarantine::register(
        &router,
        security_repo.clone(),
        None,
        Arc::new(ApiQueue::for_tests()),
        None,
        Some(Arc::new(LoggingService::new(logs, guilds, None))),
    );
    let _ = q_reg;
    router
        .handle_interaction(
            client.clone(),
            slash(
                MOD_ID,
                Permissions::MODERATE_MEMBERS,
                "unquarantine",
                vec![CommandOption {
                    name: "user".to_string(),
                    value: CommandOptionValue::User(USER_ID.to_string()),
                }],
            ),
        )
        .await;

    let restored_roles = client
        .guild_member_roles_list(GUILD_ID, USER_ID)
        .await
        .unwrap();
    assert!(restored_roles.contains(&ROLE_1.to_string()));
    assert!(restored_roles.contains(&ROLE_2.to_string()));
    assert!(restored_roles.contains(&ROLE_3.to_string()));
    assert!(!restored_roles.contains(&ROLE_QUARANTINE.to_string()));

    let vip_after = client
        .guild_channels_list(GUILD_ID)
        .await
        .unwrap()
        .into_iter()
        .find(|c| c.id == CH_VIP)
        .unwrap();
    assert!(!vip_after
        .permission_overwrites
        .iter()
        .any(|o| o.kind == 1 && o.id == USER_ID));
}

#[tokio::test]
async fn probe_quarantine_and_jail_coexistence_and_release_order() {
    let db = open_memory_db();
    let client = build_rich_client();
    let security_repo = Arc::new(SecurityRepo::new(db));
    let api_queue = Arc::new(ApiQueue::for_tests());

    let mut sec = security_repo.get_settings(GUILD_ID).await.unwrap();
    sec.quarantine_role_id = ROLE_QUARANTINE.to_string();
    sec.quarantine_channel_ids = vec![CH_QUARANTINE.to_string()];
    sec.jail_role_id = ROLE_JAIL.to_string();
    sec.jail_channel_ids = vec![CH_JAIL.to_string()];
    security_repo.upsert_settings(sec).await.unwrap();

    // User holds ROLE_1 (which has Allow VIEW_CHANNEL | SEND_MESSAGES on CH_VIP) and ROLE_COSMETIC
    {
        let mut st = client.state.lock().unwrap();
        st.member_roles
            .entry((GUILD_ID.to_string(), USER_ID.to_string()))
            .or_default()
            .extend([ROLE_1.to_string(), ROLE_COSMETIC.to_string()]);
    }

    let router = Router::new();
    let q = kekse_bot::quarantine::register(
        &router,
        security_repo.clone(),
        None,
        api_queue,
        None,
        None,
    );

    // Step 1: Apply Quarantine
    q.apply_quarantine(
        client.clone(),
        GUILD_ID,
        USER_ID,
        MOD_ID,
        "step 1 quarantine",
    )
    .await
    .unwrap();

    // Step 2: Apply Jail while user is STILL Quarantined
    q.apply_jail(client.clone(), GUILD_ID, USER_ID, MOD_ID, "step 2 jail")
        .await
        .unwrap();

    let mid_roles = client
        .guild_member_roles_list(GUILD_ID, USER_ID)
        .await
        .unwrap();
    assert!(mid_roles.contains(&ROLE_QUARANTINE.to_string()));
    assert!(mid_roles.contains(&ROLE_JAIL.to_string()));

    // Step 3: Release Quarantine FIRST while user is STILL in Jail!
    router
        .handle_interaction(
            client.clone(),
            slash(
                MOD_ID,
                Permissions::MODERATE_MEMBERS,
                "unquarantine",
                vec![CommandOption {
                    name: "user".to_string(),
                    value: CommandOptionValue::User(USER_ID.to_string()),
                }],
            ),
        )
        .await;

    let after_unq_roles = client
        .guild_member_roles_list(GUILD_ID, USER_ID)
        .await
        .unwrap();
    assert!(
        after_unq_roles.contains(&ROLE_JAIL.to_string()),
        "user must still hold ROLE_JAIL after unquarantine"
    );
    assert!(
        !after_unq_roles.contains(&ROLE_QUARANTINE.to_string()),
        "ROLE_QUARANTINE must be removed after unquarantine"
    );
    // CRITICAL INVARIANT: While still in Jail, saved roles (especially ROLE_1 with CH_VIP Allow!)
    // MUST NOT be restored yet (nor must CH_VIP member-deny be dropped if ROLE_1 were present).
    assert!(
        !after_unq_roles.contains(&ROLE_1.to_string()),
        "unquarantining a user who is STILL jailed must NOT restore ROLE_1 while jail is active (leaks CH_VIP access!)"
    );
    assert!(
        !after_unq_roles.contains(&ROLE_COSMETIC.to_string()),
        "saved roles must remain withheld until all active restrictions (jail + quarantine) are released"
    );

    // Step 4: Now release Jail SECOND -> NOW saved roles must be restored and member overwrites cleaned up!
    router
        .handle_interaction(
            client.clone(),
            slash(
                MOD_ID,
                Permissions::MODERATE_MEMBERS,
                "unjail",
                vec![CommandOption {
                    name: "user".to_string(),
                    value: CommandOptionValue::User(USER_ID.to_string()),
                }],
            ),
        )
        .await;

    let final_roles = client
        .guild_member_roles_list(GUILD_ID, USER_ID)
        .await
        .unwrap();
    assert!(!final_roles.contains(&ROLE_JAIL.to_string()));
    assert!(
        final_roles.contains(&ROLE_1.to_string()),
        "ROLE_1 must be restored once final restriction (jail) is lifted"
    );
    assert!(
        final_roles.contains(&ROLE_COSMETIC.to_string()),
        "ROLE_COSMETIC must be restored once final restriction (jail) is lifted"
    );
    assert!(security_repo
        .list_restricted_for_user(GUILD_ID, USER_ID)
        .await
        .unwrap()
        .is_empty());
}

#[tokio::test]
async fn probe_quarantine_admin_auto_vs_manual_jail_rejoin_and_new_channel() {
    let db = open_memory_db();
    let client = build_rich_client();
    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let logs = Arc::new(LogRepo::new(db.clone()));
    let security_repo = Arc::new(SecurityRepo::new(db));

    guilds
        .upsert(GuildSettings {
            guild_id: GUILD_ID.to_string(),
            modlog_channel_id: CH_MOD_LOG.to_string(),
            ..Default::default()
        })
        .await
        .unwrap();
    let mut sec = security_repo.get_settings(GUILD_ID).await.unwrap();
    sec.security_log_channel_id = CH_SEC_LOG.to_string();
    sec.quarantine_role_id = ROLE_QUARANTINE.to_string();
    sec.quarantine_channel_ids = vec![CH_QUARANTINE.to_string()];
    sec.jail_role_id = ROLE_JAIL.to_string();
    sec.jail_channel_ids = vec![CH_JAIL.to_string()];
    security_repo.upsert_settings(sec).await.unwrap();

    let log_svc = Arc::new(LoggingService::new(logs, guilds, None));
    log_svc.set_security_repo(security_repo.clone());

    let router = Router::new();
    let q = kekse_bot::quarantine::register(
        &router,
        security_repo.clone(),
        None,
        Arc::new(ApiQueue::for_tests()),
        None,
        Some(log_svc),
    );

    // 1. Manual /jail on ADMINISTRATOR -> rejected without bot_hierarchy_error spam
    router
        .handle_interaction(
            client.clone(),
            slash(
                MOD_ID,
                Permissions::MODERATE_MEMBERS,
                "jail",
                vec![CommandOption {
                    name: "user".to_string(),
                    value: CommandOptionValue::User(ADMIN_TARGET_ID.to_string()),
                }],
            ),
        )
        .await;
    assert!(client
        .edits()
        .last()
        .unwrap()
        .content
        .contains("Administrator"));
    assert!(security_repo
        .get_restricted(GUILD_ID, ADMIN_TARGET_ID, RestrictedKind::Jail.as_str())
        .await
        .unwrap()
        .is_none());

    // 2. Auto-quarantine on ADMINISTRATOR -> returns Err AND logs bot_hierarchy_error
    let embeds_before = all_embeds(&client).len();
    let err = q
        .apply_quarantine(
            client.clone(),
            GUILD_ID,
            ADMIN_TARGET_ID,
            BOT_ID,
            "auto trigger on admin",
        )
        .await
        .unwrap_err();
    assert!(err.contains("Administrator"));
    let new_embeds = &all_embeds(&client)[embeds_before..];
    assert!(new_embeds
        .iter()
        .any(|(ch, emb)| ch == CH_SEC_LOG
            && emb.fields.iter().any(|f| f.value == "bot_hierarchy_error")));

    // 3. Rejoin evasion & new channel creation sync
    {
        let mut st = client.state.lock().unwrap();
        st.member_roles
            .entry((GUILD_ID.to_string(), USER_ID.to_string()))
            .or_default()
            .insert(ROLE_1.to_string());
    }
    q.apply_quarantine(client.clone(), GUILD_ID, USER_ID, MOD_ID, "isolate")
        .await
        .unwrap();

    // Simulate user leaving (roles cleared) and rejoining with ROLE_1
    client
        .state
        .lock()
        .unwrap()
        .member_roles
        .remove(&(GUILD_ID.to_string(), USER_ID.to_string()));
    router
        .handle_member_add(
            client.clone(),
            GuildMemberAdd {
                guild_id: GUILD_ID.to_string(),
                member: Member {
                    guild_id: GUILD_ID.to_string(),
                    roles: vec![ROLE_1.to_string()],
                    user: Some(User {
                        id: USER_ID.to_string(),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            },
        )
        .await;
    assert!(client
        .member_has_role(GUILD_ID, USER_ID, ROLE_QUARANTINE)
        .await
        .unwrap());

    // New channel created -> both ROLE_QUARANTINE and ROLE_JAIL denied
    let ow_before = client.overwrite_sets().len();
    router
        .handle_channel_create(
            client.clone(),
            ChannelCreateEvent {
                guild_id: GUILD_ID.to_string(),
                channel_id: "200000000000000999".to_string(),
                kind: ChannelType::GuildText,
                name: "fresh-chat".to_string(),
            },
        )
        .await;
    let new_ows = &client.overwrite_sets()[ow_before..];
    assert!(new_ows
        .iter()
        .any(|o| o.channel_id == "200000000000000999" && o.overwrite.id == ROLE_QUARANTINE));
    assert!(new_ows
        .iter()
        .any(|o| o.channel_id == "200000000000000999" && o.overwrite.id == ROLE_JAIL));
}

#[tokio::test]
async fn probe_bypass_scopes_and_everyone_rejection_in_filters() {
    let db = open_memory_db();
    let client = build_rich_client();
    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let rules = Arc::new(RuleRepo::new(db.clone()));
    let security_repo = Arc::new(SecurityRepo::new(db));
    let svc = SecurityService::new(
        security_repo.clone(),
        guilds,
        rules,
        None,
        Arc::new(ApiQueue::for_tests()),
        None,
        None,
        None,
    );

    // Reject @everyone role bypass
    let err = svc
        .bypass()
        .add_entry(
            GUILD_ID,
            kekse_bot::store::BypassTargetKind::Role,
            GUILD_ID,
            BypassScope::All,
            ADMIN_ID,
        )
        .await
        .unwrap_err();
    assert!(err.contains("@everyone"));

    // Scope isolation: LinkFilter bypass does NOT bypass FileFilter
    security_repo
        .add_whitelist(WhitelistEntry {
            guild_id: GUILD_ID.to_string(),
            target_kind: "user".to_string(),
            target_id: USER_ID.to_string(),
            scope: BypassScope::LinkFilter.as_str().to_string(),
            added_by: ADMIN_ID.to_string(),
            created_at_ms: Utc::now().timestamp_millis(),
        })
        .await
        .unwrap();

    let mut sec = security_repo.get_settings(GUILD_ID).await.unwrap();
    sec.link_filter_enabled = true;
    sec.file_filter_enabled = true;
    sec.link_action = "delete_only".to_string();
    sec.file_action = "delete_only".to_string();
    security_repo.upsert_settings(sec).await.unwrap();

    // Message with phishing link only -> bypassed
    svc.on_message_create(
        client.clone(),
        GuildMessageEvent {
            id: "msg-bp-link".to_string(),
            guild_id: GUILD_ID.to_string(),
            channel_id: CH_GENERAL.to_string(),
            author_id: USER_ID.to_string(),
            content: "https://discord-nitro.com/claim".to_string(),
            created_at: Utc::now(),
            ..Default::default()
        },
    )
    .await;
    assert!(client.deleted_messages().is_empty());

    // Message with .exe attachment -> NOT bypassed by LinkFilter scope -> deleted!
    svc.on_message_create(
        client.clone(),
        GuildMessageEvent {
            id: "msg-bp-file".to_string(),
            guild_id: GUILD_ID.to_string(),
            channel_id: CH_GENERAL.to_string(),
            author_id: USER_ID.to_string(),
            attachments: vec![AttachmentInfo {
                id: "att-1".to_string(),
                filename: "evil.exe".to_string(),
                ..Default::default()
            }],
            created_at: Utc::now(),
            ..Default::default()
        },
    )
    .await;
    assert_eq!(client.deleted_messages().len(), 1);
    assert_eq!(client.deleted_messages()[0].message_id, "msg-bp-file");
}
