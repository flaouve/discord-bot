# Alpha Discord Bot MVP Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Build a modular, unit-tested Discord bot in Go (`discordgo` + `modernc.org/sqlite`) with `devenv` toolchain setup, moderation & audit logging, onboarding (welcome, autorole, button role menus), and a runnable `cmd/bot/main.go` entrypoint.

**Architecture:** Clean domain-sliced packages (`internal/config`, `internal/store`, `internal/bot`, `internal/moderation`, `internal/onboarding`) wired together in `cmd/bot/main.go`. All Discord API calls pass through a narrow `bot.DiscordClient` interface so every handler and service is tested in-memory with a fake client and `:memory:` SQLite without a live Discord token.

**Tech Stack:** `devenv` (via `toolbox enter nix`), Go 1.26+, `github.com/bwmarrin/discordgo`, `modernc.org/sqlite`, `log/slog`, `testing`

**Spec:** `docs/superpowers/specs/2026-12-13-alpha-discord-bot-design.md`

## Global Constraints

- **Development Environment:** Commands (`go test`, `go build`, `git`) run inside the `nix` toolbox container (`toolbox enter nix`) with `devenv` (`devenv.nix` / `devenv.yaml`).
- **Language & Runtime:** Go `1.26+` (`linux/amd64`), single binary entrypoint at `cmd/bot/main.go`.
- **Discord Library:** `github.com/bwmarrin/discordgo` using Gateway Intents: `IntentsGuilds | IntentsGuildMembers | IntentsGuildMessages`.
- **Database:** `modernc.org/sqlite` (pure Go, CGO-free) via `database/sql` with `PRAGMA foreign_keys = ON` and `PRAGMA journal_mode = WAL` (or in-memory `:memory:` for tests).
- **Logging:** Standard library `log/slog` structured JSON/text logging; no third-party logger.
- **Testability:** All Discord API interactions in handlers/services go through an `internal/bot.DiscordClient` interface so all business logic and handlers are unit-tested without a live Discord connection.
- **Configuration:** Environment variables only (`DISCORD_TOKEN` required, `DISCORD_GUILD_ID` optional for dev command scoping, `DB_PATH` default `./alpha.db`).

## Review Focus

1. **Moderation timeout bounds & malformed durations (`<= 0`, `> 28*24h`, invalid string):** Must reply ephemerally with a validation error without calling `GuildMemberTimeout` or writing to modlog (tested in Task 5).
2. **Self-targeting or bot-targeting on moderation (`/ban`, `/kick`, `/timeout`, `/warn`):** Must reject with an ephemeral error before any Discord API mutation or DB insert (tested in Task 5).
3. **Partial guild config in `GuildRepo.Upsert` (e.g., setting `/welcome` must not wipe `modlog_channel_id` or `autorole_id`):** Must preserve existing columns when updating a single feature's settings (tested in Task 3).
4. **Role-menu button click when Discord returns an error (missing permissions / deleted role):** Must return a clean ephemeral error message without crashing (tested in Task 6).
5. **Unconfigured welcome/autorole on `GuildMemberAdd` or unavailable guild name:** Must be a safe no-op when unconfigured, and fall back to guild ID if `GuildName` returns empty (tested in Task 6).

---

### Task 1: Project Scaffolding, `devenv`, Git Init & Config

**Files:**
- Create: `devenv.nix`
- Create: `devenv.yaml`
- Create: `go.mod`
- Create: `.env.example`
- Create: `internal/config/config.go`
- Test: `internal/config/config_test.go`

**Interfaces:**
- Consumes: none
- Produces:
  - `type Config struct { Token string; GuildID string; DBPath string }`
  - `func Load() (Config, error)`

- [ ] **Step 1: Initialize `devenv`, git, Go module, and `.env.example`**

Inside `toolbox enter nix`:
Create `devenv.yaml` (nixpkgs input) and `devenv.nix` enabling `languages.go.enable = true;` and `packages = [ pkgs.sqlite pkgs.git ];`.
Run:
```bash
devenv shell -- bash -c "git init && go mod init alpha-bot"
```
Create `.env.example` with `DISCORD_TOKEN=`, `DISCORD_GUILD_ID=`, `DB_PATH=./alpha.db`.

- [ ] **Step 2: Write the failing test in `internal/config/config_test.go`**

```go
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
```

- [ ] **Step 3: Run test to verify it fails**

Run: `go test ./internal/config/... -v`
Expected: FAIL with package/undefined `Load`.

- [ ] **Step 4: Implement `Config` and `Load() (Config, error)` in `internal/config/config.go`**

Read `DISCORD_TOKEN`, `DISCORD_GUILD_ID`, and `DB_PATH` via `os.Getenv`. Return an error if `DISCORD_TOKEN` is empty; default `DBPath` to `"./alpha.db"` when `DB_PATH` is empty.

- [ ] **Step 5: Run test to verify it passes**

Run: `go test ./internal/config/... -v`
Expected: PASS (`TestLoadRequiresToken`, `TestLoadDefaultsAndOverrides`).

- [ ] **Step 6: Commit**

```bash
git add devenv.nix devenv.yaml go.mod .env.example internal/config/
git commit -m "chore: scaffold devenv, go module, and env config loader"
```

---

### Task 2: SQLite Store & Migrations

**Files:**
- Create: `internal/store/sqlite.go`
- Create: `internal/store/migrations.go`
- Test: `internal/store/store_test.go`

**Interfaces:**
- Consumes: `modernc.org/sqlite`, `database/sql`
- Produces:
  - `func Open(dsn string) (*sql.DB, error)`
  - `func Migrate(ctx context.Context, db *sql.DB) error`

- [ ] **Step 1: Add `modernc.org/sqlite` dependency**

Run: `go get modernc.org/sqlite`

- [ ] **Step 2: Write the failing test in `internal/store/store_test.go`**

```go
package store

import (
	"context"
	"testing"
)

func TestOpenAndMigrateCreatesTables(t *testing.T) {
	db, err := Open(":memory:")
	if err != nil {
		t.Fatalf("Open failed: %v", err)
	}
	defer db.Close()

	if err := Migrate(context.Background(), db); err != nil {
		t.Fatalf("Migrate failed: %v", err)
	}
	if err := Migrate(context.Background(), db); err != nil {
		t.Fatalf("second Migrate failed: %v", err)
	}

	tables := []string{"guild_settings", "warnings"}
	for _, tbl := range tables {
		var name string
		err := db.QueryRow(`SELECT name FROM sqlite_master WHERE type='table' AND name=?`, tbl).Scan(&name)
		if err != nil || name != tbl {
			t.Fatalf("expected table %q to exist, err=%v", tbl, err)
		}
	}
}
```

- [ ] **Step 3: Run test to verify it fails**

Run: `go test ./internal/store/... -v`
Expected: FAIL with undefined `Open` / `Migrate`.

- [ ] **Step 4: Implement `Open` in `internal/store/sqlite.go` and `Migrate` in `internal/store/migrations.go`**

- `Open(dsn string) (*sql.DB, error)`: opens `"sqlite"`, runs `PRAGMA foreign_keys = ON;`, and if `dsn != ":memory:"` runs `PRAGMA journal_mode = WAL;`. Sets `db.SetMaxOpenConns(1)` for SQLite write serialization.
- `Migrate(ctx context.Context, db *sql.DB) error`: executes `CREATE TABLE IF NOT EXISTS` statements for:
  - `guild_settings` (`guild_id TEXT PRIMARY KEY`, `modlog_channel_id TEXT NOT NULL DEFAULT ''`, `welcome_channel_id TEXT NOT NULL DEFAULT ''`, `welcome_message TEXT NOT NULL DEFAULT ''`, `autorole_id TEXT NOT NULL DEFAULT ''`)
  - `warnings` (`id INTEGER PRIMARY KEY AUTOINCREMENT`, `guild_id TEXT NOT NULL`, `user_id TEXT NOT NULL`, `moderator_id TEXT NOT NULL`, `reason TEXT NOT NULL`, `created_at DATETIME NOT NULL DEFAULT CURRENT_TIMESTAMP`)

- [ ] **Step 5: Run test to verify it passes**

Run: `go test ./internal/store/... -v`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add go.mod go.sum internal/store/
git commit -m "feat(store): add sqlite connection and schema migrations"
```

---

### Task 3: Domain Repositories (`GuildRepo`, `WarningRepo`)

**Files:**
- Create: `internal/store/guild_repo.go`
- Create: `internal/store/warning_repo.go`
- Modify: `internal/store/store_test.go`

**Interfaces:**
- Consumes: `*sql.DB` from Task 2
- Produces:
  - `type GuildSettings struct { GuildID, ModlogChannelID, WelcomeChannelID, WelcomeMessage, AutoroleID string }`
  - `type GuildRepo struct` with `Get(ctx, guildID string) (GuildSettings, error)`, `Upsert(ctx, GuildSettings) error`
  - `type Warning struct { ID int64; GuildID, UserID, ModeratorID, Reason string; CreatedAt time.Time }`
  - `type WarningRepo struct` with `Add(ctx, guildID, userID, modID, reason string) (int64, error)`, `ListRecent(ctx, guildID, userID string, limit int) ([]Warning, error)`

- [ ] **Step 1: Write failing repository tests in `internal/store/store_test.go`**

Add `TestGuildRepoGetAndPreserveFields` and `TestWarningRepoAddAndList`:
- `Get` on an unknown `guildID` returns zero-value `GuildSettings{GuildID: guildID}` with `nil` error.
- Read-modify-write pattern (`Get` -> set `ModlogChannelID` -> `Upsert` -> `Get` -> set `WelcomeChannelID` -> `Upsert`) preserves `ModlogChannelID` (Review Focus #3).
- `WarningRepo.ListRecent` returns most recent warnings up to `limit` in descending `id` order.

- [ ] **Step 2: Run tests to verify they fail**

Run: `go test ./internal/store/... -v`
Expected: FAIL with undefined `GuildRepo` / `WarningRepo`.

- [ ] **Step 3: Implement `guild_repo.go` and `warning_repo.go`**

Use parameterized SQL (`?` placeholders) and `INSERT ... ON CONFLICT(guild_id) DO UPDATE`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `go test ./internal/store/... -v`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add internal/store/
git commit -m "feat(store): add guild settings and warning repositories"
```

---

### Task 4: Discord Client Interface & Interaction Router

**Files:**
- Create: `internal/bot/client.go`
- Create: `internal/bot/router.go`
- Test: `internal/bot/router_test.go`

**Interfaces:**
- Consumes: `github.com/bwmarrin/discordgo`
- Produces:
  - `type DiscordClient interface` covering:
    - `BotUserID() string`
    - `GuildName(guildID string) string`
    - `InteractionRespond(i *discordgo.Interaction, resp *discordgo.InteractionResponse) error`
    - `ChannelMessageSendEmbed(channelID string, embed *discordgo.MessageEmbed) (*discordgo.Message, error)`
    - `ChannelMessageSendComplex(channelID string, data *discordgo.MessageSend) (*discordgo.Message, error)`
    - `GuildBanCreateWithReason(guildID, userID, reason string, deleteMessageDays int) error`
    - `GuildMemberDeleteWithReason(guildID, userID, reason string) error`
    - `GuildMemberTimeout(guildID, userID string, until *time.Time) error`
    - `GuildMemberRoleAdd(guildID, userID, roleID string) error`
    - `GuildMemberRoleRemove(guildID, userID, roleID string) error`
    - `MemberHasRole(guildID, userID, roleID string) (bool, error)`
  - `type SessionAdapter struct` implementing `DiscordClient` over `*discordgo.Session`
  - `type CommandHandler func(ctx context.Context, client DiscordClient, i *discordgo.InteractionCreate)`
  - `type ComponentHandler func(ctx context.Context, client DiscordClient, i *discordgo.InteractionCreate)`
  - `type Router struct` with `NewRouter(logger *slog.Logger) *Router`, `RegisterCommand(def *discordgo.ApplicationCommand, requiredPerm int64, h CommandHandler)`, `RegisterComponent(prefix string, h ComponentHandler)`, `RegisterMemberAdd(h func(context.Context, DiscordClient, *discordgo.GuildMemberAdd))`, `Commands() []*discordgo.ApplicationCommand`, `HandleInteraction(ctx context.Context, client DiscordClient, i *discordgo.InteractionCreate)`, `HandleMemberAdd(ctx context.Context, client DiscordClient, m *discordgo.GuildMemberAdd)`
  - `func ReplyEphemeral(client DiscordClient, i *discordgo.Interaction, content string)`
  - `func HasPermission(member *discordgo.Member, perm int64) bool`

- [ ] **Step 1: Add `github.com/bwmarrin/discordgo` dependency**

Run: `go get github.com/bwmarrin/discordgo`

- [ ] **Step 2: Write the failing test in `internal/bot/router_test.go`**

- `TestRouterDispatchesCommandAndChecksPermissions`: registers a command requiring `discordgo.PermissionBanMembers`; invokes with a member lacking permission -> expects ephemeral `"You do not have permission to use this command."` and handler NOT called; invokes with permission -> handler called.
- `TestRouterDispatchesComponentByPrefix`: registers prefix `"role_toggle:"`, sends `custom_id: "role_toggle:123"`, verifies handler is called.

- [ ] **Step 3: Run test to verify it fails**

Run: `go test ./internal/bot/... -v`
Expected: FAIL.

- [ ] **Step 4: Implement `internal/bot/client.go` and `internal/bot/router.go`**

In `HasPermission`, check `member != nil && ((member.Permissions&perm) == perm || (member.Permissions&discordgo.PermissionAdministrator) == discordgo.PermissionAdministrator)`. Route components by matching prefix (`strings.HasPrefix`).

- [ ] **Step 5: Run test to verify it passes**

Run: `go test ./internal/bot/... -v`
Expected: PASS.

- [ ] **Step 6: Commit**

```bash
git add go.mod go.sum internal/bot/
git commit -m "feat(bot): add DiscordClient interface, SessionAdapter, and interaction router"
```

---

### Task 5: Moderation & Audit Logging

**Files:**
- Create: `internal/moderation/service.go`
- Create: `internal/moderation/commands.go`
- Test: `internal/moderation/moderation_test.go`

**Interfaces:**
- Consumes: `internal/bot.DiscordClient`, `internal/bot.Router`, `internal/store.GuildRepo`, `internal/store.WarningRepo`
- Produces:
  - `func Register(r *bot.Router, guilds *store.GuildRepo, warnings *store.WarningRepo)`
  - Slash commands: `/ban`, `/kick`, `/timeout`, `/warn`, `/warnings`, `/modlog`

- [ ] **Step 1: Write failing tests in `internal/moderation/moderation_test.go`**

Using a mock `DiscordClient` and `:memory:` SQLite:
- `TestBanRejectsSelfAndBot`: invoking `/ban` targeting invoker or `client.BotUserID()` responds ephemerally and does NOT call `GuildBanCreateWithReason` (Review Focus #2).
- `TestBanLogsToModlogChannel`: configures `modlog_channel_id`, runs `/ban` with reason `"spam"`, verifies `GuildBanCreateWithReason` called with `"spam"` and an embed sent to `modlog_channel_id`.
- `TestTimeoutRejectsInvalidOrOutOfBoundsDuration`: tests `"0s"`, `"-5m"`, `"700h"` (> 28 days), and `"abc"` — all reply ephemerally and never call `GuildMemberTimeout` (Review Focus #1).
- `TestTimeoutValidDuration`: `"10m"` calls `GuildMemberTimeout` with non-nil `until` ~10m in future.
- `TestWarnPersistsAndWarningsLists`: `/warn` saves to `WarningRepo` and posts modlog embed; `/warnings` replies with the saved warning.

- [ ] **Step 2: Run tests to verify they fail**

Run: `go test ./internal/moderation/... -v`
Expected: FAIL.

- [ ] **Step 3: Implement `internal/moderation/service.go` and `internal/moderation/commands.go`**

Enforce:
- Permissions: `PermissionBanMembers` (`/ban`), `PermissionKickMembers` (`/kick`), `PermissionModerateMembers` (`/timeout`, `/warn`, `/warnings`), `PermissionManageGuild` (`/modlog`).
- Self/bot guard: `targetID == invokerID || targetID == client.BotUserID()`.
- Default reason: `"No reason provided"` when empty.
- Timeout duration: `time.ParseDuration`, `0 < d <= 28*24*time.Hour`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `go test ./internal/moderation/... -v`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add internal/moderation/
git commit -m "feat(moderation): add ban, kick, timeout, warn, warnings, and modlog commands"
```

---

### Task 6: Onboarding & Bot Entrypoint (`cmd/bot/main.go`)

**Files:**
- Create: `internal/onboarding/service.go`
- Create: `internal/onboarding/commands.go`
- Test: `internal/onboarding/onboarding_test.go`
- Create: `cmd/bot/main.go`

**Interfaces:**
- Consumes: `internal/config`, `internal/store`, `internal/bot`, `internal/moderation`
- Produces:
  - `func Register(r *bot.Router, guilds *store.GuildRepo)`
  - Slash commands: `/welcome`, `/autorole`, `/rolemenu`
  - Component prefix: `role_toggle:`
  - Member add handler registered on `Router`
  - Runnable binary entrypoint `cmd/bot/main.go`

- [ ] **Step 1: Write failing tests in `internal/onboarding/onboarding_test.go`**

- `TestMemberAddSendsWelcomeAndAssignsAutorole`: configures `welcome_channel_id`, `welcome_message: "Welcome {user} to {server}!"`, and `autorole_id`; triggers `HandleMemberAdd`; asserts `ChannelMessageSendEmbed` contains `<@userID>` and guild name, and `GuildMemberRoleAdd` was called.
- `TestMemberAddUnconfiguredIsNoopAndFallsBackToGuildID`: unconfigured guild does nothing; configured welcome with empty `GuildName` uses `guildID` in `{server}` (Review Focus #5).
- `TestRoleToggleAddsAndRemovesRole`: clicks `role_toggle:role-1` when member lacks role -> calls `GuildMemberRoleAdd`; clicks again when member has role -> calls `GuildMemberRoleRemove`.
- `TestRoleToggleHandlesDiscordErrorGracefully`: when `GuildMemberRoleAdd` returns an error, responds ephemerally with an error message without panicking (Review Focus #4).

- [ ] **Step 2: Run tests to verify they fail**

Run: `go test ./internal/onboarding/... -v`
Expected: FAIL.

- [ ] **Step 3: Implement `internal/onboarding/service.go`, `internal/onboarding/commands.go`, and `cmd/bot/main.go`**

- `onboarding`: `/welcome` requires `PermissionManageGuild`; `/autorole` and `/rolemenu` require `PermissionManageRoles`. `/rolemenu` parses comma-separated role IDs/mentions (up to 5 buttons per row) and posts buttons with `custom_id: "role_toggle:" + roleID`.
- `cmd/bot/main.go`: loads `config.Load()`, opens & migrates SQLite, wires `GuildRepo`, `WarningRepo`, `bot.NewRouter(logger)`, `moderation.Register`, `onboarding.Register`, opens `discordgo` session with `IntentsGuilds | IntentsGuildMembers | IntentsGuildMessages`, syncs commands via `ApplicationCommandBulkOverwrite`, and blocks until `SIGINT`/`SIGTERM`.

- [ ] **Step 4: Run full test suite & build**

Run: `go test ./... -v && go build ./cmd/bot`
Expected: All tests PASS and `bot` binary builds cleanly.

- [ ] **Step 5: Commit**

```bash
git add internal/onboarding/ cmd/bot/
git commit -m "feat(onboarding,main): add welcome, autorole, role menus, and bot entrypoint"
```
