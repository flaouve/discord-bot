use std::time::Duration;

use async_trait::async_trait;
use rand::seq::SliceRandom;
use serde::Deserialize;
use tracing::warn;

pub const MAX_GIF_BODY_BYTES: usize = 256 * 1024;
pub const MAX_GIF_URL_LEN: usize = 512;

const REQUEST_TIMEOUT: Duration = Duration::from_millis(1500);
const TOTAL_FETCH_TIMEOUT: Duration = Duration::from_millis(2000);
const USER_AGENT: &str = "kekse-bot/0.1";

#[async_trait]
pub trait GifProvider: Send + Sync {
    async fn fetch_gif(&self, category: &str) -> Result<String, String>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GifEndpoint {
    NekosBest(&'static str),
    OtakuGifs(&'static str),
}

impl GifEndpoint {
    pub fn url(self) -> String {
        match self {
            Self::NekosBest(cat) => format!("https://nekos.best/api/v2/{cat}"),
            Self::OtakuGifs(cat) => format!("https://api.otakugifs.xyz/gif?reaction={cat}"),
        }
    }

    pub fn parse_response(self, body: &[u8]) -> Result<String, String> {
        match self {
            Self::NekosBest(_) => parse_nekos_best_response(body),
            Self::OtakuGifs(_) => parse_otakugifs_response(body),
        }
    }
}

#[derive(Debug, Deserialize)]
struct NekosBestItem {
    url: String,
}

#[derive(Debug, Deserialize)]
struct NekosBestResponse {
    results: Vec<NekosBestItem>,
}

#[derive(Debug, Deserialize)]
struct OtakuGifsResponse {
    url: String,
}

/// Validates that a GIF URL uses HTTPS on default port 443 with no credentials,
/// has a non-empty host, fits within `MAX_GIF_URL_LEN`, and contains no whitespace
/// or control characters.
pub fn validate_gif_url(url: &str) -> Result<String, String> {
    if url.len() > MAX_GIF_URL_LEN {
        return Err(format!(
            "gif url length {} exceeds max {MAX_GIF_URL_LEN}",
            url.len()
        ));
    }
    if url
        .chars()
        .any(|c| c.is_whitespace() || c.is_control())
    {
        return Err("gif url contains whitespace or control characters".to_string());
    }
    let parsed = reqwest::Url::parse(url).map_err(|e| format!("invalid gif url: {e}"))?;
    if parsed.scheme() != "https" {
        return Err("gif url must use https".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("gif url must not contain credentials".to_string());
    }
    if parsed.host_str().is_none_or(str::is_empty) {
        return Err("gif url is missing a host".to_string());
    }
    if !matches!(parsed.port(), None | Some(443)) {
        return Err("gif url must use the default https port".to_string());
    }
    Ok(url.to_string())
}

pub fn parse_nekos_best_response(body: &[u8]) -> Result<String, String> {
    let parsed: NekosBestResponse =
        serde_json::from_slice(body).map_err(|e| format!("invalid nekos.best json: {e}"))?;
    let first = parsed
        .results
        .into_iter()
        .next()
        .ok_or_else(|| "nekos.best returned empty results".to_string())?;
    validate_gif_url(&first.url)
}

pub fn parse_otakugifs_response(body: &[u8]) -> Result<String, String> {
    let parsed: OtakuGifsResponse =
        serde_json::from_slice(body).map_err(|e| format!("invalid otakugifs json: {e}"))?;
    validate_gif_url(&parsed.url)
}

/// Returns all supported live API endpoints for a primary reaction or secondary counter-reaction.
pub fn endpoints_for_category(category: &str) -> Vec<GifEndpoint> {
    use GifEndpoint::{NekosBest, OtakuGifs};

    match category.trim().to_ascii_lowercase().as_str() {
        "hug" | "comfort" => vec![NekosBest("hug"), OtakuGifs("hug")],
        "kiss" => vec![NekosBest("kiss"), OtakuGifs("kiss")],
        "slap" => vec![NekosBest("slap"), OtakuGifs("slap")],
        "bonk" => vec![NekosBest("bonk"), OtakuGifs("bonk")],
        "pat" => vec![NekosBest("pat"), OtakuGifs("pat")],
        "cuddle" => vec![NekosBest("cuddle"), OtakuGifs("cuddle")],
        "poke" => vec![NekosBest("poke"), OtakuGifs("poke")],
        "bite" => vec![NekosBest("bite"), OtakuGifs("bite")],
        "highfive" => vec![NekosBest("highfive"), OtakuGifs("highfive")],
        "punch" => vec![NekosBest("punch"), OtakuGifs("punch")],
        "kick" => vec![NekosBest("kick"), OtakuGifs("kick")],
        "wave" => vec![NekosBest("wave"), OtakuGifs("wave")],
        "stare" => vec![NekosBest("stare"), OtakuGifs("stare")],
        "yeet" => vec![NekosBest("yeet"), OtakuGifs("yeet")],
        "cry" => vec![NekosBest("cry"), OtakuGifs("cry")],
        "dance" | "join_dance" => vec![NekosBest("dance"), OtakuGifs("dance")],
        "bully" => vec![OtakuGifs("bully")],
        // Secondary counter-reaction categories
        "blush" => vec![NekosBest("blush"), OtakuGifs("blush")],
        "revenge" => vec![
            NekosBest("slap"),
            NekosBest("kick"),
            OtakuGifs("slap"),
            OtakuGifs("kick"),
        ],
        "hurt" => vec![
            NekosBest("cry"),
            NekosBest("pout"),
            OtakuGifs("cry"),
            OtakuGifs("pout"),
        ],
        "dodge" => vec![
            NekosBest("smug"),
            NekosBest("run"),
            OtakuGifs("smug"),
            OtakuGifs("run"),
        ],
        "stare_back" => vec![
            NekosBest("stare"),
            OtakuGifs("stare"),
            OtakuGifs("angrystare"),
        ],
        "counter_bully" => vec![
            NekosBest("slap"),
            NekosBest("baka"),
            OtakuGifs("bonk"),
            OtakuGifs("slap"),
            OtakuGifs("baka"),
        ],
        _ => Vec::new(),
    }
}

pub struct HttpGifProvider {
    client: reqwest::Client,
}

impl Default for HttpGifProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl HttpGifProvider {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .timeout(REQUEST_TIMEOUT)
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(USER_AGENT)
            .build()
            .expect("failed to build HTTP client for GifProvider");
        Self { client }
    }

    /// Queries live providers in randomized order, returning `Err` if all fail.
    pub async fn fetch_gif_live(&self, category: &str) -> Result<String, String> {
        let mut endpoints = endpoints_for_category(category);
        if endpoints.is_empty() {
            return Err(format!("unsupported gif category: {category}"));
        }
        {
            let mut rng = rand::thread_rng();
            endpoints.shuffle(&mut rng);
        }

        let mut last_err = String::from("no gif endpoints succeeded");
        for endpoint in endpoints {
            match self.fetch_endpoint(endpoint).await {
                Ok(url) => return Ok(url),
                Err(err) => {
                    warn!(
                        category,
                        endpoint = %endpoint.url(),
                        error = %err,
                        "gif provider attempt failed"
                    );
                    last_err = err;
                }
            }
        }
        Err(last_err)
    }

    async fn fetch_endpoint(&self, endpoint: GifEndpoint) -> Result<String, String> {
        let resp = self
            .client
            .get(endpoint.url())
            .send()
            .await
            .map_err(|e| format!("gif request failed: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("gif endpoint returned HTTP {}", resp.status()));
        }
        let body = read_body_capped(resp, MAX_GIF_BODY_BYTES).await?;
        endpoint.parse_response(&body)
    }
}

async fn read_body_capped(mut resp: reqwest::Response, max_bytes: usize) -> Result<Vec<u8>, String> {
    if let Some(len) = resp.content_length() {
        if len > max_bytes as u64 {
            return Err(format!(
                "gif response content-length {len} exceeds {max_bytes} bytes"
            ));
        }
    }
    let mut buf = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("gif response chunk read failed: {e}"))?
    {
        if buf.len().saturating_add(chunk.len()) > max_bytes {
            return Err(format!("gif response body exceeds {max_bytes} bytes"));
        }
        buf.extend_from_slice(&chunk);
    }
    Ok(buf)
}

#[async_trait]
impl GifProvider for HttpGifProvider {
    async fn fetch_gif(&self, category: &str) -> Result<String, String> {
        match tokio::time::timeout(TOTAL_FETCH_TIMEOUT, self.fetch_gif_live(category)).await {
            Ok(res) => res,
            Err(_) => {
                warn!(
                    category,
                    timeout_ms = TOTAL_FETCH_TIMEOUT.as_millis() as u64,
                    "gif fetch exceeded total timeout budget"
                );
                Err(format!(
                    "gif fetch timed out after {}ms",
                    TOTAL_FETCH_TIMEOUT.as_millis()
                ))
            }
        }
    }
}
