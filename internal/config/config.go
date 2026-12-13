package config

import (
	"errors"
	"os"
)

const (
	defaultBotName = "Alpha"
	defaultDBPath  = "./alpha.db"
)

// Config holds runtime configuration loaded from environment variables.
type Config struct {
	Token   string
	BotName string
	DBPath  string
}

// Load reads configuration from environment variables and validates required fields.
func Load() (Config, error) {
	token := os.Getenv("DISCORD_TOKEN")
	if token == "" {
		return Config{}, errors.New("DISCORD_TOKEN is required")
	}

	botName := os.Getenv("BOT_NAME")
	if botName == "" {
		botName = defaultBotName
	}

	dbPath := os.Getenv("DB_PATH")
	if dbPath == "" {
		dbPath = defaultDBPath
	}

	return Config{
		Token:   token,
		BotName: botName,
		DBPath:  dbPath,
	}, nil
}
