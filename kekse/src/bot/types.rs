use std::collections::HashMap;

use chrono::{DateTime, TimeZone, Utc};
use serde::{Deserialize, Serialize};

pub const EPHEMERAL_FLAG: u64 = 1 << 6;

pub struct Permissions;

impl Permissions {
    pub const KICK_MEMBERS: u64 = 1 << 1;
    pub const BAN_MEMBERS: u64 = 1 << 2;
    pub const ADMINISTRATOR: u64 = 1 << 3;
    pub const MANAGE_CHANNELS: u64 = 1 << 4;
    pub const MANAGE_GUILD: u64 = 1 << 5;
    pub const VIEW_AUDIT_LOG: u64 = 1 << 7;
    pub const VIEW_CHANNEL: u64 = 1 << 10;
    pub const SEND_MESSAGES: u64 = 1 << 11;
    pub const MANAGE_MESSAGES: u64 = 1 << 13;
    pub const EMBED_LINKS: u64 = 1 << 14;
    pub const ATTACH_FILES: u64 = 1 << 15;
    pub const READ_MESSAGE_HISTORY: u64 = 1 << 16;
    pub const MENTION_EVERYONE: u64 = 1 << 17;
    pub const CONNECT: u64 = 1 << 20;
    pub const SPEAK: u64 = 1 << 21;
    pub const MOVE_MEMBERS: u64 = 1 << 24;
    pub const MANAGE_ROLES: u64 = 1 << 28;
    pub const MANAGE_WEBHOOKS: u64 = 1 << 29;
    pub const MODERATE_MEMBERS: u64 = 1 << 40;
    pub const ALL: u64 = u64::MAX;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CommandOptionType {
    SubCommand = 1,
    SubCommandGroup = 2,
    #[default]
    String = 3,
    Integer = 4,
    Boolean = 5,
    User = 6,
    Channel = 7,
    Number = 10,
    Attachment = 11,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[repr(u8)]
pub enum ChannelType {
    #[default]
    GuildText = 0,
    GuildVoice = 2,
    GuildCategory = 4,
    GuildNews = 5,
    GuildNewsThread = 10,
    GuildPublicThread = 11,
    GuildPrivateThread = 12,
    GuildStageVoice = 13,
    GuildForum = 15,
    GuildMedia = 16,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum InteractionContextType {
    Guild = 0,
    BotDm = 1,
    PrivateChannel = 2,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum InstallationContextType {
    Guild = 0,
    User = 1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum CommandKind {
    #[default]
    ChatInput = 1,
    User = 2,
    Message = 3,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandChoice {
    pub name: String,
    pub value: String,
    pub name_localizations: Vec<(String, String)>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandOptionDef {
    pub kind: CommandOptionType,
    pub name: String,
    pub description: String,
    pub description_localizations: Vec<(String, String)>,
    pub required: bool,
    pub choices: Vec<CommandChoice>,
    pub options: Vec<CommandOptionDef>,
    pub channel_types: Vec<ChannelType>,
    pub min_value: Option<i64>,
    pub max_value: Option<i64>,
    pub autocomplete: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandDef {
    pub name: String,
    pub description: String,
    pub description_localizations: Vec<(String, String)>,
    pub kind: CommandKind,
    pub default_member_permissions: Option<u64>,
    pub dm_permission: Option<bool>,
    pub contexts: Option<Vec<InteractionContextType>>,
    pub integration_types: Option<Vec<InstallationContextType>>,
    pub options: Vec<CommandOptionDef>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct User {
    pub id: String,
    pub username: String,
    pub discriminator: String,
    pub global_name: String,
    pub avatar_url: String,
    pub bot: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResolvedUser {
    pub id: String,
    pub username: String,
    pub global_name: String,
    pub avatar_url: String,
    pub bot: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Member {
    pub guild_id: String,
    pub user: Option<User>,
    pub nick: String,
    pub roles: Vec<String>,
    pub permissions: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuildMemberAdd {
    pub guild_id: String,
    pub member: Member,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EmbedField {
    pub name: String,
    pub value: String,
    pub inline: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EmbedFooter {
    pub text: String,
    pub icon_url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EmbedThumbnail {
    pub url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EmbedImage {
    pub url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EmbedAuthor {
    pub name: String,
    pub icon_url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Embed {
    pub title: String,
    pub description: String,
    pub color: Option<u32>,
    pub author: Option<EmbedAuthor>,
    pub fields: Vec<EmbedField>,
    pub footer: Option<EmbedFooter>,
    pub thumbnail: Option<EmbedThumbnail>,
    pub image: Option<EmbedImage>,
    pub timestamp: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum ButtonStyle {
    #[default]
    Primary = 1,
    Secondary = 2,
    Success = 3,
    Danger = 4,
    Link = 5,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum SelectMenuKind {
    #[default]
    String = 3,
    User = 5,
    Role = 6,
    Mentionable = 7,
    Channel = 8,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SelectOption {
    pub label: String,
    pub value: String,
    pub description: String,
    pub default: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum TextInputStyle {
    #[default]
    Short = 1,
    Paragraph = 2,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Component {
    Button {
        custom_id: String,
        label: String,
        style: ButtonStyle,
        disabled: bool,
        url: Option<String>,
    },
    SelectMenu {
        kind: SelectMenuKind,
        custom_id: String,
        placeholder: String,
        min_values: Option<u8>,
        max_values: Option<u8>,
        options: Vec<SelectOption>,
        channel_types: Vec<ChannelType>,
        disabled: bool,
    },
    TextInput {
        custom_id: String,
        label: String,
        style: TextInputStyle,
        placeholder: String,
        value: String,
        required: bool,
        min_length: Option<u16>,
        max_length: Option<u16>,
    },
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ActionRow {
    pub components: Vec<Component>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessageSend {
    pub content: String,
    pub embeds: Vec<Embed>,
    pub components: Vec<ActionRow>,
    pub suppress_mentions: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Message {
    pub id: String,
    pub channel_id: String,
    pub content: String,
    pub embeds: Vec<Embed>,
    pub components: Vec<ActionRow>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InteractionType {
    #[default]
    ApplicationCommand,
    MessageComponent,
    Autocomplete,
    ModalSubmit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandOptionValue {
    String(String),
    Integer(i64),
    Boolean(bool),
    User(String),
    Channel(String),
    SubCommand(Vec<CommandOption>),
    SubCommandGroup(Vec<CommandOption>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOption {
    pub name: String,
    pub value: CommandOptionValue,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApplicationCommandData {
    pub id: String,
    pub name: String,
    pub target_id: Option<String>,
    pub options: Vec<CommandOption>,
    pub resolved_users: HashMap<String, ResolvedUser>,
    pub resolved_attachments: HashMap<String, AttachmentInfo>,
    pub resolved_messages: HashMap<String, ChannelMessageInfo>,
}

impl ApplicationCommandData {
    pub fn get_option(&self, name: &str) -> Option<&CommandOption> {
        self.options.iter().find(|o| o.name == name)
    }

    pub fn get_string(&self, name: &str) -> Option<&str> {
        match &self.get_option(name)?.value {
            CommandOptionValue::String(v) => Some(v.as_str()),
            _ => None,
        }
    }

    pub fn get_int(&self, name: &str) -> Option<i64> {
        match &self.get_option(name)?.value {
            CommandOptionValue::Integer(v) => Some(*v),
            _ => None,
        }
    }

    pub fn get_bool(&self, name: &str) -> Option<bool> {
        match &self.get_option(name)?.value {
            CommandOptionValue::Boolean(v) => Some(*v),
            _ => None,
        }
    }

    pub fn get_user_id(&self, name: &str) -> Option<&str> {
        match &self.get_option(name)?.value {
            CommandOptionValue::User(v) => Some(v.as_str()),
            _ => None,
        }
    }

    pub fn get_channel_id(&self, name: &str) -> Option<&str> {
        match &self.get_option(name)?.value {
            CommandOptionValue::Channel(v) => Some(v.as_str()),
            _ => None,
        }
    }

    pub fn get_attachment_id(&self, name: &str) -> Option<&str> {
        self.get_string(name)
    }

    pub fn get_resolved_attachment(&self, id: &str) -> Option<&AttachmentInfo> {
        self.resolved_attachments.get(id)
    }

    pub fn get_resolved_user(&self, id: &str) -> Option<&ResolvedUser> {
        self.resolved_users.get(id)
    }

    pub fn get_target_message(&self) -> Option<&ChannelMessageInfo> {
        let tid = self.target_id.as_deref()?;
        self.resolved_messages.get(tid)
    }

    pub fn subcommand(&self) -> Option<(&str, &[CommandOption])> {
        for opt in &self.options {
            if let CommandOptionValue::SubCommand(sub_opts) = &opt.value {
                return Some((opt.name.as_str(), sub_opts.as_slice()));
            }
        }
        None
    }

    pub fn get_sub_string<'a>(sub_opts: &'a [CommandOption], name: &str) -> Option<&'a str> {
        match &sub_opts.iter().find(|o| o.name == name)?.value {
            CommandOptionValue::String(v) => Some(v.as_str()),
            _ => None,
        }
    }

    pub fn get_sub_int(sub_opts: &[CommandOption], name: &str) -> Option<i64> {
        match &sub_opts.iter().find(|o| o.name == name)?.value {
            CommandOptionValue::Integer(v) => Some(*v),
            _ => None,
        }
    }

    pub fn get_sub_user_id<'a>(sub_opts: &'a [CommandOption], name: &str) -> Option<&'a str> {
        match &sub_opts.iter().find(|o| o.name == name)?.value {
            CommandOptionValue::User(v) => Some(v.as_str()),
            _ => None,
        }
    }

    pub fn get_sub_bool(sub_opts: &[CommandOption], name: &str) -> Option<bool> {
        match &sub_opts.iter().find(|o| o.name == name)?.value {
            CommandOptionValue::Boolean(v) => Some(*v),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MessageComponentData {
    pub custom_id: String,
    pub component_type: u8,
    pub values: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModalInputValue {
    pub custom_id: String,
    pub value: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModalSubmitData {
    pub custom_id: String,
    pub components: Vec<Vec<ModalInputValue>>,
}

impl ModalSubmitData {
    pub fn get_value(&self, custom_id: &str) -> Option<&str> {
        for row in &self.components {
            for item in row {
                if item.custom_id == custom_id {
                    return Some(item.value.as_str());
                }
            }
        }
        None
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum InteractionData {
    #[default]
    None,
    ApplicationCommand(ApplicationCommandData),
    MessageComponent(MessageComponentData),
    Autocomplete(ApplicationCommandData),
    ModalSubmit(ModalSubmitData),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Interaction {
    pub id: String,
    pub token: String,
    pub kind: InteractionType,
    pub guild_id: String,
    pub channel_id: String,
    pub locale: String,
    pub member: Option<Member>,
    pub user: Option<User>,
    pub message: Option<Message>,
    pub data: InteractionData,
}

impl Interaction {
    pub fn application_command_data(&self) -> Option<&ApplicationCommandData> {
        match &self.data {
            InteractionData::ApplicationCommand(d) | InteractionData::Autocomplete(d) => Some(d),
            _ => None,
        }
    }

    pub fn message_component_data(&self) -> Option<&MessageComponentData> {
        match &self.data {
            InteractionData::MessageComponent(d) => Some(d),
            _ => None,
        }
    }

    pub fn modal_submit_data(&self) -> Option<&ModalSubmitData> {
        match &self.data {
            InteractionData::ModalSubmit(d) => Some(d),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InteractionResponseType {
    ChannelMessageWithSource,
    DeferredChannelMessageWithSource,
    UpdateMessage,
    DeferredUpdateMessage,
    ApplicationCommandAutocompleteResult,
    Modal,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AutocompleteChoice {
    pub name: String,
    pub value: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InteractionResponseData {
    pub content: String,
    pub embeds: Vec<Embed>,
    pub components: Vec<ActionRow>,
    pub files: Vec<(String, Vec<u8>)>,
    pub flags: u64,
    pub custom_id: String,
    pub title: String,
    pub choices: Vec<AutocompleteChoice>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InteractionResponse {
    pub kind: InteractionResponseType,
    pub data: Option<InteractionResponseData>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoleInfo {
    pub id: String,
    pub name: String,
    pub position: i64,
    pub managed: bool,
    pub permissions: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachmentInfo {
    pub id: String,
    pub filename: String,
    pub url: String,
    pub content_type: Option<String>,
    pub size: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuildMessageEvent {
    pub id: String,
    pub guild_id: String,
    pub channel_id: String,
    pub author_id: String,
    pub author_username: String,
    pub author_bot: bool,
    pub webhook_id: Option<String>,
    pub member_roles: Vec<String>,
    pub content: String,
    pub attachments: Vec<AttachmentInfo>,
    pub mention_everyone: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuildMessageUpdateEvent {
    pub id: String,
    pub guild_id: String,
    pub channel_id: String,
    pub author_id: String,
    pub author_bot: bool,
    pub webhook_id: Option<String>,
    pub member_roles: Vec<String>,
    pub content: Option<String>,
    pub attachments: Option<Vec<AttachmentInfo>>,
    pub mention_everyone: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WebhookUpdateEvent {
    pub guild_id: String,
    pub channel_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuildBanAddEvent {
    pub guild_id: String,
    pub user: User,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuildMemberRemoveEvent {
    pub guild_id: String,
    pub user: User,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChannelCreateEvent {
    pub guild_id: String,
    pub channel_id: String,
    pub kind: ChannelType,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChannelDeleteEvent {
    pub guild_id: String,
    pub channel_id: String,
    pub kind: ChannelType,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoleDeleteEvent {
    pub guild_id: String,
    pub role_id: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VoiceStateUpdateEvent {
    pub guild_id: String,
    pub user_id: String,
    pub username: String,
    pub display_name: String,
    pub old_channel_id: Option<String>,
    pub new_channel_id: Option<String>,
    pub is_bot: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionOverwriteData {
    pub id: String,
    /// `0 = role`, `1 = member`
    pub kind: u8,
    pub allow: u64,
    pub deny: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChannelInfo {
    pub id: String,
    pub guild_id: String,
    pub name: String,
    pub kind: ChannelType,
    pub parent_id: Option<String>,
    pub position: i64,
    pub topic: String,
    pub nsfw: bool,
    pub rate_limit_per_user: u16,
    pub bitrate: u32,
    pub user_limit: u16,
    pub permission_overwrites: Vec<PermissionOverwriteData>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateChannelSpec {
    pub name: String,
    pub kind: ChannelType,
    pub parent_id: Option<String>,
    pub position: Option<i64>,
    pub topic: Option<String>,
    pub nsfw: Option<bool>,
    pub rate_limit_per_user: Option<u16>,
    pub bitrate: Option<u32>,
    pub user_limit: Option<u16>,
    pub permission_overwrites: Vec<PermissionOverwriteData>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuildRoleSpec {
    pub name: String,
    pub color: u32,
    pub hoist: bool,
    pub mentionable: bool,
    pub permissions: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GuildRoleDetails {
    pub id: String,
    pub name: String,
    pub color: u32,
    pub hoist: bool,
    pub mentionable: bool,
    pub permissions: u64,
    pub position: i64,
    pub managed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RolePositionUpdate {
    pub role_id: String,
    pub position: i64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WebhookInfo {
    pub id: String,
    pub guild_id: String,
    pub channel_id: String,
    pub name: String,
    pub user_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuditLogEntryInfo {
    pub id: String,
    pub guild_id: String,
    pub action_type: u8,
    pub user_id: String,
    pub target_id: String,
    pub reason: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChannelMessageInfo {
    pub id: String,
    pub channel_id: String,
    pub author_id: String,
    pub author_username: String,
    pub author_global_name: String,
    pub author_avatar_url: String,
    pub author_is_bot: bool,
    pub content: String,
    pub attachment_urls: Vec<String>,
    pub timestamp: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuildMemberProfile {
    pub user_id: String,
    pub username: String,
    pub global_name: String,
    pub nickname: String,
    pub avatar_url: String,
    pub is_bot: bool,
    pub role_ids: Vec<String>,
}

pub fn snowflake_created_at(id: &str) -> Option<DateTime<Utc>> {
    let val = id.parse::<u64>().ok().filter(|&v| v > 0)?;
    let ms = i64::try_from((val >> 22).saturating_add(1_420_070_400_000)).ok()?;
    Utc.timestamp_millis_opt(ms).single()
}
