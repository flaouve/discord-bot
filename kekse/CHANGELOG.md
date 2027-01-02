# Changelog

All notable changes to **Kekse** are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.13.1] - 2027-01-02

### Fixed
- **CI formatting:** Applied `rustfmt` (`cargo fmt`) across `src/math/graph.rs`, `src/math/mod.rs`, `src/math/parser.rs`, `tests/math_parser_tests.rs`, and `tests/math_wiring_tests.rs` so `qa-kekse` passes cleanly.

## [0.13.0] - 2027-01-02

### Added
- **`/math` and `/calc` `solve` / `learn` subcommands**: Added `evaluate_with_steps` (`MAX_STEPS = 32`) in `src/math/parser.rs` and converted both `/math` and `/calc` to `solve` (direct result) and `learn` (numbered step-by-step breakdown) subcommands with full `en`/`tr`/`de` localization and DM support.
- **Function Graphing (`graph: true`)**: Added zero-dependency PNG function plotting (`src/math/graph.rs`) using `image` and `ab_glyph` (`crate::fun::fonts`), supporting `f(x) = ...`, `y = ...`, variable assignments (`a=2; b=3; a*x + b`), `sin(x)` (`rad`/`deg`), and asymptote/discontinuity handling (`tan(x)`, `1/x`). When `graph: true`, only the rendered `graph.png` embed image is returned.
- Updated `/help` Utility entry to list `/math solve`, `/math learn`, `/calc solve`, and `/calc learn`.
- Added `tests/math_graph_tests.rs` and expanded `tests/math_parser_tests.rs` and `tests/math_wiring_tests.rs`.

## [0.12.0] - 2027-01-01

### Added
- **`/math` and `/calc` commands (`src/math/`)**: Zero-dependency pure-Rust expression calculator available in both guilds and DMs (`guild_only: false`), public by default with optional `ephemeral` and `angle` (`rad` default / `deg`) parameters and full `en`/`tr`/`de` localization.
- **Hybrid `f64` / log10-space big numbers**: Clean decimal formatting (`0.1+0.2` → `0.3`, `7/3` → `2.333333`) and O(1) scientific notation for overflowing powers and factorials (`51898^545`, `65849849!` via Stirling's approximation).
- **Strict variables & bounded matrices**: Semicolon-separated assignments (`x=5; sin(x)`), explicit function parentheses, and matrix operations (`+`, `-`, `*`, scalar ops, `det`, `inv`, `transpose`/`T`, `trace`) up to `8×8` with monospace code block formatting.
- Added `/math` and `/calc` to `/help` under `Utility`, updated `tests/app_e2e_tests.rs` command count to `58`, and added `GEMINI.md` project rules.

### Security
- Enforced hard DoS caps (`MAX_INPUT_LEN = 512`, `MAX_TOKENS = 256`, `MAX_RECURSION_DEPTH = 64`, `MAX_STATEMENTS = 16`, `MAX_MATRIX_DIM = 8`), zero `eval`, zero panicking `unwrap()`/`expect()` calls on untrusted input, and clean `MathError` handling for `0/0`, `1/0`, `(-1)!`, `sqrt(-1)`, `ln(0)`, singular matrices, and invalid operator sequences (`4-*7`).

## [0.11.3] - 2026-12-27

### Added
- **Confessions in `/settings`**: Added the `confessions` section, overview summary, and `Open in Settings` button from `/confess-config`, plus TempVoice and `/help` UI polish.
- Added integration tests for Confessions `/settings` controls (including fail-closed cross-guild and API-error channel checks) and TempVoice `/tempvoice setup` auto-publish edge cases (no interface, publish failure warning, interface channel change, and deferred ACK).

### Fixed
- **Security**: Switched `confess_ch` / `confess_approval_ch` guild ownership checks in `/settings` to fail-closed via a shared `verify_selected_channel_guild` helper reused with TempVoice.
- **Async**: Deferred `/tempvoice setup` ephemerally before channel verification GETs and `publish_control_panel` PATCH/POST calls to avoid Discord's 3-second interaction ACK timeout.
- **Concurrency**: Wrapped Confessions `/settings` read-modify-write mutations in `guild_lock` via a shared `mutate_confession_settings` helper to prevent lost updates.
- Logged `get_confession_settings` DB read errors with `tracing::warn!` instead of silently swallowing them, reused `SETTINGS_UI_PREFIX` in `/confess-config`, and cleaned up redundant qualifiers/indentation.

## [0.11.2] - 2026-12-27

### Fixed
- `/tempvoice setup` now automatically publishes the persistent control panel embed when an `interface` channel is configured (saving settings even if sending fails and warning the admin with permission guidance).

## [0.11.0] - 2026-12-27

### Added
- **TempVoice (`tempvoice`)**: Join-to-Create temporary voice channels with configurable creator channel, target category, interface channel, name template (`{user}`, `{username}`, `{display_name}`), default user limit (`0..=99`), default bitrate (`8..=96` kbps), and per-user anti-spam creation cooldown.
- **Persistent Control Panel & `/tempvoice` Command**: Interactive themed Discord embed control panel (`tv_ui:*`, `tv_modal:*`, EN/TR/DE) with Rename, Limit, Bitrate, Lock/Unlock, Hide/Unhide, Permit/Trust, Reject/Block, Kick, Transfer, Claim, and Delete controls, plus `/tempvoice` slash command subcommands (`setup`, `panel`, `status`, `disable`, and all room controls).
- **Unified `/settings` Integration**: Added `tempvoice` section and live overview summary to `/settings` (`settings_ui:tv_*`, `settings_modal:tv_defaults`).
- **Voice State Router Dispatch**: Added `VoiceStateUpdateEvent`, `Permissions::{CONNECT, SPEAK, MOVE_MEMBERS}`, `DiscordClient` voice helpers, and panic-isolated `Router::handle_voice_state_update` dispatch.

### Security
- Enforced strict room ownership (or `MANAGE_CHANNELS` / `ADMINISTRATOR`) on all room-mutation actions, owner-absence check on `claim`, and `MANAGE_GUILD` on all admin config actions.
- Revoked previous owner's channel permission overwrite on `transfer_ownership` and `claim_room`.
- Added early `guild_id.is_empty()` guards, UTF-8 safe input sanitization, bounds validation, parameterized guild-scoped SQLite queries, `ActiveOperationGuard` suppression for bot-managed deletes, and sanitized localized error messages.

## [0.10.0] - 2026-12-27

### Added
- **Button Roles (`button_roles`)**: Self-assignable roles via buttons inside Discord embeds (replacing emoji reactions), with persistent SQLite storage (`button_role_panels`, `button_role_items`, `role_links`).
- **Linked Roles (transitive `X → Y`)**: Directed role links with cycle detection, BFS resolution (capped at 20), and configurable `sync_remove` that preserves shared targets still required by another held role.
- **Server-Owner-Only Manager Panel (`/roles` and `/settings section:roles`)**: Interactive embed dashboard matching Kekse's current theme (`apply_guild_theme`, `sanitize_embed_bounds`, EN/TR/DE) to create/edit/delete panels, manage up to 25 buttons per panel (5×5 ActionRows), configure linked roles, and publish/update embeds live.
- **Security Hardening**: Strict `guild_owner_id` enforcement on all manager commands/components/modals, `@everyone`/`managed`/dangerous-permission/bot-hierarchy validation at both configure time and public click time, cross-guild/cross-panel `custom_id` scoping, and sanitized `StoreError`/Discord error replies.

## [0.9.1] - 2026-12-27

### Fixed
- Guard `nsfw`, `topic`, `rate_limit_per_user`, `bitrate`, and `user_limit` by `ChannelType` in `guild_channel_create` and `apply_template_with_style` so `GuildStageVoice` no longer fails with Discord API `Cannot execute action on this channel type`.
- Replaced plain/placeholder `TemplateStyle::Ascii` tags (`L1`..`LE`, `::`, `>>`, `$_`) with creative, Discord-safe kaomoji/symbol art (`¶.¶`, `•‿•`, `§.§`, `ಠ_ಠ`, `°ロ°`, `◈.◈`, `✦.✦`, `∞.∞`, `♪.♪`, etc.) so Discord does not rewrite names like `#>> announcements` into `#chat-announcements`.

## [0.9.0] - 2026-12-27

### Added
- **`TemplateStyle` (`emoji`, `plain`, `ascii`)** naming modes and optional `style` option on `/template apply`.
- **Two new built-in templates (13 total):** **`labs`** (Google Labs inspired experimental tracks, featured/graduated/sunset announcements, experiment directory forum) and **`cybersec_lab`** (CTF & bug bounty, CVE/threat-intel feeds, writeups forum, SOC war rooms).
- **Full Kekse bot compatibility across all 13 built-in templates:** `welcome`, `rules`, `roles`, `honeypot`, `quarantine-room`, `jail-appeal`, `tickets-panel`, `feedback`, `confessions`, `bot-commands`, plus `Trusted (Bypass)`, `Quarantined`, and `Jailed` roles, with no DB auto-wiring on non-test templates.
- **14 separated log channels** in `logs-hub` matching all 12 `LogCategory` entries plus `security-log` and `tickets-logs`.
- **Native Discord `rules_channel_id` configuration** via `DiscordClient::set_guild_rules_channel` (best-effort with warning on non-Community servers).

### Changed
- Upgraded all built-in templates to use proper Discord channel types (`GuildNews`, `GuildForum`, `GuildStageVoice`, `GuildVoice`, `GuildText`).
- Preserved `TestTemplate` DB auto-wiring using canonical `base_name` tracking across all styles.

## [0.8.0] - 2026-12-26

### Added
- **i18n core module & Serenity locale plumbing** (`701192f`).
- **Localized router guards, help, rules, and onboarding commands** (`d3efd84`).
- **Localized moderation and feedback commands** (`f115714`).
- **Turkish (`tr`) localizations** for all slash commands and chance responses (`b837599`).
- **German (`de`, `de-DE`, `de-AT`, `de-CH`) localization** across all modules (`f8d5bd2`).

### Fixed
- Invalidate Cargo fingerprint after dummy dependency build in `Dockerfile` (`7813eac`).

## [0.7.0] - 2026-12-23

### Added
- **`/clear` moderation command** with embed response (`8108f3a`).
- **Animated GIF frame preservation** across fun image commands (`7ef9cf6`).
- **CI/CD & containerization**: scratch Alpine `Dockerfile`, GitLab QA/build/release pipeline, and `docker-compose.yml` resource limits (`66fff35`).

### Fixed
- Harden `/clear` guild check, theme error logging, and tests (`53f544a`).
- Harden GIF decode/encode bounds, render timeout permit, and clippy lints (`9ee9667`).
- Apply `cargo fmt` for CI QA check (`a594cd1`).
- Fix stale command count, UTF-8 char assertion, and feedback channel mock in tests (`cba8c66`).

## [0.6.0] - 2026-12-22

### Added
- **Image/GIF/font dependencies** and bundled SIL OFL fonts (`a3379a0`).
- **Multi-context commands, context menus, embed media, and threads** support in bot layer (`e3781c4`).
- **`FunRepo` and SQLite schema** for interactive, social, and game features (`8332b28`).
- **Fun suite**: interactive reactions, image/GIF tools, social, confess, chance, and mini games (`abd8791`).
- **App integration**: wired `FunService` into app builders and `/help` (`32c9f52`).

### Fixed
- Defer-update Pay Bail button and update command/help assertions (`40a291f`).
- Harden roulette atomicity, confession security, bounded renders, and clippy lints (`030a41b`).

## [0.5.0] - 2026-12-21

### Added
- **Feedback system**: config, schema, and store repo (`eef0e71`).
- **`/feedback` chooser, modal, delivery, and manager panel** (`cc7590c`).
- **Unified integration**: wired feedback into app, `/settings`, and `/help` (`a9554af`).
- **Thank-you replies and bot owner DM embed** for submitted feedback (`105a253`).
- Missing function-level tests and strengthened smoke tests (`cb47329`).

### Security
- Audit hardening for security, async/concurrency, and feedback reliability (`2060bfe`).

## [0.4.0] - 2026-12-20

### Added
- **Discord template link parser and JSON converter** (`e730d09`).
- **`DiscordClient::fetch_discord_template`** via Discord REST API (`293a4ce`).
- **`apply_custom_template` and `/template custom` command** (`4a74504`).
- **Custom Template UI**: modal, preview, and apply flow (`bba6d26`).

### Fixed
- Use safe char-boundary slicing in template code parser (`40c34a5`).

## [0.3.0] - 2026-12-20

### Added
- Member profile lookup and multi-attachment send support (`0989e01`).
- **Ticket close authorization**: restrict close button to claimer, staff, or manage channels (`d4d26fc`).
- **HTML transcripts**: participant classification and simple/rich HTML transcript generation (`f1e4b16`).
- **Transcript uploads**: upload `.txt`, simple HTML, and rich HTML transcripts on ticket close (`ee5706c`).
- Ticket close auth and HTML transcripts plan document (`955b627`).

## [0.2.0] - 2026-12-20

### Added
- Kekse UI/UX unification plan (`b2eb14a`).
- Shared embed helpers and guild-themed `ConfirmationService` (`f8a7757`).
- Multi-tab **Security Control Center** and interactive bypass manager (`0c5fa39`).
- Interactive **Escalation manager dashboard** with guild theming (`797a222`).
- Interactive **`/ticket` configuration manager** (`bd03e1b`).
- Interactive **Snapshot manager** and template gallery panels (`57d4fe3`).
- Unified **`/settings`** hub combining security, escalation, tickets, snapshots, and templates (`bbc8b00`).

### Fixed
- Guard bare `/bypass`, defer snapshot create modal, and fix snapshot list line count (`dddc670`).

## [0.1.1] - 2026-12-19

### Changed
- Audit pass: fixed bugs, externalized configuration, and refactored async execution (`23b9a6a`).

## [0.1.0] - 2026-12-15

### Added
- Go baseline snapshot before Rust rewrite (`dc2e1e3`).
- **Complete Rust rewrite** of the Kekse Discord bot (`8d53dfc`).
