package logging

import (
	"context"
	"fmt"
	"strconv"
	"strings"
	"time"

	"kekse-bot/internal/bot"
	"kekse-bot/internal/store"
	"github.com/bwmarrin/discordgo"
)

// --- Member, Profile, Presence, Typing, Voice & Stage Event Handlers ---

// OnGuildMemberAdd caches the new member snapshot and logs member_join.
func (s *Service) OnGuildMemberAdd(ctx context.Context, client bot.DiscordClient, m *discordgo.GuildMemberAdd, tag *ServerTag) {
	if s == nil || s.cache == nil || m == nil || m.Member == nil || m.GuildID == "" || m.User == nil || m.User.ID == "" {
		return
	}

	snap := snapshotFromMember(m.GuildID, m.Member, tag)
	s.cache.SetMember(m.GuildID, snap)

	createdAt := "Unknown"
	if ts, err := discordgo.SnowflakeTimestamp(m.User.ID); err == nil {
		createdAt = ts.UTC().Format("2006-01-02 15:04 UTC")
	}

	fields := []LogField{
		{Name: "Member", Value: formatUserRef(m.User), Inline: true},
		{Name: "User ID", Value: m.User.ID, Inline: true},
		{Name: "Account Created", Value: createdAt, Inline: true},
	}
	if !snap.ServerTag.IsZero() {
		fields = append(fields, LogField{Name: "Server Tag", Value: snap.ServerTag.Display(), Inline: true})
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:      m.GuildID,
		EventType:    store.LogEventMemberJoin,
		Title:        "Member Joined",
		Fields:       fields,
		ThumbnailURL: m.Member.AvatarURL("256"),
		Timestamp:    time.Now().UTC(),
	})
}

// OnGuildMemberRemove pops the cached member snapshot and logs member_leave.
func (s *Service) OnGuildMemberRemove(ctx context.Context, client bot.DiscordClient, m *discordgo.GuildMemberRemove) {
	if s == nil || s.cache == nil || m == nil || m.Member == nil || m.GuildID == "" || m.User == nil || m.User.ID == "" {
		return
	}

	cached, hadCached := s.cache.PopMember(m.GuildID, m.User.ID)
	s.cache.DeletePresence(m.GuildID, m.User.ID)
	s.cache.DeleteVoiceState(m.GuildID, m.User.ID)

	roles := m.Roles
	if len(roles) == 0 && hadCached {
		roles = cached.Roles
	}

	roleStr := "(none)"
	if len(roles) > 0 {
		mentions := make([]string, 0, len(roles))
		for _, rid := range roles {
			mentions = append(mentions, formatRoleRef(client, m.GuildID, rid))
		}
		roleStr = strings.Join(mentions, ", ")
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   m.GuildID,
		EventType: store.LogEventMemberLeave,
		Title:     "Member Left",
		Fields: []LogField{
			{Name: "Member", Value: formatUserRef(m.User), Inline: true},
			{Name: "User ID", Value: m.User.ID, Inline: true},
			{Name: "Roles", Value: roleStr, Inline: false},
		},
		ThumbnailURL: m.User.AvatarURL("256"),
		Timestamp:    time.Now().UTC(),
	})
}

// OnGuildMemberUpdate diffs nickname, avatars, username/display name, server tag, roles,
// boost status, active timeout, and screening pending state.
// When both StateCache and m.BeforeUpdate are missing, it silently seeds the baseline without logging.
func (s *Service) OnGuildMemberUpdate(ctx context.Context, client bot.DiscordClient, m *discordgo.GuildMemberUpdate, tag *ServerTag) {
	if s == nil || s.cache == nil || m == nil || m.Member == nil || m.GuildID == "" || m.User == nil || m.User.ID == "" {
		return
	}

	oldSnap, ok := s.cache.GetMember(m.GuildID, m.User.ID)
	if !ok {
		if m.BeforeUpdate != nil && m.BeforeUpdate.User != nil {
			oldSnap = snapshotFromMember(m.GuildID, m.BeforeUpdate, nil)
			ok = true
		}
	}

	if !ok {
		s.cache.SetMember(m.GuildID, snapshotFromMember(m.GuildID, m.Member, tag))
		return
	}

	// Preserve existing cached ServerTag when raw tag payload was not supplied.
	effTag := oldSnap.ServerTag
	if tag != nil {
		effTag = *tag
	}
	newSnap := snapshotFromMember(m.GuildID, m.Member, &effTag)
	s.cache.SetMember(m.GuildID, newSnap)

	userRef := formatUserRef(m.User)

	if oldSnap.Nick != newSnap.Nick {
		s.dispatch(ctx, client, LogEntry{
			GuildID:   m.GuildID,
			EventType: store.LogEventMemberNickname,
			Title:     "Nickname Changed",
			Fields: []LogField{
				{Name: "Member", Value: userRef, Inline: true},
				{Name: "Before", Value: valueOrNone(oldSnap.Nick), Inline: true},
				{Name: "After", Value: valueOrNone(newSnap.Nick), Inline: true},
			},
			Timestamp: time.Now().UTC(),
		})
	}

	if oldSnap.GuildAvatar != newSnap.GuildAvatar || oldSnap.UserAvatar != newSnap.UserAvatar {
		oldURL := memberEffectiveAvatarURL(m.GuildID, m.User.ID, oldSnap.GuildAvatar, oldSnap.UserAvatar)
		newURL := memberEffectiveAvatarURL(m.GuildID, m.User.ID, newSnap.GuildAvatar, newSnap.UserAvatar)
		s.dispatch(ctx, client, LogEntry{
			GuildID:   m.GuildID,
			EventType: store.LogEventMemberAvatar,
			Title:     "Avatar Changed",
			Fields: []LogField{
				{Name: "Member", Value: userRef, Inline: true},
				{Name: "Before", Value: oldURL, Inline: false},
				{Name: "After", Value: newURL, Inline: false},
			},
			ThumbnailURL: newURL,
			Timestamp:    time.Now().UTC(),
		})
	}

	if oldSnap.Username != newSnap.Username || oldSnap.GlobalName != newSnap.GlobalName {
		s.dispatch(ctx, client, LogEntry{
			GuildID:   m.GuildID,
			EventType: store.LogEventMemberUsername,
			Title:     "Username / Display Name Changed",
			Fields: []LogField{
				{Name: "Member", Value: userRef, Inline: true},
				{Name: "Before", Value: formatUserNames(oldSnap.Username, oldSnap.GlobalName), Inline: true},
				{Name: "After", Value: formatUserNames(newSnap.Username, newSnap.GlobalName), Inline: true},
			},
			Timestamp: time.Now().UTC(),
		})
	}

	if tag != nil && oldSnap.ServerTag != newSnap.ServerTag {
		s.dispatch(ctx, client, LogEntry{
			GuildID:   m.GuildID,
			EventType: store.LogEventMemberServerTag,
			Title:     "Server Tag Changed",
			Fields: []LogField{
				{Name: "Member", Value: userRef, Inline: true},
				{Name: "Before", Value: oldSnap.ServerTag.Display(), Inline: true},
				{Name: "After", Value: newSnap.ServerTag.Display(), Inline: true},
			},
			Timestamp: time.Now().UTC(),
		})
	}

	added, removed := diffStringSets(oldSnap.Roles, newSnap.Roles)
	if len(added) > 0 || len(removed) > 0 {
		fields := []LogField{
			{Name: "Member", Value: userRef, Inline: true},
		}
		if len(added) > 0 {
			fields = append(fields, LogField{Name: "Added Roles", Value: formatRoleList(client, m.GuildID, added), Inline: false})
		}
		if len(removed) > 0 {
			fields = append(fields, LogField{Name: "Removed Roles", Value: formatRoleList(client, m.GuildID, removed), Inline: false})
		}
		s.dispatch(ctx, client, LogEntry{
			GuildID:   m.GuildID,
			EventType: store.LogEventMemberRoles,
			Title:     "Member Roles Updated",
			Fields:    fields,
			Timestamp: time.Now().UTC(),
		})
	}

	if !oldSnap.BoostSince.Equal(newSnap.BoostSince) {
		s.dispatch(ctx, client, LogEntry{
			GuildID:   m.GuildID,
			EventType: store.LogEventMemberBoost,
			Title:     "Server Boost Updated",
			Fields: []LogField{
				{Name: "Member", Value: userRef, Inline: true},
				{Name: "Before", Value: formatOptionalTime(oldSnap.BoostSince), Inline: true},
				{Name: "After", Value: formatOptionalTime(newSnap.BoostSince), Inline: true},
			},
			Timestamp: time.Now().UTC(),
		})
	}

	now := s.cache.now()
	oldTO := activeTimeout(oldSnap.TimeoutUntil, now)
	newTO := activeTimeout(newSnap.TimeoutUntil, now)
	if !oldTO.Equal(newTO) {
		deduped := false
		if !newTO.IsZero() {
			deduped = s.cache.ConsumeModAction(m.GuildID, m.User.ID, "timeout")
		} else {
			deduped = s.cache.ConsumeModAction(m.GuildID, m.User.ID, "untimeout")
		}
		if !deduped {
			s.dispatch(ctx, client, LogEntry{
				GuildID:   m.GuildID,
				EventType: store.LogEventMemberTimeout,
				Title:     "Member Timeout Updated",
				Fields: []LogField{
					{Name: "Member", Value: userRef, Inline: true},
					{Name: "Before", Value: formatOptionalTime(oldTO), Inline: true},
					{Name: "After", Value: formatOptionalTime(newTO), Inline: true},
				},
				Timestamp: time.Now().UTC(),
			})
		}
	}

	if oldSnap.Pending != newSnap.Pending {
		s.dispatch(ctx, client, LogEntry{
			GuildID:   m.GuildID,
			EventType: store.LogEventMemberPending,
			Title:     "Membership Screening Updated",
			Fields: []LogField{
				{Name: "Member", Value: userRef, Inline: true},
				{Name: "Before", Value: strconv.FormatBool(oldSnap.Pending), Inline: true},
				{Name: "After", Value: strconv.FormatBool(newSnap.Pending), Inline: true},
			},
			Timestamp: time.Now().UTC(),
		})
	}
}

// OnUserUpdate diffs username, global name, global avatar, and server tag across all cached guilds for u.ID.
func (s *Service) OnUserUpdate(ctx context.Context, client bot.DiscordClient, u *discordgo.UserUpdate, tag *ServerTag) {
	if s == nil || s.cache == nil || u == nil || u.User == nil || u.ID == "" {
		return
	}

	guildIDs := s.cache.GuildsForUser(u.ID)
	for _, guildID := range guildIDs {
		oldSnap, ok := s.cache.GetMember(guildID, u.ID)
		if !ok {
			continue
		}

		newSnap := oldSnap
		newSnap.Username = u.Username
		newSnap.GlobalName = u.GlobalName
		newSnap.UserAvatar = u.Avatar
		if tag != nil {
			newSnap.ServerTag = *tag
		}
		s.cache.SetMember(guildID, newSnap)

		userRef := formatUserRef(u.User)

		if oldSnap.Username != newSnap.Username || oldSnap.GlobalName != newSnap.GlobalName {
			s.dispatch(ctx, client, LogEntry{
				GuildID:   guildID,
				EventType: store.LogEventMemberUsername,
				Title:     "Username / Display Name Changed",
				Fields: []LogField{
					{Name: "Member", Value: userRef, Inline: true},
					{Name: "Before", Value: formatUserNames(oldSnap.Username, oldSnap.GlobalName), Inline: true},
					{Name: "After", Value: formatUserNames(newSnap.Username, newSnap.GlobalName), Inline: true},
				},
				Timestamp: time.Now().UTC(),
			})
		}

		if oldSnap.UserAvatar != newSnap.UserAvatar {
			oldURL := userAvatarURL(u.ID, oldSnap.UserAvatar)
			newURL := userAvatarURL(u.ID, newSnap.UserAvatar)
			s.dispatch(ctx, client, LogEntry{
				GuildID:   guildID,
				EventType: store.LogEventMemberAvatar,
				Title:     "Avatar Changed",
				Fields: []LogField{
					{Name: "Member", Value: userRef, Inline: true},
					{Name: "Before", Value: oldURL, Inline: false},
					{Name: "After", Value: newURL, Inline: false},
				},
				ThumbnailURL: newURL,
				Timestamp:    time.Now().UTC(),
			})
		}

		if tag != nil && oldSnap.ServerTag != newSnap.ServerTag {
			s.dispatch(ctx, client, LogEntry{
				GuildID:   guildID,
				EventType: store.LogEventMemberServerTag,
				Title:     "Server Tag Changed",
				Fields: []LogField{
					{Name: "Member", Value: userRef, Inline: true},
					{Name: "Before", Value: oldSnap.ServerTag.Display(), Inline: true},
					{Name: "After", Value: newSnap.ServerTag.Display(), Inline: true},
				},
				Timestamp: time.Now().UTC(),
			})
		}
	}
}

// OnPresenceUpdate handles presence updates without extra partial-user JSON metadata.
func (s *Service) OnPresenceUpdate(ctx context.Context, client bot.DiscordClient, p *discordgo.PresenceUpdate) {
	s.OnPresenceUpdateWithProfile(ctx, client, p, nil)
}

// OnPresenceUpdateWithProfile handles status, game, music, custom status, client status,
// and optional partial user profile changes.
func (s *Service) OnPresenceUpdateWithProfile(ctx context.Context, client bot.DiscordClient, p *discordgo.PresenceUpdate, patch *PresenceProfilePatch) {
	if s == nil || s.cache == nil || p == nil || p.GuildID == "" || p.User == nil || p.User.ID == "" {
		return
	}

	userRef := formatUserRef(p.User)

	// 1. Optional partial profile diff against cached member snapshot.
	if patch != nil && (patch.HasUsername || patch.HasGlobalName || patch.HasAvatar || patch.HasServerTag) {
		if oldMember, ok := s.cache.GetMember(p.GuildID, p.User.ID); ok {
			newMember := oldMember
			if patch.HasUsername {
				newMember.Username = p.User.Username
			}
			if patch.HasGlobalName {
				newMember.GlobalName = p.User.GlobalName
			}
			if patch.HasAvatar {
				newMember.UserAvatar = p.User.Avatar
			}
			if patch.HasServerTag {
				newMember.ServerTag = patch.ServerTag
			}
			s.cache.SetMember(p.GuildID, newMember)

			if oldMember.Username != newMember.Username || oldMember.GlobalName != newMember.GlobalName {
				s.dispatch(ctx, client, LogEntry{
					GuildID:   p.GuildID,
					EventType: store.LogEventMemberUsername,
					Title:     "Username / Display Name Changed",
					Fields: []LogField{
						{Name: "Member", Value: userRef, Inline: true},
						{Name: "Before", Value: formatUserNames(oldMember.Username, oldMember.GlobalName), Inline: true},
						{Name: "After", Value: formatUserNames(newMember.Username, newMember.GlobalName), Inline: true},
					},
					Timestamp: time.Now().UTC(),
				})
			}

			if patch.HasAvatar && oldMember.UserAvatar != newMember.UserAvatar {
				oldURL := userAvatarURL(p.User.ID, oldMember.UserAvatar)
				newURL := userAvatarURL(p.User.ID, newMember.UserAvatar)
				s.dispatch(ctx, client, LogEntry{
					GuildID:   p.GuildID,
					EventType: store.LogEventMemberAvatar,
					Title:     "Avatar Changed",
					Fields: []LogField{
						{Name: "Member", Value: userRef, Inline: true},
						{Name: "Before", Value: oldURL, Inline: false},
						{Name: "After", Value: newURL, Inline: false},
					},
					ThumbnailURL: newURL,
					Timestamp:    time.Now().UTC(),
				})
			}

			if patch.HasServerTag && oldMember.ServerTag != newMember.ServerTag {
				s.dispatch(ctx, client, LogEntry{
					GuildID:   p.GuildID,
					EventType: store.LogEventMemberServerTag,
					Title:     "Server Tag Changed",
					Fields: []LogField{
						{Name: "Member", Value: userRef, Inline: true},
						{Name: "Before", Value: oldMember.ServerTag.Display(), Inline: true},
						{Name: "After", Value: newMember.ServerTag.Display(), Inline: true},
					},
					Timestamp: time.Now().UTC(),
				})
			}
		}
	}

	// 2. Presence status, game activity, music listening, custom status, and client platform status diffs.
	oldSnap, _ := s.cache.GetPresence(p.GuildID, p.User.ID)
	newSnap := snapshotFromPresence(&p.Presence, oldSnap)
	s.cache.SetPresence(p.GuildID, p.User.ID, newSnap)

	oldStatus := oldSnap.Status
	if oldStatus == "" {
		oldStatus = string(discordgo.StatusOffline)
	}
	if p.Status != "" && oldStatus != string(p.Status) {
		s.dispatch(ctx, client, LogEntry{
			GuildID:   p.GuildID,
			EventType: store.LogEventPresenceStatus,
			Title:     "Status Updated",
			Fields: []LogField{
				{Name: "Member", Value: userRef, Inline: true},
				{Name: "Before", Value: oldStatus, Inline: true},
				{Name: "After", Value: string(p.Status), Inline: true},
			},
			Timestamp: time.Now().UTC(),
		})
	}

	if oldSnap.GameKey != newSnap.GameKey {
		s.dispatch(ctx, client, LogEntry{
			GuildID:   p.GuildID,
			EventType: store.LogEventPresenceGame,
			Title:     "Activity Updated",
			Fields: []LogField{
				{Name: "Member", Value: userRef, Inline: true},
				{Name: "Before", Value: valueOrNone(oldSnap.GameDisplay), Inline: true},
				{Name: "After", Value: valueOrNone(newSnap.GameDisplay), Inline: true},
			},
			Timestamp: time.Now().UTC(),
		})
	}

	if oldSnap.MusicKey != newSnap.MusicKey {
		s.dispatch(ctx, client, LogEntry{
			GuildID:   p.GuildID,
			EventType: store.LogEventPresenceMusic,
			Title:     "Music Listening Updated",
			Fields: []LogField{
				{Name: "Member", Value: userRef, Inline: true},
				{Name: "Before", Value: valueOrNone(oldSnap.MusicDisplay), Inline: true},
				{Name: "After", Value: valueOrNone(newSnap.MusicDisplay), Inline: true},
			},
			Timestamp: time.Now().UTC(),
		})
	}

	if oldSnap.CustomStatusKey != newSnap.CustomStatusKey {
		s.dispatch(ctx, client, LogEntry{
			GuildID:   p.GuildID,
			EventType: store.LogEventPresenceCustomStatus,
			Title:     "Custom Status Updated",
			Fields: []LogField{
				{Name: "Member", Value: userRef, Inline: true},
				{Name: "Before", Value: valueOrNone(oldSnap.CustomStatusDisplay), Inline: true},
				{Name: "After", Value: valueOrNone(newSnap.CustomStatusDisplay), Inline: true},
			},
			Timestamp: time.Now().UTC(),
		})
	}

	oldClientKey := oldSnap.ClientStatusKey
	oldClientDisplay := oldSnap.ClientStatusDisplay
	if oldClientKey == "" {
		oldClientKey, oldClientDisplay = formatClientStatus(discordgo.ClientStatus{})
	}
	if oldClientKey != newSnap.ClientStatusKey {
		s.dispatch(ctx, client, LogEntry{
			GuildID:   p.GuildID,
			EventType: store.LogEventPresenceClientStatus,
			Title:     "Client Status Updated",
			Fields: []LogField{
				{Name: "Member", Value: userRef, Inline: true},
				{Name: "Before", Value: oldClientDisplay, Inline: false},
				{Name: "After", Value: newSnap.ClientStatusDisplay, Inline: false},
			},
			Timestamp: time.Now().UTC(),
		})
	}
}

// OnTypingStart logs typing_start events in guilds, ignoring DMs and the bot itself.
func (s *Service) OnTypingStart(ctx context.Context, client bot.DiscordClient, t *discordgo.TypingStart) {
	if s == nil || t == nil || t.GuildID == "" || t.UserID == "" {
		return
	}
	if client != nil && client.BotUserID() != "" && t.UserID == client.BotUserID() {
		return
	}

	ts := time.Now().UTC()
	if t.Timestamp > 0 {
		ts = time.Unix(int64(t.Timestamp), 0).UTC()
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   t.GuildID,
		EventType: store.LogEventTypingStart,
		Title:     "Typing Started",
		Fields: []LogField{
			{Name: "Member", Value: "<@" + t.UserID + ">", Inline: true},
			{Name: "Channel", Value: formatChannelRef(client, t.ChannelID), Inline: true},
			{Name: "At", Value: ts.Format(time.RFC3339), Inline: true},
		},
		Timestamp: ts,
	})
}

// OnVoiceStateUpdate logs voice_join, voice_leave, voice_move, voice_mute, voice_deafen,
// voice_stream, voice_video, and voice_suppress.
func (s *Service) OnVoiceStateUpdate(ctx context.Context, client bot.DiscordClient, v *discordgo.VoiceStateUpdate) {
	if s == nil || s.cache == nil || v == nil || v.VoiceState == nil || v.GuildID == "" || v.UserID == "" {
		return
	}

	oldSnap, hasOld := s.cache.GetVoiceState(v.GuildID, v.UserID)
	if !hasOld && v.BeforeUpdate != nil {
		oldSnap = snapshotFromVoiceState(v.BeforeUpdate)
		hasOld = true
	}

	if v.ChannelID == "" {
		s.cache.DeleteVoiceState(v.GuildID, v.UserID)
	} else {
		s.cache.SetVoiceState(v.GuildID, v.UserID, snapshotFromVoiceState(v.VoiceState))
	}

	memberRef := "<@" + v.UserID + ">"

	if (!hasOld || oldSnap.ChannelID == "") && v.ChannelID != "" {
		s.dispatch(ctx, client, LogEntry{
			GuildID:   v.GuildID,
			EventType: store.LogEventVoiceJoin,
			Title:     "Voice Channel Joined",
			Fields: []LogField{
				{Name: "Member", Value: memberRef, Inline: true},
				{Name: "Channel", Value: formatChannelRef(client, v.ChannelID), Inline: true},
			},
			Timestamp: time.Now().UTC(),
		})
	} else if hasOld && oldSnap.ChannelID != "" && v.ChannelID == "" {
		s.dispatch(ctx, client, LogEntry{
			GuildID:   v.GuildID,
			EventType: store.LogEventVoiceLeave,
			Title:     "Voice Channel Left",
			Fields: []LogField{
				{Name: "Member", Value: memberRef, Inline: true},
				{Name: "Channel", Value: formatChannelRef(client, oldSnap.ChannelID), Inline: true},
			},
			Timestamp: time.Now().UTC(),
		})
	} else if hasOld && oldSnap.ChannelID != "" && v.ChannelID != "" && oldSnap.ChannelID != v.ChannelID {
		s.dispatch(ctx, client, LogEntry{
			GuildID:   v.GuildID,
			EventType: store.LogEventVoiceMove,
			Title:     "Voice Channel Moved",
			Fields: []LogField{
				{Name: "Member", Value: memberRef, Inline: true},
				{Name: "From", Value: formatChannelRef(client, oldSnap.ChannelID), Inline: true},
				{Name: "To", Value: formatChannelRef(client, v.ChannelID), Inline: true},
			},
			Timestamp: time.Now().UTC(),
		})
	}

	if hasOld && (oldSnap.SelfMute != v.SelfMute || oldSnap.Mute != v.Mute) {
		var details []string
		if oldSnap.SelfMute != v.SelfMute {
			details = append(details, fmt.Sprintf("Self Mute: %t -> %t", oldSnap.SelfMute, v.SelfMute))
		}
		if oldSnap.Mute != v.Mute {
			details = append(details, fmt.Sprintf("Server Mute: %t -> %t", oldSnap.Mute, v.Mute))
		}
		s.dispatch(ctx, client, LogEntry{
			GuildID:   v.GuildID,
			EventType: store.LogEventVoiceMute,
			Title:     "Voice Mute Updated",
			Fields: []LogField{
				{Name: "Member", Value: memberRef, Inline: true},
				{Name: "Channel", Value: formatChannelRef(client, firstNonEmpty(v.ChannelID, oldSnap.ChannelID)), Inline: true},
				{Name: "State", Value: strings.Join(details, "\n"), Inline: false},
			},
			Timestamp: time.Now().UTC(),
		})
	}

	if hasOld && (oldSnap.SelfDeaf != v.SelfDeaf || oldSnap.Deaf != v.Deaf) {
		var details []string
		if oldSnap.SelfDeaf != v.SelfDeaf {
			details = append(details, fmt.Sprintf("Self Deafen: %t -> %t", oldSnap.SelfDeaf, v.SelfDeaf))
		}
		if oldSnap.Deaf != v.Deaf {
			details = append(details, fmt.Sprintf("Server Deafen: %t -> %t", oldSnap.Deaf, v.Deaf))
		}
		s.dispatch(ctx, client, LogEntry{
			GuildID:   v.GuildID,
			EventType: store.LogEventVoiceDeafen,
			Title:     "Voice Deafen Updated",
			Fields: []LogField{
				{Name: "Member", Value: memberRef, Inline: true},
				{Name: "Channel", Value: formatChannelRef(client, firstNonEmpty(v.ChannelID, oldSnap.ChannelID)), Inline: true},
				{Name: "State", Value: strings.Join(details, "\n"), Inline: false},
			},
			Timestamp: time.Now().UTC(),
		})
	}

	if hasOld && oldSnap.SelfStream != v.SelfStream {
		s.dispatch(ctx, client, LogEntry{
			GuildID:   v.GuildID,
			EventType: store.LogEventVoiceStream,
			Title:     "Voice Stream Updated",
			Fields: []LogField{
				{Name: "Member", Value: memberRef, Inline: true},
				{Name: "Channel", Value: formatChannelRef(client, firstNonEmpty(v.ChannelID, oldSnap.ChannelID)), Inline: true},
				{Name: "State", Value: fmt.Sprintf("Streaming: %t -> %t", oldSnap.SelfStream, v.SelfStream), Inline: false},
			},
			Timestamp: time.Now().UTC(),
		})
	}

	if hasOld && oldSnap.SelfVideo != v.SelfVideo {
		s.dispatch(ctx, client, LogEntry{
			GuildID:   v.GuildID,
			EventType: store.LogEventVoiceVideo,
			Title:     "Voice Video Updated",
			Fields: []LogField{
				{Name: "Member", Value: memberRef, Inline: true},
				{Name: "Channel", Value: formatChannelRef(client, firstNonEmpty(v.ChannelID, oldSnap.ChannelID)), Inline: true},
				{Name: "State", Value: fmt.Sprintf("Camera: %t -> %t", oldSnap.SelfVideo, v.SelfVideo), Inline: false},
			},
			Timestamp: time.Now().UTC(),
		})
	}

	if hasOld && oldSnap.Suppress != v.Suppress {
		s.dispatch(ctx, client, LogEntry{
			GuildID:   v.GuildID,
			EventType: store.LogEventVoiceSuppress,
			Title:     "Stage Speaker Suppress Updated",
			Fields: []LogField{
				{Name: "Member", Value: memberRef, Inline: true},
				{Name: "Channel", Value: formatChannelRef(client, firstNonEmpty(v.ChannelID, oldSnap.ChannelID)), Inline: true},
				{Name: "State", Value: fmt.Sprintf("Suppressed: %t -> %t", oldSnap.Suppress, v.Suppress), Inline: false},
			},
			Timestamp: time.Now().UTC(),
		})
	}
}

// OnStageInstanceCreate caches the stage instance and logs stage_create.
func (s *Service) OnStageInstanceCreate(ctx context.Context, client bot.DiscordClient, st *discordgo.StageInstanceEventCreate) {
	if s == nil || s.cache == nil || st == nil || st.StageInstance == nil || st.GuildID == "" || st.ID == "" {
		return
	}
	s.cache.SetStage(snapshotFromStage(st.StageInstance))
	s.dispatch(ctx, client, LogEntry{
		GuildID:   st.GuildID,
		EventType: store.LogEventStageCreate,
		Title:     "Stage Started",
		Fields: []LogField{
			{Name: "Channel", Value: formatChannelRef(client, st.ChannelID), Inline: true},
			{Name: "Topic", Value: valueOrNone(st.Topic), Inline: true},
			{Name: "Privacy", Value: stagePrivacyLabel(st.PrivacyLevel), Inline: true},
			{Name: "Stage ID", Value: st.ID, Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnStageInstanceUpdate diffs stage instance changes against StateCache (seeding silently on miss).
func (s *Service) OnStageInstanceUpdate(ctx context.Context, client bot.DiscordClient, st *discordgo.StageInstanceEventUpdate) {
	if s == nil || s.cache == nil || st == nil || st.StageInstance == nil || st.GuildID == "" || st.ID == "" {
		return
	}
	newSnap := snapshotFromStage(st.StageInstance)
	oldSnap, ok := s.cache.GetStage(st.ID)
	s.cache.SetStage(newSnap)
	if !ok {
		return
	}

	var changes []string
	if oldSnap.Topic != newSnap.Topic {
		changes = append(changes, fmt.Sprintf("Topic: %s -> %s", valueOrNone(oldSnap.Topic), valueOrNone(newSnap.Topic)))
	}
	if oldSnap.PrivacyLevel != newSnap.PrivacyLevel {
		changes = append(changes, fmt.Sprintf("Privacy: %s -> %s", stagePrivacyLabel(oldSnap.PrivacyLevel), stagePrivacyLabel(newSnap.PrivacyLevel)))
	}
	if oldSnap.ChannelID != newSnap.ChannelID {
		changes = append(changes, fmt.Sprintf("Channel: %s -> %s", formatOptionalChannel(oldSnap.ChannelID), formatOptionalChannel(newSnap.ChannelID)))
	}
	if oldSnap.DiscoverableDisabled != newSnap.DiscoverableDisabled {
		changes = append(changes, fmt.Sprintf("Discoverable Disabled: %t -> %t", oldSnap.DiscoverableDisabled, newSnap.DiscoverableDisabled))
	}
	if oldSnap.GuildScheduledEventID != newSnap.GuildScheduledEventID {
		changes = append(changes, fmt.Sprintf("Scheduled Event: %s -> %s", valueOrNone(oldSnap.GuildScheduledEventID), valueOrNone(newSnap.GuildScheduledEventID)))
	}

	if len(changes) == 0 {
		return
	}

	s.dispatch(ctx, client, LogEntry{
		GuildID:   st.GuildID,
		EventType: store.LogEventStageUpdate,
		Title:     "Stage Updated",
		Fields: []LogField{
			{Name: "Channel", Value: formatChannelRef(client, st.ChannelID), Inline: true},
			{Name: "Stage ID", Value: st.ID, Inline: true},
			{Name: "Changes", Value: strings.Join(changes, "\n"), Inline: false},
		},
		Timestamp: time.Now().UTC(),
	})
}

// OnStageInstanceDelete pops the cached stage instance and logs stage_delete.
func (s *Service) OnStageInstanceDelete(ctx context.Context, client bot.DiscordClient, st *discordgo.StageInstanceEventDelete) {
	if s == nil || s.cache == nil || st == nil || st.StageInstance == nil || st.GuildID == "" || st.ID == "" {
		return
	}
	cached, ok := s.cache.PopStage(st.ID)
	topic := st.Topic
	if topic == "" && ok {
		topic = cached.Topic
	}
	channelID := firstNonEmpty(st.ChannelID, cached.ChannelID)

	s.dispatch(ctx, client, LogEntry{
		GuildID:   st.GuildID,
		EventType: store.LogEventStageDelete,
		Title:     "Stage Ended",
		Fields: []LogField{
			{Name: "Channel", Value: formatChannelRef(client, channelID), Inline: true},
			{Name: "Topic", Value: valueOrNone(topic), Inline: true},
			{Name: "Stage ID", Value: st.ID, Inline: true},
		},
		Timestamp: time.Now().UTC(),
	})
}

func activeTimeout(t, now time.Time) time.Time {
	if t.IsZero() || !t.After(now) {
		return time.Time{}
	}
	return t.UTC()
}

func formatOptionalTime(t time.Time) string {
	if t.IsZero() {
		return "(none)"
	}
	return t.UTC().Format("2006-01-02 15:04:05 UTC")
}

func stagePrivacyLabel(p discordgo.StageInstancePrivacyLevel) string {
	switch p {
	case discordgo.StageInstancePrivacyLevelPublic:
		return "Public"
	case discordgo.StageInstancePrivacyLevelGuildOnly:
		return "Guild Only"
	default:
		return fmt.Sprintf("Level(%d)", p)
	}
}
