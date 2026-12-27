mod common;

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use common::{open_memory_db, FakeClient};
use kekse_bot::bot::{
    ApplicationCommandData, CommandOption, CommandOptionType, CommandOptionValue, Component,
    InstallationContextType, Interaction, InteractionContextType, InteractionData,
    InteractionResponse, InteractionResponseType, InteractionType, Member, MessageComponentData,
    ResolvedUser, Router, User, EPHEMERAL_FLAG,
};
use kekse_bot::fun::gif::{
    endpoints_for_category, parse_nekos_best_response, parse_otakugifs_response, validate_gif_url,
    GifEndpoint, GifProvider, MAX_GIF_URL_LEN,
};
use kekse_bot::fun::interactive::{
    register_interactive, ship_percent, InteractiveService, ADOPT_UI_PREFIX, REACT_UI_PREFIX,
    SHIP_UI_PREFIX,
};
use kekse_bot::store::FunRepo;

const GUILD_ID: &str = "100000000000000001";
const CH_ID: &str = "200000000000000001";
const BOT_ID: &str = "900000000000000001";
const ALICE_ID: &str = "300000000000000001";
const BOB_ID: &str = "300000000000000002";
const CHARLIE_ID: &str = "300000000000000003";

const ALL_17_REACTIONS: &[&str] = &[
    "hug", "kiss", "slap", "bonk", "pat", "cuddle", "poke", "bite", "highfive", "punch", "kick",
    "wave", "stare", "yeet", "cry", "dance", "bully",
];

const OPTIONAL_USER_REACTIONS: &[&str] = &["wave", "cry", "dance"];

const SECONDARY_CATEGORIES: &[&str] = &[
    "blush",
    "revenge",
    "hurt",
    "dodge",
    "stare_back",
    "comfort",
    "join_dance",
    "counter_bully",
];

struct FakeGifProvider {
    calls: Mutex<Vec<String>>,
    fail: bool,
}

impl FakeGifProvider {
    fn new() -> Self {
        Self {
            calls: Mutex::new(Vec::new()),
            fail: false,
        }
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

#[async_trait]
impl GifProvider for FakeGifProvider {
    async fn fetch_gif(&self, category: &str) -> Result<String, String> {
        self.calls.lock().unwrap().push(category.to_string());
        if self.fail {
            return Err("fake gif failure".to_string());
        }
        Ok(format!("https://media.example.test/gif/{category}.gif"))
    }
}

struct Harness {
    router: Arc<Router>,
    client: Arc<FakeClient>,
    fun_repo: Arc<FunRepo>,
    gif: Arc<FakeGifProvider>,
}

fn setup() -> Harness {
    let db = open_memory_db();
    let fun_repo = Arc::new(FunRepo::new(db));
    let gif = Arc::new(FakeGifProvider::new());
    let svc = Arc::new(InteractiveService::new(
        fun_repo.clone(),
        gif.clone(),
        0x5865F2,
    ));
    let router = Arc::new(Router::new());
    register_interactive(&router, svc);
    let client = Arc::new(FakeClient::new(BOT_ID));
    Harness {
        router,
        client,
        fun_repo,
        gif,
    }
}

fn make_user(id: &str, name: &str, bot: bool) -> User {
    User {
        id: id.to_string(),
        username: name.to_string(),
        global_name: name.to_string(),
        avatar_url: format!("https://cdn.discordapp.com/avatars/{id}/a.png"),
        bot,
        ..Default::default()
    }
}

fn make_resolved(id: &str, name: &str, bot: bool) -> ResolvedUser {
    ResolvedUser {
        id: id.to_string(),
        username: name.to_string(),
        global_name: name.to_string(),
        avatar_url: format!("https://cdn.discordapp.com/avatars/{id}/a.png"),
        bot,
    }
}

fn guild_subcmd(
    actor_id: &str,
    sub: &str,
    sub_opts: Vec<CommandOption>,
    resolved_users: HashMap<String, ResolvedUser>,
) -> Interaction {
    Interaction {
        id: "ix-1".to_string(),
        token: "tok".to_string(),
        kind: InteractionType::ApplicationCommand,
        guild_id: GUILD_ID.to_string(),
        channel_id: CH_ID.to_string(),
        member: Some(Member {
            guild_id: GUILD_ID.to_string(),
            user: Some(make_user(actor_id, "Alice", false)),
            ..Default::default()
        }),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: "interactive".to_string(),
            options: vec![CommandOption {
                name: sub.to_string(),
                value: CommandOptionValue::SubCommand(sub_opts),
            }],
            resolved_users,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn dm_subcmd(
    actor_id: &str,
    sub: &str,
    sub_opts: Vec<CommandOption>,
    resolved_users: HashMap<String, ResolvedUser>,
) -> Interaction {
    Interaction {
        id: "ix-dm".to_string(),
        token: "tok".to_string(),
        kind: InteractionType::ApplicationCommand,
        guild_id: String::new(),
        channel_id: "dm-channel-1".to_string(),
        member: None,
        user: Some(make_user(actor_id, "Alice", false)),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: "interactive".to_string(),
            options: vec![CommandOption {
                name: sub.to_string(),
                value: CommandOptionValue::SubCommand(sub_opts),
            }],
            resolved_users,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn component_ix(user_id: &str, guild_id: &str, custom_id: &str) -> Interaction {
    let user = make_user(user_id, "Clicker", false);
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
        id: "ix-btn".to_string(),
        token: "tok".to_string(),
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

fn last_response(client: &FakeClient) -> InteractionResponse {
    client
        .responses()
        .last()
        .map(|r| r.resp.clone())
        .expect("expected at least one interaction response")
}

fn buttons_of(resp: &InteractionResponse) -> Vec<(String, String, bool)> {
    let mut out = Vec::new();
    let Some(data) = &resp.data else {
        return out;
    };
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
                    "custom_id exceeded 100 chars: {custom_id} ({})",
                    custom_id.len()
                );
                out.push((custom_id.clone(), label.clone(), *disabled));
            }
        }
    }
    out
}

fn expected_buttons_for(reaction: &str) -> Vec<&'static str> {
    match reaction {
        "hug" => vec!["ImHug"],
        "kiss" => vec!["ImKiss", "Blush"],
        "slap" => vec!["ImSlap", "Revenge"],
        "bonk" => vec!["ImBonk"],
        "pat" => vec!["ImPat"],
        "cuddle" => vec!["ImCuddle"],
        "poke" => vec!["ImPoke"],
        "bite" => vec!["ImBite", "Ouch!"],
        "highfive" => vec!["ImHighfive"],
        "punch" => vec!["ImPunch", "Dodge"],
        "kick" => vec!["ImKick"],
        "wave" => vec!["ImWave"],
        "stare" => vec!["ImStare", "What?!"],
        "yeet" => vec!["ImYeet"],
        "cry" => vec!["Comfort (Hug)"],
        "dance" => vec!["Join"],
        "bully" => vec!["Fight Back"],
        other => panic!("unexpected reaction {other}"),
    }
}

#[test]
fn gif_url_validation_and_parsers() {
    assert!(validate_gif_url("https://nekos.best/api/v2/hug/abc.gif").is_ok());
    assert!(validate_gif_url("http://nekos.best/api/v2/hug/abc.gif").is_err());
    assert!(validate_gif_url("https://").is_err());
    assert!(validate_gif_url("https://?foo=bar").is_err());
    assert!(validate_gif_url("https://#frag").is_err());
    assert!(validate_gif_url("https://user@host/a.gif").is_err());
    assert!(validate_gif_url("https://cdn.example.com:8443/a.gif").is_err());
    assert!(validate_gif_url("https://cdn.example.com:443/a.gif").is_ok());
    assert!(validate_gif_url("https://example.com/a b.gif").is_err());
    assert!(validate_gif_url("https://example.com/a\nb.gif").is_err());
    assert!(validate_gif_url("https://example.com/a\x00.gif").is_err());

    let max_ok = format!("https://example.com/{}", "a".repeat(MAX_GIF_URL_LEN - 20));
    assert_eq!(max_ok.len(), MAX_GIF_URL_LEN);
    assert!(validate_gif_url(&max_ok).is_ok());
    let too_long = format!("{max_ok}x");
    assert!(validate_gif_url(&too_long).is_err());

    let nekos_json = br#"{"results":[{"url":"https://nekos.best/api/v2/hug/123.gif"}]}"#;
    assert_eq!(
        parse_nekos_best_response(nekos_json).unwrap(),
        "https://nekos.best/api/v2/hug/123.gif"
    );
    assert!(parse_nekos_best_response(br#"{"results":[]}"#).is_err());
    assert!(
        parse_nekos_best_response(br#"{"results":[{"url":"http://bad.test/a.gif"}]}"#).is_err()
    );

    let otaku_json = br#"{"url":"https://cdn.otakugifs.xyz/gifs/hug/123.gif"}"#;
    assert_eq!(
        parse_otakugifs_response(otaku_json).unwrap(),
        "https://cdn.otakugifs.xyz/gifs/hug/123.gif"
    );
    assert!(parse_otakugifs_response(br#"{}"#).is_err());
    assert!(parse_otakugifs_response(br#"{"url":"https://bad url.test/a.gif"}"#).is_err());

    assert!(endpoints_for_category("bonk").contains(&GifEndpoint::NekosBest("bonk")));
    for &cat in ALL_17_REACTIONS.iter().chain(SECONDARY_CATEGORIES.iter()) {
        assert!(
            !endpoints_for_category(cat).is_empty(),
            "missing live endpoints for category {cat}"
        );
    }
}

#[tokio::test]
async fn reaction_succeeds_without_image_when_gif_provider_fails() {
    let db = open_memory_db();
    let fun_repo = Arc::new(FunRepo::new(db));
    let gif = Arc::new(FakeGifProvider {
        calls: Mutex::new(Vec::new()),
        fail: true,
    });
    let svc = Arc::new(InteractiveService::new(fun_repo, gif.clone(), 0x5865F2));
    let router = Arc::new(Router::new());
    register_interactive(&router, svc);
    let client = Arc::new(FakeClient::new(BOT_ID));

    let mut resolved = HashMap::new();
    resolved.insert(BOB_ID.to_string(), make_resolved(BOB_ID, "Bob", false));
    let ix = guild_subcmd(
        ALICE_ID,
        "hug",
        vec![CommandOption {
            name: "user".to_string(),
            value: CommandOptionValue::User(BOB_ID.to_string()),
        }],
        resolved,
    );
    router.handle_interaction(client.clone(), ix).await;

    let resp = last_response(&client);
    assert_eq!(
        resp.kind,
        InteractionResponseType::DeferredChannelMessageWithSource
    );
    let data = client
        .state
        .lock()
        .unwrap()
        .complex_edits
        .last()
        .unwrap()
        .data
        .clone();
    assert_eq!(data.flags & EPHEMERAL_FLAG, 0);
    assert_eq!(data.embeds.len(), 1);
    assert!(data.embeds[0].image.is_none());
    assert!(data.embeds[0].description.contains(&format!("<@{BOB_ID}>")));
    assert_eq!(
        buttons_of(&InteractionResponse {
            kind: InteractionResponseType::ChannelMessageWithSource,
            data: Some(data),
        })
        .into_iter()
        .map(|(_, l, _)| l)
        .collect::<Vec<_>>(),
        vec!["ImHug"]
    );
    assert_eq!(gif.calls(), vec!["hug"]);
}

#[test]
fn command_def_has_all_19_subcommands_and_global_contexts() {
    let h = setup();
    let cmds = h.router.commands();
    let cmd = cmds
        .iter()
        .find(|c| c.name == "interactive")
        .expect("interactive command registered");

    assert_eq!(
        cmd.contexts.as_deref(),
        Some(
            &[
                InteractionContextType::Guild,
                InteractionContextType::BotDm,
                InteractionContextType::PrivateChannel,
            ][..]
        )
    );
    assert_eq!(
        cmd.integration_types.as_deref(),
        Some(
            &[
                InstallationContextType::Guild,
                InstallationContextType::User
            ][..]
        )
    );

    assert_eq!(cmd.options.len(), 19, "expected exactly 19 subcommands");

    let mut expected: Vec<&str> = ALL_17_REACTIONS.to_vec();
    expected.push("ship");
    expected.push("adopt");
    for name in expected {
        let opt = cmd
            .options
            .iter()
            .find(|o| o.name == name)
            .unwrap_or_else(|| panic!("missing subcommand {name}"));
        assert_eq!(opt.kind, CommandOptionType::SubCommand);

        let user_opt = opt
            .options
            .iter()
            .find(|o| o.name == "user")
            .unwrap_or_else(|| panic!("missing user option on {name}"));
        assert_eq!(user_opt.kind, CommandOptionType::User);

        let should_be_required = !OPTIONAL_USER_REACTIONS.contains(&name);
        assert_eq!(
            user_opt.required, should_be_required,
            "unexpected required flag for {name}.user"
        );

        if name == "ship" {
            let user2 = opt
                .options
                .iter()
                .find(|o| o.name == "user2")
                .expect("ship must have user2");
            assert_eq!(user2.kind, CommandOptionType::User);
            assert!(!user2.required);
        }
    }
}

#[tokio::test]
async fn all_17_reactions_work_in_guild_and_group_dm_with_exact_buttons() {
    let h = setup();

    for &reaction in ALL_17_REACTIONS {
        let mut resolved = HashMap::new();
        resolved.insert(BOB_ID.to_string(), make_resolved(BOB_ID, "Bob", false));

        let opts = if OPTIONAL_USER_REACTIONS.contains(&reaction) {
            vec![]
        } else {
            vec![CommandOption {
                name: "user".to_string(),
                value: CommandOptionValue::User(BOB_ID.to_string()),
            }]
        };

        // Guild call
        let g_ix = guild_subcmd(ALICE_ID, reaction, opts.clone(), resolved.clone());
        h.router.handle_interaction(h.client.clone(), g_ix).await;
        let g_resp = last_response(&h.client);
        assert_eq!(
            g_resp.kind,
            InteractionResponseType::DeferredChannelMessageWithSource
        );
        let g_data = h
            .client
            .state
            .lock()
            .unwrap()
            .complex_edits
            .last()
            .unwrap()
            .data
            .clone();
        assert_eq!(g_data.flags & EPHEMERAL_FLAG, 0);
        assert_eq!(g_data.embeds.len(), 1);
        assert_eq!(
            g_data.embeds[0].image.as_ref().map(|i| i.url.as_str()),
            Some(format!("https://media.example.test/gif/{reaction}.gif").as_str()),
            "guild image missing for {reaction}"
        );
        let g_labels: Vec<String> = buttons_of(&InteractionResponse {
            kind: InteractionResponseType::ChannelMessageWithSource,
            data: Some(g_data),
        })
        .into_iter()
        .map(|(cid, lbl, dis)| {
            assert!(cid.starts_with(REACT_UI_PREFIX));
            assert!(!dis);
            lbl
        })
        .collect();
        assert_eq!(
            g_labels,
            expected_buttons_for(reaction),
            "guild button labels mismatch for {reaction}"
        );

        // Group DM call (guild_id = "", member = None)
        let d_ix = dm_subcmd(ALICE_ID, reaction, opts, resolved);
        h.router.handle_interaction(h.client.clone(), d_ix).await;
        let d_resp = last_response(&h.client);
        assert_eq!(
            d_resp.kind,
            InteractionResponseType::DeferredChannelMessageWithSource
        );
        let d_data = h
            .client
            .state
            .lock()
            .unwrap()
            .complex_edits
            .last()
            .unwrap()
            .data
            .clone();
        assert_eq!(d_data.flags & EPHEMERAL_FLAG, 0);
        assert!(d_data.embeds[0].image.is_some());
        let d_labels: Vec<String> = buttons_of(&InteractionResponse {
            kind: InteractionResponseType::ChannelMessageWithSource,
            data: Some(d_data),
        })
        .into_iter()
        .map(|(_, lbl, _)| lbl)
        .collect();
        assert_eq!(
            d_labels,
            expected_buttons_for(reaction),
            "dm button labels mismatch for {reaction}"
        );
    }
}

#[tokio::test]
async fn interaction_counter_increments_with_ordinals() {
    let h = setup();
    let mut resolved = HashMap::new();
    resolved.insert(BOB_ID.to_string(), make_resolved(BOB_ID, "Bob", false));
    let opts = vec![CommandOption {
        name: "user".to_string(),
        value: CommandOptionValue::User(BOB_ID.to_string()),
    }];

    for expected in ["1st", "2nd", "3rd"] {
        let ix = guild_subcmd(ALICE_ID, "hug", opts.clone(), resolved.clone());
        h.router.handle_interaction(h.client.clone(), ix).await;
        let edit_data = h
            .client
            .state
            .lock()
            .unwrap()
            .complex_edits
            .last()
            .unwrap()
            .data
            .clone();
        let desc = &edit_data.embeds[0].description;
        assert!(
            desc.contains(expected),
            "expected ordinal {expected} in description: {desc}"
        );
        assert!(desc.contains(&format!("<@{BOB_ID}>")));
    }
}

#[tokio::test]
async fn reaction_button_authorization_and_actions() {
    let h = setup();
    let mut resolved = HashMap::new();
    resolved.insert(BOB_ID.to_string(), make_resolved(BOB_ID, "Bob", false));

    // Targeted reaction: kiss
    let kiss_ix = guild_subcmd(
        ALICE_ID,
        "kiss",
        vec![CommandOption {
            name: "user".to_string(),
            value: CommandOptionValue::User(BOB_ID.to_string()),
        }],
        resolved.clone(),
    );
    h.router.handle_interaction(h.client.clone(), kiss_ix).await;
    let kiss_data = h
        .client
        .state
        .lock()
        .unwrap()
        .complex_edits
        .last()
        .unwrap()
        .data
        .clone();
    let kiss_btns = buttons_of(&InteractionResponse {
        kind: InteractionResponseType::ChannelMessageWithSource,
        data: Some(kiss_data),
    });
    let im_kiss_id = kiss_btns[0].0.clone();
    let blush_id = kiss_btns[1].0.clone();

    // Charlie (non-target) rejected ephemerally
    h.router
        .handle_interaction(
            h.client.clone(),
            component_ix(CHARLIE_ID, GUILD_ID, &im_kiss_id),
        )
        .await;
    let rej = last_response(&h.client);
    assert_ne!(rej.data.as_ref().unwrap().flags & EPHEMERAL_FLAG, 0);

    // Bob (target) clicks Blush in Group DM context -> public response with blush gif
    h.router
        .handle_interaction(h.client.clone(), component_ix(BOB_ID, "", &blush_id))
        .await;
    let blush_resp = last_response(&h.client);
    assert_eq!(
        blush_resp.kind,
        InteractionResponseType::DeferredChannelMessageWithSource
    );
    let blush_data = h
        .client
        .state
        .lock()
        .unwrap()
        .complex_edits
        .last()
        .unwrap()
        .data
        .clone();
    assert_eq!(blush_data.flags & EPHEMERAL_FLAG, 0);
    assert!(blush_data.embeds[0]
        .image
        .as_ref()
        .unwrap()
        .url
        .contains("blush"));

    // Bob clicks ImKiss -> public response with kiss gif
    h.router
        .handle_interaction(
            h.client.clone(),
            component_ix(BOB_ID, GUILD_ID, &im_kiss_id),
        )
        .await;
    let back_resp = last_response(&h.client);
    assert_eq!(
        back_resp.kind,
        InteractionResponseType::DeferredChannelMessageWithSource
    );
    let back_data = h
        .client
        .state
        .lock()
        .unwrap()
        .complex_edits
        .last()
        .unwrap()
        .data
        .clone();
    assert_eq!(back_data.flags & EPHEMERAL_FLAG, 0);
    assert!(back_data.embeds[0]
        .image
        .as_ref()
        .unwrap()
        .url
        .contains("kiss"));

    // Slap -> Revenge
    let slap_ix = guild_subcmd(
        ALICE_ID,
        "slap",
        vec![CommandOption {
            name: "user".to_string(),
            value: CommandOptionValue::User(BOB_ID.to_string()),
        }],
        resolved,
    );
    h.router.handle_interaction(h.client.clone(), slap_ix).await;
    let slap_data = h
        .client
        .state
        .lock()
        .unwrap()
        .complex_edits
        .last()
        .unwrap()
        .data
        .clone();
    let slap_btns = buttons_of(&InteractionResponse {
        kind: InteractionResponseType::ChannelMessageWithSource,
        data: Some(slap_data),
    });
    let revenge_id = slap_btns[1].0.clone();
    h.router
        .handle_interaction(
            h.client.clone(),
            component_ix(BOB_ID, GUILD_ID, &revenge_id),
        )
        .await;
    let rev_data = h
        .client
        .state
        .lock()
        .unwrap()
        .complex_edits
        .last()
        .unwrap()
        .data
        .clone();
    assert_eq!(rev_data.flags & EPHEMERAL_FLAG, 0);
    assert!(rev_data.embeds[0]
        .image
        .as_ref()
        .unwrap()
        .url
        .contains("revenge"));

    // Open reaction: cry -> sender rejected, anyone else succeeds
    let cry_ix = dm_subcmd(ALICE_ID, "cry", vec![], HashMap::new());
    h.router.handle_interaction(h.client.clone(), cry_ix).await;
    let cry_data = h
        .client
        .state
        .lock()
        .unwrap()
        .complex_edits
        .last()
        .unwrap()
        .data
        .clone();
    let cry_btn_id = buttons_of(&InteractionResponse {
        kind: InteractionResponseType::ChannelMessageWithSource,
        data: Some(cry_data),
    })[0]
        .0
        .clone();

    h.router
        .handle_interaction(h.client.clone(), component_ix(ALICE_ID, "", &cry_btn_id))
        .await;
    assert_ne!(
        last_response(&h.client).data.as_ref().unwrap().flags & EPHEMERAL_FLAG,
        0
    );

    h.router
        .handle_interaction(h.client.clone(), component_ix(CHARLIE_ID, "", &cry_btn_id))
        .await;
    let comfort_data = h
        .client
        .state
        .lock()
        .unwrap()
        .complex_edits
        .last()
        .unwrap()
        .data
        .clone();
    assert_eq!(comfort_data.flags & EPHEMERAL_FLAG, 0);
    assert!(comfort_data.embeds[0]
        .image
        .as_ref()
        .unwrap()
        .url
        .contains("comfort"));

    // Open reaction: dance -> sender rejected, anyone else succeeds
    let dance_ix = dm_subcmd(ALICE_ID, "dance", vec![], HashMap::new());
    h.router
        .handle_interaction(h.client.clone(), dance_ix)
        .await;
    let dance_data = h
        .client
        .state
        .lock()
        .unwrap()
        .complex_edits
        .last()
        .unwrap()
        .data
        .clone();
    let dance_btn_id = buttons_of(&InteractionResponse {
        kind: InteractionResponseType::ChannelMessageWithSource,
        data: Some(dance_data),
    })[0]
        .0
        .clone();

    h.router
        .handle_interaction(h.client.clone(), component_ix(ALICE_ID, "", &dance_btn_id))
        .await;
    assert_ne!(
        last_response(&h.client).data.as_ref().unwrap().flags & EPHEMERAL_FLAG,
        0
    );

    h.router
        .handle_interaction(h.client.clone(), component_ix(BOB_ID, "", &dance_btn_id))
        .await;
    let join_data = h
        .client
        .state
        .lock()
        .unwrap()
        .complex_edits
        .last()
        .unwrap()
        .data
        .clone();
    assert_eq!(join_data.flags & EPHEMERAL_FLAG, 0);
    assert!(join_data.embeds[0]
        .image
        .as_ref()
        .unwrap()
        .url
        .contains("join_dance"));

    assert!(!h.gif.calls().is_empty());
}

#[tokio::test]
async fn adopt_rejects_self_and_bot_and_handles_accept_decline_counter() {
    let h = setup();

    // Self-adoption rejected
    let mut self_res = HashMap::new();
    self_res.insert(
        ALICE_ID.to_string(),
        make_resolved(ALICE_ID, "Alice", false),
    );
    h.router
        .handle_interaction(
            h.client.clone(),
            guild_subcmd(
                ALICE_ID,
                "adopt",
                vec![CommandOption {
                    name: "user".to_string(),
                    value: CommandOptionValue::User(ALICE_ID.to_string()),
                }],
                self_res,
            ),
        )
        .await;
    assert_ne!(
        last_response(&h.client).data.as_ref().unwrap().flags & EPHEMERAL_FLAG,
        0
    );

    // Bot-adoption rejected
    let mut bot_res = HashMap::new();
    bot_res.insert(BOT_ID.to_string(), make_resolved(BOT_ID, "Kekse", true));
    h.router
        .handle_interaction(
            h.client.clone(),
            guild_subcmd(
                ALICE_ID,
                "adopt",
                vec![CommandOption {
                    name: "user".to_string(),
                    value: CommandOptionValue::User(BOT_ID.to_string()),
                }],
                bot_res,
            ),
        )
        .await;
    assert_ne!(
        last_response(&h.client).data.as_ref().unwrap().flags & EPHEMERAL_FLAG,
        0
    );

    // Valid adopt proposal: Alice -> Bob
    let mut bob_res = HashMap::new();
    bob_res.insert(BOB_ID.to_string(), make_resolved(BOB_ID, "Bob", false));
    h.router
        .handle_interaction(
            h.client.clone(),
            dm_subcmd(
                ALICE_ID,
                "adopt",
                vec![CommandOption {
                    name: "user".to_string(),
                    value: CommandOptionValue::User(BOB_ID.to_string()),
                }],
                bob_res,
            ),
        )
        .await;
    let prop_resp = last_response(&h.client);
    assert_eq!(prop_resp.data.as_ref().unwrap().flags & EPHEMERAL_FLAG, 0);
    assert_eq!(
        prop_resp.data.as_ref().unwrap().embeds[0].color,
        Some(0xF5B731)
    );
    let btns = buttons_of(&prop_resp);
    assert_eq!(
        btns.iter().map(|(_, l, _)| l.as_str()).collect::<Vec<_>>(),
        vec!["Accept", "Decline", "Counter-offer"]
    );
    let accept_id = btns[0].0.clone();
    let decline_id = btns[1].0.clone();
    let counter_id = btns[2].0.clone();
    assert!(accept_id.starts_with(ADOPT_UI_PREFIX));

    // Non-target rejected ephemerally
    h.router
        .handle_interaction(h.client.clone(), component_ix(CHARLIE_ID, "", &accept_id))
        .await;
    assert_ne!(
        last_response(&h.client).data.as_ref().unwrap().flags & EPHEMERAL_FLAG,
        0
    );

    // Decline updates message, disables buttons, does NOT persist
    h.router
        .handle_interaction(h.client.clone(), component_ix(BOB_ID, "", &decline_id))
        .await;
    let dec_resp = last_response(&h.client);
    assert_eq!(dec_resp.kind, InteractionResponseType::UpdateMessage);
    assert!(buttons_of(&dec_resp).iter().all(|(_, _, d)| *d));
    assert!(h
        .fun_repo
        .get_family(ALICE_ID)
        .await
        .unwrap()
        .children
        .is_empty());

    // Counter-offer swaps roles (Bob -> Alice) with Accept/Decline buttons
    h.router
        .handle_interaction(h.client.clone(), component_ix(BOB_ID, "", &counter_id))
        .await;
    let ctr_resp = last_response(&h.client);
    assert_eq!(
        ctr_resp.kind,
        InteractionResponseType::ChannelMessageWithSource
    );
    let ctr_btns = buttons_of(&ctr_resp);
    assert_eq!(
        ctr_btns
            .iter()
            .map(|(_, l, _)| l.as_str())
            .collect::<Vec<_>>(),
        vec!["Accept", "Decline"]
    );
    // Alice accepts counter-offer -> Bob becomes Alice's parent!
    let ctr_accept = ctr_btns[0].0.clone();
    h.router
        .handle_interaction(h.client.clone(), component_ix(ALICE_ID, "", &ctr_accept))
        .await;
    let acc_resp = last_response(&h.client);
    assert_eq!(acc_resp.kind, InteractionResponseType::UpdateMessage);
    assert!(buttons_of(&acc_resp).iter().all(|(_, _, d)| *d));

    let alice_fam = h.fun_repo.get_family(ALICE_ID).await.unwrap();
    assert_eq!(alice_fam.parents.len(), 1);
    assert_eq!(alice_fam.parents[0].0, BOB_ID);

    // Original Alice -> Bob accept now fails gracefully (reverse adoption forbidden)
    h.router
        .handle_interaction(h.client.clone(), component_ix(BOB_ID, "", &accept_id))
        .await;
    let err_resp = last_response(&h.client);
    assert_eq!(err_resp.kind, InteractionResponseType::UpdateMessage);
    assert!(buttons_of(&err_resp).iter().all(|(_, _, d)| *d));
}

#[tokio::test]
async fn ship_command_is_deterministic_and_attaches_buttons() {
    assert_eq!(
        ship_percent(ALICE_ID, BOB_ID, 0),
        ship_percent(BOB_ID, ALICE_ID, 0)
    );
    assert!(ship_percent(ALICE_ID, BOB_ID, 0) <= 100);
    assert_ne!(
        ship_percent(ALICE_ID, BOB_ID, 0),
        ship_percent(ALICE_ID, BOB_ID, 1)
    );

    let h = setup();
    let mut resolved = HashMap::new();
    resolved.insert(BOB_ID.to_string(), make_resolved(BOB_ID, "Bob", false));
    h.router
        .handle_interaction(
            h.client.clone(),
            dm_subcmd(
                ALICE_ID,
                "ship",
                vec![CommandOption {
                    name: "user".to_string(),
                    value: CommandOptionValue::User(BOB_ID.to_string()),
                }],
                resolved,
            ),
        )
        .await;
    let resp = last_response(&h.client);
    assert_eq!(resp.kind, InteractionResponseType::ChannelMessageWithSource);
    let data = resp.data.as_ref().unwrap();
    assert_eq!(data.embeds[0].color, Some(0xFF5C8A));
    let expected_pct = format!("{}%", ship_percent(ALICE_ID, BOB_ID, 0));
    assert!(data.embeds[0].description.contains(&expected_pct));

    let btns = buttons_of(&resp);
    assert_eq!(
        btns.iter().map(|(_, l, _)| l.as_str()).collect::<Vec<_>>(),
        vec!["ImShip", "Retry"]
    );
    assert!(btns[0].0.starts_with(SHIP_UI_PREFIX));
    assert!(btns[1].0.starts_with(SHIP_UI_PREFIX));
    assert_ne!(btns[0].0, btns[1].0);
}
