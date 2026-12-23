mod common;

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use chrono::Utc;
use common::{open_memory_db, FakeClient};
use image::{ImageFormat, Rgba, RgbaImage};
use kekse_bot::bot::{
    ApplicationCommandData, AttachmentInfo, ChannelMessageInfo, CommandKind, CommandOption,
    CommandOptionType, CommandOptionValue, Component, InstallationContextType, Interaction,
    InteractionContextType, InteractionData, InteractionResponseType, InteractionType, Member,
    MessageComponentData, ResolvedUser, Router, User, EPHEMERAL_FLAG,
};
use kekse_bot::fun::gif::GifProvider;
use kekse_bot::fun::interactive::{
    register_interactive, ship_percent, InteractiveService, SHIP_UI_PREFIX,
};
use kekse_bot::fun::media::{
    register_media, validate_discord_media_url, ImageFetcher, MediaService, JAIL_UI_PREFIX,
};
use kekse_bot::store::FunRepo;

const GUILD_ID: &str = "100000000000000001";
const CH_ID: &str = "200000000000000001";
const BOT_ID: &str = "900000000000000001";
const ALICE_ID: &str = "300000000000000001";
const BOB_ID: &str = "300000000000000002";
const CHARLIE_ID: &str = "300000000000000003";

fn synthetic_png(r: u8, g: u8, b: u8) -> Vec<u8> {
    let mut img = RgbaImage::new(64, 64);
    for (x, y, px) in img.enumerate_pixels_mut() {
        let rr = r.wrapping_add((x % 32) as u8);
        let gg = g.wrapping_add((y % 32) as u8);
        *px = Rgba([rr, gg, b, 255]);
    }
    let mut out = Vec::new();
    img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
        .expect("encode synthetic png");
    out
}

struct FakeImageFetcher {
    png: Vec<u8>,
    calls: Mutex<Vec<String>>,
}

impl FakeImageFetcher {
    fn new() -> Self {
        Self {
            png: synthetic_png(90, 140, 220),
            calls: Mutex::new(Vec::new()),
        }
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

#[async_trait]
impl ImageFetcher for FakeImageFetcher {
    async fn fetch_image(&self, url: &str) -> Result<Vec<u8>, String> {
        self.calls.lock().unwrap().push(url.to_string());
        Ok(self.png.clone())
    }
}

struct FakeGifProvider;

#[async_trait]
impl GifProvider for FakeGifProvider {
    async fn fetch_gif(&self, category: &str) -> Result<String, String> {
        Ok(format!("https://media.example.test/{category}.gif"))
    }
}

struct Harness {
    router: Arc<Router>,
    client: Arc<FakeClient>,
    fetcher: Arc<FakeImageFetcher>,
}

fn setup() -> Harness {
    let fetcher = Arc::new(FakeImageFetcher::new());
    let media_svc = Arc::new(MediaService::new(fetcher.clone(), 0x5865F2));
    let db = open_memory_db();
    let fun_repo = Arc::new(FunRepo::new(db));
    let interactive_svc = Arc::new(
        InteractiveService::new(fun_repo, Arc::new(FakeGifProvider), 0x5865F2)
            .with_image_fetcher(fetcher.clone()),
    );

    let router = Arc::new(Router::new());
    register_media(&router, media_svc);
    register_interactive(&router, interactive_svc);

    let client = Arc::new(FakeClient::new(BOT_ID));
    Harness {
        router,
        client,
        fetcher,
    }
}

fn make_user(id: &str, name: &str) -> User {
    User {
        id: id.to_string(),
        username: name.to_ascii_lowercase(),
        global_name: name.to_string(),
        avatar_url: format!("https://cdn.discordapp.com/avatars/{id}/avatar.png"),
        bot: false,
        ..Default::default()
    }
}

fn make_resolved(id: &str, name: &str) -> ResolvedUser {
    ResolvedUser {
        id: id.to_string(),
        username: name.to_ascii_lowercase(),
        global_name: name.to_string(),
        avatar_url: format!("https://cdn.discordapp.com/avatars/{id}/avatar.png"),
        bot: false,
    }
}

fn make_cmd_ix(
    guild_id: &str,
    user_id: &str,
    cmd_name: &str,
    data: ApplicationCommandData,
) -> Interaction {
    let user = make_user(user_id, "Alice");
    let member = if guild_id.is_empty() {
        None
    } else {
        Some(Member {
            guild_id: guild_id.to_string(),
            user: Some(user.clone()),
            ..Default::default()
        })
    };
    let mut cmd_data = data;
    cmd_data.name = cmd_name.to_string();
    Interaction {
        id: format!("ix-{cmd_name}"),
        token: format!("tok-{cmd_name}"),
        kind: InteractionType::ApplicationCommand,
        guild_id: guild_id.to_string(),
        channel_id: CH_ID.to_string(),
        member,
        user: if guild_id.is_empty() {
            Some(user)
        } else {
            None
        },
        data: InteractionData::ApplicationCommand(cmd_data),
        ..Default::default()
    }
}

fn make_component_ix(guild_id: &str, user_id: &str, custom_id: &str) -> Interaction {
    let user = make_user(user_id, "Charlie");
    let member = if guild_id.is_empty() {
        None
    } else {
        Some(Member {
            guild_id: guild_id.to_string(),
            user: Some(user.clone()),
            ..Default::default()
        })
    };
    Interaction {
        id: "ix-comp".to_string(),
        token: "tok-comp".to_string(),
        kind: InteractionType::MessageComponent,
        guild_id: guild_id.to_string(),
        channel_id: CH_ID.to_string(),
        member,
        user: if guild_id.is_empty() {
            Some(user)
        } else {
            None
        },
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: custom_id.to_string(),
            component_type: 2,
            values: vec![],
        }),
        ..Default::default()
    }
}

fn buttons_of(data: &kekse_bot::bot::InteractionResponseData) -> Vec<(String, String, bool)> {
    let mut out = Vec::new();
    for row in &data.components {
        for comp in &row.components {
            if let Component::Button {
                custom_id,
                label,
                disabled,
                ..
            } = comp
            {
                assert!(
                    custom_id.len() <= 100,
                    "custom_id exceeded 100 chars: {custom_id}"
                );
                out.push((custom_id.clone(), label.clone(), *disabled));
            }
        }
    }
    out
}

fn assert_valid_png(bytes: &[u8]) {
    assert!(
        bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "expected PNG magic header"
    );
    let decoded = image::load_from_memory_with_format(bytes, ImageFormat::Png)
        .expect("output must decode as valid PNG");
    assert!(decoded.width() > 0 && decoded.height() > 0);
}

fn assert_valid_gif(bytes: &[u8]) {
    assert!(
        bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a"),
        "expected GIF magic header"
    );
}

#[test]
fn validate_discord_media_url_ssrf_matrix() {
    let allowed = [
        "https://cdn.discordapp.com/avatars/123/abc.png",
        "https://CDN.DISCORDAPP.COM/avatars/123/abc.png",
        "https://media.discordapp.net/attachments/1/2/img.webp",
        "https://images-ext-1.discordapp.net/external/xyz/img.jpg",
        "https://images-ext-2.discordapp.net/external/xyz/img.png",
        "https://cdn.discordapp.com:443/avatars/123/abc.png",
    ];
    for url in allowed {
        assert!(
            validate_discord_media_url(url).is_ok(),
            "expected allowed URL to pass: {url}"
        );
    }

    let rejected = [
        "http://cdn.discordapp.com/avatars/123/abc.png",
        "https://127.0.0.1/x.png",
        "https://evil.example.com/a.png",
        "https://cdn.discordapp.com.evil.com/a.png",
        "https://evil-cdn.discordapp.com/a.png",
        "https://user:pass@cdn.discordapp.com/a.png",
        "https://cdn.discordapp.com:8443/a.png",
        "ftp://cdn.discordapp.com/a.png",
        "https://[::1]/a.png",
        "not-a-url",
    ];
    for url in rejected {
        assert!(
            validate_discord_media_url(url).is_err(),
            "expected rejected URL to fail: {url}"
        );
    }
}

#[test]
fn all_media_commands_have_global_contexts_and_correct_kinds() {
    let h = setup();
    let cmds = h.router.commands();

    let slash_names = [
        "pet", "wanted", "jailpic", "quote", "trigger", "bonkify", "blur", "pixelate", "invert",
    ];
    for name in slash_names {
        let cmd = cmds
            .iter()
            .find(|c| c.name == name)
            .unwrap_or_else(|| panic!("missing command /{name}"));
        assert_eq!(
            cmd.kind,
            CommandKind::ChatInput,
            "/{name} must be ChatInput"
        );
        assert_eq!(
            cmd.contexts.as_deref(),
            Some(
                &[
                    InteractionContextType::Guild,
                    InteractionContextType::BotDm,
                    InteractionContextType::PrivateChannel,
                ][..]
            ),
            "/{name} missing all_contexts()"
        );
        assert_eq!(
            cmd.integration_types.as_deref(),
            Some(
                &[
                    InstallationContextType::Guild,
                    InstallationContextType::User
                ][..]
            ),
            "/{name} missing all_installations()"
        );
    }

    let quote_ctx = cmds
        .iter()
        .find(|c| c.name == "Quote Message")
        .expect("missing Quote Message context menu");
    assert_eq!(quote_ctx.kind, CommandKind::Message);
    assert_eq!(quote_ctx.description, "");
    assert_eq!(
        quote_ctx.contexts.as_deref(),
        Some(
            &[
                InteractionContextType::Guild,
                InteractionContextType::BotDm,
                InteractionContextType::PrivateChannel,
            ][..]
        )
    );
    assert_eq!(
        quote_ctx.integration_types.as_deref(),
        Some(
            &[
                InstallationContextType::Guild,
                InstallationContextType::User
            ][..]
        )
    );

    // Ensure jailpic options are present and /jail is NOT shadowed here
    assert!(cmds.iter().all(|c| c.name != "jail"));
    let bonk = cmds.iter().find(|c| c.name == "bonkify").unwrap();
    let target_opt = bonk.options.iter().find(|o| o.name == "target").unwrap();
    assert_eq!(target_opt.kind, CommandOptionType::User);
    assert!(target_opt.required);
}

#[tokio::test]
async fn all_media_commands_render_attachments_in_guild_and_group_dm() {
    let h = setup();

    for guild_id in [GUILD_ID, ""] {
        let mut resolved_users = HashMap::new();
        resolved_users.insert(BOB_ID.to_string(), make_resolved(BOB_ID, "Bob"));
        resolved_users.insert(ALICE_ID.to_string(), make_resolved(ALICE_ID, "Alice"));

        // /pet
        let start = h.client.complex_edits().len();
        h.router
            .handle_interaction(
                h.client.clone(),
                make_cmd_ix(
                    guild_id,
                    ALICE_ID,
                    "pet",
                    ApplicationCommandData {
                        options: vec![
                            CommandOption {
                                name: "user".to_string(),
                                value: CommandOptionValue::User(BOB_ID.to_string()),
                            },
                            CommandOption {
                                name: "fps".to_string(),
                                value: CommandOptionValue::Integer(18),
                            },
                        ],
                        resolved_users: resolved_users.clone(),
                        ..Default::default()
                    },
                ),
            )
            .await;
        let last_resp = h.client.responses().last().unwrap().resp.clone();
        assert_eq!(
            last_resp.kind,
            InteractionResponseType::DeferredChannelMessageWithSource
        );
        let edits = h.client.complex_edits();
        assert_eq!(edits.len(), start + 1, "/pet must edit deferred response");
        let (fname, bytes) = &edits.last().unwrap().data.files[0];
        assert_eq!(fname, "pet.gif");
        assert_valid_gif(bytes);
        assert_eq!(
            edits.last().unwrap().data.embeds[0]
                .image
                .as_ref()
                .map(|i| i.url.as_str()),
            Some("attachment://pet.gif")
        );

        // /wanted
        let start = h.client.complex_edits().len();
        h.router
            .handle_interaction(
                h.client.clone(),
                make_cmd_ix(
                    guild_id,
                    ALICE_ID,
                    "wanted",
                    ApplicationCommandData {
                        options: vec![
                            CommandOption {
                                name: "user".to_string(),
                                value: CommandOptionValue::User(BOB_ID.to_string()),
                            },
                            CommandOption {
                                name: "bounty".to_string(),
                                value: CommandOptionValue::String("$50,000".to_string()),
                            },
                            CommandOption {
                                name: "crime".to_string(),
                                value: CommandOptionValue::String("Stole all cookies".to_string()),
                            },
                        ],
                        resolved_users: resolved_users.clone(),
                        ..Default::default()
                    },
                ),
            )
            .await;
        let edits = h.client.complex_edits();
        assert_eq!(
            edits.len(),
            start + 1,
            "/wanted must edit deferred response"
        );
        let (fname, bytes) = &edits.last().unwrap().data.files[0];
        assert_eq!(fname, "wanted.png");
        assert_valid_png(bytes);

        // /jailpic + Pay Bail button
        let start = h.client.complex_edits().len();
        h.router
            .handle_interaction(
                h.client.clone(),
                make_cmd_ix(
                    guild_id,
                    ALICE_ID,
                    "jailpic",
                    ApplicationCommandData {
                        options: vec![CommandOption {
                            name: "user".to_string(),
                            value: CommandOptionValue::User(BOB_ID.to_string()),
                        }],
                        resolved_users: resolved_users.clone(),
                        ..Default::default()
                    },
                ),
            )
            .await;
        let edits = h.client.complex_edits();
        assert_eq!(
            edits.len(),
            start + 1,
            "/jailpic must edit deferred response"
        );
        let jail_data = edits.last().unwrap().data.clone();
        assert_eq!(jail_data.files[0].0, "jail.png");
        assert_valid_png(&jail_data.files[0].1);
        let jail_btns = buttons_of(&jail_data);
        assert_eq!(jail_btns.len(), 1);
        assert_eq!(jail_btns[0].1, "Pay Bail");
        assert!(!jail_btns[0].2);
        assert!(jail_btns[0].0.starts_with(JAIL_UI_PREFIX));

        // Click Pay Bail
        let bail_start = h.client.complex_edits().len();
        h.router
            .handle_interaction(
                h.client.clone(),
                make_component_ix(guild_id, CHARLIE_ID, &jail_btns[0].0),
            )
            .await;
        assert_eq!(
            h.client.responses().last().unwrap().resp.kind,
            InteractionResponseType::DeferredUpdateMessage,
            "Pay Bail must defer-update original message so button cannot be spammed"
        );
        let edits = h.client.complex_edits();
        assert_eq!(
            edits.len(),
            bail_start + 1,
            "Pay Bail must edit deferred response"
        );
        let released = &edits.last().unwrap().data;
        assert!(
            released.content.contains(&format!("<@{CHARLIE_ID}>")),
            "bail message must mention payer: {}",
            released.content
        );
        assert_eq!(released.files[0].0, "jail_released.png");
        assert_valid_png(&released.files[0].1);
        assert_eq!(
            released.embeds[0].image.as_ref().map(|i| i.url.as_str()),
            Some("attachment://jail_released.png")
        );
        let paid_btns = buttons_of(released);
        assert_eq!(paid_btns.len(), 1);
        assert_eq!(paid_btns[0].1, "Bail Paid");
        assert!(paid_btns[0].2, "Bail Paid button must be disabled");

        // /quote
        let start = h.client.complex_edits().len();
        h.router
            .handle_interaction(
                h.client.clone(),
                make_cmd_ix(
                    guild_id,
                    ALICE_ID,
                    "quote",
                    ApplicationCommandData {
                        options: vec![
                            CommandOption {
                                name: "text".to_string(),
                                value: CommandOptionValue::String("Cookies are life.".to_string()),
                            },
                            CommandOption {
                                name: "user".to_string(),
                                value: CommandOptionValue::User(BOB_ID.to_string()),
                            },
                        ],
                        resolved_users: resolved_users.clone(),
                        ..Default::default()
                    },
                ),
            )
            .await;
        let edits = h.client.complex_edits();
        assert_eq!(edits.len(), start + 1, "/quote must edit deferred response");
        assert_eq!(edits.last().unwrap().data.files[0].0, "quote.png");
        assert_valid_png(&edits.last().unwrap().data.files[0].1);

        // "Quote Message" context menu
        let start = h.client.complex_edits().len();
        let mut resolved_messages = HashMap::new();
        resolved_messages.insert(
            "msg-42".to_string(),
            ChannelMessageInfo {
                id: "msg-42".to_string(),
                channel_id: CH_ID.to_string(),
                author_id: BOB_ID.to_string(),
                author_username: "bob".to_string(),
                author_global_name: "Bob".to_string(),
                author_avatar_url: format!("https://cdn.discordapp.com/avatars/{BOB_ID}/a.png"),
                content: "Always bake with extra butter.".to_string(),
                timestamp: Utc::now(),
                ..Default::default()
            },
        );
        h.router
            .handle_interaction(
                h.client.clone(),
                make_cmd_ix(
                    guild_id,
                    ALICE_ID,
                    "Quote Message",
                    ApplicationCommandData {
                        target_id: Some("msg-42".to_string()),
                        resolved_messages,
                        ..Default::default()
                    },
                ),
            )
            .await;
        let edits = h.client.complex_edits();
        assert_eq!(
            edits.len(),
            start + 1,
            "Quote Message must edit deferred response"
        );
        assert_eq!(edits.last().unwrap().data.files[0].0, "quote.png");
        assert_valid_png(&edits.last().unwrap().data.files[0].1);

        // /trigger
        let start = h.client.complex_edits().len();
        h.router
            .handle_interaction(
                h.client.clone(),
                make_cmd_ix(
                    guild_id,
                    ALICE_ID,
                    "trigger",
                    ApplicationCommandData {
                        options: vec![],
                        resolved_users: resolved_users.clone(),
                        ..Default::default()
                    },
                ),
            )
            .await;
        let edits = h.client.complex_edits();
        assert_eq!(
            edits.len(),
            start + 1,
            "/trigger must edit deferred response"
        );
        assert_eq!(edits.last().unwrap().data.files[0].0, "triggered.gif");
        assert_valid_gif(&edits.last().unwrap().data.files[0].1);

        // /bonkify
        let start = h.client.complex_edits().len();
        h.router
            .handle_interaction(
                h.client.clone(),
                make_cmd_ix(
                    guild_id,
                    ALICE_ID,
                    "bonkify",
                    ApplicationCommandData {
                        options: vec![CommandOption {
                            name: "target".to_string(),
                            value: CommandOptionValue::User(BOB_ID.to_string()),
                        }],
                        resolved_users: resolved_users.clone(),
                        ..Default::default()
                    },
                ),
            )
            .await;
        let edits = h.client.complex_edits();
        assert_eq!(
            edits.len(),
            start + 1,
            "/bonkify must edit deferred response"
        );
        assert_eq!(edits.last().unwrap().data.files[0].0, "bonk.png");
        assert_valid_png(&edits.last().unwrap().data.files[0].1);

        // /blur
        let start = h.client.complex_edits().len();
        h.router
            .handle_interaction(
                h.client.clone(),
                make_cmd_ix(
                    guild_id,
                    ALICE_ID,
                    "blur",
                    ApplicationCommandData {
                        options: vec![CommandOption {
                            name: "strength".to_string(),
                            value: CommandOptionValue::Integer(6),
                        }],
                        ..Default::default()
                    },
                ),
            )
            .await;
        let edits = h.client.complex_edits();
        assert_eq!(edits.len(), start + 1, "/blur must edit deferred response");
        assert_eq!(edits.last().unwrap().data.files[0].0, "blur.png");
        assert_valid_png(&edits.last().unwrap().data.files[0].1);

        // /pixelate
        let start = h.client.complex_edits().len();
        h.router
            .handle_interaction(
                h.client.clone(),
                make_cmd_ix(
                    guild_id,
                    ALICE_ID,
                    "pixelate",
                    ApplicationCommandData {
                        options: vec![CommandOption {
                            name: "size".to_string(),
                            value: CommandOptionValue::Integer(10),
                        }],
                        ..Default::default()
                    },
                ),
            )
            .await;
        let edits = h.client.complex_edits();
        assert_eq!(
            edits.len(),
            start + 1,
            "/pixelate must edit deferred response"
        );
        assert_eq!(edits.last().unwrap().data.files[0].0, "pixelate.png");
        assert_valid_png(&edits.last().unwrap().data.files[0].1);

        // /invert
        let start = h.client.complex_edits().len();
        h.router
            .handle_interaction(
                h.client.clone(),
                make_cmd_ix(
                    guild_id,
                    ALICE_ID,
                    "invert",
                    ApplicationCommandData::default(),
                ),
            )
            .await;
        let edits = h.client.complex_edits();
        assert_eq!(
            edits.len(),
            start + 1,
            "/invert must edit deferred response"
        );
        assert_eq!(edits.last().unwrap().data.files[0].0, "invert.png");
        assert_valid_png(&edits.last().unwrap().data.files[0].1);
    }

    assert!(!h.fetcher.calls().is_empty());
}

#[tokio::test]
async fn non_image_attachment_is_rejected_cleanly() {
    let h = setup();
    let mut resolved_attachments = HashMap::new();
    resolved_attachments.insert(
        "att-1".to_string(),
        AttachmentInfo {
            id: "att-1".to_string(),
            filename: "secret.pdf".to_string(),
            url: "https://cdn.discordapp.com/attachments/1/2/secret.pdf".to_string(),
            content_type: Some("application/pdf".to_string()),
            size: 1024,
        },
    );

    h.router
        .handle_interaction(
            h.client.clone(),
            make_cmd_ix(
                "",
                ALICE_ID,
                "blur",
                ApplicationCommandData {
                    options: vec![CommandOption {
                        name: "image".to_string(),
                        value: CommandOptionValue::String("att-1".to_string()),
                    }],
                    resolved_attachments,
                    ..Default::default()
                },
            ),
        )
        .await;

    assert!(
        h.fetcher.calls().is_empty(),
        "must not fetch non-image attachment"
    );
    let resp = h.client.responses().last().unwrap().resp.clone();
    assert_eq!(resp.kind, InteractionResponseType::ChannelMessageWithSource);
    let data = resp.data.as_ref().unwrap();
    assert_ne!(data.flags & EPHEMERAL_FLAG, 0);
    assert!(data.content.to_ascii_lowercase().contains("image"));
}

#[tokio::test]
async fn ship_command_and_buttons_render_ship_card_png() {
    let h = setup();
    let mut resolved_users = HashMap::new();
    resolved_users.insert(BOB_ID.to_string(), make_resolved(BOB_ID, "Bob"));

    // /interactive ship in Group DM
    let start = h.client.complex_edits().len();
    h.router
        .handle_interaction(
            h.client.clone(),
            make_cmd_ix(
                "",
                ALICE_ID,
                "interactive",
                ApplicationCommandData {
                    options: vec![CommandOption {
                        name: "ship".to_string(),
                        value: CommandOptionValue::SubCommand(vec![CommandOption {
                            name: "user".to_string(),
                            value: CommandOptionValue::User(BOB_ID.to_string()),
                        }]),
                    }],
                    resolved_users,
                    ..Default::default()
                },
            ),
        )
        .await;

    let last_resp = h.client.responses().last().unwrap().resp.clone();
    assert_eq!(
        last_resp.kind,
        InteractionResponseType::DeferredChannelMessageWithSource
    );
    let edits = h.client.complex_edits();
    assert_eq!(edits.len(), start + 1);
    let ship_data = edits.last().unwrap().data.clone();
    assert_eq!(ship_data.files[0].0, "ship.png");
    assert_valid_png(&ship_data.files[0].1);
    assert_eq!(
        ship_data.embeds[0].image.as_ref().map(|i| i.url.as_str()),
        Some("attachment://ship.png")
    );
    let pct0 = ship_percent(BOB_ID, ALICE_ID, 0);
    assert!(ship_data.embeds[0]
        .description
        .contains(&format!("{pct0}%")));

    let btns = buttons_of(&ship_data);
    assert_eq!(
        btns.iter().map(|(_, l, _)| l.as_str()).collect::<Vec<_>>(),
        vec!["ImShip", "Retry"]
    );
    assert!(btns[0].0.starts_with(SHIP_UI_PREFIX));
    assert!(btns[1].0.starts_with(SHIP_UI_PREFIX));

    // ImShip button swaps users with salt 0
    let start = h.client.complex_edits().len();
    h.router
        .handle_interaction(h.client.clone(), make_component_ix("", BOB_ID, &btns[0].0))
        .await;
    let edits = h.client.complex_edits();
    assert_eq!(edits.len(), start + 1);
    let im_data = &edits.last().unwrap().data;
    assert_eq!(im_data.files[0].0, "ship.png");
    assert_valid_png(&im_data.files[0].1);
    assert!(im_data.embeds[0]
        .description
        .contains(&format!("<@{ALICE_ID}> x <@{BOB_ID}>")));

    // Retry button bumps salt (salt = 1)
    let start = h.client.complex_edits().len();
    h.router
        .handle_interaction(
            h.client.clone(),
            make_component_ix("", ALICE_ID, &btns[1].0),
        )
        .await;
    let edits = h.client.complex_edits();
    assert_eq!(edits.len(), start + 1);
    let retry_data = &edits.last().unwrap().data;
    assert_eq!(retry_data.files[0].0, "ship.png");
    assert_valid_png(&retry_data.files[0].1);
    let pct1 = ship_percent(BOB_ID, ALICE_ID, 1);
    assert!(retry_data.embeds[0]
        .description
        .contains(&format!("{pct1}%")));
    let retry_btns = buttons_of(retry_data);
    assert_ne!(
        retry_btns[1].0, btns[1].0,
        "next Retry button must bump salt"
    );
}

fn synthetic_animated_gif() -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut enc = gif::Encoder::new(&mut out, 32, 32, &[]).expect("init gif encoder");
        enc.set_repeat(gif::Repeat::Infinite).expect("set repeat");
        for color in [[255u8, 0, 0, 255], [0, 255, 0, 255]] {
            let mut rgba = Vec::with_capacity(32 * 32 * 4);
            for _ in 0..(32 * 32) {
                rgba.extend_from_slice(&color);
            }
            let mut frame = gif::Frame::from_rgba_speed(32, 32, &mut rgba, 10);
            frame.delay = 10;
            enc.write_frame(&frame).expect("write gif frame");
        }
    }
    out
}

fn setup_with_bytes(bytes: Vec<u8>) -> Harness {
    let fetcher = Arc::new(FakeImageFetcher {
        png: bytes,
        calls: Mutex::new(Vec::new()),
    });
    let media_svc = Arc::new(MediaService::new(fetcher.clone(), 0x5865F2));
    let db = open_memory_db();
    let fun_repo = Arc::new(FunRepo::new(db));
    let interactive_svc = Arc::new(
        InteractiveService::new(fun_repo, Arc::new(FakeGifProvider), 0x5865F2)
            .with_image_fetcher(fetcher.clone()),
    );
    let router = Arc::new(Router::new());
    register_media(&router, media_svc);
    register_interactive(&router, interactive_svc);
    let client = Arc::new(FakeClient::new(BOT_ID));
    Harness {
        router,
        client,
        fetcher,
    }
}

#[tokio::test]
async fn animated_gif_avatars_return_gif_attachments_and_embed_urls() {
    let h = setup_with_bytes(synthetic_animated_gif());
    let mut resolved_users = HashMap::new();
    resolved_users.insert(BOB_ID.to_string(), make_resolved(BOB_ID, "Bob"));
    resolved_users.insert(ALICE_ID.to_string(), make_resolved(ALICE_ID, "Alice"));

    let cases: Vec<(&str, &str, ApplicationCommandData)> = vec![
        (
            "bonkify",
            "bonk.gif",
            ApplicationCommandData {
                options: vec![CommandOption {
                    name: "target".to_string(),
                    value: CommandOptionValue::User(BOB_ID.to_string()),
                }],
                resolved_users: resolved_users.clone(),
                ..Default::default()
            },
        ),
        ("invert", "invert.gif", ApplicationCommandData::default()),
        ("blur", "blur.gif", ApplicationCommandData::default()),
        (
            "pixelate",
            "pixelate.gif",
            ApplicationCommandData::default(),
        ),
        ("wanted", "wanted.gif", ApplicationCommandData::default()),
        ("jailpic", "jail.gif", ApplicationCommandData::default()),
        (
            "quote",
            "quote.gif",
            ApplicationCommandData {
                options: vec![CommandOption {
                    name: "text".to_string(),
                    value: CommandOptionValue::String("Animated!".to_string()),
                }],
                ..Default::default()
            },
        ),
        ("pet", "pet.gif", ApplicationCommandData::default()),
        (
            "trigger",
            "triggered.gif",
            ApplicationCommandData::default(),
        ),
    ];

    for (cmd, expected_file, data) in cases {
        let start = h.client.complex_edits().len();
        h.router
            .handle_interaction(h.client.clone(), make_cmd_ix(GUILD_ID, ALICE_ID, cmd, data))
            .await;
        let edits = h.client.complex_edits();
        assert_eq!(edits.len(), start + 1, "/{cmd} must edit deferred response");
        let last = &edits.last().unwrap().data;
        assert_eq!(
            last.files[0].0, expected_file,
            "/{cmd} should output {expected_file}"
        );
        assert_valid_gif(&last.files[0].1);
        assert_eq!(
            last.embeds[0].image.as_ref().map(|i| i.url.as_str()),
            Some(format!("attachment://{expected_file}")).as_deref(),
            "/{cmd} embed url must match {expected_file}"
        );
    }

    // /interactive ship should also output ship.gif
    let start = h.client.complex_edits().len();
    h.router
        .handle_interaction(
            h.client.clone(),
            make_cmd_ix(
                GUILD_ID,
                ALICE_ID,
                "interactive",
                ApplicationCommandData {
                    options: vec![CommandOption {
                        name: "ship".to_string(),
                        value: CommandOptionValue::SubCommand(vec![CommandOption {
                            name: "user".to_string(),
                            value: CommandOptionValue::User(BOB_ID.to_string()),
                        }]),
                    }],
                    resolved_users,
                    ..Default::default()
                },
            ),
        )
        .await;
    let edits = h.client.complex_edits();
    assert_eq!(edits.len(), start + 1);
    let ship_data = &edits.last().unwrap().data;
    assert_eq!(ship_data.files[0].0, "ship.gif");
    assert_valid_gif(&ship_data.files[0].1);
    assert_eq!(
        ship_data.embeds[0].image.as_ref().map(|i| i.url.as_str()),
        Some("attachment://ship.gif")
    );
}
