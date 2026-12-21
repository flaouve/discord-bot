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

pub fn apply_guild_theme(embed: &mut Embed, color_hex: &str, footer: &str, fallback_color: u32) {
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

pub fn status_badge(enabled: bool) -> &'static str {
    if enabled {
        "🟢 ON"
    } else {
        "⚪ OFF"
    }
}

pub fn channel_status(id: &str, fallback: &str) -> String {
    if id.is_empty() {
        format!("⚪ {fallback}")
    } else {
        format!("🟢 <#{id}>")
    }
}

pub fn role_status(id: &str) -> String {
    if id.is_empty() {
        "⚪ Not set".to_string()
    } else {
        format!("🟢 <@&{id}>")
    }
}

pub fn append_footer_note(embed: &mut Embed, note: &str) {
    let note = note.trim();
    if note.is_empty() {
        return;
    }
    let existing = embed
        .footer
        .as_ref()
        .map(|f| f.text.trim())
        .unwrap_or("");
    let merged = if existing.is_empty() {
        note.to_string()
    } else {
        format!("{note} • {existing}")
    };
    embed.footer = Some(EmbedFooter {
        text: truncate_runes(&merged, 2048),
        icon_url: embed
            .footer
            .as_ref()
            .map(|f| f.icon_url.clone())
            .unwrap_or_default(),
    });
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EmbedTrimOrder {
    FieldsFirst,
    DescriptionFirst,
}

pub fn embed_total_chars(embed: &Embed) -> usize {
    embed.title.chars().count()
        + embed.description.chars().count()
        + embed
            .fields
            .iter()
            .map(|f| f.name.chars().count() + f.value.chars().count())
            .sum::<usize>()
        + embed
            .footer
            .as_ref()
            .map(|f| f.text.chars().count())
            .unwrap_or(0)
}

fn trim_chars_from(s: &mut String, excess: &mut usize) {
    if *excess == 0 || s.is_empty() {
        return;
    }
    let before = s.chars().count();
    let cut = (*excess).min(before);
    *s = truncate_runes(s, before - cut);
    let after = s.chars().count();
    *excess = excess.saturating_sub(before - after);
}

pub fn sanitize_embed_bounds(embed: &mut Embed) {
    sanitize_embed_bounds_with_order(embed, EmbedTrimOrder::FieldsFirst);
}

pub fn sanitize_embed_bounds_with_order(embed: &mut Embed, order: EmbedTrimOrder) {
    const MAX_TITLE: usize = 256;
    const MAX_DESC: usize = 4096;
    const MAX_FIELDS: usize = 25;
    const MAX_FIELD_NAME: usize = 256;
    const MAX_FIELD_VALUE: usize = 1024;
    const MAX_FOOTER: usize = 2048;
    const MAX_TOTAL: usize = 6000;

    embed.title = truncate_runes(&embed.title, MAX_TITLE);
    embed.description = truncate_runes(&embed.description, MAX_DESC);
    embed.fields.truncate(MAX_FIELDS);
    for field in &mut embed.fields {
        field.name = truncate_runes(&field.name, MAX_FIELD_NAME);
        field.value = truncate_runes(&field.value, MAX_FIELD_VALUE);
    }
    if let Some(footer) = &mut embed.footer {
        footer.text = truncate_runes(&footer.text, MAX_FOOTER);
    }

    let total = embed_total_chars(embed);
    if total <= MAX_TOTAL {
        return;
    }

    let mut excess = total - MAX_TOTAL;

    match order {
        EmbedTrimOrder::FieldsFirst => {
            for field in embed.fields.iter_mut().rev() {
                if excess == 0 {
                    break;
                }
                trim_chars_from(&mut field.value, &mut excess);
            }
            while excess > 0 && !embed.fields.is_empty() {
                let f = embed.fields.pop().unwrap();
                let freed = f.name.chars().count() + f.value.chars().count();
                excess = excess.saturating_sub(freed);
            }
            trim_chars_from(&mut embed.description, &mut excess);
            if let Some(footer) = &mut embed.footer {
                trim_chars_from(&mut footer.text, &mut excess);
            }
            trim_chars_from(&mut embed.title, &mut excess);
        }
        EmbedTrimOrder::DescriptionFirst => {
            trim_chars_from(&mut embed.description, &mut excess);
            if let Some(footer) = &mut embed.footer {
                trim_chars_from(&mut footer.text, &mut excess);
            }
            for field in embed.fields.iter_mut().rev() {
                if excess == 0 {
                    break;
                }
                trim_chars_from(&mut field.value, &mut excess);
                if excess == 0 {
                    break;
                }
                trim_chars_from(&mut field.name, &mut excess);
            }
            trim_chars_from(&mut embed.title, &mut excess);
        }
    }
}

#[cfg(test)]
mod embed_bounds_tests {
    use super::*;
    use crate::bot::types::EmbedField;

    #[test]
    fn sanitize_embed_bounds_counts_unicode_chars_not_bytes() {
        // 3000 German umlauts = 3000 chars, 6000 UTF-8 bytes; must not be truncated prematurely.
        let mut embed = Embed {
            title: "Ü".repeat(200),
            description: "ä".repeat(3000),
            fields: vec![EmbedField {
                name: "Field".to_string(),
                value: "ö".repeat(1000),
                inline: false,
            }],
            footer: Some(EmbedFooter {
                text: "ß".repeat(1500),
                icon_url: String::new(),
            }),
            ..Default::default()
        };
        let before = embed_total_chars(&embed);
        assert_eq!(before, 5705);
        sanitize_embed_bounds(&mut embed);
        assert_eq!(embed_total_chars(&embed), 5705);
    }

    #[test]
    fn sanitize_embed_bounds_description_first_preserves_fields() {
        let mut embed = Embed {
            title: "T".repeat(200),
            description: "D".repeat(4000),
            fields: vec![
                EmbedField {
                    name: "F1".to_string(),
                    value: "A".repeat(1000),
                    inline: false,
                },
                EmbedField {
                    name: "F2".to_string(),
                    value: "B".repeat(1000),
                    inline: false,
                },
            ],
            ..Default::default()
        };
        sanitize_embed_bounds_with_order(&mut embed, EmbedTrimOrder::DescriptionFirst);
        assert!(embed_total_chars(&embed) <= 6000);
        assert_eq!(embed.fields[0].value.chars().count(), 1000);
        assert_eq!(embed.fields[1].value.chars().count(), 1000);
        assert!(embed.description.chars().count() < 4000);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::types::EmbedField;

    #[test]
    fn truncate_runes_handles_zero_short_exact_ellipsis_and_utf8() {
        assert_eq!(truncate_runes("abcdef", 0), "");
        assert_eq!(truncate_runes("abc", 3), "abc");
        assert_eq!(truncate_runes("abcd", 3), "abc");
        assert_eq!(truncate_runes("abcdef", 5), "ab...");
        assert_eq!(truncate_runes("🍪🍪🍪🍪🍪", 4), "🍪...");
    }

    #[test]
    fn parse_hex_color_validates_format_and_uses_fallback() {
        let fallback = 0x112233;
        assert_eq!(parse_hex_color("", fallback), Ok(fallback));
        assert_eq!(parse_hex_color("   \t\n ", fallback), Ok(fallback));
        assert_eq!(parse_hex_color("#5865F2", fallback), Ok(0x5865F2));
        assert_eq!(parse_hex_color("5865f2", fallback), Ok(0x5865F2));
        assert_eq!(parse_hex_color("#fff", fallback), Err(InvalidHexColorError));
        assert_eq!(
            parse_hex_color("#1234567", fallback),
            Err(InvalidHexColorError)
        );
        assert_eq!(
            parse_hex_color("#GGGGGG", fallback),
            Err(InvalidHexColorError)
        );
    }

    #[test]
    fn apply_guild_theme_sets_color_footer_fallback_and_truncates() {
        let fallback = 0xAABBCC;

        let mut themed = Embed::default();
        apply_guild_theme(&mut themed, "#5865F2", "  Guild footer  ", fallback);
        assert_eq!(themed.color, Some(0x5865F2));
        assert_eq!(
            themed.footer.as_ref().map(|f| f.text.as_str()),
            Some("Guild footer")
        );

        let mut invalid = Embed::default();
        apply_guild_theme(&mut invalid, "not-a-color", "   ", fallback);
        assert_eq!(invalid.color, Some(fallback));
        assert!(invalid.footer.is_none());

        let mut truncated = Embed::default();
        let long_footer = "x".repeat(2100);
        apply_guild_theme(&mut truncated, "", &long_footer, fallback);
        assert_eq!(truncated.color, Some(fallback));
        assert_eq!(
            truncated.footer.as_ref().map(|f| f.text.chars().count()),
            Some(2048)
        );
    }

    #[test]
    fn status_helpers_format_expected_badges() {
        assert_eq!(status_badge(true), "🟢 ON");
        assert_eq!(status_badge(false), "⚪ OFF");

        assert_eq!(channel_status("", "Not configured"), "⚪ Not configured");
        assert_eq!(channel_status("123456", "Not configured"), "🟢 <#123456>");

        assert_eq!(role_status(""), "⚪ Not set");
        assert_eq!(role_status("987654"), "🟢 <@&987654>");
    }

    #[test]
    fn append_footer_note_merges_and_truncates() {
        let mut embed = Embed::default();
        append_footer_note(&mut embed, "Expires in 60s");
        assert_eq!(
            embed.footer.as_ref().unwrap().text,
            "Expires in 60s"
        );

        append_footer_note(&mut embed, "Admin only");
        assert_eq!(
            embed.footer.as_ref().unwrap().text,
            "Admin only • Expires in 60s"
        );

        let mut big = Embed {
            footer: Some(EmbedFooter {
                text: "é".repeat(2040),
                icon_url: String::new(),
            }),
            ..Default::default()
        };
        append_footer_note(&mut big, "Note");
        assert!(big.footer.as_ref().unwrap().text.chars().count() <= 2048);
    }

    #[test]
    fn sanitize_embed_bounds_truncates_utf8_and_caps_total() {
        let mut embed = Embed {
            title: "🍪".repeat(300),
            description: "ü".repeat(4500),
            fields: (0..30)
                .map(|i| EmbedField {
                    name: format!("f{i}-{}", "ä".repeat(300)),
                    value: "ö".repeat(1200),
                    inline: false,
                })
                .collect(),
            footer: Some(EmbedFooter {
                text: "ß".repeat(2200),
                icon_url: String::new(),
            }),
            ..Default::default()
        };

        sanitize_embed_bounds(&mut embed);

        assert!(embed.title.chars().count() <= 256);
        assert!(embed.description.chars().count() <= 4096);
        assert!(embed.fields.len() <= 25);
        for f in &embed.fields {
            assert!(f.name.chars().count() <= 256);
            assert!(f.value.chars().count() <= 1024);
        }
        assert!(embed.footer.as_ref().unwrap().text.chars().count() <= 2048);

        let total: usize = embed.title.chars().count()
            + embed.description.chars().count()
            + embed
                .fields
                .iter()
                .map(|f| f.name.chars().count() + f.value.chars().count())
                .sum::<usize>()
            + embed
                .footer
                .as_ref()
                .map(|f| f.text.chars().count())
                .unwrap_or(0);
        assert!(total <= 6000);
    }
}
