# Comprehensive Event Logging & Flexible Channel Routing Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Expand the Discord bot's event logging to cover all feasible guild and user activity events in `discordgo v0.29.0` (77 events across 12 categories), keep only the 6 existing moderation events enabled by default, and support flexible single-channel, per-category, and per-event channel routing via `/settings` and the interactive `settings_log:` panel.

**Architecture:** Extend `internal/store` with the expanded event catalog, `RoutingModePerEvent`, idempotent `guild_log_events.channel_id` schema migration, and `ResolveChannelForEvent`; add router autocomplete and moderation timeout dedup in `internal/bot` and `internal/moderation`; split and expand `internal/logging` with new `StateCache` snapshots, raw JSON extractors, and domain-grouped gateway handlers; update `internal/setup` commands/autocomplete/summary/panel; and wire the expanded gateway intents in `cmd/bot`.

**Tech Stack:** Go 1.26, `github.com/bwmarrin/discordgo v0.29.0`, SQLite (`modernc.org/sqlite`), standard `testing` package.

**Spec:** `/root/.gemini/antigravity-cli/scratch/teamwork/0b8c0a9b-0f93-44c7-83ed-38744a20568e/.agents/teamwork/SPEC.md`

## Global Constraints

- Only the 6 existing moderation events (`mod_ban`, `mod_unban`, `mod_kick`, `mod_timeout`, `mod_untimeout`, `mod_warn` in `LogCatModeration`) are enabled by default; all other existing and newly added events default to disabled.
- All 7 existing `LogCategory` keys and 35 existing `LogEventType` keys preserve their exact string values and category memberships.
- Discord UI bounds: `<= 25` categories, `<= 25` events per category, `<= 25` autocomplete choices, `<= 100` chars per `CustomID` / `SelectMenuOption` label/value/description, `<= 1024` chars per embed field value, `<= 6000` total embed chars, `<= 2000` bytes valid UTF-8 for plain-text logs and `/settings view` summary.
- Cache-miss silent seeding invariants (`OnGuildCreate`, `OnGuildMembersChunk`, `OnThreadListSync`, and cache-miss paths on update diffs) and bot-self / DM ignore invariants are strictly preserved.
- `OnMessageCreate` always caches guild messages with content/attachments even when `message_create` logging is disabled.
- Every task follows TDD (`RED` test -> verify failure -> `GREEN` minimal implementation -> verify pass) and keeps `go test ./...` green.
- Do NOT run `git commit` or alter staged `.devenv` deletions in the repo index.

## Review Focus

- Legacy SQLite migration: an existing DB whose `guild_log_events` table lacks `channel_id` must migrate idempotently via `store.Migrate` without losing existing `enabled` or `embed_override` rows (verified in Task 1).
- Expired vs active member timeout & bot `/timeout` dedup: a past `CommunicationDisabledUntil` cleared on an unrelated `GUILD_MEMBER_UPDATE` must NOT log `member_timeout`, and bot `/timeout`/`/untimeout` must suppress duplicate gateway `member_timeout` logs (verified in Task 2 & Task 3).
- Uncached/offline presence with empty `ClientStatus{}`: must NOT emit spurious `presence_client_status` or `presence_custom_status` logs (verified in Task 3).
- `discordgo v0.29.0` raw gateway quirks: `MESSAGE_REACTION_REMOVE_EMOJI` (no typed struct) and `STAGE_INSTANCE_CREATE/UPDATE/DELETE` (raw name vs `STAGE_INSTANCE_EVENT_*` in discordgo) must dispatch cleanly via `BindSession` (verified in Task 3).
- High-cardinality `per_event` routing UI/summary bounds: `/settings view` with many per-event channels stays `<= 2000` bytes valid UTF-8, `buildLogPanel` stays within embed/select limits, and `settings` autocomplete returns `<= 25` matching choices (verified in Task 4).

---

### Task 1: Store Event Catalog, Schema Migration & Per-Event Routing (`internal/store`)

**Files:**
- Modify: `internal/store/log_types.go`
- Modify: `internal/store/migrations.go`
- Modify: `internal/store/log_repo.go`
- Test: `internal/store/store_test.go`

**Interfaces:**
- Consumes: SQLite DB from `store.Open`
- Produces:
  - `RoutingModePerEvent RoutingMode = "per_event"`
  - `IsValidRoutingMode(mode RoutingMode) bool`
  - `AllEvents() []LogEventType`
  - 12 `LogCategory` constants and 77 `LogEventType` constants in `internal/store/log_types.go`
  - `EventConfig.ChannelID string`
  - `(*LogRepo).SetEventChannel(ctx context.Context, guildID string, ev LogEventType, channelID string) error`
  - `(LogSettings).ResolveChannelForEvent(ev LogEventType, legacyModlogChannelID string) string`

- [ ] **Step 1: Write the failing tests in `internal/store/store_test.go`**

Update `TestLogTypesRegistryAndDefaults` to expect 12 categories and 77 canonical events (asserting `len(cats) <= 25` and `len(evs) <= 25` per category, and `len(AllEvents()) == 77`), and add tests:
1. `TestLogRepoPerEventRoutingAndPrecedence`:
   - Configure `RoutingModePerEvent`, verify `ResolveChannelForEvent` precedence: `Events[ev].ChannelID` -> `Categories[cat].ChannelID` -> `legacyModlogChannelID` (moderation only) -> `""`.
   - Verify `SetEventChannel` preserves `Enabled` and `EmbedOverride`, and `SetEventChannel(..., "")` clears only `ChannelID`.
   - Verify `SetEventChannel` rejects empty `guildID` and invalid `LogEventType`, and `SetRoutingMode` accepts `RoutingModePerEvent`.
2. `TestMigrateLegacyGuildLogEventsAddsChannelIDColumn`:
   - Create a DB with the old `guild_log_events` schema (without `channel_id`), insert a row `(guild_id='g1', event_type='message_edit', enabled=1, embed_override=0)`, run `Migrate(ctx, db)` twice, verify `channel_id` column exists with default `''`, and verify `LogRepo.Get` loads the preserved `enabled=true`, `embed_override=false`, `channel_id=""`.

```go
func TestLogRepoPerEventRoutingAndPrecedence(t *testing.T) {
	db := setupTestDB(t)
	repo := NewLogRepo(db)
	ctx := context.Background()

	if err := repo.SetRoutingMode(ctx, "g1", RoutingModePerEvent); err != nil {
		t.Fatalf("SetRoutingMode(per_event) failed: %v", err)
	}
	if err := repo.SetCategoryChannel(ctx, "g1", LogCatVoice, "vc-cat-ch"); err != nil {
		t.Fatalf("SetCategoryChannel failed: %v", err)
	}
	if err := repo.SetEventChannel(ctx, "g1", LogEventVoiceJoin, "vj-ev-ch"); err != nil {
		t.Fatalf("SetEventChannel failed: %v", err)
	}
	if err := repo.SetEventEnabled(ctx, "g1", LogEventVoiceJoin, true); err != nil {
		t.Fatalf("SetEventEnabled failed: %v", err)
	}

	s, err := repo.Get(ctx, "g1")
	if err != nil {
		t.Fatalf("Get failed: %v", err)
	}
	if s.RoutingMode != RoutingModePerEvent {
		t.Fatalf("RoutingMode = %q, want %q", s.RoutingMode, RoutingModePerEvent)
	}
	if got := s.ResolveChannelForEvent(LogEventVoiceJoin, "legacy"); got != "vj-ev-ch" {
		t.Fatalf("ResolveChannelForEvent(voice_join) = %q, want vj-ev-ch", got)
	}
	if got := s.ResolveChannelForEvent(LogEventVoiceLeave, "legacy"); got != "vc-cat-ch" {
		t.Fatalf("ResolveChannelForEvent(voice_leave) = %q, want vc-cat-ch", got)
	}
	if got := s.ResolveChannelForEvent(LogEventModBan, "legacy"); got != "legacy" {
		t.Fatalf("ResolveChannelForEvent(mod_ban) = %q, want legacy", got)
	}
	if got := s.ResolveChannelForEvent(LogEventMessageReactionAdd, "legacy"); got != "" {
		t.Fatalf("ResolveChannelForEvent(message_reaction_add) = %q, want empty", got)
	}
	if !s.IsEventEnabled(LogEventVoiceJoin) {
		t.Fatal("expected SetEventChannel not to clear Enabled")
	}

	if err := repo.SetEventChannel(ctx, "g1", LogEventVoiceJoin, ""); err != nil {
		t.Fatalf("SetEventChannel clear failed: %v", err)
	}
	s, _ = repo.Get(ctx, "g1")
	if got := s.ResolveChannelForEvent(LogEventVoiceJoin, "legacy"); got != "vc-cat-ch" {
		t.Fatalf("after clear, ResolveChannelForEvent(voice_join) = %q, want vc-cat-ch", got)
	}
	if err := repo.SetEventChannel(ctx, "g1", "bad_event", "ch"); err == nil {
		t.Fatal("expected error for invalid event type")
	}
}
```

- [ ] **Step 2: Run tests to verify they fail**

Run: `go test -v ./internal/store/...`
Expected: FAIL (compile error: `RoutingModePerEvent`, `SetEventChannel`, `ResolveChannelForEvent`, `AllEvents` undefined).

- [ ] **Step 3: Implement `log_types.go`, `migrations.go`, and `log_repo.go`**

1. In `internal/store/log_types.go`:
   - Add `RoutingModePerEvent RoutingMode = "per_event"` and `IsValidRoutingMode(mode RoutingMode) bool`.
   - Add the 5 new categories (`LogCatReactions = "reactions"`, `LogCatThreads = "threads"`, `LogCatEvents = "events"`, `LogCatAutoMod = "automod"`, `LogCatIntegrations = "integrations"`) and keep labels concise (`LogCatVoice` `"Voice & Stage"`, `LogCatServer` `"Server & Expressions"`, `LogCatIntegrations` `"Webhooks & Integrations"`).
   - Add all 42 new `LogEventType` constants matching `SPEC.md` §3 into `categoryRegistry` and `eventRegistry`, with `defaultEnabled: true` ONLY on `LogCatModeration`.
   - Add `AllEvents() []LogEventType` returning all events in `AllCategories()` order.
2. In `internal/store/migrations.go`:
   - Add `channel_id TEXT NOT NULL DEFAULT ''` to `guild_log_events` in `schemaStatements`.
   - In `Migrate`, call `ensureColumn(ctx, db, "guild_log_events", "channel_id", "TEXT NOT NULL DEFAULT ''")`.
3. In `internal/store/log_repo.go`:
   - Add `ChannelID string` to `EventConfig`.
   - Update `Get` to parse `RoutingModePerEvent` and scan `channel_id` from `guild_log_events`.
   - Update `SetRoutingMode` to validate with `IsValidRoutingMode(mode)`.
   - Add `SetEventChannel(ctx context.Context, guildID string, ev LogEventType, channelID string) error`.
   - Update `ResolveChannel` so `RoutingModePerEvent` resolves category fallback cleanly, and add `ResolveChannelForEvent(ev LogEventType, legacyModlogChannelID string) string`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `go test -v ./internal/store/...`
Expected: PASS (all existing and new store tests green).

- [ ] **Step 5: Commit**

```bash
git add internal/store/log_types.go internal/store/migrations.go internal/store/log_repo.go internal/store/store_test.go
git commit -m "feat(store): expand log event catalog and add per-event channel routing"
```

---

### Task 2: Router Autocomplete & Moderation Timeout Dedup (`internal/bot`, `internal/moderation`)

**Files:**
- Modify: `internal/bot/router.go`
- Test: `internal/bot/router_test.go`
- Modify: `internal/moderation/service.go`
- Test: `internal/moderation/moderation_test.go`

**Interfaces:**
- Consumes: `bot.ModAuditLogger` (`MarkModAction`, `ClearModAction`)
- Produces:
  - `type AutocompleteHandler func(ctx context.Context, client DiscordClient, i *discordgo.InteractionCreate)`
  - `(*Router).RegisterAutocomplete(commandName string, h AutocompleteHandler)`
  - `moderation.Service.Timeout` / `Untimeout` marking `"timeout"` / `"untimeout"` via `s.audit.MarkModAction` & `ClearModAction`

- [ ] **Step 1: Write the failing tests**

In `internal/bot/router_test.go`:
- Add `TestRouterDispatchesAutocomplete`: register an autocomplete handler for `"settings"`, dispatch `discordgo.InteractionApplicationCommandAutocomplete` for `"settings"` (assert invoked) and for `"unknown"` (assert no panic).

In `internal/moderation/moderation_test.go`:
- Add `TestTimeoutAndUntimeoutMarkAndClearModAction`:
  - Call `svc.Timeout(...)` -> assert `audit.marked` contains `"guild-1:target-1:timeout"`.
  - Call `svc.Untimeout(...)` -> assert `audit.marked` contains `"guild-1:target-1:untimeout"`.
  - Set `client.timeoutErr = errors.New("api error")`, call `svc.Timeout(...)` and `svc.Untimeout(...)` -> assert `audit.cleared` contains both `"guild-1:target-1:timeout"` and `"guild-1:target-1:untimeout"`.

- [ ] **Step 2: Run tests to verify they fail**

Run: `go test -v ./internal/bot/... ./internal/moderation/...`
Expected: FAIL (`RegisterAutocomplete` undefined; `audit.marked` missing timeout/untimeout).

- [ ] **Step 3: Implement `RegisterAutocomplete` in `internal/bot/router.go` and timeout dedup in `internal/moderation/service.go`**

1. In `internal/bot/router.go`:
   - Add `AutocompleteHandler` type and `autocompletes map[string]AutocompleteHandler` field initialized in `NewRouter`.
   - Implement `RegisterAutocomplete(commandName string, h AutocompleteHandler)`.
   - Add `case discordgo.InteractionApplicationCommandAutocomplete:` in `HandleInteraction`.
2. In `internal/moderation/service.go`:
   - In `Timeout`: call `s.audit.MarkModAction(guildID, targetID, "timeout")` before `client.GuildMemberTimeout` and `s.audit.ClearModAction(guildID, targetID, "timeout")` if `GuildMemberTimeout` returns an error.
   - In `Untimeout`: call `s.audit.MarkModAction(guildID, targetID, "untimeout")` before `client.GuildMemberTimeout` and `s.audit.ClearModAction(guildID, targetID, "untimeout")` if `GuildMemberTimeout` returns an error.

- [ ] **Step 4: Run tests to verify they pass**

Run: `go test -v ./internal/bot/... ./internal/moderation/...`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add internal/bot/router.go internal/bot/router_test.go internal/moderation/service.go internal/moderation/moderation_test.go
git commit -m "feat(bot,moderation): add router autocomplete support and timeout dedup markers"
```

---

### Task 3: Logging StateCache, Raw Extractors, Handlers & Routing (`internal/logging`)

**Files:**
- Modify: `internal/logging/cache.go`
- Modify: `internal/logging/types.go`
- Modify: `internal/logging/service.go`
- Create: `internal/logging/handlers_messages.go`
- Create: `internal/logging/handlers_members.go`
- Create: `internal/logging/handlers_server.go`
- Modify: `internal/logging/logging_test.go`

**Interfaces:**
- Consumes:
  - `store.LogEvent*` constants, `store.LogSettings.ResolveChannelForEvent` from Task 1
  - `bot.DiscordClient`, `bot.ModAuditEntry`
- Produces:
  - `ExtractReactionRemoveEmoji(rawData json.RawMessage) (ReactionRemoveEmojiEvent, bool)`
  - `StickerSnapshot`, `StageSnapshot`, `ScheduledEventSnapshot`, `AutoModRuleSnapshot` and `StateCache` CRUD methods
  - Updated `Service.dispatch` using `ResolveChannelForEvent`
  - Updated `BindSession` wiring all typed and raw gateway handlers
  - `On*` methods for all 77 events + `OnThreadListSync` silent seeding

- [ ] **Step 1: Write the failing tests in `internal/logging/logging_test.go`**

Update existing tests in `internal/logging/logging_test.go` so enabling all categories does not emit unexpected `message_create` embeds during message-edit/delete/bulk/regression setup:
- In `TestMessageEventsGuardsAndFIFOCacheEviction` (`logging_test.go:367,402-422,482-538`) and `TestRegressionUncachedOfflinePresenceAndPartialCachedMessageUpdate` (`logging_test.go:969,1002-1022`), explicitly disable `store.LogEventMessageCreate` after `enableAllCategories(...)` (or reset `env.client` after seeding), keeping existing edit/delete/bulk/regression assertions intact while `TestNewMessageReactionPollPinAndInteractionEvents` tests `message_create`.

Add tests (without breaking any existing tests):
1. `TestPerEventChannelRoutingDispatch`: configure `RoutingModePerEvent`, category channel on `voice`, event channel on `voice_join`, verify `voice_join` routes to its dedicated channel, `voice_leave` falls back to `voice` category channel, `message_reaction_add` produces 0 sends (no fallback), and `mod_warn` falls back to legacy `ModlogChannelID`.
2. `TestNewMessageReactionPollPinAndInteractionEvents`:
   - Verify `OnMessageCreate` caches messages even when `message_create` is disabled, logs `message_create` when enabled, and ignores bot's own messages.
   - Verify `OnMessageReactionAdd`, `OnMessageReactionRemove` (both ignoring bot self), `OnMessageReactionRemoveAll`, `OnMessageReactionRemoveEmoji` (via `ExtractReactionRemoveEmoji` raw JSON), `OnMessagePollVoteAdd`, `OnMessagePollVoteRemove` (ignoring bot self), `OnChannelPinsUpdate`, and `OnInteractionCreate` (slash command logging; ignoring non-command interactions such as component/autocomplete without panicking, plus DM and bot self).
3. `TestNewMemberPresenceVoiceAndStageEvents`:
   - Verify `member_boost`, `member_pending` (`true -> false`), and `member_timeout`:
     - Active timeout logged on external `OnGuildMemberUpdate`.
     - Bot `MarkModAction(..., "timeout")` and `MarkModAction(..., "untimeout")` suppress duplicate `member_timeout` logs.
     - Past expired `TimeoutUntil` cleared on unrelated nick update emits `member_nickname` ONLY (0 `member_timeout` logs).
   - Verify `presence_custom_status` and `presence_client_status`; verify uncached `StatusOffline` with empty `ClientStatus{}` emits 0 `presence_client_status`/`presence_custom_status` logs; and verify partial `PresenceUpdate` (`Status == ""` and empty `ClientStatus{}`) preserves prior `ClientStatus` without emitting a spurious `-> offline` diff.
   - Verify `voice_stream`, `voice_video`, `voice_suppress`, and `stage_create`/`stage_update`/`stage_delete` (including `OnStageInstanceUpdate` cache-miss silent seeding and `OnGuildCreate` stage instance seeding).
4. `TestThreadsStickersScheduledEventsAutoModIntegrationsAndAuditLog`:
   - Verify `OnThreadListSync` silent seeding; `thread_create`, `thread_update` (cache-miss silent + diff on hit), `thread_delete` (using cached name), `thread_members_update`, `thread_member_update`.
   - Verify `sticker_update` (`OnGuildCreate` silent seed + `OnGuildStickersUpdate` miss seed & add/remove/rename diff).
   - Verify `scheduled_event_create/update/delete/user_add/user_remove` (`update` silent seed on miss).
   - Verify `automod_rule_create/update/delete` (`update` silent seed on miss) and `automod_action`.
   - Verify `webhook_update`, `guild_integrations_update`, `integration_create/update/delete`, `audit_log_entry`, `command_permissions_update`.
5. `TestBindSessionDispatchesRawReactionRemoveEmojiAndStageEvents`:
   - Construct a `discordgo.Session{SyncEvents: true}`, call `BindSession`, invoke handlers via `session.AddHandler` / `*discordgo.Event` for `MESSAGE_REACTION_REMOVE_EMOJI` and `STAGE_INSTANCE_CREATE`, and assert logs are emitted cleanly.

- [ ] **Step 2: Run tests to verify they fail**

Run: `go test -v ./internal/logging/...`
Expected: FAIL (missing `OnMessageReactionAdd`, `OnThreadCreate`, `ExtractReactionRemoveEmoji`, etc.).

- [ ] **Step 3: Implement `cache.go`, `types.go`, `service.go`, `handlers_messages.go`, `handlers_members.go`, `handlers_server.go`**

1. `internal/logging/cache.go`:
   - Expand `MemberSnapshot`, `PresenceSnapshot`, `VoiceSnapshot`, `ChannelSnapshot` (with `cloneChannelSnapshot` cloning `AppliedTags`).
   - Add `StickerSnapshot`, `StageSnapshot`, `ScheduledEventSnapshot`, `AutoModRuleSnapshot` and their mutex-protected maps & `Set`/`Get`/`Pop` methods on `StateCache`.
2. `internal/logging/types.go`:
   - Add `ReactionRemoveEmojiEvent` struct and `ExtractReactionRemoveEmoji(rawData json.RawMessage) (ReactionRemoveEmojiEvent, bool)`.
3. `internal/logging/service.go`:
   - Update `dispatch` to call `logSettings.ResolveChannelForEvent(entry.EventType, guildSettings.ModlogChannelID)`.
   - Update `OnGuildCreate` to silently seed `g.Stickers` and `g.StageInstances`.
   - Add `OnThreadListSync` to silently seed `t.Threads`.
   - Expand `BindSession` with typed handlers for all new `discordgo` event structs plus `*discordgo.Event` raw handling for `MESSAGE_REACTION_REMOVE_EMOJI`, `STAGE_INSTANCE_CREATE`, `STAGE_INSTANCE_UPDATE`, `STAGE_INSTANCE_DELETE` (for live `STAGE_INSTANCE_*` events, `discordgo v0.29.0` leaves `e.Struct == nil` with `e.RawData` populated, so unmarshal `e.RawData` into `*discordgo.StageInstance` — using `e.Struct` only if non-nil — and pass `*discordgo.StageInstanceEventCreate/Update/Delete` to `OnStageInstanceCreate/Update/Delete`, while keeping typed handlers as well).
   - Move domain handlers out of `service.go` into `handlers_messages.go`, `handlers_members.go`, and `handlers_server.go` (all `package logging`), keeping shared formatting/snapshot helpers accessible within `package logging`.
4. `internal/logging/handlers_messages.go`:
   - Implement `OnMessageCreate` (always cache content/attachments; log `message_create` for non-bot authors), `OnMessageUpdate`, `OnMessageDelete`, `OnMessageDeleteBulk`, `OnMessageReactionAdd`, `OnMessageReactionRemove`, `OnMessageReactionRemoveAll`, `OnMessageReactionRemoveEmoji`, `OnMessagePollVoteAdd`, `OnMessagePollVoteRemove`, `OnChannelPinsUpdate`, `OnInteractionCreate` (return immediately unless `i != nil && i.Interaction != nil && i.Type == discordgo.InteractionApplicationCommand` before calling `i.ApplicationCommandData()`, and ignore `GuildID == ""` and bot self).
5. `internal/logging/handlers_members.go`:
   - Implement `OnGuildMemberAdd`, `OnGuildMemberRemove`, `OnGuildMemberUpdate` (including `member_boost`, `member_timeout` with `activeTimeout` & `ConsumeModAction("timeout"/"untimeout")` dedup, `member_pending`), `OnUserUpdate`, `OnPresenceUpdate`, `OnPresenceUpdateWithProfile` (including `presence_custom_status` & `presence_client_status`; in `snapshotFromPresence`, preserve `prev.ClientStatusKey` and `prev.ClientStatusDisplay` when `p.Status == ""` and `p.ClientStatus == (discordgo.ClientStatus{})`), `OnTypingStart`, `OnVoiceStateUpdate` (including `voice_stream`, `voice_video`, `voice_suppress`), `OnStageInstanceCreate`, `OnStageInstanceUpdate`, `OnStageInstanceDelete`.
6. `internal/logging/handlers_server.go`:
   - Implement `OnGuildUpdate`, `OnChannelCreate`, `OnChannelUpdate`, `OnChannelDelete`, `OnThreadCreate`, `OnThreadUpdate`, `OnThreadDelete`, `OnThreadMembersUpdate`, `OnThreadMemberUpdate`, `OnGuildRoleCreate`, `OnGuildRoleUpdate`, `OnGuildRoleDelete`, `OnInviteCreate`, `OnInviteDelete`, `OnGuildEmojisUpdate`, `OnGuildStickersUpdate`, `OnGuildScheduledEventCreate`, `OnGuildScheduledEventUpdate`, `OnGuildScheduledEventDelete`, `OnGuildScheduledEventUserAdd`, `OnGuildScheduledEventUserRemove`, `OnAutoModRuleCreate`, `OnAutoModRuleUpdate`, `OnAutoModRuleDelete`, `OnAutoModActionExecution`, `OnWebhooksUpdate`, `OnGuildIntegrationsUpdate`, `OnIntegrationCreate`, `OnIntegrationUpdate`, `OnIntegrationDelete`, `OnGuildAuditLogEntryCreate`, `OnApplicationCommandPermissionsUpdate`.

- [ ] **Step 4: Run tests to verify they pass**

Run: `go test -race -v ./internal/logging/...`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add internal/logging/
git commit -m "feat(logging): implement comprehensive Discord event handlers, caching, and per-event dispatch"
```

---

### Task 4: Settings Commands, Autocomplete, Summary & Interactive Panel (`internal/setup`)

**Files:**
- Modify: `internal/setup/commands.go`
- Modify: `internal/setup/service.go`
- Modify: `internal/setup/log_panel.go`
- Modify: `internal/setup/setup_test.go`

**Interfaces:**
- Consumes:
  - `store.RoutingModePerEvent`, `store.AllCategories`, `store.AllEvents`, `store.LogRepo.SetEventChannel`, `store.LogSettings.ResolveChannelForEvent` from Task 1
  - `bot.Router.RegisterAutocomplete` from Task 2
- Produces:
  - `(*Service).HandleSettingsAutocomplete(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate)`
  - Updated `/settings log_channel` with `mode: per_event` and `event` option (`Autocomplete: true`)
  - Updated `settings_log:` interactive panel supporting 3-way routing mode cycle and per-event channel assignment/clear

- [ ] **Step 1: Write the failing tests in `internal/setup/setup_test.go`**

Update `TestSettingsLogsInteractivePanelAndComponentActions` in `internal/setup/setup_test.go`:
- Line 672: category count assertion from `7` to `len(store.AllCategories())` (12).
- Line 698: `LogCatMessages` option count assertion from `len(evMenu2.Options) != 3` to `len(evMenu2.Options) != len(store.EventsForCategory(store.LogCatMessages))` (7).

And add tests:
1. `TestSettingsLogChannelPerEventAndMismatch`:
   - Set event channel via `/settings log_channel event:voice_join channel:ch-vj` -> auto-switches to `per_event`, saves `Events[LogEventVoiceJoin].ChannelID == "ch-vj"`.
   - Clear event channel via `/settings log_channel event:voice_join` -> clears `ChannelID`.
   - Set mode explicitly to `per_event` and test validation errors (invalid `mode`, invalid `event`, mismatched `category` + `event`).
2. `TestSettingsEventAutocomplete`:
   - Dispatch `InteractionApplicationCommandAutocomplete` for `log_channel` with focused `event` query `"voice"` (and with `category: "voice"` filter) -> verify response is `InteractionApplicationCommandAutocompleteResult` with `<= 25` matching choices including `voice_join`, `voice_stream`, etc.
3. `TestSettingsViewPerEventSummaryBoundedUTF8`:
   - Configure `RoutingModePerEvent` with 30+ event channels and multi-byte guild settings -> verify `/settings view` contains `per_event` summary and stays `<= 2000` bytes valid UTF-8.
4. `TestSettingsLogsPanelPerEventModeAndBounds`:
   - Cycle `settings_log:mode` from `single` -> `per_category` -> `per_event` -> `single`.
   - In `per_event` mode, test `settings_log:ch` sets `Events[ev].ChannelID` and `settings_log:clear_ch` clears `Events[ev].ChannelID`.
   - For all 12 categories in `per_category` / `per_event` modes with channel assignments, assert `buildLogPanel` / `HandleLogComponent` keeps `SelectMenu` options `<= 25`, option strings `<= 100` chars, embed fields `<= 1024` chars, and embed total `<= 6000` chars.

- [ ] **Step 2: Run tests to verify they fail**

Run: `go test -v ./internal/setup/...`
Expected: FAIL (panel category count mismatch, `per_event` mode rejected, autocomplete handler missing).

- [ ] **Step 3: Implement `commands.go`, `service.go`, and `log_panel.go`**

1. `internal/setup/commands.go`:
   - Add `Autocomplete: true` to `event` option on `log_toggle` and `log_format`.
   - On `log_channel`: add `{Name: "Per-event channels", Value: string(store.RoutingModePerEvent)}` to `mode` choices, add `event` string option (`Autocomplete: true`).
   - Register `r.RegisterAutocomplete("settings", svc.HandleSettingsAutocomplete)`.
2. `internal/setup/service.go`:
   - Implement `HandleSettingsAutocomplete`: inspect focused option in active subcommand (`log_toggle`, `log_channel`, `log_format`); if `event` is focused, filter `EventsForCategory(cat)` (when valid `category` is present) or `AllEvents()` by substring match against key and `EventLabel`, cap at 25 choices, and respond with `InteractionResponseApplicationCommandAutocompleteResult`.
   - Update `logChannel` to validate `mode`, `category`, `event`, and category/event ownership mismatch **before** calling `SetRoutingMode` or any repository mutation, and handle `RoutingModePerEvent` and `event` option (`SetEventChannel` + auto-switch to `per_event` when `mode == ""` and `channel != ""`).
   - Update `formatLoggingSummary` to render `RoutingModePerEvent` (`• Routing Mode: Per-Event (\`per_event\`)`, configured event channel count & sample, and category fallbacks).
3. `internal/setup/log_panel.go`:
   - Update `case "mode":` to cycle `single` -> `per_category` -> `per_event` -> `single`.
   - Update `case "ch":` and `case "clear_ch":` to dispatch `SetEventChannel` when `RoutingModePerEvent`.
   - Update `buildLogPanel` to use `settings.ResolveChannelForEvent(ev, guildCfg.ModlogChannelID)`, show `"Per-Event"` button label, show per-event channel placeholder/status, and ensure `statusLines` and `SelectMenuOption` strings stay safely within Discord's 1024 / 100 char limits.

- [ ] **Step 4: Run tests to verify they pass**

Run: `go test -v ./internal/setup/...`
Expected: PASS

- [ ] **Step 5: Commit**

```bash
git add internal/setup/commands.go internal/setup/service.go internal/setup/log_panel.go internal/setup/setup_test.go
git commit -m "feat(setup): support per-event routing, event autocomplete, and panel controls"
```

---

### Task 5: Gateway Intents & End-to-End Verification (`cmd/bot`)

**Files:**
- Modify: `cmd/bot/main.go`
- Modify: `cmd/bot/main_test.go`

**Interfaces:**
- Consumes: `logging.BindSession`, `setup.RegisterWithLogs`, `store.Migrate`
- Produces: Expanded `requiredGatewayIntents` in `cmd/bot/main.go`

- [ ] **Step 1: Write the failing tests in `cmd/bot/main_test.go`**

1. Expand `TestBuildAppConfiguresSessionIntentsAndSyncEvents` to also assert the newly required intents: `IntentGuildIntegrations`, `IntentGuildWebhooks`, `IntentGuildMessageReactions`, `IntentGuildScheduledEvents`, `IntentAutoModerationConfiguration`, `IntentAutoModerationExecution`, `IntentGuildMessagePolls`.
2. Add `TestEndToEndDefaultDisabledNewEventsAndPerEventRouting`:
   - Build app with `buildApp`.
   - Configure `/settings log_channel` with `mode: per_event`, `event: member_join`, `channel: ch-joins` and `event: message_reaction_add`, `channel: ch-reacts`.
   - Without enabling `member_join`, fire `app.logSvc.OnGuildMemberAdd(...)` -> assert 0 embeds sent (new events disabled by default!).
   - Enable `member_join` via `/settings log_toggle enabled:true event:member_join` and fire `OnGuildMemberAdd` -> assert 1 embed sent to `"ch-joins"`.
   - Enable `message_reaction_add` via `/settings log_toggle` and fire `OnMessageReactionAdd` -> assert 1 embed sent to `"ch-reacts"`.
   - Verify `/ban` still works and falls back to `ModlogChannelID` (legacy) when moderation has no per-event/per-category channel, or routes to its dedicated channel if configured.

- [ ] **Step 2: Run tests to verify they fail**

Run: `go test -v ./cmd/bot/...`
Expected: FAIL (missing new gateway intents in `requiredGatewayIntents`).

- [ ] **Step 3: Update `requiredGatewayIntents` in `cmd/bot/main.go`**

Add `discordgo.IntentGuildIntegrations`, `discordgo.IntentGuildWebhooks`, `discordgo.IntentGuildMessageReactions`, `discordgo.IntentGuildScheduledEvents`, `discordgo.IntentAutoModerationConfiguration`, `discordgo.IntentAutoModerationExecution`, `discordgo.IntentGuildMessagePolls` to `requiredGatewayIntents` while preserving all existing intents.

- [ ] **Step 4: Run full build and test suite**

Run: `go build ./... && go test -race ./...`
Expected: PASS across all packages (`cmd/bot`, `internal/bot`, `internal/config`, `internal/logging`, `internal/moderation`, `internal/onboarding`, `internal/rules`, `internal/setup`, `internal/store`).

- [ ] **Step 5: Commit**

```bash
git add cmd/bot/main.go cmd/bot/main_test.go
git commit -m "feat(bot): enable required gateway intents and verify end-to-end event routing"
```

---

## Self-Review

1. **Spec coverage:**
   - Catalog (12 categories, 77 events, only 6 moderation events enabled by default): Task 1 (`internal/store/log_types.go`, `log_repo.go`).
   - SQLite schema migration (`guild_log_events.channel_id` + `ensureColumn`): Task 1 (`internal/store/migrations.go`).
   - Per-event routing (`RoutingModePerEvent`, `SetEventChannel`, `ResolveChannelForEvent`): Task 1 + Task 3 + Task 4.
   - Router autocomplete + timeout dedup: Task 2 (`internal/bot/router.go`, `internal/moderation/service.go`).
   - All gateway event handlers, raw extractors, cache snapshots, silent seeding, bot-self ignore: Task 3 (`internal/logging/*`).
   - `/settings` commands, autocomplete, summary, interactive panel: Task 4 (`internal/setup/*`).
   - Gateway intents & end-to-end wiring: Task 5 (`cmd/bot/*`).
2. **Step scan:** Every step specifies exact file paths, exact symbol names/signatures, exact verification commands, and unambiguous assertions.
3. **Type consistency:** `RoutingModePerEvent`, `IsValidRoutingMode`, `AllEvents`, `SetEventChannel`, `ResolveChannelForEvent`, `RegisterAutocomplete`, `HandleSettingsAutocomplete`, `ExtractReactionRemoveEmoji`, `OnThreadListSync`, `OnStageInstanceCreate/Update/Delete` match identically across `SPEC.md` and Tasks 1–5.
4. **Review Focus coverage:** All 5 edge cases in Review Focus are explicitly mapped to tests in Tasks 1, 2, 3, and 4.
5. **Proportion:** Concise task steps with signatures and assertions rather than full implementation transcripts.
