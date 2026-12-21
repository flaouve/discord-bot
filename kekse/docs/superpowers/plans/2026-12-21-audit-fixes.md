# Security, Async/Sync & Code Quality Audit Fixes Plan

> **For agentic workers:** Execute task-by-task with TDD (failing test first, minimal fix, verify green).

**Goal:** Resolve the verified Security, Async/Sync & Concurrency, and Code Quality findings from the 2026-12-21 full-project audit of `kekse`.

**Architecture:** Surgical, minimal fixes scoped directly to the verified audit findings; preserve existing public APIs (`process_expired_bans`, `run_periodic_tick`) where tests call them, adding `*_with_cancel` variants for graceful shutdown.

**Tech Stack:** Rust 2021, Tokio, Serenity 0.12, reqwest 0.12, rusqlite 0.32.

## Global Constraints
- Follow TDD: write a failing test for each bug/behavior change before editing production code (except pure warning/log/message cleanups).
- Do not break existing tests or public signatures used by integration tests.
- Keep diffs minimal and focused; do not reorganize unrelated modules.
- Zero `cargo clippy --all-targets` warnings in touched code.

## Tasks

### Task 1: Link Filter Hardening & DoS Guard (`src/security/link_filter.rs`)
- Treat `\` as a host/path delimiter in `parse_http_url` (`['/', '\\', '?', '#']`) and normalize `\` to `/` in `check_malicious_url_path_with_extras`.
- Normalize fullwidth ASCII (`U+FF01..=U+FF5E` → `U+0021..=U+007E`) in `confusable_to_ascii`.
- Early-return `n.max(m)` in `damerau_levenshtein` when `n.abs_diff(m) > 2` (and cap label length check).

### Task 2: Anti-Nuke Webhook Spam Atomic Check-and-Drain (`src/antinuke/mod.rs`)
- Replace the split `state.lock()` check + drain in `AntiNukeService::inspect_message` with a single atomic critical section (`record_webhook_and_drain_if_triggered`) to eliminate the TOCTOU race causing duplicate bulk deletes/webhook deletions.
- Log errors from `inspect_message`? (`inspect_message` returns `bool`, so nothing to log there; keep clean.)

### Task 3: Graceful Shutdown Timeout, Worker Panic Logging & Inner Cancellation
- `src/lib.rs`: Wrap `expiry_done`, `snapshot_done`, `log_done` joins in `tokio::time::timeout(Duration::from_secs(15), ...)` and log `JoinError` or timeout warnings instead of `let _ =`.
- `src/moderation/service.rs`: Add `process_expired_bans_with_cancel(..., cancel: &CancellationToken)` called by `start_ban_expiry_worker`; `process_expired_bans` delegates with a fresh token.
- `src/snapshot/mod.rs`: Add `run_periodic_tick_with_cancel(..., cancel: &CancellationToken)` called by `start_periodic_worker`; `run_periodic_tick` delegates with a fresh token.

### Task 4: Reusable `reqwest::Client`, Redirect Policy & Body Cap (`src/bot/serenity_adapter.rs`)
- Store a reusable `reqwest::Client` (`timeout(15s)`, `redirect::Policy::none()`, `user_agent`) on `SerenityAdapter`.
- Cap Discord template API response body at 2 MiB (checking `content_length()` and streaming chunks) before `parse_discord_template_json`.
- Fix `channel_messages_bulk_delete` fallback to track failures, log `warn!`, and return `Err(last_err)` if any non-404 individual deletion fails.

### Task 5: Corrupted JSON Handling & Swallowed DB/Channel Errors
- `src/store/security_repo.rs`:
  - `map_restricted_row`: return `rusqlite::Error::FromSqlConversionFailure` if `saved_roles` or `overwritten_channel_ids` JSON is corrupted (never silently restore 0 roles).
  - `get_settings`: log `tracing::warn!` on malformed JSON before falling back.
- `src/store/ticket_repo.rs`: log `tracing::warn!` on malformed JSON in `map_category_row` and `map_ticket_row`.
- `src/quarantine/mod.rs`: log `warn!`/`error!` when `upsert_restricted` or `delete_restricted` fails on release.
- `src/tickets/mod.rs`: log `warn!` if rollback `guild_channel_delete` fails after DB ticket insert error.

### Task 6: Onboarding Autorole Safety & Ticket Staff Role Validation
- `src/onboarding/service.rs`: re-check `validate_role_safety` before assigning `autorole_id` in `handle_member_add`, logging a warning and skipping if unsafe.
- `src/tickets/panel.rs`: validate `is_valid_snowflake(role_id)` and reject `role_id == interaction.guild_id` in `mgr_toggle_staff_role`.

### Task 7: Clippy Warnings & Minor Cleanup
- `src/tickets/transcript.rs`: fix 6 `write!()` → `writeln!()` clippy warnings.
- `src/moderation/duration.rs`: replace leftover Go wording `"time.Duration"` with `"maximum supported range"`.

## Review Focus
- `damerau_levenshtein` is `pub`: callers comparing unrelated strings with length diff > 2 must still work cleanly or wait — check if any test asserts exact `damerau_levenshtein` distance when `|n-m| > 2`! Use a private `damerau_levenshtein_bounded(a, b, 2)` helper so the public function keeps exact semantics.
- Backslash URL parsing must not break standard `https://` URLs with normal paths/queries.
- Fullwidth ASCII normalization must handle both uppercase and lowercase fullwidth letters (`\u{FF21}..=\u{FF3A}` and `\u{FF41}..=\u{FF5A}`) by lowercasing before matching.
- Corrupted `restricted_members` JSON must fail loudly instead of deleting the DB row and wiping user roles.
- Template response body cap must reject chunked responses exceeding 2 MiB even when `Content-Length` is absent.
