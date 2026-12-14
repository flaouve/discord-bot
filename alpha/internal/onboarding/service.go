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
	roleIDs, err := parseRoleList(rawRoles)
	if err != nil {
		return "", err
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

	var desc strings.Builder
	desc.WriteString("Click a button below to add or remove a role.\n")

	var rows []discordgo.MessageComponent
	for start := 0; start < len(roleIDs); start += maxButtonsPerRow {
		end := min(start+maxButtonsPerRow, len(roleIDs))
		buttons := make([]discordgo.MessageComponent, 0, end-start)
		for _, roleID := range roleIDs[start:end] {
			fmt.Fprintf(&desc, "\n• <@&%s>", roleID)
			buttons = append(buttons, discordgo.Button{
				Label:    fmt.Sprintf("Role %s", roleID),
				Style:    discordgo.PrimaryButton,
				CustomID: roleTogglePrefix + roleID,
			})
		}
		rows = append(rows, discordgo.ActionsRow{Components: buttons})
	}

	embed := &discordgo.MessageEmbed{
		Title:       menuTitle,
		Description: desc.String(),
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

	roleID := strings.TrimPrefix(i.MessageComponentData().CustomID, roleTogglePrefix)
	if roleID == "" {
		bot.ReplyEphemeral(client, i.Interaction, errMissingRoleID.Error())
		return
	}

	hasRole, err := client.MemberHasRole(i.GuildID, userID, roleID)
	if err != nil {
		s.logger.Error("failed to check member role", "guild_id", i.GuildID, "user_id", userID, "role_id", roleID, "error", err)
		bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Failed to check role: %v", err))
		return
	}

	if hasRole {
		if err := client.GuildMemberRoleRemove(i.GuildID, userID, roleID); err != nil {
			s.logger.Error("failed to remove role", "guild_id", i.GuildID, "user_id", userID, "role_id", roleID, "error", err)
			bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Failed to remove role: %v", err))
			return
		}
		bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Removed role <@&%s>.", roleID))
		return
	}

	if err := client.GuildMemberRoleAdd(i.GuildID, userID, roleID); err != nil {
		s.logger.Error("failed to add role", "guild_id", i.GuildID, "user_id", userID, "role_id", roleID, "error", err)
		bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Failed to add role: %v", err))
		return
	}
	bot.ReplyEphemeral(client, i.Interaction, fmt.Sprintf("Added role <@&%s>.", roleID))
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
