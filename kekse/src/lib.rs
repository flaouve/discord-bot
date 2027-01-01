pub mod antinuke;
pub mod bot;
pub mod button_roles;
pub mod config;
pub mod escalation;
pub mod feedback;
pub mod fun;
pub mod i18n;
pub mod logging;
pub mod math;
pub mod moderation;
pub mod onboarding;
pub mod quarantine;
pub mod rules;
pub mod security;
pub mod setup;
pub mod snapshot;
pub mod store;
pub mod tempvoice;
pub mod tickets;

use std::path::Path;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use chrono::Utc;
use serenity::cache::Settings as CacheSettings;
use serenity::model::gateway::GatewayIntents;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use tracing::info;

use crate::antinuke::AntiNukeService;
use crate::bot::{
    ActiveOperationGuard, ApiQueue, ConfirmationService, DiscordClient, ModAuditLogger, Router,
    SerenityAdapter, SerenityEventHandler,
};
use crate::button_roles::ButtonRoleService;
use crate::escalation::EscalationService;
use crate::feedback::FeedbackService;
use crate::fun::FunService;
use crate::logging::LoggingService;
use crate::math::MathService;
use crate::moderation::ModerationService;
use crate::quarantine::QuarantineService;
use crate::security::SecurityService;
use crate::snapshot::{SnapshotService, TemplateService};
use crate::store::{
    ButtonRoleRepo, ConfirmationRepo, EscalationRepo, FeedbackRepo, FunRepo, GuildRepo, LogRepo,
    RuleRepo, SecurityRepo, SnapshotRepo, SqliteDb, TempVoiceRepo, TicketRepo, TimedBanRepo,
    WarningRepo,
};
use crate::tempvoice::TempVoiceService;
use crate::tickets::TicketService;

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
    pub security_repo: Arc<SecurityRepo>,
    pub escalation_repo: Arc<EscalationRepo>,
    pub confirmations: Arc<ConfirmationService>,
    pub snapshots_repo: Arc<SnapshotRepo>,
    pub tickets_repo: Arc<TicketRepo>,
    pub feedback_repo: Arc<FeedbackRepo>,
    pub button_roles_repo: Arc<ButtonRoleRepo>,
    pub fun_repo: Arc<FunRepo>,
    pub temp_voice_repo: Arc<TempVoiceRepo>,
    pub api_queue: Arc<ApiQueue>,
    pub suppression: Arc<ActiveOperationGuard>,
    pub log_svc: Arc<LoggingService>,
    pub mod_svc: Arc<ModerationService>,
    pub security_svc: Arc<SecurityService>,
    pub antinuke_svc: Arc<AntiNukeService>,
    pub quarantine_svc: Arc<QuarantineService>,
    pub escalation_svc: Arc<EscalationService>,
    pub ticket_svc: Arc<TicketService>,
    pub snapshot_svc: Arc<SnapshotService>,
    pub template_svc: Arc<TemplateService>,
    pub feedback_svc: Arc<FeedbackService>,
    pub button_roles_svc: Arc<ButtonRoleService>,
    pub fun_svc: Arc<FunService>,
    pub math_svc: Arc<MathService>,
    pub temp_voice_svc: Arc<TempVoiceService>,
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

    pub fn start_all_workers(
        &self,
        cancel: CancellationToken,
        client: Arc<dyn DiscordClient>,
        ban_expiry_interval: Duration,
        snapshot_interval: Duration,
    ) -> (JoinHandle<()>, JoinHandle<()>, JoinHandle<()>) {
        let (log_done, expiry_done) =
            self.start_workers(cancel.clone(), client.clone(), ban_expiry_interval);
        let snapshot_done =
            self.snapshot_svc
                .start_periodic_worker(cancel, client, snapshot_interval);
        (log_done, expiry_done, snapshot_done)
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
    let timed_bans = Arc::new(TimedBanRepo::new(db.clone()));
    let security_repo = Arc::new(SecurityRepo::new(db.clone()));
    let escalation_repo = Arc::new(EscalationRepo::new(db.clone()));
    let confirmations_repo = Arc::new(ConfirmationRepo::new(db.clone()));
    let snapshots_repo = Arc::new(SnapshotRepo::new(db.clone()));
    let tickets_repo = Arc::new(TicketRepo::new(db.clone()));
    let feedback_repo = Arc::new(FeedbackRepo::new(db.clone()));
    let button_roles_repo = Arc::new(ButtonRoleRepo::new(db.clone()));
    let temp_voice_repo = Arc::new(TempVoiceRepo::new(db.clone()));
    let fun_repo = Arc::new(FunRepo::new(db));

    let api_queue = Arc::new(ApiQueue::default());
    let suppression = Arc::new(ActiveOperationGuard::new());
    let confirmations =
        Arc::new(ConfirmationService::new(confirmations_repo).with_guilds(guilds.clone()));

    let log_svc = Arc::new(LoggingService::new(
        logs.clone(),
        guilds.clone(),
        Some(timed_bans.clone()),
    ));
    log_svc.set_security_repo(security_repo.clone());
    let audit: Option<Arc<dyn ModAuditLogger>> = Some(log_svc.clone());

    let router = Arc::new(Router::new());
    confirmations.register(&router);

    let mod_svc = moderation::register_with_deps(
        &router,
        guilds.clone(),
        warnings.clone(),
        rules.clone(),
        Some(timed_bans.clone()),
        Some(log_svc.clone()),
    );
    onboarding::register(&router, guilds.clone());
    let setup_svc =
        setup::register_with_logs(&router, guilds.clone(), Some(logs.clone()), bot_name);
    rules::register(&router, rules.clone(), guilds.clone());

    let quarantine_svc = quarantine::register(
        &router,
        security_repo.clone(),
        Some(rules.clone()),
        api_queue.clone(),
        Some(suppression.clone()),
        audit.clone(),
    );
    let escalation_svc = escalation::register_with_theme(
        &router,
        security_repo.clone(),
        escalation_repo.clone(),
        rules.clone(),
        mod_svc.clone(),
        Some(quarantine_svc.clone()),
        audit.clone(),
        guilds.clone(),
        crate::bot::DEFAULT_EMBED_COLOR,
    );
    let (snapshot_svc, template_svc) = snapshot::register(
        &router,
        snapshots_repo.clone(),
        confirmations.clone(),
        api_queue.clone(),
        suppression.clone(),
        guilds.clone(),
        logs.clone(),
        security_repo.clone(),
        tickets_repo.clone(),
        audit.clone(),
    );
    let antinuke_svc = antinuke::register(
        &router,
        security_repo.clone(),
        Some(snapshots_repo.clone()),
        Some(snapshot_svc.clone()),
        suppression.clone(),
        api_queue.clone(),
        audit.clone(),
    );
    let security_svc = security::register(
        &router,
        security_repo.clone(),
        guilds.clone(),
        rules.clone(),
        Some(warnings.clone()),
        api_queue.clone(),
        Some(quarantine_svc.clone()),
        Some(escalation_svc.clone()),
        audit.clone(),
    );
    let ticket_svc = tickets::register(
        &router,
        tickets_repo.clone(),
        guilds.clone(),
        security_repo.clone(),
        audit.clone(),
    );
    let feedback_svc = feedback::register(&router, feedback_repo.clone(), guilds.clone(), bot_name);
    let button_roles_svc = button_roles::register(
        &router,
        button_roles_repo.clone(),
        guilds.clone(),
        audit,
        crate::bot::DEFAULT_EMBED_COLOR,
    );
    let fun_svc = fun::register(&router, fun_repo.clone(), crate::bot::DEFAULT_EMBED_COLOR);
    let math_svc = math::register(&router, guilds.clone(), crate::bot::DEFAULT_EMBED_COLOR);
    let temp_voice_svc = tempvoice::register(
        &router,
        temp_voice_repo.clone(),
        guilds.clone(),
        Some(suppression.clone()),
        crate::bot::DEFAULT_EMBED_COLOR,
    );

    setup_svc.attach_features(setup::SetupFeatureDeps {
        security_repo: Some(security_repo.clone()),
        security_svc: Some(security_svc.clone()),
        escalation_repo: Some(escalation_repo.clone()),
        escalation_svc: Some(escalation_svc.clone()),
        tickets_repo: Some(tickets_repo.clone()),
        ticket_svc: Some(ticket_svc.clone()),
        snapshots_repo: Some(snapshots_repo.clone()),
        snapshot_svc: Some(snapshot_svc.clone()),
        template_svc: Some(template_svc.clone()),
        feedback_svc: Some(feedback_svc.clone()),
        temp_voice_repo: Some(temp_voice_repo.clone()),
        temp_voice_svc: Some(temp_voice_svc.clone()),
        button_roles_repo: Some(button_roles_repo.clone()),
        button_roles_svc: Some(button_roles_svc.clone()),
        fun_repo: Some(fun_repo.clone()),
    });

    WiredApp {
        router,
        guilds,
        warnings,
        rules,
        logs,
        timed_bans,
        security_repo,
        escalation_repo,
        confirmations,
        snapshots_repo,
        tickets_repo,
        feedback_repo,
        button_roles_repo,
        fun_repo,
        temp_voice_repo,
        api_queue,
        suppression,
        log_svc,
        mod_svc,
        security_svc,
        antinuke_svc,
        quarantine_svc,
        escalation_svc,
        ticket_svc,
        snapshot_svc,
        template_svc,
        feedback_svc,
        button_roles_svc,
        fun_svc,
        math_svc,
        temp_voice_svc,
        session_max_messages: effective_max_messages,
    }
}

pub fn build_app_from_config(db: SqliteDb, cfg: &config::Config) -> WiredApp {
    let effective_max_messages = if cfg.session_max_messages == 0 {
        DEFAULT_SESSION_MAX_MESSAGES
    } else {
        cfg.session_max_messages
    };

    let guilds = Arc::new(GuildRepo::new(db.clone()));
    let warnings = Arc::new(WarningRepo::new(db.clone()));
    let rules = Arc::new(RuleRepo::new(db.clone()));
    let logs = Arc::new(LogRepo::new(db.clone()));
    let timed_bans = Arc::new(TimedBanRepo::new(db.clone()));
    let security_repo = Arc::new(SecurityRepo::new(db.clone()));
    let escalation_repo = Arc::new(EscalationRepo::new(db.clone()));
    let confirmations_repo = Arc::new(ConfirmationRepo::new(db.clone()));
    let snapshots_repo = Arc::new(SnapshotRepo::with_global_limit(
        db.clone(),
        cfg.database.global_snapshot_limit,
    ));
    let tickets_repo = Arc::new(TicketRepo::new(db.clone()));
    let feedback_repo = Arc::new(FeedbackRepo::new(db.clone()));
    let button_roles_repo = Arc::new(ButtonRoleRepo::new(db.clone()));
    let temp_voice_repo = Arc::new(TempVoiceRepo::new(db.clone()));
    let fun_repo = Arc::new(FunRepo::new(db));

    let api_queue = Arc::new(ApiQueue::with_runtime_config(
        cfg.discord.api_step_delay,
        cfg.discord.api_max_retries,
        cfg.discord.api_max_backoff,
    ));
    let suppression = Arc::new(ActiveOperationGuard::new());
    let confirmations = Arc::new(
        ConfirmationService::with_config(
            confirmations_repo,
            Arc::new(Utc::now),
            cfg.discord.confirmation_ttl,
            cfg.discord.default_embed_color,
        )
        .with_guilds(guilds.clone()),
    );

    let log_svc = Arc::new(LoggingService::with_runtime_config(
        logs.clone(),
        guilds.clone(),
        Some(timed_bans.clone()),
        &cfg.logging,
        cfg.discord.default_embed_color,
    ));
    log_svc.set_security_repo(security_repo.clone());
    let audit: Option<Arc<dyn ModAuditLogger>> = Some(log_svc.clone());

    let router = Arc::new(Router::new());
    confirmations.register(&router);

    let mod_svc = moderation::register_with_config(
        &router,
        guilds.clone(),
        warnings.clone(),
        rules.clone(),
        Some(timed_bans.clone()),
        Some(log_svc.clone()),
        &cfg.moderation,
        cfg.discord.default_embed_color,
    );
    onboarding::register_with_config(
        &router,
        guilds.clone(),
        &cfg.moderation,
        cfg.discord.default_embed_color,
    );
    let setup_svc = setup::register_with_config(
        &router,
        guilds.clone(),
        Some(logs.clone()),
        &cfg.bot_name,
        cfg.discord.default_embed_color,
    );
    rules::register_with_color(
        &router,
        rules.clone(),
        guilds.clone(),
        cfg.discord.default_embed_color,
    );

    let quarantine_svc = quarantine::register_with_config(
        &router,
        security_repo.clone(),
        Some(rules.clone()),
        api_queue.clone(),
        Some(suppression.clone()),
        audit.clone(),
        &cfg.security,
    );
    let escalation_svc = escalation::register_with_theme(
        &router,
        security_repo.clone(),
        escalation_repo.clone(),
        rules.clone(),
        mod_svc.clone(),
        Some(quarantine_svc.clone()),
        audit.clone(),
        guilds.clone(),
        cfg.discord.default_embed_color,
    );
    let (snapshot_svc, template_svc) = snapshot::register_with_config(
        &router,
        snapshots_repo.clone(),
        confirmations.clone(),
        api_queue.clone(),
        suppression.clone(),
        guilds.clone(),
        logs.clone(),
        security_repo.clone(),
        tickets_repo.clone(),
        audit.clone(),
        &cfg.snapshots,
        cfg.discord.default_embed_color,
    );
    let antinuke_svc = antinuke::register_with_config(
        &router,
        security_repo.clone(),
        Some(snapshots_repo.clone()),
        Some(snapshot_svc.clone()),
        suppression.clone(),
        api_queue.clone(),
        audit.clone(),
        &cfg.security,
    );
    let security_svc = security::register_with_config(
        &router,
        security_repo.clone(),
        guilds.clone(),
        rules.clone(),
        Some(warnings.clone()),
        api_queue.clone(),
        Some(quarantine_svc.clone()),
        Some(escalation_svc.clone()),
        audit.clone(),
        &cfg.security,
        cfg.discord.default_embed_color,
    );
    let ticket_svc = tickets::register_with_config(
        &router,
        tickets_repo.clone(),
        guilds.clone(),
        security_repo.clone(),
        audit.clone(),
        &cfg.tickets,
        cfg.discord.default_embed_color,
    );
    let feedback_svc = Arc::new(
        FeedbackService::new_with_config(
            feedback_repo.clone(),
            guilds.clone(),
            &cfg.bot_name,
            &cfg.feedback.bot_feedback_channel_id,
            cfg.discord.default_embed_color,
        )
        .with_bot_owner_id(&cfg.feedback.bot_owner_id),
    );
    feedback::register_service(&router, feedback_svc.clone());
    let button_roles_svc = button_roles::register(
        &router,
        button_roles_repo.clone(),
        guilds.clone(),
        audit,
        cfg.discord.default_embed_color,
    );
    let fun_svc = fun::register(&router, fun_repo.clone(), cfg.discord.default_embed_color);
    let math_svc = math::register(&router, guilds.clone(), cfg.discord.default_embed_color);
    let temp_voice_svc = tempvoice::register(
        &router,
        temp_voice_repo.clone(),
        guilds.clone(),
        Some(suppression.clone()),
        cfg.discord.default_embed_color,
    );

    setup_svc.attach_features(setup::SetupFeatureDeps {
        security_repo: Some(security_repo.clone()),
        security_svc: Some(security_svc.clone()),
        escalation_repo: Some(escalation_repo.clone()),
        escalation_svc: Some(escalation_svc.clone()),
        tickets_repo: Some(tickets_repo.clone()),
        ticket_svc: Some(ticket_svc.clone()),
        snapshots_repo: Some(snapshots_repo.clone()),
        snapshot_svc: Some(snapshot_svc.clone()),
        template_svc: Some(template_svc.clone()),
        feedback_svc: Some(feedback_svc.clone()),
        temp_voice_repo: Some(temp_voice_repo.clone()),
        temp_voice_svc: Some(temp_voice_svc.clone()),
        button_roles_repo: Some(button_roles_repo.clone()),
        button_roles_svc: Some(button_roles_svc.clone()),
        fun_repo: Some(fun_repo.clone()),
    });

    WiredApp {
        router,
        guilds,
        warnings,
        rules,
        logs,
        timed_bans,
        security_repo,
        escalation_repo,
        confirmations,
        snapshots_repo,
        tickets_repo,
        feedback_repo,
        button_roles_repo,
        fun_repo,
        temp_voice_repo,
        api_queue,
        suppression,
        log_svc,
        mod_svc,
        security_svc,
        antinuke_svc,
        quarantine_svc,
        escalation_svc,
        ticket_svc,
        snapshot_svc,
        template_svc,
        feedback_svc,
        button_roles_svc,
        fun_svc,
        math_svc,
        temp_voice_svc,
        session_max_messages: effective_max_messages,
    }
}

pub async fn run(cfg: config::Config) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    if cfg.db_path != ":memory:" && !cfg.db_path.starts_with("file:") {
        if let Some(dir) = Path::new(&cfg.db_path).parent() {
            if !dir.as_os_str().is_empty() && dir != Path::new(".") {
                create_dir_0750(dir).await?;
            }
        }
    }

    let db_path = cfg.db_path.clone();
    let busy_timeout_ms = cfg.database.busy_timeout_ms;
    let synchronous_mode = cfg.database.synchronous_mode.clone();
    let db = tokio::task::spawn_blocking(
        move || -> Result<SqliteDb, Box<dyn std::error::Error + Send + Sync>> {
            let db = SqliteDb::open_with_config(&db_path, busy_timeout_ms, &synchronous_mode)?;
            db.migrate()?;
            Ok(db)
        },
    )
    .await
    .map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send + Sync>)??;

    let app = build_app_from_config(db, &cfg);
    let adapter_slot: Arc<RwLock<Option<Arc<SerenityAdapter>>>> = Arc::new(RwLock::new(None));
    let handler = SerenityEventHandler::new(
        app.router.clone(),
        app.log_svc.clone(),
        cfg.bot_name.clone(),
        adapter_slot.clone(),
    )
    .with_default_retry_after_ms(cfg.discord.api_default_retry_after_ms);

    let mut serenity_client =
        serenity::Client::builder(normalize_bot_token(&cfg.token), REQUIRED_GATEWAY_INTENTS)
            .cache_settings(cache_settings(cfg.session_max_messages))
            .event_handler(handler)
            .await?;

    let adapter = Arc::new(
        SerenityAdapter::new(serenity_client.cache.clone(), serenity_client.http.clone())
            .with_default_retry_after_ms(cfg.discord.api_default_retry_after_ms),
    );
    {
        let mut guard = adapter_slot.write().unwrap_or_else(|e| e.into_inner());
        *guard = Some(adapter.clone());
    }

    let cancel = CancellationToken::new();
    let (log_done, expiry_done, snapshot_done) = app.start_all_workers(
        cancel.clone(),
        adapter,
        cfg.ban_expiry_interval,
        cfg.workers.snapshot_interval,
    );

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
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(15);
    await_worker_shutdown("ban_expiry", expiry_done, deadline).await;
    await_worker_shutdown("snapshot_periodic", snapshot_done, deadline).await;
    await_worker_shutdown("log_dispatcher", log_done, deadline).await;

    client_res
}

async fn await_worker_shutdown(
    name: &str,
    handle: tokio::task::JoinHandle<()>,
    deadline: tokio::time::Instant,
) {
    match tokio::time::timeout_at(deadline, handle).await {
        Ok(Ok(())) => {}
        Ok(Err(err)) => {
            tracing::error!(worker = name, error = %err, "background worker exited abnormally during shutdown");
        }
        Err(_) => {
            tracing::warn!(
                worker = name,
                "background worker did not finish before shutdown deadline"
            );
        }
    }
}

#[cfg(unix)]
async fn create_dir_0750(dir: &Path) -> std::io::Result<()> {
    tokio::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o750)
        .create(dir)
        .await
}

#[cfg(not(unix))]
async fn create_dir_0750(dir: &Path) -> std::io::Result<()> {
    tokio::fs::create_dir_all(dir).await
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn build_app_from_config_wires_runtime_settings() {
        let cfg = config::Config {
            bot_name: "CustomKekse".to_string(),
            session_max_messages: 250,
            database: config::DatabaseConfig {
                global_snapshot_limit: 15,
                ..Default::default()
            },
            discord: config::DiscordRuntimeConfig {
                api_step_delay: Duration::from_millis(50),
                api_max_retries: 2,
                api_max_backoff: Duration::from_secs(5),
                ..Default::default()
            },
            ..Default::default()
        };

        let db = SqliteDb::open_with_config(":memory:", 1500, "FULL").unwrap();
        db.migrate().unwrap();

        let app = build_app_from_config(db, &cfg);
        assert_eq!(app.session_max_messages, 250);
        assert_eq!(app.snapshots_repo.global_limit(), 15);
        assert_eq!(app.api_queue.step_delay(), Duration::from_millis(50));
        assert_eq!(app.api_queue.max_retries(), 2);
        assert_eq!(app.api_queue.max_backoff(), Duration::from_secs(5));
        assert!(!app.router.commands().is_empty());
    }

    #[tokio::test]
    async fn create_dir_0750_creates_nested_directory_async() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("a").join("b");
        create_dir_0750(&nested).await.unwrap();
        assert!(nested.is_dir());
    }
}
