# Kekse UI/UX & Settings Overhaul Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Rebrand the bot from Alpha to Kekse, consolidate all scattered configuration commands into a unified, modern interactive `/settings` dashboard and `/setup` wizard with Discord native selects and modals, and align `/rules`, `/rolemenu`, and a new `/help` command under one cohesive English UI/UX.

**Architecture:** We extend `bot.Router` to dispatch `InteractionModalSubmit` interactions, then rebuild `internal/setup` around a stateful custom-ID router (`settings_ui:`, `setup_wiz:`, `settings_log:`) that renders themed Discord embeds (`bot.ApplyGuildTheme`) with native Channel/Role select menus, buttons, and modals. Overlapping slash commands (`/modlog`, `/welcome`, `/autorole`, and the 8 old `/settings` subcommands) are removed so Discord's command list is clean and organized.

**Tech Stack:** Go 1.26, `github.com/bwmarrin/discordgo` v0.29.0, SQLite (`modernc.org/sqlite`), standard `testing` package.

## Global Constraints

- All user-facing UI strings, embeds, buttons, modals, and help text MUST be in **English**.
- Bot brand name is **Kekse**; default DB path is `./kekse.db`; Go module name is `kekse-bot`.
- All embed responses must apply the guild's theme via `bot.ApplyGuildTheme(embed, cfg.EmbedColor, cfg.EmbedFooter, bot.DefaultEmbedColor)`.
- Every interactive settings/setup action must verify `discordgo.PermissionManageGuild` via `bot.HasPermission`.
- Keep all existing unit tests passing and follow strict TDD (write failing test -> verify fail -> implement -> verify pass -> commit).

## Review Focus

- Unhandled `InteractionModalSubmit` or malformed `custom_id` parts must fail gracefully with an ephemeral error rather than panicking or silently dropping.
- Discord Modal text inputs have a max of 5 components per modal and 45-char labels; `appearance` modal must fit within 5 fields (`color`, `footer`, `welcome_title`, `rules_title`, `modlog_title`).
- Clearing optional fields (e.g., empty nickname or empty welcome message in a modal, or clicking Clear/Reset buttons) must persist empty strings in `GuildRepo` without overwriting unrelated fields.
- Removing `/modlog`, `/welcome`, `/autorole` from command registration must not break `GuildMemberAdd` or moderation audit logging.
- `settings_log:` component interactions must preserve a "Back to Settings" navigation path when opened from `/settings`.

---

### Task 1: Full Rebrand from Alpha to Kekse (`kekse-bot`)

**Files:**
- Modify: `go.mod`
- Modify: `.env.example`
- Modify: `internal/config/config.go`
- Modify: `internal/config/config_test.go`
- Modify: `internal/setup/service.go`
- Modify: `cmd/bot/main.go`
- Modify: `cmd/bot/main_test.go`
- Modify: all `internal/*/*.go` files importing `alpha-bot/...`

**Interfaces:**
- Produces: Go module `kekse-bot`, `config.Load` defaults (`BotName: "Kekse"`, `DBPath: "./kekse.db"`), `setup.NewServiceWithLogs` fallback `botName = "Kekse"`.

- [ ] **Step 1: Update `config_test.go` and `setup_test.go` expectations to Kekse (RED)**

In `internal/config/config_test.go`, update the default-values test to assert `cfg.BotName == "Kekse"` and `cfg.DBPath == "./kekse.db"`.

- [ ] **Step 2: Run tests to verify failure**

Run: `go test ./internal/config/...`
Expected: FAIL because `defaultBotName` is still `"Alpha"` and `defaultDBPath` is `"./alpha.db"`.

- [ ] **Step 3: Update `go.mod`, imports, config defaults, `.env.example`, and test fixtures**

1. Change `module alpha-bot` to `module kekse-bot` in `go.mod`.
2. Replace `"alpha-bot/` with `"kekse-bot/` across all `.go` files in `cmd/` and `internal/`.
3. In `internal/config/config.go`: set `defaultBotName = "Kekse"` and `defaultDBPath = "./kekse.db"`.
4. In `internal/setup/service.go`: set fallback `botName = "Kekse"`.
5. In `.env.example`: set `BOT_NAME=Kekse` and `DB_PATH=./kekse.db`.
6. Update `"Alpha"` / `"Alpha Server"` test fixtures in `cmd/bot/main_test.go`, `internal/bot/router_test.go`, `internal/onboarding/onboarding_test.go`, `internal/logging/logging_test.go`, and `internal/setup/setup_test.go` to `"Kekse"` / `"Kekse Server"`.

- [ ] **Step 4: Run full test suite to verify pass**

Run: `go test ./...`
Expected: PASS across all packages, and `grep -rn "alpha-bot" cmd internal go.mod` returns nothing.

- [ ] **Step 5: Commit**

```bash
git add -A
git commit -m "chore: rebrand module and defaults from Alpha to Kekse"
```

---

### Task 2: Router Modal Support (`RegisterModal` & `InteractionModalSubmit`)

**Files:**
- Modify: `internal/bot/router.go`
- Test: `internal/bot/router_test.go`

**Interfaces:**
- Produces:
  - `type ModalHandler func(ctx context.Context, client DiscordClient, i *discordgo.InteractionCreate)`
  - `func (r *Router) RegisterModal(prefix string, h ModalHandler)`

- [ ] **Step 1: Write failing test for modal routing in `internal/bot/router_test.go`**

Add `TestRouterDispatchesModalSubmitByPrefix` and `TestRouterIgnoresUnknownModalSubmit` verifying that `r.RegisterModal("settings_modal:", h)` invokes `h` when `i.Type == discordgo.InteractionModalSubmit` and `i.ModalSubmitData().CustomID == "settings_modal:theme"`.

- [ ] **Step 2: Run test to verify it fails**

Run: `go test ./internal/bot/... -run TestRouter.*Modal`
Expected: FAIL with `RegisterModal` undefined.

- [ ] **Step 3: Implement `ModalHandler` and `RegisterModal` in `internal/bot/router.go`**

Add `modals []modalEntry` to `Router`, `RegisterModal(prefix string, h ModalHandler)`, and `case discordgo.InteractionModalSubmit:` in `HandleInteraction` matching by `strings.HasPrefix(data.CustomID, entry.prefix)`.

- [ ] **Step 4: Run tests to verify pass**

Run: `go test ./internal/bot/...`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add internal/bot/router.go internal/bot/router_test.go
git commit -m "feat(bot): add modal submit routing to Router"
```

---

### Task 3: Unified `/settings` Interactive Dashboard & Command Cleanup

**Files:**
- Modify: `internal/moderation/commands.go` (remove `/modlog` slash command registration)
- Modify: `internal/onboarding/commands.go` (remove `/welcome` and `/autorole` slash command registrations)
- Modify: `internal/setup/commands.go` (replace 8 `/settings` subcommands with unified `/settings` + optional `section` choice)
- Create: `internal/setup/settings_panel.go` (dashboard embed builders, component & modal handlers for `settings_ui:` and `settings_modal:`)
- Modify: `internal/setup/log_panel.go` (apply guild theme + add "Back to Settings" button when navigated from `/settings`)
- Modify: `internal/setup/service.go` (wire `HandleSettings`, `HandleSettingsComponent`, `HandleSettingsModal`)
- Modify: `internal/setup/setup_test.go` (and update `moderation_test.go` / `onboarding_test.go` if they test removed slash command registrations)

**Interfaces:**
- Consumes: `bot.Router.RegisterModal`, `bot.ApplyGuildTheme`, `store.GuildRepo`, `store.LogRepo`.
- Produces:
  - `/settings` command with optional `section` string choice (`overview`, `moderation`, `onboarding`, `appearance`, `profile`, `logging`).
  - `settings_ui:` component prefix and `settings_modal:` modal prefix.

- [ ] **Step 1: Write failing tests for unified `/settings` dashboard, section navigation, channel/role select, and modal updates**

In `internal/setup/setup_test.go`, write tests covering:
1. `/settings` (no options) returns an ephemeral embed titled `Kekse Settings — Overview` with status fields and section navigation components.
2. `/settings section:appearance` opens the Appearance & Theme section directly with `Edit Theme & Titles` and `Reset Theme` buttons.
3. `settings_ui:mod_ch` (ChannelSelect) updates `ModlogChannelID` and refreshes the Moderation view.
4. `settings_ui:onb_role` (RoleSelect) updates `AutoroleID` and refreshes the Onboarding view.
5. `settings_ui:app_modal` returns `InteractionResponseModal` with 5 text inputs (`color`, `footer`, `welcome_title`, `rules_title`, `modlog_title`), and submitting `settings_modal:appearance` persists the values and updates the embed.
6. `settings_ui:prof_modal` / `settings_modal:profile` updates `BotNickname` and calls `GuildMemberNickname`.
7. `/modlog`, `/welcome`, `/autorole` are no longer registered on `Router.Commands()`.

- [ ] **Step 2: Run tests to verify failure**

Run: `go test ./internal/setup/... ./internal/moderation/... ./internal/onboarding/...`
Expected: FAIL.

- [ ] **Step 3: Implement unified `/settings` panel, modals, and command cleanup**

1. Remove `/modlog` registration from `internal/moderation/commands.go` and `/welcome`, `/autorole` registrations from `internal/onboarding/commands.go`.
2. Update `internal/setup/commands.go` so `/settings` has one optional `section` string option with choices (`Overview`, `Moderation`, `Onboarding`, `Appearance`, `Bot Profile`, `Event Logging`), and register `settings_ui:` component handler + `settings_modal:` modal handler.
3. Create `internal/setup/settings_panel.go` with clean, card-style embeds, `🟢` / `⚪` status indicators, native `ChannelSelectMenu` / `RoleSelectMenu`, action buttons (`Clear`, `Reset`, `Edit ...`, `Back to Overview`), and modal builders/handlers.
4. Update `internal/setup/log_panel.go` so `buildLogPanel` applies `bot.ApplyGuildTheme` and includes a `Back to Settings` button (`settings_ui:nav:overview`).

- [ ] **Step 4: Run tests to verify pass**

Run: `go test ./...`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add -A
git commit -m "feat(setup): unify /settings into interactive dashboard with modals and clean up legacy config commands"
```

---

### Task 4: Interactive `/setup` Step-by-Step Onboarding Wizard

**Files:**
- Modify: `internal/setup/commands.go` (update `/setup` description & remove cluttered options or keep optional quick-jump; register `setup_wiz:` component & modal handlers)
- Create: `internal/setup/wizard.go` (4-step wizard state, embed builders with progress bar, `setup_wiz:` handlers)
- Test: `internal/setup/setup_test.go`

**Interfaces:**
- Consumes: `settings_panel.go` helpers, `store.GuildRepo`, `store.LogRepo`, `bot.ApplyGuildTheme`.
- Produces: `/setup` launching Step 1/4 of the interactive wizard (`setup_wiz:` prefix).

- [ ] **Step 1: Write failing tests for `/setup` 4-step wizard**

In `internal/setup/setup_test.go`, test:
1. `/setup` opens Step 1/4 (Moderation & Modlog) with progress indicator `[1/4]`.
2. Clicking `Next` (`setup_wiz:step:2`) transitions to Step 2/4 (Onboarding: Welcome Channel, Message, Autorole).
3. Clicking `Next` -> Step 3/4 (Appearance & Bot Profile) -> Step 4/4 (Event Logging & Finish Summary).
4. Clicking `Finish` displays the final summary embed with a button to open `/settings` (`settings_ui:nav:overview`).

- [ ] **Step 2: Run tests to verify failure**

Run: `go test ./internal/setup/... -run TestSetupWizard`
Expected: FAIL.

- [ ] **Step 3: Implement `internal/setup/wizard.go` and wire `/setup` in `commands.go` & `service.go`**

- [ ] **Step 4: Run tests to verify pass**

Run: `go test ./internal/setup/...`
Expected: PASS.

- [ ] **Step 5: Commit**

```bash
git add internal/setup/
git commit -m "feat(setup): replace /setup with interactive 4-step onboarding wizard"
```

---

### Task 5: Polish `/rules`, `/rolemenu` Embeds and Add `/help` Command

**Files:**
- Modify: `internal/rules/service.go`
- Modify: `internal/rules/rules_test.go`
- Modify: `internal/onboarding/service.go`
- Modify: `internal/onboarding/onboarding_test.go`
- Create: `internal/setup/help.go` (or `internal/bot/help.go` — `/help` command showing categorized Kekse commands in a themed embed)
- Modify: `internal/setup/commands.go` (register `/help`)
- Test: `internal/setup/setup_test.go`

**Interfaces:**
- Consumes: `bot.ApplyGuildTheme`, `store.GuildRepo`.
- Produces: Polished `/rules view` and `/rolemenu` embeds, plus `/help` slash command.

- [ ] **Step 1: Write failing tests for `/rules` empty/themed embed, `/rolemenu` themed embed with role list, and `/help` command**

- [ ] **Step 2: Run tests to verify failure**

Run: `go test ./internal/rules/... ./internal/onboarding/... ./internal/setup/...`
Expected: FAIL.

- [ ] **Step 3: Implement `/rules` & `/rolemenu` embed polish and `/help` command**

1. In `internal/rules/service.go`: render empty-state rules with a themed embed + helpful `/rules add` hint; add rule count footer/field on `/rules view`.
2. In `internal/onboarding/service.go`: apply `bot.ApplyGuildTheme` to `CreateRoleMenu` embed (load guild settings if available or accept theme) and list `<@&roleID>` mentions cleanly in the description.
3. Add `/help` command in `internal/setup/help.go` & `commands.go` presenting Kekse's categorized commands (`Moderation`, `Rules`, `Onboarding`, `Settings & Setup`, `Utility`) in a clean themed embed.

- [ ] **Step 4: Run full test suite**

Run: `go test ./...`
Expected: PASS across all packages.

- [ ] **Step 5: Commit**

```bash
git add -A
git commit -m "feat(ui): polish /rules and /rolemenu embeds and add /help command"
```
