use std::fmt::Write;

use chrono::{SecondsFormat, Utc};

use crate::bot::{apply_guild_theme, Embed, EmbedField, EmbedThumbnail, DEFAULT_EMBED_COLOR};
use crate::store::GuildSettings;

use super::cache::CachedMessage;
use super::types::LogEntry;

pub const MAX_EMBED_TITLE_CHARS: usize = 256;
pub const MAX_EMBED_DESCRIPTION_CHARS: usize = 4096;
pub const MAX_EMBED_FIELD_NAME_CHARS: usize = 256;
pub const MAX_EMBED_FIELD_VALUE_CHARS: usize = 1024;
pub const MAX_EMBED_FOOTER_CHARS: usize = 2048;
pub const MAX_EMBED_FIELDS: usize = 25;
pub const MAX_EMBED_TOTAL_CHARS: usize = 6000;

pub const MAX_PLAIN_TEXT_CHARS: usize = 2000;

pub const MAX_BULK_DELETE_SNIPPETS: usize = 10;
pub const MAX_BULK_DELETE_SNIPPET_CHAR: usize = 120;

/// Slices `s` on a valid UTF-8 boundary so its byte length is at most `max_bytes`.
pub fn slice_utf8(s: &str, max_bytes: usize) -> &str {
    if max_bytes == 0 {
        return "";
    }
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = 0;
    for (idx, ch) in s.char_indices() {
        let next = idx + ch.len_utf8();
        if next > max_bytes {
            break;
        }
        end = next;
    }
    &s[..end]
}

/// Truncates `s` on a valid UTF-8 boundary so its byte length is at most `max_len`.
/// If truncated and `max_len > 3`, appends `"..."`.
pub fn truncate_text(s: &str, max_len: usize) -> String {
    if max_len == 0 {
        return String::new();
    }
    if s.len() <= max_len {
        return s.to_string();
    }
    if max_len <= 3 {
        return slice_utf8(s, max_len).to_string();
    }
    let mut out = slice_utf8(s, max_len - 3).to_string();
    out.push_str("...");
    out
}

fn normalize_field_value(v: &str) -> String {
    if v.trim().is_empty() {
        return "-".to_string();
    }
    truncate_text(v, MAX_EMBED_FIELD_VALUE_CHARS)
}

fn normalize_field_name(n: &str) -> String {
    if n.trim().is_empty() {
        return "-".to_string();
    }
    truncate_text(n, MAX_EMBED_FIELD_NAME_CHARS)
}

/// Computes the total character count Discord enforces against the 6000-char embed limit:
/// `title.len() + description.len() + sum(field.name.len() + field.value.len()) + footer.text.len()`.
pub fn embed_total_chars(embed: &Embed) -> usize {
    let mut total = embed.title.len() + embed.description.len();
    for f in &embed.fields {
        total += f.name.len() + f.value.len();
    }
    if let Some(footer) = &embed.footer {
        total += footer.text.len();
    }
    total
}

/// Converts `entry` into a themed `Embed` obeying all Discord field and total character limits.
pub fn render_embed(entry: &LogEntry, guild_settings: &GuildSettings) -> Embed {
    render_embed_with_color(entry, guild_settings, DEFAULT_EMBED_COLOR)
}

/// Converts `entry` into a themed `Embed` with an explicit fallback color when the guild has none set.
pub fn render_embed_with_color(
    entry: &LogEntry,
    guild_settings: &GuildSettings,
    default_embed_color: u32,
) -> Embed {
    let raw_title = entry.title.trim();
    let title = if raw_title.is_empty() {
        entry.event_type.label()
    } else {
        raw_title
    };
    let title = truncate_text(title, MAX_EMBED_TITLE_CHARS);

    let desc = truncate_text(entry.description.trim(), MAX_EMBED_DESCRIPTION_CHARS);

    let ts = entry.timestamp.unwrap_or_else(Utc::now);

    let limit = entry.fields.len().min(MAX_EMBED_FIELDS);
    let mut fields = Vec::with_capacity(limit);
    for f in entry.fields.iter().take(limit) {
        fields.push(EmbedField {
            name: normalize_field_name(&f.name),
            value: normalize_field_value(&f.value),
            inline: f.inline,
        });
    }

    let mut embed = Embed {
        title,
        description: desc,
        color: None,
        fields,
        footer: None,
        thumbnail: (!entry.thumbnail_url.is_empty()).then(|| EmbedThumbnail {
            url: entry.thumbnail_url.clone(),
        }),
        timestamp: Some(ts.to_rfc3339_opts(SecondsFormat::Secs, true)),
    };

    apply_guild_theme(
        &mut embed,
        &guild_settings.embed_color,
        &guild_settings.embed_footer,
        default_embed_color,
    );
    if let Some(footer) = &mut embed.footer {
        if footer.text.len() > MAX_EMBED_FOOTER_CHARS {
            footer.text = truncate_text(&footer.text, MAX_EMBED_FOOTER_CHARS);
        }
    }

    enforce_embed_limit(&mut embed);
    embed
}

fn enforce_embed_limit(embed: &mut Embed) {
    let mut excess = embed_total_chars(embed).saturating_sub(MAX_EMBED_TOTAL_CHARS);
    if excess == 0 {
        return;
    }

    // Trim from the largest field values first (keeping at least "-").
    while excess > 0 {
        let mut longest_idx: Option<usize> = None;
        let mut longest_len: usize = 1;
        for (i, f) in embed.fields.iter().enumerate() {
            if f.value.len() > longest_len {
                longest_len = f.value.len();
                longest_idx = Some(i);
            }
        }
        let Some(idx) = longest_idx else {
            break;
        };

        let f = &mut embed.fields[idx];
        let target = f.value.len().saturating_sub(excess).max(1);
        let mut trimmed = truncate_text(&f.value, target);
        if trimmed.is_empty() {
            trimmed = "-".to_string();
        }
        let reduced = if trimmed.len() >= f.value.len() {
            f.value = "-".to_string();
            longest_len - 1
        } else {
            let r = f.value.len() - trimmed.len();
            f.value = trimmed;
            r
        };
        if reduced == 0 {
            break;
        }
        excess = excess.saturating_sub(reduced);
    }

    // If still over budget, trim description.
    if excess > 0 && !embed.description.is_empty() {
        let target = embed.description.len().saturating_sub(excess);
        if target == 0 {
            embed.description.clear();
        } else {
            embed.description = truncate_text(&embed.description, target);
        }
        excess = embed_total_chars(embed).saturating_sub(MAX_EMBED_TOTAL_CHARS);
    }

    // If still over budget, trim footer then title, and drop trailing fields as last resort.
    if excess > 0 {
        let clear_footer = if let Some(footer) = &mut embed.footer {
            if !footer.text.is_empty() {
                let target = footer.text.len().saturating_sub(excess);
                if target == 0 {
                    true
                } else {
                    footer.text = truncate_text(&footer.text, target);
                    false
                }
            } else {
                false
            }
        } else {
            false
        };
        if clear_footer {
            embed.footer = None;
        }
        excess = embed_total_chars(embed).saturating_sub(MAX_EMBED_TOTAL_CHARS);
    }

    if excess > 0 && !embed.title.is_empty() {
        let target = embed.title.len().saturating_sub(excess);
        if target == 0 {
            embed.title.clear();
        } else {
            embed.title = truncate_text(&embed.title, target);
        }
        excess = embed_total_chars(embed).saturating_sub(MAX_EMBED_TOTAL_CHARS);
    }

    while excess > 0 {
        let Some(last) = embed.fields.pop() else {
            break;
        };
        excess = excess.saturating_sub(last.name.len() + last.value.len());
    }
}

/// Formats `entry` as a plain-text message truncated safely to `<= 2000` bytes
/// with mass mentions neutralized.
pub fn render_plain_text(entry: &LogEntry) -> String {
    let raw_title = entry.title.trim();
    let title = if raw_title.is_empty() {
        entry.event_type.label()
    } else {
        raw_title
    };

    let mut out = format!("**{title}**");
    let desc = entry.description.trim();
    if !desc.is_empty() {
        out.push('\n');
        out.push_str(desc);
    }
    for f in &entry.fields {
        let name = f.name.trim();
        let name = if name.is_empty() { "-" } else { name };
        let val = f.value.trim();
        let val = if val.is_empty() { "-" } else { val };
        let _ = write!(out, "\n**{name}:** {val}");
    }

    truncate_text(&sanitize_plain_mentions(&out), MAX_PLAIN_TEXT_CHARS)
}

pub fn sanitize_plain_mentions(s: &str) -> String {
    s.replace("@everyone", "@\u{200b}everyone")
        .replace("@here", "@\u{200b}here")
}

/// Formats up to 10 cached message previews (max 120 bytes each)
/// bounded to at most 1024 bytes total for embed safety.
pub fn format_bulk_delete_snippets(msgs: &[CachedMessage], total: usize) -> String {
    format_bulk_delete_snippets_with_limits(
        msgs,
        total,
        MAX_BULK_DELETE_SNIPPETS,
        MAX_BULK_DELETE_SNIPPET_CHAR,
    )
}

/// Formats up to `max_snippets` cached message previews (at most `max_snippet_bytes` each)
/// bounded to at most 1024 bytes total for embed safety.
pub fn format_bulk_delete_snippets_with_limits(
    msgs: &[CachedMessage],
    total: usize,
    max_snippets: usize,
    max_snippet_bytes: usize,
) -> String {
    if msgs.is_empty() {
        return format!("No cached message content available ({total} deleted).");
    }

    let snippet_limit = max_snippets.max(1);
    let snippet_byte_limit = max_snippet_bytes.max(1);

    let mut out = String::new();
    let mut count = 0;
    for m in msgs {
        if count >= snippet_limit {
            break;
        }
        let mut preview = m.content.trim().replace('\n', " ");
        if preview.is_empty() && !m.attachment_urls.is_empty() {
            preview = format!("[{} attachment(s)]", m.attachment_urls.len());
        }
        if preview.is_empty() {
            preview = "(empty)".to_string();
        }
        let preview = truncate_text(&preview, snippet_byte_limit);

        let author = if !m.author_tag.is_empty() {
            m.author_tag.clone()
        } else if !m.author_id.is_empty() {
            format!("<@{}>", m.author_id)
        } else {
            "Unknown".to_string()
        };

        let mut line = format!("• {author}: {preview}");
        if !out.is_empty() {
            if out.len() + 1 + line.len() > MAX_EMBED_FIELD_VALUE_CHARS {
                break;
            }
            out.push('\n');
        } else if line.len() > MAX_EMBED_FIELD_VALUE_CHARS {
            line = truncate_text(&line, MAX_EMBED_FIELD_VALUE_CHARS);
        }
        out.push_str(&line);
        count += 1;
    }

    if total > count {
        let suffix = format!("\n...and {} more", total - count);
        if out.len() + suffix.len() <= MAX_EMBED_FIELD_VALUE_CHARS {
            out.push_str(&suffix);
        }
    }

    if out.is_empty() {
        return "-".to_string();
    }
    truncate_text(&out, MAX_EMBED_FIELD_VALUE_CHARS)
}
