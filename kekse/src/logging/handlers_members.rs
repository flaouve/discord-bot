use std::sync::Arc;

use chrono::{DateTime, SecondsFormat, TimeZone, Utc};

use crate::bot::DiscordClient;
use crate::store::LogEventType;

use super::service::{
    diff_string_sets, first_non_empty, format_channel_ref, format_client_status,
    format_optional_channel, format_role_list, format_user_names, format_user_ref,
    member_effective_avatar_url, snapshot_from_member, snapshot_from_presence, snapshot_from_stage,
    snapshot_from_voice_input, snowflake_timestamp, user_avatar_url, value_or_none, LoggingService,
};
use super::types::{
    GuildMemberAddEvent, GuildMemberRemoveEvent, GuildMemberUpdateEvent, LogClientStatus, LogEntry,
    LogField, PresenceProfilePatch, PresenceUpdateEvent, ServerTag, StageInstanceEvent,
    TypingStartEvent, UserUpdateEvent, VoiceStateSnapshotInput, VoiceStateUpdateEvent,
};

impl LoggingService {
    /// Caches the new member snapshot and logs `member_join`.
    pub async fn on_guild_member_add(
        &self,
        client: &Arc<dyn DiscordClient>,
        m: &GuildMemberAddEvent,
        tag: Option<&ServerTag>,
    ) {
        if m.member.guild_id.is_empty() || m.member.user.id.is_empty() {
            return;
        }

        let snap = snapshot_from_member(&m.member.guild_id, &m.member, tag);
        self.cache.set_member(&m.member.guild_id, snap.clone());

        let created_at = match snowflake_timestamp(&m.member.user.id) {
            Some(ts) => ts.format("%Y-%m-%d %H:%M UTC").to_string(),
            None => "Unknown".to_string(),
        };

        let mut fields = vec![
            LogField {
                name: "Member".to_string(),
                value: format_user_ref(&m.member.user),
                inline: true,
            },
            LogField {
                name: "User ID".to_string(),
                value: m.member.user.id.clone(),
                inline: true,
            },
            LogField {
                name: "Account Created".to_string(),
                value: created_at,
                inline: true,
            },
        ];
        if !snap.server_tag.is_zero() {
            fields.push(LogField {
                name: "Server Tag".to_string(),
                value: snap.server_tag.display(),
                inline: true,
            });
        }

        self.dispatch(
            client,
            LogEntry {
                guild_id: m.member.guild_id.clone(),
                event_type: LogEventType::MemberJoin,
                title: "Member Joined".to_string(),
                description: String::new(),
                fields,
                thumbnail_url: member_effective_avatar_url(
                    &m.member.guild_id,
                    &m.member.user.id,
                    &m.member.avatar,
                    &m.member.user.avatar,
                ),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    /// Pops the cached member snapshot and logs `member_leave`.
    pub async fn on_guild_member_remove(
        &self,
        client: &Arc<dyn DiscordClient>,
        m: &GuildMemberRemoveEvent,
    ) {
        if m.guild_id.is_empty() || m.user.id.is_empty() {
            return;
        }

        let cached = self.cache.pop_member(&m.guild_id, &m.user.id);
        self.cache.delete_presence(&m.guild_id, &m.user.id);
        self.cache.delete_voice_state(&m.guild_id, &m.user.id);

        let roles = if m.roles.is_empty() {
            cached.map(|c| c.roles).unwrap_or_default()
        } else {
            m.roles.clone()
        };

        let role_str = if roles.is_empty() {
            "(none)".to_string()
        } else {
            format_role_list(client, &m.guild_id, &roles)
        };

        self.dispatch(
            client,
            LogEntry {
                guild_id: m.guild_id.clone(),
                event_type: LogEventType::MemberLeave,
                title: "Member Left".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Member".to_string(),
                        value: format_user_ref(&m.user),
                        inline: true,
                    },
                    LogField {
                        name: "User ID".to_string(),
                        value: m.user.id.clone(),
                        inline: true,
                    },
                    LogField {
                        name: "Roles".to_string(),
                        value: role_str,
                        inline: false,
                    },
                ],
                thumbnail_url: user_avatar_url(&m.user.id, &m.user.avatar),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    /// Diffs nickname, avatars, username/display name, server tag, roles, boost status,
    /// active timeout, and screening pending state.
    /// When both StateCache and `before_update` are missing, seeds silently without logging.
    pub async fn on_guild_member_update(
        &self,
        client: &Arc<dyn DiscordClient>,
        m: &GuildMemberUpdateEvent,
        tag: Option<&ServerTag>,
    ) {
        let guild_id = &m.member.guild_id;
        let user_id = &m.member.user.id;
        if guild_id.is_empty() || user_id.is_empty() {
            return;
        }

        let old_snap = match self.cache.get_member(guild_id, user_id) {
            Some(s) => s,
            None => match &m.before_update {
                Some(before) if !before.user.id.is_empty() => {
                    snapshot_from_member(guild_id, before, None)
                }
                _ => {
                    self.cache
                        .set_member(guild_id, snapshot_from_member(guild_id, &m.member, tag));
                    return;
                }
            },
        };

        let eff_tag = tag.cloned().unwrap_or_else(|| old_snap.server_tag.clone());
        let new_snap = snapshot_from_member(guild_id, &m.member, Some(&eff_tag));
        self.cache.set_member(guild_id, new_snap.clone());

        let user_ref = format_user_ref(&m.member.user);

        if old_snap.nick != new_snap.nick {
            self.dispatch(
                client,
                LogEntry {
                    guild_id: guild_id.clone(),
                    event_type: LogEventType::MemberNickname,
                    title: "Nickname Changed".to_string(),
                    description: String::new(),
                    fields: vec![
                        LogField {
                            name: "Member".to_string(),
                            value: user_ref.clone(),
                            inline: true,
                        },
                        LogField {
                            name: "Before".to_string(),
                            value: value_or_none(&old_snap.nick),
                            inline: true,
                        },
                        LogField {
                            name: "After".to_string(),
                            value: value_or_none(&new_snap.nick),
                            inline: true,
                        },
                    ],
                    thumbnail_url: String::new(),
                    timestamp: Some((self.clock)()),
                },
            )
            .await;
        }

        if old_snap.guild_avatar != new_snap.guild_avatar
            || old_snap.user_avatar != new_snap.user_avatar
        {
            let old_url = member_effective_avatar_url(
                guild_id,
                user_id,
                &old_snap.guild_avatar,
                &old_snap.user_avatar,
            );
            let new_url = member_effective_avatar_url(
                guild_id,
                user_id,
                &new_snap.guild_avatar,
                &new_snap.user_avatar,
            );
            self.dispatch(
                client,
                LogEntry {
                    guild_id: guild_id.clone(),
                    event_type: LogEventType::MemberAvatar,
                    title: "Avatar Changed".to_string(),
                    description: String::new(),
                    fields: vec![
                        LogField {
                            name: "Member".to_string(),
                            value: user_ref.clone(),
                            inline: true,
                        },
                        LogField {
                            name: "Before".to_string(),
                            value: old_url,
                            inline: false,
                        },
                        LogField {
                            name: "After".to_string(),
                            value: new_url.clone(),
                            inline: false,
                        },
                    ],
                    thumbnail_url: new_url,
                    timestamp: Some((self.clock)()),
                },
            )
            .await;
        }

        if old_snap.username != new_snap.username || old_snap.global_name != new_snap.global_name {
            self.dispatch(
                client,
                LogEntry {
                    guild_id: guild_id.clone(),
                    event_type: LogEventType::MemberUsername,
                    title: "Username / Display Name Changed".to_string(),
                    description: String::new(),
                    fields: vec![
                        LogField {
                            name: "Member".to_string(),
                            value: user_ref.clone(),
                            inline: true,
                        },
                        LogField {
                            name: "Before".to_string(),
                            value: format_user_names(&old_snap.username, &old_snap.global_name),
                            inline: true,
                        },
                        LogField {
                            name: "After".to_string(),
                            value: format_user_names(&new_snap.username, &new_snap.global_name),
                            inline: true,
                        },
                    ],
                    thumbnail_url: String::new(),
                    timestamp: Some((self.clock)()),
                },
            )
            .await;
        }

        if tag.is_some() && old_snap.server_tag != new_snap.server_tag {
            self.dispatch(
                client,
                LogEntry {
                    guild_id: guild_id.clone(),
                    event_type: LogEventType::MemberServerTag,
                    title: "Server Tag Changed".to_string(),
                    description: String::new(),
                    fields: vec![
                        LogField {
                            name: "Member".to_string(),
                            value: user_ref.clone(),
                            inline: true,
                        },
                        LogField {
                            name: "Before".to_string(),
                            value: old_snap.server_tag.display(),
                            inline: true,
                        },
                        LogField {
                            name: "After".to_string(),
                            value: new_snap.server_tag.display(),
                            inline: true,
                        },
                    ],
                    thumbnail_url: String::new(),
                    timestamp: Some((self.clock)()),
                },
            )
            .await;
        }

        let (added, removed) = diff_string_sets(&old_snap.roles, &new_snap.roles);
        if !added.is_empty() || !removed.is_empty() {
            let mut fields = vec![LogField {
                name: "Member".to_string(),
                value: user_ref.clone(),
                inline: true,
            }];
            if !added.is_empty() {
                fields.push(LogField {
                    name: "Added Roles".to_string(),
                    value: format_role_list(client, guild_id, &added),
                    inline: false,
                });
            }
            if !removed.is_empty() {
                fields.push(LogField {
                    name: "Removed Roles".to_string(),
                    value: format_role_list(client, guild_id, &removed),
                    inline: false,
                });
            }
            self.dispatch(
                client,
                LogEntry {
                    guild_id: guild_id.clone(),
                    event_type: LogEventType::MemberRoles,
                    title: "Member Roles Updated".to_string(),
                    description: String::new(),
                    fields,
                    thumbnail_url: String::new(),
                    timestamp: Some((self.clock)()),
                },
            )
            .await;
        }

        if old_snap.boost_since != new_snap.boost_since {
            self.dispatch(
                client,
                LogEntry {
                    guild_id: guild_id.clone(),
                    event_type: LogEventType::MemberBoost,
                    title: "Server Boost Updated".to_string(),
                    description: String::new(),
                    fields: vec![
                        LogField {
                            name: "Member".to_string(),
                            value: user_ref.clone(),
                            inline: true,
                        },
                        LogField {
                            name: "Before".to_string(),
                            value: format_optional_time(old_snap.boost_since),
                            inline: true,
                        },
                        LogField {
                            name: "After".to_string(),
                            value: format_optional_time(new_snap.boost_since),
                            inline: true,
                        },
                    ],
                    thumbnail_url: String::new(),
                    timestamp: Some((self.clock)()),
                },
            )
            .await;
        }

        let now = self.cache.now();
        let old_to = active_timeout(old_snap.timeout_until, now);
        let new_to = active_timeout(new_snap.timeout_until, now);
        if old_to != new_to {
            let deduped = if new_to.is_some() {
                self.cache.consume_mod_action(guild_id, user_id, "timeout")
            } else {
                self.cache
                    .consume_mod_action(guild_id, user_id, "untimeout")
            };
            if !deduped {
                self.dispatch(
                    client,
                    LogEntry {
                        guild_id: guild_id.clone(),
                        event_type: LogEventType::MemberTimeout,
                        title: "Member Timeout Updated".to_string(),
                        description: String::new(),
                        fields: vec![
                            LogField {
                                name: "Member".to_string(),
                                value: user_ref.clone(),
                                inline: true,
                            },
                            LogField {
                                name: "Before".to_string(),
                                value: format_optional_time(old_to),
                                inline: true,
                            },
                            LogField {
                                name: "After".to_string(),
                                value: format_optional_time(new_to),
                                inline: true,
                            },
                        ],
                        thumbnail_url: String::new(),
                        timestamp: Some((self.clock)()),
                    },
                )
                .await;
            }
        }

        if old_snap.pending != new_snap.pending {
            self.dispatch(
                client,
                LogEntry {
                    guild_id: guild_id.clone(),
                    event_type: LogEventType::MemberPending,
                    title: "Membership Screening Updated".to_string(),
                    description: String::new(),
                    fields: vec![
                        LogField {
                            name: "Member".to_string(),
                            value: user_ref,
                            inline: true,
                        },
                        LogField {
                            name: "Before".to_string(),
                            value: old_snap.pending.to_string(),
                            inline: true,
                        },
                        LogField {
                            name: "After".to_string(),
                            value: new_snap.pending.to_string(),
                            inline: true,
                        },
                    ],
                    thumbnail_url: String::new(),
                    timestamp: Some((self.clock)()),
                },
            )
            .await;
        }
    }

    /// Diffs username, global name, global avatar, and server tag across all cached guilds for `u.user.id`.
    pub async fn on_user_update(
        &self,
        client: &Arc<dyn DiscordClient>,
        u: &UserUpdateEvent,
        tag: Option<&ServerTag>,
    ) {
        if u.user.id.is_empty() {
            return;
        }

        let guild_ids = self.cache.guilds_for_user(&u.user.id);
        for guild_id in guild_ids {
            let Some(old_snap) = self.cache.get_member(&guild_id, &u.user.id) else {
                continue;
            };

            let mut new_snap = old_snap.clone();
            new_snap.username = u.user.username.clone();
            new_snap.global_name = u.user.global_name.clone();
            new_snap.user_avatar = u.user.avatar.clone();
            if let Some(t) = tag {
                new_snap.server_tag = t.clone();
            }
            self.cache.set_member(&guild_id, new_snap.clone());

            let user_ref = format_user_ref(&u.user);

            if old_snap.username != new_snap.username
                || old_snap.global_name != new_snap.global_name
            {
                self.dispatch(
                    client,
                    LogEntry {
                        guild_id: guild_id.clone(),
                        event_type: LogEventType::MemberUsername,
                        title: "Username / Display Name Changed".to_string(),
                        description: String::new(),
                        fields: vec![
                            LogField {
                                name: "Member".to_string(),
                                value: user_ref.clone(),
                                inline: true,
                            },
                            LogField {
                                name: "Before".to_string(),
                                value: format_user_names(&old_snap.username, &old_snap.global_name),
                                inline: true,
                            },
                            LogField {
                                name: "After".to_string(),
                                value: format_user_names(&new_snap.username, &new_snap.global_name),
                                inline: true,
                            },
                        ],
                        thumbnail_url: String::new(),
                        timestamp: Some((self.clock)()),
                    },
                )
                .await;
            }

            if old_snap.user_avatar != new_snap.user_avatar {
                let old_url = user_avatar_url(&u.user.id, &old_snap.user_avatar);
                let new_url = user_avatar_url(&u.user.id, &new_snap.user_avatar);
                self.dispatch(
                    client,
                    LogEntry {
                        guild_id: guild_id.clone(),
                        event_type: LogEventType::MemberAvatar,
                        title: "Avatar Changed".to_string(),
                        description: String::new(),
                        fields: vec![
                            LogField {
                                name: "Member".to_string(),
                                value: user_ref.clone(),
                                inline: true,
                            },
                            LogField {
                                name: "Before".to_string(),
                                value: old_url,
                                inline: false,
                            },
                            LogField {
                                name: "After".to_string(),
                                value: new_url.clone(),
                                inline: false,
                            },
                        ],
                        thumbnail_url: new_url,
                        timestamp: Some((self.clock)()),
                    },
                )
                .await;
            }

            if tag.is_some() && old_snap.server_tag != new_snap.server_tag {
                self.dispatch(
                    client,
                    LogEntry {
                        guild_id: guild_id.clone(),
                        event_type: LogEventType::MemberServerTag,
                        title: "Server Tag Changed".to_string(),
                        description: String::new(),
                        fields: vec![
                            LogField {
                                name: "Member".to_string(),
                                value: user_ref,
                                inline: true,
                            },
                            LogField {
                                name: "Before".to_string(),
                                value: old_snap.server_tag.display(),
                                inline: true,
                            },
                            LogField {
                                name: "After".to_string(),
                                value: new_snap.server_tag.display(),
                                inline: true,
                            },
                        ],
                        thumbnail_url: String::new(),
                        timestamp: Some((self.clock)()),
                    },
                )
                .await;
            }
        }
    }

    pub async fn on_presence_update(
        &self,
        client: &Arc<dyn DiscordClient>,
        p: &PresenceUpdateEvent,
    ) {
        self.on_presence_update_with_profile(client, p, None).await;
    }

    pub async fn on_presence_update_with_profile(
        &self,
        client: &Arc<dyn DiscordClient>,
        p: &PresenceUpdateEvent,
        patch: Option<&PresenceProfilePatch>,
    ) {
        if p.guild_id.is_empty() || p.presence.user.id.is_empty() {
            return;
        }

        let user_ref = format_user_ref(&p.presence.user);

        // 1. Optional partial profile diff against cached member snapshot.
        if let Some(patch) = patch {
            if patch.has_username
                || patch.has_global_name
                || patch.has_avatar
                || patch.has_server_tag
            {
                if let Some(old_member) = self.cache.get_member(&p.guild_id, &p.presence.user.id) {
                    let mut new_member = old_member.clone();
                    if patch.has_username {
                        new_member.username = p.presence.user.username.clone();
                    }
                    if patch.has_global_name {
                        new_member.global_name = p.presence.user.global_name.clone();
                    }
                    if patch.has_avatar {
                        new_member.user_avatar = p.presence.user.avatar.clone();
                    }
                    if patch.has_server_tag {
                        new_member.server_tag = patch.server_tag.clone();
                    }
                    self.cache.set_member(&p.guild_id, new_member.clone());

                    if old_member.username != new_member.username
                        || old_member.global_name != new_member.global_name
                    {
                        self.dispatch(
                            client,
                            LogEntry {
                                guild_id: p.guild_id.clone(),
                                event_type: LogEventType::MemberUsername,
                                title: "Username / Display Name Changed".to_string(),
                                description: String::new(),
                                fields: vec![
                                    LogField {
                                        name: "Member".to_string(),
                                        value: user_ref.clone(),
                                        inline: true,
                                    },
                                    LogField {
                                        name: "Before".to_string(),
                                        value: format_user_names(
                                            &old_member.username,
                                            &old_member.global_name,
                                        ),
                                        inline: true,
                                    },
                                    LogField {
                                        name: "After".to_string(),
                                        value: format_user_names(
                                            &new_member.username,
                                            &new_member.global_name,
                                        ),
                                        inline: true,
                                    },
                                ],
                                thumbnail_url: String::new(),
                                timestamp: Some((self.clock)()),
                            },
                        )
                        .await;
                    }

                    if patch.has_avatar && old_member.user_avatar != new_member.user_avatar {
                        let old_url = user_avatar_url(&p.presence.user.id, &old_member.user_avatar);
                        let new_url = user_avatar_url(&p.presence.user.id, &new_member.user_avatar);
                        self.dispatch(
                            client,
                            LogEntry {
                                guild_id: p.guild_id.clone(),
                                event_type: LogEventType::MemberAvatar,
                                title: "Avatar Changed".to_string(),
                                description: String::new(),
                                fields: vec![
                                    LogField {
                                        name: "Member".to_string(),
                                        value: user_ref.clone(),
                                        inline: true,
                                    },
                                    LogField {
                                        name: "Before".to_string(),
                                        value: old_url,
                                        inline: false,
                                    },
                                    LogField {
                                        name: "After".to_string(),
                                        value: new_url.clone(),
                                        inline: false,
                                    },
                                ],
                                thumbnail_url: new_url,
                                timestamp: Some((self.clock)()),
                            },
                        )
                        .await;
                    }

                    if patch.has_server_tag && old_member.server_tag != new_member.server_tag {
                        self.dispatch(
                            client,
                            LogEntry {
                                guild_id: p.guild_id.clone(),
                                event_type: LogEventType::MemberServerTag,
                                title: "Server Tag Changed".to_string(),
                                description: String::new(),
                                fields: vec![
                                    LogField {
                                        name: "Member".to_string(),
                                        value: user_ref.clone(),
                                        inline: true,
                                    },
                                    LogField {
                                        name: "Before".to_string(),
                                        value: old_member.server_tag.display(),
                                        inline: true,
                                    },
                                    LogField {
                                        name: "After".to_string(),
                                        value: new_member.server_tag.display(),
                                        inline: true,
                                    },
                                ],
                                thumbnail_url: String::new(),
                                timestamp: Some((self.clock)()),
                            },
                        )
                        .await;
                    }
                }
            }
        }

        // 2. Presence status, game, music, custom status, and client platform status diffs.
        let old_snap = self
            .cache
            .get_presence(&p.guild_id, &p.presence.user.id)
            .unwrap_or_default();
        let new_snap = snapshot_from_presence(&p.presence, Some(&old_snap));
        self.cache
            .set_presence(&p.guild_id, &p.presence.user.id, new_snap.clone());

        let old_status = if old_snap.status.is_empty() {
            "offline"
        } else {
            &old_snap.status
        };
        if !p.presence.status.is_empty() && old_status != p.presence.status {
            self.dispatch(
                client,
                LogEntry {
                    guild_id: p.guild_id.clone(),
                    event_type: LogEventType::PresenceStatus,
                    title: "Status Updated".to_string(),
                    description: String::new(),
                    fields: vec![
                        LogField {
                            name: "Member".to_string(),
                            value: user_ref.clone(),
                            inline: true,
                        },
                        LogField {
                            name: "Before".to_string(),
                            value: old_status.to_string(),
                            inline: true,
                        },
                        LogField {
                            name: "After".to_string(),
                            value: p.presence.status.clone(),
                            inline: true,
                        },
                    ],
                    thumbnail_url: String::new(),
                    timestamp: Some((self.clock)()),
                },
            )
            .await;
        }

        if old_snap.game_key != new_snap.game_key {
            self.dispatch(
                client,
                LogEntry {
                    guild_id: p.guild_id.clone(),
                    event_type: LogEventType::PresenceGame,
                    title: "Activity Updated".to_string(),
                    description: String::new(),
                    fields: vec![
                        LogField {
                            name: "Member".to_string(),
                            value: user_ref.clone(),
                            inline: true,
                        },
                        LogField {
                            name: "Before".to_string(),
                            value: value_or_none(&old_snap.game_display),
                            inline: true,
                        },
                        LogField {
                            name: "After".to_string(),
                            value: value_or_none(&new_snap.game_display),
                            inline: true,
                        },
                    ],
                    thumbnail_url: String::new(),
                    timestamp: Some((self.clock)()),
                },
            )
            .await;
        }

        if old_snap.music_key != new_snap.music_key {
            self.dispatch(
                client,
                LogEntry {
                    guild_id: p.guild_id.clone(),
                    event_type: LogEventType::PresenceMusic,
                    title: "Music Listening Updated".to_string(),
                    description: String::new(),
                    fields: vec![
                        LogField {
                            name: "Member".to_string(),
                            value: user_ref.clone(),
                            inline: true,
                        },
                        LogField {
                            name: "Before".to_string(),
                            value: value_or_none(&old_snap.music_display),
                            inline: true,
                        },
                        LogField {
                            name: "After".to_string(),
                            value: value_or_none(&new_snap.music_display),
                            inline: true,
                        },
                    ],
                    thumbnail_url: String::new(),
                    timestamp: Some((self.clock)()),
                },
            )
            .await;
        }

        if old_snap.custom_status_key != new_snap.custom_status_key {
            self.dispatch(
                client,
                LogEntry {
                    guild_id: p.guild_id.clone(),
                    event_type: LogEventType::PresenceCustomStatus,
                    title: "Custom Status Updated".to_string(),
                    description: String::new(),
                    fields: vec![
                        LogField {
                            name: "Member".to_string(),
                            value: user_ref.clone(),
                            inline: true,
                        },
                        LogField {
                            name: "Before".to_string(),
                            value: value_or_none(&old_snap.custom_status_display),
                            inline: true,
                        },
                        LogField {
                            name: "After".to_string(),
                            value: value_or_none(&new_snap.custom_status_display),
                            inline: true,
                        },
                    ],
                    thumbnail_url: String::new(),
                    timestamp: Some((self.clock)()),
                },
            )
            .await;
        }

        let (old_client_key, old_client_display) = if old_snap.client_status_key.is_empty() {
            format_client_status(&LogClientStatus::default())
        } else {
            (
                old_snap.client_status_key.clone(),
                old_snap.client_status_display.clone(),
            )
        };
        if old_client_key != new_snap.client_status_key {
            self.dispatch(
                client,
                LogEntry {
                    guild_id: p.guild_id.clone(),
                    event_type: LogEventType::PresenceClientStatus,
                    title: "Client Status Updated".to_string(),
                    description: String::new(),
                    fields: vec![
                        LogField {
                            name: "Member".to_string(),
                            value: user_ref,
                            inline: true,
                        },
                        LogField {
                            name: "Before".to_string(),
                            value: old_client_display,
                            inline: false,
                        },
                        LogField {
                            name: "After".to_string(),
                            value: new_snap.client_status_display,
                            inline: false,
                        },
                    ],
                    thumbnail_url: String::new(),
                    timestamp: Some((self.clock)()),
                },
            )
            .await;
        }
    }

    pub async fn on_typing_start(&self, client: &Arc<dyn DiscordClient>, t: &TypingStartEvent) {
        if t.guild_id.is_empty() || t.user_id.is_empty() {
            return;
        }
        let bot_id = client.bot_user_id();
        if !bot_id.is_empty() && t.user_id == bot_id {
            return;
        }

        let ts = if t.timestamp > 0 {
            Utc.timestamp_opt(t.timestamp, 0)
                .single()
                .unwrap_or_else(|| (self.clock)())
        } else {
            (self.clock)()
        };

        self.dispatch(
            client,
            LogEntry {
                guild_id: t.guild_id.clone(),
                event_type: LogEventType::TypingStart,
                title: "Typing Started".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Member".to_string(),
                        value: format!("<@{}>", t.user_id),
                        inline: true,
                    },
                    LogField {
                        name: "Channel".to_string(),
                        value: format_channel_ref(client, &t.channel_id),
                        inline: true,
                    },
                    LogField {
                        name: "At".to_string(),
                        value: ts.to_rfc3339_opts(SecondsFormat::Secs, true),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some(ts),
            },
        )
        .await;
    }

    pub async fn on_voice_state_update(
        &self,
        client: &Arc<dyn DiscordClient>,
        v: &VoiceStateUpdateEvent,
    ) {
        if v.guild_id.is_empty() || v.user_id.is_empty() {
            return;
        }

        let (old_snap, has_old) = match self.cache.get_voice_state(&v.guild_id, &v.user_id) {
            Some(s) => (s, true),
            None => match &v.before_update {
                Some(b) => (snapshot_from_voice_input(b), true),
                None => (Default::default(), false),
            },
        };

        if v.channel_id.is_empty() {
            self.cache.delete_voice_state(&v.guild_id, &v.user_id);
        } else {
            self.cache.set_voice_state(
                &v.guild_id,
                &v.user_id,
                snapshot_from_voice_input(&VoiceStateSnapshotInput {
                    channel_id: v.channel_id.clone(),
                    mute: v.mute,
                    self_mute: v.self_mute,
                    deaf: v.deaf,
                    self_deaf: v.self_deaf,
                    self_stream: v.self_stream,
                    self_video: v.self_video,
                    suppress: v.suppress,
                }),
            );
        }

        let member_ref = format!("<@{}>", v.user_id);

        if (!has_old || old_snap.channel_id.is_empty()) && !v.channel_id.is_empty() {
            self.dispatch(
                client,
                LogEntry {
                    guild_id: v.guild_id.clone(),
                    event_type: LogEventType::VoiceJoin,
                    title: "Voice Channel Joined".to_string(),
                    description: String::new(),
                    fields: vec![
                        LogField {
                            name: "Member".to_string(),
                            value: member_ref.clone(),
                            inline: true,
                        },
                        LogField {
                            name: "Channel".to_string(),
                            value: format_channel_ref(client, &v.channel_id),
                            inline: true,
                        },
                    ],
                    thumbnail_url: String::new(),
                    timestamp: Some((self.clock)()),
                },
            )
            .await;
        } else if has_old && !old_snap.channel_id.is_empty() && v.channel_id.is_empty() {
            self.dispatch(
                client,
                LogEntry {
                    guild_id: v.guild_id.clone(),
                    event_type: LogEventType::VoiceLeave,
                    title: "Voice Channel Left".to_string(),
                    description: String::new(),
                    fields: vec![
                        LogField {
                            name: "Member".to_string(),
                            value: member_ref.clone(),
                            inline: true,
                        },
                        LogField {
                            name: "Channel".to_string(),
                            value: format_channel_ref(client, &old_snap.channel_id),
                            inline: true,
                        },
                    ],
                    thumbnail_url: String::new(),
                    timestamp: Some((self.clock)()),
                },
            )
            .await;
        } else if has_old
            && !old_snap.channel_id.is_empty()
            && !v.channel_id.is_empty()
            && old_snap.channel_id != v.channel_id
        {
            self.dispatch(
                client,
                LogEntry {
                    guild_id: v.guild_id.clone(),
                    event_type: LogEventType::VoiceMove,
                    title: "Voice Channel Moved".to_string(),
                    description: String::new(),
                    fields: vec![
                        LogField {
                            name: "Member".to_string(),
                            value: member_ref.clone(),
                            inline: true,
                        },
                        LogField {
                            name: "From".to_string(),
                            value: format_channel_ref(client, &old_snap.channel_id),
                            inline: true,
                        },
                        LogField {
                            name: "To".to_string(),
                            value: format_channel_ref(client, &v.channel_id),
                            inline: true,
                        },
                    ],
                    thumbnail_url: String::new(),
                    timestamp: Some((self.clock)()),
                },
            )
            .await;
        }

        let active_ch = first_non_empty(&v.channel_id, &old_snap.channel_id);

        if has_old && (old_snap.self_mute != v.self_mute || old_snap.mute != v.mute) {
            let mut details = Vec::new();
            if old_snap.self_mute != v.self_mute {
                details.push(format!(
                    "Self Mute: {} -> {}",
                    old_snap.self_mute, v.self_mute
                ));
            }
            if old_snap.mute != v.mute {
                details.push(format!("Server Mute: {} -> {}", old_snap.mute, v.mute));
            }
            self.dispatch(
                client,
                LogEntry {
                    guild_id: v.guild_id.clone(),
                    event_type: LogEventType::VoiceMute,
                    title: "Voice Mute Updated".to_string(),
                    description: String::new(),
                    fields: vec![
                        LogField {
                            name: "Member".to_string(),
                            value: member_ref.clone(),
                            inline: true,
                        },
                        LogField {
                            name: "Channel".to_string(),
                            value: format_channel_ref(client, active_ch),
                            inline: true,
                        },
                        LogField {
                            name: "State".to_string(),
                            value: details.join("\n"),
                            inline: false,
                        },
                    ],
                    thumbnail_url: String::new(),
                    timestamp: Some((self.clock)()),
                },
            )
            .await;
        }

        if has_old && (old_snap.self_deaf != v.self_deaf || old_snap.deaf != v.deaf) {
            let mut details = Vec::new();
            if old_snap.self_deaf != v.self_deaf {
                details.push(format!(
                    "Self Deafen: {} -> {}",
                    old_snap.self_deaf, v.self_deaf
                ));
            }
            if old_snap.deaf != v.deaf {
                details.push(format!("Server Deafen: {} -> {}", old_snap.deaf, v.deaf));
            }
            self.dispatch(
                client,
                LogEntry {
                    guild_id: v.guild_id.clone(),
                    event_type: LogEventType::VoiceDeafen,
                    title: "Voice Deafen Updated".to_string(),
                    description: String::new(),
                    fields: vec![
                        LogField {
                            name: "Member".to_string(),
                            value: member_ref.clone(),
                            inline: true,
                        },
                        LogField {
                            name: "Channel".to_string(),
                            value: format_channel_ref(client, active_ch),
                            inline: true,
                        },
                        LogField {
                            name: "State".to_string(),
                            value: details.join("\n"),
                            inline: false,
                        },
                    ],
                    thumbnail_url: String::new(),
                    timestamp: Some((self.clock)()),
                },
            )
            .await;
        }

        if has_old && old_snap.self_stream != v.self_stream {
            self.dispatch(
                client,
                LogEntry {
                    guild_id: v.guild_id.clone(),
                    event_type: LogEventType::VoiceStream,
                    title: "Voice Stream Updated".to_string(),
                    description: String::new(),
                    fields: vec![
                        LogField {
                            name: "Member".to_string(),
                            value: member_ref.clone(),
                            inline: true,
                        },
                        LogField {
                            name: "Channel".to_string(),
                            value: format_channel_ref(client, active_ch),
                            inline: true,
                        },
                        LogField {
                            name: "State".to_string(),
                            value: format!(
                                "Streaming: {} -> {}",
                                old_snap.self_stream, v.self_stream
                            ),
                            inline: false,
                        },
                    ],
                    thumbnail_url: String::new(),
                    timestamp: Some((self.clock)()),
                },
            )
            .await;
        }

        if has_old && old_snap.self_video != v.self_video {
            self.dispatch(
                client,
                LogEntry {
                    guild_id: v.guild_id.clone(),
                    event_type: LogEventType::VoiceVideo,
                    title: "Voice Video Updated".to_string(),
                    description: String::new(),
                    fields: vec![
                        LogField {
                            name: "Member".to_string(),
                            value: member_ref.clone(),
                            inline: true,
                        },
                        LogField {
                            name: "Channel".to_string(),
                            value: format_channel_ref(client, active_ch),
                            inline: true,
                        },
                        LogField {
                            name: "State".to_string(),
                            value: format!("Camera: {} -> {}", old_snap.self_video, v.self_video),
                            inline: false,
                        },
                    ],
                    thumbnail_url: String::new(),
                    timestamp: Some((self.clock)()),
                },
            )
            .await;
        }

        if has_old && old_snap.suppress != v.suppress {
            self.dispatch(
                client,
                LogEntry {
                    guild_id: v.guild_id.clone(),
                    event_type: LogEventType::VoiceSuppress,
                    title: "Stage Speaker Suppress Updated".to_string(),
                    description: String::new(),
                    fields: vec![
                        LogField {
                            name: "Member".to_string(),
                            value: member_ref,
                            inline: true,
                        },
                        LogField {
                            name: "Channel".to_string(),
                            value: format_channel_ref(client, active_ch),
                            inline: true,
                        },
                        LogField {
                            name: "State".to_string(),
                            value: format!("Suppressed: {} -> {}", old_snap.suppress, v.suppress),
                            inline: false,
                        },
                    ],
                    thumbnail_url: String::new(),
                    timestamp: Some((self.clock)()),
                },
            )
            .await;
        }
    }

    pub async fn on_stage_instance_create(
        &self,
        client: &Arc<dyn DiscordClient>,
        st: &StageInstanceEvent,
    ) {
        if st.guild_id.is_empty() || st.id.is_empty() {
            return;
        }
        self.cache.set_stage(snapshot_from_stage(st));
        self.dispatch(
            client,
            LogEntry {
                guild_id: st.guild_id.clone(),
                event_type: LogEventType::StageCreate,
                title: "Stage Started".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Channel".to_string(),
                        value: format_channel_ref(client, &st.channel_id),
                        inline: true,
                    },
                    LogField {
                        name: "Topic".to_string(),
                        value: value_or_none(&st.topic),
                        inline: true,
                    },
                    LogField {
                        name: "Privacy".to_string(),
                        value: stage_privacy_label(st.privacy_level),
                        inline: true,
                    },
                    LogField {
                        name: "Stage ID".to_string(),
                        value: st.id.clone(),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_stage_instance_update(
        &self,
        client: &Arc<dyn DiscordClient>,
        st: &StageInstanceEvent,
    ) {
        if st.guild_id.is_empty() || st.id.is_empty() {
            return;
        }
        let new_snap = snapshot_from_stage(st);
        let old_snap = self.cache.get_stage(&st.id);
        self.cache.set_stage(new_snap.clone());
        let Some(old_snap) = old_snap else {
            return;
        };

        let mut changes = Vec::new();
        if old_snap.topic != new_snap.topic {
            changes.push(format!(
                "Topic: {} -> {}",
                value_or_none(&old_snap.topic),
                value_or_none(&new_snap.topic)
            ));
        }
        if old_snap.privacy_level != new_snap.privacy_level {
            changes.push(format!(
                "Privacy: {} -> {}",
                stage_privacy_label(old_snap.privacy_level),
                stage_privacy_label(new_snap.privacy_level)
            ));
        }
        if old_snap.channel_id != new_snap.channel_id {
            changes.push(format!(
                "Channel: {} -> {}",
                format_optional_channel(&old_snap.channel_id),
                format_optional_channel(&new_snap.channel_id)
            ));
        }
        if old_snap.discoverable_disabled != new_snap.discoverable_disabled {
            changes.push(format!(
                "Discoverable Disabled: {} -> {}",
                old_snap.discoverable_disabled, new_snap.discoverable_disabled
            ));
        }
        if old_snap.guild_scheduled_event_id != new_snap.guild_scheduled_event_id {
            changes.push(format!(
                "Scheduled Event: {} -> {}",
                value_or_none(&old_snap.guild_scheduled_event_id),
                value_or_none(&new_snap.guild_scheduled_event_id)
            ));
        }

        if changes.is_empty() {
            return;
        }

        self.dispatch(
            client,
            LogEntry {
                guild_id: st.guild_id.clone(),
                event_type: LogEventType::StageUpdate,
                title: "Stage Updated".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Channel".to_string(),
                        value: format_channel_ref(client, &st.channel_id),
                        inline: true,
                    },
                    LogField {
                        name: "Stage ID".to_string(),
                        value: st.id.clone(),
                        inline: true,
                    },
                    LogField {
                        name: "Changes".to_string(),
                        value: changes.join("\n"),
                        inline: false,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_stage_instance_delete(
        &self,
        client: &Arc<dyn DiscordClient>,
        st: &StageInstanceEvent,
    ) {
        if st.guild_id.is_empty() || st.id.is_empty() {
            return;
        }
        let cached = self.cache.pop_stage(&st.id);
        let topic = if st.topic.is_empty() {
            cached.as_ref().map(|c| c.topic.as_str()).unwrap_or("")
        } else {
            &st.topic
        };
        let channel_id = first_non_empty(
            &st.channel_id,
            cached.as_ref().map(|c| c.channel_id.as_str()).unwrap_or(""),
        );

        self.dispatch(
            client,
            LogEntry {
                guild_id: st.guild_id.clone(),
                event_type: LogEventType::StageDelete,
                title: "Stage Ended".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Channel".to_string(),
                        value: format_channel_ref(client, channel_id),
                        inline: true,
                    },
                    LogField {
                        name: "Topic".to_string(),
                        value: value_or_none(topic),
                        inline: true,
                    },
                    LogField {
                        name: "Stage ID".to_string(),
                        value: st.id.clone(),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }
}

fn active_timeout(t: Option<DateTime<Utc>>, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    t.filter(|dt| *dt > now)
}

pub(crate) fn format_optional_time(t: Option<DateTime<Utc>>) -> String {
    match t {
        None => "(none)".to_string(),
        Some(dt) => dt.format("%Y-%m-%d %H:%M:%S UTC").to_string(),
    }
}

fn stage_privacy_label(p: u8) -> String {
    match p {
        1 => "Public".to_string(),
        2 => "Guild Only".to_string(),
        _ => format!("Level({p})"),
    }
}
