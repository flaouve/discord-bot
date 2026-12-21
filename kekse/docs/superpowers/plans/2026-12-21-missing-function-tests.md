# Missing Function-Level Tests Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add focused, function-level unit and edge-case integration tests for recently added Kekse features whose helper functions or error paths currently lack direct coverage.

**Architecture:** Keep pure helper unit tests inline inside each module's `#[cfg(test)] mod tests` (matching existing repository convention in `src/bot/embed.rs`, `src/tickets/transcript.rs`, and `src/snapshot/discord_template.rs`), and add targeted UI/modal error-path integration tests to the existing `tests/*_ui_tests.rs` files.

**Tech Stack:** Rust 2021, `tokio::test`, `cargo test`, `kekse_bot` library crate, `tests/common` (`FakeClient`, `open_memory_db`).

**Spec:** User request (2026-12-21): add missing function-by-function `cargo test` tests for newly added features.

## Global Constraints

- Follow existing inline `#[cfg(test)] mod tests` conventions inside `src/` and `tests/*_ui_tests.rs` for integration tests.
- Do not modify production behavior unless a real bug is discovered while writing tests (if a bug is found, report it clearly and fix minimally).
- Keep tests deterministic, self-contained, and free of network calls.
- All tests must pass via `cargo test` with zero new compiler warnings.
- Each task must run and verify its own targeted test command plus the full relevant test target.

## Review Focus

- `src/bot/embed.rs`: `truncate_runes` with `max_runes <= 3`, `max_runes == 0`, and multi-byte UTF-8 characters (no panics on char boundaries).
- `src/bot/embed.rs`: `parse_hex_color` accepting empty strings as fallback, `#` prefix optional, rejecting 3-digit/7-digit/non-hex inputs.
- `src/tickets/transcript.rs`: `sanitize_url` rejecting control characters, embedded whitespace, and non-`http(s)://` schemes (case-insensitive).
- `src/tickets/transcript.rs`: `format_role_color_hex` masking upper bits (`0x00ff_ffff`) and returning `#99aab5` for `0`.
- `src/snapshot/discord_template.rs`: `deserialize_u64_flexible` rejecting negative integers and non-numeric strings while accepting `null`, `""`, stringified u64, and integer u64.

---

### Task 1: Unit tests for `src/bot/embed.rs` theming helpers

**Files:**
- Modify: `src/bot/embed.rs`

**Interfaces:**
- Tests existing public functions:
  - `truncate_runes(s: &str, max_runes: usize) -> String`
  - `parse_hex_color(raw: &str, fallback: u32) -> Result<u32, InvalidHexColorError>`
  - `apply_guild_theme(embed: &mut Embed, color_hex: &str, footer: &str, fallback_color: u32)`

- [ ] **Step 1: Add unit tests to `mod tests` in `src/bot/embed.rs`**
  - `truncate_runes_handles_zero_short_exact_ellipsis_and_utf8`: assert `truncate_runes("abcdef", 0) == ""`, `truncate_runes("abc", 3) == "abc"`, `truncate_runes("abcd", 3) == "abc"`, `truncate_runes("abcdef", 5) == "ab..."`, `truncate_runes("🍪🍪🍪🍪🍪", 4) == "🍪..."`.
  - `parse_hex_color_validates_format_and_uses_fallback`: assert empty/whitespace returns `fallback`, `"#5865F2"` and `"5865f2"` return `0x5865F2`, `"#fff"`, `"#1234567"`, `"#GGGGGG"` return `Err(InvalidHexColorError)`.
  - `apply_guild_theme_sets_color_footer_fallback_and_truncates`: assert valid hex + trimmed footer are applied, invalid hex falls back to `fallback_color`, empty/whitespace footer leaves `embed.footer` as `None`, footer > 2048 chars is truncated to 2048 chars.

- [ ] **Step 2: Run unit tests**
  Run: `cargo test --lib bot::embed::tests`
  Expected: PASS (6 passed).

- [ ] **Step 3: Commit**
  ```bash
  git add src/bot/embed.rs
  git commit -m "test(embed): add unit tests for truncate_runes, parse_hex_color, and apply_guild_theme"
  ```

---

### Task 2: Unit tests for `src/tickets/transcript.rs` helper functions

**Files:**
- Modify: `src/tickets/transcript.rs`

**Interfaces:**
- Tests existing helpers inside `mod tests`:
  - `escape_html(input: &str) -> String`
  - `sanitize_url(url: &str) -> Option<&str>`
  - `format_role_color_hex(color: u32) -> String`
  - `compute_initials(name: &str) -> String`
  - `is_image_url(url: &str) -> bool`
  - `attachment_filename(url: &str) -> String`
  - `non_empty<'a>(values: &[&'a str]) -> &'a str`
  - `form_pairs<'a>(ticket: &'a TicketRecord, category: Option<&'a TicketCategory>) -> Vec<(String, &'a str)>`

- [ ] **Step 1: Add unit tests to `mod tests` in `src/tickets/transcript.rs`**
  - `escape_html_escapes_all_five_special_chars_and_preserves_unicode`
  - `sanitize_url_accepts_http_https_and_rejects_unsafe_or_whitespace`
  - `format_role_color_hex_handles_zero_padding_and_alpha_mask`
  - `compute_initials_handles_multiword_single_unicode_and_empty`
  - `is_image_url_checks_extensions_ignoring_query_and_fragment`
  - `attachment_filename_strips_query_fragment_and_falls_back`
  - `non_empty_returns_first_trimmed_value_or_empty`
  - `form_pairs_uses_category_questions_and_falls_back_for_blank_or_missing`

- [ ] **Step 2: Run unit tests**
  Run: `cargo test --lib tickets::transcript::tests`
  Expected: PASS (14 passed).

- [ ] **Step 3: Commit**
  ```bash
  git add src/tickets/transcript.rs
  git commit -m "test(tickets): add function-level unit tests for transcript helpers"
  ```

---

### Task 3: Unit tests for `src/snapshot/discord_template.rs` parser helpers

**Files:**
- Modify: `src/snapshot/discord_template.rs`

**Interfaces:**
- Tests existing helpers inside a new `#[cfg(test)] mod tests`:
  - `map_channel_type(kind: u64) -> Option<ChannelType>`
  - `strip_http_scheme(s: &str) -> (&str, bool)`
  - `strip_known_template_prefix(s: &str) -> Option<&str>`
  - `parse_discord_template_json(raw_json: &str) -> Result<DiscordTemplateData, String>`

- [ ] **Step 1: Add `#[cfg(test)] mod tests` to `src/snapshot/discord_template.rs`**
  - `map_channel_type_maps_all_supported_types_and_rejects_unknown` (0, 2, 4, 5, 13, 15, 16 vs 1, 3, 99).
  - `strip_http_scheme_and_prefix_are_case_insensitive_and_utf8_safe` (`HTTPS://`, `http://`, schemeless, `DISCORD.NEW/`, `Discord.com/template/`, `discordapp.com/template/`, multibyte leading chars).
  - `parse_discord_template_json_sorts_roles_and_categories_and_defaults_everyone_id` (roles sorted by position then id; categories sorted before text/voice; missing `@everyone` falls back to `"0"`).
  - `parse_discord_template_json_rejects_negative_and_non_numeric_bitfields` (negative integer and `"abc"` permissions both return `Err`).
  - `parse_discord_template_json_handles_empty_roles_and_channels_and_empty_string_bitfields` (`permissions: ""` -> `0`).

- [ ] **Step 2: Run unit tests**
  Run: `cargo test --lib snapshot::discord_template::tests`
  Expected: PASS (5 passed).

- [ ] **Step 3: Commit**
  ```bash
  git add src/snapshot/discord_template.rs
  git commit -m "test(snapshot): add unit tests for discord template parser helpers"
  ```

---

### Task 4: Edge-case UI & modal error-path integration tests

**Files:**
- Modify: `tests/escalation_ui_tests.rs`
- Modify: `tests/snapshot_template_ui_tests.rs`
- Modify: `tests/tickets_ui_tests.rs`

**Interfaces:**
- Uses existing test harnesses in each file (`FakeClient`, `open_memory_db`, panel/service constructors).

- [ ] **Step 1: Add `escalation_ui_tests.rs` edge-case test**
  - `invalid_config_and_rule_points_modals_do_not_corrupt_state`: submit non-numeric decay/points and assert an error response is returned while existing DB config remains unchanged.

- [ ] **Step 2: Add `tickets_ui_tests.rs` edge-case test**
  - `editing_missing_category_falls_back_safely`: trigger edit/toggle component for a deleted/non-existent category ID and assert it returns a safe error or overview without panicking.

- [ ] **Step 3: Add `snapshot_template_ui_tests.rs` edge-case test**
  - `custom_template_modal_surfaces_fetch_error_cleanly`: configure `FakeClient` `discord_templates` with `Err(DiscordError::...)` for a valid template code, submit the custom modal, and assert the user receives an error message without panicking.

- [ ] **Step 4: Run targeted integration tests and full test suite**
  Run: `cargo test --test escalation_ui_tests --test tickets_ui_tests --test snapshot_template_ui_tests && cargo test --lib`
  Expected: PASS with zero warnings/errors.

- [ ] **Step 5: Commit**
  ```bash
  git add tests/escalation_ui_tests.rs tests/tickets_ui_tests.rs tests/snapshot_template_ui_tests.rs
  git commit -m "test(ui): add edge-case and error-path tests for escalation, tickets, and template panels"
  ```
