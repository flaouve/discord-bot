use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rand::Rng;
use tracing::error;

use crate::bot::client::DiscordClient;
use crate::bot::embed::truncate_runes;
use crate::bot::router::{reply_ephemeral, Router};
use crate::bot::types::{
    ActionRow, ButtonStyle, CommandChoice, CommandDef, CommandOptionDef, CommandOptionType,
    Component, Embed, EmbedField, EmbedFooter, Interaction, InteractionResponse,
    InteractionResponseData, InteractionResponseType,
};
use crate::fun::helpers;
use crate::i18n::{pick, tr_de_loc, Locale};
use crate::store::FunRepo;

pub const COIN_UI_PREFIX: &str = "fun_coin:";
pub const DICE_UI_PREFIX: &str = "fun_dice:";
pub const TRY_UI_PREFIX: &str = "fun_try:";
pub const ROULETTE_UI_PREFIX: &str = "fun_roulette:";

const COLOR_WIN: u32 = 0x2ECC71;
const COLOR_LOSS: u32 = 0xE74C3C;
const COLOR_ACTIVE: u32 = 0xF39C12;
const COLOR_NEUTRAL: u32 = 0x3B82F6;

const MAX_TOKENS: usize = 2048;
const TOKEN_TTL: Duration = Duration::from_secs(15 * 60);

const RED_NUMBERS: [u8; 18] = [
    1, 3, 5, 7, 9, 12, 14, 16, 18, 19, 21, 23, 25, 27, 30, 32, 34, 36,
];

const EIGHT_BALL_EN: [&str; 20] = [
    "It is certain.",
    "It is decidedly so.",
    "Without a doubt.",
    "Yes — definitely.",
    "You may rely on it.",
    "As I see it, yes.",
    "Most likely.",
    "Outlook good.",
    "Yes.",
    "Signs point to yes.",
    "Reply hazy, try again.",
    "Ask again later.",
    "Better not tell you now.",
    "Cannot predict now.",
    "Concentrate and ask again.",
    "Don't count on it.",
    "My reply is no.",
    "My sources say no.",
    "Outlook not so good.",
    "Very doubtful.",
];

const EIGHT_BALL_TR: [&str; 20] = [
    "Kesinlikle öyle.",
    "Hiç şüphen olmasın.",
    "Kesinlikle evet.",
    "Buna güvenebilirsin.",
    "Gördüğüm kadarıyla, evet.",
    "Büyük ihtimalle.",
    "Görünüş iyi.",
    "Evet.",
    "İşaretler eveti gösteriyor.",
    "Şüphesiz öyle olacak.",
    "Cevap bulanık, tekrar dene.",
    "Daha sonra tekrar sor.",
    "Şimdi söylemesem daha iyi.",
    "Şu an tahmin edemiyorum.",
    "Odaklan ve tekrar sor.",
    "Buna pek güvenme.",
    "Cevabım hayır.",
    "Kaynaklarım hayır diyor.",
    "Görünüş pek iyi değil.",
    "Çok şüpheli.",
];

const EIGHT_BALL_DE: [&str; 20] = [
    "Es ist sicher.",
    "Es ist entschieden so.",
    "Ohne jeden Zweifel.",
    "Ja — definitiv.",
    "Du kannst dich darauf verlassen.",
    "So wie ich es sehe, ja.",
    "Höchstwahrscheinlich.",
    "Die Aussichten sind gut.",
    "Ja.",
    "Die Zeichen stehen auf Ja.",
    "Antwort unklar, versuch es erneut.",
    "Frag später noch einmal.",
    "Besser, ich sage es dir jetzt nicht.",
    "Kann ich jetzt nicht vorhersagen.",
    "Konzentriere dich und frag nochmal.",
    "Verlass dich nicht darauf.",
    "Meine Antwort ist Nein.",
    "Meine Quellen sagen Nein.",
    "Die Aussichten sind nicht so gut.",
    "Sehr zweifelhaft.",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiceSpec {
    pub count: u32,
    pub sides: u32,
    pub modifier: i32,
}

impl DiceSpec {
    pub fn canonical(&self) -> String {
        if self.modifier > 0 {
            format!("{}d{}+{}", self.count, self.sides, self.modifier)
        } else if self.modifier < 0 {
            format!("{}d{}{}", self.count, self.sides, self.modifier)
        } else {
            format!("{}d{}", self.count, self.sides)
        }
    }
}

#[derive(Debug, Clone)]
struct TryPayload {
    action: String,
    chance: u8,
    created_at: Instant,
}

#[derive(Debug, Default)]
struct TokenStore {
    next_id: u64,
    entries: HashMap<String, TryPayload>,
}

impl TokenStore {
    fn prune_expired(&mut self, now: Instant) {
        self.entries
            .retain(|_, v| now.duration_since(v.created_at) < TOKEN_TTL);
    }

    fn insert(&mut self, action: String, chance: u8) -> String {
        let now = Instant::now();
        self.prune_expired(now);
        if self.entries.len() >= MAX_TOKENS {
            if let Some(oldest_key) = self
                .entries
                .iter()
                .min_by_key(|(_, v)| v.created_at)
                .map(|(k, _)| k.clone())
            {
                self.entries.remove(&oldest_key);
            }
        }
        self.next_id += 1;
        let id = format!("t{}", self.next_id);
        self.entries.insert(
            id.clone(),
            TryPayload {
                action,
                chance,
                created_at: now,
            },
        );
        id
    }

    fn get(&mut self, id: &str) -> Option<(String, u8)> {
        let now = Instant::now();
        self.prune_expired(now);
        self.entries.get(id).map(|v| (v.action.clone(), v.chance))
    }
}

pub struct ChanceService {
    fun_repo: Arc<FunRepo>,
    tokens: Arc<Mutex<TokenStore>>,
    #[allow(dead_code)]
    default_embed_color: u32,
}

impl ChanceService {
    pub fn new(fun_repo: Arc<FunRepo>, default_embed_color: u32) -> Self {
        Self {
            fun_repo,
            tokens: Arc::new(Mutex::new(TokenStore::default())),
            default_embed_color,
        }
    }

    fn store_try_token(&self, action: String, chance: u8) -> String {
        self.tokens
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(action, chance)
    }

    fn get_try_token(&self, id: &str) -> Option<(String, u8)> {
        self.tokens
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(id)
    }
}

pub fn parse_dice_notation(raw: &str) -> Result<DiceSpec, String> {
    let raw_display = truncate_runes(raw, 64);
    let cleaned: String = raw
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    if cleaned.is_empty() {
        return Err("Dice notation cannot be empty. Try `d6`, `2d6`, or `4d10+3`.".to_string());
    }

    let Some(d_pos) = cleaned.find('d') else {
        return Err(format!(
            "Invalid dice notation `{raw_display}`. Expected format like `d6`, `2d6`, or `4d10+3`."
        ));
    };
    if cleaned[d_pos + 1..].contains('d') {
        return Err(format!("Invalid dice notation `{raw_display}`."));
    }

    let count_part = &cleaned[..d_pos];
    let count: u32 = if count_part.is_empty() {
        1
    } else if !count_part.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("Invalid dice count in `{raw_display}`."));
    } else {
        count_part
            .parse::<u32>()
            .map_err(|_| format!("Invalid dice count in `{raw_display}`."))?
    };
    if !(1..=25).contains(&count) {
        return Err("Dice count must be between `1` and `25`.".to_string());
    }

    let rest = &cleaned[d_pos + 1..];
    let mod_pos = rest.find(['+', '-']);
    let (sides_part, mod_part) = match mod_pos {
        Some(idx) => (&rest[..idx], Some(&rest[idx..])),
        None => (rest, None),
    };

    if sides_part.is_empty() || !sides_part.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("Invalid dice sides in `{raw_display}`."));
    }
    let sides: u32 = sides_part
        .parse::<u32>()
        .map_err(|_| format!("Invalid dice sides in `{raw_display}`."))?;
    if !(2..=1000).contains(&sides) {
        return Err("Dice sides must be between `2` and `1000`.".to_string());
    }

    let modifier: i32 = match mod_part {
        None => 0,
        Some(m) => {
            if m.len() < 2 {
                return Err(format!("Invalid modifier in `{raw_display}`."));
            }
            let parsed = m
                .parse::<i32>()
                .map_err(|_| format!("Invalid modifier in `{raw_display}`."))?;
            if !(-1000..=1000).contains(&parsed) {
                return Err("Modifier must be between `-1000` and `+1000`.".to_string());
            }
            parsed
        }
    };

    Ok(DiceSpec {
        count,
        sides,
        modifier,
    })
}

pub fn detect_turkish(text: &str) -> bool {
    const TR_CHARS: [char; 12] = ['ğ', 'Ğ', 'ü', 'Ü', 'ş', 'Ş', 'ö', 'Ö', 'ç', 'Ç', 'ı', 'İ'];
    if text.chars().any(|c| TR_CHARS.contains(&c)) {
        return true;
    }

    const TR_WORDS: [&str; 14] = [
        "mı", "mi", "mu", "mü", "ne", "nasıl", "acaba", "bugün", "yarın", "olur", "edecek",
        "seviyor", "ben", "sen",
    ];
    for word in text.split(|c: char| !c.is_alphabetic()) {
        if word.is_empty() {
            continue;
        }
        let lower = word.to_lowercase();
        if TR_WORDS.contains(&lower.as_str()) {
            return true;
        }
    }
    false
}

pub fn is_red_number(n: u8) -> bool {
    RED_NUMBERS.contains(&n)
}

pub fn evaluate_roulette_bet(bet: &str, rolled: u8) -> bool {
    if rolled > 36 {
        return false;
    }
    match bet.trim().to_ascii_lowercase().as_str() {
        "green" => rolled == 0,
        "red" => rolled != 0 && is_red_number(rolled),
        "black" => rolled != 0 && !is_red_number(rolled),
        "even" => rolled != 0 && rolled.is_multiple_of(2),
        "odd" => rolled != 0 && rolled % 2 == 1,
        _ => false,
    }
}

fn roulette_emoji(n: u8) -> &'static str {
    if n == 0 {
        "🟢"
    } else if is_red_number(n) {
        "🔴"
    } else {
        "⚫"
    }
}

fn roulette_color_name(n: u8, locale: Locale) -> &'static str {
    if n == 0 {
        pick(locale, "Green", "Yeşil", "Grün")
    } else if is_red_number(n) {
        pick(locale, "Red", "Kırmızı", "Rot")
    } else {
        pick(locale, "Black", "Siyah", "Schwarz")
    }
}

fn roulette_bet_label(bet: &str, locale: Locale) -> &'static str {
    match bet {
        "red" => pick(locale, "Red", "Kırmızı", "Rot"),
        "black" => pick(locale, "Black", "Siyah", "Schwarz"),
        "odd" => pick(locale, "Odd", "Tek", "Ungerade"),
        "even" => pick(locale, "Even", "Çift", "Gerade"),
        "green" => pick(locale, "Green", "Yeşil", "Grün"),
        _ => pick(locale, "Unknown", "Bilinmiyor", "Unbekannt"),
    }
}

pub fn register_chance(router: &Router, svc: Arc<ChanceService>) {
    let contexts = Some(helpers::all_contexts());
    let integration_types = Some(helpers::all_installations());

    // /coin
    {
        let svc = svc.clone();
        router.register_command(
            CommandDef {
                name: "coin".to_string(),
                description: "Flip a coin, optionally calling heads or tails.".to_string(),
                description_localizations: tr_de_loc(
                    "İsteğe bağlı tahminle yazı tura at.",
                    "Wirf eine Münze, optional mit Tipp.",
                ),
                contexts: contexts.clone(),
                integration_types: integration_types.clone(),
                options: vec![CommandOptionDef {
                    kind: CommandOptionType::String,
                    name: "call".to_string(),
                    description: "Call heads or tails".to_string(),
                    required: false,
                    choices: vec![
                        CommandChoice {
                            name: "Heads".to_string(),
                            value: "heads".to_string(),
                            ..Default::default()
                        },
                        CommandChoice {
                            name: "Tails".to_string(),
                            value: "tails".to_string(),
                            ..Default::default()
                        },
                    ],
                    ..Default::default()
                }],
                ..Default::default()
            },
            0,
            move |client, interaction| {
                let svc = svc.clone();
                Box::pin(async move {
                    let call = interaction
                        .application_command_data()
                        .and_then(|d| d.get_string("call"))
                        .map(|s| s.to_ascii_lowercase());
                    let data = build_coin_response(&svc, &interaction, call.as_deref());
                    send_response(
                        client.as_ref(),
                        &interaction,
                        InteractionResponseType::ChannelMessageWithSource,
                        data,
                    )
                    .await;
                })
            },
        );
    }
    {
        let svc = svc.clone();
        router.register_component_with_perm(
            COIN_UI_PREFIX,
            0,
            false,
            move |client, interaction| {
                let svc = svc.clone();
                Box::pin(async move {
                    let Some(comp) = interaction.message_component_data() else {
                        return;
                    };
                    let action = comp
                        .custom_id
                        .strip_prefix(COIN_UI_PREFIX)
                        .unwrap_or("flip");
                    let call = match action {
                        "heads" => Some("heads"),
                        "tails" => Some("tails"),
                        _ => None,
                    };
                    let data = build_coin_response(&svc, &interaction, call);
                    send_response(
                        client.as_ref(),
                        &interaction,
                        InteractionResponseType::UpdateMessage,
                        data,
                    )
                    .await;
                })
            },
        );
    }

    // /dice
    {
        let svc = svc.clone();
        router.register_command(
            CommandDef {
                name: "dice".to_string(),
                description: "Roll dice using notation like d6, 2d6, or 4d10+3.".to_string(),
                description_localizations: tr_de_loc(
                    "d6, 2d6 veya 4d10+3 gibi gösterimlerle zar at.",
                    "Würfle mit Notation wie d6, 2d6 oder 4d10+3.",
                ),
                contexts: contexts.clone(),
                integration_types: integration_types.clone(),
                options: vec![CommandOptionDef {
                    kind: CommandOptionType::String,
                    name: "notation".to_string(),
                    description: "Dice notation (default: d6)".to_string(),
                    required: false,
                    ..Default::default()
                }],
                ..Default::default()
            },
            0,
            move |client, interaction| {
                let svc = svc.clone();
                Box::pin(async move {
                    let raw = interaction
                        .application_command_data()
                        .and_then(|d| d.get_string("notation"))
                        .unwrap_or("d6");
                    let spec = match parse_dice_notation(raw) {
                        Ok(s) => s,
                        Err(msg) => {
                            reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                            return;
                        }
                    };
                    let data = build_dice_response(&svc, &interaction, &spec);
                    send_response(
                        client.as_ref(),
                        &interaction,
                        InteractionResponseType::ChannelMessageWithSource,
                        data,
                    )
                    .await;
                })
            },
        );
    }
    {
        let svc = svc.clone();
        router.register_component_with_perm(
            DICE_UI_PREFIX,
            0,
            false,
            move |client, interaction| {
                let svc = svc.clone();
                Box::pin(async move {
                    let Some(comp) = interaction.message_component_data() else {
                        return;
                    };
                    let raw = comp.custom_id.strip_prefix(DICE_UI_PREFIX).unwrap_or("d6");
                    let Ok(spec) = parse_dice_notation(raw) else {
                        let locale = Locale::from_interaction(&interaction);
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            pick(
                                locale,
                                "Invalid dice notation.",
                                "Geçersiz zar gösterimi.",
                                "Ungültige Würfelnotation.",
                            ),
                        )
                        .await;
                        return;
                    };
                    let data = build_dice_response(&svc, &interaction, &spec);
                    send_response(
                        client.as_ref(),
                        &interaction,
                        InteractionResponseType::UpdateMessage,
                        data,
                    )
                    .await;
                })
            },
        );
    }

    // /try
    {
        let svc = svc.clone();
        router.register_command(
            CommandDef {
                name: "try".to_string(),
                description: "Attempt an action with a percentage chance of success.".to_string(),
                description_localizations: tr_de_loc(
                    "Yüzde başarı şansıyla bir eylem dene.",
                    "Versuche eine Aktion mit prozentualer Erfolgschance.",
                ),
                contexts: contexts.clone(),
                integration_types: integration_types.clone(),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "action".to_string(),
                        description: "What are you trying to do?".to_string(),
                        required: true,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::Integer,
                        name: "chance".to_string(),
                        description: "Success chance percentage (1-99, default 50)".to_string(),
                        required: false,
                        min_value: Some(1),
                        max_value: Some(99),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            0,
            move |client, interaction| {
                let svc = svc.clone();
                Box::pin(async move {
                    let Some(cmd) = interaction.application_command_data() else {
                        return;
                    };
                    let raw_action = cmd.get_string("action").unwrap_or("").trim();
                    if raw_action.is_empty() {
                        let locale = Locale::from_interaction(&interaction);
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            pick(
                                locale,
                                "Please specify an action to try.",
                                "Lütfen denenecek bir eylem belirtin.",
                                "Bitte gib eine Aktion an, die du versuchen möchtest.",
                            ),
                        )
                        .await;
                        return;
                    }
                    let action = truncate_runes(raw_action, 500);
                    let chance = cmd.get_int("chance").unwrap_or(50).clamp(1, 99) as u8;
                    let token = svc.store_try_token(action.clone(), chance);
                    let data = build_try_response(&interaction, &action, chance, &token);
                    send_response(
                        client.as_ref(),
                        &interaction,
                        InteractionResponseType::ChannelMessageWithSource,
                        data,
                    )
                    .await;
                })
            },
        );
    }
    {
        let svc = svc.clone();
        router.register_component_with_perm(TRY_UI_PREFIX, 0, false, move |client, interaction| {
            let svc = svc.clone();
            Box::pin(async move {
                let Some(comp) = interaction.message_component_data() else {
                    return;
                };
                let token = comp.custom_id.strip_prefix(TRY_UI_PREFIX).unwrap_or("");
                let Some((action, chance)) = svc.get_try_token(token) else {
                    let locale = Locale::from_interaction(&interaction);
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "This `/try` prompt expired. Run `/try` again!",
                            "Bu `/try` isteğinin süresi doldu. `/try` komutunu yeniden çalıştırın!",
                            "Diese `/try`-Anfrage ist abgelaufen. Führe `/try` erneut aus!",
                        ),
                    )
                    .await;
                    return;
                };
                let data = build_try_response(&interaction, &action, chance, token);
                send_response(
                    client.as_ref(),
                    &interaction,
                    InteractionResponseType::UpdateMessage,
                    data,
                )
                .await;
            })
        });
    }

    // /8ball
    {
        router.register_command(
            CommandDef {
                name: "8ball".to_string(),
                description: "Ask the Magic 8-Ball a yes-or-no question (EN/TR).".to_string(),
                description_localizations: tr_de_loc(
                    "Sihirli 8-Top'a evet-hayır sorusu sor (EN/TR/DE).",
                    "Stelle der Magischen 8-Kugel eine Ja/Nein-Frage (EN/TR/DE).",
                ),
                contexts: contexts.clone(),
                integration_types: integration_types.clone(),
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "question".to_string(),
                        description: "Your question for the Magic 8-Ball".to_string(),
                        required: true,
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "lang".to_string(),
                        description: "Response language (default: auto)".to_string(),
                        required: false,
                        choices: vec![
                            CommandChoice {
                                name: "Auto-detect".to_string(),
                                value: "auto".to_string(),
                                ..Default::default()
                            },
                            CommandChoice {
                                name: "English".to_string(),
                                value: "en".to_string(),
                                ..Default::default()
                            },
                            CommandChoice {
                                name: "Turkish".to_string(),
                                value: "tr".to_string(),
                                ..Default::default()
                            },
                        ],
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            0,
            move |client, interaction| {
                Box::pin(async move {
                    let Some(cmd) = interaction.application_command_data() else {
                        return;
                    };
                    let locale = Locale::from_interaction(&interaction);
                    let raw_question = cmd.get_string("question").unwrap_or("").trim();
                    if raw_question.is_empty() {
                        reply_ephemeral(
                            client.as_ref(),
                            &interaction,
                            pick(
                                locale,
                                "Please ask a question!",
                                "Lütfen bir soru sorun!",
                                "Bitte stelle eine Frage!",
                            ),
                        )
                        .await;
                        return;
                    }
                    let question = truncate_runes(raw_question, 500);
                    let lang = cmd.get_string("lang").unwrap_or("auto");
                    let ui_locale = match lang {
                        "tr" => Locale::Tr,
                        "en" => Locale::En,
                        "de" => Locale::De,
                        _ => {
                            if detect_turkish(&question) || locale == Locale::Tr {
                                Locale::Tr
                            } else if locale == Locale::De {
                                Locale::De
                            } else {
                                Locale::En
                            }
                        }
                    };
                    let idx = rand::thread_rng().gen_range(0..20usize);
                    let answer = match ui_locale {
                        Locale::Tr => EIGHT_BALL_TR[idx],
                        Locale::De => EIGHT_BALL_DE[idx],
                        Locale::En => EIGHT_BALL_EN[idx],
                    };
                    let color = if idx < 10 {
                        COLOR_WIN
                    } else if idx < 15 {
                        COLOR_ACTIVE
                    } else {
                        COLOR_LOSS
                    };
                    let (_, name, _) = helpers::invoker_info(&interaction);
                    let q_label = pick(ui_locale, "Q", "S", "F");
                    let a_label = pick(ui_locale, "A", "C", "A");
                    let footer_text = match ui_locale {
                        Locale::En => format!("Asked by {name}"),
                        Locale::Tr => format!("{name} tarafından soruldu"),
                        Locale::De => format!("Gefragt von {name}"),
                    };
                    let data = InteractionResponseData {
                        embeds: vec![Embed {
                            title: pick(
                                ui_locale,
                                "🎱 Magic 8-Ball",
                                "🎱 Sihirli 8-Top",
                                "🎱 Magische 8-Kugel",
                            )
                            .to_string(),
                            description: format!(
                                "**{q_label}:** {question}\n**{a_label}:** {answer}"
                            ),
                            color: Some(color),
                            footer: Some(EmbedFooter {
                                text: footer_text,
                                icon_url: String::new(),
                            }),
                            ..Default::default()
                        }],
                        ..Default::default()
                    };
                    send_response(
                        client.as_ref(),
                        &interaction,
                        InteractionResponseType::ChannelMessageWithSource,
                        data,
                    )
                    .await;
                })
            },
        );
    }

    // /roulette
    {
        let svc = svc.clone();
        router.register_command(
            CommandDef {
                name: "roulette".to_string(),
                description: "Spin the European roulette wheel and wager points.".to_string(),
                description_localizations: tr_de_loc(
                    "Avrupa rulet çarkını çevir ve puanla bahis yap.",
                    "Drehe das europäische Rouletterad und setze Punkte.",
                ),
                contexts,
                integration_types,
                options: vec![
                    CommandOptionDef {
                        kind: CommandOptionType::String,
                        name: "bet".to_string(),
                        description: "What to bet on".to_string(),
                        required: true,
                        choices: vec![
                            CommandChoice {
                                name: "Red (2x)".to_string(),
                                value: "red".to_string(),
                                ..Default::default()
                            },
                            CommandChoice {
                                name: "Black (2x)".to_string(),
                                value: "black".to_string(),
                                ..Default::default()
                            },
                            CommandChoice {
                                name: "Odd (2x)".to_string(),
                                value: "odd".to_string(),
                                ..Default::default()
                            },
                            CommandChoice {
                                name: "Even (2x)".to_string(),
                                value: "even".to_string(),
                                ..Default::default()
                            },
                            CommandChoice {
                                name: "Green / 0 (14x)".to_string(),
                                value: "green".to_string(),
                                ..Default::default()
                            },
                        ],
                        ..Default::default()
                    },
                    CommandOptionDef {
                        kind: CommandOptionType::Integer,
                        name: "wager".to_string(),
                        description: "Points to wager (10-500, default 25)".to_string(),
                        required: false,
                        min_value: Some(10),
                        max_value: Some(500),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            0,
            move |client, interaction| {
                let svc = svc.clone();
                Box::pin(async move {
                    let Some(cmd) = interaction.application_command_data() else {
                        return;
                    };
                    let bet = cmd
                        .get_string("bet")
                        .unwrap_or("")
                        .trim()
                        .to_ascii_lowercase();
                    let wager = cmd.get_int("wager").unwrap_or(25).clamp(10, 500);
                    handle_roulette(
                        &svc,
                        client.as_ref(),
                        &interaction,
                        &bet,
                        wager,
                        InteractionResponseType::ChannelMessageWithSource,
                    )
                    .await;
                })
            },
        );
    }
    {
        let svc = svc.clone();
        router.register_component_with_perm(
            ROULETTE_UI_PREFIX,
            0,
            false,
            move |client, interaction| {
                let svc = svc.clone();
                Box::pin(async move {
                    let Some(comp) = interaction.message_component_data() else {
                        return;
                    };
                    let rest = comp
                        .custom_id
                        .strip_prefix(ROULETTE_UI_PREFIX)
                        .unwrap_or("");
                    let mut parts = rest.split(':');
                    let bet = parts.next().unwrap_or("red").to_ascii_lowercase();
                    let wager = parts
                        .next()
                        .and_then(|s| s.parse::<i64>().ok())
                        .unwrap_or(25)
                        .clamp(10, 500);
                    handle_roulette(
                        &svc,
                        client.as_ref(),
                        &interaction,
                        &bet,
                        wager,
                        InteractionResponseType::UpdateMessage,
                    )
                    .await;
                })
            },
        );
    }
}

fn build_coin_response(
    _svc: &ChanceService,
    interaction: &Interaction,
    call: Option<&str>,
) -> InteractionResponseData {
    let locale = Locale::from_interaction(interaction);
    let (_, name, _) = helpers::invoker_info(interaction);
    let result = if rand::thread_rng().gen_bool(0.5) {
        "heads"
    } else {
        "tails"
    };
    let label = if result == "heads" {
        pick(locale, "Heads", "Yazı", "Kopf")
    } else {
        pick(locale, "Tails", "Tura", "Zahl")
    };
    let (description, color) = match call {
        Some(c) if c == "heads" || c == "tails" => {
            let called_label = if c == "heads" {
                pick(locale, "Heads", "Yazı", "Kopf")
            } else {
                pick(locale, "Tails", "Tura", "Zahl")
            };
            if c == result {
                (
                    match locale {
                        Locale::En => format!(
                            "🪙 **{name}** called **{called_label}** — it landed on **{label}**! **You won!**"
                        ),
                        Locale::Tr => format!(
                            "🪙 **{name}** **{called_label}** dedi — sonuç **{label}**! **Kazandınız!**"
                        ),
                        Locale::De => format!(
                            "🪙 **{name}** hat **{called_label}** gewählt — Ergebnis: **{label}**! **Gewonnen!**"
                        ),
                    },
                    COLOR_WIN,
                )
            } else {
                (
                    match locale {
                        Locale::En => format!(
                            "🪙 **{name}** called **{called_label}** — it landed on **{label}**. **Better luck next flip!**"
                        ),
                        Locale::Tr => format!(
                            "🪙 **{name}** **{called_label}** dedi — sonuç **{label}**. **Bir dahaki sefere bol şans!**"
                        ),
                        Locale::De => format!(
                            "🪙 **{name}** hat **{called_label}** gewählt — Ergebnis: **{label}**. **Mehr Glück beim nächsten Mal!**"
                        ),
                    },
                    COLOR_LOSS,
                )
            }
        }
        _ => (
            match locale {
                Locale::En => format!("🪙 **{name}** flipped a coin and got **{label}**!"),
                Locale::Tr => format!("🪙 **{name}** yazı tura attı ve **{label}** geldi!"),
                Locale::De => {
                    format!("🪙 **{name}** hat eine Münze geworfen und **{label}** erhalten!")
                }
            },
            COLOR_NEUTRAL,
        ),
    };

    InteractionResponseData {
        embeds: vec![Embed {
            title: pick(locale, "Coin Flip", "Yazı Tura", "Münzwurf").to_string(),
            description,
            color: Some(color),
            ..Default::default()
        }],
        components: vec![ActionRow {
            components: vec![
                Component::Button {
                    custom_id: format!("{COIN_UI_PREFIX}heads"),
                    label: pick(locale, "Heads", "Yazı", "Kopf").to_string(),
                    style: ButtonStyle::Primary,
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    custom_id: format!("{COIN_UI_PREFIX}tails"),
                    label: pick(locale, "Tails", "Tura", "Zahl").to_string(),
                    style: ButtonStyle::Primary,
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    custom_id: format!("{COIN_UI_PREFIX}flip"),
                    label: pick(locale, "Flip Again", "Tekrar At", "Nochmal werfen").to_string(),
                    style: ButtonStyle::Secondary,
                    disabled: false,
                    url: None,
                },
            ],
        }],
        ..Default::default()
    }
}

fn build_dice_response(
    _svc: &ChanceService,
    interaction: &Interaction,
    spec: &DiceSpec,
) -> InteractionResponseData {
    let locale = Locale::from_interaction(interaction);
    let (_, name, _) = helpers::invoker_info(interaction);
    let mut rng = rand::thread_rng();
    let rolls: Vec<u32> = (0..spec.count)
        .map(|_| rng.gen_range(1..=spec.sides))
        .collect();
    let sum: i64 = rolls.iter().map(|&r| r as i64).sum();
    let total = sum + spec.modifier as i64;
    let rolls_str = rolls
        .iter()
        .map(|r| r.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    let mod_text = if spec.modifier > 0 {
        format!(" + {}", spec.modifier)
    } else if spec.modifier < 0 {
        format!(" - {}", spec.modifier.unsigned_abs())
    } else {
        String::new()
    };

    let canonical = spec.canonical();

    InteractionResponseData {
        embeds: vec![Embed {
            title: match locale {
                Locale::En => format!("🎲 Dice Roll ({canonical})"),
                Locale::Tr => format!("🎲 Zar Atışı ({canonical})"),
                Locale::De => format!("🎲 Würfelwurf ({canonical})"),
            },
            description: match locale {
                Locale::En => format!("**{name}** rolled **{total}**!"),
                Locale::Tr => format!("**{name}** **{total}** attı!"),
                Locale::De => format!("**{name}** hat **{total}** gewürfelt!"),
            },
            color: Some(COLOR_NEUTRAL),
            fields: vec![
                EmbedField {
                    name: pick(locale, "Rolls", "Zarlar", "Würfe").to_string(),
                    value: format!("[{rolls_str}]{mod_text}"),
                    inline: true,
                },
                EmbedField {
                    name: pick(locale, "Total", "Toplam", "Gesamt").to_string(),
                    value: format!("**{total}**"),
                    inline: true,
                },
            ],
            ..Default::default()
        }],
        components: vec![ActionRow {
            components: vec![Component::Button {
                custom_id: format!("{DICE_UI_PREFIX}{canonical}"),
                label: pick(locale, "Roll Again", "Tekrar At", "Nochmal würfeln").to_string(),
                style: ButtonStyle::Primary,
                disabled: false,
                url: None,
            }],
        }],
        ..Default::default()
    }
}

fn build_try_response(
    interaction: &Interaction,
    action: &str,
    chance: u8,
    token: &str,
) -> InteractionResponseData {
    let locale = Locale::from_interaction(interaction);
    let (_, name, _) = helpers::invoker_info(interaction);
    let roll = rand::thread_rng().gen_range(1..=100u8);
    let succeeded = roll <= chance;
    let bar = helpers::progress_bar(chance, 10);
    let (status, color) = if succeeded {
        (
            pick(
                locale,
                "✅ **Succeeded!**",
                "✅ **Başarılı!**",
                "✅ **Erfolgreich!**",
            ),
            COLOR_WIN,
        )
    } else {
        (
            pick(
                locale,
                "❌ **Failed!**",
                "❌ **Başarısız!**",
                "❌ **Fehlgeschlagen!**",
            ),
            COLOR_LOSS,
        )
    };

    InteractionResponseData {
        embeds: vec![Embed {
            title: pick(locale, "Try Your Luck", "Şansını Dene", "Versuch dein Glück").to_string(),
            description: match locale {
                Locale::En => format!(
                    "**{name}** tried: {action}\n\n{status}\nChance: `{bar}` **{chance}%** (rolled **{roll}**)"
                ),
                Locale::Tr => format!(
                    "**{name}** denedi: {action}\n\n{status}\nŞans: `{bar}` **%{chance}** (atılan **{roll}**)"
                ),
                Locale::De => format!(
                    "**{name}** hat versucht: {action}\n\n{status}\nChance: `{bar}` **{chance}%** (gewürfelt **{roll}**)"
                ),
            },
            color: Some(color),
            ..Default::default()
        }],
        components: vec![ActionRow {
            components: vec![Component::Button {
                custom_id: format!("{TRY_UI_PREFIX}{token}"),
                label: pick(locale, "Try Again", "Tekrar Dene", "Nochmal versuchen").to_string(),
                style: ButtonStyle::Primary,
                disabled: false,
                url: None,
            }],
        }],
        ..Default::default()
    }
}

async fn handle_roulette(
    svc: &ChanceService,
    client: &dyn DiscordClient,
    interaction: &Interaction,
    bet: &str,
    wager: i64,
    resp_kind: InteractionResponseType,
) {
    let locale = Locale::from_interaction(interaction);
    if !matches!(bet, "red" | "black" | "odd" | "even" | "green") {
        reply_ephemeral(
            client,
            interaction,
            pick(
                locale,
                "Invalid bet. Choose `red`, `black`, `odd`, `even`, or `green`.",
                "Geçersiz bahis. `red`, `black`, `odd`, `even` veya `green` seçin.",
                "Ungültiger Einsatz. Wähle `red`, `black`, `odd`, `even` oder `green`.",
            ),
        )
        .await;
        return;
    }

    let (user_id, name, _) = helpers::invoker_info(interaction);
    let current = match svc.fun_repo.get_game_stats(&user_id, "roulette").await {
        Ok(s) => s,
        Err(err) => {
            error!(error = %err, user_id = %user_id, "failed to load roulette stats");
            reply_ephemeral(
                client,
                interaction,
                pick(
                    locale,
                    "Failed to load your roulette balance.",
                    "Rulet bakiyen yüklenemedi.",
                    "Dein Roulette-Kontostand konnte nicht geladen werden.",
                ),
            )
            .await;
            return;
        }
    };

    if current.points > 0 && wager > current.points {
        let msg = match locale {
            Locale::En => format!(
                "You only have **{}** points! Lower your wager (10–{}).",
                current.points, current.points
            ),
            Locale::Tr => format!(
                "Yalnızca **{}** puanın var! Bahsini düşür (10–{}).",
                current.points, current.points
            ),
            Locale::De => format!(
                "Du hast nur **{}** Punkte! Verringere deinen Einsatz (10–{}).",
                current.points, current.points
            ),
        };
        reply_ephemeral(client, interaction, &msg).await;
        return;
    }

    let rolled = rand::thread_rng().gen_range(0..=36u8);
    let won = evaluate_roulette_bet(bet, rolled);
    let delta = if won {
        if bet == "green" {
            wager.saturating_mul(13)
        } else {
            wager
        }
    } else {
        -wager
    };

    let update = match svc
        .fun_repo
        .update_roulette_result_checked(&user_id, wager, delta, won)
        .await
    {
        Ok(Some(u)) => u,
        Ok(None) => {
            reply_ephemeral(
                client,
                interaction,
                pick(
                    locale,
                    "Insufficient balance for that wager. Please try a smaller bet.",
                    "Bu bahis için bakiye yetersiz. Daha düşük bir bahis dene.",
                    "Nicht genügend Guthaben für diesen Einsatz. Bitte wähle einen kleineren Betrag.",
                ),
            )
            .await;
            return;
        }
        Err(err) => {
            error!(error = %err, user_id = %user_id, "failed to update roulette result");
            reply_ephemeral(
                client,
                interaction,
                pick(
                    locale,
                    "Failed to save your roulette spin.",
                    "Rulet çevirmen kaydedilemedi.",
                    "Dein Roulette-Dreh konnte nicht gespeichert werden.",
                ),
            )
            .await;
            return;
        }
    };

    let outcome_line = if won {
        match locale {
            Locale::En => format!("🎉 **You won +{delta} points!**"),
            Locale::Tr => format!("🎉 **+{delta} puan kazandın!**"),
            Locale::De => format!("🎉 **Du hast +{delta} Punkte gewonnen!**"),
        }
    } else {
        match locale {
            Locale::En => format!("💸 **You lost {wager} points.**"),
            Locale::Tr => format!("💸 **{wager} puan kaybettin.**"),
            Locale::De => format!("💸 **Du hast {wager} Punkte verloren.**"),
        }
    };
    let stimulus_note = if update.stimulus_granted {
        pick(
            locale,
            "\n🎁 *Bankrupt rescue! You received **+50** stimulus points to keep playing.*",
            "\n🎁 *İflas kurtarması! Oynamaya devam etmen için **+50** destek puanı verildi.*",
            "\n🎁 *Insolvenz-Rettung! Du hast **+50** Bonuspunkte zum Weiterspielen erhalten.*",
        )
    } else {
        ""
    };
    let color = if won { COLOR_WIN } else { COLOR_LOSS };
    let emoji = roulette_emoji(rolled);
    let color_name = roulette_color_name(rolled, locale);
    let bet_display = roulette_bet_label(bet, locale);

    let description = match locale {
        Locale::En => format!(
            "**{name}** bet **{wager}** on **{bet_display}**.\n\
             Wheel landed on: {emoji} **{rolled} ({color_name})**\n\n\
             {outcome_line}{stimulus_note}"
        ),
        Locale::Tr => format!(
            "**{name}** **{bet_display}** üzerine **{wager}** bahis yaptı.\n\
             Çark durdu: {emoji} **{rolled} ({color_name})**\n\n\
             {outcome_line}{stimulus_note}"
        ),
        Locale::De => format!(
            "**{name}** setzte **{wager}** auf **{bet_display}**.\n\
             Rad blieb stehen auf: {emoji} **{rolled} ({color_name})**\n\n\
             {outcome_line}{stimulus_note}"
        ),
    };
    let record_val = match locale {
        Locale::En => format!("{}W / {}L", update.stats.wins, update.stats.losses),
        Locale::Tr => format!("{}G / {}M", update.stats.wins, update.stats.losses),
        Locale::De => format!("{}S / {}N", update.stats.wins, update.stats.losses),
    };
    let streak_val = match locale {
        Locale::En => format!(
            "{} (best {})",
            update.stats.streak, update.stats.best_streak
        ),
        Locale::Tr => format!(
            "{} (en iyi {})",
            update.stats.streak, update.stats.best_streak
        ),
        Locale::De => format!(
            "{} (Rekord {})",
            update.stats.streak, update.stats.best_streak
        ),
    };
    let pts_suffix = pick(locale, "pts", "puan", "Pkt.");

    let data = InteractionResponseData {
        embeds: vec![Embed {
            title: pick(locale, "🎰 Roulette", "🎰 Rulet", "🎰 Roulette").to_string(),
            description,
            color: Some(color),
            fields: vec![
                EmbedField {
                    name: pick(locale, "Balance", "Bakiye", "Kontostand").to_string(),
                    value: format!("**{}** {pts_suffix}", update.stats.points),
                    inline: true,
                },
                EmbedField {
                    name: pick(locale, "Record", "Kayıt", "Bilanz").to_string(),
                    value: record_val,
                    inline: true,
                },
                EmbedField {
                    name: pick(locale, "Streak", "Seri", "Serie").to_string(),
                    value: streak_val,
                    inline: true,
                },
            ],
            ..Default::default()
        }],
        components: vec![ActionRow {
            components: vec![Component::Button {
                custom_id: format!("{ROULETTE_UI_PREFIX}{bet}:{wager}"),
                label: pick(locale, "Spin Again", "Tekrar Çevir", "Nochmal drehen").to_string(),
                style: ButtonStyle::Primary,
                disabled: false,
                url: None,
            }],
        }],
        ..Default::default()
    };

    send_response(client, interaction, resp_kind, data).await;
}

async fn send_response(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    kind: InteractionResponseType,
    data: InteractionResponseData,
) {
    let resp = InteractionResponse {
        kind,
        data: Some(data),
    };
    if let Err(err) = client.interaction_respond(interaction, resp).await {
        error!(error = %err, "failed to send chance interaction response");
    }
}
