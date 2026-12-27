use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tracing::warn;

mod panel;

use crate::bot::permissions::{is_dangerous_role_permission, is_valid_snowflake};
use crate::bot::{
    invoker_id, reply_ephemeral, CommandDef, DiscordClient, Interaction, InteractionContextType,
    InteractionData, ModAuditEntry, ModAuditLogger, Permissions, Router,
};
use crate::i18n::{pick, tr_de_loc, Locale};
use crate::store::{ButtonRoleRepo, GuildRepo};

pub const ROLE_BTN_TOGGLE_PREFIX: &str = "role_btn:toggle:";
pub const ROLE_MGR_UI_PREFIX: &str = "role_mgr:ui:";
pub const ROLE_MGR_MODAL_PREFIX: &str = "role_mgr:modal:";
const BUTTON_CLICK_COOLDOWN: Duration = Duration::from_secs(2);
const BUTTON_COOLDOWN_MAX_ENTRIES: usize = 4096;

#[derive(Clone)]
pub struct ButtonRoleService {
    repo: Arc<ButtonRoleRepo>,
    guilds: Arc<GuildRepo>,
    audit: Option<Arc<dyn ModAuditLogger>>,
    default_embed_color: u32,
    button_cooldown: Duration,
    button_cooldowns: Arc<Mutex<HashMap<(String, String), Instant>>>,
}

impl ButtonRoleService {
    pub fn new(
        repo: Arc<ButtonRoleRepo>,
        guilds: Arc<GuildRepo>,
        audit: Option<Arc<dyn ModAuditLogger>>,
        default_embed_color: u32,
    ) -> Self {
        Self {
            repo,
            guilds,
            audit,
            default_embed_color,
            button_cooldown: Duration::ZERO,
            button_cooldowns: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn with_button_cooldown(mut self, cooldown: Duration) -> Self {
        self.button_cooldown = cooldown;
        self
    }

    fn check_button_cooldown(&self, guild_id: &str, user_id: &str) -> bool {
        if self.button_cooldown.is_zero() {
            return true;
        }
        let now = Instant::now();
        let mut guard = self
            .button_cooldowns
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if guard.len() >= BUTTON_COOLDOWN_MAX_ENTRIES {
            guard.retain(|_, ts| now.saturating_duration_since(*ts) < self.button_cooldown);
            if guard.len() >= BUTTON_COOLDOWN_MAX_ENTRIES {
                if let Some(oldest_key) = guard
                    .iter()
                    .min_by_key(|(_, ts)| **ts)
                    .map(|(k, _)| k.clone())
                {
                    guard.remove(&oldest_key);
                }
            }
        }
        let key = (guild_id.to_string(), user_id.to_string());
        if let Some(last) = guard.get(&key) {
            if now.saturating_duration_since(*last) < self.button_cooldown {
                return false;
            }
        }
        guard.insert(key, now);
        true
    }

    pub fn repo(&self) -> &Arc<ButtonRoleRepo> {
        &self.repo
    }

    pub fn guilds(&self) -> &Arc<GuildRepo> {
        &self.guilds
    }

    pub fn default_embed_color(&self) -> u32 {
        self.default_embed_color
    }

    pub async fn check_guild_owner_only(
        &self,
        client: &dyn DiscordClient,
        guild_id: &str,
        actor_id: &str,
    ) -> Result<(), String> {
        if guild_id.is_empty() || actor_id.is_empty() {
            return Err("Only the server owner can manage button roles.".to_string());
        }
        let owner_id = client.guild_owner_id(guild_id).await.map_err(|err| {
            warn!(guild_id, actor_id, error = %err, "failed to verify server owner for button roles");
            "Failed to verify server owner. Only the server owner can manage button roles."
                .to_string()
        })?;
        if owner_id.is_empty() || actor_id != owner_id {
            return Err("Only the server owner can manage button roles.".to_string());
        }
        Ok(())
    }

    pub async fn validate_role_safe(
        &self,
        client: &dyn DiscordClient,
        guild_id: &str,
        role_id: &str,
    ) -> Result<(), String> {
        if !is_valid_snowflake(role_id) {
            return Err("Invalid role ID.".to_string());
        }
        if guild_id.is_empty() {
            return Err("Server context is required.".to_string());
        }
        if role_id == guild_id {
            return Err("Cannot assign the @everyone role.".to_string());
        }

        let role = client
            .role_info(guild_id, role_id)
            .await
            .map_err(|_| format!("Role <@&{role_id}> was not found in this server."))?;

        if role.id == guild_id {
            return Err("Cannot assign the @everyone role.".to_string());
        }
        if role.managed {
            return Err(format!(
                "Role <@&{role_id}> is managed by an integration and cannot be assigned."
            ));
        }
        if is_dangerous_role_permission(role.permissions) {
            return Err(format!(
                "Role <@&{role_id}> has privileged permissions and cannot be self-assigned or auto-assigned."
            ));
        }

        let owner_id = client.guild_owner_id(guild_id).await.map_err(|err| {
            warn!(guild_id, role_id, error = %err, "failed to verify server owner for button role");
            "Failed to verify server owner.".to_string()
        })?;

        let bot_id = client.bot_user_id();
        if bot_id.is_empty() {
            warn!(
                guild_id,
                role_id, "bot user ID is empty; refusing button role validation"
            );
            return Err("Bot identity is unavailable; cannot verify role permissions.".to_string());
        }
        let bot_perms = client
            .guild_member_permissions(guild_id, &bot_id)
            .await
            .map_err(|err| {
                warn!(guild_id, role_id, error = %err, "failed to verify bot permissions for button role");
                "Failed to verify bot permissions.".to_string()
            })?;
        if (bot_perms & Permissions::MANAGE_ROLES) != Permissions::MANAGE_ROLES
            && (bot_perms & Permissions::ADMINISTRATOR) != Permissions::ADMINISTRATOR
        {
            return Err("Bot lacks Manage Roles permission.".to_string());
        }
        if bot_id != owner_id {
            let (bot_pos, _) = client
                .member_highest_role_position(guild_id, &bot_id)
                .await
                .map_err(|err| {
                    warn!(guild_id, role_id, error = %err, "failed to verify bot role hierarchy for button role");
                    "Failed to verify bot role hierarchy.".to_string()
                })?;
            if bot_pos <= role.position {
                return Err(format!("Bot's highest role must be above <@&{role_id}>."));
            }
        }

        Ok(())
    }

    pub async fn handle_roles_command(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        let locale = Locale::from_interaction(&interaction);
        if interaction.guild_id.is_empty() {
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
        let actor_id = invoker_id(&interaction);
        if let Err(err) = self
            .check_guild_owner_only(client.as_ref(), &interaction.guild_id, &actor_id)
            .await
        {
            reply_ephemeral(client.as_ref(), &interaction, &err).await;
            return;
        }
        self.open_manage_panel(client.as_ref(), &interaction, false, "")
            .await;
    }

    pub async fn handle_public_button(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        let locale = Locale::from_interaction(&interaction);
        if interaction.guild_id.is_empty() {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "This button can only be used inside a server.",
                    "Bu buton yalnızca bir sunucu içinde kullanılabilir.",
                    "Dieser Button kann nur innerhalb eines Servers verwendet werden.",
                ),
            )
            .await;
            return;
        }

        let InteractionData::MessageComponent(ref data) = interaction.data else {
            return;
        };
        let Some((panel_id, item_id)) = parse_toggle_custom_id(&data.custom_id) else {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Invalid role button.",
                    "Geçersiz rol butonu.",
                    "Ungültiger Rollen-Button.",
                ),
            )
            .await;
            return;
        };

        let actor_id = invoker_id(&interaction);
        if !is_valid_snowflake(&actor_id) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Could not identify user.",
                    "Kullanıcı belirlenemedi.",
                    "Benutzer konnte nicht identifiziert werden.",
                ),
            )
            .await;
            return;
        }

        let guild_id = interaction.guild_id.clone();
        if !self.check_button_cooldown(&guild_id, &actor_id) {
            reply_ephemeral(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Please wait a moment before clicking role buttons again.",
                    "Rol butonlarına tekrar tıklamadan önce lütfen kısa bir süre bekleyin.",
                    "Bitte warte einen Moment, bevor du erneut auf Rollen-Buttons klickst.",
                ),
            )
            .await;
            return;
        }
        let item = match self.repo.get_item(&guild_id, panel_id, item_id).await {
            Ok(Some(it)) => it,
            Ok(None) => {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "This role button is no longer available.",
                        "Bu rol butonu artık kullanılamıyor.",
                        "Dieser Rollen-Button ist nicht mehr verfügbar.",
                    ),
                )
                .await;
                return;
            }
            Err(err) => {
                warn!(guild_id = %guild_id, panel_id, item_id, error = %err, "failed to load button role item");
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Failed to load this role button. Please try again.",
                        "Bu rol butonu yüklenemedi. Lütfen tekrar deneyin.",
                        "Dieser Rollen-Button konnte nicht geladen werden. Bitte versuche es erneut.",
                    ),
                )
                .await;
                return;
            }
        };

        if let Err(err) = self
            .validate_role_safe(client.as_ref(), &guild_id, &item.role_id)
            .await
        {
            reply_ephemeral(client.as_ref(), &interaction, &err).await;
            return;
        }

        let has_role = match client
            .member_has_role(&guild_id, &actor_id, &item.role_id)
            .await
        {
            Ok(has) => has,
            Err(err) => {
                warn!(guild_id = %guild_id, actor_id = %actor_id, role_id = %item.role_id, error = %err, "failed to check member role");
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    pick(
                        locale,
                        "Could not verify your current roles.",
                        "Mevcut rolleriniz doğrulanamadı.",
                        "Deine aktuellen Rollen konnten nicht überprüft werden.",
                    ),
                )
                .await;
                return;
            }
        };

        if !has_role {
            self.handle_toggle_on(
                client,
                interaction,
                &guild_id,
                &actor_id,
                &item.role_id,
                locale,
            )
            .await;
        } else {
            self.handle_toggle_off(
                client,
                interaction,
                &guild_id,
                &actor_id,
                &item.role_id,
                locale,
            )
            .await;
        }
    }

    async fn handle_toggle_on(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
        guild_id: &str,
        actor_id: &str,
        primary_role_id: &str,
        locale: Locale,
    ) {
        let mut added: Vec<String> = Vec::new();
        let mut skipped: Vec<String> = Vec::new();

        if let Err(err) = client
            .guild_member_role_add(guild_id, actor_id, primary_role_id)
            .await
        {
            warn!(guild_id, actor_id, role_id = primary_role_id, error = %err, "failed to grant primary button role");
            let msg = match locale {
                Locale::Tr => format!("<@&{primary_role_id}> rolü eklenemedi."),
                Locale::De => {
                    format!("Rolle <@&{primary_role_id}> konnte nicht hinzugefügt werden.")
                }
                Locale::En => format!("Failed to add role <@&{primary_role_id}>."),
            };
            reply_ephemeral(client.as_ref(), &interaction, &msg).await;
            return;
        }
        added.push(primary_role_id.to_string());

        let linked = match self
            .repo
            .resolve_linked_roles(guild_id, primary_role_id)
            .await
        {
            Ok(links) => links,
            Err(err) => {
                warn!(guild_id, role_id = primary_role_id, error = %err, "failed to resolve linked roles");
                skipped.push(
                    pick(
                        locale,
                        "linked roles (lookup error)",
                        "bağlı roller (arama hatası)",
                        "verknüpfte Rollen (Abfragefehler)",
                    )
                    .to_string(),
                );
                Vec::new()
            }
        };

        let held_roles: Option<HashSet<&str>> = interaction
            .member
            .as_ref()
            .map(|m| m.roles.iter().map(String::as_str).collect());

        let mut seen = HashSet::new();
        seen.insert(primary_role_id.to_string());

        for link in linked {
            let target_id = link.target_role_id;
            if !seen.insert(target_id.clone()) {
                continue;
            }
            if held_roles
                .as_ref()
                .is_some_and(|roles| roles.contains(target_id.as_str()))
            {
                continue;
            }
            if let Err(reason) = self
                .validate_role_safe(client.as_ref(), guild_id, &target_id)
                .await
            {
                warn!(guild_id, actor_id, role_id = %target_id, reason = %reason, "skipping unsafe linked role");
                skipped.push(format!("<@&{target_id}> ({reason})"));
                continue;
            }
            match client
                .guild_member_role_add(guild_id, actor_id, &target_id)
                .await
            {
                Ok(()) => added.push(target_id),
                Err(err) => {
                    warn!(guild_id, actor_id, role_id = %target_id, error = %err, "failed to grant linked role");
                    skipped.push(format!(
                        "<@&{target_id}> ({})",
                        pick(locale, "error", "hata", "Fehler")
                    ));
                }
            }
        }

        self.log_role_change(
            client.clone(),
            guild_id,
            actor_id,
            "button_role_add",
            &added,
        )
        .await;

        let added_mentions = format_mentions(&added);
        let mut msg = match locale {
            Locale::Tr => format!("✅ Roller eklendi: {added_mentions}"),
            Locale::De => format!("✅ Rollen hinzugefügt: {added_mentions}"),
            Locale::En => format!("✅ Added roles: {added_mentions}"),
        };
        if !skipped.is_empty() {
            let skipped_text = skipped.join(", ");
            msg.push_str(&match locale {
                Locale::Tr => format!("\n⚠️ Atlandı: {skipped_text}"),
                Locale::De => format!("\n⚠️ Übersprungen: {skipped_text}"),
                Locale::En => format!("\n⚠️ Skipped: {skipped_text}"),
            });
        }
        reply_ephemeral(client.as_ref(), &interaction, &msg).await;
    }

    async fn handle_toggle_off(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
        guild_id: &str,
        actor_id: &str,
        primary_role_id: &str,
        locale: Locale,
    ) {
        let mut removed: Vec<String> = Vec::new();
        let mut skipped: Vec<String> = Vec::new();

        if let Err(err) = client
            .guild_member_role_remove(guild_id, actor_id, primary_role_id)
            .await
        {
            warn!(guild_id, actor_id, role_id = primary_role_id, error = %err, "failed to remove primary button role");
            let msg = match locale {
                Locale::Tr => format!("<@&{primary_role_id}> rolü kaldırılamadı."),
                Locale::De => format!("Rolle <@&{primary_role_id}> konnte nicht entfernt werden."),
                Locale::En => format!("Failed to remove role <@&{primary_role_id}>."),
            };
            reply_ephemeral(client.as_ref(), &interaction, &msg).await;
            return;
        }
        removed.push(primary_role_id.to_string());

        let member_roles: Option<HashSet<&str>> = interaction
            .member
            .as_ref()
            .map(|m| m.roles.iter().map(String::as_str).collect());

        let remaining_held: Vec<String> = interaction
            .member
            .as_ref()
            .map(|m| {
                m.roles
                    .iter()
                    .filter(|r| r.as_str() != primary_role_id)
                    .cloned()
                    .collect()
            })
            .unwrap_or_default();

        let to_remove = match self
            .repo
            .linked_targets_for_removal(guild_id, primary_role_id, &remaining_held)
            .await
        {
            Ok(targets) => targets,
            Err(err) => {
                warn!(guild_id, role_id = primary_role_id, error = %err, "failed to resolve linked roles for removal");
                Vec::new()
            }
        };

        for target_id in to_remove {
            if member_roles
                .as_ref()
                .is_some_and(|roles| !roles.contains(target_id.as_str()))
            {
                continue;
            }
            if let Err(reason) = self
                .validate_role_safe(client.as_ref(), guild_id, &target_id)
                .await
            {
                warn!(guild_id, actor_id, role_id = %target_id, reason = %reason, "skipping unsafe linked role removal");
                skipped.push(format!("<@&{target_id}> ({reason})"));
                continue;
            }
            match client
                .guild_member_role_remove(guild_id, actor_id, &target_id)
                .await
            {
                Ok(()) => removed.push(target_id),
                Err(err) => {
                    warn!(guild_id, actor_id, role_id = %target_id, error = %err, "failed to remove linked role");
                    skipped.push(format!(
                        "<@&{target_id}> ({})",
                        pick(locale, "error", "hata", "Fehler")
                    ));
                }
            }
        }

        self.log_role_change(
            client.clone(),
            guild_id,
            actor_id,
            "button_role_remove",
            &removed,
        )
        .await;

        let removed_mentions = format_mentions(&removed);
        let mut msg = match locale {
            Locale::Tr => format!("✅ Roller kaldırıldı: {removed_mentions}"),
            Locale::De => format!("✅ Rollen entfernt: {removed_mentions}"),
            Locale::En => format!("✅ Removed roles: {removed_mentions}"),
        };
        if !skipped.is_empty() {
            let skipped_text = skipped.join(", ");
            msg.push_str(&match locale {
                Locale::Tr => format!("\n⚠️ Atlandı: {skipped_text}"),
                Locale::De => format!("\n⚠️ Übersprungen: {skipped_text}"),
                Locale::En => format!("\n⚠️ Skipped: {skipped_text}"),
            });
        }
        reply_ephemeral(client.as_ref(), &interaction, &msg).await;
    }

    async fn log_role_change(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        actor_id: &str,
        action: &str,
        role_ids: &[String],
    ) {
        let Some(logger) = self.audit.as_ref() else {
            return;
        };
        logger
            .log_bot_action(
                client,
                ModAuditEntry {
                    guild_id: guild_id.to_string(),
                    event_type: "button_role".to_string(),
                    action: action.to_string(),
                    target_id: actor_id.to_string(),
                    moderator_id: "self".to_string(),
                    reason: "Button role toggle".to_string(),
                    details: role_ids.join(","),
                },
            )
            .await;
    }
}

pub fn parse_toggle_custom_id(custom_id: &str) -> Option<(i64, i64)> {
    let rest = custom_id.strip_prefix(ROLE_BTN_TOGGLE_PREFIX)?;
    let (panel_str, item_str) = rest.split_once(':')?;
    let panel_id = panel_str.parse::<i64>().ok()?;
    let item_id = item_str.parse::<i64>().ok()?;
    if panel_id <= 0 || item_id <= 0 {
        return None;
    }
    Some((panel_id, item_id))
}

fn format_mentions(role_ids: &[String]) -> String {
    role_ids
        .iter()
        .map(|id| format!("<@&{id}>"))
        .collect::<Vec<_>>()
        .join(", ")
}

pub fn roles_command_def() -> CommandDef {
    CommandDef {
        name: "roles".to_string(),
        description: "Configure self-assignable button roles and linked roles (server owner only)"
            .to_string(),
        description_localizations: tr_de_loc(
            "Kendi kendine atanabilen buton rollerini ve bağlı rolleri yapılandır (yalnızca sunucu sahibi)",
            "Selbst zuweisbare Rollen-Buttons und verknüpfte Rollen konfigurieren (nur Serverbesitzer)",
        ),
        default_member_permissions: Some(Permissions::MANAGE_GUILD),
        dm_permission: Some(false),
        contexts: Some(vec![InteractionContextType::Guild]),
        ..Default::default()
    }
}

pub fn register(
    router: &Router,
    repo: Arc<ButtonRoleRepo>,
    guilds: Arc<GuildRepo>,
    audit: Option<Arc<dyn ModAuditLogger>>,
    default_embed_color: u32,
) -> Arc<ButtonRoleService> {
    register_with_cooldown(
        router,
        repo,
        guilds,
        audit,
        default_embed_color,
        BUTTON_CLICK_COOLDOWN,
    )
}

pub fn register_with_cooldown(
    router: &Router,
    repo: Arc<ButtonRoleRepo>,
    guilds: Arc<GuildRepo>,
    audit: Option<Arc<dyn ModAuditLogger>>,
    default_embed_color: u32,
    button_cooldown: Duration,
) -> Arc<ButtonRoleService> {
    let svc = Arc::new(
        ButtonRoleService::new(repo, guilds, audit, default_embed_color)
            .with_button_cooldown(button_cooldown),
    );

    let svc_cmd = svc.clone();
    router.register_command(roles_command_def(), 0, move |client, interaction| {
        let s = svc_cmd.clone();
        Box::pin(async move { s.handle_roles_command(client, interaction).await })
    });

    let svc_btn = svc.clone();
    router.register_component_with_perm(
        ROLE_BTN_TOGGLE_PREFIX,
        0,
        true,
        move |client, interaction| {
            let s = svc_btn.clone();
            Box::pin(async move { s.handle_public_button(client, interaction).await })
        },
    );

    let svc_ui = svc.clone();
    router.register_component_with_perm(ROLE_MGR_UI_PREFIX, 0, true, move |client, interaction| {
        let s = svc_ui.clone();
        Box::pin(async move { s.handle_manager_component(client, interaction).await })
    });

    let svc_modal = svc.clone();
    router.register_modal_with_perm(
        ROLE_MGR_MODAL_PREFIX,
        0,
        true,
        move |client, interaction| {
            let s = svc_modal.clone();
            Box::pin(async move { s.handle_manager_modal(client, interaction).await })
        },
    );

    svc
}
