package store

import (
	"context"
	"database/sql"
	"errors"
	"fmt"
)

// GuildSettings stores per-guild configuration for moderation and onboarding.
type GuildSettings struct {
	GuildID          string
	ModlogChannelID  string
	WelcomeChannelID string
	WelcomeMessage   string
	AutoroleID       string
	BotNickname      string
	EmbedColor       string
	EmbedFooter      string
	WelcomeTitle     string
	RulesTitle       string
	ModlogTitle      string
}

// GuildRepo persists and retrieves GuildSettings in SQLite.
type GuildRepo struct {
	db *sql.DB
}

// NewGuildRepo creates a GuildRepo backed by the given SQLite database.
func NewGuildRepo(db *sql.DB) *GuildRepo {
	return &GuildRepo{db: db}
}

// Get returns the saved settings for guildID, or a zero-value GuildSettings
// with GuildID populated and a nil error when no row exists yet.
func (r *GuildRepo) Get(ctx context.Context, guildID string) (GuildSettings, error) {
	if r == nil || r.db == nil {
		return GuildSettings{}, errors.New("guild repo get: db is nil")
	}
	if guildID == "" {
		return GuildSettings{}, errors.New("guild repo get: guild_id is required")
	}

	const query = `
		SELECT guild_id, modlog_channel_id, welcome_channel_id, welcome_message, autorole_id, bot_nickname,
		       embed_color, embed_footer, welcome_title, rules_title, modlog_title
		FROM guild_settings
		WHERE guild_id = ?
	`

	var s GuildSettings
	err := r.db.QueryRowContext(ctx, query, guildID).Scan(
		&s.GuildID,
		&s.ModlogChannelID,
		&s.WelcomeChannelID,
		&s.WelcomeMessage,
		&s.AutoroleID,
		&s.BotNickname,
		&s.EmbedColor,
		&s.EmbedFooter,
		&s.WelcomeTitle,
		&s.RulesTitle,
		&s.ModlogTitle,
	)
	if errors.Is(err, sql.ErrNoRows) {
		return GuildSettings{GuildID: guildID}, nil
	}
	if err != nil {
		return GuildSettings{}, fmt.Errorf("guild repo get: %w", err)
	}

	return s, nil
}

// Upsert inserts or updates all settings columns for s.GuildID.
func (r *GuildRepo) Upsert(ctx context.Context, s GuildSettings) error {
	if r == nil || r.db == nil {
		return errors.New("guild repo upsert: db is nil")
	}
	if s.GuildID == "" {
		return errors.New("guild repo upsert: guild_id is required")
	}

	const query = `
		INSERT INTO guild_settings (
			guild_id,
			modlog_channel_id,
			welcome_channel_id,
			welcome_message,
			autorole_id,
			bot_nickname,
			embed_color,
			embed_footer,
			welcome_title,
			rules_title,
			modlog_title
		) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT(guild_id) DO UPDATE SET
			modlog_channel_id = excluded.modlog_channel_id,
			welcome_channel_id = excluded.welcome_channel_id,
			welcome_message = excluded.welcome_message,
			autorole_id = excluded.autorole_id,
			bot_nickname = excluded.bot_nickname,
			embed_color = excluded.embed_color,
			embed_footer = excluded.embed_footer,
			welcome_title = excluded.welcome_title,
			rules_title = excluded.rules_title,
			modlog_title = excluded.modlog_title
	`

	_, err := r.db.ExecContext(
		ctx,
		query,
		s.GuildID,
		s.ModlogChannelID,
		s.WelcomeChannelID,
		s.WelcomeMessage,
		s.AutoroleID,
		s.BotNickname,
		s.EmbedColor,
		s.EmbedFooter,
		s.WelcomeTitle,
		s.RulesTitle,
		s.ModlogTitle,
	)
	if err != nil {
		return fmt.Errorf("guild repo upsert: %w", err)
	}

	return nil
}
