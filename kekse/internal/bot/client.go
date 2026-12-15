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
	ChannelName(channelID string) string
	RoleName(guildID, roleID string) string
	InteractionRespond(i *discordgo.Interaction, resp *discordgo.InteractionResponse) error
	InteractionResponseEdit(i *discordgo.Interaction, newresp *discordgo.WebhookEdit) (*discordgo.Message, error)
	FollowupMessageCreate(i *discordgo.Interaction, wait bool, data *discordgo.WebhookParams) (*discordgo.Message, error)
	ChannelMessageSend(channelID, content string) (*discordgo.Message, error)
	ChannelMessageSendEmbed(channelID string, embed *discordgo.MessageEmbed) (*discordgo.Message, error)
	ChannelMessageSendComplex(channelID string, data *discordgo.MessageSend) (*discordgo.Message, error)
	GuildBanCreateWithReason(guildID, userID, reason string, deleteMessageDays int) error
	GuildBanDelete(guildID, userID string) error
	GuildMemberDeleteWithReason(guildID, userID, reason string) error
	GuildMemberTimeout(guildID, userID string, until *time.Time) error
	GuildMemberRoleAdd(guildID, userID, roleID string) error
	GuildMemberRoleRemove(guildID, userID, roleID string) error
	MemberHasRole(guildID, userID, roleID string) (bool, error)
	GuildMemberNickname(guildID, userID, nickname string) error
	GuildOwnerID(guildID string) (string, error)
	MemberHighestRolePosition(guildID, userID string) (int, bool, error)
	GuildMemberPermissions(guildID, userID string) (int64, error)
	RoleInfo(guildID, roleID string) (*discordgo.Role, error)
	ChannelGuildID(channelID string) (string, error)
	UserChannelPermissions(userID, channelID string) (int64, error)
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

// ChannelName returns the cached channel name for channelID, or empty string if unavailable.
func (a *SessionAdapter) ChannelName(channelID string) string {
	if a == nil || a.Session == nil || a.Session.State == nil || channelID == "" {
		return ""
	}
	ch, err := a.Session.State.Channel(channelID)
	if err != nil || ch == nil {
		return ""
	}
	return ch.Name
}

// RoleName returns the cached role name for roleID in guildID, or empty string if unavailable.
func (a *SessionAdapter) RoleName(guildID, roleID string) string {
	if a == nil || a.Session == nil || a.Session.State == nil || guildID == "" || roleID == "" {
		return ""
	}
	role, err := a.Session.State.Role(guildID, roleID)
	if err != nil || role == nil {
		return ""
	}
	return role.Name
}

// InteractionRespond sends a response to a Discord interaction.
func (a *SessionAdapter) InteractionRespond(i *discordgo.Interaction, resp *discordgo.InteractionResponse) error {
	if a == nil || a.Session == nil {
		return errNilSession
	}
	return a.Session.InteractionRespond(i, resp)
}

// InteractionResponseEdit edits the deferred or existing response to a Discord interaction.
func (a *SessionAdapter) InteractionResponseEdit(i *discordgo.Interaction, newresp *discordgo.WebhookEdit) (*discordgo.Message, error) {
	if a == nil || a.Session == nil {
		return nil, errNilSession
	}
	return a.Session.InteractionResponseEdit(i, newresp)
}

// FollowupMessageCreate creates a followup message for a Discord interaction.
func (a *SessionAdapter) FollowupMessageCreate(i *discordgo.Interaction, wait bool, data *discordgo.WebhookParams) (*discordgo.Message, error) {
	if a == nil || a.Session == nil {
		return nil, errNilSession
	}
	return a.Session.FollowupMessageCreate(i, wait, data)
}

// ChannelMessageSend sends a plain-text message to channelID.
func (a *SessionAdapter) ChannelMessageSend(channelID, content string) (*discordgo.Message, error) {
	if a == nil || a.Session == nil {
		return nil, errNilSession
	}
	return a.Session.ChannelMessageSend(channelID, content)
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

// GuildBanDelete removes userID's ban from guildID.
func (a *SessionAdapter) GuildBanDelete(guildID, userID string) error {
	if a == nil || a.Session == nil {
		return errNilSession
	}
	return a.Session.GuildBanDelete(guildID, userID)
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

// MemberHasRole reports whether userID holds roleID in guildID, checking State cache before REST.
func (a *SessionAdapter) MemberHasRole(guildID, userID, roleID string) (bool, error) {
	if a == nil || a.Session == nil {
		return false, errNilSession
	}
	if a.Session.State != nil {
		if member, err := a.Session.State.Member(guildID, userID); err == nil && member != nil {
			return slices.Contains(member.Roles, roleID), nil
		}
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

func (a *SessionAdapter) resolveGuild(guildID string) (*discordgo.Guild, error) {
	if a == nil || a.Session == nil {
		return nil, errNilSession
	}
	if guildID == "" {
		return nil, errors.New("guild ID is required")
	}
	if a.Session.State != nil {
		if g, err := a.Session.State.Guild(guildID); err == nil && g != nil && g.OwnerID != "" && len(g.Roles) > 0 {
			return g, nil
		}
	}
	return a.Session.Guild(guildID)
}

func (a *SessionAdapter) resolveMember(guildID, userID string) (*discordgo.Member, error) {
	if a == nil || a.Session == nil {
		return nil, errNilSession
	}
	if guildID == "" || userID == "" {
		return nil, errors.New("guild ID and user ID are required")
	}
	if a.Session.State != nil {
		if m, err := a.Session.State.Member(guildID, userID); err == nil && m != nil {
			return m, nil
		}
	}
	return a.Session.GuildMember(guildID, userID)
}

// GuildOwnerID returns the owner user ID of guildID.
func (a *SessionAdapter) GuildOwnerID(guildID string) (string, error) {
	g, err := a.resolveGuild(guildID)
	if err != nil {
		return "", err
	}
	return g.OwnerID, nil
}

// MemberHighestRolePosition returns the highest role position and whether the member holds Administrator.
func (a *SessionAdapter) MemberHighestRolePosition(guildID, userID string) (int, bool, error) {
	g, err := a.resolveGuild(guildID)
	if err != nil {
		return 0, false, err
	}
	m, err := a.resolveMember(guildID, userID)
	if err != nil {
		return 0, false, err
	}

	roleMap := make(map[string]*discordgo.Role, len(g.Roles))
	for _, r := range g.Roles {
		if r != nil {
			roleMap[r.ID] = r
		}
	}

	isAdmin := userID == g.OwnerID || (m.Permissions&discordgo.PermissionAdministrator) == discordgo.PermissionAdministrator
	highest := 0
	if r, ok := roleMap[guildID]; ok {
		highest = r.Position
		if (r.Permissions & discordgo.PermissionAdministrator) == discordgo.PermissionAdministrator {
			isAdmin = true
		}
	}
	for _, rid := range m.Roles {
		if r, ok := roleMap[rid]; ok {
			if r.Position > highest {
				highest = r.Position
			}
			if (r.Permissions & discordgo.PermissionAdministrator) == discordgo.PermissionAdministrator {
				isAdmin = true
			}
		}
	}
	return highest, isAdmin, nil
}

// GuildMemberPermissions computes guild-wide permissions for userID in guildID (excluding channel overwrites).
func (a *SessionAdapter) GuildMemberPermissions(guildID, userID string) (int64, error) {
	g, err := a.resolveGuild(guildID)
	if err != nil {
		return 0, err
	}
	if userID == g.OwnerID {
		return discordgo.PermissionAll, nil
	}
	m, err := a.resolveMember(guildID, userID)
	if err != nil {
		return 0, err
	}

	roleMap := make(map[string]*discordgo.Role, len(g.Roles))
	for _, r := range g.Roles {
		if r != nil {
			roleMap[r.ID] = r
		}
	}

	var perms int64
	if everyone, ok := roleMap[guildID]; ok {
		perms |= everyone.Permissions
	}
	for _, rid := range m.Roles {
		if r, ok := roleMap[rid]; ok {
			perms |= r.Permissions
		}
	}
	if (perms & discordgo.PermissionAdministrator) == discordgo.PermissionAdministrator {
		return discordgo.PermissionAll, nil
	}
	return perms, nil
}

// RoleInfo returns the role metadata for roleID in guildID.
func (a *SessionAdapter) RoleInfo(guildID, roleID string) (*discordgo.Role, error) {
	if a == nil || a.Session == nil {
		return nil, errNilSession
	}
	if guildID == "" || roleID == "" {
		return nil, errors.New("guild ID and role ID are required")
	}
	if a.Session.State != nil {
		if r, err := a.Session.State.Role(guildID, roleID); err == nil && r != nil {
			return r, nil
		}
	}
	roles, err := a.Session.GuildRoles(guildID)
	if err != nil {
		return nil, err
	}
	for _, r := range roles {
		if r != nil && r.ID == roleID {
			return r, nil
		}
	}
	return nil, errors.New("role not found")
}

// ChannelGuildID returns the guild ID owning channelID.
func (a *SessionAdapter) ChannelGuildID(channelID string) (string, error) {
	if a == nil || a.Session == nil {
		return "", errNilSession
	}
	if channelID == "" {
		return "", errors.New("channel ID is required")
	}
	if a.Session.State != nil {
		if ch, err := a.Session.State.Channel(channelID); err == nil && ch != nil {
			return ch.GuildID, nil
		}
	}
	ch, err := a.Session.Channel(channelID)
	if err != nil {
		return "", err
	}
	if ch == nil {
		return "", errors.New("channel not found")
	}
	return ch.GuildID, nil
}

// UserChannelPermissions returns userID's effective permissions in channelID.
func (a *SessionAdapter) UserChannelPermissions(userID, channelID string) (int64, error) {
	if a == nil || a.Session == nil {
		return 0, errNilSession
	}
	if a.Session.State != nil {
		if perms, err := a.Session.State.UserChannelPermissions(userID, channelID); err == nil {
			return perms, nil
		}
	}
	return a.Session.UserChannelPermissions(userID, channelID)
}
