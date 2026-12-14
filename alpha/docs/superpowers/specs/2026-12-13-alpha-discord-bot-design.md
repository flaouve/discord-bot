# Alpha Discord Bot — Design Spec

## Overview
`alpha` is a modular, single-binary Discord bot written in Go using `discordgo` and an embedded SQLite database (`modernc.org/sqlite`). Phase 1 (MVP) provides server moderation with audit logging and member onboarding (welcome messages, autorole, button-based role menus).

## Development Environment
- **Toolchain Management:** Managed via `devenv` (`devenv.nix` / `devenv.yaml`) inside the `nix` toolbox container (`toolbox enter nix`), where `nix` and `devenv` are installed.
- **Provided Packages:** Go `1.26+`, `git`, and `sqlite` CLI for local inspection. All `go test` and `go build` commands run inside the `devenv` environment (`toolbox enter nix` -> `devenv shell`).

## Global Constraints
- **Language & Runtime:** Go `1.26+` (`linux/amd64`), single binary entrypoint at `cmd/bot/main.go`.
- **Discord Library:** `github.com/bwmarrin/discordgo` using Gateway Intents: `IntentsGuilds | IntentsGuildMembers | IntentsGuildMessages`.
- **Database:** `modernc.org/sqlite` (pure Go, CGO-free) via `database/sql` with `PRAGMA foreign_keys = ON` and `PRAGMA journal_mode = WAL` (or in-memory `:memory:` for tests).
- **Logging:** Standard library `log/slog` structured JSON/text logging; no third-party logger.
- **Testability:** All Discord API interactions in handlers/services go through an `internal/bot.DiscordClient` interface so all business logic and handlers are unit-tested without a live Discord connection.
- **Configuration:** Environment variables only (`DISCORD_TOKEN` required, `BOT_NAME` default `Alpha`, `DB_PATH` default `./alpha.db`). Slash commands are registered globally without requiring a guild ID in `.env`.

## Architecture
- `internal/config`: Loads and validates environment variables.
- `internal/store`: Manages SQLite connection, schema migrations, and typed repositories (`GuildRepo`, `WarningRepo`).
- `internal/bot`: Defines `DiscordClient` interface, `SessionAdapter` for `*discordgo.Session`, and `Router` for dispatching slash commands, button/select component interactions, and guild member join events with permission checks.
- `internal/moderation`: Moderation commands (`/ban`, `/kick`, `/timeout`, `/warn`, `/warnings`, `/modlog`) and audit-log embed dispatch.
- `internal/onboarding`: Welcome message + autorole on `GuildMemberAdd`, `/welcome`, `/autorole`, and button-based `/rolemenu`.
- `internal/setup`: `/setup` one-shot server configuration and `/settings` (`view`, `set`, `profile`) for post-setup updates and per-guild bot nickname.

## Feature Specifications

### 1. Moderation & Audit Logging
- **Permissions:** `/ban` requires `PermissionBanMembers`; `/kick` requires `PermissionKickMembers`; `/timeout`, `/warn`, `/warnings` require `PermissionModerateMembers`; `/modlog` requires `PermissionManageGuild`.
- **Self/Bot/Hierarchy Guard:** Reject targeting the invoking user, the bot itself, or empty reason defaults to `"No reason provided"`.
- **Timeout Duration:** Parsed via `time.ParseDuration` (e.g., `10m`, `2h`); must be `> 0` and `<= 28 * 24 * time.Hour` (Discord's 28-day limit).
- **Audit Log:** If a guild has a configured `modlog_channel_id`, every `ban`, `kick`, `timeout`, and `warn` posts an embed to that channel with action, target user ID, moderator ID, reason, and timestamp.
- **Warnings:** Persisted in `warnings` table (`id`, `guild_id`, `user_id`, `moderator_id`, `reason`, `created_at`). `/warnings` lists up to the 10 most recent warnings for a user.

### 2. Onboarding (Welcome, Autorole, Button Role Menus)
- **Welcome:** `/welcome channel:#ch message:"Welcome {user} to {server}!"` saves per-guild config. On `GuildMemberAdd`, `{user}` is replaced with `<@userID>` and `{server}` with the guild name (or guild ID fallback if name unavailable).
- **Autorole:** `/autorole role:@Role` sets `autorole_id` (or clears if omitted). On `GuildMemberAdd`, assigns the role if configured.
- **Role Menu:** `/rolemenu title:"..." roles:"@Role1,@Role2"` creates a message with buttons (`custom_id`: `role_toggle:<roleID>`). Clicking a button adds the role if the member lacks it, or removes it if they already have it, and replies ephemerally.

## Deferred to Phase 2 (Out of Scope for MVP)
- **Ticket / Support System:** `/ticket-setup`, `/ticket-close`, private channel creation, claim/close buttons, and transcript export.
- **Fun & Polls:** `/coinflip`, `/roll`, `/8ball`, and interactive `/poll`.
