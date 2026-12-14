package config

import (
	"os"
	"path/filepath"
	"testing"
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
	if cfg.Token != "tok-123" || cfg.BotName != "Alpha" || cfg.DBPath != "./alpha.db" {
		t.Fatalf("unexpected config: %+v", cfg)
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
