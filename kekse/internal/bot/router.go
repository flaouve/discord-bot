package bot

import (
	"context"
	"log/slog"
	"strings"
	"sync"

	"github.com/bwmarrin/discordgo"
)

// CommandHandler handles an application slash command interaction.
type CommandHandler func(ctx context.Context, client DiscordClient, i *discordgo.InteractionCreate)

// ComponentHandler handles a message component (button/select) interaction.
type ComponentHandler func(ctx context.Context, client DiscordClient, i *discordgo.InteractionCreate)

// AutocompleteHandler handles an application command autocomplete interaction.
type AutocompleteHandler func(ctx context.Context, client DiscordClient, i *discordgo.InteractionCreate)

// ModalHandler handles a modal submit interaction.
type ModalHandler func(ctx context.Context, client DiscordClient, i *discordgo.InteractionCreate)

type commandEntry struct {
	def          *discordgo.ApplicationCommand
	requiredPerm int64
	guildOnly    bool
	handler      CommandHandler
}

type componentEntry struct {
	prefix       string
	requiredPerm int64
	guildOnly    bool
	handler      ComponentHandler
}

type modalEntry struct {
	prefix       string
	requiredPerm int64
	guildOnly    bool
	handler      ModalHandler
}

type autocompleteEntry struct {
	requiredPerm int64
	guildOnly    bool
	handler      AutocompleteHandler
}

// Router dispatches Discord interactions and member-join events to registered handlers.
type Router struct {
	mu            sync.RWMutex
	logger        *slog.Logger
	commands      map[string]commandEntry
	commandDefs   []*discordgo.ApplicationCommand
	components    []componentEntry
	modals        []modalEntry
	autocompletes map[string]autocompleteEntry
	memberAdd     []func(context.Context, DiscordClient, *discordgo.GuildMemberAdd)
}

// NewRouter creates a Router that logs diagnostics to logger (or slog.Default if nil).
func NewRouter(logger *slog.Logger) *Router {
	if logger == nil {
		logger = slog.Default()
	}
	return &Router{
		logger:        logger,
		commands:      make(map[string]commandEntry),
		autocompletes: make(map[string]autocompleteEntry),
	}
}

// RegisterCommand registers a slash command definition, its required guild permission, and its handler.
func (r *Router) RegisterCommand(def *discordgo.ApplicationCommand, requiredPerm int64, h CommandHandler) {
	if r == nil || def == nil || def.Name == "" || h == nil {
		return
	}

	guildOnly := def.Name != "help"
	if guildOnly {
		if def.DMPermission == nil {
			dmAllowed := false
			def.DMPermission = &dmAllowed
		}
		if def.Contexts == nil {
			ctxs := []discordgo.InteractionContextType{discordgo.InteractionContextGuild}
			def.Contexts = &ctxs
		}
	}

	r.mu.Lock()
	defer r.mu.Unlock()

	if _, exists := r.commands[def.Name]; !exists {
		r.commandDefs = append(r.commandDefs, def)
	} else {
		for idx, existing := range r.commandDefs {
			if existing.Name == def.Name {
				r.commandDefs[idx] = def
				break
			}
		}
	}

	r.commands[def.Name] = commandEntry{
		def:          def,
		requiredPerm: requiredPerm,
		guildOnly:    guildOnly,
		handler:      h,
	}
}

// RegisterComponent registers a guild-only component handler matched by custom ID prefix.
func (r *Router) RegisterComponent(prefix string, h ComponentHandler) {
	r.RegisterComponentWithPerm(prefix, 0, true, h)
}

// RegisterComponentWithPerm registers a component handler with optional guild-only and permission enforcement.
func (r *Router) RegisterComponentWithPerm(prefix string, requiredPerm int64, guildOnly bool, h ComponentHandler) {
	if r == nil || prefix == "" || h == nil {
		return
	}

	r.mu.Lock()
	defer r.mu.Unlock()

	for idx, existing := range r.components {
		if existing.prefix == prefix {
			r.components[idx].requiredPerm = requiredPerm
			r.components[idx].guildOnly = guildOnly
			r.components[idx].handler = h
			return
		}
	}

	r.components = append(r.components, componentEntry{
		prefix:       prefix,
		requiredPerm: requiredPerm,
		guildOnly:    guildOnly,
		handler:      h,
	})
}

// RegisterAutocomplete registers a guild-only autocomplete handler for the given command name.
func (r *Router) RegisterAutocomplete(commandName string, h AutocompleteHandler) {
	r.RegisterAutocompleteWithPerm(commandName, 0, true, h)
}

// RegisterAutocompleteWithPerm registers an autocomplete handler with guild-only and permission enforcement.
func (r *Router) RegisterAutocompleteWithPerm(commandName string, requiredPerm int64, guildOnly bool, h AutocompleteHandler) {
	if r == nil || commandName == "" || h == nil {
		return
	}

	r.mu.Lock()
	defer r.mu.Unlock()

	if r.autocompletes == nil {
		r.autocompletes = make(map[string]autocompleteEntry)
	}
	r.autocompletes[commandName] = autocompleteEntry{
		requiredPerm: requiredPerm,
		guildOnly:    guildOnly,
		handler:      h,
	}
}

// RegisterModal registers a guild-only modal submit handler matched by custom ID prefix.
func (r *Router) RegisterModal(prefix string, h ModalHandler) {
	r.RegisterModalWithPerm(prefix, 0, true, h)
}

// RegisterModalWithPerm registers a modal submit handler with guild-only and permission enforcement.
func (r *Router) RegisterModalWithPerm(prefix string, requiredPerm int64, guildOnly bool, h ModalHandler) {
	if r == nil || prefix == "" || h == nil {
		return
	}

	r.mu.Lock()
	defer r.mu.Unlock()

	for idx, existing := range r.modals {
		if existing.prefix == prefix {
			r.modals[idx].requiredPerm = requiredPerm
			r.modals[idx].guildOnly = guildOnly
			r.modals[idx].handler = h
			return
		}
	}

	r.modals = append(r.modals, modalEntry{
		prefix:       prefix,
		requiredPerm: requiredPerm,
		guildOnly:    guildOnly,
		handler:      h,
	})
}

// RegisterMemberAdd registers a handler invoked on GuildMemberAdd events.
func (r *Router) RegisterMemberAdd(h func(context.Context, DiscordClient, *discordgo.GuildMemberAdd)) {
	if r == nil || h == nil {
		return
	}

	r.mu.Lock()
	defer r.mu.Unlock()

	r.memberAdd = append(r.memberAdd, h)
}

// Commands returns all registered application command definitions in registration order.
func (r *Router) Commands() []*discordgo.ApplicationCommand {
	if r == nil {
		return nil
	}

	r.mu.RLock()
	defer r.mu.RUnlock()

	out := make([]*discordgo.ApplicationCommand, len(r.commandDefs))
	copy(out, r.commandDefs)
	return out
}

// HandleInteraction routes command and component interactions, enforcing guild context and permissions.
func (r *Router) HandleInteraction(ctx context.Context, client DiscordClient, i *discordgo.InteractionCreate) {
	if r == nil || i == nil || i.Interaction == nil {
		return
	}
	defer func() {
		if rec := recover(); rec != nil {
			r.logger.Error("panic recovered in interaction handler", "panic", rec, "type", i.Type, "guild_id", i.GuildID)
		}
	}()

	switch i.Type {
	case discordgo.InteractionApplicationCommand:
		data, ok := i.Data.(discordgo.ApplicationCommandInteractionData)
		if !ok {
			return
		}

		r.mu.RLock()
		entry, ok := r.commands[data.Name]
		r.mu.RUnlock()

		if !ok {
			r.logger.Warn("unknown application command", "command", data.Name)
			ReplyEphemeral(client, i.Interaction, "Unknown command.")
			return
		}

		if entry.guildOnly && (i.GuildID == "" || i.Member == nil) {
			ReplyEphemeral(client, i.Interaction, "This command can only be used inside a server.")
			return
		}

		if entry.requiredPerm != 0 && !HasPermission(i.Member, entry.requiredPerm) {
			r.logger.Warn("command permission denied", "command", data.Name, "guild_id", i.GuildID)
			ReplyEphemeral(client, i.Interaction, "You do not have permission to use this command.")
			return
		}

		entry.handler(ctx, client, i)

	case discordgo.InteractionMessageComponent:
		data, ok := i.Data.(discordgo.MessageComponentInteractionData)
		if !ok {
			return
		}

		r.mu.RLock()
		var matched componentEntry
		var found bool
		for _, entry := range r.components {
			if strings.HasPrefix(data.CustomID, entry.prefix) {
				matched = entry
				found = true
				break
			}
		}
		r.mu.RUnlock()

		if !found || matched.handler == nil {
			r.logger.Warn("unhandled component interaction", "custom_id", data.CustomID)
			return
		}

		if matched.guildOnly && (i.GuildID == "" || i.Member == nil) {
			ReplyEphemeral(client, i.Interaction, "This interaction can only be used inside a server.")
			return
		}

		if matched.requiredPerm != 0 && !HasPermission(i.Member, matched.requiredPerm) {
			r.logger.Warn("component permission denied", "custom_id", data.CustomID, "guild_id", i.GuildID)
			ReplyEphemeral(client, i.Interaction, "You do not have permission to use this control.")
			return
		}

		matched.handler(ctx, client, i)

	case discordgo.InteractionApplicationCommandAutocomplete:
		data, ok := i.Data.(discordgo.ApplicationCommandInteractionData)
		if !ok {
			return
		}

		r.mu.RLock()
		entry, ok := r.autocompletes[data.Name]
		r.mu.RUnlock()

		if !ok || entry.handler == nil {
			return
		}

		if entry.guildOnly && (i.GuildID == "" || i.Member == nil) {
			return
		}
		if entry.requiredPerm != 0 && !HasPermission(i.Member, entry.requiredPerm) {
			return
		}

		entry.handler(ctx, client, i)

	case discordgo.InteractionModalSubmit:
		data, ok := i.Data.(discordgo.ModalSubmitInteractionData)
		if !ok {
			return
		}

		r.mu.RLock()
		var matched modalEntry
		var found bool
		for _, entry := range r.modals {
			if strings.HasPrefix(data.CustomID, entry.prefix) {
				matched = entry
				found = true
				break
			}
		}
		r.mu.RUnlock()

		if !found || matched.handler == nil {
			if r.logger != nil {
				r.logger.Warn("unhandled modal interaction", "custom_id", data.CustomID)
			}
			ReplyEphemeral(client, i.Interaction, "Unknown modal.")
			return
		}

		if matched.guildOnly && (i.GuildID == "" || i.Member == nil) {
			ReplyEphemeral(client, i.Interaction, "This form can only be submitted inside a server.")
			return
		}

		if matched.requiredPerm != 0 && !HasPermission(i.Member, matched.requiredPerm) {
			r.logger.Warn("modal permission denied", "custom_id", data.CustomID, "guild_id", i.GuildID)
			ReplyEphemeral(client, i.Interaction, "You do not have permission to submit this form.")
			return
		}

		matched.handler(ctx, client, i)
	}
}

// HandleMemberAdd dispatches a guild member join event to all registered handlers.
func (r *Router) HandleMemberAdd(ctx context.Context, client DiscordClient, m *discordgo.GuildMemberAdd) {
	if r == nil || m == nil {
		return
	}
	defer func() {
		if rec := recover(); rec != nil {
			r.logger.Error("panic recovered in member add handler", "panic", rec, "guild_id", m.GuildID)
		}
	}()

	r.mu.RLock()
	handlers := make([]func(context.Context, DiscordClient, *discordgo.GuildMemberAdd), len(r.memberAdd))
	copy(handlers, r.memberAdd)
	r.mu.RUnlock()

	for _, h := range handlers {
		h(ctx, client, m)
	}
}

// ReplyEphemeral sends an ephemeral text response to an interaction.
func ReplyEphemeral(client DiscordClient, i *discordgo.Interaction, content string) {
	if client == nil || i == nil {
		return
	}

	err := client.InteractionRespond(i, &discordgo.InteractionResponse{
		Type: discordgo.InteractionResponseChannelMessageWithSource,
		Data: &discordgo.InteractionResponseData{
			Content: content,
			Flags:   discordgo.MessageFlagsEphemeral,
		},
	})
	if err != nil {
		slog.Error("failed to send ephemeral interaction response", "error", err)
	}
}

// HasPermission reports whether member holds perm or the Administrator permission.
func HasPermission(member *discordgo.Member, perm int64) bool {
	return member != nil && ((member.Permissions&perm) == perm || (member.Permissions&discordgo.PermissionAdministrator) == discordgo.PermissionAdministrator)
}
