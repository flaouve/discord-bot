use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rand::Rng;
use tracing::error;

use crate::bot::client::DiscordClient;
use crate::bot::router::{reply_ephemeral, Router};
use crate::bot::types::{
    ActionRow, ButtonStyle, CommandDef, CommandOptionDef, CommandOptionType, Component, Embed,
    EmbedFooter, Interaction, InteractionResponse, InteractionResponseData,
    InteractionResponseType, TextInputStyle, EPHEMERAL_FLAG,
};
use crate::fun::helpers;
use crate::i18n::tr_de_loc;
use crate::store::{FunRepo, GameOutcome};

pub const RPS_UI_PREFIX: &str = "fun_rps:";
pub const TTT_UI_PREFIX: &str = "fun_ttt:";
pub const C4_UI_PREFIX: &str = "fun_c4:";
pub const TOD_UI_PREFIX: &str = "fun_tod:";
pub const WYR_UI_PREFIX: &str = "fun_wyr:";
pub const GUESS_UI_PREFIX: &str = "fun_guess:";
pub const GUESS_MODAL_PREFIX: &str = "fun_guess_modal:";

const COLOR_WIN: u32 = 0x2ECC71;
const COLOR_LOSS: u32 = 0xE74C3C;
const COLOR_ACTIVE: u32 = 0xF39C12;
const COLOR_NEUTRAL: u32 = 0x3B82F6;

const MAX_GAMES: usize = 4096;
const GAME_TTL: Duration = Duration::from_secs(15 * 60);

const TTT_LINES: [[usize; 3]; 8] = [
    [0, 1, 2],
    [3, 4, 5],
    [6, 7, 8],
    [0, 3, 6],
    [1, 4, 7],
    [2, 5, 8],
    [0, 4, 8],
    [2, 4, 6],
];

const TRUTHS: [&str; 42] = [
    "What is the most embarrassing song you secretly love?",
    "If you could swap lives with a fictional character for a day, who would it be?",
    "What is the weirdest food combination you genuinely enjoy?",
    "What is the longest you have gone without checking your phone?",
    "What small thing instantly puts you in a great mood?",
    "What is a skill you really wish you had learned as a kid?",
    "What is the funniest autocorrect fail you have ever sent?",
    "Which movie can you quote almost from start to finish?",
    "What was your first ever username or gamertag?",
    "What is a harmless conspiracy theory you find weirdly convincing?",
    "If you won a free plane ticket right now, where would you go?",
    "What is the most impulsive purchase you actually don't regret?",
    "What habit are you secretly most proud of breaking or building?",
    "What is a popular food everyone loves that you just don't get?",
    "What is the best compliment you have ever received?",
    "Who was your very first celebrity or cartoon crush?",
    "What is the last thing that made you laugh until you cried?",
    "If you had to eat one breakfast food forever, what would it be?",
    "What is the strangest dream you still remember clearly?",
    "What is your most controversial harmless opinion?",
    "What app do you open way more often than you'd admit?",
    "What was the worst haircut or fashion choice you ever tried?",
    "What song do you always sing in the shower or car?",
    "If you could freeze one memory to relive anytime, which one?",
    "What is a chore you secretly find relaxing?",
    "Have you ever laughed at the absolute worst possible moment?",
    "What is the pettiest hill you are willing to die on?",
    "What hobby did you start excitedly and drop within a week?",
    "What is the coolest coincidence that ever happened to you?",
    "If your friends roasted you in one sentence, what would they say?",
    "What is your go-to comfort show when you're exhausted?",
    "What is the bravest thing you did this past year?",
    "What is one thing on your bucket list you haven't told many people?",
    "If you could ask your future self one question, what would it be?",
    "What is the silliest thing you were scared of as a child?",
    "Which emoji do you overuse way too much?",
    "What is a talent you have that is completely useless?",
    "What is the nicest thing a stranger has ever done for you?",
    "Have you ever pretended to understand something for way too long?",
    "What is your ultimate midnight snack?",
    "What fictional world would you survive the longest in?",
    "What is the best piece of advice you actually followed?",
];

const DARES: [&str; 42] = [
    "Send your next message using only emojis.",
    "Speak like a medieval knight for the next 3 messages.",
    "Type a glowing 2-sentence movie review of the last thing you ate.",
    "Change your next sentence so every word starts with the same letter.",
    "Drop the last wholesome meme or image description in your head.",
    "Give the person above you an exaggerated hype-man introduction.",
    "Share the most random fun fact you know right now.",
    "Write a haiku about your current mood.",
    "Reply to the next message exclusively in rhyme.",
    "Describe your favorite movie badly in 6 words or fewer.",
    "Send a motivational quote — but replace one word with 'potato'.",
    "Rank your top 3 snacks from S-tier to controversial.",
    "Pretend you are a wildlife narrator describing this chat.",
    "Name 5 things that are blue in under 15 seconds.",
    "Compliment yourself sincerely in one full sentence.",
    "Say 'yes' to the next harmless creative challenge someone suggests.",
    "Spell your username backwards without deleting typos.",
    "Write a tiny bedtime story starring a sleepy raccoon.",
    "Use a pirate accent for the next two replies.",
    "Pitch a ridiculous invention like you're on Shark Tank.",
    "Type your next message with your eyes closed (no fixing!).",
    "Describe your day using only weather metaphors.",
    "Make up a brand-new holiday and explain how to celebrate it.",
    "Name a song that matches the exact vibe of this chat right now.",
    "Send the most dramatic gasp message you can craft.",
    "Give a tiny pep talk to whoever goes next.",
    "Translate your favorite proverb into overly corporate jargon.",
    "Create a 3-word slogan for your own life.",
    "Pick a random number 1–10 and write that many words about cheese.",
    "Pretend you just won an Oscar and give a 2-sentence speech.",
    "Invent a terrible superpower and explain how you'd use it heroically.",
    "Send your hot take about pineapple on pizza.",
    "Describe your favorite animal without using its name.",
    "Write a quick news headline about the last thing you drank.",
    "End every sentence with 'allegedly' for the next 3 messages.",
    "Tell a dad joke so bad it deserves a groan.",
    "Name your top 3 comfort games, books, or shows.",
    "Send a fake weather forecast for tomorrow in fantasy land.",
    "Explain how to tie a shoe like it's top-secret spy intel.",
    "Drop a fictional restaurant name and its signature dish.",
    "Act like a cooking show host describing toast.",
    "Start a tiny applause chain for someone in the chat.",
];

const WYR_QUESTIONS: [(&str, &str); 52] = [
    ("Always be 10 minutes early", "Always be 5 minutes late"),
    ("Have the ability to fly", "Have the ability to teleport"),
    ("Live without music", "Live without movies and TV"),
    (
        "Know all of history's secrets",
        "Know all of the future's tech",
    ),
    (
        "Only eat sweet foods forever",
        "Only eat savory foods forever",
    ),
    (
        "Have a rewind button for life",
        "Have a pause button for life",
    ),
    (
        "Speak every human language fluently",
        "Speak with every animal",
    ),
    (
        "Always have perfect Wi-Fi",
        "Always have a full phone battery",
    ),
    ("Explore the deepest ocean", "Explore outer space"),
    (
        "Live in a cozy mountain cabin",
        "Live in a sleek seaside loft",
    ),
    (
        "Never wait in traffic again",
        "Never wait in a checkout line again",
    ),
    ("Have unlimited books", "Have unlimited travel miles"),
    (
        "Always know when someone is joking",
        "Always have the perfect comeback",
    ),
    ("Give up coffee/tea forever", "Give up desserts forever"),
    (
        "Read minds for 10 minutes a day",
        "Be invisible for 10 minutes a day",
    ),
    ("Be a master chef", "Be a master musician"),
    ("Have a pet dragon", "Have a pet phoenix"),
    ("Live 100 years in the past", "Live 100 years in the future"),
    ("Only watch comedies", "Only watch sci-fi & fantasy"),
    (
        "Sleep 4 hours and feel fully rested",
        "Have zero need for food",
    ),
    ("Win an Olympic gold medal", "Win a Nobel Prize"),
    ("Always have warm socks", "Always have a cool pillow"),
    (
        "Spend a week in total silence",
        "Spend a week without any screens",
    ),
    (
        "Have every movie spoiled forever",
        "Never watch sequels again",
    ),
    (
        "Have a photographic memory",
        "Learn any new skill twice as fast",
    ),
    (
        "Always find $20 in your pocket",
        "Always get the best seat everywhere",
    ),
    ("Fight one horse-sized duck", "Fight 100 duck-sized horses"),
    ("Control the weather", "Control traffic lights"),
    ("Own a private island", "Own a private retro arcade"),
    ("Never lose your keys again", "Never stub your toe again"),
    (
        "Have permanently messy hair",
        "Always wear slightly damp shoes",
    ),
    (
        "Live inside your favorite video game",
        "Live inside your favorite book",
    ),
    (
        "Always smell fresh baked bread",
        "Always smell rain on warm pavement",
    ),
    ("Type at 200 WPM", "Speak like a movie trailer narrator"),
    ("Skip winter every year", "Skip summer every year"),
    (
        "Eat tacos every Tuesday forever",
        "Eat pizza every Friday forever",
    ),
    (
        "Have a tiny personal cloud",
        "Have fireflies follow you at night",
    ),
    ("Never have to do laundry", "Never have to wash dishes"),
    ("Master drawing and painting", "Master coding and robotics"),
    ("Be famous on the internet", "Be quietly rich and anonymous"),
    (
        "Wake up effortlessly at 6 AM",
        "Focus deeply on anything for 4 hours",
    ),
    ("Visit every country on Earth", "Visit the Moon once"),
    ("Only use dark mode forever", "Only use light mode forever"),
    (
        "Find every lost sock in existence",
        "Find the perfect playlist every time",
    ),
    ("Have a lightsaber", "Have a working hoverboard"),
    (
        "Spend a night in a museum",
        "Spend a night in an empty theme park",
    ),
    ("Be able to breathe underwater", "Be able to walk on clouds"),
    ("Always win at board games", "Always win at trivia nights"),
    (
        "Have a talking cat",
        "Have a loyal golden retriever sidekick",
    ),
    (
        "Be the funniest person in the room",
        "Be the wisest person in the room",
    ),
    ("Write a bestselling novel", "Direct a blockbuster film"),
    (
        "Have free streaming forever",
        "Have free concert tickets forever",
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RpsChoice {
    Rock,
    Paper,
    Scissors,
}

impl RpsChoice {
    fn from_str(s: &str) -> Option<Self> {
        match s {
            "rock" => Some(Self::Rock),
            "paper" => Some(Self::Paper),
            "scissors" => Some(Self::Scissors),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Rock => "Rock",
            Self::Paper => "Paper",
            Self::Scissors => "Scissors",
        }
    }

    fn emoji(self) -> &'static str {
        match self {
            Self::Rock => "🪨",
            Self::Paper => "📄",
            Self::Scissors => "✂️",
        }
    }

    fn random() -> Self {
        match rand::thread_rng().gen_range(0..3) {
            0 => Self::Rock,
            1 => Self::Paper,
            _ => Self::Scissors,
        }
    }

    fn beats(self, other: Self) -> Option<bool> {
        if self == other {
            None
        } else {
            Some(matches!(
                (self, other),
                (Self::Rock, Self::Scissors)
                    | (Self::Paper, Self::Rock)
                    | (Self::Scissors, Self::Paper)
            ))
        }
    }
}

#[derive(Debug, Clone)]
struct RpsSession {
    p1_id: String,
    p1_name: String,
    p2_id: Option<String>,
    p2_name: String,
    p1_pick: Option<RpsChoice>,
    p2_pick: Option<RpsChoice>,
    finished: bool,
    updated_at: Instant,
}

#[derive(Debug, Clone)]
struct TttSession {
    p1_id: String,
    p1_name: String,
    p2_id: Option<String>,
    p2_name: String,
    board: [Option<u8>; 9],
    turn: u8,
    winner: Option<u8>,
    win_line: Option<[usize; 3]>,
    finished: bool,
    updated_at: Instant,
}

#[derive(Debug, Clone)]
struct C4Session {
    p1_id: String,
    p1_name: String,
    p2_id: Option<String>,
    p2_name: String,
    board: [[u8; 7]; 6],
    turn: u8,
    winner: Option<u8>,
    finished: bool,
    updated_at: Instant,
}

#[derive(Debug, Clone)]
struct TodSession {
    current_kind: &'static str,
    current_prompt: String,
    updated_at: Instant,
}

#[derive(Debug, Clone)]
struct WyrSession {
    question_idx: usize,
    votes: HashMap<String, u8>,
    updated_at: Instant,
}

#[derive(Debug, Clone)]
struct GuessSession {
    p1_id: String,
    p1_name: String,
    p2_id: Option<String>,
    p2_name: String,
    turn: u8,
    secret: i64,
    max: i64,
    low: i64,
    high: i64,
    attempts: u32,
    last_feedback: String,
    p1_hint_used: bool,
    p2_hint_used: bool,
    finished: bool,
    updated_at: Instant,
}

#[derive(Debug, Clone)]
enum GameSession {
    Rps(RpsSession),
    Ttt(TttSession),
    C4(C4Session),
    Tod(TodSession),
    Wyr(WyrSession),
    Guess(GuessSession),
}

impl GameSession {
    fn updated_at(&self) -> Instant {
        match self {
            Self::Rps(s) => s.updated_at,
            Self::Ttt(s) => s.updated_at,
            Self::C4(s) => s.updated_at,
            Self::Tod(s) => s.updated_at,
            Self::Wyr(s) => s.updated_at,
            Self::Guess(s) => s.updated_at,
        }
    }
}

#[derive(Debug)]
struct GameStore {
    next_id: u64,
    last_pruned: Instant,
    sessions: HashMap<String, GameSession>,
}

impl Default for GameStore {
    fn default() -> Self {
        Self {
            next_id: 0,
            last_pruned: Instant::now(),
            sessions: HashMap::new(),
        }
    }
}

const GAME_PRUNE_INTERVAL: Duration = Duration::from_secs(60);

impl GameStore {
    fn prune_expired(&mut self, now: Instant) {
        self.last_pruned = now;
        self.sessions
            .retain(|_, s| now.duration_since(s.updated_at()) < GAME_TTL);
    }

    fn insert(&mut self, session: GameSession) -> String {
        let now = Instant::now();
        self.prune_expired(now);
        if self.sessions.len() >= MAX_GAMES {
            if let Some(oldest_key) = self
                .sessions
                .iter()
                .min_by_key(|(_, s)| s.updated_at())
                .map(|(k, _)| k.clone())
            {
                self.sessions.remove(&oldest_key);
            }
        }
        self.next_id += 1;
        let id = format!("g{}", self.next_id);
        self.sessions.insert(id.clone(), session);
        id
    }

    fn get_mut(&mut self, id: &str) -> Option<&mut GameSession> {
        let now = Instant::now();
        if now.duration_since(self.last_pruned) >= GAME_PRUNE_INTERVAL {
            self.prune_expired(now);
        }
        if let Some(s) = self.sessions.get(id) {
            if now.duration_since(s.updated_at()) >= GAME_TTL {
                self.sessions.remove(id);
                return None;
            }
        }
        self.sessions.get_mut(id)
    }
}

pub struct GamesService {
    fun_repo: Arc<FunRepo>,
    store: Arc<Mutex<GameStore>>,
    #[allow(dead_code)]
    default_embed_color: u32,
}

impl GamesService {
    pub fn new(fun_repo: Arc<FunRepo>, default_embed_color: u32) -> Self {
        Self {
            fun_repo,
            store: Arc::new(Mutex::new(GameStore::default())),
            default_embed_color,
        }
    }

    fn lock_store(&self) -> std::sync::MutexGuard<'_, GameStore> {
        self.store.lock().unwrap_or_else(|e| e.into_inner())
    }
}

// ---------- Tic-Tac-Toe AI ----------

fn ttt_winner(board: &[Option<u8>; 9]) -> Option<(u8, [usize; 3])> {
    for line in TTT_LINES {
        if let (Some(a), Some(b), Some(c)) = (board[line[0]], board[line[1]], board[line[2]]) {
            if a == b && b == c {
                return Some((a, line));
            }
        }
    }
    None
}

fn ttt_minimax(board: &mut [Option<u8>; 9], current: u8, ai: u8, depth: i32) -> i32 {
    if let Some((w, _)) = ttt_winner(board) {
        return if w == ai { 10 - depth } else { depth - 10 };
    }
    if board.iter().all(Option::is_some) {
        return 0;
    }

    let is_max = current == ai;
    let mut best = if is_max { i32::MIN } else { i32::MAX };
    for i in 0..9 {
        if board[i].is_none() {
            board[i] = Some(current);
            let score = ttt_minimax(board, 1 - current, ai, depth + 1);
            board[i] = None;
            best = if is_max {
                best.max(score)
            } else {
                best.min(score)
            };
        }
    }
    best
}

pub fn ttt_best_move(board: &[Option<u8>; 9], ai: u8) -> Option<usize> {
    let mut copy = *board;
    let mut best_score = i32::MIN;
    let mut best_idx = None;
    for i in 0..9 {
        if copy[i].is_none() {
            copy[i] = Some(ai);
            let score = ttt_minimax(&mut copy, 1 - ai, ai, 0);
            copy[i] = None;
            if score > best_score {
                best_score = score;
                best_idx = Some(i);
            }
        }
    }
    best_idx
}

// ---------- Connect 4 helpers & tactical AI ----------

fn c4_drop_row(board: &[[u8; 7]; 6], col: usize) -> Option<usize> {
    if col >= 7 {
        return None;
    }
    (0..6).rev().find(|&r| board[r][col] == 0)
}

fn c4_check_win(board: &[[u8; 7]; 6], player: u8) -> bool {
    let dirs = [(0isize, 1isize), (1, 0), (1, 1), (-1, 1)];
    for r in 0..6isize {
        for c in 0..7isize {
            if board[r as usize][c as usize] != player {
                continue;
            }
            for (dr, dc) in dirs {
                let mut ok = true;
                for k in 1..4isize {
                    let nr = r + dr * k;
                    let nc = c + dc * k;
                    if !(0..6).contains(&nr)
                        || !(0..7).contains(&nc)
                        || board[nr as usize][nc as usize] != player
                    {
                        ok = false;
                        break;
                    }
                }
                if ok {
                    return true;
                }
            }
        }
    }
    false
}

pub fn c4_best_column(board: &[[u8; 7]; 6], ai: u8) -> Option<usize> {
    let opp = if ai == 1 { 2 } else { 1 };
    let order = [3usize, 2, 4, 1, 5, 0, 6];

    // 1. Immediate winning move
    for &col in &order {
        if let Some(row) = c4_drop_row(board, col) {
            let mut tmp = *board;
            tmp[row][col] = ai;
            if c4_check_win(&tmp, ai) {
                return Some(col);
            }
        }
    }

    // 2. Immediate block against opponent 3-in-a-row
    for &col in &order {
        if let Some(row) = c4_drop_row(board, col) {
            let mut tmp = *board;
            tmp[row][col] = opp;
            if c4_check_win(&tmp, opp) {
                return Some(col);
            }
        }
    }

    // 3. Avoid giving opponent an immediate win directly above our drop; prefer center
    let mut fallback = None;
    for &col in &order {
        if let Some(row) = c4_drop_row(board, col) {
            if fallback.is_none() {
                fallback = Some(col);
            }
            let mut tmp = *board;
            tmp[row][col] = ai;
            let gives_opp_win = if row > 0 {
                tmp[row - 1][col] = opp;
                c4_check_win(&tmp, opp)
            } else {
                false
            };
            if !gives_opp_win {
                return Some(col);
            }
        }
    }

    fallback
}

fn c4_render_board(board: &[[u8; 7]; 6]) -> String {
    let mut out = String::new();
    for row in board {
        for &cell in row {
            out.push_str(match cell {
                1 => "🔴",
                2 => "🟡",
                _ => "⚫",
            });
        }
        out.push('\n');
    }
    out.push_str("1️⃣2️⃣3️⃣4️⃣5️⃣6️⃣7️⃣");
    out
}

fn extract_opponent(interaction: &Interaction) -> Result<Option<(String, String)>, String> {
    let Some(cmd) = interaction.application_command_data() else {
        return Ok(None);
    };
    let Some(opp_id) = cmd.get_user_id("opponent") else {
        return Ok(None);
    };
    let (invoker_id, _, _) = helpers::invoker_info(interaction);
    if opp_id == invoker_id {
        return Err("You cannot challenge yourself!".to_string());
    }
    if let Some(resolved) = cmd.get_resolved_user(opp_id) {
        if resolved.bot {
            return Err(
                "You cannot challenge a bot — omit `opponent` to play against me!".to_string(),
            );
        }
        let name = if !resolved.global_name.trim().is_empty() {
            resolved.global_name.trim().to_string()
        } else {
            resolved.username.trim().to_string()
        };
        return Ok(Some((opp_id.to_string(), name)));
    }
    Ok(Some((opp_id.to_string(), format!("<@{opp_id}>"))))
}

fn opponent_opt() -> CommandOptionDef {
    CommandOptionDef {
        kind: CommandOptionType::User,
        name: "opponent".to_string(),
        description: "Optional friend to challenge (omit to play solo / vs bot)".to_string(),
        required: false,
        ..Default::default()
    }
}

pub fn register_games(router: &Router, svc: Arc<GamesService>) {
    let contexts = Some(helpers::all_contexts());
    let integration_types = Some(helpers::all_installations());

    register_rps(
        router,
        svc.clone(),
        contexts.clone(),
        integration_types.clone(),
    );
    register_ttt(
        router,
        svc.clone(),
        contexts.clone(),
        integration_types.clone(),
    );
    register_c4(
        router,
        svc.clone(),
        contexts.clone(),
        integration_types.clone(),
    );
    register_tod(
        router,
        svc.clone(),
        contexts.clone(),
        integration_types.clone(),
    );
    register_wyr(
        router,
        svc.clone(),
        contexts.clone(),
        integration_types.clone(),
    );
    register_guess(router, svc, contexts, integration_types);
}

// ---------- /rps ----------

fn register_rps(
    router: &Router,
    svc: Arc<GamesService>,
    contexts: Option<Vec<crate::bot::types::InteractionContextType>>,
    integration_types: Option<Vec<crate::bot::types::InstallationContextType>>,
) {
    {
        let svc = svc.clone();
        router.register_command(
            CommandDef {
                name: "rps".to_string(),
                description: "Play Rock-Paper-Scissors vs bot or a friend.".to_string(),
                description_localizations: tr_de_loc(
                    "Bota veya bir arkadaşına karşı Taş-Kağıt-Makas oyna.",
                    "Spiele Schere-Stein-Papier gegen den Bot oder einen Freund.",
                ),
                contexts,
                integration_types,
                options: vec![opponent_opt()],
                ..Default::default()
            },
            0,
            move |client, interaction| {
                let svc = svc.clone();
                Box::pin(async move {
                    let opp = match extract_opponent(&interaction) {
                        Ok(o) => o,
                        Err(msg) => {
                            reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                            return;
                        }
                    };
                    let (p1_id, p1_name, _) = helpers::invoker_info(&interaction);
                    let (p2_id, p2_name) = match opp {
                        Some((id, name)) => (Some(id), name),
                        None => (None, "Bot".to_string()),
                    };
                    let session = RpsSession {
                        p1_id,
                        p1_name,
                        p2_id,
                        p2_name,
                        p1_pick: None,
                        p2_pick: None,
                        finished: false,
                        updated_at: Instant::now(),
                    };
                    let game_id = svc.lock_store().insert(GameSession::Rps(session.clone()));
                    let data = render_rps(&session, &game_id);
                    send_resp(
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

    router.register_component_with_perm(RPS_UI_PREFIX, 0, false, move |client, interaction| {
        let svc = svc.clone();
        Box::pin(async move {
            let Some(comp) = interaction.message_component_data() else {
                return;
            };
            let rest = comp.custom_id.strip_prefix(RPS_UI_PREFIX).unwrap_or("");
            let mut parts = rest.split(':');
            let game_id = parts.next().unwrap_or("");
            let action = parts.next().unwrap_or("");
            let (uid, _, _) = helpers::invoker_info(&interaction);

            enum RpsStep {
                Expired,
                NotParticipant,
                StillInProgress,
                AlreadyFinished,
                AlreadyLocked,
                LockIn {
                    data: InteractionResponseData,
                    confirm: String,
                },
                Reveal {
                    data: InteractionResponseData,
                    outcomes: Vec<(String, GameOutcome)>,
                },
                Rematch(InteractionResponseData),
            }

            let step = {
                let mut store = svc.lock_store();
                match store.get_mut(game_id) {
                    Some(GameSession::Rps(s)) => {
                        let is_p1 = uid == s.p1_id;
                        let is_p2 = s.p2_id.as_deref() == Some(uid.as_str());
                        if !is_p1 && !is_p2 {
                            RpsStep::NotParticipant
                        } else if action == "again" {
                            if !s.finished {
                                RpsStep::StillInProgress
                            } else {
                                s.p1_pick = None;
                                s.p2_pick = None;
                                s.finished = false;
                                s.updated_at = Instant::now();
                                RpsStep::Rematch(render_rps(s, game_id))
                            }
                        } else if s.finished {
                            RpsStep::AlreadyFinished
                        } else if let Some(choice) = RpsChoice::from_str(action) {
                            s.updated_at = Instant::now();
                            if s.p2_id.is_none() {
                                // Vs bot -> instant reveal
                                let bot_pick = RpsChoice::random();
                                s.p1_pick = Some(choice);
                                s.p2_pick = Some(bot_pick);
                                s.finished = true;
                                let outcome = match choice.beats(bot_pick) {
                                    Some(true) => GameOutcome::Win,
                                    Some(false) => GameOutcome::Loss,
                                    None => GameOutcome::Draw,
                                };
                                RpsStep::Reveal {
                                    data: render_rps(s, game_id),
                                    outcomes: vec![(s.p1_id.clone(), outcome)],
                                }
                            } else {
                                // 2-player secret lock-in
                                if is_p1 {
                                    if s.p1_pick.is_some() {
                                        RpsStep::AlreadyLocked
                                    } else {
                                        s.p1_pick = Some(choice);
                                        if let Some(p2_pick) = s.p2_pick {
                                            s.finished = true;
                                            let (o1, o2) = match choice.beats(p2_pick) {
                                                Some(true) => (GameOutcome::Win, GameOutcome::Loss),
                                                Some(false) => {
                                                    (GameOutcome::Loss, GameOutcome::Win)
                                                }
                                                None => (GameOutcome::Draw, GameOutcome::Draw),
                                            };
                                            let mut outcomes = vec![(s.p1_id.clone(), o1)];
                                            if let Some(p2_id) = s.p2_id.clone() {
                                                outcomes.push((p2_id, o2));
                                            }
                                            RpsStep::Reveal {
                                                data: render_rps(s, game_id),
                                                outcomes,
                                            }
                                        } else {
                                            RpsStep::LockIn {
                                                data: render_rps(s, game_id),
                                                confirm: format!(
                                                    "You locked in {} **{}**!",
                                                    choice.emoji(),
                                                    choice.label()
                                                ),
                                            }
                                        }
                                    }
                                } else if s.p2_pick.is_some() {
                                    RpsStep::AlreadyLocked
                                } else {
                                    s.p2_pick = Some(choice);
                                    if let Some(p1_pick) = s.p1_pick {
                                        s.finished = true;
                                        let (o1, o2) = match p1_pick.beats(choice) {
                                            Some(true) => (GameOutcome::Win, GameOutcome::Loss),
                                            Some(false) => (GameOutcome::Loss, GameOutcome::Win),
                                            None => (GameOutcome::Draw, GameOutcome::Draw),
                                        };
                                        let mut outcomes = vec![(s.p1_id.clone(), o1)];
                                        if let Some(p2_id) = s.p2_id.clone() {
                                            outcomes.push((p2_id, o2));
                                        }
                                        RpsStep::Reveal {
                                            data: render_rps(s, game_id),
                                            outcomes,
                                        }
                                    } else {
                                        RpsStep::LockIn {
                                            data: render_rps(s, game_id),
                                            confirm: format!(
                                                "You locked in {} **{}**!",
                                                choice.emoji(),
                                                choice.label()
                                            ),
                                        }
                                    }
                                }
                            }
                        } else {
                            RpsStep::Expired
                        }
                    }
                    _ => RpsStep::Expired,
                }
            };

            match step {
                RpsStep::Expired => {
                    reply_ephemeral(client.as_ref(), &interaction, "This RPS game expired.").await;
                }
                RpsStep::NotParticipant => {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        "You are not a player in this match.",
                    )
                    .await;
                }
                RpsStep::StillInProgress => {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        "This match is still in progress.",
                    )
                    .await;
                }
                RpsStep::AlreadyFinished => {
                    reply_ephemeral(client.as_ref(), &interaction, "This match is already over.")
                        .await;
                }
                RpsStep::AlreadyLocked => {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        "You already locked in your choice!",
                    )
                    .await;
                }
                RpsStep::LockIn { data, confirm } => {
                    send_resp(
                        client.as_ref(),
                        &interaction,
                        InteractionResponseType::UpdateMessage,
                        data,
                    )
                    .await;
                    send_ephemeral_followup(client.as_ref(), &interaction, &confirm).await;
                }
                RpsStep::Reveal { data, outcomes } => {
                    send_resp(
                        client.as_ref(),
                        &interaction,
                        InteractionResponseType::UpdateMessage,
                        data,
                    )
                    .await;
                    for (user_id, outcome) in outcomes {
                        if let Err(err) = svc
                            .fun_repo
                            .record_game_outcome(&user_id, "rps", outcome)
                            .await
                        {
                            error!(error = %err, "failed to record rps outcome");
                        }
                    }
                }
                RpsStep::Rematch(data) => {
                    send_resp(
                        client.as_ref(),
                        &interaction,
                        InteractionResponseType::UpdateMessage,
                        data,
                    )
                    .await;
                }
            }
        })
    });
}

fn render_rps(s: &RpsSession, game_id: &str) -> InteractionResponseData {
    if !s.finished {
        let desc = if s.p2_id.is_none() {
            format!("**{}** vs **Bot**\n\nPick your move below!", s.p1_name)
        } else {
            let p1_status = if s.p1_pick.is_some() {
                "Locked ✅"
            } else {
                "Waiting..."
            };
            let p2_status = if s.p2_pick.is_some() {
                "Locked ✅"
            } else {
                "Waiting..."
            };
            format!(
                "**{}** vs **{}**\n\n• **{}**: {p1_status}\n• **{}**: {p2_status}\n\nChoices stay secret until both players lock in!",
                s.p1_name, s.p2_name, s.p1_name, s.p2_name
            )
        };
        return InteractionResponseData {
            embeds: vec![Embed {
                title: "✊✋✌️ Rock-Paper-Scissors".to_string(),
                description: desc,
                color: Some(COLOR_NEUTRAL),
                ..Default::default()
            }],
            components: vec![ActionRow {
                components: vec![
                    Component::Button {
                        custom_id: format!("{RPS_UI_PREFIX}{game_id}:rock"),
                        label: "Rock".to_string(),
                        style: ButtonStyle::Primary,
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{RPS_UI_PREFIX}{game_id}:paper"),
                        label: "Paper".to_string(),
                        style: ButtonStyle::Primary,
                        disabled: false,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{RPS_UI_PREFIX}{game_id}:scissors"),
                        label: "Scissors".to_string(),
                        style: ButtonStyle::Primary,
                        disabled: false,
                        url: None,
                    },
                ],
            }],
            ..Default::default()
        };
    }

    let p1 = s.p1_pick.unwrap_or(RpsChoice::Rock);
    let p2 = s.p2_pick.unwrap_or(RpsChoice::Rock);
    let (result_line, color) = match p1.beats(p2) {
        Some(true) => (format!("🏆 **{} wins!**", s.p1_name), COLOR_WIN),
        Some(false) => (
            format!("🏆 **{} wins!**", s.p2_name),
            if s.p2_id.is_none() {
                COLOR_LOSS
            } else {
                COLOR_WIN
            },
        ),
        None => ("🤝 **It's a draw!**".to_string(), COLOR_ACTIVE),
    };
    let again_label = if s.p2_id.is_some() {
        "Rematch"
    } else {
        "Play Again"
    };

    InteractionResponseData {
        embeds: vec![Embed {
            title: "✊✋✌️ Rock-Paper-Scissors — Reveal!".to_string(),
            description: format!(
                "• **{}**: {} **{}**\n• **{}**: {} **{}**\n\n{result_line}",
                s.p1_name,
                p1.emoji(),
                p1.label(),
                s.p2_name,
                p2.emoji(),
                p2.label(),
            ),
            color: Some(color),
            ..Default::default()
        }],
        components: vec![ActionRow {
            components: vec![Component::Button {
                custom_id: format!("{RPS_UI_PREFIX}{game_id}:again"),
                label: again_label.to_string(),
                style: ButtonStyle::Success,
                disabled: false,
                url: None,
            }],
        }],
        ..Default::default()
    }
}

// ---------- /tictactoe ----------

fn register_ttt(
    router: &Router,
    svc: Arc<GamesService>,
    contexts: Option<Vec<crate::bot::types::InteractionContextType>>,
    integration_types: Option<Vec<crate::bot::types::InstallationContextType>>,
) {
    {
        let svc = svc.clone();
        router.register_command(
            CommandDef {
                name: "tictactoe".to_string(),
                description: "Play Tic-Tac-Toe vs smart AI or a friend.".to_string(),
                description_localizations: tr_de_loc(
                    "Yapay zekâya veya bir arkadaşına karşı XOX oyna.",
                    "Spiele Tic-Tac-Toe gegen die KI oder einen Freund.",
                ),
                contexts,
                integration_types,
                options: vec![opponent_opt()],
                ..Default::default()
            },
            0,
            move |client, interaction| {
                let svc = svc.clone();
                Box::pin(async move {
                    let opp = match extract_opponent(&interaction) {
                        Ok(o) => o,
                        Err(msg) => {
                            reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                            return;
                        }
                    };
                    let (p1_id, p1_name, _) = helpers::invoker_info(&interaction);
                    let (p2_id, p2_name) = match opp {
                        Some((id, name)) => (Some(id), name),
                        None => (None, "AI".to_string()),
                    };
                    let session = TttSession {
                        p1_id,
                        p1_name,
                        p2_id,
                        p2_name,
                        board: [None; 9],
                        turn: 0,
                        winner: None,
                        win_line: None,
                        finished: false,
                        updated_at: Instant::now(),
                    };
                    let game_id = svc.lock_store().insert(GameSession::Ttt(session.clone()));
                    let data = render_ttt(&session, &game_id);
                    send_resp(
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

    router.register_component_with_perm(TTT_UI_PREFIX, 0, false, move |client, interaction| {
        let svc = svc.clone();
        Box::pin(async move {
            let Some(comp) = interaction.message_component_data() else {
                return;
            };
            let rest = comp.custom_id.strip_prefix(TTT_UI_PREFIX).unwrap_or("");
            let mut parts = rest.split(':');
            let game_id = parts.next().unwrap_or("");
            let action = parts.next().unwrap_or("");
            let (uid, _, _) = helpers::invoker_info(&interaction);

            enum TttStep {
                Expired,
                Err(&'static str),
                Update {
                    data: InteractionResponseData,
                    outcomes: Vec<(String, GameOutcome)>,
                },
            }

            let step = {
                let mut store = svc.lock_store();
                match store.get_mut(game_id) {
                    Some(GameSession::Ttt(s)) => {
                        let is_p1 = uid == s.p1_id;
                        let is_p2 = s.p2_id.as_deref() == Some(uid.as_str());
                        if !is_p1 && !is_p2 {
                            TttStep::Err("You are not a player in this game.")
                        } else if action == "again" {
                            if !s.finished {
                                TttStep::Err("This game is still in progress.")
                            } else {
                                s.board = [None; 9];
                                s.turn = 0;
                                s.winner = None;
                                s.win_line = None;
                                s.finished = false;
                                s.updated_at = Instant::now();
                                TttStep::Update {
                                    data: render_ttt(s, game_id),
                                    outcomes: vec![],
                                }
                            }
                        } else if s.finished {
                            TttStep::Err("This game is already finished.")
                        } else if action == "resign" {
                            let loser = if is_p1 { 0 } else { 1 };
                            let winner = 1 - loser;
                            s.winner = Some(winner);
                            s.finished = true;
                            s.updated_at = Instant::now();
                            let outcomes = ttt_outcomes(s);
                            TttStep::Update {
                                data: render_ttt(s, game_id),
                                outcomes,
                            }
                        } else if let Ok(idx) = action.parse::<usize>() {
                            if idx >= 9 {
                                TttStep::Err("Invalid board cell.")
                            } else {
                                let expected_uid = if s.turn == 0 {
                                    Some(s.p1_id.as_str())
                                } else {
                                    s.p2_id.as_deref()
                                };
                                if expected_uid != Some(uid.as_str()) {
                                    TttStep::Err("It's not your turn!")
                                } else if s.board[idx].is_some() {
                                    TttStep::Err("That cell is already taken.")
                                } else {
                                    s.board[idx] = Some(s.turn);
                                    s.updated_at = Instant::now();
                                    if let Some((w, line)) = ttt_winner(&s.board) {
                                        s.winner = Some(w);
                                        s.win_line = Some(line);
                                        s.finished = true;
                                        let outcomes = ttt_outcomes(s);
                                        TttStep::Update {
                                            data: render_ttt(s, game_id),
                                            outcomes,
                                        }
                                    } else if s.board.iter().all(Option::is_some) {
                                        s.finished = true;
                                        let outcomes = ttt_outcomes(s);
                                        TttStep::Update {
                                            data: render_ttt(s, game_id),
                                            outcomes,
                                        }
                                    } else {
                                        s.turn = 1 - s.turn;
                                        if s.p2_id.is_none() && s.turn == 1 {
                                            if let Some(ai_idx) = ttt_best_move(&s.board, 1) {
                                                s.board[ai_idx] = Some(1);
                                                if let Some((w, line)) = ttt_winner(&s.board) {
                                                    s.winner = Some(w);
                                                    s.win_line = Some(line);
                                                    s.finished = true;
                                                } else if s.board.iter().all(Option::is_some) {
                                                    s.finished = true;
                                                } else {
                                                    s.turn = 0;
                                                }
                                            }
                                        }
                                        let outcomes =
                                            if s.finished { ttt_outcomes(s) } else { vec![] };
                                        TttStep::Update {
                                            data: render_ttt(s, game_id),
                                            outcomes,
                                        }
                                    }
                                }
                            }
                        } else {
                            TttStep::Err("Unknown action.")
                        }
                    }
                    _ => TttStep::Expired,
                }
            };

            match step {
                TttStep::Expired => {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        "This Tic-Tac-Toe game expired.",
                    )
                    .await;
                }
                TttStep::Err(msg) => {
                    reply_ephemeral(client.as_ref(), &interaction, msg).await;
                }
                TttStep::Update { data, outcomes } => {
                    for (user_id, outcome) in outcomes {
                        if let Err(err) = svc
                            .fun_repo
                            .record_game_outcome(&user_id, "tictactoe", outcome)
                            .await
                        {
                            error!(error = %err, "failed to record tictactoe outcome");
                        }
                    }
                    send_resp(
                        client.as_ref(),
                        &interaction,
                        InteractionResponseType::UpdateMessage,
                        data,
                    )
                    .await;
                }
            }
        })
    });
}

fn ttt_outcomes(s: &TttSession) -> Vec<(String, GameOutcome)> {
    let (o1, o2) = match s.winner {
        Some(0) => (GameOutcome::Win, GameOutcome::Loss),
        Some(1) => (GameOutcome::Loss, GameOutcome::Win),
        _ => (GameOutcome::Draw, GameOutcome::Draw),
    };
    let mut out = vec![(s.p1_id.clone(), o1)];
    if let Some(ref p2) = s.p2_id {
        out.push((p2.clone(), o2));
    }
    out
}

fn render_ttt(s: &TttSession, game_id: &str) -> InteractionResponseData {
    let (status, color) = if s.finished {
        match s.winner {
            Some(0) => (format!("🏆 **{} (X) wins!**", s.p1_name), COLOR_WIN),
            Some(1) => (
                format!("🏆 **{} (O) wins!**", s.p2_name),
                if s.p2_id.is_none() {
                    COLOR_LOSS
                } else {
                    COLOR_WIN
                },
            ),
            _ => ("🤝 **It's a draw!**".to_string(), COLOR_ACTIVE),
        }
    } else {
        let turn_name = if s.turn == 0 {
            format!("{} (X)", s.p1_name)
        } else {
            format!("{} (O)", s.p2_name)
        };
        (format!("Turn: **{turn_name}**"), COLOR_NEUTRAL)
    };

    let mut rows = Vec::with_capacity(4);
    for r in 0..3 {
        let mut btns = Vec::with_capacity(3);
        for c in 0..3 {
            let idx = r * 3 + c;
            let in_win = s.win_line.is_some_and(|l| l.contains(&idx));
            let (label, base_style) = match s.board[idx] {
                Some(0) => ("X", ButtonStyle::Primary),
                Some(1) => ("O", ButtonStyle::Danger),
                _ => ("\u{200b}·\u{200b}", ButtonStyle::Secondary),
            };
            let style = if in_win {
                ButtonStyle::Success
            } else {
                base_style
            };
            btns.push(Component::Button {
                custom_id: format!("{TTT_UI_PREFIX}{game_id}:{idx}"),
                label: label.to_string(),
                style,
                disabled: s.finished || s.board[idx].is_some(),
                url: None,
            });
        }
        rows.push(ActionRow { components: btns });
    }

    let mut controls = Vec::new();
    if !s.finished {
        controls.push(Component::Button {
            custom_id: format!("{TTT_UI_PREFIX}{game_id}:resign"),
            label: "Resign".to_string(),
            style: ButtonStyle::Danger,
            disabled: false,
            url: None,
        });
    } else {
        controls.push(Component::Button {
            custom_id: format!("{TTT_UI_PREFIX}{game_id}:again"),
            label: "Play Again".to_string(),
            style: ButtonStyle::Success,
            disabled: false,
            url: None,
        });
    }
    rows.push(ActionRow {
        components: controls,
    });

    InteractionResponseData {
        embeds: vec![Embed {
            title: "⭕ Tic-Tac-Toe".to_string(),
            description: format!("**{}** (X) vs **{}** (O)\n\n{status}", s.p1_name, s.p2_name),
            color: Some(color),
            ..Default::default()
        }],
        components: rows,
        ..Default::default()
    }
}

// ---------- /connect4 ----------

fn register_c4(
    router: &Router,
    svc: Arc<GamesService>,
    contexts: Option<Vec<crate::bot::types::InteractionContextType>>,
    integration_types: Option<Vec<crate::bot::types::InstallationContextType>>,
) {
    {
        let svc = svc.clone();
        router.register_command(
            CommandDef {
                name: "connect4".to_string(),
                description: "Play Connect 4 vs tactical AI or a friend.".to_string(),
                description_localizations: tr_de_loc(
                    "Yapay zekâya veya bir arkadaşına karşı Connect 4 oyna.",
                    "Spiele Vier Gewinnt gegen die KI oder einen Freund.",
                ),
                contexts,
                integration_types,
                options: vec![opponent_opt()],
                ..Default::default()
            },
            0,
            move |client, interaction| {
                let svc = svc.clone();
                Box::pin(async move {
                    let opp = match extract_opponent(&interaction) {
                        Ok(o) => o,
                        Err(msg) => {
                            reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                            return;
                        }
                    };
                    let (p1_id, p1_name, _) = helpers::invoker_info(&interaction);
                    let (p2_id, p2_name) = match opp {
                        Some((id, name)) => (Some(id), name),
                        None => (None, "AI".to_string()),
                    };
                    let session = C4Session {
                        p1_id,
                        p1_name,
                        p2_id,
                        p2_name,
                        board: [[0u8; 7]; 6],
                        turn: 1,
                        winner: None,
                        finished: false,
                        updated_at: Instant::now(),
                    };
                    let game_id = svc.lock_store().insert(GameSession::C4(session.clone()));
                    let data = render_c4(&session, &game_id);
                    send_resp(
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

    router.register_component_with_perm(C4_UI_PREFIX, 0, false, move |client, interaction| {
        let svc = svc.clone();
        Box::pin(async move {
            let Some(comp) = interaction.message_component_data() else {
                return;
            };
            let rest = comp.custom_id.strip_prefix(C4_UI_PREFIX).unwrap_or("");
            let mut parts = rest.split(':');
            let game_id = parts.next().unwrap_or("");
            let action = parts.next().unwrap_or("");
            let (uid, _, _) = helpers::invoker_info(&interaction);

            enum C4Step {
                Expired,
                Err(&'static str),
                Update {
                    data: InteractionResponseData,
                    outcomes: Vec<(String, GameOutcome)>,
                },
            }

            let step = {
                let mut store = svc.lock_store();
                match store.get_mut(game_id) {
                    Some(GameSession::C4(s)) => {
                        let is_p1 = uid == s.p1_id;
                        let is_p2 = s.p2_id.as_deref() == Some(uid.as_str());
                        if !is_p1 && !is_p2 {
                            C4Step::Err("You are not a player in this game.")
                        } else if action == "again" {
                            if !s.finished {
                                C4Step::Err("This game is still in progress.")
                            } else {
                                s.board = [[0u8; 7]; 6];
                                s.turn = 1;
                                s.winner = None;
                                s.finished = false;
                                s.updated_at = Instant::now();
                                C4Step::Update {
                                    data: render_c4(s, game_id),
                                    outcomes: vec![],
                                }
                            }
                        } else if s.finished {
                            C4Step::Err("This game is already finished.")
                        } else if action == "resign" {
                            let winner = if is_p1 { 2 } else { 1 };
                            s.winner = Some(winner);
                            s.finished = true;
                            s.updated_at = Instant::now();
                            let outcomes = c4_outcomes(s);
                            C4Step::Update {
                                data: render_c4(s, game_id),
                                outcomes,
                            }
                        } else if let Ok(col) = action.parse::<usize>() {
                            if col >= 7 {
                                C4Step::Err("Invalid column.")
                            } else {
                                let expected_uid = if s.turn == 1 {
                                    Some(s.p1_id.as_str())
                                } else {
                                    s.p2_id.as_deref()
                                };
                                if expected_uid != Some(uid.as_str()) {
                                    C4Step::Err("It's not your turn!")
                                } else if let Some(row) = c4_drop_row(&s.board, col) {
                                    s.board[row][col] = s.turn;
                                    s.updated_at = Instant::now();
                                    if c4_check_win(&s.board, s.turn) {
                                        s.winner = Some(s.turn);
                                        s.finished = true;
                                    } else if (0..7).all(|c| s.board[0][c] != 0) {
                                        s.finished = true;
                                    } else {
                                        s.turn = if s.turn == 1 { 2 } else { 1 };
                                        if s.p2_id.is_none() && s.turn == 2 {
                                            if let Some(ai_col) = c4_best_column(&s.board, 2) {
                                                if let Some(ai_row) = c4_drop_row(&s.board, ai_col)
                                                {
                                                    s.board[ai_row][ai_col] = 2;
                                                    if c4_check_win(&s.board, 2) {
                                                        s.winner = Some(2);
                                                        s.finished = true;
                                                    } else if (0..7).all(|c| s.board[0][c] != 0) {
                                                        s.finished = true;
                                                    } else {
                                                        s.turn = 1;
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    let outcomes = if s.finished { c4_outcomes(s) } else { vec![] };
                                    C4Step::Update {
                                        data: render_c4(s, game_id),
                                        outcomes,
                                    }
                                } else {
                                    C4Step::Err("That column is full!")
                                }
                            }
                        } else {
                            C4Step::Err("Invalid column.")
                        }
                    }
                    _ => C4Step::Expired,
                }
            };

            match step {
                C4Step::Expired => {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        "This Connect 4 game expired.",
                    )
                    .await;
                }
                C4Step::Err(msg) => {
                    reply_ephemeral(client.as_ref(), &interaction, msg).await;
                }
                C4Step::Update { data, outcomes } => {
                    for (user_id, outcome) in outcomes {
                        if let Err(err) = svc
                            .fun_repo
                            .record_game_outcome(&user_id, "connect4", outcome)
                            .await
                        {
                            error!(error = %err, "failed to record connect4 outcome");
                        }
                    }
                    send_resp(
                        client.as_ref(),
                        &interaction,
                        InteractionResponseType::UpdateMessage,
                        data,
                    )
                    .await;
                }
            }
        })
    });
}

fn c4_outcomes(s: &C4Session) -> Vec<(String, GameOutcome)> {
    let (o1, o2) = match s.winner {
        Some(1) => (GameOutcome::Win, GameOutcome::Loss),
        Some(2) => (GameOutcome::Loss, GameOutcome::Win),
        _ => (GameOutcome::Draw, GameOutcome::Draw),
    };
    let mut out = vec![(s.p1_id.clone(), o1)];
    if let Some(ref p2) = s.p2_id {
        out.push((p2.clone(), o2));
    }
    out
}

fn render_c4(s: &C4Session, game_id: &str) -> InteractionResponseData {
    let (status, color) = if s.finished {
        match s.winner {
            Some(1) => (format!("🏆 **🔴 {} wins!**", s.p1_name), COLOR_WIN),
            Some(2) => (
                format!("🏆 **🟡 {} wins!**", s.p2_name),
                if s.p2_id.is_none() {
                    COLOR_LOSS
                } else {
                    COLOR_WIN
                },
            ),
            _ => ("🤝 **It's a draw!**".to_string(), COLOR_ACTIVE),
        }
    } else {
        let turn_text = if s.turn == 1 {
            format!("🔴 {}", s.p1_name)
        } else {
            format!("🟡 {}", s.p2_name)
        };
        (format!("Turn: **{turn_text}**"), COLOR_NEUTRAL)
    };

    let board_text = c4_render_board(&s.board);
    let col_btn = |col: usize| Component::Button {
        custom_id: format!("{C4_UI_PREFIX}{game_id}:{col}"),
        label: format!("{}", col + 1),
        style: ButtonStyle::Primary,
        disabled: s.finished || s.board[0][col] != 0,
        url: None,
    };
    let end_btn = if s.finished {
        Component::Button {
            custom_id: format!("{C4_UI_PREFIX}{game_id}:again"),
            label: "Play Again".to_string(),
            style: ButtonStyle::Success,
            disabled: false,
            url: None,
        }
    } else {
        Component::Button {
            custom_id: format!("{C4_UI_PREFIX}{game_id}:resign"),
            label: "Resign".to_string(),
            style: ButtonStyle::Danger,
            disabled: false,
            url: None,
        }
    };

    InteractionResponseData {
        embeds: vec![Embed {
            title: "🔴🟡 Connect 4".to_string(),
            description: format!(
                "**{}** (🔴) vs **{}** (🟡)\n{status}\n\n{board_text}",
                s.p1_name, s.p2_name
            ),
            color: Some(color),
            ..Default::default()
        }],
        components: vec![
            ActionRow {
                components: vec![col_btn(0), col_btn(1), col_btn(2), col_btn(3)],
            },
            ActionRow {
                components: vec![col_btn(4), col_btn(5), col_btn(6), end_btn],
            },
        ],
        ..Default::default()
    }
}

// ---------- /truthordare ----------

fn register_tod(
    router: &Router,
    svc: Arc<GamesService>,
    contexts: Option<Vec<crate::bot::types::InteractionContextType>>,
    integration_types: Option<Vec<crate::bot::types::InstallationContextType>>,
) {
    {
        let svc = svc.clone();
        router.register_command(
            CommandDef {
                name: "truthordare".to_string(),
                description: "Play SFW Truth or Dare with interactive buttons.".to_string(),
                description_localizations: tr_de_loc(
                    "Etkileşimli düğmelerle Doğruluk mu Cesaret mi oyna.",
                    "Spiele Wahrheit oder Pflicht mit interaktiven Buttons.",
                ),
                contexts,
                integration_types,
                ..Default::default()
            },
            0,
            move |client, interaction| {
                let svc = svc.clone();
                Box::pin(async move {
                    let (kind, prompt) = pick_tod("random");
                    let session = TodSession {
                        current_kind: kind,
                        current_prompt: prompt.to_string(),
                        updated_at: Instant::now(),
                    };
                    let game_id = svc.lock_store().insert(GameSession::Tod(session.clone()));
                    let data = render_tod(&session, &game_id, &interaction);
                    send_resp(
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

    router.register_component_with_perm(TOD_UI_PREFIX, 0, false, move |client, interaction| {
        let svc = svc.clone();
        Box::pin(async move {
            let Some(comp) = interaction.message_component_data() else {
                return;
            };
            let rest = comp.custom_id.strip_prefix(TOD_UI_PREFIX).unwrap_or("");
            let mut parts = rest.split(':');
            let game_id = parts.next().unwrap_or("");
            let action = parts.next().unwrap_or("random");

            let updated = {
                let mut store = svc.lock_store();
                if let Some(GameSession::Tod(s)) = store.get_mut(game_id) {
                    let (kind, prompt) = pick_tod(action);
                    s.current_kind = kind;
                    s.current_prompt = prompt.to_string();
                    s.updated_at = Instant::now();
                    Some(render_tod(s, game_id, &interaction))
                } else {
                    None
                }
            };

            match updated {
                Some(data) => {
                    send_resp(
                        client.as_ref(),
                        &interaction,
                        InteractionResponseType::UpdateMessage,
                        data,
                    )
                    .await;
                }
                None => {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        "This Truth or Dare session expired.",
                    )
                    .await;
                }
            }
        })
    });
}

fn pick_tod(action: &str) -> (&'static str, &'static str) {
    let mut rng = rand::thread_rng();
    let kind = match action {
        "truth" => "Truth",
        "dare" => "Dare",
        "pass" => "Pass",
        _ => {
            if rng.gen_bool(0.5) {
                "Truth"
            } else {
                "Dare"
            }
        }
    };
    let prompt = match kind {
        "Truth" => TRUTHS[rng.gen_range(0..TRUTHS.len())],
        "Dare" => DARES[rng.gen_range(0..DARES.len())],
        _ => "Passed! Ready for the next Truth or Dare?",
    };
    (kind, prompt)
}

fn render_tod(s: &TodSession, game_id: &str, interaction: &Interaction) -> InteractionResponseData {
    let (_, name, _) = helpers::invoker_info(interaction);
    let color = match s.current_kind {
        "Truth" => COLOR_NEUTRAL,
        "Dare" => COLOR_ACTIVE,
        _ => COLOR_LOSS,
    };
    InteractionResponseData {
        embeds: vec![Embed {
            title: format!("🎭 Truth or Dare — {}", s.current_kind),
            description: s.current_prompt.clone(),
            color: Some(color),
            footer: Some(EmbedFooter {
                text: format!("Picked by {name}"),
                icon_url: String::new(),
            }),
            ..Default::default()
        }],
        components: vec![ActionRow {
            components: vec![
                Component::Button {
                    custom_id: format!("{TOD_UI_PREFIX}{game_id}:truth"),
                    label: "Truth".to_string(),
                    style: ButtonStyle::Primary,
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    custom_id: format!("{TOD_UI_PREFIX}{game_id}:dare"),
                    label: "Dare".to_string(),
                    style: ButtonStyle::Danger,
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    custom_id: format!("{TOD_UI_PREFIX}{game_id}:random"),
                    label: "Random".to_string(),
                    style: ButtonStyle::Success,
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    custom_id: format!("{TOD_UI_PREFIX}{game_id}:pass"),
                    label: "Pass".to_string(),
                    style: ButtonStyle::Secondary,
                    disabled: false,
                    url: None,
                },
            ],
        }],
        ..Default::default()
    }
}

// ---------- /wouldyourather ----------

fn register_wyr(
    router: &Router,
    svc: Arc<GamesService>,
    contexts: Option<Vec<crate::bot::types::InteractionContextType>>,
    integration_types: Option<Vec<crate::bot::types::InstallationContextType>>,
) {
    {
        let svc = svc.clone();
        router.register_command(
            CommandDef {
                name: "wouldyourather".to_string(),
                description: "Vote on a Would You Rather dilemma with live results.".to_string(),
                description_localizations: tr_de_loc(
                    "Canlı sonuçlu Hangisini Tercih Edersin oylamasına katıl.",
                    "Nimm an einer Würdest-du-eher-Abstimmung mit Live-Ergebnissen teil.",
                ),
                contexts,
                integration_types,
                ..Default::default()
            },
            0,
            move |client, interaction| {
                let svc = svc.clone();
                Box::pin(async move {
                    let idx = rand::thread_rng().gen_range(0..WYR_QUESTIONS.len());
                    let session = WyrSession {
                        question_idx: idx,
                        votes: HashMap::new(),
                        updated_at: Instant::now(),
                    };
                    let game_id = svc.lock_store().insert(GameSession::Wyr(session.clone()));
                    let data = render_wyr(&session, &game_id);
                    send_resp(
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

    router.register_component_with_perm(WYR_UI_PREFIX, 0, false, move |client, interaction| {
        let svc = svc.clone();
        Box::pin(async move {
            let Some(comp) = interaction.message_component_data() else {
                return;
            };
            let rest = comp.custom_id.strip_prefix(WYR_UI_PREFIX).unwrap_or("");
            let mut parts = rest.split(':');
            let game_id = parts.next().unwrap_or("");
            let action = parts.next().unwrap_or("");
            let (uid, _, _) = helpers::invoker_info(&interaction);

            let updated = {
                let mut store = svc.lock_store();
                if let Some(GameSession::Wyr(s)) = store.get_mut(game_id) {
                    s.updated_at = Instant::now();
                    match action {
                        "a" => {
                            s.votes.insert(uid, 0);
                        }
                        "b" => {
                            s.votes.insert(uid, 1);
                        }
                        "new" => {
                            let mut next = rand::thread_rng().gen_range(0..WYR_QUESTIONS.len());
                            if next == s.question_idx && WYR_QUESTIONS.len() > 1 {
                                next = (next + 1) % WYR_QUESTIONS.len();
                            }
                            s.question_idx = next;
                            s.votes.clear();
                        }
                        _ => {}
                    }
                    Some(render_wyr(s, game_id))
                } else {
                    None
                }
            };

            match updated {
                Some(data) => {
                    send_resp(
                        client.as_ref(),
                        &interaction,
                        InteractionResponseType::UpdateMessage,
                        data,
                    )
                    .await;
                }
                None => {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        "This Would You Rather poll expired.",
                    )
                    .await;
                }
            }
        })
    });
}

fn vote_word(n: usize) -> &'static str {
    if n == 1 {
        "vote"
    } else {
        "votes"
    }
}

fn render_wyr(s: &WyrSession, game_id: &str) -> InteractionResponseData {
    let (opt_a, opt_b) = WYR_QUESTIONS[s.question_idx];
    let votes_a = s.votes.values().filter(|&&v| v == 0).count();
    let votes_b = s.votes.values().filter(|&&v| v == 1).count();
    let total = votes_a + votes_b;
    let pct_a = (votes_a * 100 + total / 2).checked_div(total).unwrap_or(0) as u8;
    let pct_b = if total == 0 {
        0
    } else {
        100u8.saturating_sub(pct_a)
    };
    let bar_a = helpers::progress_bar(pct_a, 10);
    let bar_b = helpers::progress_bar(pct_b, 10);

    InteractionResponseData {
        embeds: vec![Embed {
            title: "🤔 Would You Rather...".to_string(),
            description: format!(
                "**🅰️ {opt_a}**\n`{bar_a}` **{pct_a}%** ({votes_a} {})\n\n\
                 **🅱️ {opt_b}**\n`{bar_b}` **{pct_b}%** ({votes_b} {})",
                vote_word(votes_a),
                vote_word(votes_b),
            ),
            color: Some(COLOR_NEUTRAL),
            footer: Some(EmbedFooter {
                text: format!("Total: {total} {}", vote_word(total)),
                icon_url: String::new(),
            }),
            ..Default::default()
        }],
        components: vec![ActionRow {
            components: vec![
                Component::Button {
                    custom_id: format!("{WYR_UI_PREFIX}{game_id}:a"),
                    label: "Option A".to_string(),
                    style: ButtonStyle::Primary,
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    custom_id: format!("{WYR_UI_PREFIX}{game_id}:b"),
                    label: "Option B".to_string(),
                    style: ButtonStyle::Danger,
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    custom_id: format!("{WYR_UI_PREFIX}{game_id}:new"),
                    label: "New Question".to_string(),
                    style: ButtonStyle::Secondary,
                    disabled: false,
                    url: None,
                },
            ],
        }],
        ..Default::default()
    }
}

// ---------- /guess ----------

fn register_guess(
    router: &Router,
    svc: Arc<GamesService>,
    contexts: Option<Vec<crate::bot::types::InteractionContextType>>,
    integration_types: Option<Vec<crate::bot::types::InstallationContextType>>,
) {
    {
        let svc = svc.clone();
        router.register_command(
            CommandDef {
                name: "guess".to_string(),
                description: "Guess the secret number solo or in a 2-player race.".to_string(),
                description_localizations: tr_de_loc(
                    "Gizli sayıyı tek başına veya 2 oyunculu yarışta tahmin et.",
                    "Errate die geheime Zahl allein oder im 2-Spieler-Duell.",
                ),
                contexts,
                integration_types,
                options: vec![
                    opponent_opt(),
                    CommandOptionDef {
                        kind: CommandOptionType::Integer,
                        name: "max".to_string(),
                        description: "Maximum secret number (10-1000, default 100)".to_string(),
                        required: false,
                        min_value: Some(10),
                        max_value: Some(1000),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            0,
            move |client, interaction| {
                let svc = svc.clone();
                Box::pin(async move {
                    let opp = match extract_opponent(&interaction) {
                        Ok(o) => o,
                        Err(msg) => {
                            reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                            return;
                        }
                    };
                    let max = interaction
                        .application_command_data()
                        .and_then(|d| d.get_int("max"))
                        .unwrap_or(100)
                        .clamp(10, 1000);
                    let (p1_id, p1_name, _) = helpers::invoker_info(&interaction);
                    let (p2_id, p2_name) = match opp {
                        Some((id, name)) => (Some(id), name),
                        None => (None, String::new()),
                    };
                    let secret = rand::thread_rng().gen_range(1..=max);
                    let session = GuessSession {
                        p1_id,
                        p1_name,
                        p2_id,
                        p2_name,
                        turn: 0,
                        secret,
                        max,
                        low: 1,
                        high: max,
                        attempts: 0,
                        last_feedback: "Submit your first guess!".to_string(),
                        p1_hint_used: false,
                        p2_hint_used: false,
                        finished: false,
                        updated_at: Instant::now(),
                    };
                    let game_id = svc.lock_store().insert(GameSession::Guess(session.clone()));
                    let data = render_guess(&session, &game_id);
                    send_resp(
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
        router.register_component_with_perm(GUESS_UI_PREFIX, 0, false, move |client, interaction| {
            let svc = svc.clone();
            Box::pin(async move {
                let Some(comp) = interaction.message_component_data() else {
                    return;
                };
                let rest = comp.custom_id.strip_prefix(GUESS_UI_PREFIX).unwrap_or("");
                let mut parts = rest.split(':');
                let game_id = parts.next().unwrap_or("");
                let action = parts.next().unwrap_or("");
                let (uid, _, _) = helpers::invoker_info(&interaction);

                enum GuessBtnStep {
                    Expired,
                    Err(&'static str),
                    OpenModal { custom_id: String, max: i64 },
                    Hint(String),
                    Update {
                        data: InteractionResponseData,
                        outcomes: Vec<(String, GameOutcome)>,
                    },
                }

                let step = {
                    let mut store = svc.lock_store();
                    match store.get_mut(game_id) {
                        Some(GameSession::Guess(s)) => {
                            let is_p1 = uid == s.p1_id;
                            let is_p2 = s.p2_id.as_deref() == Some(uid.as_str());
                            if !is_p1 && !is_p2 {
                                GuessBtnStep::Err("You are not a player in this game.")
                            } else if action == "again" {
                                if !s.finished {
                                    GuessBtnStep::Err("This game is still in progress.")
                                } else {
                                    s.secret = rand::thread_rng().gen_range(1..=s.max);
                                    s.low = 1;
                                    s.high = s.max;
                                    s.attempts = 0;
                                    s.turn = 0;
                                    s.p1_hint_used = false;
                                    s.p2_hint_used = false;
                                    s.finished = false;
                                    s.last_feedback = "New round started! Submit your first guess!".to_string();
                                    s.updated_at = Instant::now();
                                    GuessBtnStep::Update {
                                        data: render_guess(s, game_id),
                                        outcomes: vec![],
                                    }
                                }
                            } else if s.finished {
                                GuessBtnStep::Err("This game is already finished.")
                            } else if action == "open" {
                                let expected = if s.turn == 0 {
                                    Some(s.p1_id.as_str())
                                } else {
                                    s.p2_id.as_deref()
                                };
                                if s.p2_id.is_some() && expected != Some(uid.as_str()) {
                                    GuessBtnStep::Err("It's not your turn!")
                                } else {
                                    GuessBtnStep::OpenModal {
                                        custom_id: format!("{GUESS_MODAL_PREFIX}{game_id}"),
                                        max: s.max,
                                    }
                                }
                            } else if action == "hint" {
                                let used = if is_p1 {
                                    &mut s.p1_hint_used
                                } else {
                                    &mut s.p2_hint_used
                                };
                                if *used {
                                    GuessBtnStep::Err("You already used your hint!")
                                } else {
                                    *used = true;
                                    s.updated_at = Instant::now();
                                    let parity = if s.secret % 2 == 0 { "even" } else { "odd" };
                                    let quarter = (s.max / 4).max(1);
                                    let band = if s.secret <= quarter {
                                        format!("first quarter (1–{quarter})")
                                    } else if s.secret <= quarter * 2 {
                                        format!("second quarter ({}–{})", quarter + 1, quarter * 2)
                                    } else if s.secret <= quarter * 3 {
                                        format!("third quarter ({}–{})", quarter * 2 + 1, quarter * 3)
                                    } else {
                                        format!("fourth quarter ({}–{})", quarter * 3 + 1, s.max)
                                    };
                                    GuessBtnStep::Hint(format!(
                                        "💡 **Hint:** The secret number is **{parity}** and in the **{band}**."
                                    ))
                                }
                            } else if action == "giveup" {
                                s.finished = true;
                                s.last_feedback = format!(
                                    "🏳️ Game forfeited! The secret number was **{}**.",
                                    s.secret
                                );
                                s.updated_at = Instant::now();
                                let mut outcomes = Vec::new();
                                if is_p1 {
                                    outcomes.push((s.p1_id.clone(), GameOutcome::Loss));
                                    if let Some(ref p2) = s.p2_id {
                                        outcomes.push((p2.clone(), GameOutcome::Win));
                                    }
                                } else if let Some(ref p2) = s.p2_id {
                                    outcomes.push((p2.clone(), GameOutcome::Loss));
                                    outcomes.push((s.p1_id.clone(), GameOutcome::Win));
                                }
                                GuessBtnStep::Update {
                                    data: render_guess(s, game_id),
                                    outcomes,
                                }
                            } else {
                                GuessBtnStep::Err("Unknown action.")
                            }
                        }
                        _ => GuessBtnStep::Expired,
                    }
                };

                match step {
                    GuessBtnStep::Expired => {
                        reply_ephemeral(client.as_ref(), &interaction, "This Guess game expired.").await;
                    }
                    GuessBtnStep::Err(msg) => {
                        reply_ephemeral(client.as_ref(), &interaction, msg).await;
                    }
                    GuessBtnStep::Hint(msg) => {
                        reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                    }
                    GuessBtnStep::OpenModal { custom_id, max } => {
                        let data = InteractionResponseData {
                            custom_id,
                            title: format!("Guess a Number (1–{max})"),
                            components: vec![ActionRow {
                                components: vec![Component::TextInput {
                                    custom_id: "number".to_string(),
                                    label: format!("Your guess (1–{max})"),
                                    style: TextInputStyle::Short,
                                    placeholder: "Enter a whole number...".to_string(),
                                    value: String::new(),
                                    required: true,
                                    min_length: Some(1),
                                    max_length: Some(4),
                                }],
                            }],
                            ..Default::default()
                        };
                        send_resp(
                            client.as_ref(),
                            &interaction,
                            InteractionResponseType::Modal,
                            data,
                        )
                        .await;
                    }
                    GuessBtnStep::Update { data, outcomes } => {
                        for (user_id, outcome) in outcomes {
                            if let Err(err) = svc
                                .fun_repo
                                .record_game_outcome(&user_id, "guess", outcome)
                                .await
                            {
                                error!(error = %err, "failed to record guess outcome");
                            }
                        }
                        send_resp(
                            client.as_ref(),
                            &interaction,
                            InteractionResponseType::UpdateMessage,
                            data,
                        )
                        .await;
                    }
                }
            })
        });
    }

    router.register_modal_with_perm(GUESS_MODAL_PREFIX, 0, false, move |client, interaction| {
        let svc = svc.clone();
        Box::pin(async move {
            let Some(modal) = interaction.modal_submit_data() else {
                return;
            };
            let game_id = modal
                .custom_id
                .strip_prefix(GUESS_MODAL_PREFIX)
                .unwrap_or("");
            let raw_val = modal.get_value("number").unwrap_or("").trim();
            let Ok(guess) = raw_val.parse::<i64>() else {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    "Please enter a valid whole number.",
                )
                .await;
                return;
            };
            let (uid, name, _) = helpers::invoker_info(&interaction);

            enum ModalStep {
                Expired,
                Err(String),
                Update {
                    data: InteractionResponseData,
                    outcomes: Vec<(String, GameOutcome)>,
                },
            }

            let step = {
                let mut store = svc.lock_store();
                match store.get_mut(game_id) {
                    Some(GameSession::Guess(s)) => {
                        let is_p1 = uid == s.p1_id;
                        let is_p2 = s.p2_id.as_deref() == Some(uid.as_str());
                        if !is_p1 && !is_p2 {
                            ModalStep::Err("You are not a player in this game.".to_string())
                        } else if s.finished {
                            ModalStep::Err("This game is already finished.".to_string())
                        } else if guess < 1 || guess > s.max {
                            ModalStep::Err(format!("Please guess a number between 1 and {}.", s.max))
                        } else {
                            let expected = if s.turn == 0 {
                                Some(s.p1_id.as_str())
                            } else {
                                s.p2_id.as_deref()
                            };
                            if s.p2_id.is_some() && expected != Some(uid.as_str()) {
                                ModalStep::Err("It's not your turn!".to_string())
                            } else {
                                s.attempts += 1;
                                s.updated_at = Instant::now();
                                if guess == s.secret {
                                    s.finished = true;
                                    s.last_feedback = format!(
                                        "🎉 **{name}** guessed it! The secret number was **{}** in **{}** attempt(s)!",
                                        s.secret, s.attempts
                                    );
                                    let mut outcomes = vec![(uid.clone(), GameOutcome::Win)];
                                    if let Some(ref p2) = s.p2_id {
                                        let loser = if is_p1 { p2.clone() } else { s.p1_id.clone() };
                                        outcomes.push((loser, GameOutcome::Loss));
                                    }
                                    ModalStep::Update {
                                        data: render_guess(s, game_id),
                                        outcomes,
                                    }
                                } else {
                                    if guess < s.secret {
                                        s.low = s.low.max(guess + 1);
                                        s.last_feedback = format!(
                                            "⬆️ **{name}** guessed **{guess}** — go **Higher**!"
                                        );
                                    } else {
                                        s.high = s.high.min(guess - 1);
                                        s.last_feedback = format!(
                                            "⬇️ **{name}** guessed **{guess}** — go **Lower**!"
                                        );
                                    }
                                    if s.p2_id.is_some() {
                                        s.turn = 1 - s.turn;
                                    }
                                    ModalStep::Update {
                                        data: render_guess(s, game_id),
                                        outcomes: vec![],
                                    }
                                }
                            }
                        }
                    }
                    _ => ModalStep::Expired,
                }
            };

            match step {
                ModalStep::Expired => {
                    reply_ephemeral(client.as_ref(), &interaction, "This Guess game expired.").await;
                }
                ModalStep::Err(msg) => {
                    reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                }
                ModalStep::Update { data, outcomes } => {
                    for (user_id, outcome) in outcomes {
                        if let Err(err) = svc
                            .fun_repo
                            .record_game_outcome(&user_id, "guess", outcome)
                            .await
                        {
                            error!(error = %err, "failed to record guess outcome");
                        }
                    }
                    send_resp(
                        client.as_ref(),
                        &interaction,
                        InteractionResponseType::UpdateMessage,
                        data,
                    )
                    .await;
                }
            }
        })
    });
}

fn render_guess(s: &GuessSession, game_id: &str) -> InteractionResponseData {
    let header = if s.p2_id.is_some() {
        format!("**{}** vs **{}**", s.p1_name, s.p2_name)
    } else {
        format!("Solo game for **{}**", s.p1_name)
    };
    let turn_line = if s.finished {
        String::new()
    } else if s.p2_id.is_some() {
        let tn = if s.turn == 0 { &s.p1_name } else { &s.p2_name };
        format!("\nTurn: **{tn}**")
    } else {
        String::new()
    };
    let color = if s.finished {
        if s.last_feedback.contains("forfeited") {
            COLOR_LOSS
        } else {
            COLOR_WIN
        }
    } else {
        COLOR_NEUTRAL
    };

    let controls = if s.finished {
        vec![Component::Button {
            custom_id: format!("{GUESS_UI_PREFIX}{game_id}:again"),
            label: "Play Again".to_string(),
            style: ButtonStyle::Success,
            disabled: false,
            url: None,
        }]
    } else {
        vec![
            Component::Button {
                custom_id: format!("{GUESS_UI_PREFIX}{game_id}:open"),
                label: "Make a Guess".to_string(),
                style: ButtonStyle::Primary,
                disabled: false,
                url: None,
            },
            Component::Button {
                custom_id: format!("{GUESS_UI_PREFIX}{game_id}:hint"),
                label: "Hint".to_string(),
                style: ButtonStyle::Secondary,
                disabled: false,
                url: None,
            },
            Component::Button {
                custom_id: format!("{GUESS_UI_PREFIX}{game_id}:giveup"),
                label: "Give Up".to_string(),
                style: ButtonStyle::Danger,
                disabled: false,
                url: None,
            },
        ]
    };

    InteractionResponseData {
        embeds: vec![Embed {
            title: format!("🔢 Guess the Number (1–{})", s.max),
            description: format!(
                "{header}{turn_line}\nRange: **{}–{}** | Attempts: **{}**\n\n{}",
                s.low, s.high, s.attempts, s.last_feedback
            ),
            color: Some(color),
            ..Default::default()
        }],
        components: vec![ActionRow {
            components: controls,
        }],
        ..Default::default()
    }
}

async fn send_resp(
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
        error!(error = %err, "failed to send game interaction response");
    }
}

async fn send_ephemeral_followup(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    content: &str,
) {
    let data = InteractionResponseData {
        content: content.to_string(),
        flags: EPHEMERAL_FLAG,
        ..Default::default()
    };
    if let Err(err) = client
        .followup_message_create_complex(interaction, data)
        .await
    {
        error!(error = %err, "failed to send ephemeral game followup");
    }
}
