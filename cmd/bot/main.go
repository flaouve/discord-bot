package main

import (
	"context"
	"log/slog"
	"os"
	"os/signal"
	"strings"
	"syscall"

	"alpha-bot/internal/bot"
	"alpha-bot/internal/config"
	"alpha-bot/internal/moderation"
	"alpha-bot/internal/onboarding"
	"alpha-bot/internal/rules"
	"alpha-bot/internal/setup"
	"alpha-bot/internal/store"
	"github.com/bwmarrin/discordgo"
)

func main() {
	logger := slog.New(slog.NewJSONHandler(os.Stdout, nil))
	slog.SetDefault(logger)

	if err := run(logger); err != nil {
		logger.Error("bot exited with error", "error", err)
		os.Exit(1)
	}
}

func run(logger *slog.Logger) error {
	ctx, stop := signal.NotifyContext(context.Background(), syscall.SIGINT, syscall.SIGTERM)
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

	if err := store.Migrate(ctx, db); err != nil {
		return err
	}

	guilds := store.NewGuildRepo(db)
	warnings := store.NewWarningRepo(db)
	ruleRepo := store.NewRuleRepo(db)

	router := bot.NewRouter(logger)
	moderation.Register(router, guilds, warnings, ruleRepo)
	onboarding.Register(router, guilds)
	setup.Register(router, guilds, cfg.BotName)
	rules.Register(router, ruleRepo, guilds)

	token := cfg.Token
	if !strings.HasPrefix(token, "Bot ") {
		token = "Bot " + token
	}

	session, err := discordgo.New(token)
	if err != nil {
		return err
	}
	session.Identify.Intents = discordgo.IntentsGuilds | discordgo.IntentsGuildMembers | discordgo.IntentsGuildMessages

	client := bot.NewSessionAdapter(session)

	session.AddHandler(func(_ *discordgo.Session, i *discordgo.InteractionCreate) {
		router.HandleInteraction(ctx, client, i)
	})
	session.AddHandler(func(_ *discordgo.Session, m *discordgo.GuildMemberAdd) {
		router.HandleMemberAdd(ctx, client, m)
	})

	if err := session.Open(); err != nil {
		return err
	}
	defer func() {
		if closeErr := session.Close(); closeErr != nil {
			logger.Error("failed to close discord session", "error", closeErr)
		}
	}()

	if _, err := session.ApplicationCommandBulkOverwrite(session.State.User.ID, "", router.Commands()); err != nil {
		return err
	}

	if err := session.UpdateGameStatus(0, cfg.BotName); err != nil {
		logger.Warn("failed to set bot status", "error", err)
	}

	logger.Info("bot is running", "bot_name", cfg.BotName, "bot_user_id", session.State.User.ID)

	<-ctx.Done()
	logger.Info("shutdown signal received")
	return nil
}
