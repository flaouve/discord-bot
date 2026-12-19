# Kekse Discord Bot — Security, Backup, Moderation & Management Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (parallel disjoint module workers) or superpowers:executing-plans to implement this plan task-by-task. Apply `/grill-me` adversarial edge-case interrogation before writing code, `/writing-plans` interface-first contracts, and `/test-driven-development` (RED → GREEN → REFACTOR) with strict verification before completion. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Extend the existing `/rules` and rule-selected `/ban` Discord bot (`kekse-bot` in Rust 2021 / Serenity 0.12 / SQLite) with production-hardened security filtering (Honeypot, Phishing/Masked Link, File Extension Allowlist, Anti-Raid), Anti-Nuke & Webhook protection, Quarantine & Jail enforcement, flexible rule-based Escalation points, multi-purpose Ticket workflows, Extended ModLog bot-action auditing, Guild Snapshot & Restore (10/3/2/2 quotas, strict 40-snapshot global cap), 11 built-in Server Templates (including `Test Şablonu`), Central Whitelist/Bypass, and a sequential rate-limit-aware `ApiQueue`.

**Architecture:** Layered modular extension preserving all 14 baseline slash commands, 12 `LogCategory` entries, 77 `LogEventType` variants, `DiscordClient` trait decoupling, and SQLite WAL persistence. Cross-module coupling between M2/M3/M4 uses narrow async traits (`QuarantineEnforcer`, `SnapshotRestorer`, `EscalationTrigger`) and a shared RAII `ActiveOperationGuard` in `src/bot/` so parallel milestone workers compile cleanly against M1.

**Tech Stack:** Rust 2021, `serenity = "0.12"` (`rustls_backend`, `cache`, `model`, `gateway`, `client`, `utils`, `chrono`), `tokio = "1"`, `tokio-util = "0.7"`, `rusqlite = "0.32"` (`bundled`, `chrono`), `chrono = "0.4"`, `serde` / `serde_json`, `thiserror = "2"`, `async-trait = "0.1"`, `tracing`.

---

## 0. Methodology & Process Rigor (`/grill-me`, `/writing-plans`, `/test-driven-development`, `/subagent-driven-development`)

1. **`/grill-me` Threat & Edge-Case Review:** Every destructive, permission-sensitive, or automated enforcement path was interrogated prior to implementation for hierarchy inversion, self-lockout, confirmation replay, rate-limit exhaustion, race conditions between gateway events and audit logs, and partial guild-rebuild failures.
2. **`/writing-plans` Disjoint Boundaries:** File ownership is strictly partitioned across Milestone 1 (core infra & SQLite schema), Milestone 2 (`src/security/*`), Milestone 3 (`src/antinuke/*`, `src/quarantine/*`, `src/escalation/*`, `src/tickets/*`), Milestone 4 (`src/snapshot/*`, this plan), and Milestone 5 (app wiring, `/help`, E2E & integration verification).
3. **`/test-driven-development`:** Every module defines deterministic, network-free unit and integration tests using `FakeClient` / `StubClient`, `:memory:` SQLite, and injectable clocks (`Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>`).
4. **`/subagent-driven-development`:** Parallel workers edit only their assigned files, never mutate shared baseline tests (`tests/challenger_core_tests.rs`, `tests/moderation_tests.rs`, `tests/setup_tests.rs`, `src/rules/service.rs`) or `kekse.db`, and integrate cleanly in Milestone 5.

---

## 1. R1 Security & Technical Safeguards

### 1.1 Bot Role Hierarchy Controls (`src/bot/permissions.rs`)

- **`check_bot_hierarchy_over_member(client, guild_id, target_user_id)`:**
  - Rejects `target_user_id == owner_id` (Discord server owner cannot be kicked, banned, timed out, or stripped of roles regardless of bot permissions).
  - Rejects `target_user_id == bot_id` (prevents self-moderation loops).
  - Compares `bot_top_pos` vs `target_top_pos` via `member_highest_role_position`; requires `bot_pos > target_pos` strictly (unless `bot_id == owner_id`).
- **`check_bot_hierarchy_over_role(client, guild_id, role_id)`:**
  - Rejects `role_id == guild_id` (`@everyone`), rejects `role.managed == true` (integration/booster/bot-managed roles cannot be deleted or assigned), and requires `bot_pos > role.position` strictly.
- **Rogue Bot / Managed Role Fallback in Anti-Nuke:**
  - When a threshold breach is triggered by a **bot** or an attacker whose dangerous permissions (`ADMINISTRATOR`, `MANAGE_GUILD`, `MANAGE_ROLES`, `BAN_MEMBERS`, `KICK_MEMBERS`, `MANAGE_CHANNELS`, `MANAGE_WEBHOOKS`, `MENTION_EVERYONE`, `MODERATE_MEMBERS`) come from a `managed` role that cannot be removed, Anti-Nuke checks `check_bot_hierarchy_over_member` and executes `guild_member_delete_with_reason` (kick) with fallback to `guild_ban_create_with_reason` (ban).
- **Non-Fatal Enforcement Errors:**
  - Automated systems (`Honeypot`, `Anti-Raid`, `Anti-Nuke`, `Quarantine`, `Escalation`, `Snapshot`, `Template`) never `panic!`; hierarchy/permission failures emit `bot_hierarchy_error` or `bot_permission_error` via `log_enforcement_error` -> `ModAuditLogger::log_bot_action` and return `Err(...)`.

### 1.2 Two-Step Confirmation Flow for Destructive Operations (`src/bot/confirmation.rs`)

- All destructive guild-wide mutations (`/snapshot restore`, `/template apply`) MUST NOT execute directly from the slash command.
- **Token Lifecycle (`pending_confirmations` table):**
  - `create_prompt` inserts a unique `token_id`, `guild_id`, `user_id` (invoker), `action_kind` (`"snapshot_restore"` | `"template_apply"`), serialized `payload_json`, `expires_at_ms = now_ms + 120_000` (120s TTL), and `consumed = 0`, returning ephemeral `Confirm` (`ButtonStyle::Danger`, `confirm_act:<token_id>`) + `Cancel` (`ButtonStyle::Secondary`, `cancel_act:<token_id>`) buttons.
  - `verify_and_consume` re-verifies `check_invoker_admin_or_owner` at click time (mitigating privilege revocation between prompt creation and click) and executes an atomic SQLite `UPDATE pending_confirmations SET consumed = 1 WHERE token_id = ?1 AND guild_id = ?2 AND user_id = ?3 AND consumed = 0 AND expires_at_ms > ?4`, checking `changes() == 1`.
  - Wrong user, non-admin, expired token (`>= expires_at_ms`), or replay click is atomically rejected.
- **Pre-Wipe Prompt Update:**
  - Confirmed handlers acknowledge (`DeferredUpdateMessage`) and edit the confirmation prompt (`interaction_response_edit`) **before** deleting any channel, and post final completion summaries to restored/created `#mod-log` (or first `GuildText` channel) rather than calling `followup_message_create` on a deleted channel.

### 1.3 Data Persistence & Transactional Integrity (`src/store/`)

- **SQLite Connection & Locking Discipline:**
  - File DBs use `PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000; PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;`.
  - `std::sync::Mutex<Connection>` is never held across `.await` points; all multi-step mutations execute inside short synchronous `conn.transaction()` blocks.
- **Atomic Invariants:**
  - **Global 40-Snapshot Retention Cap (`SnapshotRepo::save_snapshot_with_retention`):** Single transaction inserts the snapshot, enforces per-period quota (`LIMIT -1 OFFSET ?`) for `Hourly`/`Daily`/`Weekly`/`Yearly`, and enforces `GLOBAL_SNAPSHOT_LIMIT = 40` across **all** periods (including `Manual` and pre-template safety snapshots) via `OFFSET 40` deletion. `set_quotas` rejects negative values or `hourly + daily + weekly + yearly > 40`.
  - **Atomic Escalation Point Decay (`EscalationRepo::add_user_points_atomic`):** Deterministic daily decay `days = (now_ms - updated_at_ms).max(0) / 86_400_000; decayed = (stored - days * decay_per_day).max(0)` is computed identically on read (`get_user_points_decayed`) and inside the atomic write transaction.
  - **Atomic Ticket Counters (`TicketRepo::create_ticket_atomic`):** Increments `ticket_counters` and inserts `tickets` row in one transaction so concurrent ticket openings never collide on `ticket_number`.
  - **Persisted Lockdown States (`security_settings.lockdown_channel_states_json`):** Anti-Raid `lockdown` records each text channel's prior `@everyone` `SEND_MESSAGES` overwrite (`had_overwrite`, `allow`, `deny`) before applying `Deny SEND_MESSAGES`; `unlock` restores only those persisted states, preserving pre-existing private, staff, and read-only channels.
  - **Restricted Member Overwrite Tracking (`restricted_members.overwritten_channel_ids_json`):** Tracks every channel where a member-level `Deny` override was applied so `/unquarantine` / `/unjail` removes both the restriction role and all member-level overwrites cleanly while restoring `saved_roles`.

### 1.4 Permission & Guild Edge Cases

- **`@everyone` Overwrite Preservation:**
  - `Quarantine` / `Jail` `sync_role_channel_overwrites` and `Anti-Raid` `lockdown` only add/adjust their specific target overwrite (`quarantine_role_id`, `jail_role_id`, or `SEND_MESSAGES` bit on `@everyone`) and never wipe unrelated channel overwrites.
- **Conflicting Role `Allow` vs Member `Deny`:**
  - Discord evaluates channel overwrites as `@everyone` -> Role `Deny` -> Role `Allow` -> Member `Deny` -> Member `Allow`. If a quarantined/jailed user holds another role with explicit `Allow VIEW_CHANNEL | SEND_MESSAGES` on a non-allowed channel, role-level `Deny` is overridden by that role's `Allow`. Therefore, Quarantine/Jail enforcement checks each non-allowed channel for any held role with `Allow VIEW_CHANNEL | SEND_MESSAGES` and applies a **member-level (`kind = 1`) `Deny VIEW_CHANNEL | SEND_MESSAGES`** overwrite, recording the channel ID for cleanup on unrestrict.
- **`ADMINISTRATOR` Bypass Warning / Rejection:**
  - Members holding `Permissions::ADMINISTRATOR` bypass all Discord channel overwrites. Manual `/jail` and `/quarantine` reject `ADMINISTRATOR` targets with an actionable error; automatic Quarantine triggers against an `ADMINISTRATOR` emit a `bot_hierarchy_error` Extended ModLog rather than silently failing to restrict them.
- **Rejoin & New-Channel Evasion:**
  - `Router::register_member_add` re-applies active `restricted_members` entries (`quarantine` / `jail`) on rejoin; `Router::register_channel_create` applies `Deny VIEW_CHANNEL | SEND_MESSAGES` for configured Quarantine/Jail roles on newly created channels/categories.
- **Non-Community Guild Channel Fallback:**
  - Snapshot restore and Template apply gracefully fall back `GuildNews`, `GuildForum`, and `GuildMedia` to `GuildText` (and `GuildStageVoice` to `GuildVoice`) with recorded warnings if channel creation fails on a non-Community server.
- **Anti-Nuke Suppression Guard (`ActiveOperationGuard`):**
  - `SnapshotService::restore_*` and `TemplateService::apply_template` hold a guild-scoped RAII `SuppressionGuard` (`Drop` releases lock even on error or panic). `AntiNukeService` checks `is_suppressed(guild_id)` and ignores channel/role deletions generated by legitimate restores or template wipes.
- **Audit-Log Single Source of Truth + `entry_id` Dedup:**
  - `AntiNukeService` deduplicates audit log entries by `entry_id` (bounded FIFO `VecDeque`, cap 500) and `age <= 30s` across both `guild_audit_log_entry_create` and fallback `guild_audit_logs_list` polling so no destructive action is double-counted.

### 1.5 Sequential Rate-Limited `ApiQueue` & Central Bypass/Whitelist

- **`ApiQueue` (`src/bot/queue.rs`):**
  - Per-guild `tokio::sync::Mutex<()>` serialization with bounded lock map pruning (`> 1024`), configurable `step_delay` (default `350ms`; `0ms` in tests), and `max_retries` (default `4`) with exponential backoff (`retry_after * 2^attempt`, capped at `30s`) on `DiscordError::RateLimited` (HTTP `429`).
- **Central Bypass (`src/security/bypass.rs`):**
  - `BypassTargetKind` (`Role`, `Channel`, `User`) x `BypassScope` (`All`, `FileFilter`, `LinkFilter`, `Honeypot`, `AntiRaid`, `AntiNuke`, `Webhook`).
  - `/bypass add|remove|list` requires `ADMINISTRATOR` or owner for `All`/`AntiNuke`/`Webhook` scopes and `MANAGE_GUILD` for filter scopes.

---

## 2. Database Schema Extensions (`src/store/mod.rs`)

All new tables migrate idempotently inside `SqliteDb::migrate()`:
- `security_settings` (46 columns covering Extended Security Log, Honeypot, Link Filter, File Filter, Anti-Raid + `lockdown_channel_states_json`, Anti-Nuke & Webhook thresholds, Quarantine/Jail roles & allowed channels, Escalation enable/decay/default rule)
- `whitelist_entries` (`(guild_id, target_kind, target_id, scope)` PK + `idx_whitelist_guild`)
- `restricted_members` (`(guild_id, user_id, kind)` PK, `saved_roles_json`, `overwritten_channel_ids_json`)
- `rule_escalation_points` (`(guild_id, rule_number)` PK)
- `escalation_tiers` (`id`, `guild_id`, `threshold_points`, `action`, `duration_secs`, `rule_number` + unique `(guild_id, threshold_points)`)
- `user_escalation_points` (`(guild_id, user_id)` PK, `points`, `updated_at_ms`)
- `pending_confirmations` (`token_id` PK, `guild_id`, `user_id`, `action_kind`, `payload_json`, `expires_at_ms`, `consumed`, `created_at_ms` + `idx_pending_conf_expires`)
- `snapshot_quotas` (`guild_id` PK, `hourly_quota=10`, `daily_quota=3`, `weekly_quota=2`, `yearly_quota=2`)
- `snapshots` (`id`, `guild_id`, `period`, `label`, `created_by`, `data_json`, `role_count`, `channel_count`, `created_at_ms` + period/created indexes)
- `ticket_categories` (`id`, `guild_id`, `slug`, `name`, `description`, `staff_role_ids_json`, `log_channel_id`, `parent_category_id`, `questions_json`, `enabled`, `created_at_ms`)
- `ticket_counters` (`guild_id` PK, `last_number`)
- `tickets` (`id`, `guild_id`, `ticket_number`, `category_id`, `channel_id`, `opener_id`, `status`, `form_answers_json`, `claimed_by`, `closed_by`, `transcript`, `created_at_ms`, `closed_at_ms`)

---

## 3. Milestone Breakdown & Module Tasks

### Milestone 1: Core Infrastructure, Store & `FakeClient` (Foundation) — Completed
**Files:** `src/bot/{mod.rs,types.rs,client.rs,permissions.rs,audit.rs,queue.rs,confirmation.rs,router.rs,serenity_adapter.rs}`, `src/logging/service.rs`, `src/store/{mod.rs,security_repo.rs,snapshot_repo.rs,ticket_repo.rs}`, `tests/common/mod.rs`.
- [x] Extended `Permissions` (`VIEW_AUDIT_LOG`, `MANAGE_MESSAGES`, `ATTACH_FILES`, `READ_MESSAGE_HISTORY`), new gateway DTOs, `snowflake_created_at`, `DiscordError::RateLimited`, and 20+ new `DiscordClient` methods on both `SerenityAdapter` and `FakeClient`.
- [x] Added `ModAuditLogger::log_bot_action` with default delegation (preserving `TrackingAudit` and `FakeAuditLogger` compatibility) and `LoggingService` `SecurityRepo` routing (`security_log_channel_id` fallback to ModLog) while keeping `LogCategory::all().len() == 12` and `LogEventType::all().len() == 77`.
- [x] Implemented `ActiveOperationGuard`, `ApiQueue`, `ConfirmationService`, hierarchy helpers, `SecurityRepo`, `EscalationRepo`, `ConfirmationRepo`, `SnapshotRepo`, and `TicketRepo`.

### Milestone 2: R2 & R5 Security Filters & Central Bypass (`src/security/*`)
**Files:** `src/security/{mod.rs,bypass.rs,link_filter.rs,file_filter.rs,honeypot.rs,antiraid.rs}`.
- [ ] **Bypass (`bypass.rs`):** `/bypass add|remove|list` supporting `role`, `channel`, `user` targets and all 7 `BypassScope`s.
- [ ] **Honeypot (`honeypot.rs`):** Auto-create `#honeypot` or bind selected channel; validate `rule_number` when `action = rule_ban`; delete message immediately; enforce `kick` / `rule_ban` / `quarantine` with `check_bot_hierarchy_over_member` and `bot_honeypot` ModLog.
- [ ] **Link Filter (`link_filter.rs`):** Strip zero-width characters & `<...>` brackets; detect `[display](url)` mismatch with multi-part eTLD+1 awareness (`co.uk`, `com.tr`, etc.); block known phishing/typosquatting domains (Damerau-Levenshtein `<= 2`), punycode `xn--`/homographs, and double-extension/malicious URL paths; honor `custom_allowed_domains` / `custom_blocked_domains`.
- [ ] **File Filter (`file_filter.rs`):** Allowlist-only check defaulting to `[".png", ".jpg", ".jpeg", ".webp", ".gif"]`; reject missing, unlisted, and dangerous double extensions (`.png.exe`, `.exe.png`, etc.); interactive `/security panel` toggles + modal + `/security file-filter` commands.
- [ ] **Anti-Raid (`antiraid.rs`):** Default OFF (`anti_raid_enabled: false`); snowflake account-age check (`min_account_age_days = 14`), sliding-window join-rate limit, `quarantine` / `timeout` / `kick` / `lockdown`, persisted `lockdown_channel_states_json` + `/security antiraid unlock`.
- [ ] **Pipeline Order:** `message_create` runs `Honeypot -> AntiNuke webhook spam -> FileFilter -> LinkFilter` (short-circuiting on deletion); `message_update` runs `Honeypot -> LinkFilter -> FileFilter`.

### Milestone 3: R3 Anti-Nuke, Quarantine/Jail, Escalation & Tickets
**Files:** `src/antinuke/mod.rs`, `src/quarantine/mod.rs`, `src/escalation/mod.rs`, `src/tickets/mod.rs`.
- [ ] **Anti-Nuke (`src/antinuke/mod.rs`):** Respect `ActiveOperationGuard::is_suppressed`; deduplicate audit log `entry_id`s (cap 500, `<= 30s`); delete unauthorized webhooks and purge webhook `@everyone`/`@here`/msg spam (`bot_webhook_delete`); enforce channel/role/ban/kick rate windows; strip dangerous non-managed roles below bot or kick/ban rogue bots; trigger `SnapshotRestorer::restore_latest_auto` (handling `None` snapshot gracefully).
- [ ] **Quarantine & Jail (`src/quarantine/mod.rs`):** Implement `QuarantineEnforcer`; `sync_role_channel_overwrites` via `ApiQueue`; reject manual `/jail`/`/quarantine` on `ADMINISTRATOR`; add member-level `Deny` when conflicting role `Allow` exists; re-apply on `member_add` rejoin and sync new channels on `channel_create`/`category_create`; `/quarantine`, `/unquarantine`, `/jail`, `/unjail`.
- [ ] **Escalation (`src/escalation/mod.rs`):** Implement `EscalationTrigger`; validate rule numbers against `RuleRepo`; compute lazy decay identically on read and atomic write; cross-tier and max-tier repeat execution; non-recursive calls into `ModerationService` & `QuarantineEnforcer`; `/escalation`, `/infract`.
- [ ] **Tickets (`src/tickets/mod.rs`):** Category management (`/ticket setup-defaults|category-add|category-remove|panel|claim|close`) with `|`-separated modal questions (`<= 5`, `<= 45` chars), max 3 open tickets per user, staff-only `claim`, opener/staff `close`, chronological 100-message transcript upload with fallback when no log channel configured.

### Milestone 4: R4 Snapshot, Periodic Worker & 11 Server Templates (`src/snapshot/*`)
**Files:** `src/snapshot/{mod.rs,templates.rs}`, `docs/superpowers/plans/2026-12-16-discord-bot-security-and-management-plan.md`.
- [ ] **Snapshot & Restore (`src/snapshot/mod.rs`):** Capture guild roles, categories, channels, and overwrites; default `10/3/2/2` quotas with partial `/snapshot quotas` merge and strict `<= 40` global cap; periodic worker (`start_periodic_worker`, default 5m tick) checking `Hourly` (`1h`), `Daily` (`24h`), `Weekly` (`7d`), `Yearly` (`365d`) due ages with `CancellationToken` shutdown; `/snapshot create|list|quotas|restore` with `ConfirmationService` (`snapshot_restore`), `ActiveOperationGuard`, pre-wipe confirmation edit, `ApiQueue`, `guild_roles_reorder`, kept managed/higher-role overwrite preservation, non-Community channel fallback (`GuildNews`/`GuildForum`/`GuildMedia` -> `GuildText`, `GuildStageVoice` -> `GuildVoice`), completion report in `#mod-log`/first text channel, and `SnapshotRestorer::restore_latest_auto`.
- [ ] **Templates (`src/snapshot/templates.rs`):** `/template list` and `/template apply` with `ConfirmationService` (`template_apply`), mandatory pre-apply `Manual` safety snapshot BEFORE wiping anything (abort on failure), `ActiveOperationGuard`, `ApiQueue` + `guild_roles_reorder`, all 11 built-in templates (`game_studio`, `community`, `open_source`, `foundation`, `gaming_clan`, `roleplay`, `creator_hub`, `education`, `saas_support`, `event_tournament`, `test_template`), and `Test Şablonu` auto-wiring `GuildRepo`, `LogRepo`, `SecurityRepo` (keeping `anti_raid_enabled == false`), `WhitelistEntry` (`Trusted (Bypass)`), and default `TicketRepo` categories.

### Milestone 5: App Wiring, `/help`, E2E & Automated Test Verification
**Files:** `src/lib.rs`, `src/setup/help.rs`, `tests/app_e2e_tests.rs`, `tests/security_filters_tests.rs`, `tests/antinuke_quarantine_tests.rs`, `tests/escalation_tickets_tests.rs`, `tests/snapshot_template_tests.rs`.
- [ ] Wire all new modules (`security`, `antinuke`, `quarantine`, `escalation`, `tickets`, `snapshot`) into `build_app_with_config`, `WiredApp::start_all_workers`, and `run`, keeping `WiredApp::start_workers` 2-tuple signature intact.
- [ ] Update `/help` (`src/setup/help.rs`) with 3 new embed fields (`Security & Anti-Raid`, `Anti-Nuke & Escalation`, `Tickets, Snapshots & Templates`) while preserving all 5 baseline fields.
- [ ] Update `tests/app_e2e_tests.rs` for all 25 registered slash commands and add comprehensive integration suites covering all R1–R5 acceptance criteria.
- [ ] Run canonical verification gates:
  - `cargo check --all-targets`
  - `cargo clippy --all-targets -- -D warnings`
  - `cargo test --all-targets` (confirming all baseline and new suites pass cleanly).

---

## 4. Canonical Slash Command Registry (25 Total Commands)

- **14 Baseline Commands (Preserved Unchanged):** `/ban`, `/unban`, `/kick`, `/timeout`, `/untimeout`, `/warn`, `/warnings`, `/rolemenu`, `/rules`, `/rules-manage`, `/setup`, `/settings`, `/embed`, `/help`.
- **11 New Commands:**
  - `/security` (`MANAGE_GUILD`, runtime admin/owner for `antiraid`/`panel`)
  - `/bypass` (`ADMINISTRATOR`, runtime admin/owner for `all`/`anti_nuke`/`webhook`, `MANAGE_GUILD` for filter scopes)
  - `/quarantine`, `/unquarantine`, `/jail`, `/unjail`, `/infract` (`MODERATE_MEMBERS` + hierarchy checks; `/jail` & `/quarantine` reject `ADMINISTRATOR` targets)
  - `/escalation` (`MANAGE_GUILD`)
  - `/ticket` (subcommand-scoped auth: `MANAGE_GUILD` for config/panel, staff/mod for `claim`, opener/staff/mod for `close`)
  - `/snapshot` (`ADMINISTRATOR` or owner; `restore` confirmation-gated)
  - `/template` (`ADMINISTRATOR` or owner; `apply` confirmation-gated + mandatory pre-apply safety snapshot)
