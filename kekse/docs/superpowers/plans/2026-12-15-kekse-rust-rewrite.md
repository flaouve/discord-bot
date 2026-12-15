# Kekse Discord Bot — Rust Rewrite Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Rewrite the Go Discord bot in `/workspace/discord-bot/kekse` into idiomatic, production-ready Rust (`kekse-bot`) on branch `feat/kekse-rust-rewrite` with 100% behavioral, database, configuration, UI, and test parity against the Go baseline while leaving `master` untouched.

**Architecture:** Clean layered modular crate (`kekse_bot` library + `kekse-bot` binary) mirroring the Go package boundaries (`config`, `store`, `bot`, `moderation`, `onboarding`, `rules`, `logging`, `setup`, and app wiring in `lib.rs`/`main.rs`). A platform-neutral `DiscordClient` async trait and `Router` decouple all Discord business logic from Serenity 0.12 so all 103 baseline tests execute deterministically without network access, while `SerenityAdapter` bridges live Serenity gateway/HTTP/cache calls.

**Tech Stack:** Rust 2021 (`rustc`/`cargo` 1.100+), `serenity = "0.12"` (`rustls_backend`, `cache`, `model`, `gateway`, `client`, `utils`, `chrono`), `tokio = "1"`, `tokio-util = "0.7"`, `rusqlite = "0.32"` (`bundled`, `chrono`), `chrono = "0.4"`, `serde` / `serde_json`, `tracing` / `tracing-subscriber` (`json`, `env-filter`), `thiserror = "2"`, `async-trait = "0.1"`.

**Spec:** Existing design spec `docs/superpowers/specs/2026-12-13-alpha-discord-bot-design.md` and the Go baseline snapshot at `dc2e1e3` on branch `feat/kekse-rust-rewrite` (`master` at `ed43774` remains unmodified).

---

## Global Constraints

- **Git isolation:** Perform all work on `feat/kekse-rust-rewrite`; never modify or merge into `master`.
- **SQLite compatibility:** Existing `kekse.db` files MUST remain 100% schema- and data-compatible, including `CURRENT_TIMESTAMP` (`YYYY-MM-DD HH:MM:SS`) parsing and `PRAGMA` settings (`foreign_keys=ON`, `busy_timeout=5000`, file `journal_mode=WAL`, `synchronous=NORMAL`).
- **Concurrency safety:** Never hold `std::sync::Mutex` across `.await` points in `store`; all SQLite operations execute inside short synchronous lock scopes.
- **UI & Discord limits:** Keep all Discord UI bounds intact (<=25 select options, <=100 char labels/values/placeholders/custom_ids, <=80 char button labels, <=45 char modal labels, max 5 action rows / 5 modal rows, <=6000 total embed chars, <=2000 plain-text chars, <=25 fields).
- **Exact command & event parity:** Register the exact 14 slash commands (never `/mute`, `/modlog`, `/welcome`, `/autorole`), all 17 Discord gateway intents, all 12 logging categories, and all 77 logging event types.
- **TDD & verification gates:** Write failing tests first (RED), implement minimal passing code (GREEN), and verify `cargo test --all-targets`, `cargo clippy --all-targets -- -D warnings`, and `cargo build --release` exit `0` with zero warnings.

## Review Focus

1. **SQLite `CURRENT_TIMESTAMP` format compatibility:** Legacy `warnings` and `rules` rows store `"YYYY-MM-DD HH:MM:SS"` UTC timestamps; `parse_sqlite_datetime` must accept both SQLite datetime strings and RFC3339 without failing on existing databases (pinned in `tests/store_tests.rs`).
2. **`.env` precedence and token prefix normalization:** Process environment variables must override `.env` entries, missing `.env` must be ignored, and optional `"Bot "` prefix in `DISCORD_TOKEN` must be stripped cleanly for Serenity (pinned in `tests/config_tests.rs` and `src/lib.rs`).
3. **Interaction token & nil-session safety:** `Interaction` must carry `token: String` so `SerenityAdapter` can respond/edit/followup via `Http`, while an uninitialized adapter returns `DiscordError::NilSession` / empty lookup strings without panicking (pinned in `tests/bot_tests.rs`).
4. **Coherent read-cache invalidation & transactions:** `LogRepo::set_category_enabled` must atomically clear per-event `enabled` overrides inside a transaction without wiping `channel_id` or `embed_override`, and invalidate the guild cache (pinned in `tests/store_tests.rs`).
5. **UTF-8 boundary safety & panic isolation:** `truncate_runes` and formatter truncation must never split multi-byte UTF-8 characters (e.g., `"şğıöçü"`), and `Router` must isolate panics/errors in handlers without crashing the gateway shard (pinned in `tests/bot_tests.rs` and `tests/logging_tests.rs`).

---

## Go-to-Rust Migration Mapping

### Source & Test Modules

| Go Source / Test | Rust Target | Milestone |
|---|---|---|
| `cmd/bot/main.go` | `src/main.rs`, `src/lib.rs` | M1 (stub), M3 (full) |
| `cmd/bot/main_test.go` (6 tests) | `tests/app_e2e_tests.rs` | M3 |
| `internal/config/config.go` | `src/config/mod.rs` | M1 |
| `internal/config/config_test.go` (6 tests) | `tests/config_tests.rs` | M1 |
| `internal/store/sqlite.go`, `migrations.go` | `src/store/mod.rs` | M1 |
| `internal/store/guild_repo.go` | `src/store/guild_repo.rs` | M1 |
| `internal/store/warning_repo.go` | `src/store/warning_repo.rs` | M1 |
| `internal/store/rule_repo.go` | `src/store/rule_repo.rs` | M1 |
| `internal/store/log_types.go` | `src/store/log_types.rs` | M1 |
| `internal/store/log_repo.go` | `src/store/log_repo.rs` | M1 |
| `internal/store/timed_ban_repo.go` | `src/store/timed_ban_repo.rs` | M1 |
| `internal/store/store_test.go` (13 tests) | `tests/store_tests.rs` | M1 |
| `internal/bot/client.go` | `src/bot/{types.rs,client.rs,serenity_adapter.rs}` | M1, M3 (events) |
| `internal/bot/router.go` | `src/bot/router.rs` | M1 |
| `internal/bot/permissions.go` | `src/bot/permissions.rs` | M1 |
| `internal/bot/embed.go` | `src/bot/embed.rs` | M1 |
| `internal/bot/audit.go` | `src/bot/audit.rs` | M1 |
| `internal/bot/router_test.go` (10 tests) | `tests/bot_tests.rs` | M1 |
| *(shared test helper)* | `tests/common/mod.rs` | M1 |
| `internal/moderation/{duration,commands,service}.go` | `src/moderation/{mod,duration,service}.rs` | M2 (2A) |
| `internal/moderation/moderation_test.go` (19 tests) | `tests/moderation_tests.rs` | M2 (2A) |
| `internal/onboarding/{commands,service}.go` | `src/onboarding/{mod,service}.rs` | M2 (2B) |
| `internal/onboarding/onboarding_test.go` (8 tests) | `tests/onboarding_tests.rs` | M2 (2B) |
| `internal/rules/{commands,service}.go` | `src/rules/{mod,service}.rs` | M2 (2B) |
| `internal/rules/rules_test.go` (7 tests) | `tests/rules_tests.rs` | M2 (2B) |
| `internal/logging/{types,cache,formatter,service,handlers_*}.go` | `src/logging/{mod,types,cache,formatter,service,handlers_*}.rs` | M2 (2C) |
| `internal/logging/logging_test.go` (17 tests) | `tests/logging_tests.rs` | M2 (2C) |
| `internal/setup/{commands,service,help,settings_panel,log_panel,wizard}.go` | `src/setup/{mod,service,help,settings_panel,log_panel,wizard}.rs` | M2 (2D) |
| `internal/setup/setup_test.go` (17 tests) | `tests/setup_tests.rs` | M2 (2D) |

### Commands, Events, Config & Build Artifacts

- **Slash Commands (14):** `/ban`, `/unban`, `/kick`, `/timeout`, `/untimeout`, `/warn`, `/warnings`, `/rolemenu`, `/rules` (`view`), `/rules-manage`, `/setup`, `/settings`, `/embed`, `/help`.
- **Gateway Intents (17):** `GUILDS`, `GUILD_MEMBERS`, `GUILD_MODERATION`, `GUILD_EMOJIS_AND_STICKERS`, `GUILD_INTEGRATIONS`, `GUILD_WEBHOOKS`, `GUILD_INVITES`, `GUILD_VOICE_STATES`, `GUILD_PRESENCES`, `GUILD_MESSAGES`, `GUILD_MESSAGE_REACTIONS`, `GUILD_MESSAGE_TYPING`, `MESSAGE_CONTENT`, `GUILD_SCHEDULED_EVENTS`, `AUTO_MODERATION_CONFIGURATION`, `AUTO_MODERATION_EXECUTION`, `GUILD_MESSAGE_POLLS`.
- **Database Tables (7 + 2 indexes):** `guild_settings` (11 cols), `warnings`, `rules`, `guild_log_config`, `guild_log_categories`, `guild_log_events`, `timed_bans`, `idx_timed_bans_expires_at`, `idx_warnings_guild_user_id`.
- **Logging Registry:** 12 categories (`moderation` default-enabled; 11 categories default-disabled) and 77 canonical `LogEventType` variants; 3 routing modes (`single`, `per_category`, `per_event`).
- **Config Env Vars:** `DISCORD_TOKEN` (required), `BOT_NAME` (`Kekse`), `DB_PATH` (`./kekse.db`), `ENV_FILE` (`.env`), `LOG_LEVEL` (`info`), `BAN_EXPIRY_INTERVAL` (`15s`), `SESSION_MAX_MESSAGES` (`100`).
- **Build & Runtime Artifacts (Milestone 3):** `Dockerfile` (multi-stage `rust:1-bookworm` -> `debian:bookworm-slim` producing `/app/kekse-bot` running as non-root `app` with `DB_PATH=/data/kekse.db`), `docker-compose.yml`, `.dockerignore` (`target/` added), `.gitignore` (`target/`, `**/*.rs.bk` added; `Cargo.lock` tracked), `mise.toml` (Rust tasks), `.env.example` (preserved keys/defaults), and removal of `go.mod`, `go.sum`, `cmd/`, `internal/` after full verification.

---

## Milestone 1: Foundation (`config`, `store`, `bot`)

### Task 1: Crate Skeleton & Cargo Manifest

**Files:**
- Create: `Cargo.toml`
- Create: `src/lib.rs`, `src/main.rs`
- Create: placeholder `src/{moderation,onboarding,rules,logging,setup}/mod.rs`

**Interfaces:**
- Produces: crate `kekse` (`kekse_bot` lib, `kekse-bot` bin) exporting `pub mod config; pub mod store; pub mod bot; pub mod moderation; pub mod onboarding; pub mod rules; pub mod logging; pub mod setup;`

- [x] **Step 1:** Create `Cargo.toml` with package `kekse`, `edition = "2021"`, `[lib] name = "kekse_bot"`, `[[bin]] name = "kekse-bot"`, core dependencies (`serenity = "0.12"`, `tokio`, `tokio-util = "0.7"`, `rusqlite` bundled+chrono, `async-trait`, `chrono`, `serde`, `serde_json`, `tracing`, `tracing-subscriber`, `thiserror`), and `dev-dependencies` (`tempfile = "3"`).
- [x] **Step 2:** Create `src/lib.rs` declaring all 8 public modules, `src/main.rs` stub, and empty placeholder `mod.rs` files for Milestone 2 modules.
- [x] **Step 3:** Run `PATH="/root/.cargo/bin:$PATH" cargo check --lib` to verify dependency resolution and `Cargo.lock` generation.

### Task 2: Environment Configuration (`src/config/mod.rs`)

**Files:**
- Create: `src/config/mod.rs`
- Test: `tests/config_tests.rs`

**Interfaces:**
- Produces: `Config { token, bot_name, db_path, log_level, ban_expiry_interval, session_max_messages }`, `LogLevel { Debug, Info, Warn, Error }`, `ConfigError`, `pub fn load() -> Result<Config, ConfigError>`, `pub fn parse_go_duration(raw: &str) -> Option<Duration>`.

- [x] **Step 1:** Write failing tests in `tests/config_tests.rs` covering all 6 Go config tests (`load_requires_token`, `load_defaults_and_overrides`, `load_custom_bot_name_and_db_path`, `load_reads_dot_env_file`, `load_optional_runtime_config_and_validation` with 5 invalid subcases, `load_custom_env_file`). Serialize env-mutating tests with a `std::sync::Mutex` guard and clean up env keys on drop.
- [x] **Step 2:** Run `PATH="/root/.cargo/bin:$PATH" cargo test --test config_tests` and verify it fails before implementation (RED).
- [x] **Step 3:** Implement `src/config/mod.rs`: `.env` parser (`export ` stripping, quotes stripping, no overwrite of existing env vars, ignoring missing `.env`), `LogLevel` parser (`debug`, `info`, `warn`/`warning`, `error`), Go duration parser (`ns`, `us`/`µs`, `ms`, `s`, `m`, `h`), and positive int parser.
- [x] **Step 4:** Run `PATH="/root/.cargo/bin:$PATH" cargo test --test config_tests` and confirm all 6 tests pass (GREEN).

### Task 3: SQLite Store & Repositories (`src/store/*`)

**Files:**
- Create: `src/store/{mod.rs,guild_repo.rs,warning_repo.rs,rule_repo.rs,log_types.rs,log_repo.rs,timed_ban_repo.rs}`
- Test: `tests/store_tests.rs`

**Interfaces:**
- Consumes: `rusqlite`, `chrono`
- Produces: `StoreError`, `SqliteDb` (`open`, `migrate`, `is_memory_dsn`, `parse_sqlite_datetime`), `GuildSettings`, `GuildRepo`, `Warning`, `WarningRepo`, `Rule`, `RuleRepo`, `RoutingMode`, `LogCategory` (12), `LogEventType` (77), `CategoryConfig`, `EventConfig`, `LogSettings`, `LogRepo`, `TimedBan`, `TimedBanRepo`.

- [x] **Step 1:** Write failing tests in `tests/store_tests.rs` porting all 13 `store_test.go` tests plus SQLite `CURRENT_TIMESTAMP` interop tests (`warnings` and `rules` rows written with SQLite `CURRENT_TIMESTAMP` parsed cleanly).
- [x] **Step 2:** Run `PATH="/root/.cargo/bin:$PATH" cargo test --test store_tests` and verify it fails (RED).
- [x] **Step 3:** Implement `src/store/mod.rs` (`SqliteDb`, PRAGMAs, transactional `migrate`, `ensure_column`, `parse_sqlite_datetime`), `guild_repo.rs`, `warning_repo.rs`, `rule_repo.rs`, `log_types.rs`, `log_repo.rs`, and `timed_ban_repo.rs`. Ensure no `Mutex` guard is ever held across `.await`.
- [x] **Step 4:** Run `PATH="/root/.cargo/bin:$PATH" cargo test --test store_tests` and confirm all tests pass (GREEN).

### Task 4: Bot Abstraction, Router, Permissions, Embeds & Serenity Adapter (`src/bot/*`)

**Files:**
- Create: `src/bot/{mod.rs,types.rs,client.rs,serenity_adapter.rs,router.rs,permissions.rs,embed.rs,audit.rs}`
- Create: `tests/common/mod.rs`
- Test: `tests/bot_tests.rs`

**Interfaces:**
- Produces: `DiscordClient` trait, `DiscordError`, `SerenityAdapter`, `Router`, `Permissions`, `Interaction` (with `token: String`), `InteractionResponse`, `Embed`, `MessageSend`, `ActionRow`, `Component`, `RoleInfo`, `ModAuditEntry`, `ModAuditLogger`, `permissions::*`, `embed::*`.

- [x] **Step 1:** Write `tests/common/mod.rs` (`FakeClient` with call recording and configurable guild/channel/role/member/permission/error fixtures, plus `open_memory_db()`) and write failing tests in `tests/bot_tests.rs` porting all 10 `router_test.go` tests.
- [x] **Step 2:** Run `PATH="/root/.cargo/bin:$PATH" cargo test --test bot_tests` and verify it fails (RED).
- [x] **Step 3:** Implement `src/bot/{types.rs,client.rs,serenity_adapter.rs,router.rs,permissions.rs,embed.rs,audit.rs,mod.rs}` with panic isolation (`tokio::spawn` task isolation), exact permission checks, rune-safe truncation, strict hex color parsing, and Serenity 0.12 HTTP/Cache adapter.
- [x] **Step 4:** Run `PATH="/root/.cargo/bin:$PATH" cargo test --test config_tests --test store_tests --test bot_tests` and `PATH="/root/.cargo/bin:$PATH" cargo clippy --all-targets -- -D warnings` and confirm zero errors and zero warnings (GREEN).

---

## Milestone 2: Feature Modules (Parallel Workers)

### Task 5 (Worker 2A): Moderation (`src/moderation/*`) — Completed
- **Files:** `src/moderation/{mod.rs,duration.rs,service.rs}`, `tests/moderation_tests.rs` (19 tests passing).
- **Interfaces:** Consumes `bot::*`, `store::{GuildRepo, WarningRepo, RuleRepo, TimedBanRepo}`; produces `parse_duration`, `format_duration`, `ModerationService`, `start_ban_expiry_worker`, `register`, `register_with_deps`.

### Task 6 (Worker 2B): Onboarding & Rules (`src/onboarding/*`, `src/rules/*`) — Completed
- **Files:** `src/onboarding/{mod.rs,service.rs}`, `src/rules/{mod.rs,service.rs}`, `tests/onboarding_tests.rs` (8 tests passing), `tests/rules_tests.rs` (7 tests passing).
- **Interfaces:** Consumes `bot::*`, `store::{GuildRepo, RuleRepo}`; produces `OnboardingService`, `onboarding::register`, `RulesService`, `rules::register`.

### Task 7 (Worker 2C): Comprehensive Event Logging (`src/logging/*`) — Completed
- **Files:** `src/logging/{mod.rs,types.rs,cache.rs,formatter.rs,service.rs,handlers_members.rs,handlers_messages.rs,handlers_server.rs}`, `tests/logging_tests.rs` (20 tests passing).
- **Interfaces:** Consumes `bot::*`, `store::{GuildRepo, LogRepo, TimedBanRepo, log_types::*}`; produces `LoggingService` (implementing `ModAuditLogger`), `StateCache` (500-msg FIFO, 15s dedup TTL), `Formatter`, all 77 event handlers, `serenity_bridge`, `start_dispatcher`.

### Task 8 (Worker 2D): Setup, Settings, Log Panel, Embed & Help (`src/setup/*`) — Completed
- **Files:** `src/setup/{mod.rs,service.rs,help.rs,settings_panel.rs,log_panel.rs,wizard.rs}`, `tests/setup_tests.rs` (17 tests passing).
- **Interfaces:** Consumes `bot::*`, `store::{GuildRepo, LogRepo, log_types::*}`; produces `SetupService`, `register`, `register_with_logs`, 4-step `/setup` wizard, `/settings`, `settings_log:` panel, `/embed`, `/help`.

---

## Milestone 3: App Wiring, Live Serenity Gateway, Artifacts & Go Cleanup

### Task 9: App Wiring, Serenity Event Loop & E2E Tests — Completed
- **Files:** `src/lib.rs`, `src/main.rs`, `src/bot/serenity_adapter.rs`, `tests/app_e2e_tests.rs` (6 tests passing).
- **Behavior:** Implemented `REQUIRED_GATEWAY_INTENTS` (17 intents), `WiredApp`, `build_app`, `build_app_with_config`, `cache_settings`, `normalize_bot_token`, `run`, `SerenityEventHandler` (`ready` global command sync + `ActivityData::playing`, dual dispatch of `interaction_create` and `guild_member_addition`, plus all typed logging gateway events via `serenity_bridge`), and graceful `SIGINT`/`SIGTERM` shutdown draining `ban_expiry_worker` and `log_dispatcher`.

### Task 10: Docker, CI, `mise.toml`, `.gitignore`, `.dockerignore` & Go Cleanup — Completed
- **Files:** `Dockerfile`, `docker-compose.yml`, `.dockerignore`, `.gitignore`, `mise.toml`, `.env.example`, `docs/superpowers/plans/2026-12-15-kekse-rust-rewrite.md`.
- **Behavior:** Updated `Dockerfile` to multi-stage Rust build (`rust:1-bookworm` -> `debian:bookworm-slim`), updated `.gitignore` / `.dockerignore` / `mise.toml`, removed obsolete Go source (`go.mod`, `go.sum`, `cmd/`, `internal/`), and verified `cargo test --all-targets` (107 tests), `cargo clippy --all-targets -- -D warnings`, and `cargo build --release`.

---

## Milestone 4: Black-Box Acceptance Verification

### Task 11: Final Acceptance Audit
- Verify `master` is untouched (`git diff master --stat` is clean/unchanged on `master`).
- Verify SQLite schema and `CURRENT_TIMESTAMP` compatibility with Go-era `kekse.db`.
- Run Gate 1 verification commands cleanly (`cargo test --all-targets`, `cargo clippy --all-targets -- -D warnings`, `cargo build --release`) and confirm all 103+ tests pass.
