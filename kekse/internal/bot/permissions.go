package bot

import (
	"errors"
	"fmt"
	"log/slog"
	"strconv"

	"github.com/bwmarrin/discordgo"
)

const dangerousRolePermissions = discordgo.PermissionAdministrator |
	discordgo.PermissionManageGuild |
	discordgo.PermissionManageRoles |
	discordgo.PermissionBanMembers |
	discordgo.PermissionKickMembers |
	discordgo.PermissionManageChannels |
	discordgo.PermissionManageWebhooks |
	discordgo.PermissionMentionEveryone |
	discordgo.PermissionModerateMembers

// IsValidSnowflake reports whether id is a valid non-empty Discord snowflake integer string.
func IsValidSnowflake(id string) bool {
	if id == "" || len(id) > 20 {
		return false
	}
	v, err := strconv.ParseUint(id, 10, 64)
	return err == nil && v > 0
}

// IsDangerousRolePermission reports whether perms includes any privileged or moderation permission bit.
func IsDangerousRolePermission(perms int64) bool {
	return (perms & dangerousRolePermissions) != 0
}

// ValidateAssignableRole verifies that roleID is a valid, non-@everyone, non-managed, non-privileged role
// in guildID that both invokerID and the bot are permitted and high enough in hierarchy to manage.
func ValidateAssignableRole(client DiscordClient, guildID, invokerID, roleID string) error {
	if !IsValidSnowflake(roleID) {
		return errors.New("invalid role ID")
	}
	if guildID == "" || invokerID == "" {
		return errors.New("guild and user context are required")
	}
	if roleID == guildID {
		return errors.New("cannot assign the @everyone role")
	}
	if client == nil {
		return errors.New("discord client is unavailable")
	}

	invokerPerms, err := client.GuildMemberPermissions(guildID, invokerID)
	if err != nil {
		return fmt.Errorf("failed to verify your server permissions: %w", err)
	}
	if (invokerPerms&discordgo.PermissionManageRoles) != discordgo.PermissionManageRoles &&
		(invokerPerms&discordgo.PermissionAdministrator) != discordgo.PermissionAdministrator {
		return errors.New("you need server-wide Manage Roles permission to configure roles")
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
	if IsDangerousRolePermission(role.Permissions) {
		return fmt.Errorf("role <@&%s> has privileged permissions and cannot be self-assigned or auto-assigned", roleID)
	}

	ownerID, err := client.GuildOwnerID(guildID)
	if err != nil {
		return fmt.Errorf("failed to verify server owner: %w", err)
	}
	if invokerID != ownerID {
		invokerPos, _, err := client.MemberHighestRolePosition(guildID, invokerID)
		if err != nil {
			return fmt.Errorf("failed to verify your role hierarchy: %w", err)
		}
		if invokerPos <= role.Position {
			return fmt.Errorf("your highest role must be above <@&%s>", roleID)
		}
	}

	botID := client.BotUserID()
	if botID != "" {
		botPerms, err := client.GuildMemberPermissions(guildID, botID)
		if err != nil {
			return fmt.Errorf("failed to verify bot permissions: %w", err)
		}
		if (botPerms&discordgo.PermissionManageRoles) != discordgo.PermissionManageRoles &&
			(botPerms&discordgo.PermissionAdministrator) != discordgo.PermissionAdministrator {
			return errors.New("bot lacks Manage Roles permission")
		}
		if botID != ownerID {
			botPos, _, err := client.MemberHighestRolePosition(guildID, botID)
			if err != nil {
				return fmt.Errorf("failed to verify bot role hierarchy: %w", err)
			}
			if botPos <= role.Position {
				return fmt.Errorf("bot's highest role must be above <@&%s>", roleID)
			}
		}
	}

	return nil
}

// InvokerID extracts the user ID from a guild or DM interaction.
func InvokerID(i *discordgo.InteractionCreate) string {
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

// DeferEphemeral sends a deferred ephemeral thinking ACK within Discord's 3-second window.
func DeferEphemeral(client DiscordClient, i *discordgo.Interaction) bool {
	if client == nil || i == nil {
		return false
	}
	err := client.InteractionRespond(i, &discordgo.InteractionResponse{
		Type: discordgo.InteractionResponseDeferredChannelMessageWithSource,
		Data: &discordgo.InteractionResponseData{
			Flags: discordgo.MessageFlagsEphemeral,
		},
	})
	if err != nil {
		slog.Error("failed to defer ephemeral interaction response", "error", err)
		return false
	}
	return true
}

// EditReply edits a previously deferred interaction response with plain text content.
func EditReply(client DiscordClient, i *discordgo.Interaction, content string) {
	if client == nil || i == nil {
		return
	}
	if _, err := client.InteractionResponseEdit(i, &discordgo.WebhookEdit{
		Content: &content,
	}); err != nil {
		slog.Error("failed to edit interaction response", "error", err)
	}
}

// ReplyOrEdit sends an ephemeral reply or edits a deferred response depending on deferred.
func ReplyOrEdit(client DiscordClient, i *discordgo.Interaction, deferred bool, content string) {
	if deferred {
		EditReply(client, i, content)
		return
	}
	ReplyEphemeral(client, i, content)
}
