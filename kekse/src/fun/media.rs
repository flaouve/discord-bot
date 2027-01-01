use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use reqwest::redirect::Policy;
use reqwest::Url;
use tracing::error;

use crate::bot::client::DiscordClient;
use crate::bot::router::{reply_ephemeral, Router};
use crate::bot::types::{
    ActionRow, ApplicationCommandData, ButtonStyle, CommandDef, CommandKind, CommandOptionDef,
    CommandOptionType, Component, Embed, EmbedAuthor, EmbedImage, Interaction, InteractionResponse,
    InteractionResponseData, InteractionResponseType,
};

use super::{helpers, image_engine};
use crate::i18n::{pick, tr_de_loc, Locale};

pub const JAIL_UI_PREFIX: &str = "fun_jail:";

const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;
const HTTP_TIMEOUT_SECS: u64 = 10;
const MAX_CUSTOM_ID_LEN: usize = 100;

const ALLOWED_DISCORD_MEDIA_HOSTS: &[&str] = &[
    "cdn.discordapp.com",
    "media.discordapp.net",
    "images-ext-1.discordapp.net",
    "images-ext-2.discordapp.net",
];

#[async_trait]
pub trait ImageFetcher: Send + Sync {
    async fn fetch_image(&self, url: &str) -> Result<Vec<u8>, String>;
}

/// Validates that `raw` is a safe Discord CDN HTTPS URL with no userinfo or non-443 port.
pub fn validate_discord_media_url(raw: &str) -> Result<Url, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("image URL is empty".to_string());
    }
    let url = Url::parse(trimmed).map_err(|e| format!("invalid image URL: {e}"))?;
    if url.scheme() != "https" {
        return Err("image URL must use https".to_string());
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err("image URL must not contain credentials".to_string());
    }
    if let Some(port) = url.port() {
        if port != 443 {
            return Err("image URL must not specify a non-443 port".to_string());
        }
    }
    if url.port_or_known_default() != Some(443) {
        return Err("image URL must use port 443".to_string());
    }
    let host = url
        .host_str()
        .ok_or_else(|| "image URL is missing a host".to_string())?;
    if !ALLOWED_DISCORD_MEDIA_HOSTS
        .iter()
        .any(|allowed| host.eq_ignore_ascii_case(allowed))
    {
        return Err(format!("image host is not allowed: {host}"));
    }
    Ok(url)
}

pub struct HttpImageFetcher {
    client: reqwest::Client,
}

impl HttpImageFetcher {
    pub fn new() -> Result<Self, String> {
        let client = reqwest::Client::builder()
            .redirect(Policy::none())
            .timeout(Duration::from_secs(HTTP_TIMEOUT_SECS))
            .build()
            .map_err(|e| format!("failed to build image HTTP client: {e}"))?;
        Ok(Self { client })
    }
}

#[async_trait]
impl ImageFetcher for HttpImageFetcher {
    async fn fetch_image(&self, url: &str) -> Result<Vec<u8>, String> {
        let parsed = validate_discord_media_url(url)?;
        let mut resp = self
            .client
            .get(parsed)
            .send()
            .await
            .map_err(|e| format!("failed to fetch image: {e}"))?;

        if !resp.status().is_success() {
            return Err(format!("image fetch failed with HTTP {}", resp.status()));
        }

        if let Some(len) = resp.content_length() {
            if len > MAX_IMAGE_BYTES as u64 {
                return Err("image exceeds maximum allowed size (8 MiB)".to_string());
            }
        }

        let mut buf = Vec::new();
        while let Some(chunk) = resp
            .chunk()
            .await
            .map_err(|e| format!("failed reading image stream: {e}"))?
        {
            if buf.len().saturating_add(chunk.len()) > MAX_IMAGE_BYTES {
                return Err("image exceeds maximum allowed size (8 MiB)".to_string());
            }
            buf.extend_from_slice(&chunk);
        }

        if buf.is_empty() {
            return Err("fetched image was empty".to_string());
        }
        Ok(buf)
    }
}

pub struct MediaService {
    fetcher: Arc<dyn ImageFetcher>,
    default_embed_color: u32,
}

impl MediaService {
    pub fn new(fetcher: Arc<dyn ImageFetcher>, default_embed_color: u32) -> Self {
        Self {
            fetcher,
            default_embed_color,
        }
    }

    pub fn fetcher(&self) -> &Arc<dyn ImageFetcher> {
        &self.fetcher
    }

    pub fn default_embed_color(&self) -> u32 {
        self.default_embed_color
    }
}

fn global_cmd(
    name: &str,
    description: &str,
    description_tr: &str,
    description_de: &str,
    options: Vec<CommandOptionDef>,
) -> CommandDef {
    CommandDef {
        name: name.to_string(),
        description: description.to_string(),
        description_localizations: tr_de_loc(description_tr, description_de),
        kind: CommandKind::ChatInput,
        contexts: Some(helpers::all_contexts()),
        integration_types: Some(helpers::all_installations()),
        options,
        ..Default::default()
    }
}

fn user_opt(name: &str, description: &str, required: bool) -> CommandOptionDef {
    CommandOptionDef {
        kind: CommandOptionType::User,
        name: name.to_string(),
        description: description.to_string(),
        required,
        ..Default::default()
    }
}

fn attachment_opt() -> CommandOptionDef {
    CommandOptionDef {
        kind: CommandOptionType::Attachment,
        name: "image".to_string(),
        description: "Optional image attachment (PNG, JPG, WebP, GIF)".to_string(),
        required: false,
        ..Default::default()
    }
}

fn str_opt(name: &str, description: &str, required: bool) -> CommandOptionDef {
    CommandOptionDef {
        kind: CommandOptionType::String,
        name: name.to_string(),
        description: description.to_string(),
        required,
        ..Default::default()
    }
}

fn int_opt(name: &str, description: &str, min_value: i64, max_value: i64) -> CommandOptionDef {
    CommandOptionDef {
        kind: CommandOptionType::Integer,
        name: name.to_string(),
        description: description.to_string(),
        required: false,
        min_value: Some(min_value),
        max_value: Some(max_value),
        ..Default::default()
    }
}

pub fn register_media(router: &Router, svc: Arc<MediaService>) {
    // /pet
    let s = svc.clone();
    router.register_command(
        global_cmd(
            "pet",
            "Generate a petpet GIF of a user or image.",
            "Bir kullanıcının veya görselin sevme (petpet) GIF'ini oluştur.",
            "Erstelle ein Petpet-GIF aus einem Benutzer oder Bild.",
            vec![
                user_opt("user", "User whose avatar to pet", false),
                attachment_opt(),
                int_opt("fps", "Animation speed (5-30 FPS, default 16)", 5, 30),
            ],
        ),
        0,
        move |c, i| {
            let s = s.clone();
            Box::pin(async move { handle_pet(s, c, i).await })
        },
    );

    // /wanted
    let s = svc.clone();
    router.register_command(
        global_cmd(
            "wanted",
            "Generate a classic WANTED poster for a user or image.",
            "Bir kullanıcı veya görsel için klasik ARANIYOR posteri oluştur.",
            "Erstelle ein klassisches WANTED-Poster für einen Benutzer oder ein Bild.",
            vec![
                user_opt("user", "Outlaw to feature", false),
                attachment_opt(),
                str_opt("bounty", "Custom bounty amount", false),
                str_opt("crime", "Reason they are wanted", false),
            ],
        ),
        0,
        move |c, i| {
            let s = s.clone();
            Box::pin(async move { handle_wanted(s, c, i).await })
        },
    );

    // /jailpic (keeps moderation /jail untouched!)
    let s = svc.clone();
    router.register_command(
        global_cmd(
            "jailpic",
            "Put a user or image behind comic jail bars.",
            "Bir kullanıcıyı veya görseli çizgi roman parmaklıkları arkasına koy.",
            "Setze einen Benutzer oder ein Bild hinter Comic-Gitterstäbe.",
            vec![
                user_opt("user", "User to put behind bars", false),
                attachment_opt(),
                CommandOptionDef {
                    kind: CommandOptionType::Boolean,
                    name: "bail".to_string(),
                    description: "Include a Pay Bail button (default true)".to_string(),
                    required: false,
                    ..Default::default()
                },
            ],
        ),
        0,
        move |c, i| {
            let s = s.clone();
            Box::pin(async move { handle_jailpic(s, c, i).await })
        },
    );

    // Pay Bail component handler (works in Guilds, DMs, and Group DMs)
    let s = svc.clone();
    router.register_component_with_perm(JAIL_UI_PREFIX, 0, false, move |c, i| {
        let s = s.clone();
        Box::pin(async move { handle_jail_button(s, c, i).await })
    });

    // "Quote Message" Message Context Menu
    let s = svc.clone();
    router.register_command(
        CommandDef {
            name: "Quote Message".to_string(),
            description: String::new(),
            kind: CommandKind::Message,
            contexts: Some(helpers::all_contexts()),
            integration_types: Some(helpers::all_installations()),
            ..Default::default()
        },
        0,
        move |c, i| {
            let s = s.clone();
            Box::pin(async move { handle_quote_message(s, c, i).await })
        },
    );

    // /quote
    let s = svc.clone();
    router.register_command(
        global_cmd(
            "quote",
            "Turn text into a stylized quote card.",
            "Metni şık bir alıntı kartına dönüştür.",
            "Verwandle Text in eine stilisierte Zitatkarte.",
            vec![
                str_opt("text", "Quote text", true),
                user_opt("user", "Author of the quote (defaults to you)", false),
            ],
        ),
        0,
        move |c, i| {
            let s = s.clone();
            Box::pin(async move { handle_quote_slash(s, c, i).await })
        },
    );

    // /trigger
    let s = svc.clone();
    router.register_command(
        global_cmd(
            "trigger",
            "Generate a shaky TRIGGERED GIF.",
            "Titrek bir TRIGGERED GIF'i oluştur.",
            "Erstelle ein wackelndes TRIGGERED-GIF.",
            vec![
                user_opt("user", "User whose avatar to trigger", false),
                attachment_opt(),
            ],
        ),
        0,
        move |c, i| {
            let s = s.clone();
            Box::pin(async move { handle_trigger(s, c, i).await })
        },
    );

    // /bonkify
    let s = svc.clone();
    router.register_command(
        global_cmd(
            "bonkify",
            "Generate a comic bonk image with two users.",
            "İki kullanıcıyla eğlenceli bir bonk görseli oluştur.",
            "Erstelle ein Comic-Bonk-Bild mit zwei Benutzern.",
            vec![
                user_opt("target", "User getting bonked", true),
                user_opt("bonker", "User doing the bonking (defaults to you)", false),
            ],
        ),
        0,
        move |c, i| {
            let s = s.clone();
            Box::pin(async move { handle_bonkify(s, c, i).await })
        },
    );

    // /blur
    let s = svc.clone();
    router.register_command(
        global_cmd(
            "blur",
            "Apply a Gaussian blur to a user's avatar or image.",
            "Bir kullanıcının avatarına veya görsele bulanıklık uygula.",
            "Wende einen Gaußschen Weichzeichner auf einen Avatar oder ein Bild an.",
            vec![
                user_opt("user", "User whose avatar to blur", false),
                attachment_opt(),
                int_opt("strength", "Blur strength (1-20, default 8)", 1, 20),
            ],
        ),
        0,
        move |c, i| {
            let s = s.clone();
            Box::pin(async move { handle_blur(s, c, i).await })
        },
    );

    // /pixelate
    let s = svc.clone();
    router.register_command(
        global_cmd(
            "pixelate",
            "Pixelate a user's avatar or image.",
            "Bir kullanıcının avatarını veya görseli pikselleştir.",
            "Verpixle den Avatar eines Benutzers oder ein Bild.",
            vec![
                user_opt("user", "User whose avatar to pixelate", false),
                attachment_opt(),
                int_opt("size", "Block size (4-48, default 12)", 4, 48),
            ],
        ),
        0,
        move |c, i| {
            let s = s.clone();
            Box::pin(async move { handle_pixelate(s, c, i).await })
        },
    );

    // /invert
    let s = svc;
    router.register_command(
        global_cmd(
            "invert",
            "Invert the colors of a user's avatar or image.",
            "Bir kullanıcının avatarının veya görselin renklerini ters çevir.",
            "Kehre die Farben eines Avatars oder Bildes um.",
            vec![
                user_opt("user", "User whose avatar to invert", false),
                attachment_opt(),
            ],
        ),
        0,
        move |c, i| {
            let s = s.clone();
            Box::pin(async move { handle_invert(s, c, i).await })
        },
    );
}

struct ResolvedSource {
    url: String,
    target_id: String,
    display_name: String,
}

async fn resolve_source_image_url(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    data: &ApplicationCommandData,
    locale: Locale,
) -> Result<ResolvedSource, String> {
    let (invoker_id, invoker_name, invoker_avatar) = helpers::invoker_info(interaction);

    if let Some(att_id) = data.get_attachment_id("image") {
        let att = data.get_resolved_attachment(att_id).ok_or_else(|| {
            pick(
                locale,
                "Could not resolve the attached image.",
                "Ekli görsel çözümlenemedi.",
                "Das angehängte Bild konnte nicht aufgelöst werden.",
            )
            .to_string()
        })?;
        if let Some(ct) = &att.content_type {
            let lower = ct.trim().to_ascii_lowercase();
            if !lower.starts_with("image/") {
                return Err(pick(
                    locale,
                    "Attached file must be an image (PNG, JPG, WebP, or GIF).",
                    "Ekli dosya bir görsel olmalıdır (PNG, JPG, WebP veya GIF).",
                    "Die angehängte Datei muss ein Bild sein (PNG, JPG, WebP oder GIF).",
                )
                .to_string());
            }
        }
        if att.url.trim().is_empty() {
            return Err(pick(
                locale,
                "Attached image URL was empty.",
                "Ekli görsel URL'si boştu.",
                "Die URL des angehängten Bildes war leer.",
            )
            .to_string());
        }
        let target_id = data.get_user_id("user").unwrap_or(&invoker_id).to_string();
        let display_name = data
            .get_user_id("user")
            .and_then(|uid| data.get_resolved_user(uid))
            .map(resolved_display_name)
            .unwrap_or_else(|| invoker_name.clone());
        return Ok(ResolvedSource {
            url: att.url.clone(),
            target_id,
            display_name,
        });
    }

    if let Some(uid) = data.get_user_id("user") {
        let (url, display_name) = resolve_user_avatar(client, data, uid, locale).await?;
        return Ok(ResolvedSource {
            url,
            target_id: uid.to_string(),
            display_name,
        });
    }

    let url = if !invoker_avatar.trim().is_empty() {
        invoker_avatar
    } else {
        client
            .user_avatar_url(&invoker_id)
            .await
            .map_err(|e| match locale {
                Locale::En => format!("Could not resolve your avatar: {e}"),
                Locale::Tr => format!("Avatarın çözümlenemedi: {e}"),
                Locale::De => format!("Dein Avatar konnte nicht aufgelöst werden: {e}"),
            })?
    };
    Ok(ResolvedSource {
        url,
        target_id: invoker_id,
        display_name: invoker_name,
    })
}

fn resolved_display_name(u: &crate::bot::types::ResolvedUser) -> String {
    if !u.global_name.trim().is_empty() {
        u.global_name.trim().to_string()
    } else if !u.username.trim().is_empty() {
        u.username.trim().to_string()
    } else {
        "User".to_string()
    }
}

async fn resolve_user_avatar(
    client: &dyn DiscordClient,
    data: &ApplicationCommandData,
    user_id: &str,
    locale: Locale,
) -> Result<(String, String), String> {
    let resolved = data.get_resolved_user(user_id);
    let display_name = resolved
        .map(resolved_display_name)
        .unwrap_or_else(|| "User".to_string());
    let avatar_url = if let Some(u) = resolved.filter(|u| !u.avatar_url.trim().is_empty()) {
        u.avatar_url.clone()
    } else {
        client
            .user_avatar_url(user_id)
            .await
            .map_err(|e| match locale {
                Locale::En => format!("Could not resolve user avatar: {e}"),
                Locale::Tr => format!("Kullanıcının avatarı çözümlenemedi: {e}"),
                Locale::De => {
                    format!("Der Avatar des Benutzers konnte nicht aufgelöst werden: {e}")
                }
            })?
    };
    Ok((avatar_url, display_name))
}

fn invalid_payload_msg(locale: Locale) -> &'static str {
    pick(
        locale,
        "Invalid command payload.",
        "Geçersiz komut verisi.",
        "Ungültige Befehlsdaten.",
    )
}

fn fetch_image_err_msg(locale: Locale, err: &str) -> String {
    match locale {
        Locale::En => format!("Could not fetch image: {err}"),
        Locale::Tr => format!("Görsel alınamadı: {err}"),
        Locale::De => format!("Bild konnte nicht geladen werden: {err}"),
    }
}

fn fetch_avatar_err_msg(locale: Locale, err: &str) -> String {
    match locale {
        Locale::En => format!("Could not fetch avatar: {err}"),
        Locale::Tr => format!("Avatar alınamadı: {err}"),
        Locale::De => format!("Avatar konnte nicht geladen werden: {err}"),
    }
}

fn resolve_author_avatar_err_msg(locale: Locale, err: &dyn std::fmt::Display) -> String {
    match locale {
        Locale::En => format!("Could not resolve author avatar: {err}"),
        Locale::Tr => format!("Yazarın avatarı çözümlenemedi: {err}"),
        Locale::De => format!("Der Avatar des Autors konnte nicht aufgelöst werden: {err}"),
    }
}

fn render_gif_err_msg(locale: Locale, err: &str) -> String {
    match locale {
        Locale::En => format!("Could not render GIF: {err}"),
        Locale::Tr => format!("GIF oluşturulamadı: {err}"),
        Locale::De => format!("GIF konnte nicht gerendert werden: {err}"),
    }
}

fn render_quote_err_msg(locale: Locale, err: &str) -> String {
    match locale {
        Locale::En => format!("Could not render quote card: {err}"),
        Locale::Tr => format!("Alıntı kartı oluşturulamadı: {err}"),
        Locale::De => format!("Zitatkarte konnte nicht gerendert werden: {err}"),
    }
}

async fn defer_response(client: &dyn DiscordClient, interaction: &Interaction) -> bool {
    let resp = InteractionResponse {
        kind: InteractionResponseType::DeferredChannelMessageWithSource,
        data: None,
    };
    if let Err(err) = client.interaction_respond(interaction, resp).await {
        error!(error = %err, "failed to defer media interaction");
        return false;
    }
    true
}

async fn defer_update(client: &dyn DiscordClient, interaction: &Interaction) -> bool {
    let resp = InteractionResponse {
        kind: InteractionResponseType::DeferredUpdateMessage,
        data: None,
    };
    if let Err(err) = client.interaction_respond(interaction, resp).await {
        error!(error = %err, "failed to defer media component update");
        return false;
    }
    true
}

async fn send_ephemeral_followup(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    message: &str,
) {
    if let Err(err) = client
        .followup_message_create(interaction, true, message)
        .await
    {
        error!(error = %err, "failed to send ephemeral media followup");
    }
}

async fn edit_error(client: &dyn DiscordClient, interaction: &Interaction, message: &str) {
    if let Err(err) = client.interaction_response_edit(interaction, message).await {
        error!(error = %err, "failed to edit error response");
    }
}

async fn edit_media_response(
    client: &dyn DiscordClient,
    interaction: &Interaction,
    content: String,
    embed: Embed,
    filename: &str,
    bytes: Vec<u8>,
    components: Vec<ActionRow>,
) {
    let data = InteractionResponseData {
        content,
        embeds: vec![embed],
        components,
        files: vec![(filename.to_string(), bytes)],
        ..Default::default()
    };
    if let Err(err) = client
        .interaction_response_edit_complex(interaction, data)
        .await
    {
        error!(error = %err, filename, "failed to edit media response");
    }
}

fn output_filename(base: &str, bytes: &[u8]) -> String {
    let ext = if image_engine::is_gif_bytes(bytes) {
        "gif"
    } else {
        "png"
    };
    format!("{base}.{ext}")
}

fn media_embed(
    title: &str,
    filename: &str,
    color: u32,
    invoker_name: String,
    invoker_avatar: String,
) -> Embed {
    Embed {
        title: title.to_string(),
        color: Some(color),
        author: Some(EmbedAuthor {
            name: invoker_name,
            icon_url: invoker_avatar,
        }),
        image: Some(EmbedImage {
            url: format!("attachment://{filename}"),
        }),
        ..Default::default()
    }
}

fn truncate_custom_id(s: &str) -> String {
    if s.len() <= MAX_CUSTOM_ID_LEN {
        s.to_string()
    } else {
        s.chars().take(MAX_CUSTOM_ID_LEN).collect()
    }
}

async fn handle_pet(
    svc: Arc<MediaService>,
    client: Arc<dyn DiscordClient>,
    interaction: Interaction,
) {
    let locale = Locale::from_interaction(&interaction);
    let Some(data) = interaction.application_command_data() else {
        reply_ephemeral(client.as_ref(), &interaction, invalid_payload_msg(locale)).await;
        return;
    };
    let source = match resolve_source_image_url(client.as_ref(), &interaction, data, locale).await {
        Ok(s) => s,
        Err(msg) => {
            reply_ephemeral(client.as_ref(), &interaction, &msg).await;
            return;
        }
    };
    let fps = data.get_int("fps").unwrap_or(16).clamp(5, 30) as u8;
    if !defer_response(client.as_ref(), &interaction).await {
        return;
    }
    let img_bytes = match svc.fetcher.fetch_image(&source.url).await {
        Ok(b) => b,
        Err(err) => {
            edit_error(
                client.as_ref(),
                &interaction,
                &fetch_image_err_msg(locale, &err),
            )
            .await;
            return;
        }
    };
    let rendered =
        match helpers::run_bounded_render(move || image_engine::render_petpet_gif(&img_bytes, fps))
            .await
        {
            Ok(b) => b,
            Err(err) => {
                edit_error(
                    client.as_ref(),
                    &interaction,
                    &render_gif_err_msg(locale, &err),
                )
                .await;
                return;
            }
        };
    let (_, invoker_name, invoker_avatar) = helpers::invoker_info(&interaction);
    let embed = media_embed(
        pick(locale, "PetPet", "PetPet", "PetPet"),
        "pet.gif",
        svc.default_embed_color,
        invoker_name,
        invoker_avatar,
    );
    edit_media_response(
        client.as_ref(),
        &interaction,
        String::new(),
        embed,
        "pet.gif",
        rendered,
        Vec::new(),
    )
    .await;
}

async fn handle_wanted(
    svc: Arc<MediaService>,
    client: Arc<dyn DiscordClient>,
    interaction: Interaction,
) {
    let locale = Locale::from_interaction(&interaction);
    let Some(data) = interaction.application_command_data() else {
        reply_ephemeral(client.as_ref(), &interaction, invalid_payload_msg(locale)).await;
        return;
    };
    let source = match resolve_source_image_url(client.as_ref(), &interaction, data, locale).await {
        Ok(s) => s,
        Err(msg) => {
            reply_ephemeral(client.as_ref(), &interaction, &msg).await;
            return;
        }
    };
    let bounty = data.get_string("bounty").unwrap_or("").to_string();
    let crime = data.get_string("crime").unwrap_or("").to_string();
    if !defer_response(client.as_ref(), &interaction).await {
        return;
    }
    let img_bytes = match svc.fetcher.fetch_image(&source.url).await {
        Ok(b) => b,
        Err(err) => {
            edit_error(
                client.as_ref(),
                &interaction,
                &fetch_image_err_msg(locale, &err),
            )
            .await;
            return;
        }
    };
    let label = source.display_name.clone();
    let rendered = match helpers::run_bounded_render(move || {
        image_engine::render_wanted_poster(&img_bytes, &label, &bounty, &crime)
    })
    .await
    {
        Ok(b) => b,
        Err(err) => {
            let msg = match locale {
                Locale::En => format!("Could not render wanted poster: {err}"),
                Locale::Tr => format!("Aranıyor posteri oluşturulamadı: {err}"),
                Locale::De => format!("Wanted-Poster konnte nicht gerendert werden: {err}"),
            };
            edit_error(client.as_ref(), &interaction, &msg).await;
            return;
        }
    };
    let filename = output_filename("wanted", &rendered);
    let (_, invoker_name, invoker_avatar) = helpers::invoker_info(&interaction);
    let embed = media_embed(
        pick(locale, "WANTED", "ARANIYOR", "GESUCHT"),
        &filename,
        0xB89A67,
        invoker_name,
        invoker_avatar,
    );
    edit_media_response(
        client.as_ref(),
        &interaction,
        String::new(),
        embed,
        &filename,
        rendered,
        Vec::new(),
    )
    .await;
}

async fn handle_jailpic(
    svc: Arc<MediaService>,
    client: Arc<dyn DiscordClient>,
    interaction: Interaction,
) {
    let locale = Locale::from_interaction(&interaction);
    let Some(data) = interaction.application_command_data() else {
        reply_ephemeral(client.as_ref(), &interaction, invalid_payload_msg(locale)).await;
        return;
    };
    let source = match resolve_source_image_url(client.as_ref(), &interaction, data, locale).await {
        Ok(s) => s,
        Err(msg) => {
            reply_ephemeral(client.as_ref(), &interaction, &msg).await;
            return;
        }
    };
    let include_bail = data.get_bool("bail").unwrap_or(true);
    let (owner_id, invoker_name, invoker_avatar) = helpers::invoker_info(&interaction);
    if !defer_response(client.as_ref(), &interaction).await {
        return;
    }
    let img_bytes = match svc.fetcher.fetch_image(&source.url).await {
        Ok(b) => b,
        Err(err) => {
            edit_error(
                client.as_ref(),
                &interaction,
                &fetch_image_err_msg(locale, &err),
            )
            .await;
            return;
        }
    };
    let label = source.display_name.clone();
    let rendered = match helpers::run_bounded_render(move || {
        image_engine::render_jail_overlay(&img_bytes, &label, false)
    })
    .await
    {
        Ok(b) => b,
        Err(err) => {
            let msg = match locale {
                Locale::En => format!("Could not render jail image: {err}"),
                Locale::Tr => format!("Hapishane görseli oluşturulamadı: {err}"),
                Locale::De => format!("Gefängnisbild konnte nicht gerendert werden: {err}"),
            };
            edit_error(client.as_ref(), &interaction, &msg).await;
            return;
        }
    };

    let components = if include_bail {
        let cid = truncate_custom_id(&format!(
            "{JAIL_UI_PREFIX}bail:{}:{owner_id}",
            source.target_id
        ));
        vec![ActionRow {
            components: vec![Component::Button {
                custom_id: cid,
                label: pick(locale, "Pay Bail", "Kefalet Öde", "Kaution zahlen").to_string(),
                style: ButtonStyle::Success,
                disabled: false,
                url: None,
            }],
        }]
    } else {
        Vec::new()
    };

    let filename = output_filename("jail", &rendered);
    let embed = media_embed(
        pick(
            locale,
            "Behind Bars",
            "Parmaklıklar Ardında",
            "Hinter Gittern",
        ),
        &filename,
        0x3A3F47,
        invoker_name,
        invoker_avatar,
    );
    edit_media_response(
        client.as_ref(),
        &interaction,
        String::new(),
        embed,
        &filename,
        rendered,
        components,
    )
    .await;
}

async fn handle_jail_button(
    svc: Arc<MediaService>,
    client: Arc<dyn DiscordClient>,
    interaction: Interaction,
) {
    let locale = Locale::from_interaction(&interaction);
    let Some(comp) = interaction.message_component_data() else {
        return;
    };
    let Some(rest) = comp.custom_id.strip_prefix(JAIL_UI_PREFIX) else {
        reply_ephemeral(
            client.as_ref(),
            &interaction,
            pick(
                locale,
                "Invalid bail button.",
                "Geçersiz kefalet butonu.",
                "Ungültige Kautionsschaltfläche.",
            ),
        )
        .await;
        return;
    };
    let parts: Vec<&str> = rest.split(':').collect();
    if parts.len() != 3 || parts[0] != "bail" || parts[1].is_empty() {
        reply_ephemeral(
            client.as_ref(),
            &interaction,
            pick(
                locale,
                "Invalid bail button.",
                "Geçersiz kefalet butonu.",
                "Ungültige Kautionsschaltfläche.",
            ),
        )
        .await;
        return;
    }
    let target_id = parts[1].to_string();
    let owner_id = parts[2].to_string();
    let (payer_id, payer_name, payer_avatar) = helpers::invoker_info(&interaction);

    if !defer_update(client.as_ref(), &interaction).await {
        return;
    }

    let avatar_url = match client.user_avatar_url(&target_id).await {
        Ok(u) if !u.trim().is_empty() => u,
        Ok(_) => {
            send_ephemeral_followup(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Could not resolve inmate avatar.",
                    "Mahkûmun avatarı çözümlenemedi.",
                    "Der Avatar des Häftlings konnte nicht aufgelöst werden.",
                ),
            )
            .await;
            return;
        }
        Err(err) => {
            error!(error = %err, target_id = %target_id, "failed to resolve inmate avatar for bail");
            send_ephemeral_followup(
                client.as_ref(),
                &interaction,
                pick(
                    locale,
                    "Could not resolve inmate avatar.",
                    "Mahkûmun avatarı çözümlenemedi.",
                    "Der Avatar des Häftlings konnte nicht aufgelöst werden.",
                ),
            )
            .await;
            return;
        }
    };
    let img_bytes = match svc.fetcher.fetch_image(&avatar_url).await {
        Ok(b) => b,
        Err(err) => {
            send_ephemeral_followup(
                client.as_ref(),
                &interaction,
                &fetch_avatar_err_msg(locale, &err),
            )
            .await;
            return;
        }
    };
    let inmate_fallback = pick(locale, "INMATE", "MAHKÛM", "HÄFTLING");
    let label = if payer_id == target_id {
        payer_name.clone()
    } else if !interaction.guild_id.is_empty() {
        match client
            .guild_member_profile(&interaction.guild_id, &target_id)
            .await
        {
            Ok(p) if !p.nickname.trim().is_empty() => p.nickname,
            Ok(p) if !p.global_name.trim().is_empty() => p.global_name,
            Ok(p) if !p.username.trim().is_empty() => p.username,
            _ => inmate_fallback.to_string(),
        }
    } else {
        inmate_fallback.to_string()
    };

    let rendered = match helpers::run_bounded_render(move || {
        image_engine::render_jail_overlay(&img_bytes, &label, true)
    })
    .await
    {
        Ok(b) => b,
        Err(err) => {
            let msg = match locale {
                Locale::En => format!("Could not render bail stamp: {err}"),
                Locale::Tr => format!("Kefalet damgası oluşturulamadı: {err}"),
                Locale::De => format!("Kautionsstempel konnte nicht gerendert werden: {err}"),
            };
            send_ephemeral_followup(client.as_ref(), &interaction, &msg).await;
            return;
        }
    };

    let disabled_cid = truncate_custom_id(&format!("{JAIL_UI_PREFIX}paid:{target_id}:{owner_id}"));
    let components = vec![ActionRow {
        components: vec![Component::Button {
            custom_id: disabled_cid,
            label: pick(locale, "Bail Paid", "Kefalet Ödendi", "Kaution bezahlt").to_string(),
            style: ButtonStyle::Secondary,
            disabled: true,
            url: None,
        }],
    }];
    let filename = output_filename("jail_released", &rendered);
    let embed = media_embed(
        pick(locale, "Bail Paid!", "Kefalet Ödendi!", "Kaution bezahlt!"),
        &filename,
        0x22C55E,
        payer_name,
        payer_avatar,
    );
    let content = match locale {
        Locale::En => format!("Bail paid by <@{payer_id}>!"),
        Locale::Tr => format!("Kefalet <@{payer_id}> tarafından ödendi!"),
        Locale::De => format!("Kaution bezahlt von <@{payer_id}>!"),
    };
    edit_media_response(
        client.as_ref(),
        &interaction,
        content,
        embed,
        &filename,
        rendered,
        components,
    )
    .await;
}

async fn handle_quote_message(
    svc: Arc<MediaService>,
    client: Arc<dyn DiscordClient>,
    interaction: Interaction,
) {
    let locale = Locale::from_interaction(&interaction);
    let Some(data) = interaction.application_command_data() else {
        reply_ephemeral(client.as_ref(), &interaction, invalid_payload_msg(locale)).await;
        return;
    };
    let Some(msg) = data.get_target_message() else {
        reply_ephemeral(
            client.as_ref(),
            &interaction,
            pick(
                locale,
                "Could not resolve the target message.",
                "Hedef mesaj çözümlenemedi.",
                "Die Zielnachricht konnte nicht aufgelöst werden.",
            ),
        )
        .await;
        return;
    };
    let quote_text = msg.content.trim().to_string();
    if quote_text.is_empty() {
        reply_ephemeral(
            client.as_ref(),
            &interaction,
            pick(
                locale,
                "That message has no text to quote.",
                "Bu mesajda alıntılanacak metin yok.",
                "Diese Nachricht enthält keinen Text zum Zitieren.",
            ),
        )
        .await;
        return;
    }

    let author_display = if !msg.author_global_name.trim().is_empty() {
        msg.author_global_name.trim().to_string()
    } else if !msg.author_username.trim().is_empty() {
        msg.author_username.trim().to_string()
    } else {
        pick(locale, "Anonymous", "Anonim", "Anonym").to_string()
    };
    let author_handle = msg.author_username.trim().to_string();
    let date_str = msg.timestamp.format("%b %-d, %Y").to_string();
    let author_id = msg.author_id.clone();
    let direct_avatar = msg.author_avatar_url.clone();

    if !defer_response(client.as_ref(), &interaction).await {
        return;
    }

    let avatar_url = if !direct_avatar.trim().is_empty() {
        direct_avatar
    } else {
        match client.user_avatar_url(&author_id).await {
            Ok(u) => u,
            Err(err) => {
                edit_error(
                    client.as_ref(),
                    &interaction,
                    &resolve_author_avatar_err_msg(locale, &err),
                )
                .await;
                return;
            }
        }
    };

    let avatar_bytes = match svc.fetcher.fetch_image(&avatar_url).await {
        Ok(b) => b,
        Err(err) => {
            edit_error(
                client.as_ref(),
                &interaction,
                &fetch_avatar_err_msg(locale, &err),
            )
            .await;
            return;
        }
    };
    let rendered = match helpers::run_bounded_render(move || {
        image_engine::render_quote_card(
            &avatar_bytes,
            &quote_text,
            &author_display,
            &author_handle,
            &date_str,
        )
    })
    .await
    {
        Ok(b) => b,
        Err(err) => {
            edit_error(
                client.as_ref(),
                &interaction,
                &render_quote_err_msg(locale, &err),
            )
            .await;
            return;
        }
    };

    let (_, invoker_name, invoker_avatar) = helpers::invoker_info(&interaction);
    let filename = output_filename("quote", &rendered);
    let embed = media_embed(
        pick(locale, "Quote", "Alıntı", "Zitat"),
        &filename,
        0xE8C468,
        invoker_name,
        invoker_avatar,
    );
    edit_media_response(
        client.as_ref(),
        &interaction,
        String::new(),
        embed,
        &filename,
        rendered,
        Vec::new(),
    )
    .await;
}

async fn handle_quote_slash(
    svc: Arc<MediaService>,
    client: Arc<dyn DiscordClient>,
    interaction: Interaction,
) {
    let locale = Locale::from_interaction(&interaction);
    let Some(data) = interaction.application_command_data() else {
        reply_ephemeral(client.as_ref(), &interaction, invalid_payload_msg(locale)).await;
        return;
    };
    let Some(text) = data
        .get_string("text")
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        reply_ephemeral(
            client.as_ref(),
            &interaction,
            pick(
                locale,
                "Please provide quote text.",
                "Lütfen bir alıntı metni gir.",
                "Bitte gib einen Zitattext an.",
            ),
        )
        .await;
        return;
    };
    let quote_text = text.to_string();

    let (invoker_id, invoker_name, invoker_avatar) = helpers::invoker_info(&interaction);
    let (author_id, author_display, author_handle, initial_avatar) =
        if let Some(uid) = data.get_user_id("user") {
            let resolved = data.get_resolved_user(uid);
            let display = resolved
                .map(resolved_display_name)
                .unwrap_or_else(|| "User".to_string());
            let handle = resolved.map(|u| u.username.clone()).unwrap_or_default();
            let av = resolved.map(|u| u.avatar_url.clone()).unwrap_or_default();
            (uid.to_string(), display, handle, av)
        } else {
            let handle = interaction
                .member
                .as_ref()
                .and_then(|m| m.user.as_ref())
                .or(interaction.user.as_ref())
                .map(|u| u.username.clone())
                .unwrap_or_default();
            (
                invoker_id,
                invoker_name.clone(),
                handle,
                invoker_avatar.clone(),
            )
        };

    if !defer_response(client.as_ref(), &interaction).await {
        return;
    }

    let avatar_url = if !initial_avatar.trim().is_empty() {
        initial_avatar
    } else {
        match client.user_avatar_url(&author_id).await {
            Ok(u) => u,
            Err(err) => {
                edit_error(
                    client.as_ref(),
                    &interaction,
                    &resolve_author_avatar_err_msg(locale, &err),
                )
                .await;
                return;
            }
        }
    };
    let avatar_bytes = match svc.fetcher.fetch_image(&avatar_url).await {
        Ok(b) => b,
        Err(err) => {
            edit_error(
                client.as_ref(),
                &interaction,
                &fetch_avatar_err_msg(locale, &err),
            )
            .await;
            return;
        }
    };
    let date_str = Utc::now().format("%b %-d, %Y").to_string();
    let rendered = match helpers::run_bounded_render(move || {
        image_engine::render_quote_card(
            &avatar_bytes,
            &quote_text,
            &author_display,
            &author_handle,
            &date_str,
        )
    })
    .await
    {
        Ok(b) => b,
        Err(err) => {
            edit_error(
                client.as_ref(),
                &interaction,
                &render_quote_err_msg(locale, &err),
            )
            .await;
            return;
        }
    };

    let filename = output_filename("quote", &rendered);
    let embed = media_embed(
        pick(locale, "Quote", "Alıntı", "Zitat"),
        &filename,
        0xE8C468,
        invoker_name,
        invoker_avatar,
    );
    edit_media_response(
        client.as_ref(),
        &interaction,
        String::new(),
        embed,
        &filename,
        rendered,
        Vec::new(),
    )
    .await;
}

async fn handle_trigger(
    svc: Arc<MediaService>,
    client: Arc<dyn DiscordClient>,
    interaction: Interaction,
) {
    let locale = Locale::from_interaction(&interaction);
    let Some(data) = interaction.application_command_data() else {
        reply_ephemeral(client.as_ref(), &interaction, invalid_payload_msg(locale)).await;
        return;
    };
    let source = match resolve_source_image_url(client.as_ref(), &interaction, data, locale).await {
        Ok(s) => s,
        Err(msg) => {
            reply_ephemeral(client.as_ref(), &interaction, &msg).await;
            return;
        }
    };
    if !defer_response(client.as_ref(), &interaction).await {
        return;
    }
    let img_bytes = match svc.fetcher.fetch_image(&source.url).await {
        Ok(b) => b,
        Err(err) => {
            edit_error(
                client.as_ref(),
                &interaction,
                &fetch_image_err_msg(locale, &err),
            )
            .await;
            return;
        }
    };
    let rendered =
        match helpers::run_bounded_render(move || image_engine::render_triggered_gif(&img_bytes))
            .await
        {
            Ok(b) => b,
            Err(err) => {
                edit_error(
                    client.as_ref(),
                    &interaction,
                    &render_gif_err_msg(locale, &err),
                )
                .await;
                return;
            }
        };
    let (_, invoker_name, invoker_avatar) = helpers::invoker_info(&interaction);
    let embed = media_embed(
        pick(locale, "TRIGGERED", "TETİKLENDİ", "AUSGELÖST"),
        "triggered.gif",
        0xE01122,
        invoker_name,
        invoker_avatar,
    );
    edit_media_response(
        client.as_ref(),
        &interaction,
        String::new(),
        embed,
        "triggered.gif",
        rendered,
        Vec::new(),
    )
    .await;
}

async fn handle_bonkify(
    svc: Arc<MediaService>,
    client: Arc<dyn DiscordClient>,
    interaction: Interaction,
) {
    let locale = Locale::from_interaction(&interaction);
    let Some(data) = interaction.application_command_data() else {
        reply_ephemeral(client.as_ref(), &interaction, invalid_payload_msg(locale)).await;
        return;
    };
    let Some(target_id) = data.get_user_id("target") else {
        reply_ephemeral(
            client.as_ref(),
            &interaction,
            pick(
                locale,
                "Please select a target user.",
                "Lütfen bir hedef kullanıcı seç.",
                "Bitte wähle einen Zielbenutzer aus.",
            ),
        )
        .await;
        return;
    };
    let (invoker_id, invoker_name, invoker_avatar) = helpers::invoker_info(&interaction);
    let bonker_id = data
        .get_user_id("bonker")
        .unwrap_or(&invoker_id)
        .to_string();

    let (bonker_url, _) = match resolve_user_avatar(client.as_ref(), data, &bonker_id, locale).await
    {
        Ok(v) => v,
        Err(err) => {
            reply_ephemeral(client.as_ref(), &interaction, &err).await;
            return;
        }
    };
    let (target_url, _) = match resolve_user_avatar(client.as_ref(), data, target_id, locale).await
    {
        Ok(v) => v,
        Err(err) => {
            reply_ephemeral(client.as_ref(), &interaction, &err).await;
            return;
        }
    };

    if !defer_response(client.as_ref(), &interaction).await {
        return;
    }

    let (bonker_bytes, target_bytes) = match tokio::try_join!(
        svc.fetcher.fetch_image(&bonker_url),
        svc.fetcher.fetch_image(&target_url)
    ) {
        Ok(pair) => pair,
        Err(err) => {
            let msg = match locale {
                Locale::En => format!("Could not fetch avatars: {err}"),
                Locale::Tr => format!("Avatarlar alınamadı: {err}"),
                Locale::De => format!("Avatare konnten nicht geladen werden: {err}"),
            };
            edit_error(client.as_ref(), &interaction, &msg).await;
            return;
        }
    };

    let rendered = match helpers::run_bounded_render(move || {
        image_engine::render_bonkify(&bonker_bytes, &target_bytes)
    })
    .await
    {
        Ok(b) => b,
        Err(err) => {
            let msg = match locale {
                Locale::En => format!("Could not render bonk image: {err}"),
                Locale::Tr => format!("Bonk görseli oluşturulamadı: {err}"),
                Locale::De => format!("Bonk-Bild konnte nicht gerendert werden: {err}"),
            };
            edit_error(client.as_ref(), &interaction, &msg).await;
            return;
        }
    };

    let filename = output_filename("bonk", &rendered);
    let embed = media_embed("BONK!", &filename, 0xFF7A45, invoker_name, invoker_avatar);
    edit_media_response(
        client.as_ref(),
        &interaction,
        String::new(),
        embed,
        &filename,
        rendered,
        Vec::new(),
    )
    .await;
}

async fn handle_blur(
    svc: Arc<MediaService>,
    client: Arc<dyn DiscordClient>,
    interaction: Interaction,
) {
    let locale = Locale::from_interaction(&interaction);
    let Some(data) = interaction.application_command_data() else {
        reply_ephemeral(client.as_ref(), &interaction, invalid_payload_msg(locale)).await;
        return;
    };
    let source = match resolve_source_image_url(client.as_ref(), &interaction, data, locale).await {
        Ok(s) => s,
        Err(msg) => {
            reply_ephemeral(client.as_ref(), &interaction, &msg).await;
            return;
        }
    };
    let strength = data.get_int("strength").unwrap_or(8).clamp(1, 20) as u8;
    if !defer_response(client.as_ref(), &interaction).await {
        return;
    }
    let img_bytes = match svc.fetcher.fetch_image(&source.url).await {
        Ok(b) => b,
        Err(err) => {
            edit_error(
                client.as_ref(),
                &interaction,
                &fetch_image_err_msg(locale, &err),
            )
            .await;
            return;
        }
    };
    let rendered =
        match helpers::run_bounded_render(move || image_engine::apply_blur(&img_bytes, strength))
            .await
        {
            Ok(b) => b,
            Err(err) => {
                let msg = match locale {
                    Locale::En => format!("Could not blur image: {err}"),
                    Locale::Tr => format!("Görsel bulanıklaştırılamadı: {err}"),
                    Locale::De => format!("Bild konnte nicht weichgezeichnet werden: {err}"),
                };
                edit_error(client.as_ref(), &interaction, &msg).await;
                return;
            }
        };
    let filename = output_filename("blur", &rendered);
    let (_, invoker_name, invoker_avatar) = helpers::invoker_info(&interaction);
    let embed = media_embed(
        pick(locale, "Blur", "Bulanıklık", "Weichzeichnen"),
        &filename,
        svc.default_embed_color,
        invoker_name,
        invoker_avatar,
    );
    edit_media_response(
        client.as_ref(),
        &interaction,
        String::new(),
        embed,
        &filename,
        rendered,
        Vec::new(),
    )
    .await;
}

async fn handle_pixelate(
    svc: Arc<MediaService>,
    client: Arc<dyn DiscordClient>,
    interaction: Interaction,
) {
    let locale = Locale::from_interaction(&interaction);
    let Some(data) = interaction.application_command_data() else {
        reply_ephemeral(client.as_ref(), &interaction, invalid_payload_msg(locale)).await;
        return;
    };
    let source = match resolve_source_image_url(client.as_ref(), &interaction, data, locale).await {
        Ok(s) => s,
        Err(msg) => {
            reply_ephemeral(client.as_ref(), &interaction, &msg).await;
            return;
        }
    };
    let size = data.get_int("size").unwrap_or(12).clamp(4, 48) as u32;
    if !defer_response(client.as_ref(), &interaction).await {
        return;
    }
    let img_bytes = match svc.fetcher.fetch_image(&source.url).await {
        Ok(b) => b,
        Err(err) => {
            edit_error(
                client.as_ref(),
                &interaction,
                &fetch_image_err_msg(locale, &err),
            )
            .await;
            return;
        }
    };
    let rendered =
        match helpers::run_bounded_render(move || image_engine::apply_pixelate(&img_bytes, size))
            .await
        {
            Ok(b) => b,
            Err(err) => {
                let msg = match locale {
                    Locale::En => format!("Could not pixelate image: {err}"),
                    Locale::Tr => format!("Görsel pikselleştirilemedi: {err}"),
                    Locale::De => format!("Bild konnte nicht verpixelt werden: {err}"),
                };
                edit_error(client.as_ref(), &interaction, &msg).await;
                return;
            }
        };
    let filename = output_filename("pixelate", &rendered);
    let (_, invoker_name, invoker_avatar) = helpers::invoker_info(&interaction);
    let embed = media_embed(
        pick(locale, "Pixelate", "Pikselleştir", "Verpixeln"),
        &filename,
        svc.default_embed_color,
        invoker_name,
        invoker_avatar,
    );
    edit_media_response(
        client.as_ref(),
        &interaction,
        String::new(),
        embed,
        &filename,
        rendered,
        Vec::new(),
    )
    .await;
}

async fn handle_invert(
    svc: Arc<MediaService>,
    client: Arc<dyn DiscordClient>,
    interaction: Interaction,
) {
    let locale = Locale::from_interaction(&interaction);
    let Some(data) = interaction.application_command_data() else {
        reply_ephemeral(client.as_ref(), &interaction, invalid_payload_msg(locale)).await;
        return;
    };
    let source = match resolve_source_image_url(client.as_ref(), &interaction, data, locale).await {
        Ok(s) => s,
        Err(msg) => {
            reply_ephemeral(client.as_ref(), &interaction, &msg).await;
            return;
        }
    };
    if !defer_response(client.as_ref(), &interaction).await {
        return;
    }
    let img_bytes = match svc.fetcher.fetch_image(&source.url).await {
        Ok(b) => b,
        Err(err) => {
            edit_error(
                client.as_ref(),
                &interaction,
                &fetch_image_err_msg(locale, &err),
            )
            .await;
            return;
        }
    };
    let rendered =
        match helpers::run_bounded_render(move || image_engine::apply_invert(&img_bytes)).await {
            Ok(b) => b,
            Err(err) => {
                let msg = match locale {
                    Locale::En => format!("Could not invert image: {err}"),
                    Locale::Tr => format!("Görselin renkleri ters çevrilemedi: {err}"),
                    Locale::De => format!("Bildfarben konnten nicht umgekehrt werden: {err}"),
                };
                edit_error(client.as_ref(), &interaction, &msg).await;
                return;
            }
        };
    let filename = output_filename("invert", &rendered);
    let (_, invoker_name, invoker_avatar) = helpers::invoker_info(&interaction);
    let embed = media_embed(
        pick(locale, "Invert", "Ters Çevir", "Invertieren"),
        &filename,
        svc.default_embed_color,
        invoker_name,
        invoker_avatar,
    );
    edit_media_response(
        client.as_ref(),
        &interaction,
        String::new(),
        embed,
        &filename,
        rendered,
        Vec::new(),
    )
    .await;
}
