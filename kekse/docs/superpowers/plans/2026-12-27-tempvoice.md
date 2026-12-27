# TempVoice Feature Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add full TempVoice ("Join to Create" temporary voice channels, auto-cleanup, persistent interactive control panel, `/tempvoice` slash command, and `/settings` unified dashboard integration) to the `kekse` Rust Discord bot with TDD, localization (`en`/`tr`/`de`), and security hardening.

**Architecture:** Mirror `kekse`'s existing modular architecture: SQLite persistence in `src/store/temp_voice_repo.rs`, gateway voice-state dispatch on `Router` + `DiscordClient` voice helpers, core lifecycle/auth/sanitization in `src/tempvoice/service.rs`, persistent interactive control panel + `/tempvoice` command in `src/tempvoice/panel.rs` and `src/tempvoice/mod.rs`, and unified dashboard integration in `src/setup/settings_panel.rs`.

**Tech Stack:** Rust 2021, Serenity 0.12, Tokio, Rusqlite (bundled), `async-trait`, `serde`/`serde_json`, `chrono`, `thiserror`, `tracing`.

**Spec:** User request (TempVoice discord bot features integrated into `kekse` using its existing Discord embed/component frontend, TDD, subagent-driven development, code review, and security hardening).

## Global Constraints

- Match `kekse`'s existing module layout, naming conventions, and `en`/`tr`/`de` localization (`crate::i18n::{pick, Locale, tr_de_loc}`).
- Follow the project's existing Discord frontend design (`apply_guild_theme`, `status_badge`, ephemeral responses where appropriate, persistent panel message in the interface channel, `/settings` unified dashboard section).
- Every DB query must be parameterized and guild-scoped (`WHERE guild_id = ?1`).
- Every room-mutation action (rename, limit, bitrate, lock, unlock, hide, unhide, permit, reject, kick, transfer, delete) must verify the invoker is the room owner OR has `MANAGE_CHANNELS` / `ADMINISTRATOR`.
- Every admin config action (`/tempvoice setup|panel|disable` and `settings_ui:tv_*`) must require `MANAGE_GUILD`.
- Never leak internal DB/Discord error strings to end users; log internals via `tracing` and return generic localized messages.
- Zero compiler warnings and all tests passing (`cargo test`).

## Review Focus

- **Non-owner tries to control another user's temp room** (via button, modal, or slash command): rejected with localized ephemeral error, no Discord API mutation made.
- **User tries to `/tempvoice claim` while the current owner is still inside the voice channel**: rejected; claim succeeds only when owner is absent from that channel.
- **Join-to-Create spam**: rapid rejoin into the creator channel by the same user within the cooldown window (default 10s) must not spawn duplicate rooms.
- **Malicious/oversized input**: channel names containing newlines/control chars or >100 chars are sanitized/truncated; user limit outside `0..=99` and bitrate outside `8..=96` kbps are rejected.
- **Manual deletion or orphan recovery**: if a temp channel is deleted externally on Discord (`channel_delete` event) or a Discord API call fails while deleting an empty room, the DB record is cleaned up safely without crashing or leaking errors.

---

### Task 1: SQLite Schema & `TempVoiceRepo`

**Files:**
- Modify: `kekse/src/store/mod.rs`
- Create: `kekse/src/store/temp_voice_repo.rs`
- Test: `kekse/tests/temp_voice_store_tests.rs`

**Interfaces:**
- Produces:
  - `TempVoiceSettings { guild_id, enabled, creator_channel_id, category_id, interface_channel_id, interface_message_id, name_template, default_user_limit: u16, default_bitrate_kbps: u16 }`
  - `TempVoiceChannel { channel_id, guild_id, owner_id, locked: bool, hidden: bool, user_limit: u16, bitrate_kbps: u16, created_at_ms: i64 }`
  - `TempVoiceRepo` with:
    - `new(db: SqliteDb) -> Self`
    - `get_settings(&self, guild_id: &str) -> Result<TempVoiceSettings, StoreError>`
    - `upsert_settings(&self, cfg: &TempVoiceSettings) -> Result<(), StoreError>`
    - `delete_settings(&self, guild_id: &str) -> Result<(), StoreError>`
    - `create_channel(&self, ch: &TempVoiceChannel) -> Result<(), StoreError>`
    - `get_channel(&self, guild_id: &str, channel_id: &str) -> Result<Option<TempVoiceChannel>, StoreError>`
    - `get_channel_by_id(&self, channel_id: &str) -> Result<Option<TempVoiceChannel>, StoreError>`
    - `list_channels(&self, guild_id: &str) -> Result<Vec<TempVoiceChannel>, StoreError>`
    - `find_owner_channel(&self, guild_id: &str, owner_id: &str) -> Result<Option<TempVoiceChannel>, StoreError>`
    - `update_channel_state(&self, guild_id: &str, channel_id: &str, owner_id: &str, locked: bool, hidden: bool, user_limit: u16, bitrate_kbps: u16) -> Result<bool, StoreError>`
    - `delete_channel(&self, guild_id: &str, channel_id: &str) -> Result<bool, StoreError>`
    - `delete_channel_by_id(&self, channel_id: &str) -> Result<bool, StoreError>`
  - Default constants: `DEFAULT_NAME_TEMPLATE = "{user}'s Room"`, `DEFAULT_USER_LIMIT = 0`, `DEFAULT_BITRATE_KBPS = 64`.

- [ ] **Step 1: Write failing tests in `kekse/tests/temp_voice_store_tests.rs`** testing settings default/upsert/delete, channel CRUD, owner lookup, guild isolation, state updates, and delete.
- [ ] **Step 2: Run `cargo test --manifest-path kekse/Cargo.toml --test temp_voice_store_tests`** and verify it fails because `TempVoiceRepo` does not exist.
- [ ] **Step 3: Add `temp_voice_settings` and `temp_voice_channels` tables + index to `kekse/src/store/mod.rs`, implement `kekse/src/store/temp_voice_repo.rs`, and re-export types from `src/store/mod.rs`.**
- [ ] **Step 4: Run `cargo test --manifest-path kekse/Cargo.toml --test temp_voice_store_tests`** and verify PASS.
- [ ] **Step 5: Commit** `feat(tempvoice): add SQLite schema and TempVoiceRepo`.

---

### Task 2: Voice Permissions, `DiscordClient` Voice Methods & `Router` Voice Event Dispatch

**Files:**
- Modify: `kekse/src/bot/types.rs`
- Modify: `kekse/src/bot/mod.rs`
- Modify: `kekse/src/bot/client.rs`
- Modify: `kekse/src/bot/router.rs`
- Modify: `kekse/src/bot/serenity_adapter.rs`
- Modify: `kekse/tests/common/mod.rs`
- Test: `kekse/tests/temp_voice_router_tests.rs`

**Interfaces:**
- Produces:
  - `Permissions::CONNECT = 1 << 20`, `Permissions::SPEAK = 1 << 21`, `Permissions::MOVE_MEMBERS = 1 << 24`
  - `VoiceStateUpdateEvent { guild_id, user_id, username, display_name, old_channel_id: Option<String>, new_channel_id: Option<String>, is_bot: bool }`
  - `DiscordClient` methods (with default fallback impls):
    - `guild_channel_edit_voice(&self, channel_id: &str, name: Option<&str>, user_limit: Option<u16>, bitrate: Option<u32>) -> Result<(), DiscordError>`
    - `guild_member_move_voice(&self, guild_id: &str, user_id: &str, channel_id: Option<&str>) -> Result<(), DiscordError>`
    - `voice_channel_members(&self, guild_id: &str, channel_id: &str) -> Result<Vec<String>, DiscordError>`
    - `member_voice_channel_id(&self, guild_id: &str, user_id: &str) -> Result<Option<String>, DiscordError>`
  - `Router::register_voice_state_update` and `Router::handle_voice_state_update`
  - `FakeClient` voice state tracking (`voice_states`, `channel_edits`, `member_moves`).

- [ ] **Step 1: Write failing tests in `kekse/tests/temp_voice_router_tests.rs`** testing `Router::handle_voice_state_update` dispatch, panic isolation, and `FakeClient` voice helpers.
- [ ] **Step 2: Run `cargo test --manifest-path kekse/Cargo.toml --test temp_voice_router_tests`** and verify RED.
- [ ] **Step 3: Implement `Permissions` constants, `VoiceStateUpdateEvent`, `DiscordClient` voice methods, `SerenityAdapter` implementations, `Router` voice dispatch, and `SerenityEventHandler::voice_state_update` forwarding.**
- [ ] **Step 4: Run `cargo test --manifest-path kekse/Cargo.toml --test temp_voice_router_tests`** and verify PASS.
- [ ] **Step 5: Commit** `feat(bot): add voice state router dispatch and DiscordClient voice helpers`.

---

### Task 3: `TempVoiceService` Core Lifecycle, Room Controls & Security Guards

**Files:**
- Create: `kekse/src/tempvoice/service.rs`
- Create: `kekse/src/tempvoice/mod.rs` (initial exports)
- Modify: `kekse/src/lib.rs` (add `pub mod tempvoice;` only or defer full wiring to Task 5)
- Test: `kekse/tests/temp_voice_service_tests.rs`

**Interfaces:**
- Produces:
  - Validation helpers:
    - `sanitize_channel_name(raw: &str) -> Option<String>` (strips control chars/newlines, trims, caps to 100 chars)
    - `render_channel_name(template: &str, username: &str, display_name: &str) -> String`
    - `validate_user_limit(raw: i64) -> Result<u16, String>` (`0..=99`)
    - `validate_bitrate_kbps(raw: i64) -> Result<u16, String>` (`8..=96`)
  - `TempVoiceService`:
    - `new(repo: Arc<TempVoiceRepo>, guilds: Arc<GuildRepo>, suppression: Option<Arc<ActiveOperationGuard>>, default_embed_color: u32) -> Self`
    - `with_create_cooldown(self, cooldown: Duration) -> Self`
    - `on_voice_state_update(&self, client: Arc<dyn DiscordClient>, ev: VoiceStateUpdateEvent)`
    - `on_channel_delete(&self, _client: Arc<dyn DiscordClient>, ev: ChannelDeleteEvent)`
    - `resolve_controlled_channel(&self, client: &dyn DiscordClient, guild_id: &str, user_id: &str, member_perms: u64, allow_non_owner: bool) -> Result<(TempVoiceChannel, bool), RoomError>`
    - Room action methods returning `Result<TempVoiceChannel, RoomError>` (or `Result<(), RoomError>` for delete/kick):
      - `rename_room`, `set_room_limit`, `set_room_bitrate`, `toggle_lock`, `set_lock`, `toggle_hide`, `set_hide`, `permit_user`, `reject_user`, `kick_user`, `transfer_ownership`, `claim_room`, `delete_room`.
  - `RoomError` enum (`NotInTempChannel`, `NotOwner`, `OwnerStillPresent`, `InvalidInput(String)`, `SelfTarget`, `TargetNotInRoom`, `ApiError`, `DbError`) with `.user_message(locale: Locale) -> String` so internal errors never leak.

- [ ] **Step 1: Write failing tests in `kekse/tests/temp_voice_service_tests.rs`** covering:
  - Join-to-Create creates channel in configured category, sets owner overwrite, moves user, persists DB record
  - Cooldown blocks rapid duplicate channel creation by same user
  - Leaving empty temp channel deletes Discord channel & DB record (and ignores non-empty channels)
  - External `channel_delete` cleans up DB record
  - Name sanitization strips control chars/newlines & truncates to 100 chars; limit/bitrate bounds enforced
  - Auth: non-owner denied on rename/limit/bitrate/lock/hide/permit/reject/kick/transfer/delete; `MANAGE_CHANNELS` admin allowed
  - Claim denied when owner is still in room, allowed when owner left
  - Reject denies `VIEW_CHANNEL | CONNECT` and disconnects target if inside
  - Kick disconnects target in room and rejects kicking self or user not in room
- [ ] **Step 2: Run `cargo test --manifest-path kekse/Cargo.toml --test temp_voice_service_tests`** and verify RED.
- [ ] **Step 3: Implement `src/tempvoice/service.rs` and minimal `src/tempvoice/mod.rs`.**
- [ ] **Step 4: Run `cargo test --manifest-path kekse/Cargo.toml --test temp_voice_service_tests`** and verify PASS.
- [ ] **Step 5: Commit** `feat(tempvoice): add core lifecycle service and room control logic`.

---

### Task 4: Persistent Control Panel Frontend & `/tempvoice` Slash Command

**Files:**
- Create: `kekse/src/tempvoice/panel.rs`
- Modify: `kekse/src/tempvoice/mod.rs`
- Test: `kekse/tests/temp_voice_ui_tests.rs`

**Interfaces:**
- Produces:
  - Constants: `TEMPVOICE_UI_PREFIX = "tv_ui:"`, `TEMPVOICE_MODAL_PREFIX = "tv_modal:"`
  - `tempvoice::register(router, repo, guilds, suppression, default_embed_color) -> Arc<TempVoiceService>`
  - `TempVoiceService::build_control_panel_message(&self, guild_id: &str, locale: Locale) -> MessageSend`
  - `TempVoiceService::publish_control_panel(&self, client: &dyn DiscordClient, guild_id: &str, locale: Locale) -> Result<String, RoomError>`
  - `TempVoiceService::handle_command(...)` (`/tempvoice` subcommands: `setup`, `panel`, `status`, `disable`, `rename`, `limit`, `bitrate`, `lock`, `unlock`, `hide`, `unhide`, `permit`, `reject`, `kick`, `transfer`, `claim`, `delete`)
  - `TempVoiceService::handle_component(...)` (`tv_ui:*` buttons + user selects)
  - `TempVoiceService::handle_modal(...)` (`tv_modal:*` rename/limit/bitrate modals)
- Component layout (4 ActionRows, matching `kekse`'s frontend design & `en`/`tr`/`de` i18n):
  - Row 1: `Rename` | `Limit` | `Bitrate` | `Lock/Unlock` | `Hide/Unhide`
  - Row 2: `Claim` | `Kick` | `Transfer` | `Delete`
  - Row 3: User Select (`Permit / Trust`)
  - Row 4: User Select (`Reject / Block`)

- [ ] **Step 1: Write failing tests in `kekse/tests/temp_voice_ui_tests.rs`** testing panel embed/components layout, `en`/`tr`/`de` localization, button→modal open, modal submit rename/limit/bitrate, lock/hide toggles, permit/reject/kick/transfer/claim/delete components, and `/tempvoice setup|panel|status|disable` permission checks.
- [ ] **Step 2: Run `cargo test --manifest-path kekse/Cargo.toml --test temp_voice_ui_tests`** and verify RED.
- [ ] **Step 3: Implement `src/tempvoice/panel.rs` and complete `src/tempvoice/mod.rs`.**
- [ ] **Step 4: Run `cargo test --manifest-path kekse/Cargo.toml --test temp_voice_ui_tests`** and verify PASS.
- [ ] **Step 5: Commit** `feat(tempvoice): add control panel UI and /tempvoice slash command`.

---

### Task 5: Unified `/settings` Dashboard Integration & App Wiring

**Files:**
- Modify: `kekse/src/lib.rs`
- Modify: `kekse/src/setup/service.rs`
- Modify: `kekse/src/setup/mod.rs`
- Modify: `kekse/src/setup/settings_panel.rs`
- Test: `kekse/tests/temp_voice_wiring_tests.rs`

**Interfaces:**
- Wires `temp_voice_repo` and `temp_voice_svc` into `WiredApp` (`build_app_with_config` and `build_app_from_config`).
- Adds `temp_voice_repo` and `temp_voice_svc` to `SetupFeatureDeps`.
- Adds `tempvoice` section to `/settings` (`CommandChoice`, overview field, nav select option, `settings_ui:tv_*` channel selects/buttons, `settings_modal:tv_defaults` modal).

- [ ] **Step 1: Write failing integration tests in `kekse/tests/temp_voice_wiring_tests.rs`** testing `build_app` registers `/tempvoice`, `/settings section:tempvoice` renders themed section, overview includes TempVoice status, and `settings_ui:tv_*` updates creator/category/interface channels and posts panel with `MANAGE_GUILD` guard.
- [ ] **Step 2: Run `cargo test --manifest-path kekse/Cargo.toml --test temp_voice_wiring_tests`** and verify RED.
- [ ] **Step 3: Wire `TempVoiceRepo` and `TempVoiceService` into `src/lib.rs`, `src/setup/service.rs`, `src/setup/mod.rs`, and `src/setup/settings_panel.rs`.**
- [ ] **Step 4: Run `cargo test --manifest-path kekse/Cargo.toml --test temp_voice_wiring_tests`** and then full suite `cargo test --manifest-path kekse/Cargo.toml`.
- [ ] **Step 5: Commit** `feat(tempvoice): integrate TempVoice into /settings dashboard and app wiring`.
