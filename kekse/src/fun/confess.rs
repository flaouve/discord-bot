use std::sync::Arc;

use tracing::error;

use crate::bot::client::DiscordClient;
use crate::bot::router::{has_permission, reply_ephemeral, Router};
use crate::bot::types::{
    ActionRow, ButtonStyle, ChannelType, CommandDef, CommandKind, CommandOptionDef,
    CommandOptionType, Component, Embed, EmbedField, EmbedFooter, Interaction,
    InteractionContextType, InteractionResponse, InteractionResponseData, InteractionResponseType,
    MessageSend, Permissions, TextInputStyle, EPHEMERAL_FLAG,
};
use crate::fun::helpers;
use crate::i18n::tr_de_loc;
use crate::store::fun_repo::{ConfessionRecord, ConfessionSettings};
use crate::store::FunRepo;

pub const CONFESS_MODAL_PREFIX: &str = "fun_confess_modal:";
pub const CONFESS_MOD_PREFIX: &str = "fun_confess_mod:";
pub const CONFESS_PUB_PREFIX: &str = "fun_confess_pub:";
pub const CONFESS_REPLY_MODAL_PREFIX: &str = "fun_confess_reply:";

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const CONFESS_EMBED_COLOR: u32 = 0x7B61FF;
const MAX_CONFESS_LEN: usize = 1000;
const CONFESS_COOLDOWN: Duration = Duration::from_secs(15);
const CONFESS_HOURLY_WINDOW: Duration = Duration::from_secs(3600);
const CONFESS_HOURLY_LIMIT: usize = 10;
const CONFESS_MAX_TRACKED_USERS: usize = 4096;

pub struct ConfessService {
    fun_repo: Arc<FunRepo>,
    default_embed_color: u32,
    rate_limiter: Arc<Mutex<HashMap<String, VecDeque<Instant>>>>,
}

impl ConfessService {
    pub fn new(fun_repo: Arc<FunRepo>, default_embed_color: u32) -> Self {
        Self {
            fun_repo,
            default_embed_color,
            rate_limiter: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn check_rate_limit(&self, user_id: &str, now: Instant) -> Result<(), Duration> {
        let mut guard = self.rate_limiter.lock().unwrap_or_else(|e| e.into_inner());
        if guard.len() > CONFESS_MAX_TRACKED_USERS {
            guard.retain(|_, q| {
                q.back()
                    .is_some_and(|t| now.saturating_duration_since(*t) < CONFESS_HOURLY_WINDOW)
            });
        }
        let q = guard.entry(user_id.to_string()).or_default();
        while q
            .front()
            .is_some_and(|t| now.saturating_duration_since(*t) >= CONFESS_HOURLY_WINDOW)
        {
            q.pop_front();
        }
        if let Some(last) = q.back() {
            let elapsed = now.saturating_duration_since(*last);
            if elapsed < CONFESS_COOLDOWN {
                return Err(CONFESS_COOLDOWN - elapsed);
            }
        }
        if q.len() >= CONFESS_HOURLY_LIMIT {
            let oldest = q.front().copied().unwrap_or(now);
            let elapsed = now.saturating_duration_since(oldest);
            return Err(CONFESS_HOURLY_WINDOW.saturating_sub(elapsed));
        }
        q.push_back(now);
        Ok(())
    }

    async fn handle_confess(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        if !is_guild_context(&interaction) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "Anonymous confessions can only be submitted inside a server.",
            )
            .await;
            return;
        }

        let resp = InteractionResponse {
            kind: InteractionResponseType::Modal,
            data: Some(InteractionResponseData {
                custom_id: format!("{CONFESS_MODAL_PREFIX}submit"),
                title: "Anonymous Confession".to_string(),
                components: vec![ActionRow {
                    components: vec![Component::TextInput {
                        custom_id: "content".to_string(),
                        label: "Your confession".to_string(),
                        style: TextInputStyle::Paragraph,
                        placeholder: "Write something anonymously...".to_string(),
                        value: String::new(),
                        required: true,
                        min_length: Some(3),
                        max_length: Some(1000),
                    }],
                }],
                ..Default::default()
            }),
        };
        if let Err(err) = client.interaction_respond(&interaction, resp).await {
            error!(error = %err, "failed to open confession modal");
        }
    }

    async fn handle_confess_config(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        if !is_guild_context(&interaction) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "This command can only be used inside a server.",
            )
            .await;
            return;
        }
        if !has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "You need the **Manage Server** permission to configure confessions.",
            )
            .await;
            return;
        }

        let Some(data) = interaction.application_command_data() else {
            return;
        };
        let Some(channel_id) = data.get_channel_id("channel") else {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "Please choose a target confession channel.",
            )
            .await;
            return;
        };

        let existing = match self
            .fun_repo
            .get_confession_settings(&interaction.guild_id)
            .await
        {
            Ok(s) => s,
            Err(err) => {
                error!(error = %err, "failed to load confession settings");
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    "Could not load confession settings.",
                )
                .await;
                return;
            }
        };

        let updated = ConfessionSettings {
            guild_id: interaction.guild_id.clone(),
            channel_id: channel_id.to_string(),
            approval_channel_id: data
                .get_channel_id("approval_channel")
                .map(ToString::to_string)
                .unwrap_or(existing.approval_channel_id),
            require_approval: data
                .get_bool("require_approval")
                .unwrap_or(existing.require_approval),
            allow_replies: data
                .get_bool("allow_replies")
                .unwrap_or(existing.allow_replies),
            next_number: existing.next_number.max(1),
        };

        if updated.require_approval && updated.approval_channel_id.is_empty() {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "Please specify `approval_channel` when `require_approval` is enabled.",
            )
            .await;
            return;
        }

        if let Err(msg) =
            verify_channel_belongs_to_guild(client.as_ref(), channel_id, &interaction.guild_id)
                .await
        {
            reply_ephemeral(client.as_ref(), &interaction, &msg).await;
            return;
        }
        if let Some(approval_id) = data.get_channel_id("approval_channel") {
            if let Err(msg) =
                verify_channel_belongs_to_guild(client.as_ref(), approval_id, &interaction.guild_id)
                    .await
            {
                reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                return;
            }
        }

        if let Err(err) = self
            .fun_repo
            .upsert_confession_settings(updated.clone())
            .await
        {
            error!(error = %err, "failed to save confession settings");
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "Could not save confession settings.",
            )
            .await;
            return;
        }

        let approval_text = if updated.approval_channel_id.is_empty() {
            "Not set".to_string()
        } else {
            format!("<#{}>", updated.approval_channel_id)
        };
        let embed = Embed {
            title: "Confessions Configured".to_string(),
            color: Some(self.default_embed_color),
            fields: vec![
                EmbedField {
                    name: "Public Channel".to_string(),
                    value: format!("<#{}>", updated.channel_id),
                    inline: true,
                },
                EmbedField {
                    name: "Approval Channel".to_string(),
                    value: approval_text,
                    inline: true,
                },
                EmbedField {
                    name: "Require Approval".to_string(),
                    value: if updated.require_approval {
                        "Yes"
                    } else {
                        "No"
                    }
                    .to_string(),
                    inline: true,
                },
                EmbedField {
                    name: "Allow Replies".to_string(),
                    value: if updated.allow_replies { "Yes" } else { "No" }.to_string(),
                    inline: true,
                },
            ],
            ..Default::default()
        };

        let resp = InteractionResponse {
            kind: InteractionResponseType::ChannelMessageWithSource,
            data: Some(InteractionResponseData {
                embeds: vec![embed],
                flags: EPHEMERAL_FLAG,
                ..Default::default()
            }),
        };
        if let Err(err) = client.interaction_respond(&interaction, resp).await {
            error!(error = %err, "failed to reply to confess-config");
        }
    }

    async fn handle_confess_modal(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        if !is_guild_context(&interaction) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "Anonymous confessions can only be submitted inside a server.",
            )
            .await;
            return;
        }

        let Some(data) = interaction.modal_submit_data() else {
            return;
        };
        let raw = data.get_value("content").unwrap_or_default().trim();
        if raw.chars().count() < 3 {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "Your confession must be at least 3 characters long.",
            )
            .await;
            return;
        }
        let content = truncate_chars(raw, MAX_CONFESS_LEN);
        let (author_id, _, _) = helpers::invoker_info(&interaction);
        if author_id.is_empty() {
            reply_ephemeral(client.as_ref(), &interaction, "Could not identify user.").await;
            return;
        }
        if let Some(reason) = check_confession_links(&interaction.guild_id, &content) {
            reply_ephemeral(client.as_ref(), &interaction, &reason).await;
            return;
        }
        if let Err(wait) = self.check_rate_limit(&author_id, Instant::now()) {
            let secs = wait.as_secs().max(1);
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                &format!("Please wait {secs}s before submitting another confession."),
            )
            .await;
            return;
        }

        let settings = match self
            .fun_repo
            .get_confession_settings(&interaction.guild_id)
            .await
        {
            Ok(s) => s,
            Err(err) => {
                error!(error = %err, "failed to load confession settings");
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    "Could not submit your confession right now.",
                )
                .await;
                return;
            }
        };

        if settings.require_approval {
            if settings.approval_channel_id.is_empty() {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    "Confessions are currently paused because approval is required but no approval channel is configured.",
                )
                .await;
                return;
            }
            let record = match self
                .fun_repo
                .create_confession(&interaction.guild_id, &author_id, &content, "pending")
                .await
            {
                Ok(r) => r,
                Err(err) => {
                    error!(error = %err, "failed to create pending confession");
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        "Could not submit your confession right now.",
                    )
                    .await;
                    return;
                }
            };

            let mod_msg = MessageSend {
                embeds: vec![build_mod_queue_embed(
                    record.confession_number,
                    &record.content,
                    "Awaiting moderation",
                )],
                components: mod_queue_buttons(record.id, false),
                suppress_mentions: true,
                ..Default::default()
            };
            if let Err(err) = client
                .channel_message_send_returning_id(&settings.approval_channel_id, mod_msg)
                .await
            {
                error!(error = %err, "failed to post confession to approval channel");
                if let Err(del_err) = self.fun_repo.delete_pending_confession(record.id).await {
                    error!(error = %del_err, confession_id = record.id, "failed to clean up orphaned pending confession");
                }
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    "Could not deliver your confession to the approval queue.",
                )
                .await;
                return;
            }

            reply_ephemeral(
                client.as_ref(),
                &interaction,
                &format!(
                    "Your anonymous confession (#{}) has been submitted for moderator review.",
                    record.confession_number
                ),
            )
            .await;
            return;
        }

        let record = match self
            .fun_repo
            .create_confession(&interaction.guild_id, &author_id, &content, "approved")
            .await
        {
            Ok(r) => r,
            Err(err) => {
                error!(error = %err, "failed to create approved confession");
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    "Could not submit your confession right now.",
                )
                .await;
                return;
            }
        };

        let target = target_channel(&settings, &interaction.channel_id);
        let pub_msg = MessageSend {
            embeds: vec![build_public_embed(
                record.confession_number,
                &record.content,
            )],
            components: if settings.allow_replies {
                public_confession_buttons(record.id)
            } else {
                vec![]
            },
            suppress_mentions: true,
            ..Default::default()
        };
        let msg_id = match client
            .channel_message_send_returning_id(&target, pub_msg)
            .await
        {
            Ok(id) => id,
            Err(err) => {
                error!(error = %err, "failed to publish anonymous confession");
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    "Could not publish your confession right now.",
                )
                .await;
                return;
            }
        };

        if let Err(err) = self
            .fun_repo
            .update_confession_status_and_message(record.id, "approved", &msg_id, "")
            .await
        {
            error!(error = %err, "failed to store confession message id");
        }

        reply_ephemeral(
            client.as_ref(),
            &interaction,
            &format!(
                "Your anonymous confession (#{}) has been posted!",
                record.confession_number
            ),
        )
        .await;
    }

    async fn handle_mod_action(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        if !is_guild_context(&interaction) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "This control can only be used inside a server.",
            )
            .await;
            return;
        }
        let is_mod = has_permission(interaction.member.as_ref(), Permissions::MODERATE_MEMBERS)
            || has_permission(interaction.member.as_ref(), Permissions::MANAGE_GUILD);
        if !is_mod {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "You need **Moderate Members** or **Manage Server** to review confessions.",
            )
            .await;
            return;
        }

        let Some(data) = interaction.message_component_data() else {
            return;
        };
        let Some(rest) = data.custom_id.strip_prefix(CONFESS_MOD_PREFIX) else {
            return;
        };
        let (action, id_str) = if let Some(id) = rest.strip_prefix("app:") {
            ("app", id)
        } else if let Some(id) = rest.strip_prefix("rej:") {
            ("rej", id)
        } else {
            return;
        };
        let Ok(confession_id) = id_str.parse::<i64>() else {
            reply_ephemeral(client.as_ref(), &interaction, "Invalid confession ID.").await;
            return;
        };

        let record = match self.fun_repo.get_confession(confession_id).await {
            Ok(Some(r)) => r,
            Ok(None) => {
                reply_ephemeral(client.as_ref(), &interaction, "Confession not found.").await;
                return;
            }
            Err(err) => {
                error!(error = %err, "failed to load confession for moderation");
                reply_ephemeral(client.as_ref(), &interaction, "Could not load confession.").await;
                return;
            }
        };

        // Cross-guild isolation check.
        if record.guild_id != interaction.guild_id {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "This confession does not belong to this server.",
            )
            .await;
            return;
        }

        if record.status != "pending" {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "This confession has already been reviewed.",
            )
            .await;
            return;
        }

        let (reviewer_id, _, _) = helpers::invoker_info(&interaction);
        let claim_status = if action == "app" {
            "publishing"
        } else {
            "rejected"
        };
        let record = match self
            .fun_repo
            .claim_confession_for_review(
                confession_id,
                &interaction.guild_id,
                claim_status,
                &reviewer_id,
            )
            .await
        {
            Ok(Some(r)) => r,
            Ok(None) => {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    "This confession has already been reviewed or is currently being processed.",
                )
                .await;
                return;
            }
            Err(err) => {
                error!(error = %err, "failed to claim confession for review");
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    "Could not process this confession right now.",
                )
                .await;
                return;
            }
        };

        if action == "app" {
            let settings = match self
                .fun_repo
                .get_confession_settings(&interaction.guild_id)
                .await
            {
                Ok(s) => s,
                Err(err) => {
                    error!(error = %err, "failed to load confession settings on approve");
                    if let Err(rev_err) = self
                        .fun_repo
                        .revert_confession_to_pending(record.id, &interaction.guild_id)
                        .await
                    {
                        error!(error = %rev_err, "failed to revert confession to pending");
                    }
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        "Could not load confession settings.",
                    )
                    .await;
                    return;
                }
            };
            let target = target_channel(&settings, &interaction.channel_id);
            let pub_msg = MessageSend {
                embeds: vec![build_public_embed(
                    record.confession_number,
                    &record.content,
                )],
                components: if settings.allow_replies {
                    public_confession_buttons(record.id)
                } else {
                    vec![]
                },
                suppress_mentions: true,
                ..Default::default()
            };
            let msg_id = match client
                .channel_message_send_returning_id(&target, pub_msg)
                .await
            {
                Ok(id) => id,
                Err(err) => {
                    error!(error = %err, "failed to publish approved confession");
                    if let Err(rev_err) = self
                        .fun_repo
                        .revert_confession_to_pending(record.id, &interaction.guild_id)
                        .await
                    {
                        error!(error = %rev_err, "failed to revert confession to pending");
                    }
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        "Could not publish the approved confession.",
                    )
                    .await;
                    return;
                }
            };
            if let Err(err) = self
                .fun_repo
                .update_confession_status_and_message(record.id, "approved", &msg_id, &reviewer_id)
                .await
            {
                error!(error = %err, "failed to update approved confession");
            }

            let resp = InteractionResponse {
                kind: InteractionResponseType::UpdateMessage,
                data: Some(InteractionResponseData {
                    embeds: vec![build_mod_queue_embed(
                        record.confession_number,
                        &record.content,
                        &format!("Approved by <@{reviewer_id}>"),
                    )],
                    components: mod_queue_buttons(record.id, true),
                    ..Default::default()
                }),
            };
            if let Err(err) = client.interaction_respond(&interaction, resp).await {
                error!(error = %err, "failed to update mod queue message after approve");
            }
        } else {
            let resp = InteractionResponse {
                kind: InteractionResponseType::UpdateMessage,
                data: Some(InteractionResponseData {
                    embeds: vec![build_mod_queue_embed(
                        record.confession_number,
                        &record.content,
                        &format!("Rejected by <@{reviewer_id}>"),
                    )],
                    components: mod_queue_buttons(record.id, true),
                    ..Default::default()
                }),
            };
            if let Err(err) = client.interaction_respond(&interaction, resp).await {
                error!(error = %err, "failed to update mod queue message after reject");
            }
        }
    }

    async fn handle_public_button(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        if !is_guild_context(&interaction) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "This control can only be used inside a server.",
            )
            .await;
            return;
        }

        let Some(data) = interaction.message_component_data() else {
            return;
        };
        let Some(rest) = data.custom_id.strip_prefix(CONFESS_PUB_PREFIX) else {
            return;
        };
        let (action, id_str) = if let Some(id) = rest.strip_prefix("rep:") {
            ("rep", id)
        } else if let Some(id) = rest.strip_prefix("thr:") {
            ("thr", id)
        } else {
            return;
        };
        let Ok(confession_id) = id_str.parse::<i64>() else {
            reply_ephemeral(client.as_ref(), &interaction, "Invalid confession ID.").await;
            return;
        };

        let record = match self.fun_repo.get_confession(confession_id).await {
            Ok(Some(r)) => r,
            Ok(None) => {
                reply_ephemeral(client.as_ref(), &interaction, "Confession not found.").await;
                return;
            }
            Err(err) => {
                error!(error = %err, "failed to load confession");
                reply_ephemeral(client.as_ref(), &interaction, "Could not load confession.").await;
                return;
            }
        };

        // Cross-guild isolation check.
        if record.guild_id != interaction.guild_id {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "This confession does not belong to this server.",
            )
            .await;
            return;
        }
        if record.status != "approved" {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "This confession is not available for replies.",
            )
            .await;
            return;
        }

        let settings = match self
            .fun_repo
            .get_confession_settings(&interaction.guild_id)
            .await
        {
            Ok(s) => s,
            Err(err) => {
                error!(error = %err, "failed to load confession settings");
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    "Could not load confession settings.",
                )
                .await;
                return;
            }
        };
        if !settings.allow_replies {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "Replies are disabled for confessions in this server.",
            )
            .await;
            return;
        }

        if action == "rep" {
            let resp = InteractionResponse {
                kind: InteractionResponseType::Modal,
                data: Some(InteractionResponseData {
                    custom_id: format!("{CONFESS_REPLY_MODAL_PREFIX}{}", record.id),
                    title: format!("Reply to Confession #{}", record.confession_number),
                    components: vec![ActionRow {
                        components: vec![Component::TextInput {
                            custom_id: "reply".to_string(),
                            label: "Your anonymous reply".to_string(),
                            style: TextInputStyle::Paragraph,
                            placeholder: "Write an anonymous reply...".to_string(),
                            value: String::new(),
                            required: true,
                            min_length: Some(1),
                            max_length: Some(1000),
                        }],
                    }],
                    ..Default::default()
                }),
            };
            if let Err(err) = client.interaction_respond(&interaction, resp).await {
                error!(error = %err, "failed to open anonymous reply modal");
            }
        } else {
            let (opener_id, _, _) = helpers::invoker_info(&interaction);
            if !opener_id.is_empty() {
                if let Err(wait) = self.check_rate_limit(&opener_id, Instant::now()) {
                    let secs = wait.as_secs().max(1);
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        &format!("Please wait {secs}s before opening another confession thread."),
                    )
                    .await;
                    return;
                }
            }

            let Some(thread_id) = ensure_confession_thread(
                &self.fun_repo,
                client.as_ref(),
                &interaction,
                &record,
                &settings,
            )
            .await
            else {
                return;
            };

            reply_ephemeral(
                client.as_ref(),
                &interaction,
                &format!("Confession thread: <#{thread_id}>"),
            )
            .await;
        }
    }

    async fn handle_reply_modal(&self, client: Arc<dyn DiscordClient>, interaction: Interaction) {
        if !is_guild_context(&interaction) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "Anonymous replies can only be submitted inside a server.",
            )
            .await;
            return;
        }

        let Some(data) = interaction.modal_submit_data() else {
            return;
        };
        let Some(id_str) = data.custom_id.strip_prefix(CONFESS_REPLY_MODAL_PREFIX) else {
            return;
        };
        let Ok(confession_id) = id_str.parse::<i64>() else {
            reply_ephemeral(client.as_ref(), &interaction, "Invalid confession ID.").await;
            return;
        };

        let raw = data.get_value("reply").unwrap_or_default().trim();
        if raw.is_empty() {
            reply_ephemeral(client.as_ref(), &interaction, "Your reply cannot be empty.").await;
            return;
        }
        let reply_text = truncate_chars(raw, MAX_CONFESS_LEN);

        let record = match self.fun_repo.get_confession(confession_id).await {
            Ok(Some(r)) => r,
            Ok(None) => {
                reply_ephemeral(client.as_ref(), &interaction, "Confession not found.").await;
                return;
            }
            Err(err) => {
                error!(error = %err, "failed to load confession for reply");
                reply_ephemeral(client.as_ref(), &interaction, "Could not load confession.").await;
                return;
            }
        };

        // Cross-guild isolation check.
        if record.guild_id != interaction.guild_id {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "This confession does not belong to this server.",
            )
            .await;
            return;
        }
        if record.status != "approved" {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "This confession is not available for replies.",
            )
            .await;
            return;
        }

        let settings = match self
            .fun_repo
            .get_confession_settings(&interaction.guild_id)
            .await
        {
            Ok(s) => s,
            Err(err) => {
                error!(error = %err, "failed to load confession settings for reply");
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    "Could not load confession settings.",
                )
                .await;
                return;
            }
        };
        if !settings.allow_replies {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "Replies are disabled for confessions in this server.",
            )
            .await;
            return;
        }

        if let Some(reason) = check_confession_links(&interaction.guild_id, &reply_text) {
            reply_ephemeral(client.as_ref(), &interaction, &reason).await;
            return;
        }
        let (replier_id, _, _) = helpers::invoker_info(&interaction);
        if !replier_id.is_empty() {
            if let Err(wait) = self.check_rate_limit(&replier_id, Instant::now()) {
                let secs = wait.as_secs().max(1);
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    &format!("Please wait {secs}s before posting another anonymous reply."),
                )
                .await;
                return;
            }
        }

        let Some(thread_id) = ensure_confession_thread(
            &self.fun_repo,
            client.as_ref(),
            &interaction,
            &record,
            &settings,
        )
        .await
        else {
            return;
        };

        let reply_msg = MessageSend {
            embeds: vec![Embed {
                title: "Anonymous Reply".to_string(),
                description: reply_text,
                color: Some(CONFESS_EMBED_COLOR),
                footer: Some(EmbedFooter {
                    text: format!("Confession #{} • Anonymous", record.confession_number),
                    ..Default::default()
                }),
                ..Default::default()
            }],
            suppress_mentions: true,
            ..Default::default()
        };

        if let Err(err) = client
            .channel_message_send_complex(&thread_id, reply_msg)
            .await
        {
            error!(error = %err, "failed to post anonymous reply");
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                "Could not post your anonymous reply right now.",
            )
            .await;
            return;
        }

        reply_ephemeral(
            client.as_ref(),
            &interaction,
            &format!("Your anonymous reply has been posted in <#{thread_id}>."),
        )
        .await;
    }
}

pub fn register_confess(router: &Router, svc: Arc<ConfessService>) {
    let confess_def = CommandDef {
        name: "confess".to_string(),
        description: "Submit an anonymous confession to this server.".to_string(),
        description_localizations: tr_de_loc(
            "Bu sunucuya anonim bir itiraf gönder.",
            "Sende ein anonymes Geständnis an diesen Server.",
        ),
        kind: CommandKind::ChatInput,
        dm_permission: Some(false),
        contexts: Some(vec![InteractionContextType::Guild]),
        ..Default::default()
    };

    let s = svc.clone();
    router.register_command(confess_def, 0, move |client, interaction| {
        let s = s.clone();
        Box::pin(async move {
            s.handle_confess(client, interaction).await;
        })
    });

    let config_def = CommandDef {
        name: "confess-config".to_string(),
        description: "Configure anonymous confessions for this server.".to_string(),
        description_localizations: tr_de_loc(
            "Bu sunucu için anonim itirafları yapılandır.",
            "Konfiguriere anonyme Geständnisse für diesen Server.",
        ),
        kind: CommandKind::ChatInput,
        default_member_permissions: Some(Permissions::MANAGE_GUILD),
        dm_permission: Some(false),
        contexts: Some(vec![InteractionContextType::Guild]),
        options: vec![
            CommandOptionDef {
                kind: CommandOptionType::Channel,
                name: "channel".to_string(),
                description: "Channel where approved confessions are posted.".to_string(),
                required: true,
                channel_types: vec![ChannelType::GuildText],
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::Channel,
                name: "approval_channel".to_string(),
                description: "Channel where pending confessions wait for review.".to_string(),
                required: false,
                channel_types: vec![ChannelType::GuildText],
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::Boolean,
                name: "require_approval".to_string(),
                description: "Require moderator approval before publishing.".to_string(),
                required: false,
                ..Default::default()
            },
            CommandOptionDef {
                kind: CommandOptionType::Boolean,
                name: "allow_replies".to_string(),
                description: "Allow anonymous replies and threads on confessions.".to_string(),
                required: false,
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    let s = svc.clone();
    router.register_command(
        config_def,
        Permissions::MANAGE_GUILD,
        move |client, interaction| {
            let s = s.clone();
            Box::pin(async move {
                s.handle_confess_config(client, interaction).await;
            })
        },
    );

    let s = svc.clone();
    router.register_modal_with_perm(CONFESS_MODAL_PREFIX, 0, true, move |client, interaction| {
        let s = s.clone();
        Box::pin(async move {
            s.handle_confess_modal(client, interaction).await;
        })
    });

    // Mod queue checks MODERATE_MEMBERS or MANAGE_GUILD (or ADMINISTRATOR) inside the handler.
    let s = svc.clone();
    router.register_component_with_perm(CONFESS_MOD_PREFIX, 0, true, move |client, interaction| {
        let s = s.clone();
        Box::pin(async move {
            s.handle_mod_action(client, interaction).await;
        })
    });

    let s = svc.clone();
    router.register_component_with_perm(CONFESS_PUB_PREFIX, 0, true, move |client, interaction| {
        let s = s.clone();
        Box::pin(async move {
            s.handle_public_button(client, interaction).await;
        })
    });

    let s = svc;
    router.register_modal_with_perm(
        CONFESS_REPLY_MODAL_PREFIX,
        0,
        true,
        move |client, interaction| {
            let s = s.clone();
            Box::pin(async move {
                s.handle_reply_modal(client, interaction).await;
            })
        },
    );
}

async fn ensure_confession_thread(
    fun_repo: &FunRepo,
    client: &dyn DiscordClient,
    interaction: &Interaction,
    record: &ConfessionRecord,
    settings: &ConfessionSettings,
) -> Option<String> {
    if !record.thread_id.is_empty() {
        return Some(record.thread_id.clone());
    }
    if record.message_id.is_empty() {
        reply_ephemeral(
            client,
            interaction,
            "Could not open a thread for this confession.",
        )
        .await;
        return None;
    }
    let target = target_channel(settings, &interaction.channel_id);
    let name = format!("Confession #{}", record.confession_number);
    match client
        .thread_create_from_message(&target, &record.message_id, &name)
        .await
    {
        Ok(tid) => {
            if let Err(err) = fun_repo.set_confession_thread(record.id, &tid).await {
                error!(error = %err, "failed to save confession thread id");
            }
            Some(tid)
        }
        Err(err) => {
            if let Ok(Some(fresh)) = fun_repo.get_confession(record.id).await {
                if !fresh.thread_id.is_empty() {
                    return Some(fresh.thread_id);
                }
            }
            error!(error = %err, "failed to create confession thread");
            reply_ephemeral(client, interaction, "Could not open a thread right now.").await;
            None
        }
    }
}

fn check_confession_links(guild_id: &str, content: &str) -> Option<String> {
    let mut settings = crate::store::SecuritySettings::default_for(guild_id);
    settings.link_filter_enabled = true;
    settings.phishing_block_enabled = true;
    settings.masked_link_block_enabled = true;
    settings.malicious_url_ext_block_enabled = true;
    let out = crate::security::link_filter::check_content_links(content, &settings);
    if out.blocked {
        Some(format!(
            "Your confession was blocked by the link filter: {}",
            out.reason
        ))
    } else {
        None
    }
}

async fn verify_channel_belongs_to_guild(
    client: &dyn DiscordClient,
    channel_id: &str,
    guild_id: &str,
) -> Result<(), String> {
    match client.channel_guild_id(channel_id).await {
        Ok(owner) if owner == guild_id => Ok(()),
        Ok(_) => Err("Selected channel does not belong to this server.".to_string()),
        Err(crate::bot::DiscordError::NilSession) => Ok(()),
        Err(err) => {
            error!(error = %err, channel_id, guild_id, "failed to verify confession channel ownership");
            Err("Could not verify that the selected channel belongs to this server.".to_string())
        }
    }
}

fn is_guild_context(interaction: &Interaction) -> bool {
    !interaction.guild_id.is_empty() && interaction.member.is_some()
}

fn target_channel(settings: &ConfessionSettings, fallback: &str) -> String {
    if !settings.channel_id.is_empty() {
        settings.channel_id.clone()
    } else {
        fallback.to_string()
    }
}

fn truncate_chars(input: &str, max_chars: usize) -> String {
    input.chars().take(max_chars).collect()
}

fn build_public_embed(number: i64, content: &str) -> Embed {
    Embed {
        title: format!("Anonymous Confession #{number}"),
        description: content.to_string(),
        color: Some(CONFESS_EMBED_COLOR),
        footer: Some(EmbedFooter {
            text: "Use /confess to submit anonymously.".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn build_mod_queue_embed(number: i64, content: &str, status_note: &str) -> Embed {
    Embed {
        title: format!("Confession #{number} — Moderation Queue"),
        description: content.to_string(),
        color: Some(CONFESS_EMBED_COLOR),
        fields: vec![EmbedField {
            name: "Status".to_string(),
            value: status_note.to_string(),
            inline: false,
        }],
        footer: Some(EmbedFooter {
            text: "Anonymous submission".to_string(),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn mod_queue_buttons(confession_id: i64, disabled: bool) -> Vec<ActionRow> {
    vec![ActionRow {
        components: vec![
            Component::Button {
                custom_id: format!("{CONFESS_MOD_PREFIX}app:{confession_id}"),
                label: "Approve".to_string(),
                style: ButtonStyle::Success,
                disabled,
                url: None,
            },
            Component::Button {
                custom_id: format!("{CONFESS_MOD_PREFIX}rej:{confession_id}"),
                label: "Reject".to_string(),
                style: ButtonStyle::Danger,
                disabled,
                url: None,
            },
        ],
    }]
}

fn public_confession_buttons(confession_id: i64) -> Vec<ActionRow> {
    vec![ActionRow {
        components: vec![
            Component::Button {
                custom_id: format!("{CONFESS_PUB_PREFIX}rep:{confession_id}"),
                label: "Anonymous Reply".to_string(),
                style: ButtonStyle::Primary,
                disabled: false,
                url: None,
            },
            Component::Button {
                custom_id: format!("{CONFESS_PUB_PREFIX}thr:{confession_id}"),
                label: "Open Thread".to_string(),
                style: ButtonStyle::Secondary,
                disabled: false,
                url: None,
            },
        ],
    }]
}
