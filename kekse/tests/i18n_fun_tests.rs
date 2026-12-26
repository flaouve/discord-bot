mod common;

use std::collections::HashMap;
use std::sync::Arc;

use async_trait::async_trait;
use common::{open_memory_db, FakeClient};
use image::{ImageFormat, Rgba, RgbaImage};
use kekse_bot::bot::router::Router;
use kekse_bot::bot::types::{
    ApplicationCommandData, AttachmentInfo, ChannelMessageInfo, CommandOption, CommandOptionValue,
    Component, Interaction, InteractionData, InteractionType, Member, MessageComponentData,
    ModalInputValue, ModalSubmitData, Permissions, ResolvedUser, User, EPHEMERAL_FLAG,
};
use kekse_bot::fun::confess::{
    register_confess, ConfessService, CONFESS_MODAL_PREFIX, CONFESS_MOD_PREFIX, CONFESS_PUB_PREFIX,
};
use kekse_bot::fun::gif::GifProvider;
use kekse_bot::fun::interactive::{
    register_interactive, InteractiveService, ADOPT_UI_PREFIX, REACT_UI_PREFIX,
};
use kekse_bot::fun::media::{register_media, ImageFetcher, MediaService, JAIL_UI_PREFIX};
use kekse_bot::fun::social::{register_social, SocialService, MARRY_UI_PREFIX};
use kekse_bot::store::{ConfessionSettings, FunRepo};
use std::io::Cursor;

const GUILD_ID: &str = "100000000000000001";
const CH_ID: &str = "200000000000000001";
const MOD_CH_ID: &str = "200000000000000002";
const BOT_ID: &str = "900000000000000001";
const ALICE_ID: &str = "300000000000000001";
const BOB_ID: &str = "300000000000000002";
const CHARLIE_ID: &str = "300000000000000003";

struct FakeGifProvider;

#[async_trait]
impl GifProvider for FakeGifProvider {
    async fn fetch_gif(&self, category: &str) -> Result<String, String> {
        Ok(format!("https://media.example.test/gif/{category}.gif"))
    }
}

fn setup_all() -> (Arc<Router>, Arc<FunRepo>, Arc<FakeClient>) {
    let db = open_memory_db();
    let repo = Arc::new(FunRepo::new(db));
    let router = Arc::new(Router::new());
    let interactive = Arc::new(InteractiveService::new(
        repo.clone(),
        Arc::new(FakeGifProvider),
        0x5865F2,
    ));
    register_interactive(&router, interactive);
    let social = Arc::new(SocialService::new(repo.clone(), 0x5865F2));
    register_social(&router, social);
    let confess = Arc::new(ConfessService::new(repo.clone(), 0x7B61FF));
    register_confess(&router, confess);
    let client = Arc::new(FakeClient::new(BOT_ID));
    {
        let mut st = client.state.lock().unwrap();
        st.channel_guilds
            .insert(CH_ID.to_string(), Ok(GUILD_ID.to_string()));
        st.channel_guilds
            .insert(MOD_CH_ID.to_string(), Ok(GUILD_ID.to_string()));
    }
    (router, repo, client)
}

fn make_user(id: &str, name: &str) -> User {
    User {
        id: id.to_string(),
        username: name.to_string(),
        global_name: name.to_string(),
        avatar_url: format!("https://cdn.example/{id}.png"),
        bot: false,
        ..Default::default()
    }
}

fn make_resolved(id: &str, name: &str) -> ResolvedUser {
    ResolvedUser {
        id: id.to_string(),
        username: name.to_string(),
        global_name: name.to_string(),
        avatar_url: format!("https://cdn.example/{id}.png"),
        bot: false,
    }
}

fn guild_cmd(
    locale: &str,
    user_id: &str,
    name: &str,
    perms: u64,
    options: Vec<CommandOption>,
    resolved_users: HashMap<String, ResolvedUser>,
) -> Interaction {
    Interaction {
        id: "int-1".to_string(),
        token: "tok-1".to_string(),
        locale: locale.to_string(),
        kind: InteractionType::ApplicationCommand,
        guild_id: GUILD_ID.to_string(),
        channel_id: CH_ID.to_string(),
        member: Some(Member {
            guild_id: GUILD_ID.to_string(),
            permissions: perms,
            user: Some(make_user(user_id, "Alice")),
            ..Default::default()
        }),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: name.to_string(),
            options,
            resolved_users,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn dm_cmd(
    locale: &str,
    user_id: &str,
    name: &str,
    options: Vec<CommandOption>,
    resolved_users: HashMap<String, ResolvedUser>,
) -> Interaction {
    Interaction {
        id: "int-dm".to_string(),
        token: "tok-dm".to_string(),
        locale: locale.to_string(),
        kind: InteractionType::ApplicationCommand,
        guild_id: String::new(),
        channel_id: "dm-1".to_string(),
        user: Some(make_user(user_id, "Alice")),
        data: InteractionData::ApplicationCommand(ApplicationCommandData {
            name: name.to_string(),
            options,
            resolved_users,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn guild_btn(locale: &str, user_id: &str, perms: u64, custom_id: &str) -> Interaction {
    Interaction {
        id: "int-btn".to_string(),
        token: "tok-btn".to_string(),
        locale: locale.to_string(),
        kind: InteractionType::MessageComponent,
        guild_id: GUILD_ID.to_string(),
        channel_id: CH_ID.to_string(),
        member: Some(Member {
            guild_id: GUILD_ID.to_string(),
            permissions: perms,
            user: Some(make_user(user_id, "Bob")),
            ..Default::default()
        }),
        data: InteractionData::MessageComponent(MessageComponentData {
            custom_id: custom_id.to_string(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn guild_modal(locale: &str, user_id: &str, custom_id: &str, key: &str, val: &str) -> Interaction {
    Interaction {
        id: "int-mod".to_string(),
        token: "tok-mod".to_string(),
        locale: locale.to_string(),
        kind: InteractionType::ModalSubmit,
        guild_id: GUILD_ID.to_string(),
        channel_id: CH_ID.to_string(),
        member: Some(Member {
            guild_id: GUILD_ID.to_string(),
            user: Some(make_user(user_id, "Alice")),
            ..Default::default()
        }),
        data: InteractionData::ModalSubmit(ModalSubmitData {
            custom_id: custom_id.to_string(),
            components: vec![vec![ModalInputValue {
                custom_id: key.to_string(),
                value: val.to_string(),
            }]],
        }),
        ..Default::default()
    }
}

fn sub_user_opt(sub: &str, target_id: &str) -> Vec<CommandOption> {
    vec![CommandOption {
        name: sub.to_string(),
        value: CommandOptionValue::SubCommand(vec![CommandOption {
            name: "user".to_string(),
            value: CommandOptionValue::User(target_id.to_string()),
        }]),
    }]
}

fn sub_opt(sub: &str) -> Vec<CommandOption> {
    vec![CommandOption {
        name: sub.to_string(),
        value: CommandOptionValue::SubCommand(vec![]),
    }]
}

fn last_response_data(client: &FakeClient) -> kekse_bot::bot::types::InteractionResponseData {
    let edited = client.complex_edits();
    if let Some(d) = edited.last() {
        return d.data.clone();
    }
    client
        .responses()
        .last()
        .and_then(|r| r.resp.data.clone())
        .expect("expected interaction response data")
}

fn button_labels(data: &kekse_bot::bot::types::InteractionResponseData) -> Vec<String> {
    data.components
        .iter()
        .flat_map(|row| row.components.iter())
        .filter_map(|c| match c {
            Component::Button { label, .. } => Some(label.clone()),
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn interactive_hug_and_ship_localized_en_tr_de() {
    let mut resolved = HashMap::new();
    resolved.insert(BOB_ID.to_string(), make_resolved(BOB_ID, "Bob"));

    // EN (fallback with empty locale)
    let (router, _, client) = setup_all();
    router
        .handle_interaction(
            client.clone(),
            guild_cmd("", ALICE_ID, "interactive", 0, sub_user_opt("hug", BOB_ID), resolved.clone()),
        )
        .await;
    let en_data = last_response_data(&client);
    assert_eq!(en_data.embeds[0].title, "Hug");
    assert!(en_data.embeds[0].description.contains("You hugged"));

    // TR
    let (router, _, client) = setup_all();
    router
        .handle_interaction(
            client.clone(),
            guild_cmd("tr", ALICE_ID, "interactive", 0, sub_user_opt("hug", BOB_ID), resolved.clone()),
        )
        .await;
    let tr_data = last_response_data(&client);
    assert_eq!(tr_data.embeds[0].title, "Sarılma");
    assert!(tr_data.embeds[0].description.contains("sarıldın"));
    assert!(button_labels(&tr_data).iter().any(|l| l == "Ben de Sarıl"));

    // DE-AT
    let (router, _, client) = setup_all();
    router
        .handle_interaction(
            client.clone(),
            guild_cmd("de-AT", ALICE_ID, "interactive", 0, sub_user_opt("hug", BOB_ID), resolved.clone()),
        )
        .await;
    let de_data = last_response_data(&client);
    assert_eq!(de_data.embeds[0].title, "Umarmung");
    assert!(de_data.embeds[0].description.contains("umarmt"));
    assert!(button_labels(&de_data).iter().any(|l| l == "Zurück umarmen"));

    // Cross-locale button error: Charlie clicks Bob's hug button with tr locale
    let (router, _, client) = setup_all();
    let cid = format!("{REACT_UI_PREFIX}hug:{ALICE_ID}:{BOB_ID}");
    router
        .handle_interaction(client.clone(), guild_btn("tr", CHARLIE_ID, 0, &cid))
        .await;
    let err_data = last_response_data(&client);
    assert_eq!(err_data.flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);
    assert!(err_data.content.contains("Yalnızca"));

    // Ship TR & DE-AT
    let (router, _, client) = setup_all();
    router
        .handle_interaction(
            client.clone(),
            guild_cmd("tr", ALICE_ID, "interactive", 0, sub_user_opt("ship", BOB_ID), resolved.clone()),
        )
        .await;
    let tr_ship = last_response_data(&client);
    assert_eq!(tr_ship.embeds[0].title, "Eşleşme Uyumu");
    assert!(button_labels(&tr_ship).contains(&"Tekrar Dene".to_string()));

    let (router, _, client) = setup_all();
    router
        .handle_interaction(
            client.clone(),
            guild_cmd("de-AT", ALICE_ID, "interactive", 0, sub_user_opt("ship", BOB_ID), resolved),
        )
        .await;
    let de_ship = last_response_data(&client);
    assert_eq!(de_ship.embeds[0].title, "Ship-Kompatibilität");
    assert!(button_labels(&de_ship).contains(&"Nochmal".to_string()));
}

#[tokio::test]
async fn interactive_adopt_and_wave_localized() {
    let mut resolved = HashMap::new();
    resolved.insert(BOB_ID.to_string(), make_resolved(BOB_ID, "Bob"));

    // Wave solo TR
    let (router, _, client) = setup_all();
    router
        .handle_interaction(
            client.clone(),
            guild_cmd("tr", ALICE_ID, "interactive", 0, sub_opt("wave"), HashMap::new()),
        )
        .await;
    let tr_wave = last_response_data(&client);
    assert!(tr_wave.embeds[0].description.contains("el sallıyor"));

    // Adopt offer DE-AT
    let (router, _, client) = setup_all();
    router
        .handle_interaction(
            client.clone(),
            guild_cmd("de-AT", ALICE_ID, "interactive", 0, sub_user_opt("adopt", BOB_ID), resolved),
        )
        .await;
    let de_adopt = last_response_data(&client);
    assert_eq!(de_adopt.embeds[0].title, "Adoptionsangebot");
    assert!(button_labels(&de_adopt).contains(&"Annehmen".to_string()));
    assert!(button_labels(&de_adopt).contains(&"Ablehnen".to_string()));
    assert!(button_labels(&de_adopt).contains(&"Gegenangebot".to_string()));

    // Self-adopt error TR
    let (router, _, client) = setup_all();
    router
        .handle_interaction(
            client.clone(),
            guild_cmd("tr", ALICE_ID, "interactive", 0, sub_user_opt("adopt", ALICE_ID), HashMap::new()),
        )
        .await;
    let tr_err = last_response_data(&client);
    assert_eq!(tr_err.flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);
    assert!(tr_err.content.contains("Kendini evlat edinemezsin"));

    // Cross-locale button accept: TR user accepts DE-AT user's offer
    let (router, _, client) = setup_all();
    let cid = format!("{ADOPT_UI_PREFIX}accept:{ALICE_ID}:{BOB_ID}");
    router
        .handle_interaction(client.clone(), guild_btn("tr", BOB_ID, 0, &cid))
        .await;
    let tr_acc = last_response_data(&client);
    assert_eq!(tr_acc.embeds[0].title, "Evlat Edinme Kabul Edildi");
}

#[tokio::test]
async fn social_profile_and_vibe_localized_en_tr_de() {
    // Profile EN
    let (router, _, client) = setup_all();
    router
        .handle_interaction(client.clone(), dm_cmd("", ALICE_ID, "profile", vec![], HashMap::new()))
        .await;
    let en_prof = last_response_data(&client);
    assert_eq!(en_prof.embeds[0].title, "Alice's Profile");
    assert!(en_prof.embeds[0].fields.iter().any(|f| f.name == "Interactions"));
    assert!(en_prof.embeds[0].fields.iter().any(|f| f.name == "Marriage" && f.value == "Currently single"));

    // Profile TR
    let (router, _, client) = setup_all();
    router
        .handle_interaction(client.clone(), dm_cmd("tr", ALICE_ID, "profile", vec![], HashMap::new()))
        .await;
    let tr_prof = last_response_data(&client);
    assert_eq!(tr_prof.embeds[0].title, "Alice Profili");
    assert!(tr_prof.embeds[0].fields.iter().any(|f| f.name == "Etkileşimler"));
    assert!(tr_prof.embeds[0].fields.iter().any(|f| f.name == "Evlilik" && f.value == "Şu anda bekâr"));

    // Profile DE-AT
    let (router, _, client) = setup_all();
    router
        .handle_interaction(client.clone(), dm_cmd("de-AT", ALICE_ID, "profile", vec![], HashMap::new()))
        .await;
    let de_prof = last_response_data(&client);
    assert_eq!(de_prof.embeds[0].title, "Profil von Alice");
    assert!(de_prof.embeds[0].fields.iter().any(|f| f.name == "Interaktionen"));
    assert!(de_prof.embeds[0].fields.iter().any(|f| f.name == "Ehe" && f.value == "Derzeit ledig"));

    // Vibe TR
    let (router, _, client) = setup_all();
    router
        .handle_interaction(client.clone(), dm_cmd("tr", ALICE_ID, "vibe", vec![], HashMap::new()))
        .await;
    let tr_vibe = last_response_data(&client);
    assert!(tr_vibe.embeds[0].title.contains("Günlük Enerji"));
    assert!(tr_vibe.embeds[0].fields.iter().any(|f| f.name == "Aura Rengi"));
    assert!(tr_vibe.embeds[0].fields.iter().any(|f| f.name == "Tarih (UTC)"));

    // Vibe DE-AT
    let (router, _, client) = setup_all();
    router
        .handle_interaction(client.clone(), dm_cmd("de-AT", ALICE_ID, "vibe", vec![], HashMap::new()))
        .await;
    let de_vibe = last_response_data(&client);
    assert!(de_vibe.embeds[0].title.contains("Tages-Vibe"));
    assert!(de_vibe.embeds[0].fields.iter().any(|f| f.name == "Aurafarbe"));
    assert!(de_vibe.embeds[0].fields.iter().any(|f| f.name == "Datum (UTC)"));
}

#[tokio::test]
async fn social_marriage_localized_en_tr_de() {
    let (router, repo, client) = setup_all();
    let mut resolved = HashMap::new();
    resolved.insert(BOB_ID.to_string(), make_resolved(BOB_ID, "Bob"));

    // Proposal in TR
    router
        .handle_interaction(
            client.clone(),
            dm_cmd("tr", ALICE_ID, "marriage", sub_user_opt("propose", BOB_ID), resolved),
        )
        .await;
    let prop_data = last_response_data(&client);
    assert_eq!(prop_data.embeds[0].title, "Evlilik Teklifi");
    assert!(button_labels(&prop_data).contains(&"Kabul Et".to_string()));
    assert!(button_labels(&prop_data).contains(&"Reddet".to_string()));

    let prop_id: i64 = match &prop_data.components[0].components[0] {
        Component::Button { custom_id, .. } => custom_id
            .strip_prefix(&format!("{MARRY_UI_PREFIX}acc:"))
            .unwrap()
            .parse()
            .unwrap(),
        _ => panic!("expected button"),
    };

    // Bob clicks Accept in de-AT -> German response!
    let mut btn = guild_btn("de-AT", BOB_ID, 0, &format!("{MARRY_UI_PREFIX}acc:{prop_id}"));
    btn.guild_id = String::new();
    router.handle_interaction(client.clone(), btn).await;
    let acc_data = last_response_data(&client);
    assert_eq!(acc_data.embeds[0].title, "Frisch verheiratet!");
    assert!(button_labels(&acc_data).contains(&"Annehmen".to_string()));

    // Status in TR
    router
        .handle_interaction(client.clone(), dm_cmd("tr", ALICE_ID, "marriage", sub_opt("status"), HashMap::new()))
        .await;
    let status_tr = last_response_data(&client);
    assert_eq!(status_tr.embeds[0].title, "Evlilik Durumu");
    assert!(status_tr.embeds[0].fields.iter().any(|f| f.name == "Yüzük"));
    assert!(status_tr.embeds[0].fields.iter().any(|f| f.name == "Birlikte Geçen Süre"));

    // Divorce confirm in DE-AT
    router
        .handle_interaction(client.clone(), dm_cmd("de-AT", ALICE_ID, "marriage", sub_opt("divorce"), HashMap::new()))
        .await;
    let div_de = last_response_data(&client);
    assert_eq!(div_de.embeds[0].title, "Scheidung bestätigen");
    assert!(button_labels(&div_de).contains(&"Scheidung bestätigen".to_string()));
    assert!(button_labels(&div_de).contains(&"Scheidung abbrechen".to_string()));

    // Not married error after divorce in TR
    repo.divorce(ALICE_ID).await.unwrap();
    router
        .handle_interaction(client.clone(), dm_cmd("tr", ALICE_ID, "marriage", sub_opt("divorce"), HashMap::new()))
        .await;
    let nm_tr = last_response_data(&client);
    assert!(nm_tr.content.contains("evli değilsin"));
}

#[tokio::test]
async fn confess_and_config_localized_en_tr_de() {
    // /confess modal EN
    let (router, repo, client) = setup_all();
    router
        .handle_interaction(client.clone(), guild_cmd("", ALICE_ID, "confess", 0, vec![], HashMap::new()))
        .await;
    let en_modal = last_response_data(&client);
    assert_eq!(en_modal.title, "Anonymous Confession");
    assert!(en_modal.title.chars().count() <= 45);

    // /confess modal TR
    router
        .handle_interaction(client.clone(), guild_cmd("tr", ALICE_ID, "confess", 0, vec![], HashMap::new()))
        .await;
    let tr_modal = last_response_data(&client);
    assert_eq!(tr_modal.title, "Anonim İtiraf");
    assert!(tr_modal.title.chars().count() <= 45);

    // /confess modal DE-AT
    router
        .handle_interaction(client.clone(), guild_cmd("de-AT", ALICE_ID, "confess", 0, vec![], HashMap::new()))
        .await;
    let de_modal = last_response_data(&client);
    assert_eq!(de_modal.title, "Anonymes Geständnis");
    assert!(de_modal.title.chars().count() <= 45);

    // /confess DM error TR
    router
        .handle_interaction(client.clone(), dm_cmd("tr", ALICE_ID, "confess", vec![], HashMap::new()))
        .await;
    let dm_tr = last_response_data(&client);
    assert_eq!(dm_tr.flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);
    assert!(dm_tr.content.contains("sunucu"));

    // /confess-config permission error DE-AT
    router
        .handle_interaction(
            client.clone(),
            guild_cmd(
                "de-AT",
                ALICE_ID,
                "confess-config",
                0,
                vec![CommandOption {
                    name: "channel".to_string(),
                    value: CommandOptionValue::Channel(CH_ID.to_string()),
                }],
                HashMap::new(),
            ),
        )
        .await;
    let perm_de = last_response_data(&client);
    assert!(perm_de.content.contains("Berechtigung"));

    // /confess-config success TR
    router
        .handle_interaction(
            client.clone(),
            guild_cmd(
                "tr",
                ALICE_ID,
                "confess-config",
                Permissions::MANAGE_GUILD,
                vec![CommandOption {
                    name: "channel".to_string(),
                    value: CommandOptionValue::Channel(CH_ID.to_string()),
                }],
                HashMap::new(),
            ),
        )
        .await;
    let cfg_tr = last_response_data(&client);
    assert_eq!(cfg_tr.embeds[0].title, "İtiraflar Yapılandırıldı");
    assert!(cfg_tr.embeds[0].fields.iter().any(|f| f.name == "Genel Kanal"));
    assert!(cfg_tr.embeds[0].fields.iter().any(|f| f.name == "Onay Kanalı" && f.value == "Ayarlanmadı"));

    // Modal submit too short in DE-AT
    router
        .handle_interaction(
            client.clone(),
            guild_modal("de-AT", ALICE_ID, &format!("{CONFESS_MODAL_PREFIX}submit"), "content", "hi"),
        )
        .await;
    let short_de = last_response_data(&client);
    assert!(short_de.content.contains("mindestens 3 Zeichen"));

    // Approval flow: TR submit -> DE-AT mod clicks Approve
    repo.upsert_confession_settings(ConfessionSettings {
        guild_id: GUILD_ID.to_string(),
        channel_id: CH_ID.to_string(),
        approval_channel_id: MOD_CH_ID.to_string(),
        require_approval: true,
        allow_replies: true,
        next_number: 1,
    })
    .await
    .unwrap();
    router
        .handle_interaction(
            client.clone(),
            guild_modal(
                "tr",
                ALICE_ID,
                &format!("{CONFESS_MODAL_PREFIX}submit"),
                "content",
                "Bu gizli bir itiraftır.",
            ),
        )
        .await;
    let sub_tr = last_response_data(&client);
    assert!(sub_tr.content.contains("incelenmek üzere gönderildi"));

    let mod_msgs: Vec<_> = client
        .complex_messages()
        .into_iter()
        .filter(|m| m.channel_id == MOD_CH_ID)
        .collect();
    assert_eq!(mod_msgs.len(), 1);
    assert_eq!(mod_msgs[0].data.embeds[0].title, "İtiraf #1 — Moderasyon Sırası");

    let app_cid = format!("{CONFESS_MOD_PREFIX}app:1");
    router
        .handle_interaction(
            client.clone(),
            guild_btn("de-AT", BOB_ID, Permissions::MODERATE_MEMBERS, &app_cid),
        )
        .await;
    let mod_upd = last_response_data(&client);
    assert!(mod_upd.embeds[0].fields[0].value.contains("Genehmigt von"));

    let pub_cid = format!("{CONFESS_PUB_PREFIX}rep:1");
    router
        .handle_interaction(client.clone(), guild_btn("tr", CHARLIE_ID, 0, &pub_cid))
        .await;
    let rep_modal = last_response_data(&client);
    assert_eq!(rep_modal.title, "İtiraf #1 için Yanıt");
    assert!(rep_modal.title.chars().count() <= 45);
}

struct FakeImageFetcher {
    png: Vec<u8>,
}

impl FakeImageFetcher {
    fn new() -> Self {
        let mut img = RgbaImage::new(32, 32);
        for (x, y, px) in img.enumerate_pixels_mut() {
            *px = Rgba([(x * 8) as u8, (y * 8) as u8, 200, 255]);
        }
        let mut out = Vec::new();
        img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .expect("encode png");
        Self { png: out }
    }
}

#[async_trait]
impl ImageFetcher for FakeImageFetcher {
    async fn fetch_image(&self, _url: &str) -> Result<Vec<u8>, String> {
        Ok(self.png.clone())
    }
}

fn setup_media() -> (Arc<Router>, Arc<FakeClient>) {
    let router = Arc::new(Router::new());
    let media = Arc::new(MediaService::new(Arc::new(FakeImageFetcher::new()), 0x5865F2));
    register_media(&router, media);
    let client = Arc::new(FakeClient::new(BOT_ID));
    (router, client)
}

fn media_cmd(locale: &str, name: &str, data: ApplicationCommandData) -> Interaction {
    let mut cmd_data = data;
    cmd_data.name = name.to_string();
    Interaction {
        id: format!("int-media-{name}"),
        token: format!("tok-media-{name}"),
        locale: locale.to_string(),
        kind: InteractionType::ApplicationCommand,
        guild_id: GUILD_ID.to_string(),
        channel_id: CH_ID.to_string(),
        member: Some(Member {
            guild_id: GUILD_ID.to_string(),
            user: Some(make_user(ALICE_ID, "Alice")),
            ..Default::default()
        }),
        data: InteractionData::ApplicationCommand(cmd_data),
        ..Default::default()
    }
}

#[tokio::test]
async fn media_validation_errors_localized_en_tr_de_ch() {
    let (router, client) = setup_media();

    // /quote missing text
    router
        .handle_interaction(
            client.clone(),
            media_cmd("", "quote", ApplicationCommandData::default()),
        )
        .await;
    let en_quote_err = last_response_data(&client);
    assert_eq!(en_quote_err.flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);
    assert_eq!(en_quote_err.content, "Please provide quote text.");

    router
        .handle_interaction(
            client.clone(),
            media_cmd("tr", "quote", ApplicationCommandData::default()),
        )
        .await;
    let tr_quote_err = last_response_data(&client);
    assert_eq!(tr_quote_err.flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);
    assert!(tr_quote_err.content.contains("alıntı metni"));

    router
        .handle_interaction(
            client.clone(),
            media_cmd("de-CH", "quote", ApplicationCommandData::default()),
        )
        .await;
    let de_quote_err = last_response_data(&client);
    assert_eq!(de_quote_err.flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);
    assert!(de_quote_err.content.contains("Zitattext"));

    // /bonkify missing target user
    router
        .handle_interaction(
            client.clone(),
            media_cmd("tr", "bonkify", ApplicationCommandData::default()),
        )
        .await;
    let tr_bonk_err = last_response_data(&client);
    assert_eq!(tr_bonk_err.flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);
    assert!(tr_bonk_err.content.contains("hedef kullanıcı"));

    router
        .handle_interaction(
            client.clone(),
            media_cmd("de-CH", "bonkify", ApplicationCommandData::default()),
        )
        .await;
    let de_bonk_err = last_response_data(&client);
    assert_eq!(de_bonk_err.flags & EPHEMERAL_FLAG, EPHEMERAL_FLAG);
    assert!(de_bonk_err.content.contains("Zielbenutzer"));

    // /pet non-image attachment
    let mut bad_att = HashMap::new();
    bad_att.insert(
        "att-1".to_string(),
        AttachmentInfo {
            id: "att-1".to_string(),
            url: "https://cdn.discordapp.com/attachments/1/2/file.txt".to_string(),
            content_type: Some("text/plain".to_string()),
            ..Default::default()
        },
    );
    let bad_att_data = ApplicationCommandData {
        options: vec![CommandOption {
            name: "image".to_string(),
            value: CommandOptionValue::String("att-1".to_string()),
        }],
        resolved_attachments: bad_att,
        ..Default::default()
    };
    router
        .handle_interaction(client.clone(), media_cmd("tr", "pet", bad_att_data.clone()))
        .await;
    assert!(last_response_data(&client).content.contains("görsel"));

    router
        .handle_interaction(client.clone(), media_cmd("de-CH", "pet", bad_att_data))
        .await;
    assert!(last_response_data(&client).content.contains("Bild"));

    // Invalid bail button
    router
        .handle_interaction(
            client.clone(),
            guild_btn("tr", BOB_ID, 0, &format!("{JAIL_UI_PREFIX}invalid")),
        )
        .await;
    assert!(last_response_data(&client).content.contains("Geçersiz"));

    router
        .handle_interaction(
            client.clone(),
            guild_btn("de-CH", BOB_ID, 0, &format!("{JAIL_UI_PREFIX}invalid")),
        )
        .await;
    assert!(last_response_data(&client).content.contains("Ungültige"));
}

#[tokio::test]
async fn media_embeds_jail_button_and_quote_context_localized() {
    let (router, client) = setup_media();

    // /wanted titles
    router
        .handle_interaction(
            client.clone(),
            media_cmd("", "wanted", ApplicationCommandData::default()),
        )
        .await;
    assert_eq!(last_response_data(&client).embeds[0].title, "WANTED");

    router
        .handle_interaction(
            client.clone(),
            media_cmd("tr", "wanted", ApplicationCommandData::default()),
        )
        .await;
    assert_eq!(last_response_data(&client).embeds[0].title, "ARANIYOR");

    router
        .handle_interaction(
            client.clone(),
            media_cmd("de-CH", "wanted", ApplicationCommandData::default()),
        )
        .await;
    assert_eq!(last_response_data(&client).embeds[0].title, "GESUCHT");

    // /jailpic title + button in TR
    router
        .handle_interaction(
            client.clone(),
            media_cmd("tr", "jailpic", ApplicationCommandData::default()),
        )
        .await;
    let tr_jail = last_response_data(&client);
    assert_eq!(tr_jail.embeds[0].title, "Parmaklıklar Ardında");
    assert_eq!(button_labels(&tr_jail), vec!["Kefalet Öde"]);

    // Cross-locale bail button click in de-CH
    let bail_cid = format!("{JAIL_UI_PREFIX}bail:{ALICE_ID}:{ALICE_ID}");
    router
        .handle_interaction(client.clone(), guild_btn("de-CH", BOB_ID, 0, &bail_cid))
        .await;
    let de_paid = last_response_data(&client);
    assert_eq!(de_paid.embeds[0].title, "Kaution bezahlt!");
    assert_eq!(button_labels(&de_paid), vec!["Kaution bezahlt"]);
    assert!(de_paid.content.contains("Kaution bezahlt von"));

    // /blur, /pixelate, /invert in TR and de-CH
    router
        .handle_interaction(
            client.clone(),
            media_cmd("tr", "blur", ApplicationCommandData::default()),
        )
        .await;
    assert_eq!(last_response_data(&client).embeds[0].title, "Bulanıklık");

    router
        .handle_interaction(
            client.clone(),
            media_cmd("de-CH", "pixelate", ApplicationCommandData::default()),
        )
        .await;
    assert_eq!(last_response_data(&client).embeds[0].title, "Verpixeln");

    router
        .handle_interaction(
            client.clone(),
            media_cmd("tr", "invert", ApplicationCommandData::default()),
        )
        .await;
    assert_eq!(last_response_data(&client).embeds[0].title, "Ters Çevir");

    // "Quote Message" context menu: missing message error
    router
        .handle_interaction(
            client.clone(),
            media_cmd("tr", "Quote Message", ApplicationCommandData::default()),
        )
        .await;
    assert!(client
        .responses()
        .last()
        .unwrap()
        .resp
        .data
        .as_ref()
        .unwrap()
        .content
        .contains("Hedef mesaj"));

    router
        .handle_interaction(
            client.clone(),
            media_cmd("de-CH", "Quote Message", ApplicationCommandData::default()),
        )
        .await;
    assert!(client
        .responses()
        .last()
        .unwrap()
        .resp
        .data
        .as_ref()
        .unwrap()
        .content
        .contains("Zielnachricht"));

    // "Quote Message" context menu: empty text error
    let mut empty_msgs = HashMap::new();
    empty_msgs.insert(
        "m-1".to_string(),
        ChannelMessageInfo {
            id: "m-1".to_string(),
            channel_id: CH_ID.to_string(),
            author_id: BOB_ID.to_string(),
            author_username: "bob".to_string(),
            author_global_name: "Bob".to_string(),
            author_avatar_url: "https://cdn.discordapp.com/avatars/1/a.png".to_string(),
            content: "   ".to_string(),
            timestamp: chrono::Utc::now(),
            ..Default::default()
        },
    );
    let empty_msg_data = ApplicationCommandData {
        target_id: Some("m-1".to_string()),
        resolved_messages: empty_msgs,
        ..Default::default()
    };
    router
        .handle_interaction(
            client.clone(),
            media_cmd("tr", "Quote Message", empty_msg_data.clone()),
        )
        .await;
    assert!(client
        .responses()
        .last()
        .unwrap()
        .resp
        .data
        .as_ref()
        .unwrap()
        .content
        .contains("alıntılanacak metin"));

    router
        .handle_interaction(
            client.clone(),
            media_cmd("de-CH", "Quote Message", empty_msg_data),
        )
        .await;
    assert!(client
        .responses()
        .last()
        .unwrap()
        .resp
        .data
        .as_ref()
        .unwrap()
        .content
        .contains("keinen Text"));

    // "Quote Message" context menu: success in EN, TR, de-CH
    let mut ok_msgs = HashMap::new();
    ok_msgs.insert(
        "m-2".to_string(),
        ChannelMessageInfo {
            id: "m-2".to_string(),
            channel_id: CH_ID.to_string(),
            author_id: BOB_ID.to_string(),
            author_username: "bob".to_string(),
            author_global_name: "Bob".to_string(),
            author_avatar_url: "https://cdn.discordapp.com/avatars/1/a.png".to_string(),
            content: "Hello world!".to_string(),
            timestamp: chrono::Utc::now(),
            ..Default::default()
        },
    );
    let ok_msg_data = ApplicationCommandData {
        target_id: Some("m-2".to_string()),
        resolved_messages: ok_msgs,
        ..Default::default()
    };
    router
        .handle_interaction(
            client.clone(),
            media_cmd("", "Quote Message", ok_msg_data.clone()),
        )
        .await;
    assert_eq!(last_response_data(&client).embeds[0].title, "Quote");

    router
        .handle_interaction(
            client.clone(),
            media_cmd("tr", "Quote Message", ok_msg_data.clone()),
        )
        .await;
    assert_eq!(last_response_data(&client).embeds[0].title, "Alıntı");

    router
        .handle_interaction(
            client.clone(),
            media_cmd("de-CH", "Quote Message", ok_msg_data),
        )
        .await;
    assert_eq!(last_response_data(&client).embeds[0].title, "Zitat");
}
