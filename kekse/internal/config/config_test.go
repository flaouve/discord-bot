package config

import (
	"log/slog"
	"os"
	"path/filepath"
	"testing"
	"time"
)

func TestLoadRequiresToken(t *testing.T) {
	t.Chdir(t.TempDir())
	t.Setenv("DISCORD_TOKEN", "")
	_, err := Load()
	if err == nil {
		t.Fatal("expected error when DISCORD_TOKEN is empty")
	}
}

func TestLoadDefaultsAndOverrides(t *testing.T) {
	t.Chdir(t.TempDir())
	t.Setenv("DISCORD_TOKEN", "tok-123")
	t.Setenv("BOT_NAME", "")
	t.Setenv("DB_PATH", "")

	cfg, err := Load()
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if cfg.Token != "tok-123" || cfg.BotName != "Kekse" || cfg.DBPath != "./kekse.db" {
		t.Fatalf("unexpected config: %+v", cfg)
	}
	if cfg.LogLevel != slog.LevelInfo || cfg.BanExpiryInterval != 15*time.Second || cfg.SessionMaxMessages != 100 {
		t.Fatalf("unexpected runtime defaults: %+v", cfg)
	}
}

func TestLoadCustomBotNameAndDBPath(t *testing.T) {
	t.Chdir(t.TempDir())
	t.Setenv("DISCORD_TOKEN", "tok-123")
	t.Setenv("BOT_NAME", "Atlas")
	t.Setenv("DB_PATH", "/tmp/custom.db")

	cfg, err := Load()
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if cfg.BotName != "Atlas" || cfg.DBPath != "/tmp/custom.db" {
		t.Fatalf("unexpected config: %+v", cfg)
	}
}

func TestLoadReadsDotEnvFile(t *testing.T) {
	dir := t.TempDir()
	envContent := "# Bot config\nDISCORD_TOKEN=\"dot-tok-999\"\nBOT_NAME='Gopher'\nDB_PATH=./data/bot.db\n"
	if err := os.WriteFile(filepath.Join(dir, ".env"), []byte(envContent), 0o600); err != nil {
		t.Fatalf("write .env: %v", err)
	}
	t.Chdir(dir)

	// Ensure process env vars are unset so .env values are picked up.
	t.Setenv("DISCORD_TOKEN", "")
	t.Setenv("BOT_NAME", "")
	t.Setenv("DB_PATH", "")
	os.Unsetenv("DISCORD_TOKEN")
	os.Unsetenv("BOT_NAME")
	os.Unsetenv("DB_PATH")

	cfg, err := Load()
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if cfg.Token != "dot-tok-999" || cfg.BotName != "Gopher" || cfg.DBPath != "./data/bot.db" {
		t.Fatalf("unexpected config from .env: %+v", cfg)
	}
}

func TestLoadOptionalRuntimeConfigAndValidation(t *testing.T) {
	t.Chdir(t.TempDir())
	t.Setenv("DISCORD_TOKEN", "tok-123")
	t.Setenv("LOG_LEVEL", "debug")
	t.Setenv("BAN_EXPIRY_INTERVAL", "30s")
	t.Setenv("SESSION_MAX_MESSAGES", "250")

	cfg, err := Load()
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if cfg.LogLevel != slog.LevelDebug {
		t.Fatalf("expected LogLevel debug, got %v", cfg.LogLevel)
	}
	if cfg.BanExpiryInterval != 30*time.Second {
		t.Fatalf("expected BanExpiryInterval 30s, got %v", cfg.BanExpiryInterval)
	}
	if cfg.SessionMaxMessages != 250 {
		t.Fatalf("expected SessionMaxMessages 250, got %d", cfg.SessionMaxMessages)
	}

	invalidCases := []struct {
		name string
		key  string
		val  string
	}{
		{"invalid log level", "LOG_LEVEL", "verbose"},
		{"invalid ban expiry duration", "BAN_EXPIRY_INTERVAL", "not-a-duration"},
		{"non-positive ban expiry", "BAN_EXPIRY_INTERVAL", "0s"},
		{"invalid session max messages", "SESSION_MAX_MESSAGES", "abc"},
		{"non-positive session max messages", "SESSION_MAX_MESSAGES", "0"},
	}

	for _, tc := range invalidCases {
		t.Run(tc.name, func(t *testing.T) {
			t.Setenv("LOG_LEVEL", "")
			t.Setenv("BAN_EXPIRY_INTERVAL", "")
			t.Setenv("SESSION_MAX_MESSAGES", "")
			t.Setenv(tc.key, tc.val)
			if _, err := Load(); err == nil {
				t.Fatalf("expected error for %s=%q", tc.key, tc.val)
			}
		})
	}
}

func TestLoadCustomEnvFile(t *testing.T) {
	dir := t.TempDir()
	customPath := filepath.Join(dir, "custom.env")
	envContent := "DISCORD_TOKEN=custom-tok\nBOT_NAME=CookieBot\n"
	if err := os.WriteFile(customPath, []byte(envContent), 0o600); err != nil {
		t.Fatalf("write custom.env: %v", err)
	}
	t.Chdir(dir)
	t.Setenv("ENV_FILE", customPath)
	os.Unsetenv("DISCORD_TOKEN")
	os.Unsetenv("BOT_NAME")

	cfg, err := Load()
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if cfg.Token != "custom-tok" || cfg.BotName != "CookieBot" {
		t.Fatalf("unexpected config from ENV_FILE: %+v", cfg)
	}
}
