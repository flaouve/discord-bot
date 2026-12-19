pub mod cache;
pub mod formatter;
pub mod handlers_members;
pub mod handlers_messages;
pub mod handlers_server;
pub mod service;
pub mod types;

pub use cache::{
    AutoModRuleSnapshot, CachedMessage, ChannelSnapshot, ClockFn, EmojiSnapshot, GuildSnapshot,
    MemberSnapshot, OverwriteSnapshot, PresenceSnapshot, RoleSnapshot, ScheduledEventSnapshot,
    StageSnapshot, StateCache, StickerSnapshot, VoiceSnapshot, MAX_CACHED_MESSAGES_PER_GUILD,
    MOD_ACTION_DEDUP_TTL,
};
pub use formatter::{
    embed_total_chars, format_bulk_delete_snippets, format_bulk_delete_snippets_with_limits,
    render_embed, render_embed_with_color, render_plain_text, sanitize_plain_mentions, slice_utf8,
    truncate_text,
};
pub use service::LoggingService;
pub use types::{
    extract_guild_create_server_tags, extract_guild_members_chunk_server_tags,
    extract_member_event_server_tag, extract_presence_profile_patch, extract_reaction_remove_emoji,
    extract_stage_instance_json, extract_user_update_server_tag, parse_server_tag_from_user_json,
    AutoModActionExecutionEvent, AutoModRuleEvent, ChannelEvent, ChannelPinsUpdateEvent,
    ChannelUpdateEvent, CommandPermissionsUpdateEvent, GuildAuditLogEntryEvent, GuildBanEvent,
    GuildCreateEvent, GuildEmojisUpdateEvent, GuildIntegrationsUpdateEvent, GuildMemberAddEvent,
    GuildMemberRemoveEvent, GuildMemberUpdateEvent, GuildMembersChunkEvent, GuildRoleDeleteEvent,
    GuildRoleEvent, GuildScheduledEvent, GuildScheduledEventUserEvent, GuildStickersUpdateEvent,
    GuildUpdateEvent, IntegrationDeleteEvent, IntegrationEvent, InviteCreateEvent,
    InviteDeleteEvent, LogActivity, LogActivityType, LogAttachment, LogAutoModActionType,
    LogAutoModTriggerType, LogClientStatus, LogEmoji, LogEntry, LogField, LogGuild, LogMember,
    LogMessage, LogOverwrite, LogPresence, LogRole, LogScheduledEventEntityType,
    LogScheduledEventStatus, LogStagePrivacyLevel, LogSticker, LogUser, MessageCreateEvent,
    MessageDeleteBulkEvent, MessageDeleteEvent, MessagePollVoteEvent, MessageReactionAddEvent,
    MessageReactionRemoveAllEvent, MessageReactionRemoveEvent, MessageUpdateEvent,
    PresenceProfilePatch, PresenceUpdateEvent, ReactionRemoveEmojiEvent, ServerTag,
    StageInstanceEvent, ThreadListSyncEvent, ThreadMemberUpdateEvent, ThreadMembersUpdateEvent,
    ThreadUpdateEvent, TypingStartEvent, UserUpdateEvent, VoiceStateSnapshotInput,
    VoiceStateUpdateEvent, WebhooksUpdateEvent,
};

/// Typed Serenity 0.12 -> `LoggingService` conversion helpers for Milestone 3's `EventHandler`.
pub mod serenity_bridge {
    use std::collections::HashMap;
    use std::sync::Arc;

    use chrono::{DateTime, SecondsFormat, Utc};
    use serenity::all::{
        Action as SAutoModAction, ActionExecution, ActivityType, AuditLogEntry,
        ChannelPinsUpdateEvent as SChannelPinsUpdateEvent, CommandPermissions, Emoji, Guild,
        GuildChannel, GuildMemberUpdateEvent as SGuildMemberUpdateEvent,
        GuildMembersChunkEvent as SGuildMembersChunkEvent, GuildScheduledEventUserAddEvent,
        GuildScheduledEventUserRemoveEvent, Integration, InviteCreateEvent as SInviteCreateEvent,
        InviteDeleteEvent as SInviteDeleteEvent, Member, Message,
        MessagePollVoteAddEvent as SMessagePollVoteAddEvent,
        MessagePollVoteRemoveEvent as SMessagePollVoteRemoveEvent,
        MessageUpdateEvent as SMessageUpdateEvent, PartialGuild, PartialGuildChannel,
        PermissionOverwriteType, Presence, PrimaryGuild, Reaction, ReactionType, Role,
        Rule as SAutoModRule, ScheduledEvent, ScheduledEventStatus, ScheduledEventType,
        StageInstance, Sticker, ThreadListSyncEvent as SThreadListSyncEvent, ThreadMember,
        ThreadMembersUpdateEvent as SThreadMembersUpdateEvent, Timestamp, TriggerType,
        TypingStartEvent as STypingStartEvent, User, VoiceState,
    };

    use crate::bot::DiscordClient;

    use super::service::LoggingService;
    use super::types::*;

    pub fn server_tag_from_primary_guild(pg: &PrimaryGuild) -> ServerTag {
        let enabled = pg.identity_enabled.unwrap_or(false);
        let tag = pg.tag.as_deref().unwrap_or("").trim().to_string();
        if !enabled || tag.is_empty() {
            return ServerTag::default();
        }
        ServerTag {
            identity_guild_id: pg
                .identity_guild_id
                .map(|g| g.get().to_string())
                .unwrap_or_default(),
            identity_enabled: true,
            tag,
            badge: pg.badge.as_ref().map(|b| b.to_string()).unwrap_or_default(),
        }
    }

    pub fn from_user(u: &User) -> LogUser {
        LogUser {
            id: u.id.get().to_string(),
            username: u.name.clone(),
            discriminator: u
                .discriminator
                .map(|d| format!("{:04}", d.get()))
                .unwrap_or_else(|| "0".to_string()),
            global_name: u.global_name.clone().unwrap_or_default(),
            avatar: u.avatar.as_ref().map(|a| a.to_string()).unwrap_or_default(),
        }
    }

    pub fn from_member(m: &Member) -> LogMember {
        LogMember {
            guild_id: m.guild_id.get().to_string(),
            user: from_user(&m.user),
            nick: m.nick.clone().unwrap_or_default(),
            avatar: m.avatar.as_ref().map(|a| a.to_string()).unwrap_or_default(),
            roles: m.roles.iter().map(|r| r.get().to_string()).collect(),
            premium_since: m.premium_since.map(ts_to_utc),
            communication_disabled_until: m.communication_disabled_until.map(ts_to_utc),
            pending: m.pending,
        }
    }

    pub fn from_guild_channel(c: &GuildChannel) -> ChannelEvent {
        let overwrites = c
            .permission_overwrites
            .iter()
            .map(|ow| match ow.kind {
                PermissionOverwriteType::Role(rid) => LogOverwrite {
                    id: rid.get().to_string(),
                    kind: 0,
                    allow: ow.allow.bits(),
                    deny: ow.deny.bits(),
                },
                PermissionOverwriteType::Member(uid) => LogOverwrite {
                    id: uid.get().to_string(),
                    kind: 1,
                    allow: ow.allow.bits(),
                    deny: ow.deny.bits(),
                },
                _ => LogOverwrite {
                    id: String::new(),
                    kind: 255,
                    allow: ow.allow.bits(),
                    deny: ow.deny.bits(),
                },
            })
            .collect();
        let (archived, locked, auto_archive_duration, invitable) = match c.thread_metadata {
            Some(tm) => (
                tm.archived,
                tm.locked,
                u16::from(tm.auto_archive_duration) as i32,
                tm.invitable,
            ),
            None => (false, false, 0, false),
        };
        ChannelEvent {
            id: c.id.get().to_string(),
            guild_id: c.guild_id.get().to_string(),
            name: c.name.clone(),
            topic: c.topic.clone().unwrap_or_default(),
            channel_type: u8::from(c.kind),
            nsfw: c.nsfw,
            rate_limit_per_user: c.rate_limit_per_user.unwrap_or(0) as i32,
            bitrate: c.bitrate.unwrap_or(0) as i32,
            user_limit: c.user_limit.unwrap_or(0) as i32,
            parent_id: c.parent_id.map(|p| p.get().to_string()).unwrap_or_default(),
            permission_overwrites: overwrites,
            archived,
            locked,
            auto_archive_duration,
            invitable,
            applied_tags: c.applied_tags.iter().map(|t| t.get().to_string()).collect(),
        }
    }

    pub fn from_partial_guild_channel(c: &PartialGuildChannel) -> ChannelEvent {
        ChannelEvent {
            id: c.id.get().to_string(),
            guild_id: c.guild_id.get().to_string(),
            name: String::new(),
            channel_type: u8::from(c.kind),
            parent_id: c.parent_id.get().to_string(),
            ..Default::default()
        }
    }

    pub fn from_role(r: &Role) -> LogRole {
        LogRole {
            id: r.id.get().to_string(),
            name: r.name.clone(),
            color: r.colour.0,
            hoist: r.hoist,
            mentionable: r.mentionable,
            permissions: r.permissions.bits(),
            position: r.position as i32,
        }
    }

    pub fn from_emoji(e: &Emoji) -> LogEmoji {
        LogEmoji {
            id: e.id.get().to_string(),
            name: e.name.clone(),
            animated: e.animated,
        }
    }

    pub fn from_reaction_type(r: &ReactionType) -> LogEmoji {
        match r {
            ReactionType::Custom { animated, id, name } => LogEmoji {
                id: id.get().to_string(),
                name: name.clone().unwrap_or_default(),
                animated: *animated,
            },
            ReactionType::Unicode(u) => LogEmoji {
                id: String::new(),
                name: u.clone(),
                animated: false,
            },
            _ => LogEmoji::default(),
        }
    }

    pub fn from_sticker(s: &Sticker) -> LogSticker {
        LogSticker {
            id: s.id.get().to_string(),
            name: s.name.clone(),
            description: s.description.clone().unwrap_or_default(),
            tags: s.tags.join(", "),
            format_type: u8::from(s.format_type),
            available: s.available,
        }
    }

    pub fn from_stage_instance(st: &StageInstance) -> StageInstanceEvent {
        StageInstanceEvent {
            id: st.id.get().to_string(),
            guild_id: st.guild_id.get().to_string(),
            channel_id: st.channel_id.get().to_string(),
            topic: st.topic.clone(),
            privacy_level: u8::from(st.privacy_level),
            discoverable_disabled: st.discoverable_disabled,
            guild_scheduled_event_id: st
                .guild_scheduled_event_id
                .map(|id| id.get().to_string())
                .unwrap_or_default(),
        }
    }

    pub fn from_voice_state(vs: &VoiceState, before: Option<&VoiceState>) -> VoiceStateUpdateEvent {
        VoiceStateUpdateEvent {
            guild_id: vs.guild_id.map(|g| g.get().to_string()).unwrap_or_default(),
            user_id: vs.user_id.get().to_string(),
            channel_id: vs
                .channel_id
                .map(|c| c.get().to_string())
                .unwrap_or_default(),
            mute: vs.mute,
            self_mute: vs.self_mute,
            deaf: vs.deaf,
            self_deaf: vs.self_deaf,
            self_stream: vs.self_stream.unwrap_or(false),
            self_video: vs.self_video,
            suppress: vs.suppress,
            before_update: before.map(|b| VoiceStateSnapshotInput {
                channel_id: b
                    .channel_id
                    .map(|c| c.get().to_string())
                    .unwrap_or_default(),
                mute: b.mute,
                self_mute: b.self_mute,
                deaf: b.deaf,
                self_deaf: b.self_deaf,
                self_stream: b.self_stream.unwrap_or(false),
                self_video: b.self_video,
                suppress: b.suppress,
            }),
        }
    }

    pub fn from_presence(p: &Presence) -> (PresenceUpdateEvent, PresenceProfilePatch) {
        let patch = PresenceProfilePatch {
            has_username: p.user.name.is_some(),
            has_global_name: p.user.global_name.is_some(),
            has_avatar: p.user.avatar.is_some(),
            has_server_tag: p.user.primary_guild.is_some(),
            server_tag: p
                .user
                .primary_guild
                .as_ref()
                .map(server_tag_from_primary_guild)
                .unwrap_or_default(),
        };

        let cs = p
            .client_status
            .as_ref()
            .map(|c| LogClientStatus {
                desktop: c.desktop.map(|s| s.name().to_string()).unwrap_or_default(),
                mobile: c.mobile.map(|s| s.name().to_string()).unwrap_or_default(),
                web: c.web.map(|s| s.name().to_string()).unwrap_or_default(),
            })
            .unwrap_or_default();

        let activities = p
            .activities
            .iter()
            .filter_map(|a| {
                let kind = match a.kind {
                    ActivityType::Playing => LogActivityType::Game,
                    ActivityType::Streaming => LogActivityType::Streaming,
                    ActivityType::Listening => LogActivityType::Listening,
                    ActivityType::Watching => LogActivityType::Watching,
                    ActivityType::Custom => LogActivityType::Custom,
                    ActivityType::Competing => LogActivityType::Competing,
                    _ => return None,
                };
                Some(LogActivity {
                    kind,
                    name: a.name.clone(),
                    details: a.details.clone().unwrap_or_default(),
                    state: a.state.clone().unwrap_or_default(),
                    large_text: a
                        .assets
                        .as_ref()
                        .and_then(|as_| as_.large_text.clone())
                        .unwrap_or_default(),
                    emoji: a
                        .emoji
                        .as_ref()
                        .map(|em| LogEmoji {
                            id: em.id.map(|i| i.get().to_string()).unwrap_or_default(),
                            name: em.name.clone(),
                            animated: em.animated.unwrap_or(false),
                        })
                        .unwrap_or_default(),
                })
            })
            .collect();

        let ev = PresenceUpdateEvent {
            guild_id: p.guild_id.map(|g| g.get().to_string()).unwrap_or_default(),
            presence: LogPresence {
                user: LogUser {
                    id: p.user.id.get().to_string(),
                    username: p.user.name.clone().unwrap_or_default(),
                    discriminator: p
                        .user
                        .discriminator
                        .map(|d| format!("{:04}", d.get()))
                        .unwrap_or_else(|| "0".to_string()),
                    global_name: p.user.global_name.clone().unwrap_or_default(),
                    avatar: p
                        .user
                        .avatar
                        .as_ref()
                        .map(|a| a.to_string())
                        .unwrap_or_default(),
                },
                status: p.status.name().to_string(),
                client_status: cs,
                activities,
            },
        };
        (ev, patch)
    }

    pub fn from_message(m: &Message) -> LogMessage {
        LogMessage {
            id: m.id.get().to_string(),
            guild_id: m.guild_id.map(|g| g.get().to_string()).unwrap_or_default(),
            channel_id: m.channel_id.get().to_string(),
            author: Some(from_user(&m.author)),
            content: m.content.clone(),
            attachments: m
                .attachments
                .iter()
                .map(|a| LogAttachment {
                    url: a.url.clone(),
                    proxy_url: a.proxy_url.clone(),
                    filename: a.filename.clone(),
                })
                .collect(),
            edited_timestamp: m.edited_timestamp.map(ts_to_utc),
            pinned: m.pinned,
        }
    }

    pub fn from_message_update(e: &SMessageUpdateEvent) -> LogMessage {
        LogMessage {
            id: e.id.get().to_string(),
            guild_id: e.guild_id.map(|g| g.get().to_string()).unwrap_or_default(),
            channel_id: e.channel_id.get().to_string(),
            author: e.author.as_ref().map(from_user),
            content: e.content.clone().unwrap_or_default(),
            attachments: e
                .attachments
                .as_ref()
                .map(|atts| {
                    atts.iter()
                        .map(|a| LogAttachment {
                            url: a.url.clone(),
                            proxy_url: a.proxy_url.clone(),
                            filename: a.filename.clone(),
                        })
                        .collect()
                })
                .unwrap_or_default(),
            edited_timestamp: e.edited_timestamp.map(ts_to_utc),
            pinned: e.pinned.unwrap_or(false),
        }
    }

    pub fn from_guild(g: &Guild) -> (GuildCreateEvent, HashMap<String, ServerTag>) {
        let mut tags = HashMap::new();
        for m in g.members.values() {
            if let Some(pg) = &m.user.primary_guild {
                tags.insert(
                    m.user.id.get().to_string(),
                    server_tag_from_primary_guild(pg),
                );
            }
        }
        for p in g.presences.values() {
            if let Some(pg) = &p.user.primary_guild {
                tags.insert(
                    p.user.id.get().to_string(),
                    server_tag_from_primary_guild(pg),
                );
            }
        }

        let (afk_channel_id, afk_timeout) = match &g.afk_metadata {
            Some(afk) => (
                afk.afk_channel_id.get().to_string(),
                u16::from(afk.afk_timeout) as i32,
            ),
            None => (String::new(), 0),
        };

        let ev = GuildCreateEvent {
            guild: LogGuild {
                id: g.id.get().to_string(),
                unavailable: g.unavailable,
                name: g.name.clone(),
                icon: g.icon.as_ref().map(|i| i.to_string()).unwrap_or_default(),
                banner: g.banner.clone().unwrap_or_default(),
                owner_id: g.owner_id.get().to_string(),
                afk_channel_id,
                afk_timeout,
                system_channel_id: g
                    .system_channel_id
                    .map(|c| c.get().to_string())
                    .unwrap_or_default(),
                rules_channel_id: g
                    .rules_channel_id
                    .map(|c| c.get().to_string())
                    .unwrap_or_default(),
                verification_level: u8::from(g.verification_level),
                explicit_content_filter: u8::from(g.explicit_content_filter),
                vanity_url_code: g.vanity_url_code.clone().unwrap_or_default(),
                description: g.description.clone().unwrap_or_default(),
                nsfw_level: u8::from(g.nsfw_level),
                roles: g.roles.values().map(from_role).collect(),
                channels: g.channels.values().map(from_guild_channel).collect(),
                threads: g.threads.iter().map(from_guild_channel).collect(),
                emojis: g.emojis.values().map(from_emoji).collect(),
                stickers: g.stickers.values().map(from_sticker).collect(),
                stage_instances: g.stage_instances.iter().map(from_stage_instance).collect(),
                voice_states: g
                    .voice_states
                    .values()
                    .map(|vs| from_voice_state(vs, None))
                    .collect(),
                members: g.members.values().map(from_member).collect(),
                presences: g
                    .presences
                    .values()
                    .map(|p| from_presence(p).0.presence)
                    .collect(),
            },
        };
        (ev, tags)
    }

    pub fn from_partial_guild(g: &PartialGuild) -> GuildUpdateEvent {
        let (afk_channel_id, afk_timeout) = match &g.afk_metadata {
            Some(afk) => (
                afk.afk_channel_id.get().to_string(),
                u16::from(afk.afk_timeout) as i32,
            ),
            None => (String::new(), 0),
        };
        GuildUpdateEvent {
            guild: LogGuild {
                id: g.id.get().to_string(),
                name: g.name.clone(),
                icon: g.icon.as_ref().map(|i| i.to_string()).unwrap_or_default(),
                banner: g.banner.clone().unwrap_or_default(),
                owner_id: g.owner_id.get().to_string(),
                afk_channel_id,
                afk_timeout,
                system_channel_id: g
                    .system_channel_id
                    .map(|c| c.get().to_string())
                    .unwrap_or_default(),
                rules_channel_id: g
                    .rules_channel_id
                    .map(|c| c.get().to_string())
                    .unwrap_or_default(),
                verification_level: u8::from(g.verification_level),
                explicit_content_filter: u8::from(g.explicit_content_filter),
                vanity_url_code: g.vanity_url_code.clone().unwrap_or_default(),
                description: g.description.clone().unwrap_or_default(),
                nsfw_level: u8::from(g.nsfw_level),
                ..Default::default()
            },
        }
    }

    pub fn from_scheduled_event(ev: &ScheduledEvent) -> GuildScheduledEvent {
        let status = match ev.status {
            ScheduledEventStatus::Scheduled => LogScheduledEventStatus::Scheduled,
            ScheduledEventStatus::Active => LogScheduledEventStatus::Active,
            ScheduledEventStatus::Completed => LogScheduledEventStatus::Completed,
            ScheduledEventStatus::Canceled => LogScheduledEventStatus::Canceled,
            _ => LogScheduledEventStatus::Unknown(u8::from(ev.status)),
        };
        let entity_type = match ev.kind {
            ScheduledEventType::StageInstance => LogScheduledEventEntityType::StageInstance,
            ScheduledEventType::Voice => LogScheduledEventEntityType::Voice,
            ScheduledEventType::External => LogScheduledEventEntityType::External,
            _ => LogScheduledEventEntityType::Unknown(u8::from(ev.kind)),
        };
        GuildScheduledEvent {
            id: ev.id.get().to_string(),
            guild_id: ev.guild_id.get().to_string(),
            channel_id: ev
                .channel_id
                .map(|c| c.get().to_string())
                .unwrap_or_default(),
            name: ev.name.clone(),
            description: ev.description.clone().unwrap_or_default(),
            scheduled_start_time: Some(ts_to_utc(ev.start_time)),
            scheduled_end_time: ev.end_time.map(ts_to_utc),
            privacy_level: u8::from(ev.privacy_level),
            status,
            entity_type,
            location: ev
                .metadata
                .as_ref()
                .and_then(|m| m.location.clone())
                .unwrap_or_default(),
        }
    }

    pub fn from_automod_rule(r: &SAutoModRule) -> AutoModRuleEvent {
        let trigger_type = match r.trigger.kind() {
            TriggerType::Keyword => LogAutoModTriggerType::Keyword,
            TriggerType::Spam => LogAutoModTriggerType::Spam,
            TriggerType::KeywordPreset => LogAutoModTriggerType::KeywordPreset,
            TriggerType::MentionSpam => LogAutoModTriggerType::MentionSpam,
            other => LogAutoModTriggerType::Unknown(u8::from(other)),
        };
        AutoModRuleEvent {
            id: r.id.get().to_string(),
            guild_id: r.guild_id.get().to_string(),
            name: r.name.clone(),
            event_type: u8::from(r.event_type),
            trigger_type,
            enabled: r.enabled,
            exempt_roles: r
                .exempt_roles
                .iter()
                .map(|id| id.get().to_string())
                .collect(),
            exempt_channels: r
                .exempt_channels
                .iter()
                .map(|id| id.get().to_string())
                .collect(),
            action_count: r.actions.len(),
        }
    }

    pub fn from_automod_action(e: &ActionExecution) -> AutoModActionExecutionEvent {
        let action_type = match e.action {
            SAutoModAction::BlockMessage { .. } => LogAutoModActionType::BlockMessage,
            SAutoModAction::Alert(_) => LogAutoModActionType::SendAlertMessage,
            SAutoModAction::Timeout(_) => LogAutoModActionType::Timeout,
            SAutoModAction::Unknown(v) => LogAutoModActionType::Unknown(v),
            _ => LogAutoModActionType::Unknown(0),
        };
        AutoModActionExecutionEvent {
            guild_id: e.guild_id.get().to_string(),
            rule_id: e.rule_id.get().to_string(),
            user_id: e.user_id.get().to_string(),
            channel_id: e
                .channel_id
                .map(|c| c.get().to_string())
                .unwrap_or_default(),
            matched_keyword: e.matched_keyword.clone().unwrap_or_default(),
            content: e.content.clone(),
            action_type,
        }
    }

    pub async fn dispatch_guild_member_update(
        svc: &LoggingService,
        client: &Arc<dyn DiscordClient>,
        old_if_available: Option<&Member>,
        new: Option<&Member>,
        event: &SGuildMemberUpdateEvent,
    ) {
        let member = match new {
            Some(m) => from_member(m),
            None => LogMember {
                guild_id: event.guild_id.get().to_string(),
                user: from_user(&event.user),
                nick: event.nick.clone().unwrap_or_default(),
                avatar: event
                    .avatar
                    .as_ref()
                    .map(|a| a.to_string())
                    .unwrap_or_default(),
                roles: event.roles.iter().map(|r| r.get().to_string()).collect(),
                premium_since: event.premium_since.map(ts_to_utc),
                communication_disabled_until: event.communication_disabled_until.map(ts_to_utc),
                pending: event.pending,
            },
        };
        let tag = event
            .user
            .primary_guild
            .as_ref()
            .map(server_tag_from_primary_guild)
            .unwrap_or_default();
        svc.on_guild_member_update(
            client,
            &GuildMemberUpdateEvent {
                member,
                before_update: old_if_available.map(from_member),
            },
            Some(&tag),
        )
        .await;
    }

    pub async fn dispatch_guild_members_chunk(
        svc: &LoggingService,
        chunk: &SGuildMembersChunkEvent,
    ) {
        let mut tags = HashMap::new();
        for m in chunk.members.values() {
            if let Some(pg) = &m.user.primary_guild {
                tags.insert(
                    m.user.id.get().to_string(),
                    server_tag_from_primary_guild(pg),
                );
            }
        }
        let presences: Vec<LogPresence> = chunk
            .presences
            .as_ref()
            .map(|ps| {
                for p in ps {
                    if let Some(pg) = &p.user.primary_guild {
                        tags.insert(
                            p.user.id.get().to_string(),
                            server_tag_from_primary_guild(pg),
                        );
                    }
                }
                ps.iter().map(|p| from_presence(p).0.presence).collect()
            })
            .unwrap_or_default();
        svc.on_guild_members_chunk(
            &GuildMembersChunkEvent {
                guild_id: chunk.guild_id.get().to_string(),
                members: chunk.members.values().map(from_member).collect(),
                presences,
            },
            Some(&tags),
        )
        .await;
    }

    pub async fn dispatch_reaction_add(
        svc: &LoggingService,
        client: &Arc<dyn DiscordClient>,
        r: &Reaction,
    ) {
        svc.on_message_reaction_add(
            client,
            &MessageReactionAddEvent {
                guild_id: r.guild_id.map(|g| g.get().to_string()).unwrap_or_default(),
                channel_id: r.channel_id.get().to_string(),
                message_id: r.message_id.get().to_string(),
                user_id: r.user_id.map(|u| u.get().to_string()).unwrap_or_default(),
                emoji: from_reaction_type(&r.emoji),
                member_user: r.member.as_ref().map(|m| from_user(&m.user)),
            },
        )
        .await;
    }

    pub async fn dispatch_reaction_remove(
        svc: &LoggingService,
        client: &Arc<dyn DiscordClient>,
        r: &Reaction,
    ) {
        svc.on_message_reaction_remove(
            client,
            &MessageReactionRemoveEvent {
                guild_id: r.guild_id.map(|g| g.get().to_string()).unwrap_or_default(),
                channel_id: r.channel_id.get().to_string(),
                message_id: r.message_id.get().to_string(),
                user_id: r.user_id.map(|u| u.get().to_string()).unwrap_or_default(),
                emoji: from_reaction_type(&r.emoji),
            },
        )
        .await;
    }

    pub async fn dispatch_reaction_remove_emoji(
        svc: &LoggingService,
        client: &Arc<dyn DiscordClient>,
        r: &Reaction,
    ) {
        svc.on_message_reaction_remove_emoji(
            client,
            &ReactionRemoveEmojiEvent {
                guild_id: r.guild_id.map(|g| g.get().to_string()).unwrap_or_default(),
                channel_id: r.channel_id.get().to_string(),
                message_id: r.message_id.get().to_string(),
                emoji: from_reaction_type(&r.emoji),
            },
        )
        .await;
    }

    pub async fn dispatch_channel_pins_update(
        svc: &LoggingService,
        client: &Arc<dyn DiscordClient>,
        pin: &SChannelPinsUpdateEvent,
    ) {
        svc.on_channel_pins_update(
            client,
            &ChannelPinsUpdateEvent {
                guild_id: pin
                    .guild_id
                    .map(|g| g.get().to_string())
                    .unwrap_or_default(),
                channel_id: pin.channel_id.get().to_string(),
                last_pin_timestamp: pin
                    .last_pin_timestamp
                    .map(|t| ts_to_utc(t).to_rfc3339_opts(SecondsFormat::Secs, true))
                    .unwrap_or_default(),
            },
        )
        .await;
    }

    pub async fn dispatch_poll_vote_add(
        svc: &LoggingService,
        client: &Arc<dyn DiscordClient>,
        ev: &SMessagePollVoteAddEvent,
    ) {
        svc.on_message_poll_vote_add(
            client,
            &MessagePollVoteEvent {
                guild_id: ev.guild_id.map(|g| g.get().to_string()).unwrap_or_default(),
                channel_id: ev.channel_id.get().to_string(),
                message_id: ev.message_id.get().to_string(),
                user_id: ev.user_id.get().to_string(),
                answer_id: ev.answer_id.get() as i64,
            },
        )
        .await;
    }

    pub async fn dispatch_poll_vote_remove(
        svc: &LoggingService,
        client: &Arc<dyn DiscordClient>,
        ev: &SMessagePollVoteRemoveEvent,
    ) {
        svc.on_message_poll_vote_remove(
            client,
            &MessagePollVoteEvent {
                guild_id: ev.guild_id.map(|g| g.get().to_string()).unwrap_or_default(),
                channel_id: ev.channel_id.get().to_string(),
                message_id: ev.message_id.get().to_string(),
                user_id: ev.user_id.get().to_string(),
                answer_id: ev.answer_id.get() as i64,
            },
        )
        .await;
    }

    pub async fn dispatch_typing_start(
        svc: &LoggingService,
        client: &Arc<dyn DiscordClient>,
        ev: &STypingStartEvent,
    ) {
        svc.on_typing_start(
            client,
            &TypingStartEvent {
                guild_id: ev.guild_id.map(|g| g.get().to_string()).unwrap_or_default(),
                channel_id: ev.channel_id.get().to_string(),
                user_id: ev.user_id.get().to_string(),
                timestamp: ev.timestamp as i64,
            },
        )
        .await;
    }

    pub async fn dispatch_invite_create(
        svc: &LoggingService,
        client: &Arc<dyn DiscordClient>,
        ev: &SInviteCreateEvent,
    ) {
        svc.on_invite_create(
            client,
            &InviteCreateEvent {
                guild_id: ev.guild_id.map(|g| g.get().to_string()).unwrap_or_default(),
                channel_id: ev.channel_id.get().to_string(),
                code: ev.code.clone(),
                inviter: ev.inviter.as_ref().map(from_user),
                max_uses: ev.max_uses as i32,
                max_age: ev.max_age as i32,
                temporary: ev.temporary,
            },
        )
        .await;
    }

    pub async fn dispatch_invite_delete(
        svc: &LoggingService,
        client: &Arc<dyn DiscordClient>,
        ev: &SInviteDeleteEvent,
    ) {
        svc.on_invite_delete(
            client,
            &InviteDeleteEvent {
                guild_id: ev.guild_id.map(|g| g.get().to_string()).unwrap_or_default(),
                channel_id: ev.channel_id.get().to_string(),
                code: ev.code.clone(),
            },
        )
        .await;
    }

    pub async fn dispatch_thread_list_sync(svc: &LoggingService, ev: &SThreadListSyncEvent) {
        svc.on_thread_list_sync(&ThreadListSyncEvent {
            guild_id: ev.guild_id.get().to_string(),
            threads: ev.threads.iter().map(from_guild_channel).collect(),
        })
        .await;
    }

    pub async fn dispatch_thread_members_update(
        svc: &LoggingService,
        client: &Arc<dyn DiscordClient>,
        ev: &SThreadMembersUpdateEvent,
    ) {
        svc.on_thread_members_update(
            client,
            &ThreadMembersUpdateEvent {
                id: ev.id.get().to_string(),
                guild_id: ev.guild_id.get().to_string(),
                member_count: ev.member_count as i32,
                added_members: ev
                    .added_members
                    .iter()
                    .map(|m| m.user_id.get().to_string())
                    .collect(),
                removed_members: ev
                    .removed_member_ids
                    .iter()
                    .map(|u| u.get().to_string())
                    .collect(),
            },
        )
        .await;
    }

    pub async fn dispatch_thread_member_update(
        svc: &LoggingService,
        client: &Arc<dyn DiscordClient>,
        tm: &ThreadMember,
    ) {
        svc.on_thread_member_update(
            client,
            &ThreadMemberUpdateEvent {
                id: tm.id.get().to_string(),
                guild_id: tm.guild_id.map(|g| g.get().to_string()).unwrap_or_default(),
                user_id: tm.user_id.get().to_string(),
                flags: tm.inner.flags.bits() as i32,
            },
        )
        .await;
    }

    pub async fn dispatch_scheduled_event_user_add(
        svc: &LoggingService,
        client: &Arc<dyn DiscordClient>,
        ev: &GuildScheduledEventUserAddEvent,
    ) {
        svc.on_guild_scheduled_event_user_add(
            client,
            &GuildScheduledEventUserEvent {
                guild_id: ev.guild_id.get().to_string(),
                guild_scheduled_event_id: ev.scheduled_event_id.get().to_string(),
                user_id: ev.user_id.get().to_string(),
            },
        )
        .await;
    }

    pub async fn dispatch_scheduled_event_user_remove(
        svc: &LoggingService,
        client: &Arc<dyn DiscordClient>,
        ev: &GuildScheduledEventUserRemoveEvent,
    ) {
        svc.on_guild_scheduled_event_user_remove(
            client,
            &GuildScheduledEventUserEvent {
                guild_id: ev.guild_id.get().to_string(),
                guild_scheduled_event_id: ev.scheduled_event_id.get().to_string(),
                user_id: ev.user_id.get().to_string(),
            },
        )
        .await;
    }

    pub async fn dispatch_integration_create(
        svc: &LoggingService,
        client: &Arc<dyn DiscordClient>,
        i: &Integration,
    ) {
        svc.on_integration_create(
            client,
            &IntegrationEvent {
                guild_id: i.guild_id.map(|g| g.get().to_string()).unwrap_or_default(),
                id: i.id.get().to_string(),
                name: i.name.clone(),
                kind: i.kind.clone(),
                enabled: i.enabled,
            },
        )
        .await;
    }

    pub async fn dispatch_integration_update(
        svc: &LoggingService,
        client: &Arc<dyn DiscordClient>,
        i: &Integration,
    ) {
        svc.on_integration_update(
            client,
            &IntegrationEvent {
                guild_id: i.guild_id.map(|g| g.get().to_string()).unwrap_or_default(),
                id: i.id.get().to_string(),
                name: i.name.clone(),
                kind: i.kind.clone(),
                enabled: i.enabled,
            },
        )
        .await;
    }

    pub async fn dispatch_audit_log_entry(
        svc: &LoggingService,
        client: &Arc<dyn DiscordClient>,
        guild_id: u64,
        entry: &AuditLogEntry,
    ) {
        svc.on_guild_audit_log_entry_create(
            client,
            &GuildAuditLogEntryEvent {
                guild_id: guild_id.to_string(),
                id: entry.id.get().to_string(),
                user_id: entry.user_id.get().to_string(),
                target_id: entry
                    .target_id
                    .map(|t| t.get().to_string())
                    .unwrap_or_default(),
                action_type: Some(entry.action.num()),
                reason: entry.reason.clone().unwrap_or_default(),
            },
        )
        .await;
    }

    pub async fn dispatch_command_permissions_update(
        svc: &LoggingService,
        client: &Arc<dyn DiscordClient>,
        perm: &CommandPermissions,
    ) {
        svc.on_application_command_permissions_update(
            client,
            &CommandPermissionsUpdateEvent {
                guild_id: perm.guild_id.get().to_string(),
                id: perm.id.get().to_string(),
                application_id: perm.application_id.get().to_string(),
                permission_count: perm.permissions.len(),
            },
        )
        .await;
    }

    fn ts_to_utc(ts: Timestamp) -> DateTime<Utc> {
        *ts
    }
}
