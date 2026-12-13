package config

import (
	"errors"
	"os"
)

const defaultDBPath = "./alpha.db"

// Config holds runtime configuration loaded from environment variables.
type Config struct {
	Token   string
	GuildID string
	DBPath  string
}

// Load reads configuration from environment variables and validates required fields.
func Load() (Config, error) {
	token := os.Getenv("DISCORD_TOKEN")
	if token == "" {
		return Config{}, errors.New("DISCORD_TOKEN is required")
	}

	dbPath := os.Getenv("DB_PATH")
	if dbPath == "" {
		dbPath = defaultDBPath
	}

	return Config{
		Token:   token,
		GuildID: os.Getenv("DISCORD_GUILD_ID"),
		DBPath:  dbPath,
	}, nil
}
