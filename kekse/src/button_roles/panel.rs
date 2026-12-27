use std::collections::HashMap;
use std::sync::Arc;

use tracing::warn;

use crate::bot::embed::{parse_hex_color, sanitize_embed_bounds, status_badge};
use crate::bot::{
    apply_guild_theme, invoker_id, reply_ephemeral, truncate_runes, ActionRow, ButtonStyle,
    ChannelType, Component, DiscordClient, Embed, EmbedField, GuildRoleSpec, Interaction,
    InteractionData, InteractionResponse, InteractionResponseData, InteractionResponseType,
    MessageSend, SelectMenuKind, SelectOption, TextInputStyle, EPHEMERAL_FLAG,
};
use crate::i18n::{pick, Locale};
use crate::store::{
    ButtonRoleItem, ButtonRolePanel, ButtonRoleStyle, NewButtonRoleItem, NewButtonRolePanel,
    RoleLink, StoreError, MAX_BUTTONS_PER_PANEL, MAX_PANELS_PER_GUILD, MAX_ROLE_LINKS_PER_GUILD,
};

use super::{ButtonRoleService, ROLE_BTN_TOGGLE_PREFIX, ROLE_MGR_MODAL_PREFIX, ROLE_MGR_UI_PREFIX};

const BACK_TO_SETTINGS_ID: &str = "settings_ui:nav:overview";

const DEFAULT_COLOR_ROLES: &[(&str, &str, &str, u32)] = &[
    ("Red", "Kırmızı", "Rot", 0xE74C3C),
    ("Orange", "Turuncu", "Orange", 0xE67E22),
    ("Yellow", "Sarı", "Gelb", 0xF1C40F),
    ("Green", "Yeşil", "Grün", 0x2ECC71),
    ("Teal", "Turkuaz", "Türkis", 0x1ABC9C),
    ("Blue", "Mavi", "Blau", 0x3498DB),
    ("Indigo", "İndigo", "Indigo", 0x5865F2),
    ("Purple", "Mor", "Lila", 0x9B59B6),
    ("Pink", "Pembe", "Rosa", 0xE91E63),
    ("White", "Beyaz", "Weiß", 0xECF0F1),
];

impl ButtonRoleService {
    /// Open or refresh the interactive Button Roles Manager panel (Overview view).
    pub async fn open_manage_panel(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        update: bool,
        notice: &str,
    ) {
        let locale = Locale::from_interaction(interaction);
        let actor_id = invoker_id(interaction);
        if let Err(err) = self
            .check_guild_owner_only(client, &interaction.guild_id, &actor_id)
            .await
        {
            reply_ephemeral(client, interaction, &err).await;
            return;
        }

        let panels = match self.repo.list_panels(&interaction.guild_id).await {
            Ok(list) => list,
            Err(err) => {
                let msg = user_store_error(locale, "list_panels", &err);
                reply_ephemeral(client, interaction, &msg).await;
                return;
            }
        };

        let links = self
            .repo
            .list_links(&interaction.guild_id)
            .await
            .unwrap_or_default();

        let theme = self
            .guilds
            .get(&interaction.guild_id)
            .await
            .unwrap_or_default();

        let mut desc = String::new();
        if !notice.trim().is_empty() {
            desc.push_str(&format!("> {}\n\n", notice.trim()));
        }

        if panels.is_empty() {
            desc.push_str(pick(
                locale,
                "⚪ No panels configured\n",
                "⚪ Yapılandırılmış panel yok\n",
                "⚪ Keine Panels konfiguriert\n",
            ));
            desc.push_str(pick(
                locale,
                "Click **New Panel** to create your first self-assignable role embed, or **Linked Roles** to configure automatic role grants.",
                "İlk rol atama embed'inizi oluşturmak için **Yeni Panel**'e veya otomatik rol bağlantıları için **Bağlı Roller**'e tıklayın.",
                "Klicke auf **Neues Panel**, um dein erstes Rollen-Embed zu erstellen, oder auf **Verknüpfte Rollen**.",
            ));
        } else {
            let pcount = panels.len();
            let lcount = links.len();
            match locale {
                Locale::En => desc.push_str(&format!(
                    "🟢 {pcount} {} • {lcount} {}\n",
                    if pcount == 1 { "panel" } else { "panels" },
                    if lcount == 1 {
                        "linked role"
                    } else {
                        "linked roles"
                    }
                )),
                Locale::Tr => desc.push_str(&format!("🟢 {pcount} panel • {lcount} bağlı rol\n")),
                Locale::De => desc.push_str(&format!(
                    "🟢 {pcount} {} • {lcount} {}\n",
                    if pcount == 1 { "Panel" } else { "Panels" },
                    if lcount == 1 {
                        "verknüpfte Rolle"
                    } else {
                        "verknüpfte Rollen"
                    }
                )),
            }
            desc.push_str(pick(
                locale,
                "Select a panel below to edit its embed, manage buttons, or publish it to a channel.",
                "Embed'i düzenlemek, butonları yönetmek veya bir kanala yayınlamak için aşağıdan bir panel seçin.",
                "Wähle unten ein Panel aus, um das Embed zu bearbeiten, Buttons zu verwalten oder es zu veröffentlichen.",
            ));
        }

        let mut fields = Vec::new();
        let mut options = Vec::new();
        for panel in panels.iter().take(MAX_PANELS_PER_GUILD) {
            let item_count = self
                .repo
                .list_items(&interaction.guild_id, panel.id)
                .await
                .map(|items| items.len())
                .unwrap_or(0);

            let status = if !panel.channel_id.is_empty() && !panel.message_id.is_empty() {
                format!("🟢 <#{}>", panel.channel_id)
            } else {
                pick(locale, "⚪ Draft", "⚪ Taslak", "⚪ Entwurf").to_string()
            };

            let buttons_label = match locale {
                Locale::En => format!(
                    "{item_count} {}",
                    if item_count == 1 { "button" } else { "buttons" }
                ),
                Locale::Tr => format!("{item_count} buton"),
                Locale::De => format!(
                    "{item_count} {}",
                    if item_count == 1 { "Button" } else { "Buttons" }
                ),
            };

            fields.push(EmbedField {
                name: truncate_runes(&panel.title, 256),
                value: format!("`{}` • {status} • {buttons_label}", panel.slug),
                inline: false,
            });

            options.push(SelectOption {
                label: truncate_runes(&panel.title, 100),
                value: panel.id.to_string(),
                description: truncate_runes(&format!("{} • {}", panel.slug, buttons_label), 100),
                default: false,
            });
        }

        let mut embed = Embed {
            title: pick(
                locale,
                "Button Roles — Manager",
                "Buton Rolleri — Yönetici",
                "Rollen-Buttons — Manager",
            )
            .to_string(),
            description: desc,
            fields,
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &theme.embed_color,
            &theme.embed_footer,
            self.default_embed_color,
        );
        sanitize_embed_bounds(&mut embed);

        let mut components = Vec::new();
        if !options.is_empty() {
            components.push(ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::String,
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}panel:select"),
                    placeholder: pick(
                        locale,
                        "Select a panel to manage…",
                        "Yönetmek için bir panel seçin…",
                        "Wähle ein Panel zum Verwalten…",
                    )
                    .to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options,
                    channel_types: Vec::new(),
                    disabled: false,
                }],
            });
        }

        components.push(ActionRow {
            components: vec![
                Component::Button {
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}panel:new"),
                    label: pick(locale, "New Panel", "Yeni Panel", "Neues Panel").to_string(),
                    style: ButtonStyle::Success,
                    disabled: panels.len() >= MAX_PANELS_PER_GUILD,
                    url: None,
                },
                Component::Button {
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}preset:colors"),
                    label: pick(locale, "Color Roles", "Renk Rolleri", "Farbrollen").to_string(),
                    style: ButtonStyle::Primary,
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}nav:links"),
                    label: pick(locale, "Linked Roles", "Bağlı Roller", "Verknüpfte Rollen")
                        .to_string(),
                    style: ButtonStyle::Secondary,
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    custom_id: BACK_TO_SETTINGS_ID.to_string(),
                    label: pick(locale, "Back", "Geri", "Zurück").to_string(),
                    style: ButtonStyle::Secondary,
                    disabled: false,
                    url: None,
                },
            ],
        });

        respond_panel(client, interaction, update, embed, components).await;
    }

    pub async fn handle_manager_component(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        let locale = Locale::from_interaction(&interaction);
        let actor_id = invoker_id(&interaction);
        if let Err(err) = self
            .check_guild_owner_only(client.as_ref(), &interaction.guild_id, &actor_id)
            .await
        {
            reply_ephemeral(client.as_ref(), &interaction, &err).await;
            return;
        }

        let InteractionData::MessageComponent(ref data) = interaction.data else {
            return;
        };
        let Some(action) = data.custom_id.strip_prefix(ROLE_MGR_UI_PREFIX) else {
            return;
        };
        let guild_id = interaction.guild_id.clone();

        if action == "nav:overview" {
            self.open_manage_panel(client.as_ref(), &interaction, true, "")
                .await;
            return;
        }
        if action == "nav:links" {
            self.render_links_view(client.as_ref(), &interaction, 0, true, "")
                .await;
            return;
        }
        if action == "preset:colors" {
            self.seed_color_roles_panel(client.as_ref(), &interaction)
                .await;
            return;
        }
        if let Some(page_str) = action.strip_prefix("link:page:") {
            let Ok(page) = page_str.parse::<usize>() else {
                return;
            };
            self.render_links_view(client.as_ref(), &interaction, page, true, "")
                .await;
            return;
        }
        if action == "panel:new" {
            show_panel_modal(
                client.as_ref(),
                &interaction,
                locale,
                format!("{ROLE_MGR_MODAL_PREFIX}panel:create"),
                None,
            )
            .await;
            return;
        }
        if let Some(id_str) = action.strip_prefix("panel:open:") {
            let Ok(panel_id) = id_str.parse::<i64>() else {
                return;
            };
            self.render_panel_detail(client.as_ref(), &interaction, panel_id, true, "")
                .await;
            return;
        }
        if action == "panel:select" {
            let Some(panel_id) = data.values.first().and_then(|v| v.parse::<i64>().ok()) else {
                reply_ephemeral(client.as_ref(), &interaction, "Invalid panel selection.").await;
                return;
            };
            self.render_panel_detail(client.as_ref(), &interaction, panel_id, true, "")
                .await;
            return;
        }
        if let Some(id_str) = action.strip_prefix("panel:edit:") {
            let Ok(panel_id) = id_str.parse::<i64>() else {
                return;
            };
            match self.repo.get_panel_by_id(&guild_id, panel_id).await {
                Ok(Some(panel)) => {
                    show_panel_modal(
                        client.as_ref(),
                        &interaction,
                        locale,
                        format!("{ROLE_MGR_MODAL_PREFIX}panel:edit:{panel_id}"),
                        Some(&panel),
                    )
                    .await;
                }
                _ => {
                    self.open_manage_panel(
                        client.as_ref(),
                        &interaction,
                        true,
                        pick(
                            locale,
                            "Panel not found.",
                            "Panel bulunamadı.",
                            "Panel nicht gefunden.",
                        ),
                    )
                    .await;
                }
            }
            return;
        }
        if let Some(id_str) = action.strip_prefix("panel:delete:") {
            let Ok(panel_id) = id_str.parse::<i64>() else {
                return;
            };
            match self.repo.delete_panel(&guild_id, panel_id).await {
                Ok(true) => {
                    self.open_manage_panel(
                        client.as_ref(),
                        &interaction,
                        true,
                        pick(
                            locale,
                            "Panel deleted.",
                            "Panel silindi.",
                            "Panel gelöscht.",
                        ),
                    )
                    .await;
                }
                Ok(false) => {
                    self.open_manage_panel(
                        client.as_ref(),
                        &interaction,
                        true,
                        pick(
                            locale,
                            "Panel not found.",
                            "Panel bulunamadı.",
                            "Panel nicht gefunden.",
                        ),
                    )
                    .await;
                }
                Err(err) => {
                    let msg = user_store_error(locale, "delete_panel", &err);
                    reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                }
            }
            return;
        }
        if let Some(id_str) = action.strip_prefix("panel:publish_pick:") {
            let Ok(panel_id) = id_str.parse::<i64>() else {
                return;
            };
            self.render_publish_channel_picker(client.as_ref(), &interaction, panel_id)
                .await;
            return;
        }
        if let Some(id_str) = action.strip_prefix("panel:publish_ch:") {
            let Ok(panel_id) = id_str.parse::<i64>() else {
                return;
            };
            let Some(channel_id) = data.values.first() else {
                reply_ephemeral(client.as_ref(), &interaction, "Please select a channel.").await;
                return;
            };
            self.publish_panel_to_channel(client.as_ref(), &interaction, panel_id, channel_id)
                .await;
            return;
        }
        if let Some(id_str) = action.strip_prefix("btn:add_pick:") {
            let Ok(panel_id) = id_str.parse::<i64>() else {
                return;
            };
            self.render_add_button_role_picker(client.as_ref(), &interaction, panel_id)
                .await;
            return;
        }
        if let Some(id_str) = action.strip_prefix("btn:add_role:") {
            let Ok(panel_id) = id_str.parse::<i64>() else {
                return;
            };
            let Some(role_id) = data.values.first() else {
                reply_ephemeral(client.as_ref(), &interaction, "Please select a role.").await;
                return;
            };
            if let Err(err) = self
                .validate_role_safe(client.as_ref(), &guild_id, role_id)
                .await
            {
                reply_ephemeral(client.as_ref(), &interaction, &err).await;
                return;
            }
            show_button_modal(
                client.as_ref(),
                &interaction,
                locale,
                format!("{ROLE_MGR_MODAL_PREFIX}btn:add:{panel_id}:{role_id}"),
                None,
            )
            .await;
            return;
        }
        if let Some(id_str) = action.strip_prefix("btn:select:") {
            let Ok(panel_id) = id_str.parse::<i64>() else {
                return;
            };
            let Some(item_id) = data.values.first().and_then(|v| v.parse::<i64>().ok()) else {
                reply_ephemeral(client.as_ref(), &interaction, "Invalid button selection.").await;
                return;
            };
            self.render_button_detail(client.as_ref(), &interaction, panel_id, item_id, true, "")
                .await;
            return;
        }
        if let Some(rest) = action.strip_prefix("btn:edit:") {
            let Some((p_str, i_str)) = rest.split_once(':') else {
                return;
            };
            let (Ok(panel_id), Ok(item_id)) = (p_str.parse::<i64>(), i_str.parse::<i64>()) else {
                return;
            };
            match self.repo.get_item(&guild_id, panel_id, item_id).await {
                Ok(Some(item)) => {
                    show_button_modal(
                        client.as_ref(),
                        &interaction,
                        locale,
                        format!("{ROLE_MGR_MODAL_PREFIX}btn:edit:{panel_id}:{item_id}"),
                        Some(&item),
                    )
                    .await;
                }
                _ => {
                    self.render_panel_detail(
                        client.as_ref(),
                        &interaction,
                        panel_id,
                        true,
                        pick(
                            locale,
                            "Button not found.",
                            "Buton bulunamadı.",
                            "Button nicht gefunden.",
                        ),
                    )
                    .await;
                }
            }
            return;
        }
        if let Some(rest) = action.strip_prefix("btn:delete:") {
            let Some((p_str, i_str)) = rest.split_once(':') else {
                return;
            };
            let (Ok(panel_id), Ok(item_id)) = (p_str.parse::<i64>(), i_str.parse::<i64>()) else {
                return;
            };
            match self.repo.delete_item(&guild_id, panel_id, item_id).await {
                Ok(_) => {
                    self.render_panel_detail(
                        client.as_ref(),
                        &interaction,
                        panel_id,
                        true,
                        pick(
                            locale,
                            "Button removed.",
                            "Buton kaldırıldı.",
                            "Button entfernt.",
                        ),
                    )
                    .await;
                }
                Err(err) => {
                    let msg = user_store_error(locale, "delete_item", &err);
                    reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                }
            }
            return;
        }
        if action == "link:select" {
            let Some(link_id) = data.values.first().and_then(|v| v.parse::<i64>().ok()) else {
                reply_ephemeral(client.as_ref(), &interaction, "Invalid link selection.").await;
                return;
            };
            self.render_link_detail(client.as_ref(), &interaction, link_id, true, "")
                .await;
            return;
        }
        if action == "link:add_src" {
            self.render_link_source_picker(client.as_ref(), &interaction)
                .await;
            return;
        }
        if action == "link:src_role" {
            let Some(source_role_id) = data.values.first() else {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    "Please select a source role.",
                )
                .await;
                return;
            };
            if let Err(err) = self
                .validate_role_safe(client.as_ref(), &guild_id, source_role_id)
                .await
            {
                reply_ephemeral(client.as_ref(), &interaction, &err).await;
                return;
            }
            self.render_link_target_picker(client.as_ref(), &interaction, source_role_id)
                .await;
            return;
        }
        if let Some(source_role_id) = action.strip_prefix("link:tgt_role:") {
            let Some(target_role_id) = data.values.first() else {
                reply_ephemeral(
                    client.as_ref(),
                    &interaction,
                    "Please select a target role.",
                )
                .await;
                return;
            };
            if let Err(err) = self
                .validate_role_safe(client.as_ref(), &guild_id, source_role_id)
                .await
            {
                reply_ephemeral(client.as_ref(), &interaction, &err).await;
                return;
            }
            if let Err(err) = self
                .validate_role_safe(client.as_ref(), &guild_id, target_role_id)
                .await
            {
                reply_ephemeral(client.as_ref(), &interaction, &err).await;
                return;
            }
            match self
                .repo
                .add_link(&guild_id, source_role_id, target_role_id, false)
                .await
            {
                Ok(_) => {
                    self.render_links_view(
                        client.as_ref(),
                        &interaction,
                        0,
                        true,
                        &format!("Linked <@&{source_role_id}> → <@&{target_role_id}>."),
                    )
                    .await;
                }
                Err(err) => {
                    let msg = user_store_error(locale, "add_link", &err);
                    reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                }
            }
            return;
        }
        if let Some(id_str) = action.strip_prefix("link:toggle_sync:") {
            let Ok(link_id) = id_str.parse::<i64>() else {
                return;
            };
            let current = match self.repo.get_link(&guild_id, link_id).await {
                Ok(Some(l)) => l,
                _ => {
                    self.render_links_view(
                        client.as_ref(),
                        &interaction,
                        0,
                        true,
                        pick(
                            locale,
                            "Link not found.",
                            "Bağlantı bulunamadı.",
                            "Verknüpfung nicht gefunden.",
                        ),
                    )
                    .await;
                    return;
                }
            };
            let next_sync = !current.sync_remove;
            match self
                .repo
                .set_link_sync_remove(&guild_id, link_id, next_sync)
                .await
            {
                Ok(_) => {
                    let note = if next_sync {
                        pick(
                            locale,
                            "Sync remove enabled.",
                            "Senkronize kaldırma açıldı.",
                            "Synchrones Entfernen aktiviert.",
                        )
                    } else {
                        pick(
                            locale,
                            "Auto-grant only enabled.",
                            "Yalnızca otomatik verme açıldı.",
                            "Nur automatisches Vergeben aktiviert.",
                        )
                    };
                    self.render_link_detail(client.as_ref(), &interaction, link_id, true, note)
                        .await;
                }
                Err(err) => {
                    let msg = user_store_error(locale, "set_link_sync_remove", &err);
                    reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                }
            }
            return;
        }
        if let Some(id_str) = action.strip_prefix("link:delete:") {
            let Ok(link_id) = id_str.parse::<i64>() else {
                return;
            };
            match self.repo.delete_link(&guild_id, link_id).await {
                Ok(_) => {
                    self.render_links_view(
                        client.as_ref(),
                        &interaction,
                        0,
                        true,
                        pick(
                            locale,
                            "Link deleted.",
                            "Bağlantı silindi.",
                            "Verknüpfung gelöscht.",
                        ),
                    )
                    .await;
                }
                Err(err) => {
                    let msg = user_store_error(locale, "delete_link", &err);
                    reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                }
            }
        }
    }

    pub async fn handle_manager_modal(
        &self,
        client: Arc<dyn DiscordClient>,
        interaction: Interaction,
    ) {
        let locale = Locale::from_interaction(&interaction);
        let actor_id = invoker_id(&interaction);
        if let Err(err) = self
            .check_guild_owner_only(client.as_ref(), &interaction.guild_id, &actor_id)
            .await
        {
            reply_ephemeral(client.as_ref(), &interaction, &err).await;
            return;
        }

        let InteractionData::ModalSubmit(ref data) = interaction.data else {
            return;
        };
        let Some(action) = data.custom_id.strip_prefix(ROLE_MGR_MODAL_PREFIX) else {
            return;
        };
        let guild_id = interaction.guild_id.clone();

        if action == "panel:create" {
            let slug = data.get_value("slug").unwrap_or("").trim().to_string();
            let title = data.get_value("title").unwrap_or("").trim().to_string();
            let description = data
                .get_value("description")
                .unwrap_or("")
                .trim()
                .to_string();
            let color_raw = data.get_value("color").unwrap_or("").trim().to_string();
            if let Err(err) = parse_hex_color(&color_raw, self.default_embed_color) {
                reply_ephemeral(client.as_ref(), &interaction, &err.to_string()).await;
                return;
            }
            match self
                .repo
                .create_panel(NewButtonRolePanel {
                    guild_id: guild_id.clone(),
                    slug,
                    title,
                    description,
                    color_hex: color_raw,
                    created_by: actor_id,
                })
                .await
            {
                Ok(panel) => {
                    self.render_panel_detail(
                        client.as_ref(),
                        &interaction,
                        panel.id,
                        false,
                        pick(
                            locale,
                            "Panel created.",
                            "Panel oluşturuldu.",
                            "Panel erstellt.",
                        ),
                    )
                    .await;
                }
                Err(err) => {
                    let msg = user_store_error(locale, "create_panel", &err);
                    reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                }
            }
            return;
        }

        if let Some(id_str) = action.strip_prefix("panel:edit:") {
            let Ok(panel_id) = id_str.parse::<i64>() else {
                return;
            };
            let title = data.get_value("title").unwrap_or("").trim().to_string();
            let description = data
                .get_value("description")
                .unwrap_or("")
                .trim()
                .to_string();
            let color_raw = data.get_value("color").unwrap_or("").trim().to_string();
            if let Err(err) = parse_hex_color(&color_raw, self.default_embed_color) {
                reply_ephemeral(client.as_ref(), &interaction, &err.to_string()).await;
                return;
            }
            match self
                .repo
                .update_panel_embed(&guild_id, panel_id, &title, &description, &color_raw)
                .await
            {
                Ok(_) => {
                    self.render_panel_detail(
                        client.as_ref(),
                        &interaction,
                        panel_id,
                        true,
                        pick(
                            locale,
                            "Panel embed updated.",
                            "Panel embed'i güncellendi.",
                            "Panel-Embed aktualisiert.",
                        ),
                    )
                    .await;
                }
                Err(err) => {
                    let msg = user_store_error(locale, "update_panel_embed", &err);
                    reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                }
            }
            return;
        }

        if let Some(rest) = action.strip_prefix("btn:add:") {
            let Some((p_str, role_id)) = rest.split_once(':') else {
                return;
            };
            let Ok(panel_id) = p_str.parse::<i64>() else {
                return;
            };
            if let Err(err) = self
                .validate_role_safe(client.as_ref(), &guild_id, role_id)
                .await
            {
                reply_ephemeral(client.as_ref(), &interaction, &err).await;
                return;
            }
            let label = data.get_value("label").unwrap_or("").trim().to_string();
            let style_raw = data.get_value("style").unwrap_or("primary");
            let style = ButtonRoleStyle::parse(style_raw).unwrap_or(ButtonRoleStyle::Primary);
            match self
                .repo
                .add_item(NewButtonRoleItem {
                    panel_id,
                    guild_id,
                    role_id: role_id.to_string(),
                    label,
                    style,
                })
                .await
            {
                Ok(_) => {
                    self.render_panel_detail(
                        client.as_ref(),
                        &interaction,
                        panel_id,
                        true,
                        pick(
                            locale,
                            "Button added.",
                            "Buton eklendi.",
                            "Button hinzugefügt.",
                        ),
                    )
                    .await;
                }
                Err(err) => {
                    let msg = user_store_error(locale, "add_item", &err);
                    reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                }
            }
            return;
        }

        if let Some(rest) = action.strip_prefix("btn:edit:") {
            let Some((p_str, i_str)) = rest.split_once(':') else {
                return;
            };
            let (Ok(panel_id), Ok(item_id)) = (p_str.parse::<i64>(), i_str.parse::<i64>()) else {
                return;
            };
            let label = data.get_value("label").unwrap_or("").trim().to_string();
            let style_raw = data.get_value("style").unwrap_or("primary");
            let style = ButtonRoleStyle::parse(style_raw).unwrap_or(ButtonRoleStyle::Primary);
            match self
                .repo
                .update_item(&guild_id, panel_id, item_id, &label, style)
                .await
            {
                Ok(_) => {
                    self.render_button_detail(
                        client.as_ref(),
                        &interaction,
                        panel_id,
                        item_id,
                        true,
                        pick(
                            locale,
                            "Button updated.",
                            "Buton güncellendi.",
                            "Button aktualisiert.",
                        ),
                    )
                    .await;
                }
                Err(err) => {
                    let msg = user_store_error(locale, "update_item", &err);
                    reply_ephemeral(client.as_ref(), &interaction, &msg).await;
                }
            }
        }
    }

    /// Build the public embed + ActionRow buttons message for a role panel.
    pub async fn build_public_panel_message(
        &self,
        guild_id: &str,
        panel: &ButtonRolePanel,
        items: &[ButtonRoleItem],
        links: &[RoleLink],
    ) -> Result<MessageSend, StoreError> {
        let theme = self.guilds.get(guild_id).await.unwrap_or_default();

        let mut links_by_source: HashMap<&str, Vec<&str>> = HashMap::new();
        for link in links {
            links_by_source
                .entry(link.source_role_id.as_str())
                .or_default()
                .push(link.target_role_id.as_str());
        }

        let mut desc = panel.description.trim().to_string();
        if !items.is_empty() {
            if !desc.is_empty() {
                desc.push_str("\n\n");
            }
            for item in items.iter().take(MAX_BUTTONS_PER_PANEL) {
                desc.push_str(&format!("• **{}** — <@&{}>", item.label, item.role_id));
                if let Some(targets) = links_by_source.get(item.role_id.as_str()) {
                    let hint = targets
                        .iter()
                        .map(|t| format!("<@&{t}>"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    desc.push_str(&format!(" ↳ {hint}"));
                }
                desc.push('\n');
            }
        }

        let color_hex = if panel.color_hex.trim().is_empty() {
            theme.embed_color.as_str()
        } else {
            panel.color_hex.as_str()
        };

        let mut embed = Embed {
            title: truncate_runes(&panel.title, 256),
            description: desc.trim_end().to_string(),
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            color_hex,
            &theme.embed_footer,
            self.default_embed_color,
        );
        sanitize_embed_bounds(&mut embed);

        let mut components = Vec::new();
        let capped: Vec<&ButtonRoleItem> = items.iter().take(MAX_BUTTONS_PER_PANEL).collect();
        for chunk in capped.chunks(5) {
            let buttons = chunk
                .iter()
                .map(|item| Component::Button {
                    custom_id: format!("{ROLE_BTN_TOGGLE_PREFIX}{}:{}", panel.id, item.id),
                    label: truncate_runes(&item.label, 80),
                    style: map_button_style(item.style),
                    disabled: false,
                    url: None,
                })
                .collect();
            components.push(ActionRow {
                components: buttons,
            });
        }

        Ok(MessageSend {
            content: String::new(),
            embeds: vec![embed],
            components,
            suppress_mentions: true,
        })
    }

    async fn publish_panel_to_channel(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        panel_id: i64,
        channel_id: &str,
    ) {
        let locale = Locale::from_interaction(interaction);
        let guild_id = &interaction.guild_id;

        match client.channel_guild_id(channel_id).await {
            Ok(ch_guild) if ch_guild == *guild_id => {}
            _ => {
                reply_ephemeral(
                    client,
                    interaction,
                    pick(
                        locale,
                        "Selected channel does not belong to this server.",
                        "Seçilen kanal bu sunucuya ait değil.",
                        "Der ausgewählte Kanal gehört nicht zu diesem Server.",
                    ),
                )
                .await;
                return;
            }
        }

        let Some(panel) = self
            .repo
            .get_panel_by_id(guild_id, panel_id)
            .await
            .ok()
            .flatten()
        else {
            self.open_manage_panel(
                client,
                interaction,
                true,
                pick(
                    locale,
                    "Panel not found.",
                    "Panel bulunamadı.",
                    "Panel nicht gefunden.",
                ),
            )
            .await;
            return;
        };

        let items = match self.repo.list_items(guild_id, panel_id).await {
            Ok(list) => list,
            Err(err) => {
                let msg = user_store_error(locale, "list_items", &err);
                reply_ephemeral(client, interaction, &msg).await;
                return;
            }
        };
        if items.is_empty() {
            reply_ephemeral(
                client,
                interaction,
                pick(
                    locale,
                    "Add at least one button before publishing.",
                    "Yayınlamadan önce en az bir buton ekleyin.",
                    "Füge mindestens einen Button hinzu, bevor du veröffentlichst.",
                ),
            )
            .await;
            return;
        }
        let links = match self.repo.list_links(guild_id).await {
            Ok(list) => list,
            Err(err) => {
                let msg = user_store_error(locale, "list_links", &err);
                reply_ephemeral(client, interaction, &msg).await;
                return;
            }
        };

        let msg = match self
            .build_public_panel_message(guild_id, &panel, &items, &links)
            .await
        {
            Ok(m) => m,
            Err(err) => {
                let msg = user_store_error(locale, "build_public_panel_message", &err);
                reply_ephemeral(client, interaction, &msg).await;
                return;
            }
        };

        let message_id = if !panel.message_id.is_empty() && panel.channel_id == channel_id {
            match client
                .channel_message_edit(channel_id, &panel.message_id, msg.clone())
                .await
            {
                Ok(()) => panel.message_id.clone(),
                Err(err) if err.is_not_found() => {
                    warn!(guild_id, panel_id, channel_id, error = %err, "existing button role message not found, sending new");
                    match client
                        .channel_message_send_returning_id(channel_id, msg)
                        .await
                    {
                        Ok(id) => id,
                        Err(send_err) => {
                            warn!(guild_id, panel_id, channel_id, error = %send_err, "failed to send button role panel message");
                            reply_ephemeral(
                                client,
                                interaction,
                                pick(
                                    locale,
                                    "Failed to publish panel to the selected channel. Check bot permissions and try again.",
                                    "Panel seçilen kanala yayınlanamadı. Bot izinlerini kontrol edip tekrar deneyin.",
                                    "Panel konnte nicht im ausgewählten Kanal veröffentlicht werden. Prüfe die Bot-Berechtigungen und versuche es erneut.",
                                ),
                            )
                            .await;
                            return;
                        }
                    }
                }
                Err(err) => {
                    warn!(guild_id, panel_id, channel_id, error = %err, "failed to edit existing button role message");
                    reply_ephemeral(
                        client,
                        interaction,
                        pick(
                            locale,
                            "Failed to update the existing panel message. Please try again.",
                            "Mevcut panel mesajı güncellenemedi. Lütfen tekrar deneyin.",
                            "Die bestehende Panel-Nachricht konnte nicht aktualisiert werden. Bitte versuche es erneut.",
                        ),
                    )
                    .await;
                    return;
                }
            }
        } else {
            match client
                .channel_message_send_returning_id(channel_id, msg)
                .await
            {
                Ok(id) => id,
                Err(err) => {
                    warn!(guild_id, panel_id, channel_id, error = %err, "failed to send button role panel message");
                    reply_ephemeral(
                        client,
                        interaction,
                        pick(
                            locale,
                            "Failed to publish panel to the selected channel. Check bot permissions and try again.",
                            "Panel seçilen kanala yayınlanamadı. Bot izinlerini kontrol edip tekrar deneyin.",
                            "Panel konnte nicht im ausgewählten Kanal veröffentlicht werden. Prüfe die Bot-Berechtigungen und versuche es erneut.",
                        ),
                    )
                    .await;
                    return;
                }
            }
        };

        if let Err(err) = self
            .repo
            .set_panel_published(guild_id, panel_id, channel_id, &message_id)
            .await
        {
            let msg = user_store_error(locale, "set_panel_published", &err);
            reply_ephemeral(client, interaction, &msg).await;
            return;
        }

        self.render_panel_detail(
            client,
            interaction,
            panel_id,
            true,
            &format!("Published to <#{channel_id}>."),
        )
        .await;
    }

    async fn render_panel_detail(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        panel_id: i64,
        update: bool,
        notice: &str,
    ) {
        let locale = Locale::from_interaction(interaction);
        let guild_id = &interaction.guild_id;
        let Some(panel) = self
            .repo
            .get_panel_by_id(guild_id, panel_id)
            .await
            .ok()
            .flatten()
        else {
            self.open_manage_panel(
                client,
                interaction,
                update,
                pick(
                    locale,
                    "Panel not found.",
                    "Panel bulunamadı.",
                    "Panel nicht gefunden.",
                ),
            )
            .await;
            return;
        };

        let items = self
            .repo
            .list_items(guild_id, panel_id)
            .await
            .unwrap_or_default();
        let links = self.repo.list_links(guild_id).await.unwrap_or_default();
        let theme = self.guilds.get(guild_id).await.unwrap_or_default();

        let mut links_by_source: HashMap<&str, Vec<&str>> = HashMap::new();
        for link in &links {
            links_by_source
                .entry(link.source_role_id.as_str())
                .or_default()
                .push(link.target_role_id.as_str());
        }

        let pub_badge = if !panel.channel_id.is_empty() && !panel.message_id.is_empty() {
            format!("🟢 <#{}>", panel.channel_id)
        } else {
            pick(locale, "⚪ Draft", "⚪ Taslak", "⚪ Entwurf").to_string()
        };
        let color_display = if panel.color_hex.trim().is_empty() {
            theme.embed_color.clone()
        } else {
            panel.color_hex.clone()
        };

        let mut desc = String::new();
        if !notice.trim().is_empty() {
            desc.push_str(&format!("> {}\n\n", notice.trim()));
        }
        desc.push_str(&format!(
            "`{}` • {pub_badge} • `{}`\n",
            panel.slug,
            if color_display.is_empty() {
                format!("#{:06X}", self.default_embed_color)
            } else {
                color_display
            }
        ));
        if !panel.description.trim().is_empty() {
            desc.push_str(&format!(
                "\n{}\n",
                truncate_runes(panel.description.trim(), 600)
            ));
        }

        let mut fields = Vec::new();
        let mut options = Vec::new();
        for item in &items {
            let mut val = format!("<@&{}> • `{}`", item.role_id, item.style.as_str());
            if let Some(targets) = links_by_source.get(item.role_id.as_str()) {
                let hint = targets
                    .iter()
                    .map(|t| format!("<@&{t}>"))
                    .collect::<Vec<_>>()
                    .join(", ");
                val.push_str(&format!(" ↳ {hint}"));
            }
            fields.push(EmbedField {
                name: truncate_runes(&item.label, 256),
                value: val,
                inline: true,
            });
            options.push(SelectOption {
                label: truncate_runes(&item.label, 100),
                value: item.id.to_string(),
                description: truncate_runes(&format!("Style: {}", item.style.as_str()), 100),
                default: false,
            });
        }

        let mut embed = Embed {
            title: truncate_runes(&panel.title, 256),
            description: desc,
            fields,
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            if panel.color_hex.trim().is_empty() {
                &theme.embed_color
            } else {
                &panel.color_hex
            },
            &theme.embed_footer,
            self.default_embed_color,
        );
        sanitize_embed_bounds(&mut embed);

        let mut components = Vec::new();
        if !options.is_empty() {
            components.push(ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::String,
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}btn:select:{panel_id}"),
                    placeholder: pick(
                        locale,
                        "Select a button to edit or remove…",
                        "Düzenlemek veya kaldırmak için bir buton seçin…",
                        "Wähle einen Button zum Bearbeiten oder Entfernen…",
                    )
                    .to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options,
                    channel_types: Vec::new(),
                    disabled: false,
                }],
            });
        }

        components.push(ActionRow {
            components: vec![
                Component::Button {
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}panel:edit:{panel_id}"),
                    label: pick(locale, "Edit Embed", "Embed'i Düzenle", "Embed bearbeiten")
                        .to_string(),
                    style: ButtonStyle::Secondary,
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}btn:add_pick:{panel_id}"),
                    label: pick(locale, "Add Button", "Buton Ekle", "Button hinzufügen")
                        .to_string(),
                    style: ButtonStyle::Success,
                    disabled: items.len() >= MAX_BUTTONS_PER_PANEL,
                    url: None,
                },
                Component::Button {
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}panel:publish_pick:{panel_id}"),
                    label: pick(
                        locale,
                        "Publish / Update",
                        "Yayınla / Güncelle",
                        "Veröffentlichen / Aktualisieren",
                    )
                    .to_string(),
                    style: ButtonStyle::Primary,
                    disabled: items.is_empty(),
                    url: None,
                },
            ],
        });

        components.push(ActionRow {
            components: vec![
                Component::Button {
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}panel:delete:{panel_id}"),
                    label: pick(locale, "Delete Panel", "Paneli Sil", "Panel löschen").to_string(),
                    style: ButtonStyle::Danger,
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}nav:overview"),
                    label: pick(locale, "Back", "Geri", "Zurück").to_string(),
                    style: ButtonStyle::Secondary,
                    disabled: false,
                    url: None,
                },
            ],
        });

        respond_panel(client, interaction, update, embed, components).await;
    }

    async fn render_button_detail(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        panel_id: i64,
        item_id: i64,
        update: bool,
        notice: &str,
    ) {
        let locale = Locale::from_interaction(interaction);
        let guild_id = &interaction.guild_id;
        let Some(item) = self
            .repo
            .get_item(guild_id, panel_id, item_id)
            .await
            .ok()
            .flatten()
        else {
            self.render_panel_detail(
                client,
                interaction,
                panel_id,
                update,
                pick(
                    locale,
                    "Button not found.",
                    "Buton bulunamadı.",
                    "Button nicht gefunden.",
                ),
            )
            .await;
            return;
        };

        let theme = self.guilds.get(guild_id).await.unwrap_or_default();
        let mut desc = String::new();
        if !notice.trim().is_empty() {
            desc.push_str(&format!("> {}\n\n", notice.trim()));
        }
        desc.push_str(&format!(
            "**Role:** <@&{}>\n**Style:** `{}`",
            item.role_id,
            item.style.as_str()
        ));

        let mut embed = Embed {
            title: truncate_runes(&item.label, 256),
            description: desc,
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &theme.embed_color,
            &theme.embed_footer,
            self.default_embed_color,
        );
        sanitize_embed_bounds(&mut embed);

        let components = vec![ActionRow {
            components: vec![
                Component::Button {
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}btn:edit:{panel_id}:{item_id}"),
                    label: pick(
                        locale,
                        "Edit Label / Style",
                        "Etiket / Stil Düzenle",
                        "Label / Stil bearbeiten",
                    )
                    .to_string(),
                    style: ButtonStyle::Primary,
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}btn:delete:{panel_id}:{item_id}"),
                    label: pick(locale, "Remove Button", "Butonu Kaldır", "Button entfernen")
                        .to_string(),
                    style: ButtonStyle::Danger,
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}panel:open:{panel_id}"),
                    label: pick(locale, "Back", "Geri", "Zurück").to_string(),
                    style: ButtonStyle::Secondary,
                    disabled: false,
                    url: None,
                },
            ],
        }];

        respond_panel(client, interaction, update, embed, components).await;
    }

    async fn render_add_button_role_picker(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        panel_id: i64,
    ) {
        let locale = Locale::from_interaction(interaction);
        let theme = self
            .guilds
            .get(&interaction.guild_id)
            .await
            .unwrap_or_default();

        let mut embed = Embed {
            title: pick(
                locale,
                "Add Button — Select Role",
                "Buton Ekle — Rol Seç",
                "Button hinzufügen — Rolle wählen",
            )
            .to_string(),
            description: pick(
                locale,
                "Choose a safe, non-privileged role to attach to the new button.",
                "Yeni butona bağlamak için güvenli bir rol seçin.",
                "Wähle eine sichere Rolle für den neuen Button aus.",
            )
            .to_string(),
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &theme.embed_color,
            &theme.embed_footer,
            self.default_embed_color,
        );

        let components = vec![
            ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::Role,
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}btn:add_role:{panel_id}"),
                    placeholder: pick(
                        locale,
                        "Select a role…",
                        "Bir rol seçin…",
                        "Wähle eine Rolle…",
                    )
                    .to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options: Vec::new(),
                    channel_types: Vec::new(),
                    disabled: false,
                }],
            },
            ActionRow {
                components: vec![Component::Button {
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}panel:open:{panel_id}"),
                    label: pick(locale, "Back", "Geri", "Zurück").to_string(),
                    style: ButtonStyle::Secondary,
                    disabled: false,
                    url: None,
                }],
            },
        ];

        respond_panel(client, interaction, true, embed, components).await;
    }

    async fn render_publish_channel_picker(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        panel_id: i64,
    ) {
        let locale = Locale::from_interaction(interaction);
        let theme = self
            .guilds
            .get(&interaction.guild_id)
            .await
            .unwrap_or_default();

        let mut embed = Embed {
            title: pick(
                locale,
                "Publish Panel — Select Channel",
                "Paneli Yayınla — Kanal Seç",
                "Panel veröffentlichen — Kanal wählen",
            )
            .to_string(),
            description: pick(
                locale,
                "Choose a text channel to publish or update this button role embed.",
                "Bu buton rol embed'ini yayınlamak veya güncellemek için bir metin kanalı seçin.",
                "Wähle einen Textkanal, um dieses Rollen-Button-Embed zu veröffentlichen.",
            )
            .to_string(),
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &theme.embed_color,
            &theme.embed_footer,
            self.default_embed_color,
        );

        let components = vec![
            ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::Channel,
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}panel:publish_ch:{panel_id}"),
                    placeholder: pick(
                        locale,
                        "Select a text channel…",
                        "Bir metin kanalı seçin…",
                        "Wähle einen Textkanal…",
                    )
                    .to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options: Vec::new(),
                    channel_types: vec![ChannelType::GuildText],
                    disabled: false,
                }],
            },
            ActionRow {
                components: vec![Component::Button {
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}panel:open:{panel_id}"),
                    label: pick(locale, "Back", "Geri", "Zurück").to_string(),
                    style: ButtonStyle::Secondary,
                    disabled: false,
                    url: None,
                }],
            },
        ];

        respond_panel(client, interaction, true, embed, components).await;
    }

    async fn render_links_view(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        page: usize,
        update: bool,
        notice: &str,
    ) {
        const LINKS_PER_PAGE: usize = 25;

        let locale = Locale::from_interaction(interaction);
        let guild_id = &interaction.guild_id;
        let links = self.repo.list_links(guild_id).await.unwrap_or_default();
        let theme = self.guilds.get(guild_id).await.unwrap_or_default();

        let total = links.len();
        let total_pages = if total == 0 {
            1
        } else {
            total.div_ceil(LINKS_PER_PAGE)
        };
        let page = page.min(total_pages.saturating_sub(1));
        let start = page * LINKS_PER_PAGE;
        let end = (start + LINKS_PER_PAGE).min(total);
        let page_links = &links[start..end];

        let mut desc = String::new();
        if !notice.trim().is_empty() {
            desc.push_str(&format!("> {}\n\n", notice.trim()));
        }
        if links.is_empty() {
            desc.push_str(pick(
                locale,
                "⚪ No linked roles configured\nClick **Add Link** to automatically grant a target role whenever a member receives a source role.",
                "⚪ Yapılandırılmış bağlı rol yok\nBir üye kaynak rolü aldığında hedef rolü otomatik vermek için **Bağlantı Ekle**'ye tıklayın.",
                "⚪ Keine verknüpften Rollen konfiguriert\nKlicke auf **Verknüpfung hinzufügen**, um automatisch eine Zielrolle zu vergeben.",
            ));
        } else {
            desc.push_str(pick(
                locale,
                "Select a link below to toggle sync-remove or delete it.",
                "Senkronize kaldırmayı açıp kapatmak veya silmek için aşağıdan bir bağlantı seçin.",
                "Wähle unten eine Verknüpfung aus, um synchrones Entfernen umzuschalten oder sie zu löschen.",
            ));
            if total > LINKS_PER_PAGE {
                let first_num = start + 1;
                let page_num = page + 1;
                desc.push_str(&match locale {
                    Locale::En => format!("\n_Page {page_num}/{total_pages} — showing {first_num}–{end} of {total} links._"),
                    Locale::Tr => format!("\n_Sayfa {page_num}/{total_pages} — {total} bağlantıdan {first_num}–{end} arası gösteriliyor._"),
                    Locale::De => format!("\n_Seite {page_num}/{total_pages} — {first_num}–{end} von {total} Verknüpfungen._"),
                });
            }
        }

        let mut fields = Vec::new();
        let mut options = Vec::new();
        for link in page_links {
            let mode = if link.sync_remove {
                pick(
                    locale,
                    "Sync remove",
                    "Senkronize kaldır",
                    "Synchron entfernen",
                )
            } else {
                pick(
                    locale,
                    "Auto-grant only",
                    "Yalnızca otomatik ver",
                    "Nur automatisch vergeben",
                )
            };
            fields.push(EmbedField {
                name: format!("Link #{}", link.id),
                value: format!(
                    "<@&{}> → <@&{}> • {} ({mode})",
                    link.source_role_id,
                    link.target_role_id,
                    status_badge(link.sync_remove)
                ),
                inline: false,
            });
            options.push(SelectOption {
                label: truncate_runes(&format!("Link #{}", link.id), 100),
                value: link.id.to_string(),
                description: truncate_runes(mode, 100),
                default: false,
            });
        }

        let mut embed = Embed {
            title: pick(
                locale,
                "Button Roles — Linked Roles",
                "Buton Rolleri — Bağlı Roller",
                "Rollen-Buttons — Verknüpfte Rollen",
            )
            .to_string(),
            description: desc,
            fields,
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &theme.embed_color,
            &theme.embed_footer,
            self.default_embed_color,
        );
        sanitize_embed_bounds(&mut embed);

        let mut components = Vec::new();
        if !options.is_empty() {
            components.push(ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::String,
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}link:select"),
                    placeholder: pick(
                        locale,
                        "Select a link to manage…",
                        "Yönetmek için bir bağlantı seçin…",
                        "Wähle eine Verknüpfung zum Verwalten…",
                    )
                    .to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options,
                    channel_types: Vec::new(),
                    disabled: false,
                }],
            });
        }

        if total > LINKS_PER_PAGE {
            components.push(ActionRow {
                components: vec![
                    Component::Button {
                        custom_id: format!(
                            "{ROLE_MGR_UI_PREFIX}link:page:{}",
                            page.saturating_sub(1)
                        ),
                        label: pick(locale, "Previous", "Önceki", "Zurück").to_string(),
                        style: ButtonStyle::Secondary,
                        disabled: page == 0,
                        url: None,
                    },
                    Component::Button {
                        custom_id: format!("{ROLE_MGR_UI_PREFIX}link:page:{}", page + 1),
                        label: pick(locale, "Next", "Sonraki", "Weiter").to_string(),
                        style: ButtonStyle::Secondary,
                        disabled: page + 1 >= total_pages,
                        url: None,
                    },
                ],
            });
        }

        components.push(ActionRow {
            components: vec![
                Component::Button {
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}link:add_src"),
                    label: pick(
                        locale,
                        "Add Link",
                        "Bağlantı Ekle",
                        "Verknüpfung hinzufügen",
                    )
                    .to_string(),
                    style: ButtonStyle::Success,
                    disabled: total >= MAX_ROLE_LINKS_PER_GUILD,
                    url: None,
                },
                Component::Button {
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}nav:overview"),
                    label: pick(locale, "Back", "Geri", "Zurück").to_string(),
                    style: ButtonStyle::Secondary,
                    disabled: false,
                    url: None,
                },
            ],
        });

        respond_panel(client, interaction, update, embed, components).await;
    }

    async fn render_link_detail(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        link_id: i64,
        update: bool,
        notice: &str,
    ) {
        let locale = Locale::from_interaction(interaction);
        let guild_id = &interaction.guild_id;
        let Some(link) = self.repo.get_link(guild_id, link_id).await.ok().flatten() else {
            self.render_links_view(
                client,
                interaction,
                0,
                update,
                pick(
                    locale,
                    "Link not found.",
                    "Bağlantı bulunamadı.",
                    "Verknüpfung nicht gefunden.",
                ),
            )
            .await;
            return;
        };

        let theme = self.guilds.get(guild_id).await.unwrap_or_default();
        let mode = if link.sync_remove {
            pick(
                locale,
                "Sync remove",
                "Senkronize kaldır",
                "Synchron entfernen",
            )
        } else {
            pick(
                locale,
                "Auto-grant only",
                "Yalnızca otomatik ver",
                "Nur automatisch vergeben",
            )
        };

        let mut desc = String::new();
        if !notice.trim().is_empty() {
            desc.push_str(&format!("> {}\n\n", notice.trim()));
        }
        desc.push_str(&format!(
            "<@&{}> → <@&{}>\n**Mode:** {} ({mode})",
            link.source_role_id,
            link.target_role_id,
            status_badge(link.sync_remove)
        ));

        let mut embed = Embed {
            title: format!("Linked Role #{link_id}"),
            description: desc,
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &theme.embed_color,
            &theme.embed_footer,
            self.default_embed_color,
        );

        let components = vec![ActionRow {
            components: vec![
                Component::Button {
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}link:toggle_sync:{link_id}"),
                    label: pick(
                        locale,
                        "Toggle Sync Remove",
                        "Senkronize Kaldırmayı Değiştir",
                        "Synchrones Entfernen umschalten",
                    )
                    .to_string(),
                    style: ButtonStyle::Primary,
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}link:delete:{link_id}"),
                    label: pick(
                        locale,
                        "Delete Link",
                        "Bağlantıyı Sil",
                        "Verknüpfung löschen",
                    )
                    .to_string(),
                    style: ButtonStyle::Danger,
                    disabled: false,
                    url: None,
                },
                Component::Button {
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}nav:links"),
                    label: pick(locale, "Back", "Geri", "Zurück").to_string(),
                    style: ButtonStyle::Secondary,
                    disabled: false,
                    url: None,
                },
            ],
        }];

        respond_panel(client, interaction, update, embed, components).await;
    }

    async fn render_link_source_picker(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
    ) {
        let locale = Locale::from_interaction(interaction);
        let theme = self
            .guilds
            .get(&interaction.guild_id)
            .await
            .unwrap_or_default();

        let mut embed = Embed {
            title: pick(
                locale,
                "Add Link — Source Role",
                "Bağlantı Ekle — Kaynak Rol",
                "Verknüpfung hinzufügen — Quellrolle",
            )
            .to_string(),
            description: pick(
                locale,
                "Select the source role that triggers the linked role grant.",
                "Bağlı rol atamasını tetikleyen kaynak rolü seçin.",
                "Wähle die Quellrolle aus, die die verknüpfte Rolle auslöst.",
            )
            .to_string(),
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &theme.embed_color,
            &theme.embed_footer,
            self.default_embed_color,
        );

        let components = vec![
            ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::Role,
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}link:src_role"),
                    placeholder: pick(
                        locale,
                        "Select source role…",
                        "Kaynak rol seçin…",
                        "Quellrolle wählen…",
                    )
                    .to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options: Vec::new(),
                    channel_types: Vec::new(),
                    disabled: false,
                }],
            },
            ActionRow {
                components: vec![Component::Button {
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}nav:links"),
                    label: pick(locale, "Back", "Geri", "Zurück").to_string(),
                    style: ButtonStyle::Secondary,
                    disabled: false,
                    url: None,
                }],
            },
        ];

        respond_panel(client, interaction, true, embed, components).await;
    }

    async fn render_link_target_picker(
        &self,
        client: &dyn DiscordClient,
        interaction: &Interaction,
        source_role_id: &str,
    ) {
        let locale = Locale::from_interaction(interaction);
        let theme = self
            .guilds
            .get(&interaction.guild_id)
            .await
            .unwrap_or_default();

        let mut embed = Embed {
            title: pick(
                locale,
                "Add Link — Target Role",
                "Bağlantı Ekle — Hedef Rol",
                "Verknüpfung hinzufügen — Zielrolle",
            )
            .to_string(),
            description: format!(
                "Source: <@&{source_role_id}>\nSelect the target role to grant automatically."
            ),
            ..Default::default()
        };
        apply_guild_theme(
            &mut embed,
            &theme.embed_color,
            &theme.embed_footer,
            self.default_embed_color,
        );

        let components = vec![
            ActionRow {
                components: vec![Component::SelectMenu {
                    kind: SelectMenuKind::Role,
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}link:tgt_role:{source_role_id}"),
                    placeholder: pick(
                        locale,
                        "Select target role…",
                        "Hedef rol seçin…",
                        "Zielrolle wählen…",
                    )
                    .to_string(),
                    min_values: Some(1),
                    max_values: Some(1),
                    options: Vec::new(),
                    channel_types: Vec::new(),
                    disabled: false,
                }],
            },
            ActionRow {
                components: vec![Component::Button {
                    custom_id: format!("{ROLE_MGR_UI_PREFIX}nav:links"),
                    label: pick(locale, "Back", "Geri", "Zurück").to_string(),
                    style: ButtonStyle::Secondary,
                    disabled: false,
                    url: None,
                }],
            },
        ];

        respond_panel(client, interaction, true, embed, components).await;
    }

    async fn seed_color_roles_panel(&self, client: &dyn DiscordClient, interaction: &Interaction) {
        let locale = Locale::from_interaction(interaction);
        let guild_id = interaction.guild_id.clone();

        let existing_roles = match client.guild_roles_list(&guild_id).await {
            Ok(list) => list,
            Err(err) => {
                warn!(guild_id = %guild_id, error = %err, "failed to list guild roles for color preset");
                reply_ephemeral(
                    client,
                    interaction,
                    pick(
                        locale,
                        "Failed to load server roles. Please verify bot permissions and try again.",
                        "Sunucu rolleri yüklenemedi. Bot yetkilerini kontrol edip tekrar deneyin.",
                        "Serverrollen konnten nicht geladen werden. Bitte Bot-Berechtigungen prüfen.",
                    ),
                )
                .await;
                return;
            }
        };

        let panel = match self.repo.get_panel_by_slug(&guild_id, "colors").await {
            Ok(Some(existing)) => existing,
            Ok(None) => {
                let input = NewButtonRolePanel {
                    guild_id: guild_id.clone(),
                    slug: "colors".to_string(),
                    title: pick(locale, "Color Roles", "Renk Rolleri", "Farbrollen").to_string(),
                    description: pick(
                        locale,
                        "Click a button below to pick or remove a color role.",
                        "Bir renk rolü almak veya kaldırmak için aşağıdaki bir butona tıklayın.",
                        "Klicke auf einen Button, um eine Farbrolle zu erhalten oder zu entfernen.",
                    )
                    .to_string(),
                    color_hex: String::new(),
                    created_by: invoker_id(interaction),
                };
                match self.repo.create_panel(input).await {
                    Ok(created) => created,
                    Err(err) => {
                        let msg = user_store_error(locale, "seed_colors_create_panel", &err);
                        reply_ephemeral(client, interaction, &msg).await;
                        return;
                    }
                }
            }
            Err(err) => {
                let msg = user_store_error(locale, "seed_colors_get_panel", &err);
                reply_ephemeral(client, interaction, &msg).await;
                return;
            }
        };

        let existing_items = match self.repo.list_items(&guild_id, panel.id).await {
            Ok(list) => list,
            Err(err) => {
                let msg = user_store_error(locale, "seed_colors_list_items", &err);
                reply_ephemeral(client, interaction, &msg).await;
                return;
            }
        };

        let mut role_by_name: HashMap<String, String> = existing_roles
            .into_iter()
            .filter(|r| r.id != guild_id)
            .map(|r| (r.name.to_lowercase(), r.id))
            .collect();
        let mut attached_roles: std::collections::HashSet<String> =
            existing_items.into_iter().map(|i| i.role_id).collect();

        let mut created_roles = 0usize;
        let mut added_buttons = 0usize;
        let mut skipped = 0usize;

        for &(en, tr, de, color) in DEFAULT_COLOR_ROLES {
            if attached_roles.len() >= MAX_BUTTONS_PER_PANEL {
                break;
            }
            let label = pick(locale, en, tr, de);
            let key = label.to_lowercase();

            let role_id = if let Some(found_id) = role_by_name.get(&key).cloned() {
                if self
                    .validate_role_safe(client, &guild_id, &found_id)
                    .await
                    .is_ok()
                {
                    found_id
                } else {
                    skipped += 1;
                    continue;
                }
            } else {
                let spec = GuildRoleSpec {
                    name: label.to_string(),
                    color,
                    hoist: false,
                    mentionable: false,
                    permissions: 0,
                };
                match client.guild_role_create(&guild_id, spec).await {
                    Ok(role) => {
                        created_roles += 1;
                        role_by_name.insert(key, role.id.clone());
                        role.id
                    }
                    Err(err) => {
                        warn!(guild_id = %guild_id, role_name = label, error = %err, "failed to create default color role");
                        skipped += 1;
                        continue;
                    }
                }
            };

            if attached_roles.contains(&role_id) {
                continue;
            }

            let item_input = NewButtonRoleItem {
                panel_id: panel.id,
                guild_id: guild_id.clone(),
                role_id: role_id.clone(),
                label: label.to_string(),
                style: ButtonRoleStyle::Secondary,
            };
            match self.repo.add_item(item_input).await {
                Ok(_) => {
                    attached_roles.insert(role_id);
                    added_buttons += 1;
                }
                Err(err) => {
                    warn!(guild_id = %guild_id, role_id = %role_id, error = %err, "failed to add default color button");
                    skipped += 1;
                }
            }
        }

        let notice = match locale {
            Locale::En => format!(
                "Color roles ready: {created_roles} role(s) created, {added_buttons} button(s) added, {skipped} skipped. Click **Publish** to post the embed."
            ),
            Locale::Tr => format!(
                "Renk rolleri hazır: {created_roles} rol oluşturuldu, {added_buttons} buton eklendi, {skipped} atlandı. Yayınlamak için **Yayınla** butonuna tıklayın."
            ),
            Locale::De => format!(
                "Farbrollen bereit: {created_roles} Rolle(n) erstellt, {added_buttons} Button(s) hinzugefügt, {skipped} übersprungen. Klicke auf **Veröffentlichen**."
            ),
        };

        self.render_panel_detail(client, interaction, panel.id, true, &notice)
            .await;
    }
}

fn user_store_error(locale: Locale, op: &str, err: &StoreError) -> String {
    if let StoreError::Validation(msg) = err {
        return msg.clone();
    }
    warn!(error = %err, op, "button roles store error");
    pick(
        locale,
        "A database error occurred. Please try again later.",
        "Bir veritabanı hatası oluştu. Lütfen daha sonra tekrar deneyin.",
        "Ein Datenbankfehler ist aufgetreten. Bitte versuche es später erneut.",
    )
    .to_string()
}

fn map_button_style(style: ButtonRoleStyle) -> ButtonStyle {
    match style {
        ButtonRoleStyle::Primary => ButtonStyle::Primary,
        ButtonRoleStyle::Secondary => ButtonStyle::Secondary,
        ButtonRoleStyle::Success => ButtonStyle::Success,
        ButtonRoleStyle::Danger => ButtonStyle::Danger,
    }
}

async fn respond_panel(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    update: bool,
    embed: Embed,
    components: Vec<ActionRow>,
) {
    let resp_type = if update {
        InteractionResponseType::UpdateMessage
    } else {
        InteractionResponseType::ChannelMessageWithSource
    };
    let _ = client
        .interaction_respond(
            interaction,
            InteractionResponse {
                kind: resp_type,
                data: Some(InteractionResponseData {
                    flags: if update { 0 } else { EPHEMERAL_FLAG },
                    embeds: vec![embed],
                    components,
                    ..Default::default()
                }),
            },
        )
        .await;
}

async fn show_panel_modal(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    locale: Locale,
    custom_id: String,
    existing: Option<&ButtonRolePanel>,
) {
    let mut rows = Vec::new();
    if existing.is_none() {
        rows.push(ActionRow {
            components: vec![Component::TextInput {
                custom_id: "slug".to_string(),
                label: pick(
                    locale,
                    "Slug (a-z, 0-9, -, _)",
                    "Slug (a-z, 0-9, -, _)",
                    "Slug (a-z, 0-9, -, _)",
                )
                .to_string(),
                style: TextInputStyle::Short,
                placeholder: "colors".to_string(),
                value: String::new(),
                required: true,
                min_length: Some(1),
                max_length: Some(32),
            }],
        });
    }
    rows.push(ActionRow {
        components: vec![Component::TextInput {
            custom_id: "title".to_string(),
            label: pick(locale, "Embed Title", "Embed Başlığı", "Embed-Titel").to_string(),
            style: TextInputStyle::Short,
            placeholder: "Pick your roles".to_string(),
            value: existing.map(|p| p.title.clone()).unwrap_or_default(),
            required: true,
            min_length: Some(1),
            max_length: Some(256),
        }],
    });
    rows.push(ActionRow {
        components: vec![Component::TextInput {
            custom_id: "description".to_string(),
            label: pick(locale, "Description", "Açıklama", "Beschreibung").to_string(),
            style: TextInputStyle::Paragraph,
            placeholder: "Click a button below to toggle a role.".to_string(),
            value: existing.map(|p| p.description.clone()).unwrap_or_default(),
            required: false,
            min_length: None,
            max_length: Some(4000),
        }],
    });
    rows.push(ActionRow {
        components: vec![Component::TextInput {
            custom_id: "color".to_string(),
            label: pick(
                locale,
                "Hex Color (optional)",
                "Hex Renk (isteğe bağlı)",
                "Hex-Farbe (optional)",
            )
            .to_string(),
            style: TextInputStyle::Short,
            placeholder: "#5865F2".to_string(),
            value: existing.map(|p| p.color_hex.clone()).unwrap_or_default(),
            required: false,
            min_length: None,
            max_length: Some(7),
        }],
    });

    let title = if existing.is_some() {
        pick(
            locale,
            "Edit Role Panel",
            "Rol Panelini Düzenle",
            "Rollen-Panel bearbeiten",
        )
    } else {
        pick(
            locale,
            "New Role Panel",
            "Yeni Rol Paneli",
            "Neues Rollen-Panel",
        )
    };

    let _ = client
        .interaction_respond(
            interaction,
            InteractionResponse {
                kind: InteractionResponseType::Modal,
                data: Some(InteractionResponseData {
                    custom_id,
                    title: title.to_string(),
                    components: rows,
                    ..Default::default()
                }),
            },
        )
        .await;
}

async fn show_button_modal(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    locale: Locale,
    custom_id: String,
    existing: Option<&ButtonRoleItem>,
) {
    let rows = vec![
        ActionRow {
            components: vec![Component::TextInput {
                custom_id: "label".to_string(),
                label: pick(locale, "Button Label", "Buton Etiketi", "Button-Label").to_string(),
                style: TextInputStyle::Short,
                placeholder: "Notifications".to_string(),
                value: existing.map(|i| i.label.clone()).unwrap_or_default(),
                required: true,
                min_length: Some(1),
                max_length: Some(80),
            }],
        },
        ActionRow {
            components: vec![Component::TextInput {
                custom_id: "style".to_string(),
                label: pick(
                    locale,
                    "Style (primary/secondary/success/danger)",
                    "Stil (primary/secondary/success/danger)",
                    "Stil (primary/secondary/success/danger)",
                )
                .to_string(),
                style: TextInputStyle::Short,
                placeholder: "primary".to_string(),
                value: existing
                    .map(|i| i.style.as_str().to_string())
                    .unwrap_or_else(|| "primary".to_string()),
                required: false,
                min_length: None,
                max_length: Some(16),
            }],
        },
    ];

    let title = if existing.is_some() {
        pick(locale, "Edit Button", "Butonu Düzenle", "Button bearbeiten")
    } else {
        pick(locale, "Add Button", "Buton Ekle", "Button hinzufügen")
    };

    let _ = client
        .interaction_respond(
            interaction,
            InteractionResponse {
                kind: InteractionResponseType::Modal,
                data: Some(InteractionResponseData {
                    custom_id,
                    title: title.to_string(),
                    components: rows,
                    ..Default::default()
                }),
            },
        )
        .await;
}
