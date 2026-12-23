use kekse_bot::bot::ChannelType;
use kekse_bot::snapshot::{parse_discord_template_json, parse_template_code};

#[test]
fn parse_template_code_accepts_discord_new_and_variants() {
    assert_eq!(
        parse_template_code("https://discord.new/8Cs5nqcZ8ytv").unwrap(),
        "8Cs5nqcZ8ytv"
    );
    assert_eq!(
        parse_template_code("  http://discord.new/8Cs5nqcZ8ytv/  ").unwrap(),
        "8Cs5nqcZ8ytv"
    );
    assert_eq!(
        parse_template_code("discord.new/8Cs5nqcZ8ytv?utm_source=test").unwrap(),
        "8Cs5nqcZ8ytv"
    );
    assert_eq!(
        parse_template_code("https://discord.com/template/8Cs5nqcZ8ytv").unwrap(),
        "8Cs5nqcZ8ytv"
    );
    assert_eq!(
        parse_template_code("https://discordapp.com/template/8Cs5nqcZ8ytv").unwrap(),
        "8Cs5nqcZ8ytv"
    );
    assert_eq!(parse_template_code("8Cs5nqcZ8ytv").unwrap(), "8Cs5nqcZ8ytv");
}

#[test]
fn parse_template_code_rejects_invalid_and_spoofed_urls() {
    for bad in [
        "",
        "   ",
        "https://discord.gg/8Cs5nqcZ8ytv",
        "https://evil.com/discord.new/8Cs5nqcZ8ytv",
        "https://discord.new/",
        "https://discord.new/../secret",
        "ab",
        "has spaces inside",
        "https://discord.new/8Cs5nqcZ8ytv/extra/path",
    ] {
        assert!(
            parse_template_code(bad).is_err(),
            "expected error for: {bad:?}"
        );
    }
}

#[test]
fn parse_discord_template_json_handles_int_and_string_ids_and_strips_member_overwrites() {
    let raw = r#"{
        "code": "8Cs5nqcZ8ytv",
        "name": "Gaming Template",
        "description": "Nice server",
        "usage_count": 12,
        "serialized_source_guild": {
            "name": "Origin Guild",
            "roles": [
                { "id": 0, "name": "@everyone", "color": 0, "hoist": false, "mentionable": false, "permissions": "104324673" },
                { "id": 1, "name": "Admin", "color": 16711680, "hoist": true, "mentionable": true, "permissions": 8 }
            ],
            "channels": [
                {
                    "id": 10,
                    "type": 4,
                    "name": "Info",
                    "position": 0,
                    "parent_id": null,
                    "topic": null,
                    "nsfw": false,
                    "rate_limit_per_user": 0,
                    "bitrate": 0,
                    "user_limit": 0,
                    "permission_overwrites": [
                        { "id": 0, "type": 0, "allow": "0", "deny": "2048" },
                        { "id": "999999", "type": 1, "allow": "1024", "deny": "0" }
                    ]
                },
                {
                    "id": "11",
                    "type": 0,
                    "name": "announcements",
                    "position": 1,
                    "parent_id": 10,
                    "topic": "News",
                    "nsfw": false,
                    "rate_limit_per_user": 5,
                    "permission_overwrites": [
                        { "id": 1, "type": 0, "allow": 2048, "deny": "0" }
                    ]
                },
                {
                    "id": "12",
                    "type": 2,
                    "name": "Lobby",
                    "position": 2,
                    "parent_id": "10",
                    "bitrate": 64000,
                    "user_limit": 10,
                    "permission_overwrites": []
                }
            ]
        }
    }"#;

    let tpl = parse_discord_template_json(raw).unwrap();
    assert_eq!(tpl.code, "8Cs5nqcZ8ytv");
    assert_eq!(tpl.name, "Gaming Template");
    assert_eq!(tpl.description, "Nice server");
    assert_eq!(tpl.usage_count, 12);
    assert_eq!(tpl.snapshot.guild_id, "0");
    assert_eq!(tpl.snapshot.guild_name, "Origin Guild");
    assert_eq!(tpl.snapshot.roles.len(), 2);
    assert_eq!(tpl.snapshot.roles[0].id, "0");
    assert_eq!(tpl.snapshot.roles[0].permissions, 104324673);
    assert_eq!(tpl.snapshot.roles[1].id, "1");
    assert_eq!(tpl.snapshot.roles[1].permissions, 8);

    // Categories sorted first, member overwrite stripped.
    assert_eq!(tpl.snapshot.channels.len(), 3);
    assert_eq!(tpl.snapshot.channels[0].kind, ChannelType::GuildCategory);
    assert_eq!(tpl.snapshot.channels[0].permission_overwrites.len(), 1);
    assert_eq!(tpl.snapshot.channels[0].permission_overwrites[0].id, "0");
    assert_eq!(tpl.snapshot.channels[1].parent_id.as_deref(), Some("10"));
    assert_eq!(tpl.snapshot.channels[1].rate_limit_per_user, 5);
    assert_eq!(tpl.snapshot.channels[2].kind, ChannelType::GuildVoice);
    assert_eq!(tpl.snapshot.channels[2].bitrate, 64000);
    assert_eq!(tpl.snapshot.channels[2].user_limit, 10);
}

#[test]
fn parse_discord_template_json_skips_unknown_channel_types_and_handles_nulls() {
    let raw = r#"{
        "code": "Abc12345",
        "name": "Minimal",
        "description": null,
        "usage_count": null,
        "serialized_source_guild": {
            "name": "Test Guild",
            "roles": [
                { "id": "42", "name": "@everyone", "permissions": "0" }
            ],
            "channels": [
                { "id": 1, "type": 99, "name": "unknown-kind", "position": 0 },
                { "id": 2, "type": 5, "name": "news", "position": 0 },
                { "id": 3, "type": 13, "name": "stage", "position": 1 },
                { "id": 4, "type": 15, "name": "forum", "position": 2 },
                { "id": 5, "type": 16, "name": "media", "position": 3 }
            ]
        }
    }"#;

    let tpl = parse_discord_template_json(raw).unwrap();
    assert_eq!(tpl.description, "");
    assert_eq!(tpl.usage_count, 0);
    assert_eq!(tpl.snapshot.guild_id, "42");
    assert_eq!(tpl.snapshot.channels.len(), 4);
    assert_eq!(tpl.snapshot.channels[0].kind, ChannelType::GuildNews);
    assert_eq!(tpl.snapshot.channels[1].kind, ChannelType::GuildStageVoice);
    assert_eq!(tpl.snapshot.channels[2].kind, ChannelType::GuildForum);
    assert_eq!(tpl.snapshot.channels[3].kind, ChannelType::GuildMedia);
}

#[test]
fn parse_discord_template_json_rejects_malformed_json() {
    assert!(parse_discord_template_json("not json").is_err());
    assert!(parse_discord_template_json("{}").is_err());
}

#[test]
fn parse_template_code_rejects_multibyte_utf8_without_panicking() {
    for bad in ["şablonşablon", "üüüü", "🔥🔥🔥🔥", "aüüüüüü"] {
        assert!(
            parse_template_code(bad).is_err(),
            "expected error for: {bad:?}"
        );
    }
}
