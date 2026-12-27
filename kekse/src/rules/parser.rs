use crate::bot::embed::truncate_runes;
use crate::bot::types::ChannelMessageInfo;

pub const MAX_RULE_TEXT_CHARS: usize = 1000;

/// Sorts channel messages chronologically (oldest first, tie-break by snowflake ID)
/// and joins non-empty contents with `"\n\n"`.
pub fn combine_channel_messages(messages: &[ChannelMessageInfo]) -> String {
    let mut ordered: Vec<&ChannelMessageInfo> = messages
        .iter()
        .filter(|m| !m.content.trim().is_empty())
        .collect();

    ordered.sort_by(|a, b| {
        a.timestamp
            .cmp(&b.timestamp)
            .then_with(|| snowflake_sort_key(&a.id).cmp(&snowflake_sort_key(&b.id)))
            .then_with(|| a.id.cmp(&b.id))
    });

    ordered
        .into_iter()
        .map(|m| m.content.trim())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// Parses raw Discord markdown rules text into a list of clean rule texts
/// (without leading numbering/bullets), capped at `MAX_RULE_TEXT_CHARS` each.
pub fn parse_rules(raw: &str) -> Vec<String> {
    let preprocessed = preprocess(raw);
    let lines: Vec<&str> = preprocessed.lines().collect();

    let numbered = extract_numbered_rules(&lines);
    if !numbered.is_empty() {
        return finalize_rules(numbered);
    }

    let bullets = extract_bullet_rules(&lines);
    finalize_rules(bullets)
}

fn snowflake_sort_key(id: &str) -> u64 {
    id.trim().parse::<u64>().unwrap_or(0)
}

fn finalize_rules(raw_rules: Vec<String>) -> Vec<String> {
    raw_rules
        .into_iter()
        .map(|r| fix_missing_space_after_bold(r.trim()))
        .map(|r| r.trim().to_string())
        .filter(|r| !r.is_empty())
        .map(|r| truncate_runes(&r, MAX_RULE_TEXT_CHARS))
        .collect()
}

/// Normalizes line endings and splits inline glued blockquote/heading/bullet markers
/// onto their own lines (e.g. `...prohibited.> ・ Mocking...` or `...Ekibi> ## Rules`).
fn preprocess(raw: &str) -> String {
    let normalized = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(normalized.len() + 32);
    let mut chars = normalized.char_indices().peekable();
    let mut prev_char: Option<char> = None;

    while let Some((idx, ch)) = chars.next() {
        if ch == '>' && prev_char.is_some_and(|p| p != '\n' && p != '>') {
            let rest = &normalized[idx..];
            if starts_with_glued_blockquote(rest) {
                out.push('\n');
            }
        }
        out.push(ch);
        prev_char = Some(ch);
    }

    out
}

fn starts_with_glued_blockquote(rest: &str) -> bool {
    let after_gt = match rest.strip_prefix('>') {
        Some(s) => s.trim_start_matches(' '),
        None => return false,
    };

    if after_gt.starts_with('#') {
        return true;
    }

    if let Some(first) = after_gt.chars().next() {
        if matches!(first, '・' | '•' | '▪' | '▸' | '›') {
            return true;
        }
    }

    after_gt.starts_with("- ") || after_gt.starts_with("* ")
}

fn strip_blockquote(line: &str) -> &str {
    let mut s = line.trim_start();
    while let Some(after) = s.strip_prefix('>') {
        s = after.strip_prefix(' ').unwrap_or(after).trim_start();
    }
    s
}

fn is_horizontal_rule(s: &str) -> bool {
    let trimmed = s.trim();
    if trimmed.len() < 3 {
        return false;
    }
    let mut marker: Option<char> = None;
    let mut count = 0usize;
    for ch in trimmed.chars() {
        if ch == ' ' || ch == '\t' {
            continue;
        }
        if !matches!(ch, '-' | '*' | '_') {
            return false;
        }
        match marker {
            None => {
                marker = Some(ch);
                count = 1;
            }
            Some(m) if m == ch => count += 1,
            Some(_) => return false,
        }
    }
    count >= 3
}

fn is_subtext_footer(s: &str) -> bool {
    let trimmed = s.trim();
    trimmed == "-#" || trimmed.starts_with("-# ")
}

fn parse_heading(s: &str) -> Option<(usize, &str)> {
    let trimmed = s.trim();
    let (inner, wrapped_bold) = if let Some(stripped) = trimmed
        .strip_prefix("**")
        .and_then(|rest| rest.strip_suffix("**"))
    {
        (stripped.trim(), true)
    } else {
        (trimmed, false)
    };

    let hash_count = inner.bytes().take_while(|&b| b == b'#').count();
    if hash_count == 0 || hash_count > 6 {
        return None;
    }
    let after = &inner[hash_count..];
    if !after.starts_with(' ') && !after.starts_with('\t') {
        return None;
    }
    let text = after.trim();
    if wrapped_bold && text.is_empty() {
        return None;
    }
    Some((hash_count, text))
}

fn heading_words(text: &str) -> Vec<String> {
    text.replace('İ', "i")
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_string)
        .collect()
}

fn is_footer_heading(text: &str) -> bool {
    const FOOTER_WORDS: &[&str] = &[
        "important",
        "önemli",
        "onemli",
        "note",
        "notes",
        "notlar",
        "disclaimer",
        "footer",
        "uyarı",
        "uyari",
        "bilgi",
        "signature",
    ];
    let words = heading_words(text);
    if words.len() == 1 && words[0] == "not" {
        return true;
    }
    words.iter().any(|w| FOOTER_WORDS.contains(&w.as_str()))
}

fn is_rules_section_heading(text: &str) -> bool {
    const RULES_WORDS: &[&str] = &[
        "rules",
        "kuralları",
        "kurallari",
        "kurallar",
        "regeln",
        "guidelines",
        "ilkeler",
    ];
    let words = heading_words(text);
    words.iter().any(|w| RULES_WORDS.contains(&w.as_str()))
}

fn is_secondary_heading(text: &str) -> bool {
    if is_footer_heading(text) {
        return true;
    }
    let lower = text.to_lowercase();
    lower.contains("extended details")
        || lower.contains("details on rule")
        || lower.contains("community guidelines")
        || lower.contains("ekstra detay")
        || lower.contains("detaylar")
}

/// Inserts a missing space after a closing `**` when immediately followed by
/// a Unicode alphanumeric character (e.g. `**Title.**All` -> `**Title.** All`).
fn fix_missing_space_after_bold(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    let mut in_bold = false;

    while let Some(ch) = chars.next() {
        if ch == '*' && chars.peek() == Some(&'*') {
            chars.next();
            out.push_str("**");
            if in_bold {
                in_bold = false;
                if let Some(&next) = chars.peek() {
                    if next.is_alphanumeric() {
                        out.push(' ');
                    }
                }
            } else {
                in_bold = true;
            }
        } else {
            out.push(ch);
        }
    }

    out
}

fn extract_numbered_rules(lines: &[&str]) -> Vec<String> {
    let mut rules: Vec<String> = Vec::new();
    let mut current: Option<String> = None;

    for raw_line in lines {
        let trimmed = strip_blockquote(raw_line).trim();
        if trimmed.is_empty() {
            continue;
        }

        if is_horizontal_rule(trimmed) || is_subtext_footer(trimmed) {
            if let Some(buf) = current.take() {
                rules.push(buf);
            }
            continue;
        }

        if let Some((_level, heading_text)) = parse_heading(trimmed) {
            if let Some(numbered_heading) = strip_keycap_or_number_prefix(heading_text) {
                if let Some(buf) = current.take() {
                    rules.push(buf);
                }
                current = Some(numbered_heading);
                continue;
            }

            if !rules.is_empty() || current.is_some() {
                if let Some(buf) = current.take() {
                    rules.push(buf);
                }
                if is_secondary_heading(heading_text) {
                    break;
                }
            }
            continue;
        }

        if let Some(rule_start) = strip_numbered_rule_prefix(trimmed) {
            if let Some(buf) = current.take() {
                rules.push(buf);
            }
            current = Some(rule_start);
            continue;
        }

        if let Some(ref mut buf) = current {
            buf.push('\n');
            buf.push_str(trimmed);
        }
    }

    if let Some(buf) = current.take() {
        rules.push(buf);
    }

    rules
}

fn strip_keycap_or_number_prefix(heading_text: &str) -> Option<String> {
    if let Some(rest) = strip_keycap_emoji(heading_text) {
        let cleaned = rest.trim_start_matches(|c: char| matches!(c, '.' | ':' | '-' | '–' | '—')).trim();
        if !cleaned.is_empty() {
            return Some(cleaned.to_string());
        }
    }

    if let Some(rest) = strip_plain_number_prefix(heading_text) {
        let cleaned = rest.trim();
        if !cleaned.is_empty() {
            return Some(cleaned.to_string());
        }
    }

    None
}

fn strip_keycap_emoji(s: &str) -> Option<&str> {
    if let Some(rest) = s.strip_prefix('\u{1f51f}') {
        return Some(rest);
    }
    let mut chars = s.chars();
    let first = chars.next()?;
    if !first.is_ascii_digit() {
        return None;
    }
    let mut rest = chars.as_str();
    if let Some(after_fe0f) = rest.strip_prefix('\u{fe0f}') {
        rest = after_fe0f;
    }
    rest.strip_prefix('\u{20e3}')
}

fn strip_numbered_rule_prefix(line: &str) -> Option<String> {
    // 1. Bold-number dot outside: `**1**. text` or `**1.** text`
    if let Some(rest) = strip_bold_number_outside(line) {
        return Some(rest.to_string());
    }

    // 2. Bold-wrapped number: `**1. Title.**Body`
    if let Some(rest) = strip_bold_wrapped_number(line) {
        return Some(rest);
    }

    // 3. Named prefix: `Rule 1:`, `Rule #2 -`, `Kural 3:`, `Regel 4:`
    if let Some(rest) = strip_named_rule_prefix(line) {
        return Some(rest.to_string());
    }

    // 4. Standard `N. text` or `N) text`
    if let Some(rest) = strip_plain_number_prefix(line) {
        return Some(rest.to_string());
    }

    None
}

fn strip_bold_number_outside(line: &str) -> Option<&str> {
    let after_open = line.strip_prefix("**")?;
    let close_idx = after_open.find("**")?;
    let inner = &after_open[..close_idx];
    let after_close = &after_open[close_idx + 2..];

    let inner_digits = inner.trim_end_matches(|c| c == '.' || c == ')');
    if inner_digits.is_empty() || !inner_digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }

    let inner_had_punct = inner_digits.len() < inner.len();
    let rest = if inner_had_punct {
        after_close
    } else if let Some(after_punct) = after_close
        .strip_prefix('.')
        .or_else(|| after_close.strip_prefix(')'))
    {
        after_punct
    } else {
        return None;
    };

    if rest.is_empty() || rest.starts_with(' ') || rest.starts_with('\t') {
        Some(rest.trim())
    } else {
        None
    }
}

fn strip_bold_wrapped_number(line: &str) -> Option<String> {
    let after_open = line.strip_prefix("**")?;
    let digit_len = after_open.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digit_len == 0 {
        return None;
    }
    let after_digits = &after_open[digit_len..];
    let after_punct = after_digits
        .strip_prefix('.')
        .or_else(|| after_digits.strip_prefix(')'))?;
    if !after_punct.starts_with(' ') && !after_punct.starts_with('\t') {
        return None;
    }
    let rest = after_punct.trim_start();
    if rest.is_empty() {
        return None;
    }
    Some(format!("**{rest}"))
}

fn strip_named_rule_prefix(line: &str) -> Option<&str> {
    const PREFIXES: &[&str] = &["rule", "kural", "regel"];
    let lower = line.to_lowercase();
    let matched_prefix = PREFIXES.iter().find(|&&p| lower.starts_with(p))?;
    let after_kw = &line[matched_prefix.len()..];

    // Must be followed by whitespace or `#`
    let after_ws = after_kw.trim_start();
    if after_ws.len() == after_kw.len() && !after_ws.starts_with('#') {
        return None;
    }
    let after_hash = after_ws.strip_prefix('#').unwrap_or(after_ws).trim_start();

    let digit_len = after_hash.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digit_len == 0 {
        return None;
    }
    let after_digits = &after_hash[digit_len..].trim_start();
    let after_sep = after_digits
        .strip_prefix(':')
        .or_else(|| after_digits.strip_prefix('-'))
        .or_else(|| after_digits.strip_prefix('–'))
        .or_else(|| after_digits.strip_prefix('—'))
        .or_else(|| after_digits.strip_prefix('.'))
        .or_else(|| after_digits.strip_prefix(')'))?;
    Some(after_sep.trim())
}

fn strip_plain_number_prefix(line: &str) -> Option<&str> {
    let digit_len = line.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digit_len == 0 {
        return None;
    }
    let after_digits = &line[digit_len..];
    let after_punct = after_digits
        .strip_prefix('.')
        .or_else(|| after_digits.strip_prefix(')'))?;
    if !after_punct.starts_with(' ') && !after_punct.starts_with('\t') {
        return None;
    }
    Some(after_punct.trim())
}

fn extract_bullet_rules(lines: &[&str]) -> Vec<String> {
    let mut rules: Vec<String> = Vec::new();
    let mut seen_rules = false;
    let mut in_footer = false;

    for raw_line in lines {
        let trimmed = strip_blockquote(raw_line).trim();
        if trimmed.is_empty() || is_horizontal_rule(trimmed) || is_subtext_footer(trimmed) {
            continue;
        }

        if let Some((_level, heading_text)) = parse_heading(trimmed) {
            if is_footer_heading(heading_text) {
                if seen_rules {
                    break;
                }
                in_footer = true;
                continue;
            }
            if seen_rules && is_rules_section_heading(heading_text) {
                break;
            }
            in_footer = false;
            continue;
        }

        if in_footer {
            continue;
        }

        if let Some(bullet_text) = strip_bullet(trimmed) {
            let text = bullet_text.trim();
            if !text.is_empty() {
                rules.push(text.to_string());
                seen_rules = true;
            }
        }
    }

    rules
}

fn strip_bullet(line: &str) -> Option<&str> {
    if let Some(first) = line.chars().next() {
        if matches!(first, '・' | '•' | '▪' | '▸' | '›') {
            return Some(line[first.len_utf8()..].trim_start());
        }
    }
    if let Some(rest) = line.strip_prefix("- ") {
        return Some(rest);
    }
    if let Some(rest) = line.strip_prefix("* ") {
        return Some(rest);
    }
    None
}
