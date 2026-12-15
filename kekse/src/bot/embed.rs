use thiserror::Error;

use super::types::{Embed, EmbedFooter};

pub const DEFAULT_EMBED_COLOR: u32 = 0x5865F2;

#[derive(Debug, Clone, Error, PartialEq, Eq)]
#[error("color must be a 6-digit hex code like #5865F2")]
pub struct InvalidHexColorError;

pub fn truncate_runes(s: &str, max_runes: usize) -> String {
    if max_runes == 0 {
        return String::new();
    }
    let count = s.chars().count();
    if count <= max_runes {
        return s.to_string();
    }
    if max_runes <= 3 {
        return s.chars().take(max_runes).collect();
    }
    let mut out: String = s.chars().take(max_runes - 3).collect();
    out.push_str("...");
    out
}

pub fn parse_hex_color(raw: &str, fallback: u32) -> Result<u32, InvalidHexColorError> {
    let s = raw.trim();
    if s.is_empty() {
        return Ok(fallback);
    }
    let s = s.strip_prefix('#').unwrap_or(s);
    if s.len() != 6 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(InvalidHexColorError);
    }
    u32::from_str_radix(s, 16).map_err(|_| InvalidHexColorError)
}

pub fn apply_guild_theme(
    embed: &mut Embed,
    color_hex: &str,
    footer: &str,
    fallback_color: u32,
) {
    let color = parse_hex_color(color_hex, fallback_color).unwrap_or(fallback_color);
    embed.color = Some(color);
    let trimmed_footer = footer.trim();
    if !trimmed_footer.is_empty() {
        embed.footer = Some(EmbedFooter {
            text: truncate_runes(trimmed_footer, 2048),
            icon_url: String::new(),
        });
    }
}
