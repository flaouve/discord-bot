package config

import (
	"bufio"
	"errors"
	"fmt"
	"log/slog"
	"os"
	"strconv"
	"strings"
	"time"
)

const (
	defaultEnvFile            = ".env"
	defaultBotName            = "Kekse"
	defaultDBPath             = "./kekse.db"
	defaultLogLevel           = slog.LevelInfo
	defaultBanExpiryInterval  = 15 * time.Second
	defaultSessionMaxMessages = 100
)

// Config holds runtime configuration loaded from environment variables.
type Config struct {
	Token              string
	BotName            string
	DBPath             string
	LogLevel           slog.Level
	BanExpiryInterval  time.Duration
	SessionMaxMessages int
}

// Load reads configuration from .env (or ENV_FILE, if present) and environment variables,
// then validates required and optional fields.
func Load() (Config, error) {
	envFile := strings.TrimSpace(os.Getenv("ENV_FILE"))
	if envFile == "" {
		envFile = defaultEnvFile
	}
	if err := loadDotEnv(envFile); err != nil {
		return Config{}, err
	}

	token := strings.TrimSpace(os.Getenv("DISCORD_TOKEN"))
	if token == "" {
		return Config{}, errors.New("DISCORD_TOKEN is required")
	}

	botName := strings.TrimSpace(os.Getenv("BOT_NAME"))
	if botName == "" {
		botName = defaultBotName
	}

	dbPath := strings.TrimSpace(os.Getenv("DB_PATH"))
	if dbPath == "" {
		dbPath = defaultDBPath
	}

	logLevel, err := parseLogLevel(os.Getenv("LOG_LEVEL"))
	if err != nil {
		return Config{}, err
	}

	banExpiryInterval, err := parsePositiveDuration(os.Getenv("BAN_EXPIRY_INTERVAL"), "BAN_EXPIRY_INTERVAL", defaultBanExpiryInterval)
	if err != nil {
		return Config{}, err
	}

	sessionMaxMessages, err := parsePositiveInt(os.Getenv("SESSION_MAX_MESSAGES"), "SESSION_MAX_MESSAGES", defaultSessionMaxMessages)
	if err != nil {
		return Config{}, err
	}

	return Config{
		Token:              token,
		BotName:            botName,
		DBPath:             dbPath,
		LogLevel:           logLevel,
		BanExpiryInterval:  banExpiryInterval,
		SessionMaxMessages: sessionMaxMessages,
	}, nil
}

func parseLogLevel(raw string) (slog.Level, error) {
	trimmed := strings.ToLower(strings.TrimSpace(raw))
	if trimmed == "" {
		return defaultLogLevel, nil
	}
	switch trimmed {
	case "debug":
		return slog.LevelDebug, nil
	case "info":
		return slog.LevelInfo, nil
	case "warn", "warning":
		return slog.LevelWarn, nil
	case "error":
		return slog.LevelError, nil
	default:
		return 0, fmt.Errorf("invalid LOG_LEVEL %q: must be debug, info, warn, or error", raw)
	}
}

func parsePositiveDuration(raw, name string, fallback time.Duration) (time.Duration, error) {
	trimmed := strings.TrimSpace(raw)
	if trimmed == "" {
		return fallback, nil
	}
	d, err := time.ParseDuration(trimmed)
	if err != nil || d <= 0 {
		return 0, fmt.Errorf("invalid %s %q: must be a positive duration", name, raw)
	}
	return d, nil
}

func parsePositiveInt(raw, name string, fallback int) (int, error) {
	trimmed := strings.TrimSpace(raw)
	if trimmed == "" {
		return fallback, nil
	}
	n, err := strconv.Atoi(trimmed)
	if err != nil || n <= 0 {
		return 0, fmt.Errorf("invalid %s %q: must be a positive integer", name, raw)
	}
	return n, nil
}

func loadDotEnv(path string) error {
	f, err := os.Open(path)
	if err != nil {
		if errors.Is(err, os.ErrNotExist) {
			return nil
		}
		return err
	}
	defer f.Close()

	scanner := bufio.NewScanner(f)
	for scanner.Scan() {
		line := strings.TrimSpace(scanner.Text())
		if line == "" || strings.HasPrefix(line, "#") {
			continue
		}
		line = strings.TrimPrefix(line, "export ")

		key, val, ok := strings.Cut(line, "=")
		if !ok {
			continue
		}
		key = strings.TrimSpace(key)
		val = strings.TrimSpace(val)
		if key == "" {
			continue
		}
		if len(val) >= 2 && ((val[0] == '"' && val[len(val)-1] == '"') || (val[0] == '\'' && val[len(val)-1] == '\'')) {
			val = val[1 : len(val)-1]
		}

		if _, exists := os.LookupEnv(key); !exists {
			if err := os.Setenv(key, val); err != nil {
				return err
			}
		}
	}
	return scanner.Err()
}
