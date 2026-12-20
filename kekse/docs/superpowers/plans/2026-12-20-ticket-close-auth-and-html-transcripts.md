# Ticket Close Authorization & Dual HTML Transcripts Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Restrict closing tickets to the claiming staff member (or category staff if unclaimed) plus members with `MANAGE_CHANNELS`, and upload two self-contained HTML transcripts (`ticket-{no}-simple.html` and `ticket-{no}-rich.html`) alongside the existing plain-text transcript (`ticket-{no}.txt`) showing participant names, ticket roles (`Opener`, `Claimed Staff`, `Staff`, `Other`, `Bot`), avatars, usernames, nicknames, and server roles.

**Architecture:** Extend `DiscordClient` with `channel_message_send_with_attachments` and `guild_member_profile` (both with safe default implementations), plus author profile fields on `ChannelMessageInfo`. Put participant classification, HTML escaping/URL sanitization, and both self-contained HTML renderers in a dedicated `src/tickets/transcript.rs` module. Update `src/tickets/mod.rs` to enforce the new `can_close_ticket` rule and attach all 3 transcript files in one Discord message.

**Tech Stack:** Rust, `serenity` (via `DiscordClient` / `SerenityAdapter`), `tokio`, `chrono`, inline HTML5/CSS3/vanilla JS (zero external CDN dependencies).

**Spec:** User request in conversation + `/grill-me` decisions:
- Close permission: If claimed, only claimer or `MANAGE_CHANNELS`; if unclaimed, only category staff (`staff_role_ids`) or `MANAGE_CHANNELS`. Opener cannot close.
- Output files (3 attachments): `ticket-{no}.txt` (unchanged), `ticket-{no}-simple.html` (clean HTML), `ticket-{no}-rich.html` (visually rich HTML).
- UI labels: English (`Opener`, `Claimed Staff`, `Staff`, `Other`, `Bot`).
- Packaging: Fully self-contained HTML (inline CSS/JS, no external CDN deps except Discord avatar/attachment URLs with graceful initial fallback).

## Global Constraints

- Exact attachment filenames: `ticket-{ticket_number}.txt`, `ticket-{ticket_number}-simple.html`, `ticket-{ticket_number}-rich.html`.
- Exact participant kind labels: `Opener`, `Claimed Staff`, `Staff`, `Other`, `Bot`.
- Close authorization:
  - When `ticket.claimed_by` is non-empty: only `caller_id == ticket.claimed_by` or `MANAGE_CHANNELS` permission.
  - When `ticket.claimed_by` is empty: only category `staff_role_ids` member or `MANAGE_CHANNELS` permission.
  - Ticket opener is NOT implicitly allowed to close.
- HTML must escape all user-controlled text (`&`, `<`, `>`, `"`, `'`) and only render `http://` / `https://` URLs for `href`/`src`.
- Zero external CDN dependencies (CSS and JS must be inline).
- Existing SQLite `tickets.transcript` column continues storing the plain-text transcript (no schema migration).
- All existing and new tests must pass (`cargo test`).

## Review Focus

1. **XSS in HTML transcripts:** Message content, usernames, nicknames, role names, form answers, close reason, or attachment URLs containing `<script>`, `onerror=`, or `javascript:` URLs must be escaped/rejected in both `simple` and `rich` HTML.
2. **Claimed ticket closed by another staff member (without `MANAGE_CHANNELS`):** Must be denied; only the claimer or `MANAGE_CHANNELS` may close a claimed ticket.
3. **Member left the server / `guild_member_profile` error:** Participant profile resolution must fall back gracefully to `ChannelMessageInfo` author fields (`username`, `global_name`, `avatar_url`, `is_bot`) and user ID without failing ticket close.
4. **Empty / missing avatar URL or broken avatar image:** Both HTML files must render a clean fallback initials badge when `avatar_url` is empty or fails to load.
5. **Multi-role precedence:** A user who is both the opener AND holds a staff role must be classified as `Opener`; a user who is both `claimed_by` AND holds a staff role must be classified as `Claimed Staff`.

---

### Task 1: Extend `DiscordClient` & `ChannelMessageInfo` with profile metadata and multi-attachment upload

**Files:**
- Modify: `src/bot/types.rs`
- Modify: `src/bot/mod.rs`
- Modify: `src/bot/client.rs`
- Modify: `src/bot/serenity_adapter.rs`
- Modify: `src/tickets/mod.rs` (add `..Default::default()` or fields to existing test `ChannelMessageInfo` literals only)
- Modify: `tests/antinuke_quarantine_tests.rs` (update `ChannelMessageInfo` literal)
- Modify: `tests/escalation_tickets_tests.rs` (update `ChannelMessageInfo` literals)

**Interfaces:**
- Produces in `src/bot/types.rs` (re-exported from `src/bot/mod.rs`):
  - `ChannelMessageInfo` gains: `pub author_global_name: String`, `pub author_avatar_url: String`, `pub author_is_bot: bool`
  - `#[derive(Debug, Clone, Default, PartialEq, Eq)] pub struct GuildMemberProfile { pub user_id: String, pub username: String, pub global_name: String, pub nickname: String, pub avatar_url: String, pub is_bot: bool, pub role_ids: Vec<String> }`
- Produces on `DiscordClient` (`src/bot/client.rs`):
  - `async fn channel_message_send_with_attachments(&self, channel_id: &str, data: MessageSend, files: Vec<(String, Vec<u8>)>) -> Result<(), DiscordError>` (default impl sends first file via `channel_message_send_with_attachment` with `data`, and remaining files with empty `MessageSend::default()`).
  - `async fn guild_member_profile(&self, guild_id: &str, user_id: &str) -> Result<GuildMemberProfile, DiscordError>` (default impl returns `Err(DiscordError::NilSession)`).
- Implemented in `SerenityAdapter` (`src/bot/serenity_adapter.rs`):
  - `channel_messages_list` populates `author_global_name`, `author_avatar_url` (using `m.author.avatar_url().unwrap_or_default()`), and `author_is_bot` (`m.author.bot`).
  - `channel_message_send_with_attachments` attaches all `(filename, bytes)` entries via `CreateAttachment::bytes` on a single `CreateMessage`.
  - `guild_member_profile` uses `self.resolve_member(guild_id, user_id)` and fills all `GuildMemberProfile` fields (`member.face()` or `member.avatar_url().or_else(|| member.user.avatar_url())`).

- [ ] **Step 1: Add fields to `ChannelMessageInfo` and define `GuildMemberProfile` in `src/bot/types.rs`, re-export from `src/bot/mod.rs`**
- [ ] **Step 2: Add `channel_message_send_with_attachments` and `guild_member_profile` default methods to `DiscordClient` in `src/bot/client.rs`**
- [ ] **Step 3: Implement both methods and populate message author fields in `src/bot/serenity_adapter.rs`**
- [ ] **Step 4: Update existing `ChannelMessageInfo` literals in `src/tickets/mod.rs`, `tests/antinuke_quarantine_tests.rs`, and `tests/escalation_tickets_tests.rs` with `..Default::default()`**
- [ ] **Step 5: Run `cargo test --lib` to verify compilation and existing tests pass**
- [ ] **Step 6: Commit**
  `git commit -m "bot: add member profile lookup and multi-attachment send"`

---

### Task 2: Fix Close Ticket Authorization (TDD)

**Files:**
- Modify: `src/tickets/mod.rs`
- Modify: `tests/escalation_tickets_tests.rs`

**Interfaces:**
- Produces in `src/tickets/mod.rs`:
  - `fn can_close_ticket(ticket: &TicketRecord, caller_id: &str, is_staff_or_mod: bool, has_manage_channels: bool) -> bool`

- [ ] **Step 1: Write failing unit tests in `src/tickets/mod.rs` for `can_close_ticket`**
  - `opener_cannot_close_unclaimed_ticket`: opener without staff/`MANAGE_CHANNELS` -> `false`
  - `opener_cannot_close_claimed_ticket`: opener even when ticket claimed by staff -> `false`
  - `staff_can_close_unclaimed_ticket`: `is_staff_or_mod = true`, `claimed_by = ""` -> `true`
  - `other_staff_cannot_close_claimed_ticket`: `is_staff_or_mod = true`, `claimed_by = "claimer-1"`, `caller_id = "other-staff"`, `has_manage_channels = false` -> `false`
  - `claimer_can_close_claimed_ticket`: `claimed_by = "claimer-1"`, `caller_id = "claimer-1"` -> `true`
  - `manage_channels_can_close_claimed_and_unclaimed`: `has_manage_channels = true` -> `true`
- [ ] **Step 2: Run `cargo test --lib tickets::tests::can_close` to verify RED (function not defined)**
- [ ] **Step 3: Implement `can_close_ticket` and update `cmd_close` in `src/tickets/mod.rs`**
  - Replace `let is_opener = ...; if !is_opener && !is_staff` with `let has_manage_channels = has_permission(interaction.member.as_ref(), Permissions::MANAGE_CHANNELS);` and `can_close_ticket(&ticket, &caller_id, is_staff, has_manage_channels)`.
  - Return clear denial messages:
    - When claimed: `"Only the staff member who claimed this ticket or members with Manage Channels can close it."`
    - When unclaimed: `"Only ticket staff or members with Manage Channels can close this ticket."`
- [ ] **Step 4: Run `cargo test --lib tickets::tests` and `cargo test --test escalation_tickets_tests` to verify GREEN** (updating any existing integration test assertion that assumed the opener could close, and adding integration tests for opener denied + non-claimer staff denied + claimer allowed).
- [ ] **Step 5: Commit**
  `git commit -m "tickets: restrict close button to claimer, staff, or manage channels"`

---

### Task 3: Transcript Participant Model & Simple + Rich HTML Renderers (TDD)

**Files:**
- Create: `src/tickets/transcript.rs`
- Modify: `src/tickets/mod.rs` (declare `mod transcript;`)

**Interfaces:**
- Produces in `src/tickets/transcript.rs`:
  - `#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)] pub enum ParticipantKind { Opener, ClaimedStaff, Staff, Other, Bot }`
    - `pub fn label(self) -> &'static str` (`"Opener"`, `"Claimed Staff"`, `"Staff"`, `"Other"`, `"Bot"`)
    - `pub fn css_key(self) -> &'static str` (`"opener"`, `"claimed"`, `"staff"`, `"other"`, `"bot"`)
  - `#[derive(Debug, Clone, PartialEq, Eq)] pub struct RoleBadge { pub id: String, pub name: String, pub color_hex: String }`
  - `#[derive(Debug, Clone, PartialEq, Eq)] pub struct TranscriptParticipant { pub user_id: String, pub username: String, pub display_name: String, pub nickname: String, pub avatar_url: String, pub is_bot: bool, pub kind: ParticipantKind, pub roles: Vec<RoleBadge>, pub message_count: usize }`
  - `pub struct TranscriptContext<'a>` containing `ticket`, `category`, `closed_by_id`, `reason`, `messages`, `fetch_warning`, `generated_at`, `participants: Vec<TranscriptParticipant>`, `participant_map: BTreeMap<String, TranscriptParticipant>`.
  - `pub fn build_transcript_context<'a>(ticket: &'a TicketRecord, category: Option<&'a TicketCategory>, closed_by_id: &'a str, reason: &'a str, messages: &'a [ChannelMessageInfo], profiles: &HashMap<String, GuildMemberProfile>, guild_roles: &[GuildRoleDetails], fetch_warning: Option<&'a str>, generated_at: DateTime<Utc>) -> TranscriptContext<'a>`
  - `pub fn escape_html(input: &str) -> String`
  - `pub fn sanitize_url(url: &str) -> Option<&str>`
  - `pub fn render_simple_html(ctx: &TranscriptContext<'_>) -> String`
  - `pub fn render_rich_html(ctx: &TranscriptContext<'_>) -> String`

- [ ] **Step 1: Write failing unit tests in `src/tickets/transcript.rs`**
  - `participant_classification_precedence`: opener with staff role -> `Opener`; claimer with staff role -> `ClaimedStaff`; other staff -> `Staff`; bot -> `Bot`; unrelated user -> `Other`.
  - `roles_exclude_everyone_and_sort_by_position`: `@everyone` (id == guild_id) omitted; higher position comes first; color converted to `#rrggbb`.
  - `xss_and_unsafe_urls_escaped_in_both_html_formats`: `<script>alert(1)</script>` in message/username/nickname/role/reason/form answer is escaped; `javascript:alert(1)` attachment/avatar URL is dropped.
  - `simple_html_contains_metadata_participants_and_messages`: verifies all names, usernames, nicknames, status labels, role badges, avatars (and fallback initials when missing), form answers, warning, and messages.
  - `rich_html_contains_stats_filters_lightbox_and_participant_cards`: verifies self-contained `<style>` + `<script>`, KPI stats, filter pills, search input, participant cards, image lightbox, and all participant metadata.
  - `self_contained_no_external_cdn_links`: asserts neither HTML references external stylesheet/script CDNs (`<link href="http`, `<script src="http`).
- [ ] **Step 2: Run `cargo test --lib tickets::transcript` to verify RED**
- [ ] **Step 3: Implement `src/tickets/transcript.rs`**
  - Implement `escape_html`, `sanitize_url`, `build_transcript_context`, `render_simple_html`, and `render_rich_html` cleanly with inline CSS/JS and responsive + print styles.
- [ ] **Step 4: Run `cargo test --lib tickets::transcript` to verify GREEN**
- [ ] **Step 5: Commit**
  `git commit -m "tickets: add participant classification and simple/rich HTML transcripts"`

---

### Task 4: Wire 3-File Transcript Upload & Profile Enrichment in `cmd_close` (TDD)

**Files:**
- Modify: `src/tickets/mod.rs`
- Modify: `tests/common/mod.rs` (record multiple attachments in `FakeClient`)
- Modify: `tests/escalation_tickets_tests.rs`

**Interfaces:**
- Consumes: `DiscordClient::guild_member_profile`, `DiscordClient::guild_roles_list`, `DiscordClient::channel_message_send_with_attachments`, `transcript::build_transcript_context`, `transcript::render_simple_html`, `transcript::render_rich_html`.

- [ ] **Step 1: Update `FakeClient` in `tests/common/mod.rs` to capture multi-file attachments in `sent_attachments` (via `channel_message_send_with_attachments`) and optionally serve `GuildMemberProfile` test data**
- [ ] **Step 2: Write failing integration test `close_ticket_uploads_txt_simple_and_rich_html_transcripts` in `tests/escalation_tickets_tests.rs`**
  - Verifies closing a ticket sends all 3 files: `ticket-{no}.txt`, `ticket-{no}-simple.html`, `ticket-{no}-rich.html`.
  - Verifies `simple` and `rich` HTML contain opener (`Opener`), claimer (`Claimed Staff`), unrelated user (`Other`), username, nickname, role names, avatar URL, and messages.
  - Verifies fallback still succeeds when `guild_member_profile` fails (returns `Err`).
- [ ] **Step 3: Run `cargo test --test escalation_tickets_tests close_ticket_uploads` to verify RED**
- [ ] **Step 4: Update `cmd_close` in `src/tickets/mod.rs` to gather `guild_roles` and per-participant `GuildMemberProfile` (falling back to `guild_member_roles_list` if profile fails), build `TranscriptContext`, render both HTML files, and call `channel_message_send_with_attachments` with all 3 files**
- [ ] **Step 5: Run full test suite (`cargo test`) to verify everything is green**
- [ ] **Step 6: Commit**
  `git commit -m "tickets: upload txt, simple HTML, and rich HTML transcripts on close"`
