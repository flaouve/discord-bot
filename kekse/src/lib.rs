pub mod bot;
pub mod config;
pub mod logging;
pub mod moderation;
pub mod onboarding;
pub mod rules;
pub mod setup;
pub mod store;

use std::path::Path;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use serenity::cache::Settings as CacheSettings;
use serenity::model::gateway::GatewayIntents;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::info;

use crate::bot::{DiscordClient, Router, SerenityAdapter, SerenityEventHandler};
use crate::logging::LoggingService;
use crate::moderation::ModerationService;
use crate::store::{GuildRepo, LogRepo, RuleRepo, SqliteDb, TimedBanRepo, WarningRepo};

pub const DEFAULT_BAN_EXPIRY_INTERVAL: Duration = Duration::from_secs(15);
pub const DEFAULT_SESSION_MAX_MESSAGES: usize = 100;

pub const REQUIRED_GATEWAY_INTENTS: GatewayIntents = GatewayIntents::GUILDS
    .union(GatewayIntents::GUILD_MEMBERS)
    .union(GatewayIntents::GUILD_MODERATION)
    .union(GatewayIntents::GUILD_EMOJIS_AND_STICKERS)
    .union(GatewayIntents::GUILD_INTEGRATIONS)
    .union(GatewayIntents::GUILD_WEBHOOKS)
    .union(GatewayIntents::GUILD_INVITES)
    .union(GatewayIntents::GUILD_VOICE_STATES)
    .union(GatewayIntents::GUILD_PRESENCES)
    .union(GatewayIntents::GUILD_MESSAGES)
    .union(GatewayIntents::GUILD_MESSAGE_REACTIONS)
    .union(GatewayIntents::GUILD_MESSAGE_TYPING)
    .union(GatewayIntents::MESSAGE_CONTENT)
    .union(GatewayIntents::GUILD_SCHEDULED_EVENTS)
    .union(GatewayIntents::AUTO_MODERATION_CONFIGURATION)
    .union(GatewayIntents::AUTO_MODERATION_EXECUTION)
    .union(GatewayIntents::GUILD_MESSAGE_POLLS);

pub struct WiredApp {
    pub router: Arc<Router>,
    pub guilds: Arc<GuildRepo>,
    pub warnings: Arc<WarningRepo>,
    pub rules: Arc<RuleRepo>,
    pub logs: Arc<LogRepo>,
    pub timed_bans: Arc<TimedBanRepo>,
    pub log_svc: Arc<LoggingService>,
    pub mod_svc: Arc<ModerationService>,
    pub session_max_messages: usize,
}

impl WiredApp {
    pub fn start_workers(
        &self,
        cancel: CancellationToken,
        client: Arc<dyn DiscordClient>,
        ban_expiry_interval: Duration,
    ) -> (JoinHandle<()>, JoinHandle<()>) {
        let log_done = self.log_svc.start_dispatcher(cancel.clone());
        let effective_interval = if ban_expiry_interval.is_zero() {
            DEFAULT_BAN_EXPIRY_INTERVAL
        } else {
            ban_expiry_interval
        };
        let expiry_done = self
            .mod_svc
            .start_ban_expiry_worker(cancel, client, effective_interval);
        (log_done, expiry_done)
    }
}

pub fn normalize_bot_token(token: &str) -> &str {
    let trimmed = token.trim();
    trimmed.strip_prefix("Bot ").unwrap_or(trimmed).trim()
}

pub fn cache_settings(session_max_messages: usize) -> CacheSettings {
    let mut settings = CacheSettings::default();
    settings.max_messages = if session_max_messages == 0 {
        DEFAULT_SESSION_MAX_MESSAGES
    } else {
        session_max_messages
    };
    settings
}

pub fn build_app(db: SqliteDb, bot_name: &str) -> WiredApp {
    build_app_with_config(db, bot_name, DEFAULT_SESSION_MAX_MESSAGES)
}

pub fn build_app_with_config(
    db: SqliteDb,
    bot_name: &str,
    session_max_messages: usize,
) -> WiredApp {
    let effective_max_messages = if session_max_messages == 0 {
        DEFAULT_SESSION_MAX_MESSAGES
    } else {
        session_max_messages
    };

    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let warnings = Arc::new(WarningRepo::new(db.clone()));
    let rules = Arc::new(RuleRepo::new(db.clone()));
    let logs = Arc::new(LogRepo::new(db.clone()));
    let timed_bans = Arc::new(TimedBanRepo::new(db));

    let log_svc = Arc::new(LoggingService::new(
        logs.clone(),
        guilds.clone(),
        Some(timed_bans.clone()),
    ));

    let router = Arc::new(Router::new());
    let mod_svc = moderation::register_with_deps(
        &router,
        guilds.clone(),
        warnings.clone(),
        rules.clone(),
        Some(timed_bans.clone()),
        Some(log_svc.clone()),
    );
    onboarding::register(&router, guilds.clone());
    setup::register_with_logs(&router, guilds.clone(), Some(logs.clone()), bot_name);
    rules::register(&router, rules.clone(), guilds.clone());

    WiredApp {
        router,
        guilds,
        warnings,
        rules,
        logs,
        timed_bans,
        log_svc,
        mod_svc,
        session_max_messages: effective_max_messages,
    }
}

pub async fn run(cfg: config::Config) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    if cfg.db_path != ":memory:" && !cfg.db_path.starts_with("file:") {
        if let Some(dir) = Path::new(&cfg.db_path).parent() {
            if !dir.as_os_str().is_empty() && dir != Path::new(".") {
                create_dir_0750(dir)?;
            }
        }
    }

    let db = SqliteDb::open(&cfg.db_path)?;
    db.migrate()?;

    let app = build_app_with_config(db, &cfg.bot_name, cfg.session_max_messages);
    let adapter_slot: Arc<RwLock<Option<Arc<SerenityAdapter>>>> = Arc::new(RwLock::new(None));
    let handler = SerenityEventHandler::new(
        app.router.clone(),
        app.log_svc.clone(),
        cfg.bot_name.clone(),
        adapter_slot.clone(),
    );

    let mut serenity_client = serenity::Client::builder(
        normalize_bot_token(&cfg.token),
        REQUIRED_GATEWAY_INTENTS,
    )
    .cache_settings(cache_settings(cfg.session_max_messages))
    .event_handler(handler)
    .await?;

    let adapter = Arc::new(SerenityAdapter::new(
        serenity_client.cache.clone(),
        serenity_client.http.clone(),
    ));
    if let Ok(mut guard) = adapter_slot.write() {
        *guard = Some(adapter.clone());
    }

    let cancel = CancellationToken::new();
    let (log_done, expiry_done) =
        app.start_workers(cancel.clone(), adapter, cfg.ban_expiry_interval);

    let shard_manager = serenity_client.shard_manager.clone();
    let client_res = tokio::select! {
        res = serenity_client.start() => {
            res.map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send + Sync>)
        }
        _ = shutdown_signal() => {
            info!("shutdown signal received");
            shard_manager.shutdown_all().await;
            Ok(())
        }
    };

    cancel.cancel();
    let _ = expiry_done.await;
    let _ = log_done.await;

    client_res
}

#[cfg(unix)]
fn create_dir_0750(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o750)
        .create(dir)
}

#[cfg(not(unix))]
fn create_dir_0750(dir: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dir)
}

async fn shutdown_signal() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        let mut sigterm = signal(SignalKind::terminate()).expect("install SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {}
            _ = sigterm.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}
