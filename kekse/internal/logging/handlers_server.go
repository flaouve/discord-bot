package logging

import (
	"context"
	"fmt"
	"slices"
	"sort"
	"strconv"
	"strings"
	"time"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/store"
	"github.com/bwmarrin/discordgo"
)

// --- Server, Channel, Thread, Role, Invite, Expression, Scheduled Event, AutoMod, Webhook & Integration Handlers ---

// OnGuildUpdate diffs server settings against StateCache (silently seeding on cache miss).
func (s *Service) OnGuildUpdate(ctx context.Context, client bot.DiscordClient, g *discordgo.GuildUpdate) {
	if s == nil || s.cache == nil || g == nil || g.Guild == nil || g.ID == "" {
		return
	}

	newSnap := snapshotFromGuild(g.Guild)
	oldSnap, ok := s.cache.GetGuild(g.ID)
	s.cache.SetGuild(g.ID, newSnap)
	if !ok {
		return
	}

	var changes []string
	if oldSnap.Name != newSnap.Name {
		changes = append(changes, fmt.Sprintf("Name: %q -> %q", oldSnap.Name, newSnap.Name))
	}
	if oldSnap.Icon != newSnap.Icon {
		changes = append(changes, fmt.Sprintf("Icon: %s -> %s", valueOrNone(oldSnap.Icon), valueOrNone(newSnap.Icon)))
	}
	if oldSnap.Banner != newSnap.Banner {
		changes = append(changes, fmt.Sprintf("Banner: %s -> %s", valueOrNone(oldSnap.Banner), valueOrNone(newSnap.Banner)))
	}
	if oldSnap.OwnerID != newSnap.OwnerID {
		changes = append(changes, fmt.Sprintf("Owner: <@%s> -> <@%s>", oldSnap.OwnerID, newSnap.OwnerID))
	}
	if oldSnap.AfkChannelID != newSnap.AfkChannelID {
		changes = append(changes, fmt.Sprintf("AFK Channel: %s -> %s", formatOptionalChannel(oldSnap.AfkChannelID), formatOptionalChannel(newSnap.AfkChannelID)))
	}
	if oldSnap.AfkTimeout != newSnap.AfkTimeout {
		changes = append(changes, fmt.Sprintf("AFK Timeout: %ds -> %ds", oldSnap.AfkTimeout, newSnap.AfkTimeout))
	}
	if oldSnap.SystemChannelID != newSnap.SystemChannelID {
		changes = append(changes, fmt.Sprintf("System Channel: %s -> %s", formatOptionalChannel(oldSnap.SystemChannelID), formatOptionalChannel(newSnap.SystemChannelID)))
	}
	if oldSnap.RulesChannelID != newSnap.RulesChannelID {
		changes = append(changes, fmt.Sprintf("Rules Channel: %s -> %s", formatOptionalChannel(oldSnap.RulesChannelID), formatOptionalChannel(newSnap.RulesChannelID)))
	}
	if oldSnap.VerificationLevel != newSnap.VerificationLevel {
		changes = append(changes, fmt.Sprintf("Verification Level: %d -> %d", oldSnap.VerificationLevel, newSnap.VerificationLevel))
	}
	if oldSnap.ExplicitContentFilter != newSnap.ExplicitContentFilter {
		changes = append(changes, fmt.Sprintf("Explicit Content Filter: %d -> %d", oldSnap.ExplicitContentFilter, newSnap.ExplicitContentFilter))
	}
	if oldSnap.VanityURLCode != newSnap.VanityURLCode {
		changes = append(changes, fmt.Sprintf("Vanity URL: %s -> %s", valueOrNone(oldSnap.VanityURLCode), valueOrNone(newSnap.VanityURLCode)))
	}
	if oldSnap.Description != newSnap.Description {
		changes = append(changes, fmt.Sprintf("Description: %s -> %s", valueOrNone(oldSnap.Description), valueOrNone(newSnap.Description)))
	}
	if oldSnap.NSFWLevel != newSnap.NSFWLevel {
		changes = append(changes, fmt.Sprintf("NSFW Level: %d -> %d", oldSnap.NSFWLevel, newSnap.NSFWLevel))
	}

	if len(changes) == 0 {
		return
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   g.ID,
		EventType: store.LogEventServerUpdate,
		Title:     "Server Updated",
		Fields: []LogField{
			{Name: "Server", Value: newSnap.Name, Inline: true},
			{Name: "Changes", Value: strings.Join(changes, "\n"), Inline: false},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnChannelCreate caches the created channel and logs channel_create (ignoring DMs).
func (s *Service) OnChannelCreate(ctx context.Context, client bot.DiscordClient, c *discordgo.ChannelCreate) {
	if s == nil || s.cache == nil || c == nil || c.Channel == nil || c.GuildID == "" || c.ID == "" {
		return
	}
	s.cache.SetChannel(snapshotFromChannel(c.Channel))
	s.dispatch(ctx, client, LogEntry{
		GuildID:   c.GuildID,
		EventType: store.LogEventChannelCreate,
		Title:     "Channel Created",
		Fields: []LogField{
			{Name: "Channel", Value: fmt.Sprintf("<#%s> (#%s)", c.ID, c.Name), Inline: true},
			{Name: "Type", Value: channelTypeLabel(c.Type), Inline: true},
			{Name: "Channel ID", Value: c.ID, Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnChannelUpdate diffs channel changes against StateCache / BeforeUpdate (seeding on miss).
func (s *Service) OnChannelUpdate(ctx context.Context, client bot.DiscordClient, c *discordgo.ChannelUpdate) {
	if s == nil || s.cache == nil || c == nil || c.Channel == nil || c.GuildID == "" || c.ID == "" {
		return
	}

	newSnap := snapshotFromChannel(c.Channel)
	oldSnap, ok := s.cache.GetChannel(c.ID)
	if !ok && c.BeforeUpdate != nil {
		oldSnap = snapshotFromChannel(c.BeforeUpdate)
		ok = true
	}
	s.cache.SetChannel(newSnap)
	if !ok {
		return
	}

	var changes []string
	if oldSnap.Name != newSnap.Name {
		changes = append(changes, fmt.Sprintf("Name: #%s -> #%s", oldSnap.Name, newSnap.Name))
	}
	if oldSnap.Topic != newSnap.Topic {
		changes = append(changes, fmt.Sprintf("Topic: %s -> %s", valueOrNone(oldSnap.Topic), valueOrNone(newSnap.Topic)))
	}
	if oldSnap.NSFW != newSnap.NSFW {
		changes = append(changes, fmt.Sprintf("NSFW: %t -> %t", oldSnap.NSFW, newSnap.NSFW))
	}
	if oldSnap.RateLimitPerUser != newSnap.RateLimitPerUser {
		changes = append(changes, fmt.Sprintf("Slowmode: %ds -> %ds", oldSnap.RateLimitPerUser, newSnap.RateLimitPerUser))
	}
	if oldSnap.Bitrate != newSnap.Bitrate {
		changes = append(changes, fmt.Sprintf("Bitrate: %d -> %d", oldSnap.Bitrate, newSnap.Bitrate))
	}
	if oldSnap.UserLimit != newSnap.UserLimit {
		changes = append(changes, fmt.Sprintf("User Limit: %d -> %d", oldSnap.UserLimit, newSnap.UserLimit))
	}
	if oldSnap.ParentID != newSnap.ParentID {
		changes = append(changes, fmt.Sprintf("Category: %s -> %s", formatOptionalChannel(oldSnap.ParentID), formatOptionalChannel(newSnap.ParentID)))
	}
	if !slices.Equal(oldSnap.PermissionOverwrites, newSnap.PermissionOverwrites) {
		changes = append(changes, fmt.Sprintf("Permission Overwrites: %d -> %d", len(oldSnap.PermissionOverwrites), len(newSnap.PermissionOverwrites)))
	}

	if len(changes) == 0 {
		return
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   c.GuildID,
		EventType: store.LogEventChannelUpdate,
		Title:     "Channel Updated",
		Fields: []LogField{
			{Name: "Channel", Value: fmt.Sprintf("<#%s> (#%s)", c.ID, c.Name), Inline: true},
			{Name: "Changes", Value: strings.Join(changes, "\n"), Inline: false},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnChannelDelete removes the channel from cache and logs channel_delete (ignoring DMs).
func (s *Service) OnChannelDelete(ctx context.Context, client bot.DiscordClient, c *discordgo.ChannelDelete) {
	if s == nil || s.cache == nil || c == nil || c.Channel == nil || c.GuildID == "" || c.ID == "" {
		return
	}
	s.cache.PopChannel(c.ID)
	s.dispatch(ctx, client, LogEntry{
		GuildID:   c.GuildID,
		EventType: store.LogEventChannelDelete,
		Title:     "Channel Deleted",
		Fields: []LogField{
			{Name: "Channel", Value: "#" + c.Name, Inline: true},
			{Name: "Type", Value: channelTypeLabel(c.Type), Inline: true},
			{Name: "Channel ID", Value: c.ID, Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnThreadCreate caches the created thread and logs thread_create.
func (s *Service) OnThreadCreate(ctx context.Context, client bot.DiscordClient, t *discordgo.ThreadCreate) {
	if s == nil || s.cache == nil || t == nil || t.Channel == nil || t.GuildID == "" || t.ID == "" {
		return
	}
	s.cache.SetChannel(snapshotFromChannel(t.Channel))
	s.dispatch(ctx, client, LogEntry{
		GuildID:   t.GuildID,
		EventType: store.LogEventThreadCreate,
		Title:     "Thread Created",
		Fields: []LogField{
			{Name: "Thread", Value: fmt.Sprintf("<#%s> (%s)", t.ID, valueOrNone(t.Name)), Inline: true},
			{Name: "Parent", Value: formatOptionalChannel(t.ParentID), Inline: true},
			{Name: "Thread ID", Value: t.ID, Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnThreadUpdate diffs thread changes against StateCache / BeforeUpdate (seeding silently on miss).
func (s *Service) OnThreadUpdate(ctx context.Context, client bot.DiscordClient, t *discordgo.ThreadUpdate) {
	if s == nil || s.cache == nil || t == nil || t.Channel == nil || t.GuildID == "" || t.ID == "" {
		return
	}

	newSnap := snapshotFromChannel(t.Channel)
	oldSnap, ok := s.cache.GetChannel(t.ID)
	if !ok && t.BeforeUpdate != nil {
		oldSnap = snapshotFromChannel(t.BeforeUpdate)
		ok = true
	}
	s.cache.SetChannel(newSnap)
	if !ok {
		return
	}

	var changes []string
	if oldSnap.Name != newSnap.Name {
		changes = append(changes, fmt.Sprintf("Name: %q -> %q", oldSnap.Name, newSnap.Name))
	}
	if oldSnap.Archived != newSnap.Archived {
		changes = append(changes, fmt.Sprintf("Archived: %t -> %t", oldSnap.Archived, newSnap.Archived))
	}
	if oldSnap.Locked != newSnap.Locked {
		changes = append(changes, fmt.Sprintf("Locked: %t -> %t", oldSnap.Locked, newSnap.Locked))
	}
	if oldSnap.AutoArchiveDuration != newSnap.AutoArchiveDuration {
		changes = append(changes, fmt.Sprintf("Auto Archive: %dm -> %dm", oldSnap.AutoArchiveDuration, newSnap.AutoArchiveDuration))
	}
	if oldSnap.Invitable != newSnap.Invitable {
		changes = append(changes, fmt.Sprintf("Invitable: %t -> %t", oldSnap.Invitable, newSnap.Invitable))
	}
	if oldSnap.RateLimitPerUser != newSnap.RateLimitPerUser {
		changes = append(changes, fmt.Sprintf("Slowmode: %ds -> %ds", oldSnap.RateLimitPerUser, newSnap.RateLimitPerUser))
	}
	if !slices.Equal(oldSnap.AppliedTags, newSnap.AppliedTags) {
		changes = append(changes, fmt.Sprintf("Applied Tags: %d -> %d", len(oldSnap.AppliedTags), len(newSnap.AppliedTags)))
	}

	if len(changes) == 0 {
		return
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   t.GuildID,
		EventType: store.LogEventThreadUpdate,
		Title:     "Thread Updated",
		Fields: []LogField{
			{Name: "Thread", Value: fmt.Sprintf("<#%s> (%s)", t.ID, valueOrNone(t.Name)), Inline: true},
			{Name: "Changes", Value: strings.Join(changes, "\n"), Inline: false},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnThreadDelete pops the cached thread and logs thread_delete using cached metadata when omitted.
func (s *Service) OnThreadDelete(ctx context.Context, client bot.DiscordClient, t *discordgo.ThreadDelete) {
	if s == nil || s.cache == nil || t == nil || t.Channel == nil || t.GuildID == "" || t.ID == "" {
		return
	}
	cached, ok := s.cache.PopChannel(t.ID)
	name := t.Name
	if name == "" && ok {
		name = cached.Name
	}
	parentID := firstNonEmpty(t.ParentID, cached.ParentID)

	s.dispatch(ctx, client, LogEntry{
		GuildID:   t.GuildID,
		EventType: store.LogEventThreadDelete,
		Title:     "Thread Deleted",
		Fields: []LogField{
			{Name: "Thread", Value: valueOrNone(name), Inline: true},
			{Name: "Parent", Value: formatOptionalChannel(parentID), Inline: true},
			{Name: "Thread ID", Value: t.ID, Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnThreadMembersUpdate logs thread_members_update events.
func (s *Service) OnThreadMembersUpdate(ctx context.Context, client bot.DiscordClient, t *discordgo.ThreadMembersUpdate) {
	if s == nil || t == nil || t.GuildID == "" || t.ID == "" {
		return
	}

	var added []string
	for _, m := range t.AddedMembers {
		uid := ""
		if m.ThreadMember != nil && m.ThreadMember.UserID != "" {
			uid = m.ThreadMember.UserID
		} else if m.Member != nil && m.Member.User != nil {
			uid = m.Member.User.ID
		}
		if uid != "" {
			added = append(added, "<@"+uid+">")
		}
	}
	var removed []string
	for _, uid := range t.RemovedMembers {
		if uid != "" {
			removed = append(removed, "<@"+uid+">")
		}
	}

	fields := []LogField{
		{Name: "Thread", Value: formatChannelRef(client, t.ID), Inline: true},
		{Name: "Member Count", Value: strconv.Itoa(t.MemberCount), Inline: true},
	}
	if len(added) > 0 {
		fields = append(fields, LogField{Name: "Added", Value: strings.Join(added, ", "), Inline: false})
	}
	if len(removed) > 0 {
		fields = append(fields, LogField{Name: "Removed", Value: strings.Join(removed, ", "), Inline: false})
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   t.GuildID,
		EventType: store.LogEventThreadMembersUpdate,
		Title:     "Thread Members Updated",
		Fields:    fields,
		Timestamp: time.Now().UTC(),
	})
}

// OnThreadMemberUpdate logs thread_member_update events.
func (s *Service) OnThreadMemberUpdate(ctx context.Context, client bot.DiscordClient, t *discordgo.ThreadMemberUpdate) {
	if s == nil || t == nil || t.ThreadMember == nil || t.GuildID == "" || t.ID == "" {
		return
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   t.GuildID,
		EventType: store.LogEventThreadMemberUpdate,
		Title:     "Thread Member Updated",
		Fields: []LogField{
			{Name: "Thread", Value: formatChannelRef(client, t.ID), Inline: true},
			{Name: "Member", Value: formatOptionalUser(t.UserID), Inline: true},
			{Name: "Flags", Value: strconv.Itoa(t.Flags), Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnGuildRoleCreate caches the created role and logs role_create.
func (s *Service) OnGuildRoleCreate(ctx context.Context, client bot.DiscordClient, r *discordgo.GuildRoleCreate) {
	if s == nil || s.cache == nil || r == nil || r.GuildRole == nil || r.GuildID == "" || r.Role == nil || r.Role.ID == "" {
		return
	}
	s.cache.SetRole(r.GuildID, snapshotFromRole(r.Role))
	s.dispatch(ctx, client, LogEntry{
		GuildID:   r.GuildID,
		EventType: store.LogEventRoleCreate,
		Title:     "Role Created",
		Fields: []LogField{
			{Name: "Role", Value: fmt.Sprintf("<@&%s> (%s)", r.Role.ID, r.Role.Name), Inline: true},
			{Name: "Role ID", Value: r.Role.ID, Inline: true},
			{Name: "Color", Value: fmt.Sprintf("#%06X", r.Role.Color), Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnGuildRoleUpdate diffs role changes against StateCache (seeding silently on miss).
func (s *Service) OnGuildRoleUpdate(ctx context.Context, client bot.DiscordClient, r *discordgo.GuildRoleUpdate) {
	if s == nil || s.cache == nil || r == nil || r.GuildRole == nil || r.GuildID == "" || r.Role == nil || r.Role.ID == "" {
		return
	}

	newSnap := snapshotFromRole(r.Role)
	oldSnap, ok := s.cache.GetRole(r.GuildID, r.Role.ID)
	s.cache.SetRole(r.GuildID, newSnap)
	if !ok {
		return
	}

	var changes []string
	if oldSnap.Name != newSnap.Name {
		changes = append(changes, fmt.Sprintf("Name: %q -> %q", oldSnap.Name, newSnap.Name))
	}
	if oldSnap.Color != newSnap.Color {
		changes = append(changes, fmt.Sprintf("Color: #%06X -> #%06X", oldSnap.Color, newSnap.Color))
	}
	if oldSnap.Hoist != newSnap.Hoist {
		changes = append(changes, fmt.Sprintf("Hoist: %t -> %t", oldSnap.Hoist, newSnap.Hoist))
	}
	if oldSnap.Mentionable != newSnap.Mentionable {
		changes = append(changes, fmt.Sprintf("Mentionable: %t -> %t", oldSnap.Mentionable, newSnap.Mentionable))
	}
	if oldSnap.Permissions != newSnap.Permissions {
		changes = append(changes, fmt.Sprintf("Permissions: %d -> %d", oldSnap.Permissions, newSnap.Permissions))
	}
	if oldSnap.Position != newSnap.Position {
		changes = append(changes, fmt.Sprintf("Position: %d -> %d", oldSnap.Position, newSnap.Position))
	}

	if len(changes) == 0 {
		return
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   r.GuildID,
		EventType: store.LogEventRoleUpdate,
		Title:     "Role Updated",
		Fields: []LogField{
			{Name: "Role", Value: fmt.Sprintf("<@&%s> (%s)", r.Role.ID, r.Role.Name), Inline: true},
			{Name: "Changes", Value: strings.Join(changes, "\n"), Inline: false},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnGuildRoleDelete pops the cached role name and logs role_delete.
func (s *Service) OnGuildRoleDelete(ctx context.Context, client bot.DiscordClient, r *discordgo.GuildRoleDelete) {
	if s == nil || s.cache == nil || r == nil || r.GuildID == "" || r.RoleID == "" {
		return
	}

	roleName := "(unknown)"
	if old, ok := s.cache.PopRole(r.GuildID, r.RoleID); ok && old.Name != "" {
		roleName = old.Name
	} else if client != nil {
		if n := client.RoleName(r.GuildID, r.RoleID); n != "" {
			roleName = n
		}
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   r.GuildID,
		EventType: store.LogEventRoleDelete,
		Title:     "Role Deleted",
		Fields: []LogField{
			{Name: "Role", Value: roleName, Inline: true},
			{Name: "Role ID", Value: r.RoleID, Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnInviteCreate logs invite_create events.
func (s *Service) OnInviteCreate(ctx context.Context, client bot.DiscordClient, inv *discordgo.InviteCreate) {
	if s == nil || inv == nil || inv.GuildID == "" || inv.Invite == nil {
		return
	}

	inviterVal := "Unknown"
	if inv.Inviter != nil && inv.Inviter.ID != "" {
		inviterVal = formatUserRef(inv.Inviter)
	}

	maxUses := "Unlimited"
	if inv.MaxUses > 0 {
		maxUses = strconv.Itoa(inv.MaxUses)
	}
	maxAge := "Never"
	if inv.MaxAge > 0 {
		maxAge = fmt.Sprintf("%ds", inv.MaxAge)
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   inv.GuildID,
		EventType: store.LogEventInviteCreate,
		Title:     "Invite Created",
		Fields: []LogField{
			{Name: "Code", Value: inv.Code, Inline: true},
			{Name: "Channel", Value: formatChannelRef(client, inv.ChannelID), Inline: true},
			{Name: "Inviter", Value: inviterVal, Inline: true},
			{Name: "Max Uses", Value: maxUses, Inline: true},
			{Name: "Max Age", Value: maxAge, Inline: true},
			{Name: "Temporary", Value: strconv.FormatBool(inv.Temporary), Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnInviteDelete logs invite_delete events.
func (s *Service) OnInviteDelete(ctx context.Context, client bot.DiscordClient, inv *discordgo.InviteDelete) {
	if s == nil || inv == nil || inv.GuildID == "" {
		return
	}
	s.dispatch(ctx, client, LogEntry{
		GuildID:   inv.GuildID,
		EventType: store.LogEventInviteDelete,
		Title:     "Invite Deleted",
		Fields: []LogField{
			{Name: "Code", Value: inv.Code, Inline: true},
			{Name: "Channel", Value: formatChannelRef(client, inv.ChannelID), Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnGuildEmojisUpdate diffs emojis by ID against StateCache (seeding silently on miss).
func (s *Service) OnGuildEmojisUpdate(ctx context.Context, client bot.DiscordClient, e *discordgo.GuildEmojisUpdate) {
	if s == nil || s.cache == nil || e == nil || e.GuildID == "" {
		return
	}

	newMap := snapshotMapFromEmojis(e.Emojis)
	oldMap, ok := s.cache.GetEmojis(e.GuildID)
	s.cache.SetEmojis(e.GuildID, newMap)
	if !ok {
		return
	}

	var added, removed, renamed []string
	for id, ne := range newMap {
		oe, exists := oldMap[id]
		if !exists {
			added = append(added, fmt.Sprintf(":%s: (`%s`)", ne.Name, id))
		} else if oe.Name != ne.Name {
			renamed = append(renamed, fmt.Sprintf(":%s: -> :%s: (`%s`)", oe.Name, ne.Name, id))
		}
	}
	for id, oe := range oldMap {
		if _, exists := newMap[id]; !exists {
			removed = append(removed, fmt.Sprintf(":%s: (`%s`)", oe.Name, id))
		}
	}

	if len(added) == 0 && len(removed) == 0 && len(renamed) == 0 {
		return
	}

	sort.Strings(added)
	sort.Strings(removed)
	sort.Strings(renamed)

	var fields []LogField
	if len(added) > 0 {
		fields = append(fields, LogField{Name: "Added", Value: strings.Join(added, ", "), Inline: false})
	}
	if len(removed) > 0 {
		fields = append(fields, LogField{Name: "Removed", Value: strings.Join(removed, ", "), Inline: false})
	}
	if len(renamed) > 0 {
		fields = append(fields, LogField{Name: "Renamed", Value: strings.Join(renamed, ", "), Inline: false})
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   e.GuildID,
		EventType: store.LogEventEmojiUpdate,
		Title:     "Server Emojis Updated",
		Fields:    fields,
		Timestamp: time.Now().UTC(),
	})
}

// OnGuildStickersUpdate diffs stickers by ID against StateCache (seeding silently on miss).
func (s *Service) OnGuildStickersUpdate(ctx context.Context, client bot.DiscordClient, st *discordgo.GuildStickersUpdate) {
	if s == nil || s.cache == nil || st == nil || st.GuildID == "" {
		return
	}

	newMap := snapshotMapFromStickers(st.Stickers)
	oldMap, ok := s.cache.GetStickers(st.GuildID)
	s.cache.SetStickers(st.GuildID, newMap)
	if !ok {
		return
	}

	var added, removed, updated []string
	for id, ns := range newMap {
		os, exists := oldMap[id]
		if !exists {
			added = append(added, fmt.Sprintf("%s (`%s`)", ns.Name, id))
		} else if os.Name != ns.Name || os.Description != ns.Description || os.Tags != ns.Tags || os.Available != ns.Available {
			if os.Name != ns.Name {
				updated = append(updated, fmt.Sprintf("%s -> %s (`%s`)", os.Name, ns.Name, id))
			} else {
				updated = append(updated, fmt.Sprintf("%s (`%s`)", ns.Name, id))
			}
		}
	}
	for id, os := range oldMap {
		if _, exists := newMap[id]; !exists {
			removed = append(removed, fmt.Sprintf("%s (`%s`)", os.Name, id))
		}
	}

	if len(added) == 0 && len(removed) == 0 && len(updated) == 0 {
		return
	}

	sort.Strings(added)
	sort.Strings(removed)
	sort.Strings(updated)

	var fields []LogField
	if len(added) > 0 {
		fields = append(fields, LogField{Name: "Added", Value: strings.Join(added, ", "), Inline: false})
	}
	if len(removed) > 0 {
		fields = append(fields, LogField{Name: "Removed", Value: strings.Join(removed, ", "), Inline: false})
	}
	if len(updated) > 0 {
		fields = append(fields, LogField{Name: "Updated", Value: strings.Join(updated, ", "), Inline: false})
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   st.GuildID,
		EventType: store.LogEventStickerUpdate,
		Title:     "Server Stickers Updated",
		Fields:    fields,
		Timestamp: time.Now().UTC(),
	})
}

// OnGuildScheduledEventCreate caches the scheduled event and logs scheduled_event_create.
func (s *Service) OnGuildScheduledEventCreate(ctx context.Context, client bot.DiscordClient, ev *discordgo.GuildScheduledEventCreate) {
	if s == nil || s.cache == nil || ev == nil || ev.GuildScheduledEvent == nil || ev.GuildID == "" || ev.ID == "" {
		return
	}
	s.cache.SetScheduledEvent(snapshotFromScheduledEvent(ev.GuildScheduledEvent))

	loc := formatOptionalChannel(ev.ChannelID)
	if ev.EntityType == discordgo.GuildScheduledEventEntityTypeExternal {
		loc = valueOrNone(ev.EntityMetadata.Location)
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   ev.GuildID,
		EventType: store.LogEventScheduledEventCreate,
		Title:     "Scheduled Event Created",
		Fields: []LogField{
			{Name: "Event", Value: valueOrNone(ev.Name), Inline: true},
			{Name: "Status", Value: scheduledEventStatusLabel(ev.Status), Inline: true},
			{Name: "Location", Value: loc, Inline: true},
			{Name: "Start Time", Value: formatOptionalTime(ev.ScheduledStartTime), Inline: true},
			{Name: "Event ID", Value: ev.ID, Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnGuildScheduledEventUpdate diffs scheduled event changes against StateCache (seeding silently on miss).
func (s *Service) OnGuildScheduledEventUpdate(ctx context.Context, client bot.DiscordClient, ev *discordgo.GuildScheduledEventUpdate) {
	if s == nil || s.cache == nil || ev == nil || ev.GuildScheduledEvent == nil || ev.GuildID == "" || ev.ID == "" {
		return
	}
	newSnap := snapshotFromScheduledEvent(ev.GuildScheduledEvent)
	oldSnap, ok := s.cache.GetScheduledEvent(ev.ID)
	s.cache.SetScheduledEvent(newSnap)
	if !ok {
		return
	}

	var changes []string
	if oldSnap.Name != newSnap.Name {
		changes = append(changes, fmt.Sprintf("Name: %q -> %q", oldSnap.Name, newSnap.Name))
	}
	if oldSnap.Description != newSnap.Description {
		changes = append(changes, fmt.Sprintf("Description: %s -> %s", valueOrNone(oldSnap.Description), valueOrNone(newSnap.Description)))
	}
	if oldSnap.Status != newSnap.Status {
		changes = append(changes, fmt.Sprintf("Status: %s -> %s", scheduledEventStatusLabel(oldSnap.Status), scheduledEventStatusLabel(newSnap.Status)))
	}
	if oldSnap.ChannelID != newSnap.ChannelID {
		changes = append(changes, fmt.Sprintf("Channel: %s -> %s", formatOptionalChannel(oldSnap.ChannelID), formatOptionalChannel(newSnap.ChannelID)))
	}
	if oldSnap.Location != newSnap.Location {
		changes = append(changes, fmt.Sprintf("Location: %s -> %s", valueOrNone(oldSnap.Location), valueOrNone(newSnap.Location)))
	}
	if !oldSnap.ScheduledStartTime.Equal(newSnap.ScheduledStartTime) {
		changes = append(changes, fmt.Sprintf("Start Time: %s -> %s", formatOptionalTime(oldSnap.ScheduledStartTime), formatOptionalTime(newSnap.ScheduledStartTime)))
	}
	if !oldSnap.ScheduledEndTime.Equal(newSnap.ScheduledEndTime) {
		changes = append(changes, fmt.Sprintf("End Time: %s -> %s", formatOptionalTime(oldSnap.ScheduledEndTime), formatOptionalTime(newSnap.ScheduledEndTime)))
	}

	if len(changes) == 0 {
		return
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   ev.GuildID,
		EventType: store.LogEventScheduledEventUpdate,
		Title:     "Scheduled Event Updated",
		Fields: []LogField{
			{Name: "Event", Value: valueOrNone(newSnap.Name), Inline: true},
			{Name: "Event ID", Value: ev.ID, Inline: true},
			{Name: "Changes", Value: strings.Join(changes, "\n"), Inline: false},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnGuildScheduledEventDelete pops the cached scheduled event and logs scheduled_event_delete.
func (s *Service) OnGuildScheduledEventDelete(ctx context.Context, client bot.DiscordClient, ev *discordgo.GuildScheduledEventDelete) {
	if s == nil || s.cache == nil || ev == nil || ev.GuildScheduledEvent == nil || ev.GuildID == "" || ev.ID == "" {
		return
	}
	cached, ok := s.cache.PopScheduledEvent(ev.ID)
	name := ev.Name
	if name == "" && ok {
		name = cached.Name
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   ev.GuildID,
		EventType: store.LogEventScheduledEventDelete,
		Title:     "Scheduled Event Deleted",
		Fields: []LogField{
			{Name: "Event", Value: valueOrNone(name), Inline: true},
			{Name: "Event ID", Value: ev.ID, Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnGuildScheduledEventUserAdd logs scheduled_event_user_add events.
func (s *Service) OnGuildScheduledEventUserAdd(ctx context.Context, client bot.DiscordClient, ev *discordgo.GuildScheduledEventUserAdd) {
	if s == nil || ev == nil || ev.GuildID == "" || ev.GuildScheduledEventID == "" || ev.UserID == "" {
		return
	}
	eventLabel := ev.GuildScheduledEventID
	if s.cache != nil {
		if snap, ok := s.cache.GetScheduledEvent(ev.GuildScheduledEventID); ok && snap.Name != "" {
			eventLabel = fmt.Sprintf("%s (`%s`)", snap.Name, ev.GuildScheduledEventID)
		}
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   ev.GuildID,
		EventType: store.LogEventScheduledEventUserAdd,
		Title:     "Scheduled Event RSVP Added",
		Fields: []LogField{
			{Name: "Member", Value: "<@" + ev.UserID + ">", Inline: true},
			{Name: "Event", Value: eventLabel, Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnGuildScheduledEventUserRemove logs scheduled_event_user_remove events.
func (s *Service) OnGuildScheduledEventUserRemove(ctx context.Context, client bot.DiscordClient, ev *discordgo.GuildScheduledEventUserRemove) {
	if s == nil || ev == nil || ev.GuildID == "" || ev.GuildScheduledEventID == "" || ev.UserID == "" {
		return
	}
	eventLabel := ev.GuildScheduledEventID
	if s.cache != nil {
		if snap, ok := s.cache.GetScheduledEvent(ev.GuildScheduledEventID); ok && snap.Name != "" {
			eventLabel = fmt.Sprintf("%s (`%s`)", snap.Name, ev.GuildScheduledEventID)
		}
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   ev.GuildID,
		EventType: store.LogEventScheduledEventUserRemove,
		Title:     "Scheduled Event RSVP Removed",
		Fields: []LogField{
			{Name: "Member", Value: "<@" + ev.UserID + ">", Inline: true},
			{Name: "Event", Value: eventLabel, Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnAutoModRuleCreate caches the AutoMod rule and logs automod_rule_create.
func (s *Service) OnAutoModRuleCreate(ctx context.Context, client bot.DiscordClient, r *discordgo.AutoModerationRuleCreate) {
	if s == nil || s.cache == nil || r == nil || r.AutoModerationRule == nil || r.GuildID == "" || r.ID == "" {
		return
	}
	snap := snapshotFromAutoModRule(r.AutoModerationRule)
	s.cache.SetAutoModRule(snap)

	s.dispatch(ctx, client, LogEntry{
		GuildID:   r.GuildID,
		EventType: store.LogEventAutoModRuleCreate,
		Title:     "AutoMod Rule Created",
		Fields: []LogField{
			{Name: "Rule", Value: valueOrNone(snap.Name), Inline: true},
			{Name: "Trigger", Value: autoModTriggerLabel(snap.TriggerType), Inline: true},
			{Name: "Enabled", Value: strconv.FormatBool(snap.Enabled), Inline: true},
			{Name: "Rule ID", Value: snap.ID, Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnAutoModRuleUpdate diffs AutoMod rule changes against StateCache (seeding silently on miss).
func (s *Service) OnAutoModRuleUpdate(ctx context.Context, client bot.DiscordClient, r *discordgo.AutoModerationRuleUpdate) {
	if s == nil || s.cache == nil || r == nil || r.AutoModerationRule == nil || r.GuildID == "" || r.ID == "" {
		return
	}
	newSnap := snapshotFromAutoModRule(r.AutoModerationRule)
	oldSnap, ok := s.cache.GetAutoModRule(r.ID)
	s.cache.SetAutoModRule(newSnap)
	if !ok {
		return
	}

	var changes []string
	if oldSnap.Name != newSnap.Name {
		changes = append(changes, fmt.Sprintf("Name: %q -> %q", oldSnap.Name, newSnap.Name))
	}
	if oldSnap.Enabled != newSnap.Enabled {
		changes = append(changes, fmt.Sprintf("Enabled: %t -> %t", oldSnap.Enabled, newSnap.Enabled))
	}
	if oldSnap.TriggerType != newSnap.TriggerType {
		changes = append(changes, fmt.Sprintf("Trigger: %s -> %s", autoModTriggerLabel(oldSnap.TriggerType), autoModTriggerLabel(newSnap.TriggerType)))
	}
	if !slices.Equal(oldSnap.ExemptRoles, newSnap.ExemptRoles) {
		changes = append(changes, fmt.Sprintf("Exempt Roles: %d -> %d", len(oldSnap.ExemptRoles), len(newSnap.ExemptRoles)))
	}
	if !slices.Equal(oldSnap.ExemptChannels, newSnap.ExemptChannels) {
		changes = append(changes, fmt.Sprintf("Exempt Channels: %d -> %d", len(oldSnap.ExemptChannels), len(newSnap.ExemptChannels)))
	}
	if oldSnap.ActionCount != newSnap.ActionCount {
		changes = append(changes, fmt.Sprintf("Actions: %d -> %d", oldSnap.ActionCount, newSnap.ActionCount))
	}

	if len(changes) == 0 {
		return
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   r.GuildID,
		EventType: store.LogEventAutoModRuleUpdate,
		Title:     "AutoMod Rule Updated",
		Fields: []LogField{
			{Name: "Rule", Value: valueOrNone(newSnap.Name), Inline: true},
			{Name: "Rule ID", Value: r.ID, Inline: true},
			{Name: "Changes", Value: strings.Join(changes, "\n"), Inline: false},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnAutoModRuleDelete pops the cached AutoMod rule and logs automod_rule_delete.
func (s *Service) OnAutoModRuleDelete(ctx context.Context, client bot.DiscordClient, r *discordgo.AutoModerationRuleDelete) {
	if s == nil || s.cache == nil || r == nil || r.AutoModerationRule == nil || r.GuildID == "" || r.ID == "" {
		return
	}
	cached, ok := s.cache.PopAutoModRule(r.ID)
	name := r.Name
	if name == "" && ok {
		name = cached.Name
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   r.GuildID,
		EventType: store.LogEventAutoModRuleDelete,
		Title:     "AutoMod Rule Deleted",
		Fields: []LogField{
			{Name: "Rule", Value: valueOrNone(name), Inline: true},
			{Name: "Rule ID", Value: r.ID, Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnAutoModActionExecution logs automod_action events.
func (s *Service) OnAutoModActionExecution(ctx context.Context, client bot.DiscordClient, e *discordgo.AutoModerationActionExecution) {
	if s == nil || e == nil || e.GuildID == "" {
		return
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   e.GuildID,
		EventType: store.LogEventAutoModAction,
		Title:     "AutoMod Action Triggered",
		Fields: []LogField{
			{Name: "Member", Value: formatOptionalUser(e.UserID), Inline: true},
			{Name: "Channel", Value: formatOptionalChannel(e.ChannelID), Inline: true},
			{Name: "Action", Value: autoModActionLabel(e.Action.Type), Inline: true},
			{Name: "Rule ID", Value: valueOrNone(e.RuleID), Inline: true},
			{Name: "Matched Keyword", Value: valueOrNone(e.MatchedKeyword), Inline: true},
			{Name: "Content", Value: valueOrNone(e.Content), Inline: false},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnWebhooksUpdate logs webhook_update events.
func (s *Service) OnWebhooksUpdate(ctx context.Context, client bot.DiscordClient, w *discordgo.WebhooksUpdate) {
	if s == nil || w == nil || w.GuildID == "" || w.ChannelID == "" {
		return
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   w.GuildID,
		EventType: store.LogEventWebhookUpdate,
		Title:     "Webhook Updated",
		Fields: []LogField{
			{Name: "Channel", Value: formatChannelRef(client, w.ChannelID), Inline: true},
			{Name: "Channel ID", Value: w.ChannelID, Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnGuildIntegrationsUpdate logs guild_integrations_update events.
func (s *Service) OnGuildIntegrationsUpdate(ctx context.Context, client bot.DiscordClient, i *discordgo.GuildIntegrationsUpdate) {
	if s == nil || i == nil || i.GuildID == "" {
		return
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   i.GuildID,
		EventType: store.LogEventGuildIntegrationsUpdate,
		Title:     "Server Integrations Updated",
		Fields: []LogField{
			{Name: "Server", Value: firstNonEmpty(clientGuildName(client, i.GuildID), i.GuildID), Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnIntegrationCreate logs integration_create events.
func (s *Service) OnIntegrationCreate(ctx context.Context, client bot.DiscordClient, i *discordgo.IntegrationCreate) {
	if s == nil || i == nil || i.Integration == nil || i.GuildID == "" {
		return
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   i.GuildID,
		EventType: store.LogEventIntegrationCreate,
		Title:     "Integration Created",
		Fields: []LogField{
			{Name: "Name", Value: valueOrNone(i.Name), Inline: true},
			{Name: "Type", Value: valueOrNone(i.Type), Inline: true},
			{Name: "Integration ID", Value: valueOrNone(i.ID), Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnIntegrationUpdate logs integration_update events.
func (s *Service) OnIntegrationUpdate(ctx context.Context, client bot.DiscordClient, i *discordgo.IntegrationUpdate) {
	if s == nil || i == nil || i.Integration == nil || i.GuildID == "" {
		return
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   i.GuildID,
		EventType: store.LogEventIntegrationUpdate,
		Title:     "Integration Updated",
		Fields: []LogField{
			{Name: "Name", Value: valueOrNone(i.Name), Inline: true},
			{Name: "Type", Value: valueOrNone(i.Type), Inline: true},
			{Name: "Enabled", Value: strconv.FormatBool(i.Enabled), Inline: true},
			{Name: "Integration ID", Value: valueOrNone(i.ID), Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnIntegrationDelete logs integration_delete events.
func (s *Service) OnIntegrationDelete(ctx context.Context, client bot.DiscordClient, i *discordgo.IntegrationDelete) {
	if s == nil || i == nil || i.GuildID == "" || i.ID == "" {
		return
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   i.GuildID,
		EventType: store.LogEventIntegrationDelete,
		Title:     "Integration Deleted",
		Fields: []LogField{
			{Name: "Integration ID", Value: i.ID, Inline: true},
			{Name: "Application ID", Value: valueOrNone(i.ApplicationID), Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnGuildAuditLogEntryCreate logs audit_log_entry events.
func (s *Service) OnGuildAuditLogEntryCreate(ctx context.Context, client bot.DiscordClient, a *discordgo.GuildAuditLogEntryCreate) {
	if s == nil || a == nil || a.AuditLogEntry == nil || a.GuildID == "" {
		return
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   a.GuildID,
		EventType: store.LogEventAuditLogEntry,
		Title:     "Audit Log Entry Created",
		Fields: []LogField{
			{Name: "Action", Value: auditLogActionLabel(a.ActionType), Inline: true},
			{Name: "Actor", Value: formatOptionalUser(a.UserID), Inline: true},
			{Name: "Target ID", Value: valueOrNone(a.TargetID), Inline: true},
			{Name: "Reason", Value: valueOrNone(a.Reason), Inline: false},
			{Name: "Entry ID", Value: valueOrNone(a.ID), Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnApplicationCommandPermissionsUpdate logs command_permissions_update events.
func (s *Service) OnApplicationCommandPermissionsUpdate(ctx context.Context, client bot.DiscordClient, p *discordgo.ApplicationCommandPermissionsUpdate) {
	if s == nil || p == nil || p.GuildApplicationCommandPermissions == nil || p.GuildID == "" {
		return
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   p.GuildID,
		EventType: store.LogEventCommandPermissionsUpdate,
		Title:     "Command Permissions Updated",
		Fields: []LogField{
			{Name: "Command / Target ID", Value: valueOrNone(p.ID), Inline: true},
			{Name: "Application ID", Value: valueOrNone(p.ApplicationID), Inline: true},
			{Name: "Rules", Value: strconv.Itoa(len(p.Permissions)), Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

func clientGuildName(client bot.DiscordClient, guildID string) string {
	if client == nil {
		return ""
	}
	return client.GuildName(guildID)
}

func scheduledEventStatusLabel(st discordgo.GuildScheduledEventStatus) string {
	switch st {
	case discordgo.GuildScheduledEventStatusScheduled:
		return "Scheduled"
	case discordgo.GuildScheduledEventStatusActive:
		return "Active"
	case discordgo.GuildScheduledEventStatusCompleted:
		return "Completed"
	case discordgo.GuildScheduledEventStatusCanceled:
		return "Canceled"
	default:
		return fmt.Sprintf("Status(%d)", st)
	}
}

func autoModTriggerLabel(t discordgo.AutoModerationRuleTriggerType) string {
	switch t {
	case discordgo.AutoModerationEventTriggerKeyword:
		return "Keyword"
	case discordgo.AutoModerationEventTriggerHarmfulLink:
		return "Harmful Link"
	case discordgo.AutoModerationEventTriggerSpam:
		return "Spam"
	case discordgo.AutoModerationEventTriggerKeywordPreset:
		return "Keyword Preset"
	default:
		return fmt.Sprintf("Trigger(%d)", t)
	}
}

func autoModActionLabel(t discordgo.AutoModerationActionType) string {
	switch t {
	case discordgo.AutoModerationRuleActionBlockMessage:
		return "Block Message"
	case discordgo.AutoModerationRuleActionSendAlertMessage:
		return "Send Alert"
	case discordgo.AutoModerationRuleActionTimeout:
		return "Timeout"
	default:
		return fmt.Sprintf("Action(%d)", t)
	}
}

func auditLogActionLabel(a *discordgo.AuditLogAction) string {
	if a == nil {
		return "Unknown"
	}
	return fmt.Sprintf("Action(%d)", *a)
}
