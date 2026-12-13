package config

import "testing"

func TestLoadRequiresToken(t *testing.T) {
	t.Setenv("DISCORD_TOKEN", "")
	_, err := Load()
	if err == nil {
		t.Fatal("expected error when DISCORD_TOKEN is empty")
	}
}

func TestLoadDefaultsAndOverrides(t *testing.T) {
	t.Setenv("DISCORD_TOKEN", "tok-123")
	t.Setenv("DISCORD_GUILD_ID", "guild-456")
	t.Setenv("DB_PATH", "")

	cfg, err := Load()
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if cfg.Token != "tok-123" || cfg.GuildID != "guild-456" || cfg.DBPath != "./alpha.db" {
		t.Fatalf("unexpected config: %+v", cfg)
	}
}

func TestLoadCustomDBPath(t *testing.T) {
	t.Setenv("DISCORD_TOKEN", "tok-123")
	t.Setenv("DISCORD_GUILD_ID", "")
	t.Setenv("DB_PATH", "/tmp/custom.db")

	cfg, err := Load()
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if cfg.Token != "tok-123" || cfg.GuildID != "" || cfg.DBPath != "/tmp/custom.db" {
		t.Fatalf("unexpected config: %+v", cfg)
	}
}
