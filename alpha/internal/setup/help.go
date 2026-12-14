package setup

import (
	"context"
	"fmt"

	"github.com/bwmarrin/discordgo"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/store"
)

// Help responds ephemerally with a themed overview of Kekse's categorized commands.
func (s *Service) Help(ctx context.Context, client bot.DiscordClient, i *discordgo.InteractionCreate) {
	if client == nil || i == nil || i.Interaction == nil {
		return
	}

	var theme store.GuildSettings
	if s.guilds != nil && i.GuildID != "" {
		if loaded, err := s.guilds.Get(ctx, i.GuildID); err == nil {
			theme = loaded
		}
	}

	embed := &discordgo.MessageEmbed{
		Title:       fmt.Sprintf("%s Help", s.botName),
		Description: "Here is an overview of all available commands.",
		Fields: []*discordgo.MessageEmbedField{
			{
				Name:  "Moderation",
				Value: "`/ban` `/unban` `/kick` `/timeout` `/untimeout` `/warn` `/warnings`",
			},
			{
				Name:  "Rules",
				Value: "`/rules view` `/rules add` `/rules remove`",
			},
			{
				Name:  "Onboarding & Roles",
				Value: "`/rolemenu`",
			},
			{
				Name:  "Settings & Setup",
				Value: "`/settings` `/setup` `/embed`",
			},
			{
				Name:  "Utility",
				Value: "`/help`",
			},
		},
	}
	bot.ApplyGuildTheme(embed, theme.EmbedColor, theme.EmbedFooter, bot.DefaultEmbedColor)

	_ = client.InteractionRespond(i.Interaction, &discordgo.InteractionResponse{
		Type: discordgo.InteractionResponseChannelMessageWithSource,
		Data: &discordgo.InteractionResponseData{
			Embeds: []*discordgo.MessageEmbed{embed},
			Flags:  discordgo.MessageFlagsEphemeral,
		},
	})
}
