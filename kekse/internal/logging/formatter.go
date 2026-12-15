package logging

import (
	"fmt"
	"strings"
	"time"
	"unicode/utf8"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/store"
	"github.com/bwmarrin/discordgo"
)

const (
	maxEmbedTitleChars       = 256
	maxEmbedDescriptionChars = 4096
	maxEmbedFieldNameChars   = 256
	maxEmbedFieldValueChars  = 1024
	maxEmbedFooterChars      = 2048
	maxEmbedFields           = 25
	maxEmbedTotalChars       = 6000

	maxPlainTextChars = 2000

	maxBulkDeleteSnippets    = 10
	maxBulkDeleteSnippetChar = 120
)

// truncateText truncates s on a valid UTF-8 rune boundary so its length is at most maxLen.
// If truncated and maxLen >= 3, it appends "...".
func truncateText(s string, maxLen int) string {
	if maxLen <= 0 {
		return ""
	}
	if len(s) <= maxLen {
		return s
	}
	if maxLen <= 3 {
		return sliceUTF8(s, maxLen)
	}
	return sliceUTF8(s, maxLen-3) + "..."
}

func sliceUTF8(s string, maxBytes int) string {
	if maxBytes <= 0 {
		return ""
	}
	if len(s) <= maxBytes {
		return s
	}
	idx := 0
	for i, r := range s {
		w := utf8.RuneLen(r)
		if w < 0 {
			w = 1
		}
		if i+w > maxBytes {
			break
		}
		idx = i + w
	}
	return s[:idx]
}

func normalizeFieldValue(v string) string {
	if strings.TrimSpace(v) == "" {
		return "-"
	}
	return truncateText(v, maxEmbedFieldValueChars)
}

func normalizeFieldName(n string) string {
	if strings.TrimSpace(n) == "" {
		return "-"
	}
	return truncateText(n, maxEmbedFieldNameChars)
}

// EmbedTotalChars computes the total character count Discord enforces against the 6000-char embed limit:
// Title + Description + sum(Field.Name + Field.Value) + Footer.Text.
func EmbedTotalChars(embed *discordgo.MessageEmbed) int {
	if embed == nil {
		return 0
	}
	total := len(embed.Title) + len(embed.Description)
	for _, f := range embed.Fields {
		if f == nil {
			continue
		}
		total += len(f.Name) + len(f.Value)
	}
	if embed.Footer != nil {
		total += len(embed.Footer.Text)
	}
	return total
}

// RenderEmbed converts entry into a themed *discordgo.MessageEmbed obeying all
// Discord field and total character limits.
func RenderEmbed(entry LogEntry, guildSettings store.GuildSettings) *discordgo.MessageEmbed {
	title := strings.TrimSpace(entry.Title)
	if title == "" {
		title = store.EventLabel(entry.EventType)
	}
	title = truncateText(title, maxEmbedTitleChars)

	desc := truncateText(strings.TrimSpace(entry.Description), maxEmbedDescriptionChars)

	ts := entry.Timestamp
	if ts.IsZero() {
		ts = time.Now().UTC()
	} else {
		ts = ts.UTC()
	}

	limit := len(entry.Fields)
	if limit > maxEmbedFields {
		limit = maxEmbedFields
	}
	fields := make([]*discordgo.MessageEmbedField, 0, limit)
	for i := 0; i < limit; i++ {
		f := entry.Fields[i]
		fields = append(fields, &discordgo.MessageEmbedField{
			Name:   normalizeFieldName(f.Name),
			Value:  normalizeFieldValue(f.Value),
			Inline: f.Inline,
		})
	}

	embed := &discordgo.MessageEmbed{
		Title:       title,
		Description: desc,
		Fields:      fields,
		Timestamp:   ts.Format(time.RFC3339),
	}
	if entry.ThumbnailURL != "" {
		embed.Thumbnail = &discordgo.MessageEmbedThumbnail{URL: entry.ThumbnailURL}
	}

	bot.ApplyGuildTheme(embed, guildSettings.EmbedColor, guildSettings.EmbedFooter, bot.DefaultEmbedColor)
	if embed.Footer != nil && len(embed.Footer.Text) > maxEmbedFooterChars {
		embed.Footer.Text = truncateText(embed.Footer.Text, maxEmbedFooterChars)
	}

	enforceEmbedLimit(embed)
	return embed
}

func enforceEmbedLimit(embed *discordgo.MessageEmbed) {
	if embed == nil {
		return
	}

	excess := EmbedTotalChars(embed) - maxEmbedTotalChars
	if excess <= 0 {
		return
	}

	// Trim from the largest field values first (keeping at least "-").
	for excess > 0 {
		longestIdx := -1
		longestLen := 1
		for i, f := range embed.Fields {
			if f != nil && len(f.Value) > longestLen {
				longestLen = len(f.Value)
				longestIdx = i
			}
		}
		if longestIdx < 0 {
			break
		}
		f := embed.Fields[longestIdx]
		target := len(f.Value) - excess
		if target < 1 {
			target = 1
		}
		trimmed := truncateText(f.Value, target)
		if trimmed == "" {
			trimmed = "-"
		}
		reduced := len(f.Value) - len(trimmed)
		if reduced <= 0 {
			f.Value = "-"
			reduced = longestLen - 1
		} else {
			f.Value = trimmed
		}
		if reduced <= 0 {
			break
		}
		excess -= reduced
	}

	// If still over budget, trim description.
	if excess > 0 && len(embed.Description) > 0 {
		target := len(embed.Description) - excess
		if target <= 0 {
			embed.Description = ""
		} else {
			embed.Description = truncateText(embed.Description, target)
		}
		excess = EmbedTotalChars(embed) - maxEmbedTotalChars
	}

	// If still over budget (e.g. very long footer or title), trim footer then title,
	// and drop trailing fields as a last resort.
	if excess > 0 && embed.Footer != nil && len(embed.Footer.Text) > 0 {
		target := len(embed.Footer.Text) - excess
		if target <= 0 {
			embed.Footer = nil
		} else {
			embed.Footer.Text = truncateText(embed.Footer.Text, target)
		}
		excess = EmbedTotalChars(embed) - maxEmbedTotalChars
	}

	if excess > 0 && len(embed.Title) > 0 {
		target := len(embed.Title) - excess
		if target <= 0 {
			embed.Title = ""
		} else {
			embed.Title = truncateText(embed.Title, target)
		}
		excess = EmbedTotalChars(embed) - maxEmbedTotalChars
	}

	for excess > 0 && len(embed.Fields) > 0 {
		last := embed.Fields[len(embed.Fields)-1]
		embed.Fields = embed.Fields[:len(embed.Fields)-1]
		if last != nil {
			excess -= len(last.Name) + len(last.Value)
		}
	}
}

// RenderPlainText formats entry as a plain-text message truncated safely to <= 2000 chars.
func RenderPlainText(entry LogEntry) string {
	title := strings.TrimSpace(entry.Title)
	if title == "" {
		title = store.EventLabel(entry.EventType)
	}

	var b strings.Builder
	fmt.Fprintf(&b, "**%s**", title)
	if desc := strings.TrimSpace(entry.Description); desc != "" {
		b.WriteByte('\n')
		b.WriteString(desc)
	}
	for _, f := range entry.Fields {
		name := strings.TrimSpace(f.Name)
		if name == "" {
			name = "-"
		}
		val := strings.TrimSpace(f.Value)
		if val == "" {
			val = "-"
		}
		fmt.Fprintf(&b, "\n**%s:** %s", name, val)
	}

	return sanitizePlainMentions(truncateText(b.String(), maxPlainTextChars))
}

func sanitizePlainMentions(s string) string {
	return strings.NewReplacer(
		"@everyone", "@\u200beveryone",
		"@here", "@\u200bhere",
	).Replace(s)
}

// FormatBulkDeleteSnippets formats up to 10 cached message previews (max 120 chars each)
// bounded to at most 1024 characters total for embed safety.
func FormatBulkDeleteSnippets(msgs []CachedMessage, total int) string {
	if len(msgs) == 0 {
		return fmt.Sprintf("No cached message content available (%d deleted).", total)
	}

	var b strings.Builder
	count := 0
	for _, m := range msgs {
		if count >= maxBulkDeleteSnippets {
			break
		}
		preview := strings.ReplaceAll(strings.TrimSpace(m.Content), "\n", " ")
		if preview == "" && len(m.AttachmentURLs) > 0 {
			preview = fmt.Sprintf("[%d attachment(s)]", len(m.AttachmentURLs))
		}
		if preview == "" {
			preview = "(empty)"
		}
		preview = truncateText(preview, maxBulkDeleteSnippetChar)

		author := m.AuthorTag
		if author == "" && m.AuthorID != "" {
			author = "<@" + m.AuthorID + ">"
		}
		if author == "" {
			author = "Unknown"
		}

		line := fmt.Sprintf("• %s: %s", author, preview)
		if b.Len() > 0 {
			if b.Len()+1+len(line) > maxEmbedFieldValueChars {
				break
			}
			b.WriteByte('\n')
		} else if len(line) > maxEmbedFieldValueChars {
			line = truncateText(line, maxEmbedFieldValueChars)
		}
		b.WriteString(line)
		count++
	}

	if total > count {
		suffix := fmt.Sprintf("\n...and %d more", total-count)
		if b.Len()+len(suffix) <= maxEmbedFieldValueChars {
			b.WriteString(suffix)
		}
	}

	if b.Len() == 0 {
		return "-"
	}
	return truncateText(b.String(), maxEmbedFieldValueChars)
}
