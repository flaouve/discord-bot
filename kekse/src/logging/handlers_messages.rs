use std::sync::Arc;

use crate::bot::{
    ApplicationCommandData, CommandOption, CommandOptionValue, DiscordClient, Interaction,
    InteractionType,
};
use crate::store::LogEventType;

use super::formatter::format_bulk_delete_snippets_with_limits;
use super::service::{
    attachment_urls, cached_message_from_dto, format_cached_author, format_channel_ref,
    format_message_content, format_user_ref, value_or_none, LoggingService,
};
use super::types::{
    ChannelPinsUpdateEvent, LogEmoji, LogEntry, LogField, LogUser, MessageCreateEvent,
    MessageDeleteBulkEvent, MessageDeleteEvent, MessagePollVoteEvent, MessageReactionAddEvent,
    MessageReactionRemoveAllEvent, MessageReactionRemoveEvent, MessageUpdateEvent,
    ReactionRemoveEmojiEvent,
};

impl LoggingService {
    /// Always caches guild messages with content or attachments, and logs `message_create`
    /// for non-bot authors.
    pub async fn on_message_create(
        &self,
        client: &Arc<dyn DiscordClient>,
        ev: &MessageCreateEvent,
    ) {
        let m = &ev.message;
        if m.guild_id.is_empty() || m.id.is_empty() {
            return;
        }
        if !m.content.is_empty() || !m.attachments.is_empty() {
            self.cache.set_message(cached_message_from_dto(m));
        }

        let bot_id = client.bot_user_id();
        let Some(author) = &m.author else {
            return;
        };
        if author.id.is_empty() || (!bot_id.is_empty() && author.id == bot_id) {
            return;
        }

        let attachments = attachment_urls(&m.attachments);
        self.dispatch(
            client,
            LogEntry {
                guild_id: m.guild_id.clone(),
                event_type: LogEventType::MessageCreate,
                title: "Message Sent".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Channel".to_string(),
                        value: format_channel_ref(client, &m.channel_id),
                        inline: true,
                    },
                    LogField {
                        name: "Author".to_string(),
                        value: format_user_ref(author),
                        inline: true,
                    },
                    LogField {
                        name: "Message ID".to_string(),
                        value: m.id.clone(),
                        inline: true,
                    },
                    LogField {
                        name: "Content".to_string(),
                        value: format_message_content(&m.content, &attachments),
                        inline: false,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    /// Diffs edits against cached messages and guards against uncached link-preview unfurls.
    pub async fn on_message_update(
        &self,
        client: &Arc<dyn DiscordClient>,
        ev: &MessageUpdateEvent,
    ) {
        let m = &ev.message;
        if m.guild_id.is_empty() || m.id.is_empty() {
            return;
        }
        let bot_id = client.bot_user_id();
        if !bot_id.is_empty() && m.author.as_ref().is_some_and(|a| a.id == bot_id) {
            return;
        }

        let new_attachments = attachment_urls(&m.attachments);
        let Some(old_msg) = self.cache.get_message(&m.guild_id, &m.id) else {
            if m.edited_timestamp.is_none() {
                return;
            }
            if !m.content.is_empty() || !new_attachments.is_empty() {
                self.cache.set_message(cached_message_from_dto(m));
            }
            let author_val = match &m.author {
                Some(a) if !a.id.is_empty() => format_user_ref(a),
                _ => "Unknown".to_string(),
            };
            self.dispatch(
                client,
                LogEntry {
                    guild_id: m.guild_id.clone(),
                    event_type: LogEventType::MessageEdit,
                    title: "Message Edited".to_string(),
                    description: String::new(),
                    fields: vec![
                        LogField {
                            name: "Channel".to_string(),
                            value: format_channel_ref(client, &m.channel_id),
                            inline: true,
                        },
                        LogField {
                            name: "Author".to_string(),
                            value: author_val,
                            inline: true,
                        },
                        LogField {
                            name: "Message ID".to_string(),
                            value: m.id.clone(),
                            inline: true,
                        },
                        LogField {
                            name: "Before".to_string(),
                            value: "(not cached)".to_string(),
                            inline: false,
                        },
                        LogField {
                            name: "After".to_string(),
                            value: format_message_content(&m.content, &new_attachments),
                            inline: false,
                        },
                    ],
                    thumbnail_url: String::new(),
                    timestamp: Some((self.clock)()),
                },
            )
            .await;
            return;
        };

        if !bot_id.is_empty() && old_msg.author_id == bot_id {
            return;
        }

        if m.edited_timestamp.is_none() && m.content.is_empty() && new_attachments.is_empty() {
            return;
        }
        if m.edited_timestamp.is_none()
            && old_msg.content == m.content
            && old_msg.attachment_urls == new_attachments
        {
            return;
        }

        let mut updated = old_msg.clone();
        updated.content = m.content.clone();
        updated.attachment_urls = new_attachments.clone();
        if !m.channel_id.is_empty() {
            updated.channel_id = m.channel_id.clone();
        }
        if let Some(author) = &m.author {
            if !author.id.is_empty() {
                updated.author_id = author.id.clone();
                updated.author_tag = author.display_tag();
            }
        }
        self.cache.set_message(updated.clone());

        let author_val = format_cached_author(&updated.author_id, &updated.author_tag);
        self.dispatch(
            client,
            LogEntry {
                guild_id: m.guild_id.clone(),
                event_type: LogEventType::MessageEdit,
                title: "Message Edited".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Channel".to_string(),
                        value: format_channel_ref(client, &m.channel_id),
                        inline: true,
                    },
                    LogField {
                        name: "Author".to_string(),
                        value: author_val,
                        inline: true,
                    },
                    LogField {
                        name: "Message ID".to_string(),
                        value: m.id.clone(),
                        inline: true,
                    },
                    LogField {
                        name: "Before".to_string(),
                        value: format_message_content(&old_msg.content, &old_msg.attachment_urls),
                        inline: false,
                    },
                    LogField {
                        name: "After".to_string(),
                        value: format_message_content(&m.content, &new_attachments),
                        inline: false,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_message_delete(&self, client: &Arc<dyn DiscordClient>, m: &MessageDeleteEvent) {
        if m.guild_id.is_empty() || m.id.is_empty() {
            return;
        }
        let bot_id = client.bot_user_id();

        let old_msg = self
            .cache
            .pop_message(&m.guild_id, &m.id)
            .or_else(|| m.before_delete.as_ref().map(cached_message_from_dto));

        if let Some(ref old) = old_msg {
            if !bot_id.is_empty() && old.author_id == bot_id {
                return;
            }
        }

        let (author_val, content_val) = match old_msg {
            Some(old) => (
                format_cached_author(&old.author_id, &old.author_tag),
                format_message_content(&old.content, &old.attachment_urls),
            ),
            None => ("(unknown)".to_string(), "(not cached)".to_string()),
        };

        self.dispatch(
            client,
            LogEntry {
                guild_id: m.guild_id.clone(),
                event_type: LogEventType::MessageDelete,
                title: "Message Deleted".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Channel".to_string(),
                        value: format_channel_ref(client, &m.channel_id),
                        inline: true,
                    },
                    LogField {
                        name: "Author".to_string(),
                        value: author_val,
                        inline: true,
                    },
                    LogField {
                        name: "Message ID".to_string(),
                        value: m.id.clone(),
                        inline: true,
                    },
                    LogField {
                        name: "Content".to_string(),
                        value: content_val,
                        inline: false,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_message_delete_bulk(
        &self,
        client: &Arc<dyn DiscordClient>,
        m: &MessageDeleteBulkEvent,
    ) {
        if m.guild_id.is_empty() {
            return;
        }
        let popped = self.cache.pop_messages(&m.guild_id, &m.messages);
        let total = m.messages.len();
        self.dispatch(
            client,
            LogEntry {
                guild_id: m.guild_id.clone(),
                event_type: LogEventType::MessageBulkDelete,
                title: "Bulk Message Delete".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Channel".to_string(),
                        value: format_channel_ref(client, &m.channel_id),
                        inline: true,
                    },
                    LogField {
                        name: "Deleted Count".to_string(),
                        value: total.to_string(),
                        inline: true,
                    },
                    LogField {
                        name: "Preview".to_string(),
                        value: format_bulk_delete_snippets_with_limits(
                            &popped,
                            total,
                            self.max_bulk_delete_snippets,
                            self.max_bulk_delete_snippet_chars,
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

    pub async fn on_message_reaction_add(
        &self,
        client: &Arc<dyn DiscordClient>,
        r: &MessageReactionAddEvent,
    ) {
        if r.guild_id.is_empty() || r.user_id.is_empty() || r.message_id.is_empty() {
            return;
        }
        let bot_id = client.bot_user_id();
        if !bot_id.is_empty() && r.user_id == bot_id {
            return;
        }

        let member_val = match &r.member_user {
            Some(u) if !u.id.is_empty() => format_user_ref(u),
            _ => format!("<@{}>", r.user_id),
        };

        self.dispatch(
            client,
            LogEntry {
                guild_id: r.guild_id.clone(),
                event_type: LogEventType::MessageReactionAdd,
                title: "Reaction Added".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Member".to_string(),
                        value: member_val,
                        inline: true,
                    },
                    LogField {
                        name: "Channel".to_string(),
                        value: format_channel_ref(client, &r.channel_id),
                        inline: true,
                    },
                    LogField {
                        name: "Emoji".to_string(),
                        value: format_discord_emoji(&r.emoji),
                        inline: true,
                    },
                    LogField {
                        name: "Message ID".to_string(),
                        value: r.message_id.clone(),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_message_reaction_remove(
        &self,
        client: &Arc<dyn DiscordClient>,
        r: &MessageReactionRemoveEvent,
    ) {
        if r.guild_id.is_empty() || r.user_id.is_empty() || r.message_id.is_empty() {
            return;
        }
        let bot_id = client.bot_user_id();
        if !bot_id.is_empty() && r.user_id == bot_id {
            return;
        }

        self.dispatch(
            client,
            LogEntry {
                guild_id: r.guild_id.clone(),
                event_type: LogEventType::MessageReactionRemove,
                title: "Reaction Removed".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Member".to_string(),
                        value: format!("<@{}>", r.user_id),
                        inline: true,
                    },
                    LogField {
                        name: "Channel".to_string(),
                        value: format_channel_ref(client, &r.channel_id),
                        inline: true,
                    },
                    LogField {
                        name: "Emoji".to_string(),
                        value: format_discord_emoji(&r.emoji),
                        inline: true,
                    },
                    LogField {
                        name: "Message ID".to_string(),
                        value: r.message_id.clone(),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_message_reaction_remove_all(
        &self,
        client: &Arc<dyn DiscordClient>,
        r: &MessageReactionRemoveAllEvent,
    ) {
        if r.guild_id.is_empty() || r.message_id.is_empty() {
            return;
        }
        self.dispatch(
            client,
            LogEntry {
                guild_id: r.guild_id.clone(),
                event_type: LogEventType::MessageReactionRemoveAll,
                title: "Reactions Cleared".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Channel".to_string(),
                        value: format_channel_ref(client, &r.channel_id),
                        inline: true,
                    },
                    LogField {
                        name: "Message ID".to_string(),
                        value: r.message_id.clone(),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_message_reaction_remove_emoji(
        &self,
        client: &Arc<dyn DiscordClient>,
        r: &ReactionRemoveEmojiEvent,
    ) {
        if r.guild_id.is_empty() || r.channel_id.is_empty() || r.message_id.is_empty() {
            return;
        }
        self.dispatch(
            client,
            LogEntry {
                guild_id: r.guild_id.clone(),
                event_type: LogEventType::MessageReactionRemoveEmoji,
                title: "Reaction Emoji Cleared".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Channel".to_string(),
                        value: format_channel_ref(client, &r.channel_id),
                        inline: true,
                    },
                    LogField {
                        name: "Emoji".to_string(),
                        value: format_discord_emoji(&r.emoji),
                        inline: true,
                    },
                    LogField {
                        name: "Message ID".to_string(),
                        value: r.message_id.clone(),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_message_poll_vote_add(
        &self,
        client: &Arc<dyn DiscordClient>,
        v: &MessagePollVoteEvent,
    ) {
        if v.guild_id.is_empty() || v.user_id.is_empty() || v.message_id.is_empty() {
            return;
        }
        let bot_id = client.bot_user_id();
        if !bot_id.is_empty() && v.user_id == bot_id {
            return;
        }

        self.dispatch(
            client,
            LogEntry {
                guild_id: v.guild_id.clone(),
                event_type: LogEventType::MessagePollVoteAdd,
                title: "Poll Vote Added".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Member".to_string(),
                        value: format!("<@{}>", v.user_id),
                        inline: true,
                    },
                    LogField {
                        name: "Channel".to_string(),
                        value: format_channel_ref(client, &v.channel_id),
                        inline: true,
                    },
                    LogField {
                        name: "Answer ID".to_string(),
                        value: v.answer_id.to_string(),
                        inline: true,
                    },
                    LogField {
                        name: "Message ID".to_string(),
                        value: v.message_id.clone(),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_message_poll_vote_remove(
        &self,
        client: &Arc<dyn DiscordClient>,
        v: &MessagePollVoteEvent,
    ) {
        if v.guild_id.is_empty() || v.user_id.is_empty() || v.message_id.is_empty() {
            return;
        }
        let bot_id = client.bot_user_id();
        if !bot_id.is_empty() && v.user_id == bot_id {
            return;
        }

        self.dispatch(
            client,
            LogEntry {
                guild_id: v.guild_id.clone(),
                event_type: LogEventType::MessagePollVoteRemove,
                title: "Poll Vote Removed".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Member".to_string(),
                        value: format!("<@{}>", v.user_id),
                        inline: true,
                    },
                    LogField {
                        name: "Channel".to_string(),
                        value: format_channel_ref(client, &v.channel_id),
                        inline: true,
                    },
                    LogField {
                        name: "Answer ID".to_string(),
                        value: v.answer_id.to_string(),
                        inline: true,
                    },
                    LogField {
                        name: "Message ID".to_string(),
                        value: v.message_id.clone(),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_channel_pins_update(
        &self,
        client: &Arc<dyn DiscordClient>,
        p: &ChannelPinsUpdateEvent,
    ) {
        if p.guild_id.is_empty() || p.channel_id.is_empty() {
            return;
        }
        self.dispatch(
            client,
            LogEntry {
                guild_id: p.guild_id.clone(),
                event_type: LogEventType::ChannelPinsUpdate,
                title: "Channel Pins Updated".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Channel".to_string(),
                        value: format_channel_ref(client, &p.channel_id),
                        inline: true,
                    },
                    LogField {
                        name: "Last Pin".to_string(),
                        value: value_or_none(&p.last_pin_timestamp),
                        inline: true,
                    },
                ],
                thumbnail_url: String::new(),
                timestamp: Some((self.clock)()),
            },
        )
        .await;
    }

    pub async fn on_interaction_create(&self, client: &Arc<dyn DiscordClient>, i: &Interaction) {
        if i.kind != InteractionType::ApplicationCommand || i.guild_id.is_empty() {
            return;
        }

        let user = i
            .member
            .as_ref()
            .and_then(|m| m.user.as_ref())
            .or(i.user.as_ref());

        let bot_id = client.bot_user_id();
        if !bot_id.is_empty() && user.is_some_and(|u| u.id == bot_id) {
            return;
        }

        let Some(data) = i.application_command_data() else {
            return;
        };

        let member_val = match user {
            Some(u) => format_user_ref(&LogUser {
                id: u.id.clone(),
                username: u.username.clone(),
                discriminator: u.discriminator.clone(),
                global_name: u.global_name.clone(),
                avatar: String::new(),
            }),
            None => "Unknown".to_string(),
        };

        self.dispatch(
            client,
            LogEntry {
                guild_id: i.guild_id.clone(),
                event_type: LogEventType::InteractionCommand,
                title: "Slash Command Used".to_string(),
                description: String::new(),
                fields: vec![
                    LogField {
                        name: "Member".to_string(),
                        value: member_val,
                        inline: true,
                    },
                    LogField {
                        name: "Channel".to_string(),
                        value: format_channel_ref(client, &i.channel_id),
                        inline: true,
                    },
                    LogField {
                        name: "Command".to_string(),
                        value: format_command_invocation(data),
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

fn format_discord_emoji(e: &LogEmoji) -> String {
    if !e.id.is_empty() && !e.name.is_empty() {
        if e.animated {
            return format!("<a:{}:{}> (`{}`)", e.name, e.id, e.id);
        }
        return format!("<:{}:{}> (`{}`)", e.name, e.id, e.id);
    }
    if !e.name.is_empty() {
        return e.name.clone();
    }
    if !e.id.is_empty() {
        return e.id.clone();
    }
    "(unknown)".to_string()
}

fn format_command_invocation(data: &ApplicationCommandData) -> String {
    let mut parts = vec![format!("/{}", data.name)];
    let mut opts: &[CommandOption] = &data.options;
    while let Some(first) = opts.first() {
        match &first.value {
            CommandOptionValue::SubCommand(sub) | CommandOptionValue::SubCommandGroup(sub) => {
                parts.push(first.name.clone());
                opts = sub.as_slice();
            }
            _ => break,
        }
    }
    if !opts.is_empty() {
        let arg_names: Vec<&str> = opts
            .iter()
            .filter(|o| !o.name.is_empty())
            .map(|o| o.name.as_str())
            .collect();
        if !arg_names.is_empty() {
            return format!("{} ({})", parts.join(" "), arg_names.join(", "));
        }
    }
    parts.join(" ")
}
