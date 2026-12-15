package main

import (
	"context"
	"database/sql"
	"errors"
	"log/slog"
	"os"
	"os/signal"
	"path/filepath"
	"strings"
	"syscall"
	"time"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/config"
	"kekse-bot/internal/logging"
	"kekse-bot/internal/moderation"
	"kekse-bot/internal/onboarding"
	"kekse-bot/internal/rules"
	"kekse-bot/internal/setup"
	"kekse-bot/internal/store"
	"github.com/bwmarrin/discordgo"
)

const (
	defaultBanExpiryInterval  = 15 * time.Second
	defaultSessionMaxMessages = 100
	requiredGatewayIntents = discordgo.IntentsGuilds |
		discordgo.IntentsGuildMembers |
		discordgo.IntentsGuildBans |
		discordgo.IntentsGuildEmojis |
		discordgo.IntentGuildIntegrations |
		discordgo.IntentGuildWebhooks |
		discordgo.IntentsGuildInvites |
		discordgo.IntentsGuildVoiceStates |
		discordgo.IntentsGuildPresences |
		discordgo.IntentsGuildMessages |
		discordgo.IntentGuildMessageReactions |
		discordgo.IntentsGuildMessageTyping |
		discordgo.IntentsMessageContent |
		discordgo.IntentGuildScheduledEvents |
		discordgo.IntentAutoModerationConfiguration |
		discordgo.IntentAutoModerationExecution |
		discordgo.IntentGuildMessagePolls
)

type wiredApp struct {
	router    *bot.Router
	guilds    *store.GuildRepo
	warnings  *store.WarningRepo
	rules     *store.RuleRepo
	logs      *store.LogRepo
	timedBans *store.TimedBanRepo
	logSvc    *logging.Service
	modSvc    *moderation.Service
}

func newLogger(level slog.Level) *slog.Logger {
	return slog.New(slog.NewJSONHandler(os.Stdout, &slog.HandlerOptions{Level: level}))
}

func configureSession(session *discordgo.Session) {
	configureSessionWithMaxMessages(session, defaultSessionMaxMessages)
}

func configureSessionWithMaxMessages(session *discordgo.Session, maxMessages int) {
	if session == nil {
		return
	}
	if maxMessages <= 0 {
		maxMessages = defaultSessionMaxMessages
	}
	session.SyncEvents = false
	if session.State != nil {
		session.State.MaxMessageCount = maxMessages
	}
	session.Identify.Intents = requiredGatewayIntents
}

func buildApp(
	ctx context.Context,
	db *sql.DB,
	session *discordgo.Session,
	client bot.DiscordClient,
	botName string,
	logger *slog.Logger,
) *wiredApp {
	return buildAppWithConfig(ctx, db, session, client, botName, defaultSessionMaxMessages, logger)
}

func buildAppWithConfig(
	ctx context.Context,
	db *sql.DB,
	session *discordgo.Session,
	client bot.DiscordClient,
	botName string,
	sessionMaxMessages int,
	logger *slog.Logger,
) *wiredApp {
	guilds := store.NewGuildRepo(db)
	warnings := store.NewWarningRepo(db)
	ruleRepo := store.NewRuleRepo(db)
	logRepo := store.NewLogRepo(db)
	timedBanRepo := store.NewTimedBanRepo(db)

	logSvc := logging.NewService(logRepo, guilds, timedBanRepo)

	router := bot.NewRouter(logger)
	modSvc := moderation.RegisterWithDeps(router, guilds, warnings, ruleRepo, timedBanRepo, logSvc, logger)
	onboarding.Register(router, guilds)
	setup.RegisterWithLogs(router, guilds, logRepo, botName)
	rules.Register(router, ruleRepo, guilds)

	if session != nil {
		configureSessionWithMaxMessages(session, sessionMaxMessages)
		session.AddHandler(func(_ *discordgo.Session, i *discordgo.InteractionCreate) {
			router.HandleInteraction(ctx, client, i)
		})
		session.AddHandler(func(_ *discordgo.Session, m *discordgo.GuildMemberAdd) {
			router.HandleMemberAdd(ctx, client, m)
		})
		logging.BindSession(ctx, session, client, logSvc)
	}

	return &wiredApp{
		router:    router,
		guilds:    guilds,
		warnings:  warnings,
		rules:     ruleRepo,
		logs:      logRepo,
		timedBans: timedBanRepo,
		logSvc:    logSvc,
		modSvc:    modSvc,
	}
}

func main() {
	cfg, err := config.Load()
	if err != nil {
		logger := newLogger(slog.LevelInfo)
		slog.SetDefault(logger)
		logger.Error("failed to load configuration", "error", err)
		os.Exit(1)
	}

	logger := newLogger(cfg.LogLevel)
	slog.SetDefault(logger)

	if err := run(cfg, logger); err != nil {
		logger.Error("bot exited with error", "error", err)
		os.Exit(1)
	}
}

func run(cfg config.Config, logger *slog.Logger) error {
	sigCtx, stop := signal.NotifyContext(context.Background(), syscall.SIGINT, syscall.SIGTERM)
	defer stop()

	if cfg.DBPath != ":memory:" && !strings.HasPrefix(cfg.DBPath, "file:") {
		if dir := filepath.Dir(cfg.DBPath); dir != "" && dir != "." {
			if err := os.MkdirAll(dir, 0o750); err != nil {
				return err
			}
		}
	}

	db, err := store.Open(cfg.DBPath)
	if err != nil {
		return err
	}
	defer func() {
		if closeErr := db.Close(); closeErr != nil {
			logger.Error("failed to close database", "error", closeErr)
		}
	}()

	if err := store.Migrate(sigCtx, db); err != nil {
		return err
	}

	token := cfg.Token
	if !strings.HasPrefix(token, "Bot ") {
		token = "Bot " + token
	}

	session, err := discordgo.New(token)
	if err != nil {
		return err
	}
	client := bot.NewSessionAdapter(session)

	appCtx, cancel := context.WithCancel(context.Background())
	defer cancel()

	app := buildAppWithConfig(appCtx, db, session, client, cfg.BotName, cfg.SessionMaxMessages, logger)

	logDone := app.logSvc.StartDispatcher(appCtx)

	if err := session.Open(); err != nil {
		cancel()
		<-logDone
		return err
	}

	var expiryDone <-chan struct{}
	defer func() {
		if closeErr := session.Close(); closeErr != nil {
			logger.Error("failed to close discord session", "error", closeErr)
		}
		cancel()
		if expiryDone != nil {
			<-expiryDone
		}
		<-logDone
	}()

	banExpiryInterval := cfg.BanExpiryInterval
	if banExpiryInterval <= 0 {
		banExpiryInterval = defaultBanExpiryInterval
	}
	expiryDone = app.modSvc.StartBanExpiryWorker(appCtx, client, banExpiryInterval)

	botUserID := ""
	if session.State != nil && session.State.User != nil {
		botUserID = session.State.User.ID
	}
	if botUserID == "" && session.State != nil && session.State.Application != nil {
		botUserID = session.State.Application.ID
	}
	if botUserID == "" {
		if u, err := session.User("@me"); err == nil && u != nil {
			botUserID = u.ID
		}
	}
	if botUserID == "" {
		return errors.New("failed to determine bot user ID")
	}

	if _, err := session.ApplicationCommandBulkOverwrite(botUserID, "", app.router.Commands()); err != nil {
		return err
	}

	if err := session.UpdateGameStatus(0, cfg.BotName); err != nil {
		logger.Warn("failed to set bot status", "error", err)
	}

	logger.Info("bot is running", "bot_name", cfg.BotName, "bot_user_id", botUserID)

	<-sigCtx.Done()
	logger.Info("shutdown signal received")
	return nil
}
