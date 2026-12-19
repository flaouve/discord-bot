use std::sync::Arc;

use crate::bot::DiscordClient;
use crate::store::LogEventType;

use super::handlers_members::format_optional_time;
use super::service::{
    channel_type_label, first_non_empty, format_channel_ref, format_optional_channel,
    format_optional_user, format_user_ref, snapshot_from_auto_mod_rule, snapshot_from_channel,
    snapshot_from_guild, snapshot_from_role, snapshot_from_scheduled_event,
    snapshot_map_from_emojis, snapshot_map_from_stickers, value_or_none, LoggingService,
};
use super::types::{
    AutoModActionExecutionEvent, AutoModRuleEvent, ChannelEvent, ChannelUpdateEvent,
    CommandPermissionsUpdateEvent, GuildAuditLogEntryEvent, GuildEmojisUpdateEvent,
    GuildIntegrationsUpdateEvent, GuildRoleDeleteEvent, GuildRoleEvent, GuildScheduledEvent,
    GuildScheduledEventUserEvent, GuildStickersUpdateEvent, GuildUpdateEvent,
    IntegrationDeleteEvent, IntegrationEvent, InviteCreateEvent, InviteDeleteEvent, LogEntry,
    LogField, LogScheduledEventEntityType, ThreadMemberUpdateEvent, ThreadMembersUpdateEvent,
    ThreadUpdateEvent, WebhooksUpdateEvent,
};

impl LoggingService {
    pub async fn on_guild_update(&self, client: &Arc<dyn DiscordClient>, g: &GuildUpdateEvent) {
        if g.guild.id.is_empty() {
            return;
        }
        let new_snap = snapshot_from_guild(&g.guild);
        let old_snap = self.cache.get_guild(&g.guild.id);
        self.cache.set_guild(&g.guild.id, new_snap.clone());
        let Some(old_snap) = old_snap else {
            return;
        };

        let mut changes = Vec::new();
        if old_snap.name != new_snap.name {
            changes.push(format!("Name: {:?} -> {:?}", old_snap.name, new_snap.name));
        }
        if old_snap.icon != new_snap.icon {
            changes.push(format!(
                "Icon: {} -> {}",
                value_or_none(&old_snap.icon),
                value_or_none(&new_snap.icon)
            ));
        }
        if old_snap.banner != new_snap.banner {
            changes.push(format!(
                "Banner: {} -> {}",
                value_or_none(&old_snap.banner),
                value_or_none(&new_snap.banner)
            ));
        }
        if old_snap.owner_id != new_snap.owner_id {
            changes.push(format!(
                "Owner: <@{}> -> <@{}>",
                old_snap.owner_id, new_snap.owner_id
            ));
        }
        if old_snap.afk_channel_id != new_snap.afk_channel_id {
            changes.push(format!(
                "AFK Channel: {} -> {}",
                format_optional_channel(&old_snap.afk_channel_id),
                format_optional_channel(&new_snap.afk_channel_id)
            ));
        }
        if old_snap.afk_timeout != new_snap.afk_timeout {
            changes.push(format!(
                "AFK Timeout: {}s -> {}s",
                old_snap.afk_timeout, new_snap.afk_timeout
            ));
        }
        if old_snap.system_channel_id != new_snap.system_channel_id {
            changes.push(format!(
                "System Channel: {} -> {}",
                format_optional_channel(&old_snap.system_channel_id),
                format_optional_channel(&new_snap.system_channel_id)
            ));
        }
        if old_snap.rules_channel_id != new_snap.rules_channel_id {
            changes.push(format!(
                "Rules Channel: {} -> {}",
                format_optional_channel(&old_snap.rules_channel_id),
                format_optional_channel(&new_snap.rules_channel_id)
            ));
        }
        if old_snap.verification_level != new_snap.verification_level {
            changes.push(format!(
                "Verification Level: {} -> {}",
                old_snap.verification_level, new_snap.verification_level
            ));
        }
        if old_snap.explicit_content_filter != new_snap.explicit_content_filter {
            changes.push(format!(
                "Explicit Content Filter: {} -> {}",
                old_snap.explicit_content_filter, new_snap.explicit_content_filter
            ));
        }
        if old_snap.vanity_url_code != new_snap.vanity_url_code {
            changes.push(format!(
                "Vanity URL: {} -> {}",
                value_or_none(&old_snap.vanity_url_code),
                value_or_none(&new_snap.vanity_url_code)
            ));
        }
        if old_snap.description != new_snap.description {
            changes.push(format!(
                "Description: {} -> {}",
                value_or_none(&old_snap.description),
                value_or_none(&new_snap.description)
            ));
        }
        if old_snap.nsfw_level != new_snap.nsfw_level {
            changes.push(format!(
                "NSFW Level: {} -> {}",
                old_snap.nsfw_level, new_snap.nsfw_level
            ));
        }

        if changes.is_empty() {
            return;
        }

        self.dispatch(
            client,
            LogEntry {
                guild_id: g.guild.id.clone(),
                event_type: LogEventType::ServerUpdate,
                title: "Server Updated".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Server".to_string(),
                        value: new_snap.name,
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

    pub async fn on_channel_create(&self, client: &Arc<dyn DiscordClient>, c: &ChannelEvent) {
        if c.guild_id.is_empty() || c.id.is_empty() {
            return;
        }
        self.cache.set_channel(snapshot_from_channel(c));
        self.dispatch(
            client,
            LogEntry {
                guild_id: c.guild_id.clone(),
                event_type: LogEventType::ChannelCreate,
                title: "Channel Created".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Channel".to_string(),
                        value: format!("<#{}> (#{})", c.id, c.name),
                        inline: true,
                    },
                    LogField {
                        name: "Type".to_string(),
                        value: channel_type_label(c.channel_type),
                        inline: true,
                    },
                    LogField {
                        name: "Channel ID".to_string(),
                        value: c.id.clone(),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_channel_update(&self, client: &Arc<dyn DiscordClient>, c: &ChannelUpdateEvent) {
        if c.channel.guild_id.is_empty() || c.channel.id.is_empty() {
            return;
        }
        let new_snap = snapshot_from_channel(&c.channel);
        let old_snap = self
            .cache
            .get_channel(&c.channel.id)
            .or_else(|| c.before_update.as_ref().map(snapshot_from_channel));
        self.cache.set_channel(new_snap.clone());
        let Some(old_snap) = old_snap else {
            return;
        };

        let mut changes = Vec::new();
        if old_snap.name != new_snap.name {
            changes.push(format!("Name: #{} -> #{}", old_snap.name, new_snap.name));
        }
        if old_snap.topic != new_snap.topic {
            changes.push(format!(
                "Topic: {} -> {}",
                value_or_none(&old_snap.topic),
                value_or_none(&new_snap.topic)
            ));
        }
        if old_snap.nsfw != new_snap.nsfw {
            changes.push(format!("NSFW: {} -> {}", old_snap.nsfw, new_snap.nsfw));
        }
        if old_snap.rate_limit_per_user != new_snap.rate_limit_per_user {
            changes.push(format!(
                "Slowmode: {}s -> {}s",
                old_snap.rate_limit_per_user, new_snap.rate_limit_per_user
            ));
        }
        if old_snap.bitrate != new_snap.bitrate {
            changes.push(format!(
                "Bitrate: {} -> {}",
                old_snap.bitrate, new_snap.bitrate
            ));
        }
        if old_snap.user_limit != new_snap.user_limit {
            changes.push(format!(
                "User Limit: {} -> {}",
                old_snap.user_limit, new_snap.user_limit
            ));
        }
        if old_snap.parent_id != new_snap.parent_id {
            changes.push(format!(
                "Category: {} -> {}",
                format_optional_channel(&old_snap.parent_id),
                format_optional_channel(&new_snap.parent_id)
            ));
        }
        if old_snap.permission_overwrites != new_snap.permission_overwrites {
            changes.push(format!(
                "Permission Overwrites: {} -> {}",
                old_snap.permission_overwrites.len(),
                new_snap.permission_overwrites.len()
            ));
        }

        if changes.is_empty() {
            return;
        }

        self.dispatch(
            client,
            LogEntry {
                guild_id: c.channel.guild_id.clone(),
                event_type: LogEventType::ChannelUpdate,
                title: "Channel Updated".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Channel".to_string(),
                        value: format!("<#{}> (#{})", c.channel.id, c.channel.name),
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

    pub async fn on_channel_delete(&self, client: &Arc<dyn DiscordClient>, c: &ChannelEvent) {
        if c.guild_id.is_empty() || c.id.is_empty() {
            return;
        }
        self.cache.pop_channel(&c.id);
        self.dispatch(
            client,
            LogEntry {
                guild_id: c.guild_id.clone(),
                event_type: LogEventType::ChannelDelete,
                title: "Channel Deleted".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Channel".to_string(),
                        value: format!("#{}", c.name),
                        inline: true,
                    },
                    LogField {
                        name: "Type".to_string(),
                        value: channel_type_label(c.channel_type),
                        inline: true,
                    },
                    LogField {
                        name: "Channel ID".to_string(),
                        value: c.id.clone(),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_thread_create(&self, client: &Arc<dyn DiscordClient>, t: &ChannelEvent) {
        if t.guild_id.is_empty() || t.id.is_empty() {
            return;
        }
        self.cache.set_channel(snapshot_from_channel(t));
        self.dispatch(
            client,
            LogEntry {
                guild_id: t.guild_id.clone(),
                event_type: LogEventType::ThreadCreate,
                title: "Thread Created".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Thread".to_string(),
                        value: format!("<#{}> ({})", t.id, value_or_none(&t.name)),
                        inline: true,
                    },
                    LogField {
                        name: "Parent".to_string(),
                        value: format_optional_channel(&t.parent_id),
                        inline: true,
                    },
                    LogField {
                        name: "Thread ID".to_string(),
                        value: t.id.clone(),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_thread_update(&self, client: &Arc<dyn DiscordClient>, t: &ThreadUpdateEvent) {
        if t.channel.guild_id.is_empty() || t.channel.id.is_empty() {
            return;
        }
        let new_snap = snapshot_from_channel(&t.channel);
        let old_snap = self
            .cache
            .get_channel(&t.channel.id)
            .or_else(|| t.before_update.as_ref().map(snapshot_from_channel));
        self.cache.set_channel(new_snap.clone());
        let Some(old_snap) = old_snap else {
            return;
        };

        let mut changes = Vec::new();
        if old_snap.name != new_snap.name {
            changes.push(format!("Name: {:?} -> {:?}", old_snap.name, new_snap.name));
        }
        if old_snap.archived != new_snap.archived {
            changes.push(format!(
                "Archived: {} -> {}",
                old_snap.archived, new_snap.archived
            ));
        }
        if old_snap.locked != new_snap.locked {
            changes.push(format!(
                "Locked: {} -> {}",
                old_snap.locked, new_snap.locked
            ));
        }
        if old_snap.auto_archive_duration != new_snap.auto_archive_duration {
            changes.push(format!(
                "Auto Archive: {}m -> {}m",
                old_snap.auto_archive_duration, new_snap.auto_archive_duration
            ));
        }
        if old_snap.invitable != new_snap.invitable {
            changes.push(format!(
                "Invitable: {} -> {}",
                old_snap.invitable, new_snap.invitable
            ));
        }
        if old_snap.rate_limit_per_user != new_snap.rate_limit_per_user {
            changes.push(format!(
                "Slowmode: {}s -> {}s",
                old_snap.rate_limit_per_user, new_snap.rate_limit_per_user
            ));
        }
        if old_snap.applied_tags != new_snap.applied_tags {
            changes.push(format!(
                "Applied Tags: {} -> {}",
                old_snap.applied_tags.len(),
                new_snap.applied_tags.len()
            ));
        }

        if changes.is_empty() {
            return;
        }

        self.dispatch(
            client,
            LogEntry {
                guild_id: t.channel.guild_id.clone(),
                event_type: LogEventType::ThreadUpdate,
                title: "Thread Updated".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Thread".to_string(),
                        value: format!("<#{}> ({})", t.channel.id, value_or_none(&t.channel.name)),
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

    pub async fn on_thread_delete(&self, client: &Arc<dyn DiscordClient>, t: &ChannelEvent) {
        if t.guild_id.is_empty() || t.id.is_empty() {
            return;
        }
        let cached = self.cache.pop_channel(&t.id);
        let name = if t.name.is_empty() {
            cached.as_ref().map(|c| c.name.as_str()).unwrap_or("")
        } else {
            &t.name
        };
        let parent_id = first_non_empty(
            &t.parent_id,
            cached.as_ref().map(|c| c.parent_id.as_str()).unwrap_or(""),
        );

        self.dispatch(
            client,
            LogEntry {
                guild_id: t.guild_id.clone(),
                event_type: LogEventType::ThreadDelete,
                title: "Thread Deleted".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Thread".to_string(),
                        value: value_or_none(name),
                        inline: true,
                    },
                    LogField {
                        name: "Parent".to_string(),
                        value: format_optional_channel(parent_id),
                        inline: true,
                    },
                    LogField {
                        name: "Thread ID".to_string(),
                        value: t.id.clone(),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_thread_members_update(
        &self,
        client: &Arc<dyn DiscordClient>,
        t: &ThreadMembersUpdateEvent,
    ) {
        if t.guild_id.is_empty() || t.id.is_empty() {
            return;
        }
        let added: Vec<String> = t
            .added_members
            .iter()
            .filter(|uid| !uid.is_empty())
            .map(|uid| format!("<@{uid}>"))
            .collect();
        let removed: Vec<String> = t
            .removed_members
            .iter()
            .filter(|uid| !uid.is_empty())
            .map(|uid| format!("<@{uid}>"))
            .collect();

        let mut fields = vec![
            LogField {
                name: "Thread".to_string(),
                value: format_channel_ref(client, &t.id),
                inline: true,
            },
            LogField {
                name: "Member Count".to_string(),
                value: t.member_count.to_string(),
                inline: true,
            },
        ];
        if !added.is_empty() {
            fields.push(LogField {
                name: "Added".to_string(),
                value: added.join(", "),
                inline: false,
            });
        }
        if !removed.is_empty() {
            fields.push(LogField {
                name: "Removed".to_string(),
                value: removed.join(", "),
                inline: false,
            });
        }

        self.dispatch(
            client,
            LogEntry {
                guild_id: t.guild_id.clone(),
                event_type: LogEventType::ThreadMembersUpdate,
                title: "Thread Members Updated".to_string(),
                description: String::new(),
                fields,
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_thread_member_update(
        &self,
        client: &Arc<dyn DiscordClient>,
        t: &ThreadMemberUpdateEvent,
    ) {
        if t.guild_id.is_empty() || t.id.is_empty() {
            return;
        }
        self.dispatch(
            client,
            LogEntry {
                guild_id: t.guild_id.clone(),
                event_type: LogEventType::ThreadMemberUpdate,
                title: "Thread Member Updated".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Thread".to_string(),
                        value: format_channel_ref(client, &t.id),
                        inline: true,
                    },
                    LogField {
                        name: "Member".to_string(),
                        value: format_optional_user(&t.user_id),
                        inline: true,
                    },
                    LogField {
                        name: "Flags".to_string(),
                        value: t.flags.to_string(),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_guild_role_create(&self, client: &Arc<dyn DiscordClient>, r: &GuildRoleEvent) {
        if r.guild_id.is_empty() || r.role.id.is_empty() {
            return;
        }
        self.cache
            .set_role(&r.guild_id, snapshot_from_role(&r.role));
        self.dispatch(
            client,
            LogEntry {
                guild_id: r.guild_id.clone(),
                event_type: LogEventType::RoleCreate,
                title: "Role Created".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Role".to_string(),
                        value: format!("<@&{}> ({})", r.role.id, r.role.name),
                        inline: true,
                    },
                    LogField {
                        name: "Role ID".to_string(),
                        value: r.role.id.clone(),
                        inline: true,
                    },
                    LogField {
                        name: "Color".to_string(),
                        value: format!("#{:06X}", r.role.color),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_guild_role_update(&self, client: &Arc<dyn DiscordClient>, r: &GuildRoleEvent) {
        if r.guild_id.is_empty() || r.role.id.is_empty() {
            return;
        }
        let new_snap = snapshot_from_role(&r.role);
        let old_snap = self.cache.get_role(&r.guild_id, &r.role.id);
        self.cache.set_role(&r.guild_id, new_snap.clone());
        let Some(old_snap) = old_snap else {
            return;
        };

        let mut changes = Vec::new();
        if old_snap.name != new_snap.name {
            changes.push(format!("Name: {:?} -> {:?}", old_snap.name, new_snap.name));
        }
        if old_snap.color != new_snap.color {
            changes.push(format!(
                "Color: #{:06X} -> #{:06X}",
                old_snap.color, new_snap.color
            ));
        }
        if old_snap.hoist != new_snap.hoist {
            changes.push(format!("Hoist: {} -> {}", old_snap.hoist, new_snap.hoist));
        }
        if old_snap.mentionable != new_snap.mentionable {
            changes.push(format!(
                "Mentionable: {} -> {}",
                old_snap.mentionable, new_snap.mentionable
            ));
        }
        if old_snap.permissions != new_snap.permissions {
            changes.push(format!(
                "Permissions: {} -> {}",
                old_snap.permissions, new_snap.permissions
            ));
        }
        if old_snap.position != new_snap.position {
            changes.push(format!(
                "Position: {} -> {}",
                old_snap.position, new_snap.position
            ));
        }

        if changes.is_empty() {
            return;
        }

        self.dispatch(
            client,
            LogEntry {
                guild_id: r.guild_id.clone(),
                event_type: LogEventType::RoleUpdate,
                title: "Role Updated".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Role".to_string(),
                        value: format!("<@&{}> ({})", r.role.id, r.role.name),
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

    pub async fn on_guild_role_delete(
        &self,
        client: &Arc<dyn DiscordClient>,
        r: &GuildRoleDeleteEvent,
    ) {
        if r.guild_id.is_empty() || r.role_id.is_empty() {
            return;
        }
        let mut role_name = "(unknown)".to_string();
        if let Some(old) = self.cache.pop_role(&r.guild_id, &r.role_id) {
            if !old.name.is_empty() {
                role_name = old.name;
            }
        } else {
            let n = client.role_name(&r.guild_id, &r.role_id);
            if !n.is_empty() {
                role_name = n;
            }
        }

        self.dispatch(
            client,
            LogEntry {
                guild_id: r.guild_id.clone(),
                event_type: LogEventType::RoleDelete,
                title: "Role Deleted".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Role".to_string(),
                        value: role_name,
                        inline: true,
                    },
                    LogField {
                        name: "Role ID".to_string(),
                        value: r.role_id.clone(),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_invite_create(&self, client: &Arc<dyn DiscordClient>, inv: &InviteCreateEvent) {
        if inv.guild_id.is_empty() {
            return;
        }
        let inviter_val = match &inv.inviter {
            Some(u) if !u.id.is_empty() => format_user_ref(u),
            _ => "Unknown".to_string(),
        };
        let max_uses = if inv.max_uses > 0 {
            inv.max_uses.to_string()
        } else {
            "Unlimited".to_string()
        };
        let max_age = if inv.max_age > 0 {
            format!("{}s", inv.max_age)
        } else {
            "Never".to_string()
        };

        self.dispatch(
            client,
            LogEntry {
                guild_id: inv.guild_id.clone(),
                event_type: LogEventType::InviteCreate,
                title: "Invite Created".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Code".to_string(),
                        value: inv.code.clone(),
                        inline: true,
                    },
                    LogField {
                        name: "Channel".to_string(),
                        value: format_channel_ref(client, &inv.channel_id),
                        inline: true,
                    },
                    LogField {
                        name: "Inviter".to_string(),
                        value: inviter_val,
                        inline: true,
                    },
                    LogField {
                        name: "Max Uses".to_string(),
                        value: max_uses,
                        inline: true,
                    },
                    LogField {
                        name: "Max Age".to_string(),
                        value: max_age,
                        inline: true,
                    },
                    LogField {
                        name: "Temporary".to_string(),
                        value: inv.temporary.to_string(),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_invite_delete(&self, client: &Arc<dyn DiscordClient>, inv: &InviteDeleteEvent) {
        if inv.guild_id.is_empty() {
            return;
        }
        self.dispatch(
            client,
            LogEntry {
                guild_id: inv.guild_id.clone(),
                event_type: LogEventType::InviteDelete,
                title: "Invite Deleted".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Code".to_string(),
                        value: inv.code.clone(),
                        inline: true,
                    },
                    LogField {
                        name: "Channel".to_string(),
                        value: format_channel_ref(client, &inv.channel_id),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_guild_emojis_update(
        &self,
        client: &Arc<dyn DiscordClient>,
        e: &GuildEmojisUpdateEvent,
    ) {
        if e.guild_id.is_empty() {
            return;
        }
        let new_map = snapshot_map_from_emojis(&e.emojis);
        let old_map = self.cache.get_emojis(&e.guild_id);
        self.cache.set_emojis(&e.guild_id, new_map.clone());
        let Some(old_map) = old_map else {
            return;
        };

        let mut added = Vec::new();
        let mut removed = Vec::new();
        let mut renamed = Vec::new();

        for (id, ne) in &new_map {
            match old_map.get(id) {
                None => added.push(format!(":{}: (`{id}`)", ne.name)),
                Some(oe) if oe.name != ne.name => {
                    renamed.push(format!(":{}: -> :{}: (`{id}`)", oe.name, ne.name));
                }
                _ => {}
            }
        }
        for (id, oe) in &old_map {
            if !new_map.contains_key(id) {
                removed.push(format!(":{}: (`{id}`)", oe.name));
            }
        }

        if added.is_empty() && removed.is_empty() && renamed.is_empty() {
            return;
        }

        added.sort();
        removed.sort();
        renamed.sort();

        let mut fields = Vec::new();
        if !added.is_empty() {
            fields.push(LogField {
                name: "Added".to_string(),
                value: added.join(", "),
                inline: false,
            });
        }
        if !removed.is_empty() {
            fields.push(LogField {
                name: "Removed".to_string(),
                value: removed.join(", "),
                inline: false,
            });
        }
        if !renamed.is_empty() {
            fields.push(LogField {
                name: "Renamed".to_string(),
                value: renamed.join(", "),
                inline: false,
            });
        }

        self.dispatch(
            client,
            LogEntry {
                guild_id: e.guild_id.clone(),
                event_type: LogEventType::EmojiUpdate,
                title: "Server Emojis Updated".to_string(),
                description: String::new(),
                fields,
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_guild_stickers_update(
        &self,
        client: &Arc<dyn DiscordClient>,
        st: &GuildStickersUpdateEvent,
    ) {
        if st.guild_id.is_empty() {
            return;
        }
        let new_map = snapshot_map_from_stickers(&st.stickers);
        let old_map = self.cache.get_stickers(&st.guild_id);
        self.cache.set_stickers(&st.guild_id, new_map.clone());
        let Some(old_map) = old_map else {
            return;
        };

        let mut added = Vec::new();
        let mut removed = Vec::new();
        let mut updated = Vec::new();

        for (id, ns) in &new_map {
            match old_map.get(id) {
                None => added.push(format!("{} (`{id}`)", ns.name)),
                Some(os)
                    if os.name != ns.name
                        || os.description != ns.description
                        || os.tags != ns.tags
                        || os.available != ns.available =>
                {
                    if os.name != ns.name {
                        updated.push(format!("{} -> {} (`{id}`)", os.name, ns.name));
                    } else {
                        updated.push(format!("{} (`{id}`)", ns.name));
                    }
                }
                _ => {}
            }
        }
        for (id, os) in &old_map {
            if !new_map.contains_key(id) {
                removed.push(format!("{} (`{id}`)", os.name));
            }
        }

        if added.is_empty() && removed.is_empty() && updated.is_empty() {
            return;
        }

        added.sort();
        removed.sort();
        updated.sort();

        let mut fields = Vec::new();
        if !added.is_empty() {
            fields.push(LogField {
                name: "Added".to_string(),
                value: added.join(", "),
                inline: false,
            });
        }
        if !removed.is_empty() {
            fields.push(LogField {
                name: "Removed".to_string(),
                value: removed.join(", "),
                inline: false,
            });
        }
        if !updated.is_empty() {
            fields.push(LogField {
                name: "Updated".to_string(),
                value: updated.join(", "),
                inline: false,
            });
        }

        self.dispatch(
            client,
            LogEntry {
                guild_id: st.guild_id.clone(),
                event_type: LogEventType::StickerUpdate,
                title: "Server Stickers Updated".to_string(),
                description: String::new(),
                fields,
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_guild_scheduled_event_create(
        &self,
        client: &Arc<dyn DiscordClient>,
        ev: &GuildScheduledEvent,
    ) {
        if ev.guild_id.is_empty() || ev.id.is_empty() {
            return;
        }
        self.cache
            .set_scheduled_event(snapshot_from_scheduled_event(ev));

        let loc = if ev.entity_type == LogScheduledEventEntityType::External {
            value_or_none(&ev.location)
        } else {
            format_optional_channel(&ev.channel_id)
        };

        self.dispatch(
            client,
            LogEntry {
                guild_id: ev.guild_id.clone(),
                event_type: LogEventType::ScheduledEventCreate,
                title: "Scheduled Event Created".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Event".to_string(),
                        value: value_or_none(&ev.name),
                        inline: true,
                    },
                    LogField {
                        name: "Status".to_string(),
                        value: ev.status.label(),
                        inline: true,
                    },
                    LogField {
                        name: "Location".to_string(),
                        value: loc,
                        inline: true,
                    },
                    LogField {
                        name: "Start Time".to_string(),
                        value: format_optional_time(ev.scheduled_start_time),
                        inline: true,
                    },
                    LogField {
                        name: "Event ID".to_string(),
                        value: ev.id.clone(),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_guild_scheduled_event_update(
        &self,
        client: &Arc<dyn DiscordClient>,
        ev: &GuildScheduledEvent,
    ) {
        if ev.guild_id.is_empty() || ev.id.is_empty() {
            return;
        }
        let new_snap = snapshot_from_scheduled_event(ev);
        let old_snap = self.cache.get_scheduled_event(&ev.id);
        self.cache.set_scheduled_event(new_snap.clone());
        let Some(old_snap) = old_snap else {
            return;
        };

        let mut changes = Vec::new();
        if old_snap.name != new_snap.name {
            changes.push(format!("Name: {:?} -> {:?}", old_snap.name, new_snap.name));
        }
        if old_snap.description != new_snap.description {
            changes.push(format!(
                "Description: {} -> {}",
                value_or_none(&old_snap.description),
                value_or_none(&new_snap.description)
            ));
        }
        if old_snap.status != new_snap.status {
            changes.push(format!(
                "Status: {} -> {}",
                old_snap.status.label(),
                new_snap.status.label()
            ));
        }
        if old_snap.channel_id != new_snap.channel_id {
            changes.push(format!(
                "Channel: {} -> {}",
                format_optional_channel(&old_snap.channel_id),
                format_optional_channel(&new_snap.channel_id)
            ));
        }
        if old_snap.location != new_snap.location {
            changes.push(format!(
                "Location: {} -> {}",
                value_or_none(&old_snap.location),
                value_or_none(&new_snap.location)
            ));
        }
        if old_snap.scheduled_start_time != new_snap.scheduled_start_time {
            changes.push(format!(
                "Start Time: {} -> {}",
                format_optional_time(old_snap.scheduled_start_time),
                format_optional_time(new_snap.scheduled_start_time)
            ));
        }
        if old_snap.scheduled_end_time != new_snap.scheduled_end_time {
            changes.push(format!(
                "End Time: {} -> {}",
                format_optional_time(old_snap.scheduled_end_time),
                format_optional_time(new_snap.scheduled_end_time)
            ));
        }

        if changes.is_empty() {
            return;
        }

        self.dispatch(
            client,
            LogEntry {
                guild_id: ev.guild_id.clone(),
                event_type: LogEventType::ScheduledEventUpdate,
                title: "Scheduled Event Updated".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Event".to_string(),
                        value: value_or_none(&new_snap.name),
                        inline: true,
                    },
                    LogField {
                        name: "Event ID".to_string(),
                        value: ev.id.clone(),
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

    pub async fn on_guild_scheduled_event_delete(
        &self,
        client: &Arc<dyn DiscordClient>,
        ev: &GuildScheduledEvent,
    ) {
        if ev.guild_id.is_empty() || ev.id.is_empty() {
            return;
        }
        let cached = self.cache.pop_scheduled_event(&ev.id);
        let name = if ev.name.is_empty() {
            cached.as_ref().map(|c| c.name.as_str()).unwrap_or("")
        } else {
            &ev.name
        };

        self.dispatch(
            client,
            LogEntry {
                guild_id: ev.guild_id.clone(),
                event_type: LogEventType::ScheduledEventDelete,
                title: "Scheduled Event Deleted".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Event".to_string(),
                        value: value_or_none(name),
                        inline: true,
                    },
                    LogField {
                        name: "Event ID".to_string(),
                        value: ev.id.clone(),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_guild_scheduled_event_user_add(
        &self,
        client: &Arc<dyn DiscordClient>,
        ev: &GuildScheduledEventUserEvent,
    ) {
        if ev.guild_id.is_empty() || ev.guild_scheduled_event_id.is_empty() || ev.user_id.is_empty()
        {
            return;
        }
        let event_label = match self.cache.get_scheduled_event(&ev.guild_scheduled_event_id) {
            Some(snap) if !snap.name.is_empty() => {
                format!("{} (`{}`)", snap.name, ev.guild_scheduled_event_id)
            }
            _ => ev.guild_scheduled_event_id.clone(),
        };

        self.dispatch(
            client,
            LogEntry {
                guild_id: ev.guild_id.clone(),
                event_type: LogEventType::ScheduledEventUserAdd,
                title: "Scheduled Event RSVP Added".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Member".to_string(),
                        value: format!("<@{}>", ev.user_id),
                        inline: true,
                    },
                    LogField {
                        name: "Event".to_string(),
                        value: event_label,
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_guild_scheduled_event_user_remove(
        &self,
        client: &Arc<dyn DiscordClient>,
        ev: &GuildScheduledEventUserEvent,
    ) {
        if ev.guild_id.is_empty() || ev.guild_scheduled_event_id.is_empty() || ev.user_id.is_empty()
        {
            return;
        }
        let event_label = match self.cache.get_scheduled_event(&ev.guild_scheduled_event_id) {
            Some(snap) if !snap.name.is_empty() => {
                format!("{} (`{}`)", snap.name, ev.guild_scheduled_event_id)
            }
            _ => ev.guild_scheduled_event_id.clone(),
        };

        self.dispatch(
            client,
            LogEntry {
                guild_id: ev.guild_id.clone(),
                event_type: LogEventType::ScheduledEventUserRemove,
                title: "Scheduled Event RSVP Removed".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Member".to_string(),
                        value: format!("<@{}>", ev.user_id),
                        inline: true,
                    },
                    LogField {
                        name: "Event".to_string(),
                        value: event_label,
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_automod_rule_create(
        &self,
        client: &Arc<dyn DiscordClient>,
        r: &AutoModRuleEvent,
    ) {
        if r.guild_id.is_empty() || r.id.is_empty() {
            return;
        }
        let snap = snapshot_from_auto_mod_rule(r);
        self.cache.set_auto_mod_rule(snap.clone());
        self.dispatch(
            client,
            LogEntry {
                guild_id: r.guild_id.clone(),
                event_type: LogEventType::AutoModRuleCreate,
                title: "AutoMod Rule Created".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Rule".to_string(),
                        value: value_or_none(&snap.name),
                        inline: true,
                    },
                    LogField {
                        name: "Trigger".to_string(),
                        value: snap.trigger_type.label(),
                        inline: true,
                    },
                    LogField {
                        name: "Enabled".to_string(),
                        value: snap.enabled.to_string(),
                        inline: true,
                    },
                    LogField {
                        name: "Rule ID".to_string(),
                        value: snap.id,
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_automod_rule_update(
        &self,
        client: &Arc<dyn DiscordClient>,
        r: &AutoModRuleEvent,
    ) {
        if r.guild_id.is_empty() || r.id.is_empty() {
            return;
        }
        let new_snap = snapshot_from_auto_mod_rule(r);
        let old_snap = self.cache.get_auto_mod_rule(&r.id);
        self.cache.set_auto_mod_rule(new_snap.clone());
        let Some(old_snap) = old_snap else {
            return;
        };

        let mut changes = Vec::new();
        if old_snap.name != new_snap.name {
            changes.push(format!("Name: {:?} -> {:?}", old_snap.name, new_snap.name));
        }
        if old_snap.enabled != new_snap.enabled {
            changes.push(format!(
                "Enabled: {} -> {}",
                old_snap.enabled, new_snap.enabled
            ));
        }
        if old_snap.trigger_type != new_snap.trigger_type {
            changes.push(format!(
                "Trigger: {} -> {}",
                old_snap.trigger_type.label(),
                new_snap.trigger_type.label()
            ));
        }
        if old_snap.exempt_roles != new_snap.exempt_roles {
            changes.push(format!(
                "Exempt Roles: {} -> {}",
                old_snap.exempt_roles.len(),
                new_snap.exempt_roles.len()
            ));
        }
        if old_snap.exempt_channels != new_snap.exempt_channels {
            changes.push(format!(
                "Exempt Channels: {} -> {}",
                old_snap.exempt_channels.len(),
                new_snap.exempt_channels.len()
            ));
        }
        if old_snap.action_count != new_snap.action_count {
            changes.push(format!(
                "Actions: {} -> {}",
                old_snap.action_count, new_snap.action_count
            ));
        }

        if changes.is_empty() {
            return;
        }

        self.dispatch(
            client,
            LogEntry {
                guild_id: r.guild_id.clone(),
                event_type: LogEventType::AutoModRuleUpdate,
                title: "AutoMod Rule Updated".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Rule".to_string(),
                        value: value_or_none(&new_snap.name),
                        inline: true,
                    },
                    LogField {
                        name: "Rule ID".to_string(),
                        value: r.id.clone(),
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

    pub async fn on_automod_rule_delete(
        &self,
        client: &Arc<dyn DiscordClient>,
        r: &AutoModRuleEvent,
    ) {
        if r.guild_id.is_empty() || r.id.is_empty() {
            return;
        }
        let cached = self.cache.pop_auto_mod_rule(&r.id);
        let name = if r.name.is_empty() {
            cached.as_ref().map(|c| c.name.as_str()).unwrap_or("")
        } else {
            &r.name
        };

        self.dispatch(
            client,
            LogEntry {
                guild_id: r.guild_id.clone(),
                event_type: LogEventType::AutoModRuleDelete,
                title: "AutoMod Rule Deleted".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Rule".to_string(),
                        value: value_or_none(name),
                        inline: true,
                    },
                    LogField {
                        name: "Rule ID".to_string(),
                        value: r.id.clone(),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_automod_action_execution(
        &self,
        client: &Arc<dyn DiscordClient>,
        e: &AutoModActionExecutionEvent,
    ) {
        if e.guild_id.is_empty() {
            return;
        }
        self.dispatch(
            client,
            LogEntry {
                guild_id: e.guild_id.clone(),
                event_type: LogEventType::AutoModAction,
                title: "AutoMod Action Triggered".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Member".to_string(),
                        value: format_optional_user(&e.user_id),
                        inline: true,
                    },
                    LogField {
                        name: "Channel".to_string(),
                        value: format_optional_channel(&e.channel_id),
                        inline: true,
                    },
                    LogField {
                        name: "Action".to_string(),
                        value: e.action_type.label(),
                        inline: true,
                    },
                    LogField {
                        name: "Rule ID".to_string(),
                        value: value_or_none(&e.rule_id),
                        inline: true,
                    },
                    LogField {
                        name: "Matched Keyword".to_string(),
                        value: value_or_none(&e.matched_keyword),
                        inline: true,
                    },
                    LogField {
                        name: "Content".to_string(),
                        value: value_or_none(&e.content),
                        inline: false,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_webhooks_update(
        &self,
        client: &Arc<dyn DiscordClient>,
        w: &WebhooksUpdateEvent,
    ) {
        if w.guild_id.is_empty() || w.channel_id.is_empty() {
            return;
        }
        self.dispatch(
            client,
            LogEntry {
                guild_id: w.guild_id.clone(),
                event_type: LogEventType::WebhookUpdate,
                title: "Webhook Updated".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Channel".to_string(),
                        value: format_channel_ref(client, &w.channel_id),
                        inline: true,
                    },
                    LogField {
                        name: "Channel ID".to_string(),
                        value: w.channel_id.clone(),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_guild_integrations_update(
        &self,
        client: &Arc<dyn DiscordClient>,
        i: &GuildIntegrationsUpdateEvent,
    ) {
        if i.guild_id.is_empty() {
            return;
        }
        let guild_name = client.guild_name(&i.guild_id);
        let server_val = first_non_empty(&guild_name, &i.guild_id).to_string();

        self.dispatch(
            client,
            LogEntry {
                guild_id: i.guild_id.clone(),
                event_type: LogEventType::GuildIntegrationsUpdate,
                title: "Server Integrations Updated".to_string(),
                description: String::new(),
                fields: vec![LogField {
                    name: "Server".to_string(),
                    value: server_val,
                    inline: true,
                }],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_integration_create(
        &self,
        client: &Arc<dyn DiscordClient>,
        i: &IntegrationEvent,
    ) {
        if i.guild_id.is_empty() {
            return;
        }
        self.dispatch(
            client,
            LogEntry {
                guild_id: i.guild_id.clone(),
                event_type: LogEventType::IntegrationCreate,
                title: "Integration Created".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Name".to_string(),
                        value: value_or_none(&i.name),
                        inline: true,
                    },
                    LogField {
                        name: "Type".to_string(),
                        value: value_or_none(&i.kind),
                        inline: true,
                    },
                    LogField {
                        name: "Integration ID".to_string(),
                        value: value_or_none(&i.id),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_integration_update(
        &self,
        client: &Arc<dyn DiscordClient>,
        i: &IntegrationEvent,
    ) {
        if i.guild_id.is_empty() {
            return;
        }
        self.dispatch(
            client,
            LogEntry {
                guild_id: i.guild_id.clone(),
                event_type: LogEventType::IntegrationUpdate,
                title: "Integration Updated".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Name".to_string(),
                        value: value_or_none(&i.name),
                        inline: true,
                    },
                    LogField {
                        name: "Type".to_string(),
                        value: value_or_none(&i.kind),
                        inline: true,
                    },
                    LogField {
                        name: "Enabled".to_string(),
                        value: i.enabled.to_string(),
                        inline: true,
                    },
                    LogField {
                        name: "Integration ID".to_string(),
                        value: value_or_none(&i.id),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_integration_delete(
        &self,
        client: &Arc<dyn DiscordClient>,
        i: &IntegrationDeleteEvent,
    ) {
        if i.guild_id.is_empty() || i.id.is_empty() {
            return;
        }
        self.dispatch(
            client,
            LogEntry {
                guild_id: i.guild_id.clone(),
                event_type: LogEventType::IntegrationDelete,
                title: "Integration Deleted".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Integration ID".to_string(),
                        value: i.id.clone(),
                        inline: true,
                    },
                    LogField {
                        name: "Application ID".to_string(),
                        value: value_or_none(&i.application_id),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_guild_audit_log_entry_create(
        &self,
        client: &Arc<dyn DiscordClient>,
        a: &GuildAuditLogEntryEvent,
    ) {
        if a.guild_id.is_empty() {
            return;
        }
        let action_label = match a.action_type {
            Some(code) => format!("Action({code})"),
            None => "Unknown".to_string(),
        };
        self.dispatch(
            client,
            LogEntry {
                guild_id: a.guild_id.clone(),
                event_type: LogEventType::AuditLogEntry,
                title: "Audit Log Entry Created".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Action".to_string(),
                        value: action_label,
                        inline: true,
                    },
                    LogField {
                        name: "Actor".to_string(),
                        value: format_optional_user(&a.user_id),
                        inline: true,
                    },
                    LogField {
                        name: "Target ID".to_string(),
                        value: value_or_none(&a.target_id),
                        inline: true,
                    },
                    LogField {
                        name: "Reason".to_string(),
                        value: value_or_none(&a.reason),
                        inline: false,
                    },
                    LogField {
                        name: "Entry ID".to_string(),
                        value: value_or_none(&a.id),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_application_command_permissions_update(
        &self,
        client: &Arc<dyn DiscordClient>,
        p: &CommandPermissionsUpdateEvent,
    ) {
        if p.guild_id.is_empty() {
            return;
        }
        self.dispatch(
            client,
            LogEntry {
                guild_id: p.guild_id.clone(),
                event_type: LogEventType::CommandPermissionsUpdate,
                title: "Command Permissions Updated".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Command / Target ID".to_string(),
                        value: value_or_none(&p.id),
                        inline: true,
                    },
                    LogField {
                        name: "Application ID".to_string(),
                        value: value_or_none(&p.application_id),
                        inline: true,
                    },
                    LogField {
                        name: "Rules".to_string(),
                        value: p.permission_count.to_string(),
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
