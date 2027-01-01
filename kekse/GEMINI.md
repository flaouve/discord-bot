# Kekse Discord Bot — Project Rules (`GEMINI.md`)

## Stack & Architecture
- **Language / Runtime:** Rust (edition 2021), `serenity` 0.12, `tokio`, `rusqlite` (bundled SQLite).
- **Crate Layout:** Library `kekse_bot` (`src/lib.rs`), binary `kekse-bot` (`src/main.rs`).
- **Command Wiring:** Every new slash command module must be registered in **both** `build_app_with_config` and `build_app_from_config` in `src/lib.rs`, and listed in `src/setup/help.rs`.
- **Command Count Test:** Whenever slash commands are added or removed, update the registered command list and count assertion in `tests/app_e2e_tests.rs`.

## Localization (i18n)
- All user-facing strings (command descriptions, option descriptions, choices, embed titles/fields, error messages) must support **EN / TR / DE** via `crate::i18n::{pick, tr_de_loc, Locale}`.
- Never hardcode English-only user-visible error text when returning localized errors.

## Embeds & UX
- Always apply guild theming (`apply_guild_theme`) when inside a guild and enforce Discord limits (`sanitize_embed_bounds`) before sending embeds.
- Respect Discord's 3-second interaction ACK timeout: defer before slow I/O or network calls.
- Error responses should be ephemeral and clearly formatted without exposing internal stack traces or raw secrets.

## Security & Hardening
- Zero unnecessary external dependencies; prefer stdlib and existing workspace crates before adding anything to `Cargo.toml`.
- Treat all user input as hostile: validate bounds, cap lengths/recursion/sizes/counts, and avoid `unwrap()` / `expect()` / panics on untrusted input paths.
- Parameterize all SQLite queries; enforce guild scoping and fail-closed permission checks (`MANAGE_GUILD`, `MANAGE_CHANNELS`, `guild_owner_id`, etc.) on admin/config actions.
- Never commit secrets, tokens, or `.env` files.

## Testing & Verification
- Follow TDD for features and bug fixes: write a failing test first, watch it fail, implement the minimal fix, then verify green.
- Run relevant integration tests plus `cargo test --lib` and `tests/app_e2e_tests.rs` before releasing.
- Report exact command output and test counts — never claim success without running verification.

## Versioning & Releases
- Follow **Semantic Versioning** (`MAJOR.MINOR.PATCH`):
  - `MAJOR`: breaking changes
  - `MINOR`: new backwards-compatible features/commands
  - `PATCH`: bug fixes, hardening, small UI polish
- Keep `Cargo.toml`, `CHANGELOG.md` (Keep a Changelog format), and git tags in sync.
- Tag releases using `MAJOR.MINOR.PATCH` (e.g., `0.12.0`).
