#![allow(dead_code)]

use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::sync::Mutex;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use kekse_bot::bot::client::{DiscordClient, DiscordError};
use kekse_bot::bot::types::{
    snowflake_created_at, AuditLogEntryInfo, ChannelInfo, ChannelMessageInfo, CreateChannelSpec,
    Embed, GuildMemberProfile, GuildRoleDetails, GuildRoleSpec, Interaction, InteractionResponse,
    InteractionResponseData, MessageSend, PermissionOverwriteData, Permissions, RoleInfo,
    RolePositionUpdate, WebhookInfo,
};
use kekse_bot::snapshot::DiscordTemplateData;
use kekse_bot::store::SqliteDb;

pub fn open_memory_db() -> SqliteDb {
    let db = SqliteDb::open(":memory:").expect("open :memory: db");
    db.migrate().expect("migrate :memory: db");
    db
}

#[derive(Debug, Clone)]
pub struct RecordedResponse {
    pub interaction: Interaction,
    pub resp: InteractionResponse,
}

#[derive(Debug, Clone)]
pub struct RecordedEdit {
    pub interaction: Interaction,
    pub content: String,
}

#[derive(Debug, Clone)]
pub struct RecordedFollowup {
    pub interaction: Interaction,
    pub ephemeral: bool,
    pub content: String,
}

#[derive(Debug, Clone)]
pub struct RecordedComplexEdit {
    pub interaction: Interaction,
    pub data: InteractionResponseData,
}

#[derive(Debug, Clone)]
pub struct RecordedComplexFollowup {
    pub interaction: Interaction,
    pub data: InteractionResponseData,
}

#[derive(Debug, Clone)]
pub struct RecordedEditedMessage {
    pub channel_id: String,
    pub message_id: String,
    pub data: MessageSend,
}

#[derive(Debug, Clone)]
pub struct RecordedThread {
    pub channel_id: String,
    pub message_id: String,
    pub name: String,
    pub thread_id: String,
}

#[derive(Debug, Clone)]
pub struct RecordedMessage {
    pub channel_id: String,
    pub content: String,
}

#[derive(Debug, Clone)]
pub struct RecordedEmbed {
    pub channel_id: String,
    pub embed: Embed,
}

#[derive(Debug, Clone)]
pub struct RecordedUserDm {
    pub user_id: String,
    pub embed: Embed,
}

#[derive(Debug, Clone)]
pub struct RecordedComplexMessage {
    pub channel_id: String,
    pub data: MessageSend,
}

#[derive(Debug, Clone)]
pub struct RecordedAttachmentMessage {
    pub channel_id: String,
    pub data: MessageSend,
    pub filename: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct RecordedMultiAttachmentMessage {
    pub channel_id: String,
    pub data: MessageSend,
    pub files: Vec<(String, Vec<u8>)>,
}

#[derive(Debug, Clone)]
pub struct RecordedMessageDelete {
    pub channel_id: String,
    pub message_id: String,
}

#[derive(Debug, Clone)]
pub struct RecordedBulkDelete {
    pub channel_id: String,
    pub message_ids: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct RecordedOverwriteSet {
    pub channel_id: String,
    pub overwrite: PermissionOverwriteData,
}

#[derive(Debug, Clone)]
pub struct RecordedOverwriteDelete {
    pub channel_id: String,
    pub target_id: String,
    pub kind: u8,
}

#[derive(Debug, Clone)]
pub struct RecordedBan {
    pub guild_id: String,
    pub user_id: String,
    pub reason: String,
    pub delete_message_days: u8,
}

#[derive(Debug, Clone)]
pub struct RecordedUnban {
    pub guild_id: String,
    pub user_id: String,
}

#[derive(Debug, Clone)]
pub struct RecordedKick {
    pub guild_id: String,
    pub user_id: String,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct RecordedTimeout {
    pub guild_id: String,
    pub user_id: String,
    pub until: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone)]
pub struct RecordedRoleChange {
    pub guild_id: String,
    pub user_id: String,
    pub role_id: String,
}

#[derive(Debug, Clone)]
pub struct RecordedNickname {
    pub guild_id: String,
    pub user_id: String,
    pub nickname: String,
}

#[derive(Debug, Clone)]
pub struct RecordedChannelEdit {
    pub channel_id: String,
    pub name: Option<String>,
    pub user_limit: Option<u16>,
    pub bitrate: Option<u32>,
}

#[derive(Debug, Clone)]
pub struct RecordedMemberMove {
    pub guild_id: String,
    pub user_id: String,
    pub channel_id: Option<String>,
}

#[derive(Debug, Default)]
pub struct FakeClientState {
    pub bot_user_id: String,
    pub bot_owner_id: Option<String>,
    pub bot_owner_id_error: Option<DiscordError>,
    pub fail_user_dm: Option<DiscordError>,
    pub next_id_seq: u64,
    pub guild_names: HashMap<String, String>,
    pub guild_rules_channels: HashMap<String, Option<String>>,
    pub guild_rules_channel_error: Option<DiscordError>,
    pub channel_names: HashMap<String, String>,
    pub role_names: HashMap<(String, String), String>,
    pub guild_owners: HashMap<String, String>,
    pub member_positions: HashMap<(String, String), Result<(i64, bool), DiscordError>>,
    pub member_permissions: HashMap<(String, String), Result<u64, DiscordError>>,
    pub roles: HashMap<(String, String), Result<RoleInfo, DiscordError>>,
    pub member_roles: HashMap<(String, String), HashSet<String>>,
    pub member_profiles: HashMap<(String, String), Result<GuildMemberProfile, DiscordError>>,
    pub channel_guilds: HashMap<String, Result<String, DiscordError>>,
    pub user_channel_permissions: HashMap<(String, String), Result<u64, DiscordError>>,
    pub user_created_at: HashMap<String, DateTime<Utc>>,
    pub user_avatars: HashMap<String, String>,

    pub channels: HashMap<String, Vec<ChannelInfo>>,
    pub guild_roles: HashMap<String, Vec<GuildRoleDetails>>,
    pub channel_messages: HashMap<String, Vec<ChannelMessageInfo>>,
    pub webhooks: HashMap<String, Vec<WebhookInfo>>,
    pub audit_logs: HashMap<String, Vec<AuditLogEntryInfo>>,
    pub discord_templates: HashMap<String, Result<DiscordTemplateData, DiscordError>>,

    pub respond_error: Option<DiscordError>,
    pub channel_delete_error: Option<DiscordError>,
    pub ban_error: Option<DiscordError>,
    pub unban_results: HashMap<(String, String), VecDeque<Result<(), DiscordError>>>,
    pub default_unban_error: Option<DiscordError>,
    pub kick_error: Option<DiscordError>,
    pub timeout_error: Option<DiscordError>,
    pub role_add_error: Option<DiscordError>,
    pub role_remove_error: Option<DiscordError>,
    pub member_has_role_error: Option<DiscordError>,
    pub nickname_error: Option<DiscordError>,
    pub send_errors: HashMap<String, VecDeque<Result<(), DiscordError>>>,
    pub message_delete_error: Option<DiscordError>,
    pub bulk_delete_error: Option<DiscordError>,
    pub channel_create_errors: VecDeque<Result<(), DiscordError>>,
    pub fail_channel_create_kinds: HashSet<u8>,
    pub overwrite_errors: VecDeque<Result<(), DiscordError>>,
    pub role_create_errors: VecDeque<Result<(), DiscordError>>,

    pub responses: Vec<RecordedResponse>,
    pub edits: Vec<RecordedEdit>,
    pub complex_edits: Vec<RecordedComplexEdit>,
    pub followups: Vec<RecordedFollowup>,
    pub complex_followups: Vec<RecordedComplexFollowup>,
    pub messages: Vec<RecordedMessage>,
    pub edited_messages: Vec<RecordedEditedMessage>,
    pub created_threads: Vec<RecordedThread>,
    pub embeds: Vec<RecordedEmbed>,
    pub user_dms: Vec<RecordedUserDm>,
    pub complex_messages: Vec<RecordedComplexMessage>,
    pub attachment_messages: Vec<RecordedAttachmentMessage>,
    pub sent_attachments: Vec<RecordedMultiAttachmentMessage>,
    pub deleted_messages: Vec<RecordedMessageDelete>,
    pub bulk_deleted_messages: Vec<RecordedBulkDelete>,
    pub created_channels: Vec<ChannelInfo>,
    pub deleted_channels: Vec<String>,
    pub overwrite_sets: Vec<RecordedOverwriteSet>,
    pub overwrite_deletes: Vec<RecordedOverwriteDelete>,
    pub created_roles: Vec<(String, GuildRoleDetails)>,
    pub edited_roles: Vec<(String, GuildRoleDetails)>,
    pub role_reorders: Vec<(String, Vec<RolePositionUpdate>)>,
    pub deleted_roles: Vec<(String, String)>,
    pub deleted_webhooks: Vec<String>,
    pub rules_channel_updates: Vec<(String, String)>,
    pub bans: Vec<RecordedBan>,
    pub unbans: Vec<RecordedUnban>,
    pub kicks: Vec<RecordedKick>,
    pub timeouts: Vec<RecordedTimeout>,
    pub role_adds: Vec<RecordedRoleChange>,
    pub role_removes: Vec<RecordedRoleChange>,
    pub nicknames: Vec<RecordedNickname>,
    pub voice_states: HashMap<(String, String), String>,
    pub channel_edits: Vec<RecordedChannelEdit>,
    pub member_moves: Vec<RecordedMemberMove>,
}

impl FakeClientState {
    pub fn alloc_id(&mut self) -> String {
        self.next_id_seq += 1;
        format!("{}", 1_000_000_000_000_000_000u64 + self.next_id_seq)
    }
}

#[derive(Debug, Default)]
pub struct FakeClient {
    pub state: Mutex<FakeClientState>,
}

impl FakeClient {
    pub fn new(bot_user_id: impl Into<String>) -> Self {
        let state = FakeClientState {
            bot_user_id: bot_user_id.into(),
            ..Default::default()
        };
        Self {
            state: Mutex::new(state),
        }
    }

    pub fn responses(&self) -> Vec<RecordedResponse> {
        self.state.lock().unwrap().responses.clone()
    }

    pub fn edits(&self) -> Vec<RecordedEdit> {
        self.state.lock().unwrap().edits.clone()
    }

    pub fn complex_edits(&self) -> Vec<RecordedComplexEdit> {
        self.state.lock().unwrap().complex_edits.clone()
    }

    pub fn followups(&self) -> Vec<RecordedFollowup> {
        self.state.lock().unwrap().followups.clone()
    }

    pub fn complex_followups(&self) -> Vec<RecordedComplexFollowup> {
        self.state.lock().unwrap().complex_followups.clone()
    }

    pub fn edited_messages(&self) -> Vec<RecordedEditedMessage> {
        self.state.lock().unwrap().edited_messages.clone()
    }

    pub fn created_threads(&self) -> Vec<RecordedThread> {
        self.state.lock().unwrap().created_threads.clone()
    }

    pub fn messages(&self) -> Vec<RecordedMessage> {
        self.state.lock().unwrap().messages.clone()
    }

    pub fn embeds(&self) -> Vec<RecordedEmbed> {
        self.state.lock().unwrap().embeds.clone()
    }

    pub fn user_dms(&self) -> Vec<RecordedUserDm> {
        self.state.lock().unwrap().user_dms.clone()
    }

    pub fn complex_messages(&self) -> Vec<RecordedComplexMessage> {
        self.state.lock().unwrap().complex_messages.clone()
    }

    pub fn attachment_messages(&self) -> Vec<RecordedAttachmentMessage> {
        self.state.lock().unwrap().attachment_messages.clone()
    }

    pub fn sent_attachments(&self) -> Vec<RecordedMultiAttachmentMessage> {
        self.state.lock().unwrap().sent_attachments.clone()
    }

    pub fn deleted_messages(&self) -> Vec<RecordedMessageDelete> {
        self.state.lock().unwrap().deleted_messages.clone()
    }

    pub fn bulk_deleted_messages(&self) -> Vec<RecordedBulkDelete> {
        self.state.lock().unwrap().bulk_deleted_messages.clone()
    }

    pub fn created_channels(&self) -> Vec<ChannelInfo> {
        self.state.lock().unwrap().created_channels.clone()
    }

    pub fn deleted_channels(&self) -> Vec<String> {
        self.state.lock().unwrap().deleted_channels.clone()
    }

    pub fn overwrite_sets(&self) -> Vec<RecordedOverwriteSet> {
        self.state.lock().unwrap().overwrite_sets.clone()
    }

    pub fn overwrite_deletes(&self) -> Vec<RecordedOverwriteDelete> {
        self.state.lock().unwrap().overwrite_deletes.clone()
    }

    pub fn deleted_webhooks(&self) -> Vec<String> {
        self.state.lock().unwrap().deleted_webhooks.clone()
    }

    pub fn bans(&self) -> Vec<RecordedBan> {
        self.state.lock().unwrap().bans.clone()
    }

    pub fn unbans(&self) -> Vec<RecordedUnban> {
        self.state.lock().unwrap().unbans.clone()
    }

    pub fn kicks(&self) -> Vec<RecordedKick> {
        self.state.lock().unwrap().kicks.clone()
    }

    pub fn timeouts(&self) -> Vec<RecordedTimeout> {
        self.state.lock().unwrap().timeouts.clone()
    }

    pub fn role_adds(&self) -> Vec<RecordedRoleChange> {
        self.state.lock().unwrap().role_adds.clone()
    }

    pub fn role_removes(&self) -> Vec<RecordedRoleChange> {
        self.state.lock().unwrap().role_removes.clone()
    }

    pub fn nicknames(&self) -> Vec<RecordedNickname> {
        self.state.lock().unwrap().nicknames.clone()
    }

    pub fn channel_edits(&self) -> Vec<RecordedChannelEdit> {
        self.state.lock().unwrap().channel_edits.clone()
    }

    pub fn member_moves(&self) -> Vec<RecordedMemberMove> {
        self.state.lock().unwrap().member_moves.clone()
    }
}

fn pop_send_result(state: &mut FakeClientState, channel_id: &str) -> Result<(), DiscordError> {
    if let Some(q) = state.send_errors.get_mut(channel_id) {
        if let Some(res) = q.pop_front() {
            return res;
        }
    }
    Ok(())
}

#[async_trait]
impl DiscordClient for FakeClient {
    fn bot_user_id(&self) -> String {
        self.state.lock().unwrap().bot_user_id.clone()
    }

    fn guild_name(&self, guild_id: &str) -> String {
        self.state
            .lock()
            .unwrap()
            .guild_names
            .get(guild_id)
            .cloned()
            .unwrap_or_default()
    }

    fn channel_name(&self, channel_id: &str) -> String {
        self.state
            .lock()
            .unwrap()
            .channel_names
            .get(channel_id)
            .cloned()
            .unwrap_or_default()
    }

    fn role_name(&self, guild_id: &str, role_id: &str) -> String {
        self.state
            .lock()
            .unwrap()
            .role_names
            .get(&(guild_id.to_string(), role_id.to_string()))
            .cloned()
            .unwrap_or_default()
    }

    fn cached_guild_ids(&self) -> Vec<String> {
        let st = self.state.lock().unwrap();
        let mut ids: BTreeSet<String> = st.guild_names.keys().cloned().collect();
        ids.extend(st.channels.keys().cloned());
        ids.extend(st.guild_roles.keys().cloned());
        ids.into_iter().collect()
    }

    fn user_created_at(&self, user_id: &str) -> Option<DateTime<Utc>> {
        let st = self.state.lock().unwrap();
        if let Some(dt) = st.user_created_at.get(user_id) {
            return Some(*dt);
        }
        snowflake_created_at(user_id)
    }

    async fn interaction_respond(
        &self,
        interaction: &Interaction,
        resp: InteractionResponse,
    ) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        if let Some(err) = &st.respond_error {
            return Err(err.clone());
        }
        st.responses.push(RecordedResponse {
            interaction: interaction.clone(),
            resp,
        });
        Ok(())
    }

    async fn interaction_response_edit(
        &self,
        interaction: &Interaction,
        content: &str,
    ) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        st.edits.push(RecordedEdit {
            interaction: interaction.clone(),
            content: content.to_string(),
        });
        Ok(())
    }

    async fn interaction_response_edit_complex(
        &self,
        interaction: &Interaction,
        data: InteractionResponseData,
    ) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        st.complex_edits.push(RecordedComplexEdit {
            interaction: interaction.clone(),
            data,
        });
        Ok(())
    }

    async fn followup_message_create(
        &self,
        interaction: &Interaction,
        ephemeral: bool,
        content: &str,
    ) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        st.followups.push(RecordedFollowup {
            interaction: interaction.clone(),
            ephemeral,
            content: content.to_string(),
        });
        Ok(())
    }

    async fn followup_message_create_complex(
        &self,
        interaction: &Interaction,
        data: InteractionResponseData,
    ) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        st.complex_followups.push(RecordedComplexFollowup {
            interaction: interaction.clone(),
            data,
        });
        Ok(())
    }

    async fn channel_message_send_returning_id(
        &self,
        channel_id: &str,
        data: MessageSend,
    ) -> Result<String, DiscordError> {
        let mut st = self.state.lock().unwrap();
        pop_send_result(&mut st, channel_id)?;
        let id = st.alloc_id();
        st.complex_messages.push(RecordedComplexMessage {
            channel_id: channel_id.to_string(),
            data,
        });
        Ok(id)
    }

    async fn channel_message_edit(
        &self,
        channel_id: &str,
        message_id: &str,
        data: MessageSend,
    ) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        st.edited_messages.push(RecordedEditedMessage {
            channel_id: channel_id.to_string(),
            message_id: message_id.to_string(),
            data,
        });
        Ok(())
    }

    async fn thread_create_from_message(
        &self,
        channel_id: &str,
        message_id: &str,
        name: &str,
    ) -> Result<String, DiscordError> {
        let mut st = self.state.lock().unwrap();
        let thread_id = st.alloc_id();
        st.created_threads.push(RecordedThread {
            channel_id: channel_id.to_string(),
            message_id: message_id.to_string(),
            name: name.to_string(),
            thread_id: thread_id.clone(),
        });
        Ok(thread_id)
    }

    async fn user_avatar_url(&self, user_id: &str) -> Result<String, DiscordError> {
        let st = self.state.lock().unwrap();
        if let Some(url) = st.user_avatars.get(user_id) {
            return Ok(url.clone());
        }
        Ok(format!(
            "https://cdn.discordapp.com/embed/avatars/0.png?u={user_id}"
        ))
    }

    async fn channel_message_send(
        &self,
        channel_id: &str,
        content: &str,
    ) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        pop_send_result(&mut st, channel_id)?;
        st.messages.push(RecordedMessage {
            channel_id: channel_id.to_string(),
            content: content.to_string(),
        });
        Ok(())
    }

    async fn channel_message_send_embed(
        &self,
        channel_id: &str,
        embed: Embed,
    ) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        pop_send_result(&mut st, channel_id)?;
        st.embeds.push(RecordedEmbed {
            channel_id: channel_id.to_string(),
            embed,
        });
        Ok(())
    }

    async fn channel_message_send_complex(
        &self,
        channel_id: &str,
        data: MessageSend,
    ) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        pop_send_result(&mut st, channel_id)?;
        st.complex_messages.push(RecordedComplexMessage {
            channel_id: channel_id.to_string(),
            data,
        });
        Ok(())
    }

    async fn guild_ban_create_with_reason(
        &self,
        guild_id: &str,
        user_id: &str,
        reason: &str,
        delete_message_days: u8,
    ) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        if let Some(err) = &st.ban_error {
            return Err(err.clone());
        }
        st.bans.push(RecordedBan {
            guild_id: guild_id.to_string(),
            user_id: user_id.to_string(),
            reason: reason.to_string(),
            delete_message_days,
        });
        Ok(())
    }

    async fn guild_ban_delete(&self, guild_id: &str, user_id: &str) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        st.unbans.push(RecordedUnban {
            guild_id: guild_id.to_string(),
            user_id: user_id.to_string(),
        });
        let key = (guild_id.to_string(), user_id.to_string());
        if let Some(q) = st.unban_results.get_mut(&key) {
            if let Some(res) = q.pop_front() {
                return res;
            }
        }
        if let Some(err) = &st.default_unban_error {
            return Err(err.clone());
        }
        Ok(())
    }

    async fn guild_member_delete_with_reason(
        &self,
        guild_id: &str,
        user_id: &str,
        reason: &str,
    ) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        if let Some(err) = &st.kick_error {
            return Err(err.clone());
        }
        st.kicks.push(RecordedKick {
            guild_id: guild_id.to_string(),
            user_id: user_id.to_string(),
            reason: reason.to_string(),
        });
        Ok(())
    }

    async fn guild_member_timeout(
        &self,
        guild_id: &str,
        user_id: &str,
        until: Option<DateTime<Utc>>,
    ) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        if let Some(err) = &st.timeout_error {
            return Err(err.clone());
        }
        st.timeouts.push(RecordedTimeout {
            guild_id: guild_id.to_string(),
            user_id: user_id.to_string(),
            until,
        });
        Ok(())
    }

    async fn guild_member_role_add(
        &self,
        guild_id: &str,
        user_id: &str,
        role_id: &str,
    ) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        if let Some(err) = &st.role_add_error {
            return Err(err.clone());
        }
        st.member_roles
            .entry((guild_id.to_string(), user_id.to_string()))
            .or_default()
            .insert(role_id.to_string());
        st.role_adds.push(RecordedRoleChange {
            guild_id: guild_id.to_string(),
            user_id: user_id.to_string(),
            role_id: role_id.to_string(),
        });
        Ok(())
    }

    async fn guild_member_role_remove(
        &self,
        guild_id: &str,
        user_id: &str,
        role_id: &str,
    ) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        if let Some(err) = &st.role_remove_error {
            return Err(err.clone());
        }
        if let Some(roles) = st
            .member_roles
            .get_mut(&(guild_id.to_string(), user_id.to_string()))
        {
            roles.remove(role_id);
        }
        st.role_removes.push(RecordedRoleChange {
            guild_id: guild_id.to_string(),
            user_id: user_id.to_string(),
            role_id: role_id.to_string(),
        });
        Ok(())
    }

    async fn member_has_role(
        &self,
        guild_id: &str,
        user_id: &str,
        role_id: &str,
    ) -> Result<bool, DiscordError> {
        let st = self.state.lock().unwrap();
        if let Some(err) = &st.member_has_role_error {
            return Err(err.clone());
        }
        Ok(st
            .member_roles
            .get(&(guild_id.to_string(), user_id.to_string()))
            .is_some_and(|roles| roles.contains(role_id)))
    }

    async fn guild_member_nickname(
        &self,
        guild_id: &str,
        user_id: &str,
        nickname: &str,
    ) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        if let Some(err) = &st.nickname_error {
            return Err(err.clone());
        }
        st.nicknames.push(RecordedNickname {
            guild_id: guild_id.to_string(),
            user_id: user_id.to_string(),
            nickname: nickname.to_string(),
        });
        Ok(())
    }

    async fn guild_owner_id(&self, guild_id: &str) -> Result<String, DiscordError> {
        let st = self.state.lock().unwrap();
        Ok(st
            .guild_owners
            .get(guild_id)
            .cloned()
            .unwrap_or_else(|| "owner-1".to_string()))
    }

    async fn member_highest_role_position(
        &self,
        guild_id: &str,
        user_id: &str,
    ) -> Result<(i64, bool), DiscordError> {
        let st = self.state.lock().unwrap();
        match st
            .member_positions
            .get(&(guild_id.to_string(), user_id.to_string()))
        {
            Some(res) => res.clone(),
            None => Ok((10, false)),
        }
    }

    async fn guild_member_permissions(
        &self,
        guild_id: &str,
        user_id: &str,
    ) -> Result<u64, DiscordError> {
        let st = self.state.lock().unwrap();
        match st
            .member_permissions
            .get(&(guild_id.to_string(), user_id.to_string()))
        {
            Some(res) => res.clone(),
            None => Ok(Permissions::ALL),
        }
    }

    async fn role_info(&self, guild_id: &str, role_id: &str) -> Result<RoleInfo, DiscordError> {
        let st = self.state.lock().unwrap();
        if let Some(res) = st.roles.get(&(guild_id.to_string(), role_id.to_string())) {
            return res.clone();
        }
        if let Some(list) = st.guild_roles.get(guild_id) {
            if let Some(r) = list.iter().find(|r| r.id == role_id) {
                return Ok(RoleInfo {
                    id: r.id.clone(),
                    name: r.name.clone(),
                    position: r.position,
                    managed: r.managed,
                    permissions: r.permissions,
                });
            }
        }
        Ok(RoleInfo {
            id: role_id.to_string(),
            name: "role".to_string(),
            position: 1,
            managed: false,
            permissions: 0,
        })
    }

    async fn channel_guild_id(&self, channel_id: &str) -> Result<String, DiscordError> {
        let st = self.state.lock().unwrap();
        if let Some(res) = st.channel_guilds.get(channel_id) {
            return res.clone();
        }
        for (gid, chs) in &st.channels {
            if chs.iter().any(|c| c.id == channel_id) {
                return Ok(gid.clone());
            }
        }
        Ok("guild-1".to_string())
    }

    async fn user_channel_permissions(
        &self,
        user_id: &str,
        channel_id: &str,
    ) -> Result<u64, DiscordError> {
        let st = self.state.lock().unwrap();
        match st
            .user_channel_permissions
            .get(&(user_id.to_string(), channel_id.to_string()))
        {
            Some(res) => res.clone(),
            None => Ok(Permissions::ALL),
        }
    }

    async fn message_delete(&self, channel_id: &str, message_id: &str) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        if let Some(err) = &st.message_delete_error {
            return Err(err.clone());
        }
        st.deleted_messages.push(RecordedMessageDelete {
            channel_id: channel_id.to_string(),
            message_id: message_id.to_string(),
        });
        if let Some(msgs) = st.channel_messages.get_mut(channel_id) {
            msgs.retain(|m| m.id != message_id);
        }
        Ok(())
    }

    async fn messages_bulk_delete(
        &self,
        channel_id: &str,
        message_ids: &[String],
    ) -> Result<(), DiscordError> {
        if message_ids.is_empty() {
            return Ok(());
        }
        let mut st = self.state.lock().unwrap();
        if let Some(err) = &st.bulk_delete_error {
            return Err(err.clone());
        }
        st.bulk_deleted_messages.push(RecordedBulkDelete {
            channel_id: channel_id.to_string(),
            message_ids: message_ids.to_vec(),
        });
        let id_set: HashSet<&str> = message_ids.iter().map(String::as_str).collect();
        if let Some(msgs) = st.channel_messages.get_mut(channel_id) {
            msgs.retain(|m| !id_set.contains(m.id.as_str()));
        }
        Ok(())
    }

    async fn channel_messages_list(
        &self,
        channel_id: &str,
        limit: u16,
    ) -> Result<Vec<ChannelMessageInfo>, DiscordError> {
        let st = self.state.lock().unwrap();
        let max = usize::from(limit.clamp(1, 100));
        Ok(st
            .channel_messages
            .get(channel_id)
            .map(|list| list.iter().take(max).cloned().collect())
            .unwrap_or_default())
    }

    async fn channel_message_send_with_attachment(
        &self,
        channel_id: &str,
        data: MessageSend,
        filename: &str,
        bytes: Vec<u8>,
    ) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        pop_send_result(&mut st, channel_id)?;
        st.attachment_messages.push(RecordedAttachmentMessage {
            channel_id: channel_id.to_string(),
            data,
            filename: filename.to_string(),
            bytes,
        });
        Ok(())
    }

    async fn channel_message_send_with_attachments(
        &self,
        channel_id: &str,
        data: MessageSend,
        files: Vec<(String, Vec<u8>)>,
    ) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        pop_send_result(&mut st, channel_id)?;
        st.sent_attachments.push(RecordedMultiAttachmentMessage {
            channel_id: channel_id.to_string(),
            data,
            files,
        });
        Ok(())
    }

    async fn guild_channels_list(&self, guild_id: &str) -> Result<Vec<ChannelInfo>, DiscordError> {
        let st = self.state.lock().unwrap();
        Ok(st.channels.get(guild_id).cloned().unwrap_or_default())
    }

    async fn guild_channel_create(
        &self,
        guild_id: &str,
        spec: CreateChannelSpec,
    ) -> Result<ChannelInfo, DiscordError> {
        let mut st = self.state.lock().unwrap();
        if let Some(res) = st.channel_create_errors.pop_front() {
            res?;
        }
        if st.fail_channel_create_kinds.contains(&(spec.kind as u8)) {
            return Err(DiscordError::Api(format!(
                "channel kind {:?} unsupported in non-community guild",
                spec.kind
            )));
        }
        let id = st.alloc_id();
        let pos = spec.position.unwrap_or_else(|| {
            st.channels
                .get(guild_id)
                .map(|c| c.len() as i64)
                .unwrap_or(0)
        });
        let info = ChannelInfo {
            id: id.clone(),
            guild_id: guild_id.to_string(),
            name: spec.name.clone(),
            kind: spec.kind,
            parent_id: spec.parent_id.clone(),
            position: pos,
            topic: spec.topic.unwrap_or_default(),
            nsfw: spec.nsfw.unwrap_or(false),
            rate_limit_per_user: spec.rate_limit_per_user.unwrap_or(0),
            bitrate: spec.bitrate.unwrap_or(0),
            user_limit: spec.user_limit.unwrap_or(0),
            permission_overwrites: spec.permission_overwrites.clone(),
        };
        st.channel_names.insert(id.clone(), info.name.clone());
        st.channel_guilds
            .insert(id.clone(), Ok(guild_id.to_string()));
        st.channels
            .entry(guild_id.to_string())
            .or_default()
            .push(info.clone());
        st.created_channels.push(info.clone());
        Ok(info)
    }

    async fn guild_channel_delete(&self, channel_id: &str) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        if let Some(err) = st.channel_delete_error.clone() {
            return Err(err);
        }
        st.deleted_channels.push(channel_id.to_string());
        for chs in st.channels.values_mut() {
            chs.retain(|c| c.id != channel_id);
        }
        st.voice_states.retain(|_, cid| cid != channel_id);
        Ok(())
    }

    async fn guild_channel_edit_voice(
        &self,
        channel_id: &str,
        name: Option<&str>,
        user_limit: Option<u16>,
        bitrate: Option<u32>,
    ) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        st.channel_edits.push(RecordedChannelEdit {
            channel_id: channel_id.to_string(),
            name: name.map(ToString::to_string),
            user_limit,
            bitrate,
        });
        if let Some(n) = name {
            st.channel_names
                .insert(channel_id.to_string(), n.to_string());
        }
        for chs in st.channels.values_mut() {
            if let Some(ch) = chs.iter_mut().find(|c| c.id == channel_id) {
                if let Some(n) = name {
                    ch.name = n.to_string();
                }
                if let Some(ul) = user_limit {
                    ch.user_limit = ul;
                }
                if let Some(br) = bitrate {
                    ch.bitrate = br;
                }
                break;
            }
        }
        Ok(())
    }

    async fn guild_member_move_voice(
        &self,
        guild_id: &str,
        user_id: &str,
        channel_id: Option<&str>,
    ) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        st.member_moves.push(RecordedMemberMove {
            guild_id: guild_id.to_string(),
            user_id: user_id.to_string(),
            channel_id: channel_id.map(ToString::to_string),
        });
        let key = (guild_id.to_string(), user_id.to_string());
        match channel_id {
            Some(cid) => {
                st.voice_states.insert(key, cid.to_string());
            }
            None => {
                st.voice_states.remove(&key);
            }
        }
        Ok(())
    }

    async fn voice_channel_members(
        &self,
        guild_id: &str,
        channel_id: &str,
    ) -> Result<Vec<String>, DiscordError> {
        let st = self.state.lock().unwrap();
        let mut members: Vec<String> = st
            .voice_states
            .iter()
            .filter(|((gid, _), cid)| gid == guild_id && cid.as_str() == channel_id)
            .map(|((_, uid), _)| uid.clone())
            .collect();
        members.sort();
        Ok(members)
    }

    async fn member_voice_channel_id(
        &self,
        guild_id: &str,
        user_id: &str,
    ) -> Result<Option<String>, DiscordError> {
        let st = self.state.lock().unwrap();
        Ok(st
            .voice_states
            .get(&(guild_id.to_string(), user_id.to_string()))
            .cloned())
    }

    async fn channel_permission_overwrite_set(
        &self,
        channel_id: &str,
        overwrite: PermissionOverwriteData,
    ) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        if let Some(res) = st.overwrite_errors.pop_front() {
            res?;
        }
        st.overwrite_sets.push(RecordedOverwriteSet {
            channel_id: channel_id.to_string(),
            overwrite: overwrite.clone(),
        });
        for chs in st.channels.values_mut() {
            if let Some(ch) = chs.iter_mut().find(|c| c.id == channel_id) {
                if let Some(existing) = ch
                    .permission_overwrites
                    .iter_mut()
                    .find(|ow| ow.id == overwrite.id && ow.kind == overwrite.kind)
                {
                    *existing = overwrite;
                } else {
                    ch.permission_overwrites.push(overwrite);
                }
                break;
            }
        }
        Ok(())
    }

    async fn channel_permission_overwrite_delete(
        &self,
        channel_id: &str,
        target_id: &str,
        kind: u8,
    ) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        if let Some(res) = st.overwrite_errors.pop_front() {
            res?;
        }
        st.overwrite_deletes.push(RecordedOverwriteDelete {
            channel_id: channel_id.to_string(),
            target_id: target_id.to_string(),
            kind,
        });
        for chs in st.channels.values_mut() {
            if let Some(ch) = chs.iter_mut().find(|c| c.id == channel_id) {
                ch.permission_overwrites
                    .retain(|ow| !(ow.id == target_id && ow.kind == kind));
                break;
            }
        }
        Ok(())
    }

    async fn guild_roles_list(
        &self,
        guild_id: &str,
    ) -> Result<Vec<GuildRoleDetails>, DiscordError> {
        let st = self.state.lock().unwrap();
        Ok(st.guild_roles.get(guild_id).cloned().unwrap_or_default())
    }

    async fn guild_role_create(
        &self,
        guild_id: &str,
        spec: GuildRoleSpec,
    ) -> Result<GuildRoleDetails, DiscordError> {
        let mut st = self.state.lock().unwrap();
        if let Some(res) = st.role_create_errors.pop_front() {
            res?;
        }
        let id = st.alloc_id();
        let pos = st
            .guild_roles
            .get(guild_id)
            .map(|r| r.len() as i64)
            .unwrap_or(1);
        let details = GuildRoleDetails {
            id: id.clone(),
            name: spec.name.clone(),
            color: spec.color,
            hoist: spec.hoist,
            mentionable: spec.mentionable,
            permissions: spec.permissions,
            position: pos,
            managed: false,
        };
        st.role_names
            .insert((guild_id.to_string(), id.clone()), details.name.clone());
        st.roles.insert(
            (guild_id.to_string(), id),
            Ok(RoleInfo {
                id: details.id.clone(),
                name: details.name.clone(),
                position: details.position,
                managed: details.managed,
                permissions: details.permissions,
            }),
        );
        st.guild_roles
            .entry(guild_id.to_string())
            .or_default()
            .push(details.clone());
        st.created_roles
            .push((guild_id.to_string(), details.clone()));
        Ok(details)
    }

    async fn guild_role_edit(
        &self,
        guild_id: &str,
        role_id: &str,
        spec: GuildRoleSpec,
    ) -> Result<GuildRoleDetails, DiscordError> {
        let mut st = self.state.lock().unwrap();
        let mut found = None;
        if let Some(list) = st.guild_roles.get_mut(guild_id) {
            if let Some(r) = list.iter_mut().find(|r| r.id == role_id) {
                r.name = spec.name.clone();
                r.color = spec.color;
                r.hoist = spec.hoist;
                r.mentionable = spec.mentionable;
                r.permissions = spec.permissions;
                found = Some(r.clone());
            }
        }
        let details = found.unwrap_or(GuildRoleDetails {
            id: role_id.to_string(),
            name: spec.name,
            color: spec.color,
            hoist: spec.hoist,
            mentionable: spec.mentionable,
            permissions: spec.permissions,
            position: 1,
            managed: false,
        });
        st.role_names.insert(
            (guild_id.to_string(), role_id.to_string()),
            details.name.clone(),
        );
        st.edited_roles
            .push((guild_id.to_string(), details.clone()));
        Ok(details)
    }

    async fn guild_roles_reorder(
        &self,
        guild_id: &str,
        positions: &[RolePositionUpdate],
    ) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        st.role_reorders
            .push((guild_id.to_string(), positions.to_vec()));
        if let Some(list) = st.guild_roles.get_mut(guild_id) {
            for upd in positions {
                if let Some(r) = list.iter_mut().find(|r| r.id == upd.role_id) {
                    r.position = upd.position;
                }
            }
        }
        Ok(())
    }

    async fn guild_role_delete(&self, guild_id: &str, role_id: &str) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        st.deleted_roles
            .push((guild_id.to_string(), role_id.to_string()));
        if let Some(list) = st.guild_roles.get_mut(guild_id) {
            list.retain(|r| r.id != role_id);
        }
        st.roles
            .remove(&(guild_id.to_string(), role_id.to_string()));
        Ok(())
    }

    async fn guild_member_roles_list(
        &self,
        guild_id: &str,
        user_id: &str,
    ) -> Result<Vec<String>, DiscordError> {
        let st = self.state.lock().unwrap();
        Ok(st
            .member_roles
            .get(&(guild_id.to_string(), user_id.to_string()))
            .map(|s| s.iter().cloned().collect())
            .unwrap_or_default())
    }

    async fn guild_member_profile(
        &self,
        guild_id: &str,
        user_id: &str,
    ) -> Result<GuildMemberProfile, DiscordError> {
        let st = self.state.lock().unwrap();
        match st
            .member_profiles
            .get(&(guild_id.to_string(), user_id.to_string()))
        {
            Some(res) => res.clone(),
            None => Err(DiscordError::NotFound {
                code: 10007,
                message: "Unknown Member".to_string(),
            }),
        }
    }

    async fn channel_webhooks_list(
        &self,
        channel_id: &str,
    ) -> Result<Vec<WebhookInfo>, DiscordError> {
        let st = self.state.lock().unwrap();
        Ok(st.webhooks.get(channel_id).cloned().unwrap_or_default())
    }

    async fn webhook_delete(&self, webhook_id: &str) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        st.deleted_webhooks.push(webhook_id.to_string());
        for list in st.webhooks.values_mut() {
            list.retain(|w| w.id != webhook_id);
        }
        Ok(())
    }

    async fn set_guild_rules_channel(
        &self,
        guild_id: &str,
        channel_id: &str,
    ) -> Result<(), DiscordError> {
        self.state
            .lock()
            .unwrap()
            .rules_channel_updates
            .push((guild_id.to_string(), channel_id.to_string()));
        Ok(())
    }

    async fn guild_rules_channel_id(
        &self,
        guild_id: &str,
    ) -> Result<Option<String>, DiscordError> {
        let st = self.state.lock().unwrap();
        if let Some(err) = &st.guild_rules_channel_error {
            return Err(err.clone());
        }
        Ok(st.guild_rules_channels.get(guild_id).cloned().flatten())
    }

    async fn guild_audit_logs_list(
        &self,
        guild_id: &str,
        action_type: Option<u8>,
        limit: u8,
    ) -> Result<Vec<AuditLogEntryInfo>, DiscordError> {
        let st = self.state.lock().unwrap();
        let max = usize::from(limit.clamp(1, 100));
        Ok(st
            .audit_logs
            .get(guild_id)
            .map(|entries| {
                entries
                    .iter()
                    .filter(|e| action_type.is_none_or(|a| e.action_type == a))
                    .take(max)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default())
    }

    async fn fetch_discord_template(
        &self,
        code: &str,
    ) -> Result<DiscordTemplateData, DiscordError> {
        let st = self.state.lock().unwrap();
        st.discord_templates
            .get(code)
            .cloned()
            .unwrap_or_else(|| Err(DiscordError::Api(format!("Template not found: {code}"))))
    }

    async fn bot_owner_id(&self) -> Result<Option<String>, DiscordError> {
        let st = self.state.lock().unwrap();
        if let Some(err) = &st.bot_owner_id_error {
            return Err(err.clone());
        }
        Ok(st.bot_owner_id.clone())
    }

    async fn user_dm_send_embed(&self, user_id: &str, embed: Embed) -> Result<(), DiscordError> {
        let mut st = self.state.lock().unwrap();
        if let Some(err) = &st.fail_user_dm {
            return Err(err.clone());
        }
        st.user_dms.push(RecordedUserDm {
            user_id: user_id.to_string(),
            embed,
        });
        Ok(())
    }
}
