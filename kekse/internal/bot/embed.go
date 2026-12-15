package bot

import (
	"errors"
	"strconv"
	"strings"

	"github.com/bwmarrin/discordgo"
)

// DefaultEmbedColor is Discord Blurple (#5865F2).
const DefaultEmbedColor = 0x5865F2

// ErrInvalidHexColor is returned when an embed hex color string cannot be parsed.
var ErrInvalidHexColor = errors.New("color must be a 6-digit hex code like #5865F2")

// TruncateRunes truncates s to at most maxRunes Unicode code points, appending "..." when truncated.
func TruncateRunes(s string, maxRunes int) string {
	if maxRunes <= 0 {
		return ""
	}
	runes := []rune(s)
	if len(runes) <= maxRunes {
		return s
	}
	if maxRunes <= 3 {
		return string(runes[:maxRunes])
	}
	return string(runes[:maxRunes-3]) + "..."
}

// ParseHexColor parses an optional 6-digit hex color (with or without leading '#').
// An empty string returns fallback with a nil error.
func ParseHexColor(raw string, fallback int) (int, error) {
	s := strings.TrimSpace(raw)
	if s == "" {
		return fallback, nil
	}
	s = strings.TrimPrefix(s, "#")
	if len(s) != 6 {
		return 0, ErrInvalidHexColor
	}
	for i := 0; i < len(s); i++ {
		c := s[i]
		if !((c >= '0' && c <= '9') || (c >= 'a' && c <= 'f') || (c >= 'A' && c <= 'F')) {
			return 0, ErrInvalidHexColor
		}
	}
	v, err := strconv.ParseInt(s, 16, 32)
	if err != nil || v < 0 {
		return 0, ErrInvalidHexColor
	}
	return int(v), nil
}

// ApplyGuildTheme applies a guild's configured hex color and footer to embed.
func ApplyGuildTheme(embed *discordgo.MessageEmbed, colorHex, footer string, fallbackColor int) {
	if embed == nil {
		return
	}
	if color, err := ParseHexColor(colorHex, fallbackColor); err == nil {
		embed.Color = color
	} else {
		embed.Color = fallbackColor
	}
	if f := strings.TrimSpace(footer); f != "" {
		embed.Footer = &discordgo.MessageEmbedFooter{Text: TruncateRunes(f, 2048)}
	}
}
