package bot

import (
	"errors"
	"slices"
	"time"

	"github.com/bwmarrin/discordgo"
)

// DiscordClient abstracts the Discord API operations used by bot handlers and services.
type DiscordClient interface {
	BotUserID() string
	GuildName(guildID string) string
	InteractionRespond(i *discordgo.Interaction, resp *discordgo.InteractionResponse) error
	ChannelMessageSendEmbed(channelID string, embed *discordgo.MessageEmbed) (*discordgo.Message, error)
	ChannelMessageSendComplex(channelID string, data *discordgo.MessageSend) (*discordgo.Message, error)
	GuildBanCreateWithReason(guildID, userID, reason string, deleteMessageDays int) error
	GuildMemberDeleteWithReason(guildID, userID, reason string) error
	GuildMemberTimeout(guildID, userID string, until *time.Time) error
	GuildMemberRoleAdd(guildID, userID, roleID string) error
	GuildMemberRoleRemove(guildID, userID, roleID string) error
	MemberHasRole(guildID, userID, roleID string) (bool, error)
	GuildMemberNickname(guildID, userID, nickname string) error
}

// SessionAdapter implements DiscordClient over a live *discordgo.Session.
type SessionAdapter struct {
	Session *discordgo.Session
}

var _ DiscordClient = (*SessionAdapter)(nil)

var errNilSession = errors.New("discord session is nil")

// NewSessionAdapter constructs a SessionAdapter for the given discordgo session.
func NewSessionAdapter(session *discordgo.Session) *SessionAdapter {
	return &SessionAdapter{Session: session}
}

// BotUserID returns the authenticated bot user's ID, or empty string if unavailable.
func (a *SessionAdapter) BotUserID() string {
	if a == nil || a.Session == nil || a.Session.State == nil || a.Session.State.User == nil {
		return ""
	}
	return a.Session.State.User.ID
}

// GuildName returns the cached guild name for guildID, or empty string if unavailable.
func (a *SessionAdapter) GuildName(guildID string) string {
	if a == nil || a.Session == nil || a.Session.State == nil || guildID == "" {
		return ""
	}
	g, err := a.Session.State.Guild(guildID)
	if err != nil || g == nil {
		return ""
	}
	return g.Name
}

// InteractionRespond sends a response to a Discord interaction.
func (a *SessionAdapter) InteractionRespond(i *discordgo.Interaction, resp *discordgo.InteractionResponse) error {
	if a == nil || a.Session == nil {
		return errNilSession
	}
	return a.Session.InteractionRespond(i, resp)
}

// ChannelMessageSendEmbed sends an embed message to channelID.
func (a *SessionAdapter) ChannelMessageSendEmbed(channelID string, embed *discordgo.MessageEmbed) (*discordgo.Message, error) {
	if a == nil || a.Session == nil {
		return nil, errNilSession
	}
	return a.Session.ChannelMessageSendEmbed(channelID, embed)
}

// ChannelMessageSendComplex sends a complex message (e.g., embeds and components) to channelID.
func (a *SessionAdapter) ChannelMessageSendComplex(channelID string, data *discordgo.MessageSend) (*discordgo.Message, error) {
	if a == nil || a.Session == nil {
		return nil, errNilSession
	}
	return a.Session.ChannelMessageSendComplex(channelID, data)
}

// GuildBanCreateWithReason bans userID from guildID with the given reason and message deletion window.
func (a *SessionAdapter) GuildBanCreateWithReason(guildID, userID, reason string, deleteMessageDays int) error {
	if a == nil || a.Session == nil {
		return errNilSession
	}
	return a.Session.GuildBanCreateWithReason(guildID, userID, reason, deleteMessageDays)
}

// GuildMemberDeleteWithReason kicks userID from guildID with the given reason.
func (a *SessionAdapter) GuildMemberDeleteWithReason(guildID, userID, reason string) error {
	if a == nil || a.Session == nil {
		return errNilSession
	}
	return a.Session.GuildMemberDeleteWithReason(guildID, userID, reason)
}

// GuildMemberTimeout sets or clears communication timeout for userID in guildID.
func (a *SessionAdapter) GuildMemberTimeout(guildID, userID string, until *time.Time) error {
	if a == nil || a.Session == nil {
		return errNilSession
	}
	return a.Session.GuildMemberTimeout(guildID, userID, until)
}

// GuildMemberRoleAdd assigns roleID to userID in guildID.
func (a *SessionAdapter) GuildMemberRoleAdd(guildID, userID, roleID string) error {
	if a == nil || a.Session == nil {
		return errNilSession
	}
	return a.Session.GuildMemberRoleAdd(guildID, userID, roleID)
}

// GuildMemberRoleRemove removes roleID from userID in guildID.
func (a *SessionAdapter) GuildMemberRoleRemove(guildID, userID, roleID string) error {
	if a == nil || a.Session == nil {
		return errNilSession
	}
	return a.Session.GuildMemberRoleRemove(guildID, userID, roleID)
}

// MemberHasRole reports whether userID holds roleID in guildID.
func (a *SessionAdapter) MemberHasRole(guildID, userID, roleID string) (bool, error) {
	if a == nil || a.Session == nil {
		return false, errNilSession
	}
	member, err := a.Session.GuildMember(guildID, userID)
	if err != nil {
		return false, err
	}
	if member == nil {
		return false, nil
	}
	return slices.Contains(member.Roles, roleID), nil
}

// GuildMemberNickname sets or clears a member's nickname in guildID (use "@me" for the bot itself).
func (a *SessionAdapter) GuildMemberNickname(guildID, userID, nickname string) error {
	if a == nil || a.Session == nil {
		return errNilSession
	}
	return a.Session.GuildMemberNickname(guildID, userID, nickname)
}
