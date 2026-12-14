package logging

import (
	"context"
	"fmt"
	"slices"
	"strconv"
	"strings"
	"time"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/store"
	"github.com/bwmarrin/discordgo"
)

// --- Message, Reaction, Poll, Pin & Interaction Handlers ---

// OnMessageCreate always caches guild messages with content or attachments, and logs
// message_create for non-bot authors.
func (s *Service) OnMessageCreate(ctx context.Context, client bot.DiscordClient, m *discordgo.MessageCreate) {
	if s == nil || s.cache == nil || m == nil || m.Message == nil || m.GuildID == "" || m.ID == "" {
		return
	}
	if m.Content != "" || len(m.Attachments) > 0 {
		s.cache.SetMessage(cachedMessageFromDiscord(m.Message))
	}

	botID := ""
	if client != nil {
		botID = client.BotUserID()
	}
	if m.Author == nil || m.Author.ID == "" || (botID != "" && m.Author.ID == botID) {
		return
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   m.GuildID,
		EventType: store.LogEventMessageCreate,
		Title:     "Message Sent",
		Fields: []LogField{
			{Name: "Channel", Value: formatChannelRef(client, m.ChannelID), Inline: true},
			{Name: "Author", Value: formatUserRef(m.Author), Inline: true},
			{Name: "Message ID", Value: m.ID, Inline: true},
			{Name: "Content", Value: formatMessageContent(m.Content, attachmentURLs(m.Attachments)), Inline: false},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnMessageUpdate diffs edits against cached messages and guards against uncached link-preview unfurls.
func (s *Service) OnMessageUpdate(ctx context.Context, client bot.DiscordClient, m *discordgo.MessageUpdate) {
	if s == nil || s.cache == nil || m == nil || m.Message == nil || m.GuildID == "" || m.ID == "" {
		return
	}
	botID := ""
	if client != nil {
		botID = client.BotUserID()
	}
	if botID != "" && m.Author != nil && m.Author.ID == botID {
		return
	}

	oldMsg, cached := s.cache.GetMessage(m.GuildID, m.ID)
	newAttachments := attachmentURLs(m.Attachments)

	if !cached {
		// Uncached message update without EditedTimestamp is a link-preview unfurl or pin update, not a user edit.
		if m.EditedTimestamp == nil {
			return
		}
		if m.Content != "" || len(newAttachments) > 0 {
			s.cache.SetMessage(cachedMessageFromDiscord(m.Message))
		}

		authorVal := "Unknown"
		if m.Author != nil && m.Author.ID != "" {
			authorVal = formatUserRef(m.Author)
		}
		s.dispatch(ctx, client, LogEntry{
			GuildID:   m.GuildID,
			EventType: store.LogEventMessageEdit,
			Title:     "Message Edited",
			Fields: []LogField{
				{Name: "Channel", Value: formatChannelRef(client, m.ChannelID), Inline: true},
				{Name: "Author", Value: authorVal, Inline: true},
				{Name: "Message ID", Value: m.ID, Inline: true},
				{Name: "Before", Value: "(not cached)", Inline: false},
				{Name: "After", Value: formatMessageContent(m.Content, newAttachments), Inline: false},
			},
			Timestamp: time.Now().UTC(),
		})
		return
	}

	if botID != "" && oldMsg.AuthorID == botID {
		return
	}

	if m.EditedTimestamp == nil && m.Author == nil && m.Content == "" && len(newAttachments) == 0 {
		return
	}
	if m.EditedTimestamp == nil && oldMsg.Content == m.Content && slices.Equal(oldMsg.AttachmentURLs, newAttachments) {
		return
	}

	updated := oldMsg
	updated.Content = m.Content
	updated.AttachmentURLs = newAttachments
	if m.ChannelID != "" {
		updated.ChannelID = m.ChannelID
	}
	if m.Author != nil && m.Author.ID != "" {
		updated.AuthorID = m.Author.ID
		updated.AuthorTag = m.Author.String()
	}
	s.cache.SetMessage(updated)

	authorVal := formatCachedAuthor(updated.AuthorID, updated.AuthorTag)
	s.dispatch(ctx, client, LogEntry{
		GuildID:   m.GuildID,
		EventType: store.LogEventMessageEdit,
		Title:     "Message Edited",
		Fields: []LogField{
			{Name: "Channel", Value: formatChannelRef(client, m.ChannelID), Inline: true},
			{Name: "Author", Value: authorVal, Inline: true},
			{Name: "Message ID", Value: m.ID, Inline: true},
			{Name: "Before", Value: formatMessageContent(oldMsg.Content, oldMsg.AttachmentURLs), Inline: false},
			{Name: "After", Value: formatMessageContent(m.Content, newAttachments), Inline: false},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnMessageDelete logs deleted guild messages using cached content or BeforeDelete fallback.
func (s *Service) OnMessageDelete(ctx context.Context, client bot.DiscordClient, m *discordgo.MessageDelete) {
	if s == nil || s.cache == nil || m == nil || m.Message == nil || m.GuildID == "" || m.ID == "" {
		return
	}

	botID := ""
	if client != nil {
		botID = client.BotUserID()
	}

	oldMsg, cached := s.cache.PopMessage(m.GuildID, m.ID)
	if !cached && m.BeforeDelete != nil {
		oldMsg = cachedMessageFromDiscord(m.BeforeDelete)
		cached = true
	}

	if cached && botID != "" && oldMsg.AuthorID == botID {
		return
	}

	authorVal := "(unknown)"
	contentVal := "(not cached)"
	if cached {
		authorVal = formatCachedAuthor(oldMsg.AuthorID, oldMsg.AuthorTag)
		contentVal = formatMessageContent(oldMsg.Content, oldMsg.AttachmentURLs)
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   m.GuildID,
		EventType: store.LogEventMessageDelete,
		Title:     "Message Deleted",
		Fields: []LogField{
			{Name: "Channel", Value: formatChannelRef(client, m.ChannelID), Inline: true},
			{Name: "Author", Value: authorVal, Inline: true},
			{Name: "Message ID", Value: m.ID, Inline: true},
			{Name: "Content", Value: contentVal, Inline: false},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnMessageDeleteBulk logs bulk message deletions with up to 10 bounded cached snippets.
func (s *Service) OnMessageDeleteBulk(ctx context.Context, client bot.DiscordClient, m *discordgo.MessageDeleteBulk) {
	if s == nil || s.cache == nil || m == nil || m.GuildID == "" {
		return
	}
	popped := s.cache.PopMessages(m.GuildID, m.Messages)
	total := len(m.Messages)
	s.dispatch(ctx, client, LogEntry{
		GuildID:   m.GuildID,
		EventType: store.LogEventMessageBulkDelete,
		Title:     "Bulk Message Delete",
		Fields: []LogField{
			{Name: "Channel", Value: formatChannelRef(client, m.ChannelID), Inline: true},
			{Name: "Deleted Count", Value: strconv.Itoa(total), Inline: true},
			{Name: "Preview", Value: FormatBulkDeleteSnippets(popped, total), Inline: false},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnMessageReactionAdd logs guild reaction additions, ignoring DMs and the bot itself.
func (s *Service) OnMessageReactionAdd(ctx context.Context, client bot.DiscordClient, r *discordgo.MessageReactionAdd) {
	if s == nil || r == nil || r.MessageReaction == nil || r.GuildID == "" || r.UserID == "" || r.MessageID == "" {
		return
	}
	if client != nil && client.BotUserID() != "" && r.UserID == client.BotUserID() {
		return
	}

	memberVal := "<@" + r.UserID + ">"
	if r.Member != nil && r.Member.User != nil {
		memberVal = formatUserRef(r.Member.User)
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   r.GuildID,
		EventType: store.LogEventMessageReactionAdd,
		Title:     "Reaction Added",
		Fields: []LogField{
			{Name: "Member", Value: memberVal, Inline: true},
			{Name: "Channel", Value: formatChannelRef(client, r.ChannelID), Inline: true},
			{Name: "Emoji", Value: formatDiscordEmoji(r.Emoji), Inline: true},
			{Name: "Message ID", Value: r.MessageID, Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnMessageReactionRemove logs guild reaction removals, ignoring DMs and the bot itself.
func (s *Service) OnMessageReactionRemove(ctx context.Context, client bot.DiscordClient, r *discordgo.MessageReactionRemove) {
	if s == nil || r == nil || r.MessageReaction == nil || r.GuildID == "" || r.UserID == "" || r.MessageID == "" {
		return
	}
	if client != nil && client.BotUserID() != "" && r.UserID == client.BotUserID() {
		return
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   r.GuildID,
		EventType: store.LogEventMessageReactionRemove,
		Title:     "Reaction Removed",
		Fields: []LogField{
			{Name: "Member", Value: "<@" + r.UserID + ">", Inline: true},
			{Name: "Channel", Value: formatChannelRef(client, r.ChannelID), Inline: true},
			{Name: "Emoji", Value: formatDiscordEmoji(r.Emoji), Inline: true},
			{Name: "Message ID", Value: r.MessageID, Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnMessageReactionRemoveAll logs clearing all reactions from a guild message.
func (s *Service) OnMessageReactionRemoveAll(ctx context.Context, client bot.DiscordClient, r *discordgo.MessageReactionRemoveAll) {
	if s == nil || r == nil || r.MessageReaction == nil || r.GuildID == "" || r.MessageID == "" {
		return
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   r.GuildID,
		EventType: store.LogEventMessageReactionRemoveAll,
		Title:     "Reactions Cleared",
		Fields: []LogField{
			{Name: "Channel", Value: formatChannelRef(client, r.ChannelID), Inline: true},
			{Name: "Message ID", Value: r.MessageID, Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnMessageReactionRemoveEmoji logs clearing all reactions of a specific emoji from a guild message.
func (s *Service) OnMessageReactionRemoveEmoji(ctx context.Context, client bot.DiscordClient, r ReactionRemoveEmojiEvent) {
	if s == nil || r.GuildID == "" || r.ChannelID == "" || r.MessageID == "" {
		return
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   r.GuildID,
		EventType: store.LogEventMessageReactionRemoveEmoji,
		Title:     "Reaction Emoji Cleared",
		Fields: []LogField{
			{Name: "Channel", Value: formatChannelRef(client, r.ChannelID), Inline: true},
			{Name: "Emoji", Value: formatDiscordEmoji(r.Emoji), Inline: true},
			{Name: "Message ID", Value: r.MessageID, Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnMessagePollVoteAdd logs poll vote additions in guilds, ignoring DMs and the bot itself.
func (s *Service) OnMessagePollVoteAdd(ctx context.Context, client bot.DiscordClient, v *discordgo.MessagePollVoteAdd) {
	if s == nil || v == nil || v.GuildID == "" || v.UserID == "" || v.MessageID == "" {
		return
	}
	if client != nil && client.BotUserID() != "" && v.UserID == client.BotUserID() {
		return
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   v.GuildID,
		EventType: store.LogEventMessagePollVoteAdd,
		Title:     "Poll Vote Added",
		Fields: []LogField{
			{Name: "Member", Value: "<@" + v.UserID + ">", Inline: true},
			{Name: "Channel", Value: formatChannelRef(client, v.ChannelID), Inline: true},
			{Name: "Answer ID", Value: strconv.Itoa(v.AnswerID), Inline: true},
			{Name: "Message ID", Value: v.MessageID, Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnMessagePollVoteRemove logs poll vote removals in guilds, ignoring DMs and the bot itself.
func (s *Service) OnMessagePollVoteRemove(ctx context.Context, client bot.DiscordClient, v *discordgo.MessagePollVoteRemove) {
	if s == nil || v == nil || v.GuildID == "" || v.UserID == "" || v.MessageID == "" {
		return
	}
	if client != nil && client.BotUserID() != "" && v.UserID == client.BotUserID() {
		return
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   v.GuildID,
		EventType: store.LogEventMessagePollVoteRemove,
		Title:     "Poll Vote Removed",
		Fields: []LogField{
			{Name: "Member", Value: "<@" + v.UserID + ">", Inline: true},
			{Name: "Channel", Value: formatChannelRef(client, v.ChannelID), Inline: true},
			{Name: "Answer ID", Value: strconv.Itoa(v.AnswerID), Inline: true},
			{Name: "Message ID", Value: v.MessageID, Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnChannelPinsUpdate logs channel_pins_update events in guilds.
func (s *Service) OnChannelPinsUpdate(ctx context.Context, client bot.DiscordClient, p *discordgo.ChannelPinsUpdate) {
	if s == nil || p == nil || p.GuildID == "" || p.ChannelID == "" {
		return
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   p.GuildID,
		EventType: store.LogEventChannelPinsUpdate,
		Title:     "Channel Pins Updated",
		Fields: []LogField{
			{Name: "Channel", Value: formatChannelRef(client, p.ChannelID), Inline: true},
			{Name: "Last Pin", Value: valueOrNone(p.LastPinTimestamp), Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnInteractionCreate logs slash command invocations in guilds while safely ignoring
// non-command interactions (component, modal, autocomplete, ping), DMs, and bot self.
func (s *Service) OnInteractionCreate(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
	if s == nil || i == nil || i.Interaction == nil || i.Type != discordgo.InteractionApplicationCommand || i.GuildID == "" {
		return
	}

	var user *discordgo.User
	if i.Member != nil && i.Member.User != nil {
		user = i.Member.User
	} else {
		user = i.User
	}
	if client != nil && client.BotUserID() != "" && user != nil && user.ID == client.BotUserID() {
		return
	}

	data, ok := i.Data.(discordgo.ApplicationCommandInteractionData)
	if !ok {
		if ptr, ptrOK := i.Data.(*discordgo.ApplicationCommandInteractionData); ptrOK && ptr != nil {
			data = *ptr
		} else {
			return
		}
	}
	s.dispatch(ctx, client, LogEntry{
		GuildID:   i.GuildID,
		EventType: store.LogEventInteractionCommand,
		Title:     "Slash Command Used",
		Fields: []LogField{
			{Name: "Member", Value: formatUserRef(user), Inline: true},
			{Name: "Channel", Value: formatChannelRef(client, i.ChannelID), Inline: true},
			{Name: "Command", Value: formatCommandInvocation(data), Inline: false},
		},
		Timestamp: time.Now().UTC(),
	})
}

func formatDiscordEmoji(e discordgo.Emoji) string {
	if e.ID != "" && e.Name != "" {
		if e.Animated {
			return fmt.Sprintf("<a:%s:%s> (`%s`)", e.Name, e.ID, e.ID)
		}
		return fmt.Sprintf("<:%s:%s> (`%s`)", e.Name, e.ID, e.ID)
	}
	if e.Name != "" {
		return e.Name
	}
	if e.ID != "" {
		return e.ID
	}
	return "(unknown)"
}

func formatCommandInvocation(data discordgo.ApplicationCommandInteractionData) string {
	parts := []string{"/" + data.Name}
	opts := data.Options
	for len(opts) > 0 && opts[0] != nil && (opts[0].Type == discordgo.ApplicationCommandOptionSubCommand || opts[0].Type == discordgo.ApplicationCommandOptionSubCommandGroup) {
		parts = append(parts, opts[0].Name)
		opts = opts[0].Options
	}
	if len(opts) > 0 {
		var argNames []string
		for _, opt := range opts {
			if opt != nil && opt.Name != "" {
				argNames = append(argNames, opt.Name)
			}
		}
		if len(argNames) > 0 {
			return strings.Join(parts, " ") + " (" + strings.Join(argNames, ", ") + ")"
		}
	}
	return strings.Join(parts, " ")
}
