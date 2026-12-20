# Kekse UI/UX Unification for New Features Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Bring all newly added features (`Security Filters`, `Anti-Nuke & Webhook Protection`, `Quarantine & Jail Config`, `Security Bypass/Whitelist`, `Escalation`, `Support Tickets Manager`, `Snapshots`, `Server Templates`, and `ConfirmationService`) into the exact same cohesive Kekse UI/UX style established in conversation `Discord Bot UI UX Redesign`, and weave them into the unified `/settings` interactive dashboard, `/setup` finish flow, and `/help`.

**Architecture:** Extract shared embed/status helpers into `src/bot/embed.rs` and theme `ConfirmationService`. Add dedicated `panel.rs` modules under `src/security/`, `src/escalation/`, `src/tickets/`, and `src/snapshot/` using native Discord select menus (`Channel`, `Role`, `User`, `String`), buttons, and modals with in-place `UpdateMessage` refreshes and `> <notice>` banners. Attach feature deps lazily to `SetupService` via `OnceLock<SetupFeatureDeps>` so `/settings` Overview, `settings_ui:nav:*`, `settings_ui:nav_select`, and `/setup` Finish navigate smoothly across every feature without breaking standalone `setup::register*` signatures.

**Tech Stack:** Rust 2021, `serenity = "0.12"`, `tokio = "1"`, `rusqlite = "0.32"`, `chrono = "0.4"`, `serde` / `serde_json`, `thiserror = "2"`, `async-trait = "0.1"`, `tracing`.

## Global Constraints

1. **Subagent Model Cap (User Requirement):** EVERY `invoke_subagent` call (implementers, task reviewers, re-reviewers, AND final whole-branch reviewer) MUST explicitly pass one of:
   - `Gemini Helium (Low)`
   - `Gemini Helium (Medium)`
   - `Gemini Hydrogen (Low)`
   - `Gemini Hydrogen (Medium)`
   NEVER omit `Model` or use `inherit`, `pro`, `Neon`, `Carbon`, or `(High)`/`(XHigh)`. Record this user-mandated cap as a `Ruling:` in the SDD ledger for the final whole-branch review.
2. **Kekse UI/UX Design Language:**
   - All bot UI chrome (embed titles, descriptions, field names, button labels, select placeholders/options, modal titles/labels, notices, help text) MUST be in **English**. (Do NOT alter the built-in server template channel/role blueprints or `TemplateId::from_str_opt` aliases in `src/snapshot/templates.rs`.)
   - Every embed MUST apply the guild's theme via `apply_guild_theme(&mut embed, &theme.embed_color, &theme.embed_footer, self.default_embed_color)` and enforce Discord bounds via `crate::bot::embed::sanitize_embed_bounds`.
   - Use consistent status badges: `🟢` (enabled / configured), `⚪` (disabled / not set), `🔴` (active emergency/lockdown).
   - Use `> <notice>` banner in embed description for action feedback on in-place `InteractionResponseType::UpdateMessage` refreshes.
   - Every interactive management panel MUST include a `Back to Settings` button (`custom_id: "settings_ui:nav:overview"`, `ButtonStyle::Secondary`).
   - All admin/configuration panels MUST be ephemeral (`EPHEMERAL_FLAG`) and enforce exact permissions (`MANAGE_GUILD` for general config/filters/escalation/tickets; `ADMINISTRATOR` or guild owner for Anti-Raid, Anti-Nuke, privileged Bypass scopes `all`/`anti_nuke`/`webhook`, Snapshots, and Templates).
   - Respect Discord component limits strictly: <= 5 ActionRows per message; <= 5 Buttons per row; SelectMenu is the sole component in its ActionRow; <= 25 SelectOptions; <= 5 Modal TextInputs with every label <= 45 chars; `custom_id` <= 100 chars; embed total <= 6000 chars.
3. **Strict Backwards Compatibility & Test Preservation:**
   - Preserve all 25 registered top-level slash commands (`tests/app_e2e_tests.rs:231` asserts `cmds.len() == 25`).
   - Preserve `setup::register`, `setup::register_with_logs`, `setup::register_with_config` public signatures unchanged (`tests/setup_tests.rs`).
   - Preserve existing `settings_ui:nav:{moderation,onboarding,appearance,profile,logging}` buttons on Overview Row 1 and `/setup` Steps `[1/4]`..`[4/4]`.
   - Preserve all existing `security_ui:` & `security_modal:` custom IDs on default `/security panel` (`toggle_honeypot`, `toggle_link`, `toggle_file`, `toggle_antiraid`, `toggle_phishing`, `toggle_masked`, `toggle_malicious_url`, `file_exts_modal`, `file_exts_reset`, `unlock_lockdown`, `refresh`, `security_modal:file_exts`).
   - Preserve `/escalation status user:<id>` replying via `reply_or_edit` with `"**{points}** decayed points"` (`tests/escalation_tickets_tests.rs:529,546`).
   - Preserve `/snapshot quotas` text containing `"{sum}/{global_limit}"` (e.g., `"40/40"`, `tests/challenger_management_tests.rs:645`).
   - Preserve `/template list` returning `embeds[0].fields.len() == 11` (`tests/snapshot_template_tests.rs:1032`).
   - Preserve `"Action cancelled"` text inside `ConfirmationService::handle_cancel_interaction` embed description (`tests/challenger_management_tests.rs:1000`).
   - NEVER bypass `ConfirmationService` two-step confirmation for snapshot restore or template apply, and NEVER skip mandatory pre-apply safety snapshot for templates.
   - NEVER modify, stage, or delete `/workspace/discord-bot/kekse/kekse.db*`.
4. **Strict TDD:** Every task MUST write failing tests first (RED), run them to confirm failure for the right reason, implement minimal clean code (GREEN), run focused + full tests and `cargo clippy --all-targets -- -D warnings`, and record RED/GREEN evidence in the task report file.

---

### Task 1: Shared UI Helpers & Guild-Themed `ConfirmationService`

**Files:**
- Modify: `kekse/src/bot/embed.rs`
- Modify: `kekse/src/bot/mod.rs`
- Modify: `kekse/src/bot/confirmation.rs`
- Modify: `kekse/src/lib.rs`

**Changes:**
1. In `src/bot/embed.rs`, add and unit-test:
   - `pub fn sanitize_embed_bounds(embed: &mut Embed)`: enforces `fields.len() <= 25`, `title <= 256` chars, `description <= 4096` chars, each `field.name <= 256`, `field.value <= 1024`, `footer.text <= 2048`, total chars across title/desc/fields/footer `<= 6000` using `truncate_runes`.
   - `pub fn status_badge(enabled: bool) -> &'static str` (`"🟢 ON"` / `"⚪ OFF"`).
   - `pub fn channel_status(id: &str, fallback: &str) -> String` (empty -> `"⚪ {fallback}"`, non-empty -> `"🟢 <#{id}>"`).
   - `pub fn role_status(id: &str) -> String` (empty -> `"⚪ Not set"`, non-empty -> `"🟢 <@&{id}>"`).
   - `pub fn append_footer_note(embed: &mut Embed, note: &str)` (merges `"{note} • {existing}"` or sets `"{note}"`, truncated to 2048 runes).
2. Re-export those 5 functions from `src/bot/mod.rs`.
3. In `src/bot/confirmation.rs`:
   - Add `guilds: Option<Arc<GuildRepo>>` (default `None` in existing constructors) and `pub fn with_guilds(mut self, guilds: Arc<GuildRepo>) -> Self`.
   - In `create_prompt`: load guild settings best-effort if `self.guilds` is `Some`; apply `apply_guild_theme(&mut embed, &theme.embed_color, &theme.embed_footer, self.default_embed_color)`, append expiry note via `append_footer_note`, and call `sanitize_embed_bounds(&mut embed)`.
   - In `handle_cancel_interaction`: respond with `UpdateMessage` containing a themed embed (`title: "Action Cancelled"`, `description: "⚪ Action cancelled. No changes were made."`, `apply_guild_theme` + `sanitize_embed_bounds`), `content: String::new()`, `components: Vec::new()`, `flags: EPHEMERAL_FLAG`.
4. In `src/lib.rs`: attach `.with_guilds(guilds.clone())` to `ConfirmationService` in both `build_app_with_config` and `build_app_from_config`.

- [ ] **Step 1: Write failing unit tests in `src/bot/embed.rs` & `src/bot/confirmation.rs` (RED)**
  Verify guild color/footer on confirmation prompts, expiry footer merge, themed cancel embed containing `"Action cancelled"`, and oversized UTF-8 embed truncation.
- [ ] **Step 2: Run `cargo test --lib bot::` to confirm failure**
- [ ] **Step 3: Implement helpers, re-exports, `ConfirmationService` theming, and `src/lib.rs` wiring (GREEN)**
- [ ] **Step 4: Run `cargo test --lib bot::`, `cargo test --test snapshot_template_tests --test challenger_management_tests`, and `cargo clippy --all-targets -- -D warnings`**
- [ ] **Step 5: Commit changes**

---

### Task 2: Multi-Tab Interactive `/security` Control Center (inc. Anti-Nuke & Quarantine/Jail Config) & Interactive `/bypass` Manager

**Files:**
- Create: `kekse/src/security/panel.rs`
- Modify: `kekse/src/security/mod.rs`
- Modify: `kekse/src/security/bypass.rs`
- Create: `kekse/tests/security_ui_tests.rs`

**Changes:**
1. Extract & upgrade `SecurityService`'s panel logic into `src/security/panel.rs` (`pub mod panel;` in `src/security/mod.rs`).
   - Expose `pub async fn open_panel_at(&self, client: &dyn DiscordClient, interaction: &Interaction, section: &str, update: bool, notice: &str)` and `pub async fn open_bypass_panel(&self, client: &dyn DiscordClient, interaction: &Interaction, scope: Option<BypassScope>, update: bool, notice: &str)`.
   - Support 6 sections via `StringSelectMenu` (`security_ui:tab`):
     - `"overview"` (default): summary fields for Security Log, Honeypot, Link Filter, File Filter, Anti-Raid (+ Lockdown), Anti-Nuke & Webhooks, Quarantine & Jail. Preserves ALL existing button custom IDs across 4 ActionRows (Row 1 = `security_ui:tab` select; Row 2 = `toggle_honeypot`, `toggle_link`, `toggle_file`, `toggle_antiraid`, `toggle_antinuke`; Row 3 = `file_exts_modal`, `file_exts_reset`, `toggle_phishing`, `toggle_masked`, `toggle_malicious_url`; Row 4 = `unlock_lockdown`, `refresh`, `settings_ui:nav:overview` `"Back to Settings"`).
     - `"honeypot"`: `ChannelSelectMenu` (`security_ui:hp_ch`, `GuildText`), `StringSelectMenu` (`security_ui:hp_action`: `quarantine`/`kick`/`rule_ban`), Buttons: `Honeypot: ON/OFF` (`security_ui:hp_toggle`), `Rule & Delete Days` (`security_ui:hp_modal` -> `security_modal:honeypot_cfg` with `rule_number` + `delete_days`), `Auto-Create #honeypot` (`security_ui:hp_autocreate`), `Back to Settings`.
     - `"filters"`: `ChannelSelectMenu` (`security_ui:log_ch`, `GuildText` for Security Log), `StringSelectMenu` (`security_ui:filter_action`: `delete_only`/`delete_warn`/`delete_timeout`/`delete_quarantine`/`escalation` updating both `link_action` & `file_action`, or toggleable target), Buttons: `Link: ON/OFF`, `File: ON/OFF`, `Edit Allowed Exts` (`security_ui:file_exts_modal`), `Custom Domains` (`security_ui:domains_modal` -> `security_modal:domains` with `blocked_domains` + `allowed_domains`), `Clear Log Channel` (`security_ui:log_ch_clear`), `Back to Settings` (split cleanly into <= 5 rows!).
     - `"antiraid"` (**Admin/Owner gated**): `StringSelectMenu` (`security_ui:ar_action`: `quarantine`/`timeout`/`kick`/`lockdown`), Buttons: `Anti-Raid: ON/OFF` (`security_ui:toggle_antiraid`), `Edit Thresholds` (`security_ui:ar_modal` -> `security_modal:antiraid` with 4 inputs: `min_account_age_days`, `join_rate_limit`, `join_rate_window_secs`, `timeout_secs`, labels <= 45 chars), `Unlock Lockdown` (`security_ui:unlock_lockdown`), `Back to Settings`.
     - `"antinuke"` (**Admin/Owner gated — NEW CONFIG UI**): Displays Anti-Nuke, Webhook Guard, Auto-Restore, Channel/Role delete thresholds, Ban/Kick thresholds, Webhook spam thresholds. Buttons: `Anti-Nuke: ON/OFF` (`security_ui:toggle_antinuke`), `Webhook Guard: ON/OFF` (`security_ui:toggle_webhook`), `Auto-Restore: ON/OFF` (`security_ui:toggle_autorestore`), `Edit Thresholds` (`security_ui:an_modal` -> `security_modal:antinuke` with 4 inputs: `channel_delete` e.g. `3/10`, `role_delete` e.g. `3/10`, `ban_kick` e.g. `5/5/10`, `webhook_spam` e.g. `3/5/10`, validated strictly >= 1), `Back to Settings`.
     - `"isolation"` (Quarantine & Jail Config — **NEW CONFIG UI**, `MANAGE_GUILD`): Displays Quarantine role + allowed channels and Jail role + allowed channels. Supports switching active edit target (`quarantine` vs `jail`, encoded in custom_id e.g. `security_ui:iso_mode:jail` / `security_ui:iso_mode:quarantine`) so each mode gets: Row 1 = `security_ui:tab`, Row 2 = `RoleSelectMenu` (`security_ui:iso_role:<mode>`, validated with `check_bot_hierarchy_over_role`), Row 3 = `ChannelSelectMenu` (`security_ui:iso_ch:<mode>`, `GuildText`, toggles channel in/out of allowed channels list), Row 4 = Buttons (`Switch to Jail`/`Switch to Quarantine`, `Clear Role`, `Clear Allowed Rooms`, `Back to Settings`).
   - Update `security_modal:file_exts` to refresh the panel in-place (`UpdateMessage`) instead of spawning a duplicate ephemeral message.
   - Use `crate::bot::embed::sanitize_embed_bounds` instead of duplicated truncation helper.
2. In `src/security/bypass.rs` & `src/security/mod.rs`:
   - Export `pub const BYPASS_UI_PREFIX: &str = "bypass_ui:";` and register `BYPASS_UI_PREFIX` in `security::register_with_config`.
   - Add `"panel"` subcommand to `/bypass` (and handle missing subcommand -> opens interactive panel). Also attach the interactive manager components to `/bypass list` while preserving its themed embed & bounds.
   - Interactive Bypass Manager (`bypass_ui:`):
     - Row 1: `StringSelectMenu` (`bypass_ui:scope`) choosing active scope (`all`, `file_filter`, `link_filter`, `honeypot`, `anti_raid`, `anti_nuke`, `webhook`).
     - Row 2: Native `RoleSelectMenu` (`bypass_ui:toggle_role:<scope>`) — adds or removes role bypass for `<scope>`.
     - Row 3: Native `ChannelSelectMenu` (`bypass_ui:toggle_ch:<scope>`) — adds or removes channel bypass for `<scope>`.
     - Row 4: Native `UserSelectMenu` (`bypass_ui:toggle_user:<scope>`) — adds or removes user/bot bypass for `<scope>`.
     - Row 5: Buttons: `Show All Scopes` / `Filter Scope` (`bypass_ui:filter:<scope>:<all|scoped>`), `Refresh` (`bypass_ui:refresh:<scope>`), `Back to Settings` (`settings_ui:nav:overview`).
     - Strictly enforce `required_perm_for_scope` (`ADMINISTRATOR`/owner for `all`, `anti_nuke`, `webhook`; `MANAGE_GUILD` for filter scopes) on every toggle and log via `ModAuditLogger::log_bot_action` (`"bot_bypass"`).

- [ ] **Step 1: Write failing tests in `kekse/tests/security_ui_tests.rs` (RED)**
  Cover all 6 security tabs, Anti-Nuke toggles & modal validation (invalid values rejected, valid values persisted), Quarantine/Jail role & channel selects + hierarchy guard, Honeypot channel/action controls, Link/File custom domain modal, Bypass interactive role/channel/user toggles + admin-only scope rejection, guild theme, and `Back to Settings` button.
- [ ] **Step 2: Run `cargo test --test security_ui_tests` to confirm failure**
- [ ] **Step 3: Implement `src/security/panel.rs` and update `src/security/mod.rs` & `src/security/bypass.rs` (GREEN)**
- [ ] **Step 4: Run `cargo test --test security_ui_tests --test security_filters_tests --test challenger_security_tests --test audit_acceptance_tests` and `cargo clippy --all-targets -- -D warnings`**
- [ ] **Step 5: Commit changes**

---

### Task 3: Interactive `/escalation` Manager Dashboard & Guild Theming

**Files:**
- Create: `kekse/src/escalation/panel.rs`
- Modify: `kekse/src/escalation/mod.rs`
- Modify: `kekse/src/lib.rs`
- Create: `kekse/tests/escalation_ui_tests.rs`

**Changes:**
1. In `src/escalation/mod.rs`:
   - Export `pub const ESC_UI_PREFIX: &str = "esc_ui:";` and `pub const ESC_MODAL_PREFIX: &str = "esc_modal:";`.
   - Add optional `guilds: Option<Arc<GuildRepo>>` and `default_embed_color: u32` to `EscalationService` with builder `pub fn with_theme(mut self, guilds: Arc<GuildRepo>, default_embed_color: u32) -> Self` (keeping `new`, `with_clock`, and `register` signatures 100% backwards-compatible). Add `pub fn register_with_theme(...)` and use it in `src/lib.rs` (`build_app_with_config` & `build_app_from_config`).
   - Register `ESC_UI_PREFIX` component handler (`Permissions::MANAGE_GUILD`) and `ESC_MODAL_PREFIX` modal handler (`Permissions::MANAGE_GUILD`) inside `register` / `register_with_theme`.
   - Add `"panel"` subcommand to `/escalation`; when `/escalation` has no subcommand OR `"panel"` OR `"status"` without `user`, open the themed interactive panel directly (WITHOUT calling `defer_ephemeral` first). Keep `/escalation status user:<id>` using `defer_ephemeral` + `reply_or_edit` containing `"**{points}** decayed points"` so `tests/escalation_tickets_tests.rs` passes verbatim.
2. In `src/escalation/panel.rs`:
   - Implement `pub async fn open_panel(&self, client: &dyn DiscordClient, interaction: &Interaction, update: bool, notice: &str)` (also `open_panel_with_user` when inspecting a user).
   - Themed embed (`title: "Escalation — Manager"`), `🟢 ON` / `⚪ OFF` status, Decay (`N pts/day`), Default Filter Rule, **Rule Points** field, **Punishment Tiers** field, optional **Inspected Member** field (shows `<@uid>`, decayed points, next tier). Apply `apply_guild_theme` + `sanitize_embed_bounds`.
   - Components (<= 5 rows):
     - Row 1 (if tiers 1..=25): `StringSelectMenu` (`esc_ui:remove_tier`) — selecting a threshold removes that tier immediately.
     - Row 2 (if server rules 1..=25): `StringSelectMenu` (`esc_ui:rule_pick`) — selecting a rule opens modal `esc_modal:rule_pts:<rule_num>` to edit its points.
     - Row 3: Native `UserSelectMenu` (`esc_ui:inspect_user`) — shows member's decayed points & enables `Reset Member Points` button (`esc_ui:reset_user:<uid>`).
     - Row 4: Action buttons (`Escalation: ON/OFF` `esc_ui:toggle`, `Edit Config` `esc_ui:config_modal` -> `esc_modal:config`, `Set Rule Points` `esc_ui:rule_modal` -> `esc_modal:rule_pts`, `Add / Edit Tier` `esc_ui:tier_modal` -> `esc_modal:add_tier`, `Back to Settings` `settings_ui:nav:overview`).
     - Row 5 (only when inspecting a user): `Reset Points` (`esc_ui:reset_user:<uid>`, `Danger`) + `Clear Inspection` (`esc_ui:refresh`, `Secondary`).
   - Validate all modal inputs identically to slash commands (rule exists in `RuleRepo`, `points >= 0`, `decay >= 0`, `threshold >= 1`, `duration` valid for `timeout` within `1s..=28d`, `rule_number` required for `rule_ban`).

- [ ] **Step 1: Write failing tests in `kekse/tests/escalation_ui_tests.rs` (RED)**
  Cover `/escalation panel`, toggle, config modal (valid & invalid), rule select & rule points modal, add-tier modal (warn/timeout/jail/rule_ban + validation errors), remove-tier select, native UserSelect inspection & reset button, `MANAGE_GUILD` permission denial, guild theming, and `Back to Settings`.
- [ ] **Step 2: Run `cargo test --test escalation_ui_tests` to confirm failure**
- [ ] **Step 3: Implement `src/escalation/panel.rs` and update `src/escalation/mod.rs` & `src/lib.rs` (GREEN)**
- [ ] **Step 4: Run `cargo test --test escalation_ui_tests --test escalation_tickets_tests` and `cargo clippy --all-targets -- -D warnings`**
- [ ] **Step 5: Commit changes**

---

### Task 4: Interactive `/ticket` Configuration Manager

**Files:**
- Create: `kekse/src/tickets/panel.rs`
- Modify: `kekse/src/tickets/mod.rs`
- Create: `kekse/tests/tickets_ui_tests.rs`

**Changes:**
1. In `src/tickets/mod.rs`:
   - Export `pub const TICKET_MGR_UI_PREFIX: &str = "ticket_ui:mgr:";` and `pub const TICKET_MGR_MODAL_PREFIX: &str = "ticket_modal:mgr:";`.
   - Register `TICKET_MGR_MODAL_PREFIX` modal handler (`Permissions::MANAGE_GUILD`, `require_guild: true`) in `tickets::register_with_config` (keeping `TICKET_MODAL_PREFIX = "ticket_modal:submit:"` untouched for member ticket submissions).
   - Route `action.strip_prefix("mgr:")` inside `TicketService::handle_component` to `self.handle_mgr_component(...)`.
   - Add `"manage"` subcommand to `/ticket`; when `/ticket` has no subcommand or `"manage"`, call `self.open_manage_panel(client.as_ref(), &interaction, false, "").await` (verifying `Permissions::MANAGE_GUILD`).
2. In `src/tickets/panel.rs`:
   - Enforce `Permissions::MANAGE_GUILD` on every `mgr:` component and modal handler.
   - Implement `pub async fn open_manage_panel(&self, client: &dyn DiscordClient, interaction: &Interaction, update: bool, notice: &str)`:
     - **Overview View:** Themed embed (`title: "Support Tickets — Manager"`), `🟢 N categories configured` / `⚪ No categories configured`, category list with `🟢`/`⚪` badges, staff roles, log channel, parent category, question counts.
       - Row 1 (if categories 1..=25): `StringSelectMenu` (`ticket_ui:mgr:select_cat`) to edit a category.
       - Row 2: Native `ChannelSelectMenu` (`ticket_ui:mgr:post_panel_ch`, `GuildText`) to post the public interactive Ticket Panel directly to the selected channel.
       - Row 3: Buttons: `Add Category` (`ticket_ui:mgr:add_modal` -> `ticket_modal:mgr:add` with 4 inputs: `slug`, `name`, `description`, `questions` `|`-separated), `Seed Defaults` (`ticket_ui:mgr:seed_defaults`), `Refresh` (`ticket_ui:mgr:refresh`), `Back to Settings` (`settings_ui:nav:overview`).
     - **Category Editor View (`ticket_ui:mgr:select_cat`):**
       - Displays selected category's full config.
       - Row 1: Native `RoleSelectMenu` (`ticket_ui:mgr:cat_staff:<slug>`) — toggles a staff role on/off.
       - Row 2: Native `ChannelSelectMenu` (`ticket_ui:mgr:cat_log:<slug>`, `GuildText`) — sets transcript log channel (validates channel in guild).
       - Row 3: Native `ChannelSelectMenu` (`ticket_ui:mgr:cat_parent:<slug>`, `GuildCategory`) — sets parent Discord category (validates channel in guild).
       - Row 4: Buttons: `Enabled: ON/OFF` (`ticket_ui:mgr:cat_toggle:<slug>`), `Edit Details` (`ticket_ui:mgr:edit_modal:<slug>` -> pre-filled `ticket_modal:mgr:edit:<slug>`), `Delete Category` (`ticket_ui:mgr:cat_delete:<slug>`, `Danger`), `All Categories` (`ticket_ui:mgr:overview`), `Back to Settings` (`settings_ui:nav:overview`).
   - Reuse `crate::bot::embed::sanitize_embed_bounds` and existing `parse_questions`, `normalize_slug`, `default_categories`, `validate_channel_in_guild`, and ticket panel posting helper so zero logic is duplicated.

- [ ] **Step 1: Write failing tests in `kekse/tests/tickets_ui_tests.rs` (RED)**
  Cover `/ticket manage`, `Seed Defaults`, `Add Category` modal, selecting category, toggling staff role via native RoleSelect, setting log & parent channels via native ChannelSelect, toggling enabled state, editing details modal, deleting category, one-click `Post Panel` via ChannelSelect, permission rejection for non-managers, guild theming, and `Back to Settings`.
- [ ] **Step 2: Run `cargo test --test tickets_ui_tests` to confirm failure**
- [ ] **Step 3: Implement `src/tickets/panel.rs` and update `src/tickets/mod.rs` (GREEN)**
- [ ] **Step 4: Run `cargo test --test tickets_ui_tests --test escalation_tickets_tests --test audit_acceptance_tests` and `cargo clippy --all-targets -- -D warnings`**
- [ ] **Step 5: Commit changes**

---

### Task 5: Interactive `/snapshot` Manager & `/template` Gallery Panels

**Files:**
- Create: `kekse/src/snapshot/panel.rs`
- Modify: `kekse/src/snapshot/mod.rs`
- Modify: `kekse/src/snapshot/templates.rs`
- Create: `kekse/tests/snapshot_template_ui_tests.rs`

**Changes:**
1. Export `pub const SNAPSHOT_UI_PREFIX: &str = "snap_ui:";`, `pub const SNAPSHOT_MODAL_PREFIX: &str = "snap_modal:";`, `pub const TEMPLATE_UI_PREFIX: &str = "tpl_ui:";` in `src/snapshot/panel.rs` (re-exported from `src/snapshot/mod.rs`).
2. Register `snap_ui:` + `snap_modal:` in `SnapshotService::register_commands`, and `tpl_ui:` in `TemplateService::register_commands`. Every handler MUST enforce `check_invoker_admin_or_owner`.
3. **Interactive Snapshot Manager (`SnapshotService::open_panel`):**
   - Used by `/snapshot list`, `/snapshot panel` (new optional subcommand), and `/settings` (`settings_ui:nav:snapshots`).
   - Themed embed (`title: "Server Snapshots ({count}/{global_limit})"`), status line `🟢`/`⚪`, snapshot list, Configured Quotas field, notice banner.
   - Components (<= 3 rows):
     - Row 1 (if snapshots non-empty, up to 25): `StringSelectMenu` (`snap_ui:restore_select`) — selecting a snapshot ID calls `self.prompt_restore_by_id(...)` -> `ConfirmationService::create_prompt` (two-step Confirm/Cancel, NEVER executes restore directly).
     - Row 2: Buttons: `Create Snapshot` (`snap_ui:create_modal` -> `snap_modal:create` with optional `label`), `Edit Quotas` (`snap_ui:quotas_modal` -> `snap_modal:quotas` with 4 pre-filled inputs `hourly`, `daily`, `weekly`, `yearly`, validating >= 0 and sum <= `global_limit`), `Refresh` (`snap_ui:refresh`), `Back to Settings` (`settings_ui:nav:overview`).
   - Upgrade `/snapshot quotas` (both read & update) to reply with a themed embed containing `"Hourly: **{}**, Daily: **{}**, Weekly: **{}**, Yearly: **{}** (allocated: {}/{})"` so `challenger_management_tests` `"40/40"` passes AND the response matches Kekse's embed style.
4. **Interactive Template Gallery (`TemplateService::open_panel`):**
   - Used by `/template list` and `/settings` (`settings_ui:nav:templates`).
   - List view keeps all 11 fields in `embeds[0].fields` (`assert_eq!(list_resp.embeds[0].fields.len(), 11)` preserved), adds:
     - Row 1: `StringSelectMenu` (`tpl_ui:select`) with all 11 templates (`label: tpl.name`, `value: tpl.key`, `description: "{roles} roles • {channels} channels"`).
     - Row 2: `Back to Settings` (`settings_ui:nav:overview`).
   - Selecting a template (`tpl_ui:select`) renders a themed **Template Preview** embed (`title: "Template Preview — {tpl.name}"`) showing description, role list, category list, channel count, and safety-snapshot notice, with buttons:
     - `Apply Template` (`tpl_ui:apply:<key>`, `ButtonStyle::Danger`) -> invokes `ConfirmationService::create_prompt` (`template_apply`) — NEVER bypasses confirmation or pre-apply safety snapshot.
     - `All Templates` (`tpl_ui:list`, `ButtonStyle::Secondary`)
     - `Back to Settings` (`settings_ui:nav:overview`, `ButtonStyle::Secondary`)

- [ ] **Step 1: Write failing tests in `kekse/tests/snapshot_template_ui_tests.rs` (RED)**
  Cover `/snapshot list` components, `Create Snapshot` modal, `Edit Quotas` modal (valid + over-cap error), `Restore` select triggering guild-themed confirmation prompt, `/snapshot quotas` themed embed, `/template list` 11 fields + select -> preview card -> `Apply Template` triggering confirmation prompt, non-admin rejection on all `snap_ui:`/`snap_modal:`/`tpl_ui:` interactions, and `Back to Settings`.
- [ ] **Step 2: Run `cargo test --test snapshot_template_ui_tests` to confirm failure**
- [ ] **Step 3: Implement `src/snapshot/panel.rs` and update `src/snapshot/mod.rs` & `src/snapshot/templates.rs` (GREEN)**
- [ ] **Step 4: Run `cargo test --test snapshot_template_ui_tests --test snapshot_template_tests --test challenger_management_tests` and `cargo clippy --all-targets -- -D warnings`**
- [ ] **Step 5: Commit changes**

---

### Task 6: Unify All New Features into `/settings`, `/setup`, `/help`, and Full App Wiring

**Files:**
- Modify: `kekse/src/setup/service.rs`
- Modify: `kekse/src/setup/mod.rs`
- Modify: `kekse/src/setup/settings_panel.rs`
- Modify: `kekse/src/setup/wizard.rs`
- Modify: `kekse/src/setup/help.rs`
- Modify: `kekse/src/lib.rs`
- Modify: `kekse/tests/app_e2e_tests.rs`
- Create: `kekse/tests/unified_dashboard_tests.rs`

**Changes:**
1. In `src/setup/service.rs`:
   - Define `pub struct SetupFeatureDeps` holding `Option<Arc<...>>` for `security_repo`, `security_svc`, `escalation_repo`, `escalation_svc`, `tickets_repo`, `ticket_svc`, `snapshots_repo`, `snapshot_svc`, `template_svc`.
   - Add `features: Arc<std::sync::OnceLock<SetupFeatureDeps>>` on `SetupService` and `pub fn attach_features(&self, deps: SetupFeatureDeps)` + `pub(crate) fn features(&self) -> Option<&SetupFeatureDeps>`.
   - Keep `SetupService::new`, `new_with_logs`, `new_with_config`, and `setup::register`, `register_with_logs`, `register_with_config` signatures **100% unchanged**.
2. In `src/setup/mod.rs`:
   - Add the 6 new choices to `/settings` `section` option (total 12 choices, keeping existing 6 verbatim): `security` ("Security & Filters"), `bypass` ("Security Bypass"), `escalation` ("Escalation"), `tickets` ("Support Tickets"), `snapshots` ("Server Snapshots"), `templates` ("Server Templates").
3. In `src/setup/settings_panel.rs`:
   - Update `is_valid_settings_section` to include `"security" | "bypass" | "escalation" | "tickets" | "snapshots" | "templates"`.
   - Handle `"nav_select"` component action (`settings_ui:nav_select`) reading `data.values.first()` and dispatching identically to `"nav"`.
   - When navigating to a feature section (via `/settings section:...`, `settings_ui:nav:<sec>`, or `settings_ui:nav_select`):
     - `"security"` -> delegates to `deps.security_svc.open_panel_at(client, interaction, "overview", is_update, "")`
     - `"bypass"` -> delegates to `deps.security_svc.open_bypass_panel(client, interaction, None, is_update, "")`
     - `"escalation"` -> delegates to `deps.escalation_svc.open_panel(client, interaction, is_update, "")`
     - `"tickets"` -> delegates to `deps.ticket_svc.open_manage_panel(client, interaction, is_update, "")`
     - `"snapshots"` -> checks `check_invoker_admin_or_owner` first; if ok, delegates to `deps.snapshot_svc.open_panel(client, interaction, is_update, "")`
     - `"templates"` -> checks `check_invoker_admin_or_owner` first; if ok, delegates to `deps.template_svc.open_panel(client, interaction, is_update)`
     - If feature deps are not attached (e.g., standalone `setup::register` unit test), respond ephemerally `"That feature module is not configured."`.
   - In `build_settings_overview`:
     - Keep the 5 original fields and Row 1's 5 original buttons (`moderation`, `onboarding`, `appearance`, `profile`, `logging`) **100% unchanged**.
     - When `self.features()` is `Some`, add 3 crisp summary fields (`Security & Protection`, `Escalation & Tickets`, `Snapshots & Templates`) with live `🟢`/`⚪`/`🔴` counts from repos, plus:
       - Row 2: `StringSelectMenu` (`settings_ui:nav_select`, placeholder `"Open Protection & Management panel..."`) listing all 6 feature sections.
       - Row 3: Quick-access buttons (`Security`, `Bypass`, `Escalation`, `Tickets`, `Snapshots` with `settings_ui:nav:*`).
4. In `src/setup/wizard.rs`:
   - Keep Steps 1–4 (`[1/4]`..`[4/4]`) unchanged.
   - On Finish summary (`build_wizard_summary`), if `self.features()` is `Some`, add a `"Protection & Management"` field noting Security, Tickets, and Templates are ready in `/settings`, and add `Security Panel` (`settings_ui:nav:security`) + `Server Templates` (`settings_ui:nav:templates`) buttons beside `Open /settings` (`settings_ui:nav:overview`).
5. In `src/setup/help.rs`:
   - Keep all 8 existing field names & command references intact (`tests/setup_tests.rs:1848-1860`), and refine the embed description to explain that `/settings` provides unified interactive management for core settings, security filters, anti-nuke, bypass, escalation, tickets, snapshots, and server templates.
6. In `src/lib.rs`:
   - Capture `let setup_svc = setup::register_with_logs(...)` / `setup::register_with_config(...)` in both `build_app_with_config` and `build_app_from_config` and call `setup_svc.attach_features(SetupFeatureDeps { ... })` once all feature services are constructed.
7. In `tests/app_e2e_tests.rs`:
   - Assert the 6 new `/settings` choices while preserving the 25-command count check.

- [ ] **Step 1: Write failing tests in `kekse/tests/unified_dashboard_tests.rs` (RED)**
  Cover full round-trip navigation from `/settings` Overview -> Security -> Back -> Bypass -> Back -> Escalation -> Back -> Tickets -> Back -> Snapshots (admin ok, non-admin ManageGuild rejected) -> Back -> Templates (admin ok, non-admin rejected) -> Back, `/settings section:<each new section>`, `settings_ui:nav_select`, live overview summary counts updating after DB edits, `/setup` Finish buttons, and guild theme consistency across every screen.
- [ ] **Step 2: Run `cargo test --test unified_dashboard_tests` to confirm failure**
- [ ] **Step 3: Implement `SetupFeatureDeps`, `settings_panel.rs`, `mod.rs`, `wizard.rs`, `help.rs`, `src/lib.rs`, and update `tests/app_e2e_tests.rs` (GREEN)**
- [ ] **Step 4: Run `cargo test --test unified_dashboard_tests --test setup_tests --test app_e2e_tests` and `cargo clippy --all-targets -- -D warnings`**
- [ ] **Step 5: Commit changes**

---

## Final Verification & Whole-Branch Review

1. From `/workspace/discord-bot/kekse`, run:
   - `cargo check --all-targets` -> Expected: exit 0, zero warnings.
   - `cargo clippy --all-targets -- -D warnings` -> Expected: exit 0, zero warnings.
   - `cargo test --all-targets --no-fail-fast` -> Expected: ALL new tests + ALL 222 non-live-DB baseline tests pass (only pre-existing `tests/challenger_core_tests.rs::probe_kekse_db_copy_migration_and_rw_parity` fails on untracked live `./kekse.db`).
2. Follow `references/final-review.md` to generate whole-branch review package and dispatch ONE whole-branch reviewer (`Gemini Helium (Medium)` per Global Constraint 1).
