#![allow(dead_code)]

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use kekse_bot::bot::client::{DiscordClient, DiscordError};
use kekse_bot::bot::types::{
    Embed, Interaction, InteractionResponse, MessageSend, Permissions, RoleInfo,
};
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
pub struct RecordedComplexMessage {
    pub channel_id: String,
    pub data: MessageSend,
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

#[derive(Debug, Default)]
pub struct FakeClientState {
    pub bot_user_id: String,
    pub guild_names: HashMap<String, String>,
    pub channel_names: HashMap<String, String>,
    pub role_names: HashMap<(String, String), String>,
    pub guild_owners: HashMap<String, String>,
    pub member_positions: HashMap<(String, String), Result<(i64, bool), DiscordError>>,
    pub member_permissions: HashMap<(String, String), Result<u64, DiscordError>>,
    pub roles: HashMap<(String, String), Result<RoleInfo, DiscordError>>,
    pub member_roles: HashMap<(String, String), HashSet<String>>,
    pub channel_guilds: HashMap<String, Result<String, DiscordError>>,
    pub user_channel_permissions: HashMap<(String, String), Result<u64, DiscordError>>,

    pub respond_error: Option<DiscordError>,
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

    pub responses: Vec<RecordedResponse>,
    pub edits: Vec<RecordedEdit>,
    pub followups: Vec<RecordedFollowup>,
    pub messages: Vec<RecordedMessage>,
    pub embeds: Vec<RecordedEmbed>,
    pub complex_messages: Vec<RecordedComplexMessage>,
    pub bans: Vec<RecordedBan>,
    pub unbans: Vec<RecordedUnban>,
    pub kicks: Vec<RecordedKick>,
    pub timeouts: Vec<RecordedTimeout>,
    pub role_adds: Vec<RecordedRoleChange>,
    pub role_removes: Vec<RecordedRoleChange>,
    pub nicknames: Vec<RecordedNickname>,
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

    pub fn followups(&self) -> Vec<RecordedFollowup> {
        self.state.lock().unwrap().followups.clone()
    }

    pub fn messages(&self) -> Vec<RecordedMessage> {
        self.state.lock().unwrap().messages.clone()
    }

    pub fn embeds(&self) -> Vec<RecordedEmbed> {
        self.state.lock().unwrap().embeds.clone()
    }

    pub fn complex_messages(&self) -> Vec<RecordedComplexMessage> {
        self.state.lock().unwrap().complex_messages.clone()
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
        match st.roles.get(&(guild_id.to_string(), role_id.to_string())) {
            Some(res) => res.clone(),
            None => Ok(RoleInfo {
                id: role_id.to_string(),
                name: "role".to_string(),
                position: 1,
                managed: false,
                permissions: 0,
            }),
        }
    }

    async fn channel_guild_id(&self, channel_id: &str) -> Result<String, DiscordError> {
        let st = self.state.lock().unwrap();
        match st.channel_guilds.get(channel_id) {
            Some(res) => res.clone(),
            None => Ok("guild-1".to_string()),
        }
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
}
