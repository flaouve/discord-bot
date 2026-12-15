package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
	"strings"
	"sync"
)

// CategoryConfig stores per-category logging overrides and channel routing.
type CategoryConfig struct {
	Enabled       *bool
	ChannelID     string
	EmbedOverride *bool
}

// EventConfig stores per-event logging overrides and channel routing.
type EventConfig struct {
	Enabled       *bool
	ChannelID     string
	EmbedOverride *bool
}

// LogSettings is a resolved snapshot of a guild's event logging configuration.
type LogSettings struct {
	GuildID         string
	RoutingMode     RoutingMode // "single" | "per_category" | "per_event"
	SingleChannelID string
	GlobalEmbed     bool // default true
	Categories      map[LogCategory]CategoryConfig
	Events          map[LogEventType]EventConfig
}

// IsEventEnabled resolves whether eventType is enabled using precedence:
// event override -> category override -> category default (true only for moderation).
func (s LogSettings) IsEventEnabled(eventType LogEventType) bool {
	cat, ok := CategoryForEvent(eventType)
	if !ok {
		return false
	}
	if ev, ok := s.Events[eventType]; ok && ev.Enabled != nil {
		return *ev.Enabled
	}
	if c, ok := s.Categories[cat]; ok && c.Enabled != nil {
		return *c.Enabled
	}
	return DefaultCategoryEnabled(cat)
}

// UseEmbed resolves whether eventType should be rendered as an embed using precedence:
// event embed override -> category embed override -> global embed setting.
func (s LogSettings) UseEmbed(eventType LogEventType) bool {
	if ev, ok := s.Events[eventType]; ok && ev.EmbedOverride != nil {
		return *ev.EmbedOverride
	}
	if cat, ok := CategoryForEvent(eventType); ok {
		if c, ok := s.Categories[cat]; ok && c.EmbedOverride != nil {
			return *c.EmbedOverride
		}
	}
	return s.GlobalEmbed
}

// ResolveChannel returns the target Discord channel ID for cat given the routing mode
// and optional legacyModlogChannelID fallback for moderation logs.
func (s LogSettings) ResolveChannel(cat LogCategory, legacyModlogChannelID string) string {
	if s.RoutingMode == RoutingModePerCategory || s.RoutingMode == RoutingModePerEvent {
		if c, ok := s.Categories[cat]; ok && c.ChannelID != "" {
			return c.ChannelID
		}
		if cat == LogCatModeration {
			return legacyModlogChannelID
		}
		return ""
	}

	if s.SingleChannelID != "" {
		return s.SingleChannelID
	}
	if cat == LogCatModeration {
		return legacyModlogChannelID
	}
	return ""
}

// ResolveChannelForEvent returns the target Discord channel ID for ev given the routing mode
// and optional legacyModlogChannelID fallback for moderation logs.
func (s LogSettings) ResolveChannelForEvent(ev LogEventType, legacyModlogChannelID string) string {
	cat, ok := CategoryForEvent(ev)
	if !ok {
		return ""
	}
	if s.RoutingMode == RoutingModePerEvent {
		if e, ok := s.Events[ev]; ok && e.ChannelID != "" {
			return e.ChannelID
		}
		if c, ok := s.Categories[cat]; ok && c.ChannelID != "" {
			return c.ChannelID
		}
		if cat == LogCatModeration {
			return legacyModlogChannelID
		}
		return ""
	}
	return s.ResolveChannel(cat, legacyModlogChannelID)
}

// LogRepo persists and retrieves guild logging configuration in SQLite with a coherent read cache.
type LogRepo struct {
	db    *sql.DB
	mu    sync.RWMutex
	cache map[string]LogSettings
}

// NewLogRepo creates a LogRepo backed by the given SQLite database.
func NewLogRepo(db *sql.DB) *LogRepo {
	return &LogRepo{
		db:    db,
		cache: make(map[string]LogSettings),
	}
}

func (r *LogRepo) invalidate(guildID string) {
	if r == nil || guildID == "" {
		return
	}
	r.mu.Lock()
	if r.cache != nil {
		delete(r.cache, guildID)
	}
	r.mu.Unlock()
}

func cloneLogSettings(s LogSettings) LogSettings {
	cats := make(map[LogCategory]CategoryConfig, len(s.Categories))
	for k, v := range s.Categories {
		cats[k] = v
	}
	evs := make(map[LogEventType]EventConfig, len(s.Events))
	for k, v := range s.Events {
		evs[k] = v
	}
	s.Categories = cats
	s.Events = evs
	return s
}

// Get returns the LogSettings for guildID, populating defaults when rows do not exist yet.
func (r *LogRepo) Get(ctx context.Context, guildID string) (LogSettings, error) {
	if r == nil || r.db == nil {
		return LogSettings{}, errors.New("log repo get: db is nil")
	}
	if guildID == "" {
		return LogSettings{}, errors.New("log repo get: guild_id is required")
	}

	r.mu.RLock()
	if r.cache != nil {
		if cached, ok := r.cache[guildID]; ok {
			r.mu.RUnlock()
			return cloneLogSettings(cached), nil
		}
	}
	r.mu.RUnlock()

	settings := LogSettings{
		GuildID:     guildID,
		RoutingMode: RoutingModeSingle,
		GlobalEmbed: true,
		Categories:  make(map[LogCategory]CategoryConfig),
		Events:      make(map[LogEventType]EventConfig),
	}

	const cfgQuery = `
		SELECT routing_mode, single_channel_id, global_embed
		FROM guild_log_config
		WHERE guild_id = ?
	`
	var (
		mode        string
		singleChID  string
		globalEmbed int
	)
	err := r.db.QueryRowContext(ctx, cfgQuery, guildID).Scan(&mode, &singleChID, &globalEmbed)
	if err != nil && !errors.Is(err, sql.ErrNoRows) {
		return LogSettings{}, fmt.Errorf("log repo get config: %w", err)
	}
	if err == nil {
		parsedMode := RoutingMode(mode)
		if IsValidRoutingMode(parsedMode) {
			settings.RoutingMode = parsedMode
		} else {
			settings.RoutingMode = RoutingModeSingle
		}
		settings.SingleChannelID = singleChID
		settings.GlobalEmbed = globalEmbed != 0
	}

	const catQuery = `
		SELECT category, enabled, channel_id, embed_override
		FROM guild_log_categories
		WHERE guild_id = ?
	`
	catRows, err := r.db.QueryContext(ctx, catQuery, guildID)
	if err != nil {
		return LogSettings{}, fmt.Errorf("log repo get categories: %w", err)
	}
	defer catRows.Close()

	for catRows.Next() {
		var (
			catName       string
			enabled       sql.NullInt64
			channelID     string
			embedOverride sql.NullInt64
		)
		if err := catRows.Scan(&catName, &enabled, &channelID, &embedOverride); err != nil {
			return LogSettings{}, fmt.Errorf("log repo get categories scan: %w", err)
		}
		settings.Categories[LogCategory(catName)] = CategoryConfig{
			Enabled:       nullIntToBoolPtr(enabled),
			ChannelID:     channelID,
			EmbedOverride: nullIntToBoolPtr(embedOverride),
		}
	}
	if err := catRows.Err(); err != nil {
		return LogSettings{}, fmt.Errorf("log repo get categories rows: %w", err)
	}

	const evQuery = `
		SELECT event_type, enabled, channel_id, embed_override
		FROM guild_log_events
		WHERE guild_id = ?
	`
	evRows, err := r.db.QueryContext(ctx, evQuery, guildID)
	if err != nil {
		return LogSettings{}, fmt.Errorf("log repo get events: %w", err)
	}
	defer evRows.Close()

	for evRows.Next() {
		var (
			evName        string
			enabled       sql.NullInt64
			channelID     string
			embedOverride sql.NullInt64
		)
		if err := evRows.Scan(&evName, &enabled, &channelID, &embedOverride); err != nil {
			return LogSettings{}, fmt.Errorf("log repo get events scan: %w", err)
		}
		settings.Events[LogEventType(evName)] = EventConfig{
			Enabled:       nullIntToBoolPtr(enabled),
			ChannelID:     channelID,
			EmbedOverride: nullIntToBoolPtr(embedOverride),
		}
	}
	if err := evRows.Err(); err != nil {
		return LogSettings{}, fmt.Errorf("log repo get events rows: %w", err)
	}

	r.mu.Lock()
	if r.cache == nil {
		r.cache = make(map[string]LogSettings)
	}
	r.cache[guildID] = cloneLogSettings(settings)
	r.mu.Unlock()

	return settings, nil
}

// SetCategoryEnabled sets the enabled override for cat and clears per-event enabled overrides
// (setting enabled = NULL) for all events belonging to cat.
func (r *LogRepo) SetCategoryEnabled(ctx context.Context, guildID string, cat LogCategory, enabled bool) error {
	if r == nil || r.db == nil {
		return errors.New("log repo set category enabled: db is nil")
	}
	if guildID == "" {
		return errors.New("log repo set category enabled: guild_id is required")
	}
	if !IsValidCategory(cat) {
		return fmt.Errorf("log repo set category enabled: unknown category %q", cat)
	}

	tx, err := r.db.BeginTx(ctx, nil)
	if err != nil {
		return fmt.Errorf("log repo set category enabled begin tx: %w", err)
	}
	defer func() {
		_ = tx.Rollback()
	}()

	const upsertCat = `
		INSERT INTO guild_log_categories (guild_id, category, enabled)
		VALUES (?, ?, ?)
		ON CONFLICT(guild_id, category) DO UPDATE SET
			enabled = excluded.enabled
	`
	if _, err := tx.ExecContext(ctx, upsertCat, guildID, string(cat), boolToInt(enabled)); err != nil {
		return fmt.Errorf("log repo set category enabled upsert: %w", err)
	}

	events := EventsForCategory(cat)
	if len(events) > 0 {
		placeholders := make([]string, len(events))
		args := make([]any, 0, 1+len(events))
		args = append(args, guildID)
		for i, ev := range events {
			placeholders[i] = "?"
			args = append(args, string(ev))
		}
		clearQuery := fmt.Sprintf(
			`UPDATE guild_log_events SET enabled = NULL WHERE guild_id = ? AND event_type IN (%s)`,
			strings.Join(placeholders, ", "),
		)
		if _, err := tx.ExecContext(ctx, clearQuery, args...); err != nil {
			return fmt.Errorf("log repo set category enabled clear events: %w", err)
		}
	}

	if err := tx.Commit(); err != nil {
		return fmt.Errorf("log repo set category enabled commit: %w", err)
	}
	r.invalidate(guildID)
	return nil
}

// SetEventEnabled sets the explicit enabled override for a single event type.
func (r *LogRepo) SetEventEnabled(ctx context.Context, guildID string, ev LogEventType, enabled bool) error {
	if r == nil || r.db == nil {
		return errors.New("log repo set event enabled: db is nil")
	}
	if guildID == "" {
		return errors.New("log repo set event enabled: guild_id is required")
	}
	if !IsValidEventType(ev) {
		return fmt.Errorf("log repo set event enabled: unknown event type %q", ev)
	}

	const query = `
		INSERT INTO guild_log_events (guild_id, event_type, enabled)
		VALUES (?, ?, ?)
		ON CONFLICT(guild_id, event_type) DO UPDATE SET
			enabled = excluded.enabled
	`
	if _, err := r.db.ExecContext(ctx, query, guildID, string(ev), boolToInt(enabled)); err != nil {
		return fmt.Errorf("log repo set event enabled: %w", err)
	}
	r.invalidate(guildID)
	return nil
}

// SetRoutingMode updates the guild's channel routing mode ("single", "per_category", or "per_event").
func (r *LogRepo) SetRoutingMode(ctx context.Context, guildID string, mode RoutingMode) error {
	if r == nil || r.db == nil {
		return errors.New("log repo set routing mode: db is nil")
	}
	if guildID == "" {
		return errors.New("log repo set routing mode: guild_id is required")
	}
	if !IsValidRoutingMode(mode) {
		return fmt.Errorf("log repo set routing mode: invalid routing mode %q", mode)
	}

	const query = `
		INSERT INTO guild_log_config (guild_id, routing_mode)
		VALUES (?, ?)
		ON CONFLICT(guild_id) DO UPDATE SET
			routing_mode = excluded.routing_mode
	`
	if _, err := r.db.ExecContext(ctx, query, guildID, string(mode)); err != nil {
		return fmt.Errorf("log repo set routing mode: %w", err)
	}
	r.invalidate(guildID)
	return nil
}

// SetSingleChannel updates the guild's single destination log channel ID (empty string clears it).
func (r *LogRepo) SetSingleChannel(ctx context.Context, guildID, channelID string) error {
	if r == nil || r.db == nil {
		return errors.New("log repo set single channel: db is nil")
	}
	if guildID == "" {
		return errors.New("log repo set single channel: guild_id is required")
	}

	const query = `
		INSERT INTO guild_log_config (guild_id, single_channel_id)
		VALUES (?, ?)
		ON CONFLICT(guild_id) DO UPDATE SET
			single_channel_id = excluded.single_channel_id
	`
	if _, err := r.db.ExecContext(ctx, query, guildID, channelID); err != nil {
		return fmt.Errorf("log repo set single channel: %w", err)
	}
	r.invalidate(guildID)
	return nil
}

// SetCategoryChannel updates the destination channel ID for cat (empty string clears it).
func (r *LogRepo) SetCategoryChannel(ctx context.Context, guildID string, cat LogCategory, channelID string) error {
	if r == nil || r.db == nil {
		return errors.New("log repo set category channel: db is nil")
	}
	if guildID == "" {
		return errors.New("log repo set category channel: guild_id is required")
	}
	if !IsValidCategory(cat) {
		return fmt.Errorf("log repo set category channel: unknown category %q", cat)
	}

	const query = `
		INSERT INTO guild_log_categories (guild_id, category, channel_id)
		VALUES (?, ?, ?)
		ON CONFLICT(guild_id, category) DO UPDATE SET
			channel_id = excluded.channel_id
	`
	if _, err := r.db.ExecContext(ctx, query, guildID, string(cat), channelID); err != nil {
		return fmt.Errorf("log repo set category channel: %w", err)
	}
	r.invalidate(guildID)
	return nil
}

// SetEventChannel updates the destination channel ID for ev (empty string clears it).
func (r *LogRepo) SetEventChannel(ctx context.Context, guildID string, ev LogEventType, channelID string) error {
	if r == nil || r.db == nil {
		return errors.New("log repo set event channel: db is nil")
	}
	if guildID == "" {
		return errors.New("log repo set event channel: guild_id is required")
	}
	if !IsValidEventType(ev) {
		return fmt.Errorf("log repo set event channel: unknown event type %q", ev)
	}

	const query = `
		INSERT INTO guild_log_events (guild_id, event_type, channel_id)
		VALUES (?, ?, ?)
		ON CONFLICT(guild_id, event_type) DO UPDATE SET
			channel_id = excluded.channel_id
	`
	if _, err := r.db.ExecContext(ctx, query, guildID, string(ev), channelID); err != nil {
		return fmt.Errorf("log repo set event channel: %w", err)
	}
	r.invalidate(guildID)
	return nil
}

// SetGlobalEmbed sets whether logs default to embed format (true) or plain text (false).
func (r *LogRepo) SetGlobalEmbed(ctx context.Context, guildID string, embed bool) error {
	if r == nil || r.db == nil {
		return errors.New("log repo set global embed: db is nil")
	}
	if guildID == "" {
		return errors.New("log repo set global embed: guild_id is required")
	}

	const query = `
		INSERT INTO guild_log_config (guild_id, global_embed)
		VALUES (?, ?)
		ON CONFLICT(guild_id) DO UPDATE SET
			global_embed = excluded.global_embed
	`
	if _, err := r.db.ExecContext(ctx, query, guildID, boolToInt(embed)); err != nil {
		return fmt.Errorf("log repo set global embed: %w", err)
	}
	r.invalidate(guildID)
	return nil
}

// SetCategoryEmbed sets or clears (when embed is nil) the embed format override for cat.
func (r *LogRepo) SetCategoryEmbed(ctx context.Context, guildID string, cat LogCategory, embed *bool) error {
	if r == nil || r.db == nil {
		return errors.New("log repo set category embed: db is nil")
	}
	if guildID == "" {
		return errors.New("log repo set category embed: guild_id is required")
	}
	if !IsValidCategory(cat) {
		return fmt.Errorf("log repo set category embed: unknown category %q", cat)
	}

	const query = `
		INSERT INTO guild_log_categories (guild_id, category, embed_override)
		VALUES (?, ?, ?)
		ON CONFLICT(guild_id, category) DO UPDATE SET
			embed_override = excluded.embed_override
	`
	if _, err := r.db.ExecContext(ctx, query, guildID, string(cat), boolPtrToNullInt(embed)); err != nil {
		return fmt.Errorf("log repo set category embed: %w", err)
	}
	r.invalidate(guildID)
	return nil
}

// SetEventEmbed sets or clears (when embed is nil) the embed format override for ev.
func (r *LogRepo) SetEventEmbed(ctx context.Context, guildID string, ev LogEventType, embed *bool) error {
	if r == nil || r.db == nil {
		return errors.New("log repo set event embed: db is nil")
	}
	if guildID == "" {
		return errors.New("log repo set event embed: guild_id is required")
	}
	if !IsValidEventType(ev) {
		return fmt.Errorf("log repo set event embed: unknown event type %q", ev)
	}

	const query = `
		INSERT INTO guild_log_events (guild_id, event_type, embed_override)
		VALUES (?, ?, ?)
		ON CONFLICT(guild_id, event_type) DO UPDATE SET
			embed_override = excluded.embed_override
	`
	if _, err := r.db.ExecContext(ctx, query, guildID, string(ev), boolPtrToNullInt(embed)); err != nil {
		return fmt.Errorf("log repo set event embed: %w", err)
	}
	r.invalidate(guildID)
	return nil
}

func boolToInt(b bool) int {
	if b {
		return 1
	}
	return 0
}

func boolPtrToNullInt(b *bool) sql.NullInt64 {
	if b == nil {
		return sql.NullInt64{}
	}
	return sql.NullInt64{Int64: int64(boolToInt(*b)), Valid: true}
}

func nullIntToBoolPtr(v sql.NullInt64) *bool {
	if !v.Valid {
		return nil
	}
	b := v.Int64 != 0
	return &b
}
