use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, RwLock};

use tracing::{error, warn};

use super::client::DiscordClient;
use super::types::{
    AuditLogEntryInfo, ChannelCreateEvent, ChannelDeleteEvent, CommandDef, GuildBanAddEvent,
    GuildMemberAdd, GuildMemberRemoveEvent, GuildMessageEvent, GuildMessageUpdateEvent,
    Interaction, InteractionContextType, InteractionData, InteractionResponse,
    InteractionResponseData, InteractionResponseType, InteractionType, Member, Permissions,
    RoleDeleteEvent, VoiceStateUpdateEvent, WebhookUpdateEvent, EPHEMERAL_FLAG,
};
use crate::i18n::{pick, Locale};

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub type CommandHandler =
    Arc<dyn Fn(Arc<dyn DiscordClient>, Interaction) -> BoxFuture<'static, ()> + Send + Sync>;
pub type ComponentHandler =
    Arc<dyn Fn(Arc<dyn DiscordClient>, Interaction) -> BoxFuture<'static, ()> + Send + Sync>;
pub type AutocompleteHandler =
    Arc<dyn Fn(Arc<dyn DiscordClient>, Interaction) -> BoxFuture<'static, ()> + Send + Sync>;
pub type ModalHandler =
    Arc<dyn Fn(Arc<dyn DiscordClient>, Interaction) -> BoxFuture<'static, ()> + Send + Sync>;
pub type MemberAddHandler =
    Arc<dyn Fn(Arc<dyn DiscordClient>, GuildMemberAdd) -> BoxFuture<'static, ()> + Send + Sync>;
pub type MessageCreateHandler =
    Arc<dyn Fn(Arc<dyn DiscordClient>, GuildMessageEvent) -> BoxFuture<'static, ()> + Send + Sync>;
pub type MessageUpdateHandler = Arc<
    dyn Fn(Arc<dyn DiscordClient>, GuildMessageUpdateEvent) -> BoxFuture<'static, ()> + Send + Sync,
>;
pub type WebhookUpdateHandler =
    Arc<dyn Fn(Arc<dyn DiscordClient>, WebhookUpdateEvent) -> BoxFuture<'static, ()> + Send + Sync>;
pub type ChannelCreateHandler =
    Arc<dyn Fn(Arc<dyn DiscordClient>, ChannelCreateEvent) -> BoxFuture<'static, ()> + Send + Sync>;
pub type ChannelDeleteHandler =
    Arc<dyn Fn(Arc<dyn DiscordClient>, ChannelDeleteEvent) -> BoxFuture<'static, ()> + Send + Sync>;
pub type RoleDeleteHandler =
    Arc<dyn Fn(Arc<dyn DiscordClient>, RoleDeleteEvent) -> BoxFuture<'static, ()> + Send + Sync>;
pub type GuildBanAddHandler =
    Arc<dyn Fn(Arc<dyn DiscordClient>, GuildBanAddEvent) -> BoxFuture<'static, ()> + Send + Sync>;
pub type MemberRemoveHandler = Arc<
    dyn Fn(Arc<dyn DiscordClient>, GuildMemberRemoveEvent) -> BoxFuture<'static, ()> + Send + Sync,
>;
pub type AuditLogEntryHandler =
    Arc<dyn Fn(Arc<dyn DiscordClient>, AuditLogEntryInfo) -> BoxFuture<'static, ()> + Send + Sync>;
pub type VoiceStateUpdateHandler = Arc<
    dyn Fn(Arc<dyn DiscordClient>, VoiceStateUpdateEvent) -> BoxFuture<'static, ()> + Send + Sync,
>;

#[derive(Clone)]
struct CommandEntry {
    required_perm: u64,
    guild_only: bool,
    handler: CommandHandler,
}

#[derive(Clone)]
struct ComponentEntry {
    prefix: String,
    required_perm: u64,
    guild_only: bool,
    handler: ComponentHandler,
}

#[derive(Clone)]
struct ModalEntry {
    prefix: String,
    required_perm: u64,
    guild_only: bool,
    handler: ModalHandler,
}

#[derive(Clone)]
struct AutocompleteEntry {
    required_perm: u64,
    guild_only: bool,
    handler: AutocompleteHandler,
}

#[derive(Default)]
struct RouterState {
    commands: HashMap<String, CommandEntry>,
    command_defs: Vec<CommandDef>,
    components: Vec<ComponentEntry>,
    modals: Vec<ModalEntry>,
    autocompletes: HashMap<String, AutocompleteEntry>,
    member_add: Vec<MemberAddHandler>,
    message_create: Vec<MessageCreateHandler>,
    message_update: Vec<MessageUpdateHandler>,
    webhook_update: Vec<WebhookUpdateHandler>,
    channel_create: Vec<ChannelCreateHandler>,
    channel_delete: Vec<ChannelDeleteHandler>,
    role_delete: Vec<RoleDeleteHandler>,
    guild_ban_add: Vec<GuildBanAddHandler>,
    member_remove: Vec<MemberRemoveHandler>,
    audit_log_entry: Vec<AuditLogEntryHandler>,
    voice_state_update: Vec<VoiceStateUpdateHandler>,
}

pub struct Router {
    state: RwLock<RouterState>,
}

impl Default for Router {
    fn default() -> Self {
        Self::new()
    }
}

impl Router {
    pub fn new() -> Self {
        Self {
            state: RwLock::new(RouterState::default()),
        }
    }

    fn read_state(&self) -> std::sync::RwLockReadGuard<'_, RouterState> {
        self.state.read().unwrap_or_else(|e| e.into_inner())
    }

    fn write_state(&self) -> std::sync::RwLockWriteGuard<'_, RouterState> {
        self.state.write().unwrap_or_else(|e| e.into_inner())
    }

    pub fn register_command<F>(&self, mut def: CommandDef, required_perm: u64, handler: F)
    where
        F: Fn(Arc<dyn DiscordClient>, Interaction) -> BoxFuture<'static, ()>
            + Send
            + Sync
            + 'static,
    {
        if def.name.is_empty() {
            return;
        }

        let allows_dm = matches!(def.name.as_str(), "help" | "feedback")
            || def.dm_permission == Some(true)
            || def.contexts.as_ref().is_some_and(|c| {
                c.iter().any(|x| {
                    matches!(
                        x,
                        InteractionContextType::BotDm | InteractionContextType::PrivateChannel
                    )
                })
            });
        let guild_only = !allows_dm;
        if guild_only {
            if def.dm_permission.is_none() {
                def.dm_permission = Some(false);
            }
            if def.contexts.is_none() {
                def.contexts = Some(vec![InteractionContextType::Guild]);
            }
        }

        let mut st = self.write_state();
        if !st.commands.contains_key(&def.name) {
            st.command_defs.push(def.clone());
        } else if let Some(existing) = st.command_defs.iter_mut().find(|c| c.name == def.name) {
            *existing = def.clone();
        }

        st.commands.insert(
            def.name,
            CommandEntry {
                required_perm,
                guild_only,
                handler: Arc::new(handler),
            },
        );
    }

    pub fn register_component<F>(&self, prefix: &str, handler: F)
    where
        F: Fn(Arc<dyn DiscordClient>, Interaction) -> BoxFuture<'static, ()>
            + Send
            + Sync
            + 'static,
    {
        self.register_component_with_perm(prefix, 0, true, handler);
    }

    pub fn register_component_with_perm<F>(
        &self,
        prefix: &str,
        required_perm: u64,
        guild_only: bool,
        handler: F,
    ) where
        F: Fn(Arc<dyn DiscordClient>, Interaction) -> BoxFuture<'static, ()>
            + Send
            + Sync
            + 'static,
    {
        if prefix.is_empty() {
            return;
        }
        let handler: ComponentHandler = Arc::new(handler);
        let mut st = self.write_state();
        if let Some(existing) = st.components.iter_mut().find(|c| c.prefix == prefix) {
            existing.required_perm = required_perm;
            existing.guild_only = guild_only;
            existing.handler = handler;
            return;
        }
        st.components.push(ComponentEntry {
            prefix: prefix.to_string(),
            required_perm,
            guild_only,
            handler,
        });
    }

    pub fn register_autocomplete<F>(&self, command_name: &str, handler: F)
    where
        F: Fn(Arc<dyn DiscordClient>, Interaction) -> BoxFuture<'static, ()>
            + Send
            + Sync
            + 'static,
    {
        self.register_autocomplete_with_perm(command_name, 0, true, handler);
    }

    pub fn register_autocomplete_with_perm<F>(
        &self,
        command_name: &str,
        required_perm: u64,
        guild_only: bool,
        handler: F,
    ) where
        F: Fn(Arc<dyn DiscordClient>, Interaction) -> BoxFuture<'static, ()>
            + Send
            + Sync
            + 'static,
    {
        if command_name.is_empty() {
            return;
        }
        let mut st = self.write_state();
        st.autocompletes.insert(
            command_name.to_string(),
            AutocompleteEntry {
                required_perm,
                guild_only,
                handler: Arc::new(handler),
            },
        );
    }

    pub fn register_modal<F>(&self, prefix: &str, handler: F)
    where
        F: Fn(Arc<dyn DiscordClient>, Interaction) -> BoxFuture<'static, ()>
            + Send
            + Sync
            + 'static,
    {
        self.register_modal_with_perm(prefix, 0, true, handler);
    }

    pub fn register_modal_with_perm<F>(
        &self,
        prefix: &str,
        required_perm: u64,
        guild_only: bool,
        handler: F,
    ) where
        F: Fn(Arc<dyn DiscordClient>, Interaction) -> BoxFuture<'static, ()>
            + Send
            + Sync
            + 'static,
    {
        if prefix.is_empty() {
            return;
        }
        let handler: ModalHandler = Arc::new(handler);
        let mut st = self.write_state();
        if let Some(existing) = st.modals.iter_mut().find(|m| m.prefix == prefix) {
            existing.required_perm = required_perm;
            existing.guild_only = guild_only;
            existing.handler = handler;
            return;
        }
        st.modals.push(ModalEntry {
            prefix: prefix.to_string(),
            required_perm,
            guild_only,
            handler,
        });
    }

    pub fn register_member_add<F>(&self, handler: F)
    where
        F: Fn(Arc<dyn DiscordClient>, GuildMemberAdd) -> BoxFuture<'static, ()>
            + Send
            + Sync
            + 'static,
    {
        let mut st = self.write_state();
        st.member_add.push(Arc::new(handler));
    }

    pub fn register_message_create<F>(&self, handler: F)
    where
        F: Fn(Arc<dyn DiscordClient>, GuildMessageEvent) -> BoxFuture<'static, ()>
            + Send
            + Sync
            + 'static,
    {
        let mut st = self.write_state();
        st.message_create.push(Arc::new(handler));
    }

    pub fn register_message_update<F>(&self, handler: F)
    where
        F: Fn(Arc<dyn DiscordClient>, GuildMessageUpdateEvent) -> BoxFuture<'static, ()>
            + Send
            + Sync
            + 'static,
    {
        let mut st = self.write_state();
        st.message_update.push(Arc::new(handler));
    }

    pub fn register_webhook_update<F>(&self, handler: F)
    where
        F: Fn(Arc<dyn DiscordClient>, WebhookUpdateEvent) -> BoxFuture<'static, ()>
            + Send
            + Sync
            + 'static,
    {
        let mut st = self.write_state();
        st.webhook_update.push(Arc::new(handler));
    }

    pub fn register_channel_create<F>(&self, handler: F)
    where
        F: Fn(Arc<dyn DiscordClient>, ChannelCreateEvent) -> BoxFuture<'static, ()>
            + Send
            + Sync
            + 'static,
    {
        let mut st = self.write_state();
        st.channel_create.push(Arc::new(handler));
    }

    pub fn register_channel_delete<F>(&self, handler: F)
    where
        F: Fn(Arc<dyn DiscordClient>, ChannelDeleteEvent) -> BoxFuture<'static, ()>
            + Send
            + Sync
            + 'static,
    {
        let mut st = self.write_state();
        st.channel_delete.push(Arc::new(handler));
    }

    pub fn register_role_delete<F>(&self, handler: F)
    where
        F: Fn(Arc<dyn DiscordClient>, RoleDeleteEvent) -> BoxFuture<'static, ()>
            + Send
            + Sync
            + 'static,
    {
        let mut st = self.write_state();
        st.role_delete.push(Arc::new(handler));
    }

    pub fn register_guild_ban_add<F>(&self, handler: F)
    where
        F: Fn(Arc<dyn DiscordClient>, GuildBanAddEvent) -> BoxFuture<'static, ()>
            + Send
            + Sync
            + 'static,
    {
        let mut st = self.write_state();
        st.guild_ban_add.push(Arc::new(handler));
    }

    pub fn register_member_remove<F>(&self, handler: F)
    where
        F: Fn(Arc<dyn DiscordClient>, GuildMemberRemoveEvent) -> BoxFuture<'static, ()>
            + Send
            + Sync
            + 'static,
    {
        let mut st = self.write_state();
        st.member_remove.push(Arc::new(handler));
    }

    pub fn register_audit_log_entry<F>(&self, handler: F)
    where
        F: Fn(Arc<dyn DiscordClient>, AuditLogEntryInfo) -> BoxFuture<'static, ()>
            + Send
            + Sync
            + 'static,
    {
        let mut st = self.write_state();
        st.audit_log_entry.push(Arc::new(handler));
    }

    pub fn register_voice_state_update<F>(&self, handler: F)
    where
        F: Fn(Arc<dyn DiscordClient>, VoiceStateUpdateEvent) -> BoxFuture<'static, ()>
            + Send
            + Sync
            + 'static,
    {
        let mut st = self.write_state();
        st.voice_state_update.push(Arc::new(handler));
    }

    pub fn commands(&self) -> Vec<CommandDef> {
        self.read_state().command_defs.clone()
    }

    pub async fn handle_interaction(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        let locale = Locale::from_interaction(&interaction);
        match interaction.kind {
            InteractionType::ApplicationCommand => {
                let InteractionData::ApplicationCommand(ref data) = interaction.data else {
                    return;
                };
                let cmd_name = data.name.clone();
                let entry = { self.read_state().commands.get(&cmd_name).cloned() };
                let Some(entry) = entry else {
                    warn!(command = %cmd_name, "unknown application command");
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Unknown command.",
                            "Bilinmeyen komut.",
                            "Unbekannter Befehl.",
                        ),
                    )
                    .await;
                    return;
                };

                if entry.guild_only
                    && (interaction.guild_id.is_empty() || interaction.member.is_none())
                {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "This command can only be used inside a server.",
                            "Bu komut yalnızca bir sunucu içinde kullanılabilir.",
                            "Dieser Befehl kann nur innerhalb eines Servers verwendet werden.",
                        ),
                    )
                    .await;
                    return;
                }

                if entry.required_perm != 0
                    && !has_permission(interaction.member.as_ref(), entry.required_perm)
                {
                    warn!(command = %cmd_name, guild_id = %interaction.guild_id, "command permission denied");
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "You do not have permission to use this command.",
                            "Bu komutu kullanma izniniz yok.",
                            "Du hast keine Berechtigung, diesen Befehl zu verwenden.",
                        ),
                    )
                    .await;
                    return;
                }

                let guild_id = interaction.guild_id.clone();
                let handler = entry.handler;
                run_isolated(
                    move || handler(client, interaction),
                    "interaction",
                    &guild_id,
                )
                .await;
            }
            InteractionType::MessageComponent => {
                let InteractionData::MessageComponent(ref data) = interaction.data else {
                    return;
                };
                let custom_id = data.custom_id.clone();
                let matched = {
                    self.read_state()
                        .components
                        .iter()
                        .find(|c| custom_id.starts_with(&c.prefix))
                        .cloned()
                };
                let Some(matched) = matched else {
                    warn!(custom_id = %custom_id, "unhandled component interaction");
                    return;
                };

                if matched.guild_only
                    && (interaction.guild_id.is_empty() || interaction.member.is_none())
                {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "This interaction can only be used inside a server.",
                            "Bu etkileşim yalnızca bir sunucu içinde kullanılabilir.",
                            "Diese Interaktion kann nur innerhalb eines Servers verwendet werden.",
                        ),
                    )
                    .await;
                    return;
                }

                if matched.required_perm != 0
                    && !has_permission(interaction.member.as_ref(), matched.required_perm)
                {
                    warn!(custom_id = %custom_id, guild_id = %interaction.guild_id, "component permission denied");
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "You do not have permission to use this control.",
                            "Bu kontrolü kullanma izniniz yok.",
                            "Du hast keine Berechtigung, dieses Steuerelement zu verwenden.",
                        ),
                    )
                    .await;
                    return;
                }

                let guild_id = interaction.guild_id.clone();
                let handler = matched.handler;
                run_isolated(
                    move || handler(client, interaction),
                    "interaction",
                    &guild_id,
                )
                .await;
            }
            InteractionType::Autocomplete => {
                let InteractionData::Autocomplete(ref data) = interaction.data else {
                    return;
                };
                let entry = { self.read_state().autocompletes.get(&data.name).cloned() };
                let Some(entry) = entry else {
                    return;
                };
                if entry.guild_only
                    && (interaction.guild_id.is_empty() || interaction.member.is_none())
                {
                    return;
                }
                if entry.required_perm != 0
                    && !has_permission(interaction.member.as_ref(), entry.required_perm)
                {
                    return;
                }

                let guild_id = interaction.guild_id.clone();
                let handler = entry.handler;
                run_isolated(
                    move || handler(client, interaction),
                    "autocomplete",
                    &guild_id,
                )
                .await;
            }
            InteractionType::ModalSubmit => {
                let InteractionData::ModalSubmit(ref data) = interaction.data else {
                    return;
                };
                let custom_id = data.custom_id.clone();
                let matched = {
                    self.read_state()
                        .modals
                        .iter()
                        .find(|m| custom_id.starts_with(&m.prefix))
                        .cloned()
                };
                let Some(matched) = matched else {
                    warn!(custom_id = %custom_id, "unhandled modal interaction");
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "Unknown modal.",
                            "Bilinmeyen pencere.",
                            "Unbekanntes Formular.",
                        ),
                    )
                    .await;
                    return;
                };

                if matched.guild_only
                    && (interaction.guild_id.is_empty() || interaction.member.is_none())
                {
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "This form can only be submitted inside a server.",
                            "Bu form yalnızca bir sunucu içinde gönderilebilir.",
                            "Dieses Formular kann nur innerhalb eines Servers gesendet werden.",
                        ),
                    )
                    .await;
                    return;
                }

                if matched.required_perm != 0
                    && !has_permission(interaction.member.as_ref(), matched.required_perm)
                {
                    warn!(custom_id = %custom_id, guild_id = %interaction.guild_id, "modal permission denied");
                    reply_ephemeral(
                        client.as_ref(),
                        &interaction,
                        pick(
                            locale,
                            "You do not have permission to submit this form.",
                            "Bu formu gönderme izniniz yok.",
                            "Du hast keine Berechtigung, dieses Formular zu senden.",
                        ),
                    )
                    .await;
                    return;
                }

                let guild_id = interaction.guild_id.clone();
                let handler = matched.handler;
                run_isolated(move || handler(client, interaction), "modal", &guild_id).await;
            }
        }
    }

    pub async fn handle_member_add(&self, client: Arc<dyn DiscordClient>, event: GuildMemberAdd) {
        let handlers = { self.read_state().member_add.clone() };
        dispatch_concurrent(handlers, client, event, "member_add", |e| &e.guild_id).await;
    }

    pub async fn handle_message_create(
        &self,
        client: Arc<dyn DiscordClient>,
        event: GuildMessageEvent,
    ) {
        let handlers = { self.read_state().message_create.clone() };
        dispatch_concurrent(handlers, client, event, "message_create", |e| &e.guild_id).await;
    }

    pub async fn handle_message_update(
        &self,
        client: Arc<dyn DiscordClient>,
        event: GuildMessageUpdateEvent,
    ) {
        let handlers = { self.read_state().message_update.clone() };
        dispatch_concurrent(handlers, client, event, "message_update", |e| &e.guild_id).await;
    }

    pub async fn handle_webhook_update(
        &self,
        client: Arc<dyn DiscordClient>,
        event: WebhookUpdateEvent,
    ) {
        let handlers = { self.read_state().webhook_update.clone() };
        dispatch_concurrent(handlers, client, event, "webhook_update", |e| &e.guild_id).await;
    }

    pub async fn handle_channel_create(
        &self,
        client: Arc<dyn DiscordClient>,
        event: ChannelCreateEvent,
    ) {
        let handlers = { self.read_state().channel_create.clone() };
        dispatch_concurrent(handlers, client, event, "channel_create", |e| &e.guild_id).await;
    }

    pub async fn handle_channel_delete(
        &self,
        client: Arc<dyn DiscordClient>,
        event: ChannelDeleteEvent,
    ) {
        let handlers = { self.read_state().channel_delete.clone() };
        dispatch_concurrent(handlers, client, event, "channel_delete", |e| &e.guild_id).await;
    }

    pub async fn handle_role_delete(&self, client: Arc<dyn DiscordClient>, event: RoleDeleteEvent) {
        let handlers = { self.read_state().role_delete.clone() };
        dispatch_concurrent(handlers, client, event, "role_delete", |e| &e.guild_id).await;
    }

    pub async fn handle_guild_ban_add(
        &self,
        client: Arc<dyn DiscordClient>,
        event: GuildBanAddEvent,
    ) {
        let handlers = { self.read_state().guild_ban_add.clone() };
        dispatch_concurrent(handlers, client, event, "guild_ban_add", |e| &e.guild_id).await;
    }

    pub async fn handle_member_remove(
        &self,
        client: Arc<dyn DiscordClient>,
        event: GuildMemberRemoveEvent,
    ) {
        let handlers = { self.read_state().member_remove.clone() };
        dispatch_concurrent(handlers, client, event, "member_remove", |e| &e.guild_id).await;
    }

    pub async fn handle_audit_log_entry(
        &self,
        client: Arc<dyn DiscordClient>,
        event: AuditLogEntryInfo,
    ) {
        let handlers = { self.read_state().audit_log_entry.clone() };
        dispatch_concurrent(handlers, client, event, "audit_log_entry", |e| &e.guild_id).await;
    }

    pub async fn handle_voice_state_update(
        &self,
        client: Arc<dyn DiscordClient>,
        event: VoiceStateUpdateEvent,
    ) {
        let handlers = { self.read_state().voice_state_update.clone() };
        dispatch_concurrent(handlers, client, event, "voice_state_update", |e| {
            &e.guild_id
        })
        .await;
    }
}

type EventHandlerFn<E> =
    Arc<dyn Fn(Arc<dyn DiscordClient>, E) -> BoxFuture<'static, ()> + Send + Sync>;

async fn dispatch_concurrent<E, G>(
    handlers: Vec<EventHandlerFn<E>>,
    client: Arc<dyn DiscordClient>,
    event: E,
    kind: &'static str,
    guild_of: G,
) where
    E: Clone + Send + 'static,
    G: Fn(&E) -> &str,
{
    if handlers.is_empty() {
        return;
    }
    if handlers.len() == 1 {
        let h = handlers.into_iter().next().unwrap();
        let guild_id = guild_of(&event).to_string();
        run_isolated(move || h(client, event), kind, &guild_id).await;
        return;
    }
    let guild_id = guild_of(&event).to_string();
    let mut joins = Vec::with_capacity(handlers.len());
    for h in handlers {
        let client_c = client.clone();
        let ev_c = event.clone();
        joins.push(tokio::spawn(async move {
            h(client_c, ev_c).await;
        }));
    }
    for handle in joins {
        if let Err(join_err) = handle.await {
            if join_err.is_panic() {
                error!(kind, guild_id = %guild_id, "panic recovered in handler");
            } else {
                error!(kind, guild_id = %guild_id, error = %join_err, "handler task failed");
            }
        }
    }
}

async fn run_isolated<F>(build_fut: F, kind: &str, guild_id: &str)
where
    F: FnOnce() -> BoxFuture<'static, ()> + Send + 'static,
{
    let handle = tokio::spawn(async move {
        let fut = build_fut();
        fut.await;
    });
    if let Err(join_err) = handle.await {
        if join_err.is_panic() {
            error!(kind, guild_id, "panic recovered in handler");
        } else {
            error!(kind, guild_id, error = %join_err, "handler task failed");
        }
    }
}

pub async fn reply_ephemeral(client: &dyn DiscordClient, interaction: &Interaction, content: &str) {
    let resp = InteractionResponse {
        kind: InteractionResponseType::ChannelMessageWithSource,
        data: Some(InteractionResponseData {
            content: content.to_string(),
            flags: EPHEMERAL_FLAG,
            ..Default::default()
        }),
    };
    if let Err(err) = client.interaction_respond(interaction, resp).await {
        error!(error = %err, "failed to send ephemeral interaction response");
    }
}

pub fn has_permission(member: Option<&Member>, perm: u64) -> bool {
    let Some(m) = member else {
        return false;
    };
    (m.permissions & perm) == perm
        || (m.permissions & Permissions::ADMINISTRATOR) == Permissions::ADMINISTRATOR
}

#[cfg(test)]
mod concurrent_dispatch_tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};
    use tokio::sync::Barrier;

    #[tokio::test]
    async fn message_create_handlers_run_concurrently() {
        let router = Router::new();
        let barrier = Arc::new(Barrier::new(2));
        let done_a = Arc::new(AtomicBool::new(false));
        let done_b = Arc::new(AtomicBool::new(false));

        let b1 = barrier.clone();
        let d1 = done_a.clone();
        router.register_message_create(move |_client, _ev| {
            let b1 = b1.clone();
            let d1 = d1.clone();
            Box::pin(async move {
                b1.wait().await;
                d1.store(true, Ordering::SeqCst);
            })
        });

        let b2 = barrier.clone();
        let d2 = done_b.clone();
        router.register_message_create(move |_client, _ev| {
            let b2 = b2.clone();
            let d2 = d2.clone();
            Box::pin(async move {
                b2.wait().await;
                d2.store(true, Ordering::SeqCst);
            })
        });

        let client: Arc<dyn DiscordClient> =
            Arc::new(crate::bot::serenity_adapter::SerenityAdapter::empty());
        let ev = GuildMessageEvent {
            guild_id: "g1".to_string(),
            ..Default::default()
        };

        tokio::time::timeout(
            std::time::Duration::from_secs(2),
            router.handle_message_create(client, ev),
        )
        .await
        .expect("concurrent handlers must both reach barrier without deadlocking");

        assert!(done_a.load(Ordering::SeqCst));
        assert!(done_b.load(Ordering::SeqCst));
    }
}
