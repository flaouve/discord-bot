package main

import (
	"context"
	"database/sql"
	"log/slog"
	"os"
	"os/signal"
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
	banExpiryInterval  = 15 * time.Second
	sessionMaxMessages = 100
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

func configureSession(session *discordgo.Session) {
	if session == nil {
		return
	}
	session.SyncEvents = true
	if session.State != nil {
		session.State.MaxMessageCount = sessionMaxMessages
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
		configureSession(session)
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
	logger := slog.New(slog.NewJSONHandler(os.Stdout, nil))
	slog.SetDefault(logger)

	if err := run(logger); err != nil {
		logger.Error("bot exited with error", "error", err)
		os.Exit(1)
	}
}

func run(logger *slog.Logger) error {
	sigCtx, stop := signal.NotifyContext(context.Background(), syscall.SIGINT, syscall.SIGTERM)
	defer stop()

	cfg, err := config.Load()
	if err != nil {
		return err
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

	appCtx, cancel := context.WithCancel(sigCtx)
	defer cancel()

	app := buildApp(appCtx, db, session, client, cfg.BotName, logger)

	logDone := app.logSvc.StartDispatcher(appCtx)

	if err := session.Open(); err != nil {
		cancel()
		<-logDone
		return err
	}

	var expiryDone <-chan struct{}
	defer func() {
		cancel()
		if expiryDone != nil {
			<-expiryDone
		}
		<-logDone
		if closeErr := session.Close(); closeErr != nil {
			logger.Error("failed to close discord session", "error", closeErr)
		}
	}()

	expiryDone = app.modSvc.StartBanExpiryWorker(appCtx, client, banExpiryInterval)

	if _, err := session.ApplicationCommandBulkOverwrite(session.State.User.ID, "", app.router.Commands()); err != nil {
		return err
	}

	if err := session.UpdateGameStatus(0, cfg.BotName); err != nil {
		logger.Warn("failed to set bot status", "error", err)
	}

	logger.Info("bot is running", "bot_name", cfg.BotName, "bot_user_id", session.State.User.ID)

	<-sigCtx.Done()
	logger.Info("shutdown signal received")
	cancel()
	<-expiryDone
	<-logDone
	return nil
}
