package onboarding

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"strings"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/store"
	"github.com/bwmarrin/discordgo"
)

const (
	roleTogglePrefix      = "role_toggle:"
	defaultWelcomeMessage = "Welcome {user} to {server}!"
	defaultRoleMenuTitle  = "Role Menu"
	maxButtonsPerRow      = 5
	maxRoleMenuButtons    = 25
)

var (
	errNoRolesProvided  = errors.New("at least one role ID or mention is required")
	errTooManyRoles     = errors.New("a role menu supports at most 25 roles")
	errMissingRoleID    = errors.New("invalid role button")
	errMissingGuildUser = errors.New("unable to identify guild or user")
)

// Service implements onboarding workflows: welcome messages, autorole, and button role menus.
type Service struct {
	guilds *store.GuildRepo
	logger *slog.Logger
}

// NewService creates an onboarding Service backed by guilds and logger.
func NewService(guilds *store.GuildRepo, logger *slog.Logger) *Service {
	if logger == nil {
		logger = slog.Default()
	}
	return &Service{
		guilds: guilds,
		logger: logger,
	}
}

// SetWelcome configures or clears the welcome channel and message while preserving other guild settings.
func (s *Service) SetWelcome(ctx context.Context, guildID, channelID, message string) (string, error) {
	settings, err := s.guilds.Get(ctx, guildID)
	if err != nil {
		return "", fmt.Errorf("failed to load guild settings: %w", err)
	}

	if channelID == "" {
		settings.WelcomeChannelID = ""
		settings.WelcomeMessage = ""
		if err := s.guilds.Upsert(ctx, settings); err != nil {
			return "", fmt.Errorf("failed to save welcome settings: %w", err)
		}
		return "Welcome messages disabled.", nil
	}

	msg := strings.TrimSpace(message)
	if msg == "" {
		msg = defaultWelcomeMessage
	}

	settings.WelcomeChannelID = channelID
	settings.WelcomeMessage = msg
	if err := s.guilds.Upsert(ctx, settings); err != nil {
		return "", fmt.Errorf("failed to save welcome settings: %w", err)
	}

	return fmt.Sprintf("Welcome channel set to <#%s>.", channelID), nil
}

// SetAutorole configures or clears the autorole ID while preserving other guild settings.
func (s *Service) SetAutorole(ctx context.Context, guildID, roleID string) (string, error) {
	settings, err := s.guilds.Get(ctx, guildID)
	if err != nil {
		return "", fmt.Errorf("failed to load guild settings: %w", err)
	}

	settings.AutoroleID = roleID
	if err := s.guilds.Upsert(ctx, settings); err != nil {
		return "", fmt.Errorf("failed to save autorole: %w", err)
	}

	if roleID == "" {
		return "Autorole cleared.", nil
	}
	return fmt.Sprintf("Autorole set to <@&%s>.", roleID), nil
}

// CreateRoleMenu parses comma-separated role IDs/mentions and posts a button role menu to channelID.
func (s *Service) CreateRoleMenu(ctx context.Context, client bot.DiscordClient, channelID, title, rawRoles string) (string, error) {
	return s.CreateRoleMenuForGuild(ctx, client, "", channelID, title, rawRoles)
}

// CreateRoleMenuForGuild parses comma-separated role IDs/mentions and posts a themed button role menu to channelID.
func (s *Service) CreateRoleMenuForGuild(ctx context.Context, client bot.DiscordClient, guildID, channelID, title, rawRoles string) (string, error) {
	return s.CreateRoleMenuForGuildWithInvoker(ctx, client, guildID, "", channelID, title, rawRoles)
}

// CreateRoleMenuForGuildWithInvoker validates permissions and role safety before posting a button role menu.
func (s *Service) CreateRoleMenuForGuildWithInvoker(ctx context.Context, client bot.DiscordClient, guildID, invokerID, channelID, title, rawRoles string) (string, error) {
	roleIDs, err := parseRoleList(rawRoles)
	if err != nil {
		return "", err
	}
	if client != nil && guildID != "" {
		for _, roleID := range roleIDs {
			if invokerID != "" {
				if err := bot.ValidateAssignableRole(client, guildID, invokerID, roleID); err != nil {
					return "", err
				}
			} else if err := validateRoleSafety(client, guildID, roleID); err != nil {
				return "", err
			}
		}
		if botID := client.BotUserID(); botID != "" && channelID != "" {
			if perms, err := client.UserChannelPermissions(botID, channelID); err == nil {
				need := int64(discordgo.PermissionViewChannel | discordgo.PermissionSendMessages | discordgo.PermissionEmbedLinks)
				if (perms & need) != need {
					return "", errors.New("bot lacks View Channel, Send Messages, or Embed Links permission in this channel")
				}
			}
		}
	}

	var theme store.GuildSettings
	if s.guilds != nil && guildID != "" {
		if loaded, err := s.guilds.Get(ctx, guildID); err == nil {
			theme = loaded
		}
	}

	menuTitle := strings.TrimSpace(title)
	if menuTitle == "" {
		menuTitle = defaultRoleMenuTitle
	}
	menuTitle = bot.TruncateRunes(menuTitle, 256)

	var desc strings.Builder
	desc.WriteString("Click a button below to add or remove a role.\n")

	var rows []discordgo.MessageComponent
	for start := 0; start < len(roleIDs); start += maxButtonsPerRow {
		end := min(start+maxButtonsPerRow, len(roleIDs))
		buttons := make([]discordgo.MessageComponent, 0, end-start)
		for _, roleID := range roleIDs[start:end] {
			fmt.Fprintf(&desc, "\n• <@&%s>", roleID)
			buttons = append(buttons, discordgo.Button{
				Label:    bot.TruncateRunes(fmt.Sprintf("Role %s", roleID), 80),
				Style:    discordgo.PrimaryButton,
				CustomID: roleTogglePrefix + roleID,
			})
		}
		rows = append(rows, discordgo.ActionsRow{Components: buttons})
	}

	embed := &discordgo.MessageEmbed{
		Title:       menuTitle,
		Description: bot.TruncateRunes(desc.String(), 4096),
	}
	bot.ApplyGuildTheme(embed, theme.EmbedColor, theme.EmbedFooter, bot.DefaultEmbedColor)

	msg := &discordgo.MessageSend{
		Embeds:     []*discordgo.MessageEmbed{embed},
		Components: rows,
	}

	if _, err := client.ChannelMessageSendComplex(channelID, msg); err != nil {
		return "", fmt.Errorf("failed to post role menu: %w", err)
	}
	return "Role menu posted.", nil
}

// HandleMemberAdd sends a welcome embed and assigns autorole when configured for the guild.
func (s *Service) HandleMemberAdd(ctx context.Context, client bot.DiscordClient, m *discordgo.GuildMemberAdd) {
	if s == nil || s.guilds == nil || client == nil || m == nil || m.Member == nil || m.User == nil || m.GuildID == "" {
		return
	}

	settings, err := s.guilds.Get(ctx, m.GuildID)
	if err != nil {
		s.logger.Error("failed to load guild settings on member add", "guild_id", m.GuildID, "error", err)
		return
	}

	if settings.WelcomeChannelID != "" {
		tmpl := strings.TrimSpace(settings.WelcomeMessage)
		if tmpl == "" {
			tmpl = defaultWelcomeMessage
		}
		guildName := client.GuildName(m.GuildID)
		if guildName == "" {
			guildName = m.GuildID
		}
		rendered := strings.NewReplacer(
			"{user}", fmt.Sprintf("<@%s>", m.User.ID),
			"{server}", guildName,
		).Replace(tmpl)

		title := strings.TrimSpace(settings.WelcomeTitle)
		if title == "" {
			title = "Welcome!"
		}
		embed := &discordgo.MessageEmbed{
			Title:       title,
			Description: rendered,
		}
		bot.ApplyGuildTheme(embed, settings.EmbedColor, settings.EmbedFooter, bot.DefaultEmbedColor)
		if _, err := client.ChannelMessageSendEmbed(settings.WelcomeChannelID, embed); err != nil {
			s.logger.Error("failed to send welcome embed", "guild_id", m.GuildID, "channel_id", settings.WelcomeChannelID, "error", err)
		}
	}

	if settings.AutoroleID != "" {
		if err := client.GuildMemberRoleAdd(m.GuildID, m.User.ID, settings.AutoroleID); err != nil {
			s.logger.Error("failed to assign autorole", "guild_id", m.GuildID, "user_id", m.User.ID, "role_id", settings.AutoroleID, "error", err)
		}
	}
}

// HandleRoleToggle toggles the role encoded in a role_toggle:<roleID> button interaction.
func (s *Service) HandleRoleToggle(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
	_ = ctx
	if client == nil || i == nil || i.Interaction == nil {
		return
	}

	userID := invokerID(i)
	if i.GuildID == "" || userID == "" {
		bot.ReplyEphemeral(client, i.Interaction, errMissingGuildUser.Error())
		return
	}

	customID := i.MessageComponentData().CustomID
	roleID := strings.TrimPrefix(customID, roleTogglePrefix)
	if !bot.IsValidSnowflake(roleID) || roleID == i.GuildID {
		bot.ReplyEphemeral(client, i.Interaction, errMissingRoleID.Error())
		return
	}
	if i.Message != nil && !messageHasButtonCustomID(i.Message, customID) {
		bot.ReplyEphemeral(client, i.Interaction, "This role button is no longer valid.")
		return
	}
	if err := validateRoleSafety(client, i.GuildID, roleID); err != nil {
		bot.ReplyEphemeral(client, i.Interaction, "This role cannot be self-assigned.")
		return
	}

	hasRole, err := client.MemberHasRole(i.GuildID, userID, roleID)
	if err != nil {
		s.logger.Error("failed to check member role", "guild_id", i.GuildID, "user_id", userID, "role_id", roleID, "error", err)
		bot.ReplyEphemeral(client, i.Interaction, "Failed to verify your roles. Please try again.")
		return
	}

	if hasRole {
		if err := client.GuildMemberRoleRemove(i.GuildID, userID, roleID); err != nil {
			s.logger.Error("failed to remove role", "guild_id", i.GuildID, "user_id", userID, "role_id", roleID, "error", err)
			bot.ReplyEphemeral(client, i.Interaction, "Failed to remove role. Please check bot permissions.")
			return
		}
		bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Removed role <@&%s>.", roleID))
		return
	}

	if err := client.GuildMemberRoleAdd(i.GuildID, userID, roleID); err != nil {
		s.logger.Error("failed to add role", "guild_id", i.GuildID, "user_id", userID, "role_id", roleID, "error", err)
		bot.ReplyEphemeral(client, i.Interaction, "Failed to add role. Please check bot permissions.")
		return
	}
	bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Added role <@&%s>.", roleID))
}

func validateRoleSafety(client bot.DiscordClient, guildID, roleID string) error {
	if !bot.IsValidSnowflake(roleID) || roleID == guildID {
		return errors.New("invalid role ID")
	}
	if client == nil || guildID == "" {
		return nil
	}
	role, err := client.RoleInfo(guildID, roleID)
	if err != nil || role == nil {
		return fmt.Errorf("role <@&%s> was not found in this server", roleID)
	}
	if role.ID == guildID {
		return errors.New("cannot assign the @everyone role")
	}
	if role.Managed {
		return fmt.Errorf("role <@&%s> is managed by an integration and cannot be assigned", roleID)
	}
	if bot.IsDangerousRolePermission(role.Permissions) {
		return fmt.Errorf("role <@&%s> has privileged permissions and cannot be self-assigned", roleID)
	}
	botID := client.BotUserID()
	if botID != "" {
		if ownerID, err := client.GuildOwnerID(guildID); err == nil && botID != ownerID {
			if botPos, _, err := client.MemberHighestRolePosition(guildID, botID); err == nil && botPos <= role.Position {
				return fmt.Errorf("bot's highest role must be above <@&%s>", roleID)
			}
		}
	}
	return nil
}

func messageHasButtonCustomID(msg *discordgo.Message, customID string) bool {
	if msg == nil || customID == "" {
		return false
	}
	for _, rowComp := range msg.Components {
		row, ok := rowComp.(*discordgo.ActionsRow)
		if !ok {
			if rowVal, okVal := rowComp.(discordgo.ActionsRow); okVal {
				row = &rowVal
			} else {
				continue
			}
		}
		for _, comp := range row.Components {
			switch b := comp.(type) {
			case *discordgo.Button:
				if b != nil && b.CustomID == customID {
					return true
				}
			case discordgo.Button:
				if b.CustomID == customID {
					return true
				}
			}
		}
	}
	return false
}

func parseRoleList(raw string) ([]string, error) {
	parts := strings.Split(raw, ",")
	seen := make(map[string]struct{}, len(parts))
	roles := make([]string, 0, len(parts))

	for _, part := range parts {
		id := strings.TrimSpace(part)
		id = strings.TrimPrefix(id, "<@&")
		id = strings.TrimSuffix(id, ">")
		id = strings.TrimSpace(id)
		if id == "" {
			continue
		}
		if !bot.IsValidSnowflake(id) {
			return nil, fmt.Errorf("invalid role ID %q", id)
		}
		if _, exists := seen[id]; exists {
			continue
		}
		seen[id] = struct{}{}
		roles = append(roles, id)
	}

	if len(roles) == 0 {
		return nil, errNoRolesProvided
	}
	if len(roles) > maxRoleMenuButtons {
		return nil, errTooManyRoles
	}
	return roles, nil
}

func invokerID(i *discordgo.InteractionCreate) string {
	if i == nil || i.Interaction == nil {
		return ""
	}
	if i.Member != nil && i.Member.User != nil {
		return i.Member.User.ID
	}
	if i.User != nil {
		return i.User.ID
	}
	return ""
}
