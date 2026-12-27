use std::collections::hash_map::RandomState;
use std::collections::HashMap;
use std::hash::BuildHasher;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::{DateTime, Utc};

use crate::store::{ConfirmationRepo, GuildRepo, PendingConfirmation};

use super::client::DiscordClient;
use super::embed::{
    append_footer_note, apply_guild_theme, sanitize_embed_bounds, DEFAULT_EMBED_COLOR,
};
use super::permissions::{check_invoker_admin_or_owner, invoker_id};
use super::router::{reply_ephemeral, BoxFuture, Router};
use super::types::{
    ActionRow, ButtonStyle, Component, Embed, Interaction, InteractionResponse,
    InteractionResponseData, InteractionResponseType, EPHEMERAL_FLAG,
};

pub const CONFIRMATION_TTL_SECS: i64 = 120;
pub const CONFIRM_PREFIX: &str = "confirm_act:";
pub const CANCEL_PREFIX: &str = "cancel_act:";

pub type ConfirmationClock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;
pub type ConfirmationActionHandler = Arc<
    dyn Fn(Arc<dyn DiscordClient>, Interaction, PendingConfirmation) -> BoxFuture<'static, ()>
        + Send
        + Sync,
>;

pub struct ConfirmationService {
    repo: Arc<ConfirmationRepo>,
    guilds: Option<Arc<GuildRepo>>,
    clock: ConfirmationClock,
    ttl_secs: i64,
    default_embed_color: u32,
    boot_nonce: u64,
    seq: AtomicU64,
    handlers: RwLock<HashMap<String, ConfirmationActionHandler>>,
}

fn generate_boot_nonce() -> u64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let h1 = RandomState::new().hash_one((std::process::id(), nanos));
    let h2 = RandomState::new().hash_one(h1);
    h1 ^ h2
}

impl ConfirmationService {
    pub fn new(repo: Arc<ConfirmationRepo>) -> Self {
        Self::with_clock(repo, Arc::new(Utc::now))
    }

    pub fn with_ttl(repo: Arc<ConfirmationRepo>, ttl: Duration) -> Self {
        Self::with_config(repo, Arc::new(Utc::now), ttl, DEFAULT_EMBED_COLOR)
    }

    pub fn with_clock(repo: Arc<ConfirmationRepo>, clock: ConfirmationClock) -> Self {
        Self::with_config(
            repo,
            clock,
            Duration::from_secs(CONFIRMATION_TTL_SECS as u64),
            DEFAULT_EMBED_COLOR,
        )
    }

    pub fn with_config(
        repo: Arc<ConfirmationRepo>,
        clock: ConfirmationClock,
        ttl: Duration,
        default_embed_color: u32,
    ) -> Self {
        let ttl_secs = i64::try_from(ttl.as_secs())
            .unwrap_or(CONFIRMATION_TTL_SECS)
            .max(1);
        Self {
            repo,
            guilds: None,
            clock,
            ttl_secs,
            default_embed_color,
            boot_nonce: generate_boot_nonce(),
            seq: AtomicU64::new(1),
            handlers: RwLock::new(HashMap::new()),
        }
    }

    pub fn with_guilds(mut self, guilds: Arc<GuildRepo>) -> Self {
        self.guilds = Some(guilds);
        self
    }

    pub fn register_action<F>(&self, action_kind: &str, handler: F)
    where
        F: Fn(Arc<dyn DiscordClient>, Interaction, PendingConfirmation) -> BoxFuture<'static, ()>
            + Send
            + Sync
            + 'static,
    {
        if action_kind.is_empty() {
            return;
        }
        let mut guard = self.handlers.write().unwrap_or_else(|e| e.into_inner());
        guard.insert(action_kind.to_string(), Arc::new(handler));
    }

    pub fn register(self: &Arc<Self>, router: &Router) {
        let svc_confirm = Arc::clone(self);
        router.register_component(CONFIRM_PREFIX, move |client, interaction| {
            let svc = Arc::clone(&svc_confirm);
            Box::pin(async move {
                svc.handle_confirm_interaction(client, interaction).await;
            })
        });

        let svc_cancel = Arc::clone(self);
        router.register_component(CANCEL_PREFIX, move |client, interaction| {
            let svc = Arc::clone(&svc_cancel);
            Box::pin(async move {
                svc.handle_cancel_interaction(client, interaction).await;
            })
        });
    }

    pub async fn create_prompt(
        &self,
        guild_id: &str,
        user_id: &str,
        action_kind: &str,
        payload_json: &str,
        title: &str,
        description: &str,
    ) -> Result<(String, InteractionResponse), String> {
        let now_ms = (self.clock)().timestamp_millis();
        let seq = self.seq.fetch_add(1, Ordering::Relaxed);
        let token_id = format!(
            "{:x}-{:08x}-{:x}",
            now_ms.max(0),
            (self.boot_nonce & 0xFFFF_FFFF) as u32,
            seq
        );
        let expires_at_ms = now_ms + self.ttl_secs * 1000;

        let item = PendingConfirmation {
            token_id: token_id.clone(),
            guild_id: guild_id.to_string(),
            user_id: user_id.to_string(),
            action_kind: action_kind.to_string(),
            payload_json: payload_json.to_string(),
            expires_at_ms,
            consumed: false,
            created_at_ms: now_ms,
        };

        self.repo
            .create(item)
            .await
            .map_err(|e| format!("Failed to create confirmation token: {e}"))?;
        let _ = self.repo.purge_expired(now_ms).await;

        let mut embed = Embed {
            title: title.to_string(),
            description: description.to_string(),
            ..Default::default()
        };
        if let Some(guilds) = &self.guilds {
            if let Ok(settings) = guilds.get(guild_id).await {
                apply_guild_theme(
                    &mut embed,
                    &settings.embed_color,
                    &settings.embed_footer,
                    self.default_embed_color,
                );
            } else {
                embed.color = Some(self.default_embed_color);
            }
        } else {
            embed.color = Some(self.default_embed_color);
        }
        append_footer_note(
            &mut embed,
            &format!(
                "Confirmation expires in {} seconds. Only the invoking administrator can confirm.",
                self.ttl_secs
            ),
        );
        sanitize_embed_bounds(&mut embed);

        let resp = InteractionResponse {
            kind: InteractionResponseType::ChannelMessageWithSource,
            data: Some(InteractionResponseData {
                embeds: vec![embed],
                components: vec![ActionRow {
                    components: vec![
                        Component::Button {
                            custom_id: format!("{CONFIRM_PREFIX}{token_id}"),
                            label: "Confirm".to_string(),
                            style: ButtonStyle::Danger,
                            disabled: false,
                            url: None,
                        },
                        Component::Button {
                            custom_id: format!("{CANCEL_PREFIX}{token_id}"),
                            label: "Cancel".to_string(),
                            style: ButtonStyle::Secondary,
                            disabled: false,
                            url: None,
                        },
                    ],
                }],
                flags: EPHEMERAL_FLAG,
                ..Default::default()
            }),
        };

        Ok((token_id, resp))
    }

    pub async fn verify_and_consume(
        &self,
        client: &dyn DiscordClient,
        guild_id: &str,
        actor_id: &str,
        token_id: &str,
    ) -> Result<PendingConfirmation, String> {
        if token_id.is_empty() || guild_id.is_empty() || actor_id.is_empty() {
            return Err("Invalid confirmation request.".to_string());
        }

        check_invoker_admin_or_owner(client, guild_id, actor_id).await?;

        let now_ms = (self.clock)().timestamp_millis();
        let consumed = self
            .repo
            .consume(token_id, guild_id, actor_id, now_ms)
            .await
            .map_err(|e| {
                tracing::warn!(token_id, guild_id, error = %e, "failed to verify confirmation token");
                "Failed to verify confirmation token. Please try again later.".to_string()
            })?;

        consumed.ok_or_else(|| {
            "Confirmation expired, already used, or belongs to a different administrator."
                .to_string()
        })
    }

    pub async fn handle_confirm_interaction(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        let Some(comp) = interaction.message_component_data() else {
            return;
        };
        let Some(token_id) = comp.custom_id.strip_prefix(CONFIRM_PREFIX) else {
            return;
        };
        let actor_id = invoker_id(&interaction);
        let conf = match self
            .verify_and_consume(client.as_ref(), &interaction.guild_id, &actor_id, token_id)
            .await
        {
            Ok(c) => c,
            Err(msg) => {
                reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                return;
            }
        };

        let handler = {
            self.handlers
                .read()
                .unwrap_or_else(|e| e.into_inner())
                .get(&conf.action_kind)
                .cloned()
        };
        let Some(handler) = handler else {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "Confirmed, but no action handler is registered.",
            )
            .await;
            return;
        };

        handler(client, interaction, conf).await;
    }

    pub async fn handle_cancel_interaction(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        let Some(comp) = interaction.message_component_data() else {
            return;
        };
        let Some(token_id) = comp.custom_id.strip_prefix(CANCEL_PREFIX) else {
            return;
        };
        let actor_id = invoker_id(&interaction);
        if let Err(msg) = self
            .verify_and_consume(client.as_ref(), &interaction.guild_id, &actor_id, token_id)
            .await
        {
            reply_ephemeral(client.as_ref(), &interaction, &msg).await;
            return;
        }

        let mut embed = Embed {
            title: "Action Cancelled".to_string(),
            description: "⚪ Action cancelled. No changes were made.".to_string(),
            ..Default::default()
        };
        if let Some(guilds) = &self.guilds {
            if let Ok(settings) = guilds.get(&interaction.guild_id).await {
                apply_guild_theme(
                    &mut embed,
                    &settings.embed_color,
                    &settings.embed_footer,
                    self.default_embed_color,
                );
            } else {
                embed.color = Some(self.default_embed_color);
            }
        } else {
            embed.color = Some(self.default_embed_color);
        }
        sanitize_embed_bounds(&mut embed);

        let resp = InteractionResponse {
            kind: InteractionResponseType::UpdateMessage,
            data: Some(InteractionResponseData {
                content: String::new(),
                embeds: vec![embed],
                components: Vec::new(),
                flags: EPHEMERAL_FLAG,
                ..Default::default()
            }),
        };
        let _ = client.interaction_respond(&interaction, resp).await;
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicI64, Ordering as AtomicOrdering};

    use async_trait::async_trait;
    use chrono::TimeZone;

    use super::*;
    use crate::bot::client::DiscordError;
    use crate::bot::types::{
        AuditLogEntryInfo, ChannelInfo, ChannelMessageInfo, CreateChannelSpec, GuildRoleDetails,
        GuildRoleSpec, MessageSend, PermissionOverwriteData, Permissions, RoleInfo,
        RolePositionUpdate, WebhookInfo,
    };
    use crate::store::SqliteDb;

    struct StubClient;

    #[async_trait]
    impl DiscordClient for StubClient {
        fn bot_user_id(&self) -> String {
            "bot-1".to_string()
        }
        fn guild_name(&self, _: &str) -> String {
            String::new()
        }
        fn channel_name(&self, _: &str) -> String {
            String::new()
        }
        fn role_name(&self, _: &str, _: &str) -> String {
            String::new()
        }
        async fn interaction_respond(
            &self,
            _: &Interaction,
            _: InteractionResponse,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn interaction_response_edit(
            &self,
            _: &Interaction,
            _: &str,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn followup_message_create(
            &self,
            _: &Interaction,
            _: bool,
            _: &str,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn channel_message_send(&self, _: &str, _: &str) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn channel_message_send_embed(&self, _: &str, _: Embed) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn channel_message_send_complex(
            &self,
            _: &str,
            _: MessageSend,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_ban_create_with_reason(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: u8,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_ban_delete(&self, _: &str, _: &str) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_member_delete_with_reason(
            &self,
            _: &str,
            _: &str,
            _: &str,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_member_timeout(
            &self,
            _: &str,
            _: &str,
            _: Option<DateTime<Utc>>,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_member_role_add(
            &self,
            _: &str,
            _: &str,
            _: &str,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_member_role_remove(
            &self,
            _: &str,
            _: &str,
            _: &str,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn member_has_role(&self, _: &str, _: &str, _: &str) -> Result<bool, DiscordError> {
            Ok(false)
        }
        async fn guild_member_nickname(
            &self,
            _: &str,
            _: &str,
            _: &str,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_owner_id(&self, _: &str) -> Result<String, DiscordError> {
            Ok("owner-1".to_string())
        }
        async fn member_highest_role_position(
            &self,
            _: &str,
            _: &str,
        ) -> Result<(i64, bool), DiscordError> {
            Ok((1, false))
        }
        async fn guild_member_permissions(
            &self,
            _: &str,
            user_id: &str,
        ) -> Result<u64, DiscordError> {
            if user_id == "admin-1" || user_id == "admin-2" {
                Ok(Permissions::ADMINISTRATOR)
            } else {
                Ok(Permissions::SEND_MESSAGES)
            }
        }
        async fn role_info(&self, _: &str, _: &str) -> Result<RoleInfo, DiscordError> {
            Ok(RoleInfo::default())
        }
        async fn channel_guild_id(&self, _: &str) -> Result<String, DiscordError> {
            Ok("g1".to_string())
        }
        async fn user_channel_permissions(&self, _: &str, _: &str) -> Result<u64, DiscordError> {
            Ok(0)
        }
        async fn message_delete(&self, _: &str, _: &str) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn messages_bulk_delete(&self, _: &str, _: &[String]) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn channel_messages_list(
            &self,
            _: &str,
            _: u16,
        ) -> Result<Vec<ChannelMessageInfo>, DiscordError> {
            Ok(Vec::new())
        }
        async fn channel_message_send_with_attachment(
            &self,
            _: &str,
            _: MessageSend,
            _: &str,
            _: Vec<u8>,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_channels_list(&self, _: &str) -> Result<Vec<ChannelInfo>, DiscordError> {
            Ok(Vec::new())
        }
        async fn guild_channel_create(
            &self,
            _: &str,
            _: CreateChannelSpec,
        ) -> Result<ChannelInfo, DiscordError> {
            Ok(ChannelInfo::default())
        }
        async fn guild_channel_delete(&self, _: &str) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn channel_permission_overwrite_set(
            &self,
            _: &str,
            _: PermissionOverwriteData,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn channel_permission_overwrite_delete(
            &self,
            _: &str,
            _: &str,
            _: u8,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_roles_list(&self, _: &str) -> Result<Vec<GuildRoleDetails>, DiscordError> {
            Ok(Vec::new())
        }
        async fn guild_role_create(
            &self,
            _: &str,
            _: GuildRoleSpec,
        ) -> Result<GuildRoleDetails, DiscordError> {
            Ok(GuildRoleDetails::default())
        }
        async fn guild_role_edit(
            &self,
            _: &str,
            _: &str,
            _: GuildRoleSpec,
        ) -> Result<GuildRoleDetails, DiscordError> {
            Ok(GuildRoleDetails::default())
        }
        async fn guild_roles_reorder(
            &self,
            _: &str,
            _: &[RolePositionUpdate],
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_role_delete(&self, _: &str, _: &str) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_member_roles_list(
            &self,
            _: &str,
            _: &str,
        ) -> Result<Vec<String>, DiscordError> {
            Ok(Vec::new())
        }
        async fn channel_webhooks_list(&self, _: &str) -> Result<Vec<WebhookInfo>, DiscordError> {
            Ok(Vec::new())
        }
        async fn webhook_delete(&self, _: &str) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_audit_logs_list(
            &self,
            _: &str,
            _: Option<u8>,
            _: u8,
        ) -> Result<Vec<AuditLogEntryInfo>, DiscordError> {
            Ok(Vec::new())
        }
    }

    #[tokio::test]
    async fn confirmation_ttl_wrong_user_non_admin_and_single_use() {
        let db = SqliteDb::open(":memory:").unwrap();
        db.migrate().unwrap();
        let repo = Arc::new(ConfirmationRepo::new(db));
        let clock_ms = Arc::new(AtomicI64::new(1_000_000));
        let clock_clone = Arc::clone(&clock_ms);
        let svc = ConfirmationService::with_clock(
            repo,
            Arc::new(move || {
                Utc.timestamp_millis_opt(clock_clone.load(AtomicOrdering::SeqCst))
                    .unwrap()
            }),
        );
        let client = StubClient;

        let (tok, resp) = svc
            .create_prompt("g1", "admin-1", "restore", "{}", "Confirm", "Details")
            .await
            .unwrap();
        assert_eq!(resp.kind, InteractionResponseType::ChannelMessageWithSource);

        // Non-admin rejected
        assert!(svc
            .verify_and_consume(&client, "g1", "normal-1", &tok)
            .await
            .is_err());

        // Wrong admin rejected
        assert!(svc
            .verify_and_consume(&client, "g1", "admin-2", &tok)
            .await
            .is_err());

        // Valid admin succeeds once
        let consumed = svc
            .verify_and_consume(&client, "g1", "admin-1", &tok)
            .await
            .unwrap();
        assert_eq!(consumed.token_id, tok);

        // Replay rejected
        assert!(svc
            .verify_and_consume(&client, "g1", "admin-1", &tok)
            .await
            .is_err());

        // TTL expiry rejected
        let (tok2, _) = svc
            .create_prompt("g1", "admin-1", "restore", "{}", "Confirm", "Details")
            .await
            .unwrap();
        clock_ms.fetch_add(CONFIRMATION_TTL_SECS * 1000, AtomicOrdering::SeqCst);
        assert!(svc
            .verify_and_consume(&client, "g1", "admin-1", &tok2)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn confirmation_tokens_include_boot_entropy_and_respect_custom_ttl() {
        let db = SqliteDb::open(":memory:").unwrap();
        db.migrate().unwrap();
        let repo = Arc::new(ConfirmationRepo::new(db));
        let fixed_clock: ConfirmationClock =
            Arc::new(|| Utc.timestamp_millis_opt(1_700_000_000_000).unwrap());

        let svc1 = ConfirmationService::with_config(
            repo.clone(),
            fixed_clock.clone(),
            Duration::from_secs(45),
            0x112233,
        );
        let svc2 =
            ConfirmationService::with_config(repo, fixed_clock, Duration::from_secs(45), 0x112233);

        let (tok1, resp1) = svc1
            .create_prompt("g1", "admin-1", "restore", "{}", "Confirm", "Details")
            .await
            .unwrap();
        let (tok2, _) = svc2
            .create_prompt("g1", "admin-1", "restore", "{}", "Confirm", "Details")
            .await
            .unwrap();

        assert_ne!(tok1, tok2);
        assert!(tok1.len() <= 32);
        assert!(format!("{CONFIRM_PREFIX}{tok1}").len() <= 100);
        let embed = &resp1.data.unwrap().embeds[0];
        assert_eq!(embed.color, Some(0x112233));
        assert!(embed.footer.as_ref().unwrap().text.contains("45 seconds"));
    }

    struct CaptureClient {
        responses: std::sync::Mutex<Vec<InteractionResponse>>,
    }

    impl CaptureClient {
        fn new() -> Self {
            Self {
                responses: std::sync::Mutex::new(Vec::new()),
            }
        }
    }

    #[async_trait]
    impl DiscordClient for CaptureClient {
        fn bot_user_id(&self) -> String {
            "bot-1".to_string()
        }
        fn guild_name(&self, _: &str) -> String {
            String::new()
        }
        fn channel_name(&self, _: &str) -> String {
            String::new()
        }
        fn role_name(&self, _: &str, _: &str) -> String {
            String::new()
        }
        async fn interaction_respond(
            &self,
            _: &Interaction,
            resp: InteractionResponse,
        ) -> Result<(), DiscordError> {
            self.responses.lock().unwrap().push(resp);
            Ok(())
        }
        async fn interaction_response_edit(
            &self,
            _: &Interaction,
            _: &str,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn followup_message_create(
            &self,
            _: &Interaction,
            _: bool,
            _: &str,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn channel_message_send(&self, _: &str, _: &str) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn channel_message_send_embed(&self, _: &str, _: Embed) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn channel_message_send_complex(
            &self,
            _: &str,
            _: MessageSend,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_ban_create_with_reason(
            &self,
            _: &str,
            _: &str,
            _: &str,
            _: u8,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_ban_delete(&self, _: &str, _: &str) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_member_delete_with_reason(
            &self,
            _: &str,
            _: &str,
            _: &str,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_member_timeout(
            &self,
            _: &str,
            _: &str,
            _: Option<DateTime<Utc>>,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_member_role_add(
            &self,
            _: &str,
            _: &str,
            _: &str,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_member_role_remove(
            &self,
            _: &str,
            _: &str,
            _: &str,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn member_has_role(&self, _: &str, _: &str, _: &str) -> Result<bool, DiscordError> {
            Ok(false)
        }
        async fn guild_member_nickname(
            &self,
            _: &str,
            _: &str,
            _: &str,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_owner_id(&self, _: &str) -> Result<String, DiscordError> {
            Ok("owner-1".to_string())
        }
        async fn member_highest_role_position(
            &self,
            _: &str,
            _: &str,
        ) -> Result<(i64, bool), DiscordError> {
            Ok((1, false))
        }
        async fn guild_member_permissions(
            &self,
            _: &str,
            user_id: &str,
        ) -> Result<u64, DiscordError> {
            if user_id == "admin-1" {
                Ok(Permissions::ADMINISTRATOR)
            } else {
                Ok(Permissions::SEND_MESSAGES)
            }
        }
        async fn role_info(&self, _: &str, _: &str) -> Result<RoleInfo, DiscordError> {
            Ok(RoleInfo::default())
        }
        async fn channel_guild_id(&self, _: &str) -> Result<String, DiscordError> {
            Ok("g1".to_string())
        }
        async fn user_channel_permissions(&self, _: &str, _: &str) -> Result<u64, DiscordError> {
            Ok(0)
        }
        async fn message_delete(&self, _: &str, _: &str) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn messages_bulk_delete(&self, _: &str, _: &[String]) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn channel_messages_list(
            &self,
            _: &str,
            _: u16,
        ) -> Result<Vec<ChannelMessageInfo>, DiscordError> {
            Ok(Vec::new())
        }
        async fn channel_message_send_with_attachment(
            &self,
            _: &str,
            _: MessageSend,
            _: &str,
            _: Vec<u8>,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_channels_list(&self, _: &str) -> Result<Vec<ChannelInfo>, DiscordError> {
            Ok(Vec::new())
        }
        async fn guild_channel_create(
            &self,
            _: &str,
            _: CreateChannelSpec,
        ) -> Result<ChannelInfo, DiscordError> {
            Ok(ChannelInfo::default())
        }
        async fn guild_channel_delete(&self, _: &str) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn channel_permission_overwrite_set(
            &self,
            _: &str,
            _: PermissionOverwriteData,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn channel_permission_overwrite_delete(
            &self,
            _: &str,
            _: &str,
            _: u8,
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_roles_list(&self, _: &str) -> Result<Vec<GuildRoleDetails>, DiscordError> {
            Ok(Vec::new())
        }
        async fn guild_role_create(
            &self,
            _: &str,
            _: GuildRoleSpec,
        ) -> Result<GuildRoleDetails, DiscordError> {
            Ok(GuildRoleDetails::default())
        }
        async fn guild_role_edit(
            &self,
            _: &str,
            _: &str,
            _: GuildRoleSpec,
        ) -> Result<GuildRoleDetails, DiscordError> {
            Ok(GuildRoleDetails::default())
        }
        async fn guild_roles_reorder(
            &self,
            _: &str,
            _: &[RolePositionUpdate],
        ) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_role_delete(&self, _: &str, _: &str) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_member_roles_list(
            &self,
            _: &str,
            _: &str,
        ) -> Result<Vec<String>, DiscordError> {
            Ok(Vec::new())
        }
        async fn channel_webhooks_list(&self, _: &str) -> Result<Vec<WebhookInfo>, DiscordError> {
            Ok(Vec::new())
        }
        async fn webhook_delete(&self, _: &str) -> Result<(), DiscordError> {
            Ok(())
        }
        async fn guild_audit_logs_list(
            &self,
            _: &str,
            _: Option<u8>,
            _: u8,
        ) -> Result<Vec<AuditLogEntryInfo>, DiscordError> {
            Ok(Vec::new())
        }
    }

    #[tokio::test]
    async fn confirmation_prompt_and_cancel_apply_guild_theme() {
        use crate::bot::types::{
            InteractionData, InteractionType, Member, MessageComponentData, User,
        };
        use crate::store::GuildRepo;

        let db = SqliteDb::open(":memory:").unwrap();
        db.migrate().unwrap();
        let guilds = Arc::new(GuildRepo::new(db.clone()));
        let mut settings = guilds.get("g1").await.unwrap();
        settings.embed_color = "#FF8800".to_string();
        settings.embed_footer = "Kekse Guard".to_string();
        guilds.upsert(settings).await.unwrap();

        let repo = Arc::new(ConfirmationRepo::new(db));
        let svc = ConfirmationService::new(repo).with_guilds(guilds);

        let (tok, resp) = svc
            .create_prompt(
                "g1",
                "admin-1",
                "restore",
                "{}",
                "Confirm Restore",
                "Details",
            )
            .await
            .unwrap();
        let embed = &resp.data.unwrap().embeds[0];
        assert_eq!(embed.color, Some(0xFF8800));
        let footer = embed.footer.as_ref().unwrap().text.as_str();
        assert!(footer.contains("Kekse Guard"));
        assert!(footer.contains("seconds"));

        let client = Arc::new(CaptureClient::new());
        let interaction = Interaction {
            id: "i1".to_string(),
            token: "t1".to_string(),
            kind: InteractionType::MessageComponent,
            guild_id: "g1".to_string(),
            channel_id: "c1".to_string(),
            member: Some(Member {
                user: Some(User {
                    id: "admin-1".to_string(),
                    username: "admin".to_string(),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            data: InteractionData::MessageComponent(MessageComponentData {
                custom_id: format!("{CANCEL_PREFIX}{tok}"),
                component_type: 2,
                values: Vec::new(),
            }),
            ..Default::default()
        };

        svc.handle_cancel_interaction(client.clone(), interaction)
            .await;

        let responses = client.responses.lock().unwrap();
        assert_eq!(responses.len(), 1);
        assert_eq!(responses[0].kind, InteractionResponseType::UpdateMessage);
        let data = responses[0].data.as_ref().unwrap();
        assert!(data.content.is_empty());
        assert!(data.components.is_empty());
        assert_eq!(data.flags, EPHEMERAL_FLAG);
        assert_eq!(data.embeds.len(), 1);
        assert_eq!(data.embeds[0].title, "Action Cancelled");
        assert!(data.embeds[0].description.contains("Action cancelled"));
        assert_eq!(data.embeds[0].color, Some(0xFF8800));
        assert_eq!(data.embeds[0].footer.as_ref().unwrap().text, "Kekse Guard");
    }
}
