use std::cmp::Reverse;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;

use chrono::{DateTime, Utc};

use crate::bot::{ChannelMessageInfo, GuildMemberProfile, GuildRoleDetails};
use crate::store::{TicketCategory, TicketRecord};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ParticipantKind {
    Opener,
    ClaimedStaff,
    Staff,
    Other,
    Bot,
}

impl ParticipantKind {
    pub fn label(self) -> &'static str {
        match self {
            ParticipantKind::Opener => "Opener",
            ParticipantKind::ClaimedStaff => "Claimed Staff",
            ParticipantKind::Staff => "Staff",
            ParticipantKind::Other => "Other",
            ParticipantKind::Bot => "Bot",
        }
    }

    pub fn css_key(self) -> &'static str {
        match self {
            ParticipantKind::Opener => "opener",
            ParticipantKind::ClaimedStaff => "claimed",
            ParticipantKind::Staff => "staff",
            ParticipantKind::Other => "other",
            ParticipantKind::Bot => "bot",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoleBadge {
    pub id: String,
    pub name: String,
    pub color_hex: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TranscriptParticipant {
    pub user_id: String,
    pub username: String,
    pub display_name: String,
    pub nickname: String,
    pub avatar_url: String,
    pub is_bot: bool,
    pub kind: ParticipantKind,
    pub roles: Vec<RoleBadge>,
    pub message_count: usize,
}

pub struct TranscriptContext<'a> {
    pub ticket: &'a TicketRecord,
    pub category: Option<&'a TicketCategory>,
    pub closed_by_id: &'a str,
    pub reason: &'a str,
    pub messages: &'a [ChannelMessageInfo],
    pub fetch_warning: Option<&'a str>,
    pub generated_at: DateTime<Utc>,
    pub participants: Vec<TranscriptParticipant>,
    pub participant_map: BTreeMap<String, TranscriptParticipant>,
}

pub fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + input.len() / 8);
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

pub fn sanitize_url(url: &str) -> Option<&str> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.chars().any(|c| c.is_control() || c.is_whitespace()) {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("http://") || lower.starts_with("https://") {
        Some(trimmed)
    } else {
        None
    }
}

fn format_role_color_hex(color: u32) -> String {
    let rgb = color & 0x00ff_ffff;
    if rgb == 0 {
        "#99aab5".to_string()
    } else {
        format!("#{rgb:06x}")
    }
}

fn format_timestamp(ts: DateTime<Utc>) -> String {
    ts.format("%Y-%m-%d %H:%M:%S UTC").to_string()
}

fn compute_initials(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    if words.len() >= 2 {
        let mut out = String::new();
        for w in words.iter().take(2) {
            if let Some(c) = w.chars().find(|c| c.is_alphanumeric()) {
                for uc in c.to_uppercase() {
                    out.push(uc);
                }
            }
        }
        if !out.is_empty() {
            return out;
        }
    }
    let chars: String = name
        .chars()
        .filter(|c| c.is_alphanumeric())
        .take(2)
        .flat_map(|c| c.to_uppercase())
        .collect();
    if chars.is_empty() {
        "?".to_string()
    } else {
        chars
    }
}

fn is_image_url(url: &str) -> bool {
    let path = url.split('?').next().unwrap_or(url);
    let path = path.split('#').next().unwrap_or(path);
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".png")
        || lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".gif")
        || lower.ends_with(".webp")
}

fn attachment_filename(url: &str) -> String {
    let path = url.split('?').next().unwrap_or(url);
    let path = path.split('#').next().unwrap_or(path);
    let name = path.rsplit('/').next().unwrap_or(path).trim();
    if name.is_empty() {
        "attachment".to_string()
    } else {
        name.to_string()
    }
}

fn non_empty<'a>(values: &[&'a str]) -> &'a str {
    values
        .iter()
        .copied()
        .map(str::trim)
        .find(|s| !s.is_empty())
        .unwrap_or("")
}

fn classify_participant(
    user_id: &str,
    ticket: &TicketRecord,
    staff_role_ids: &HashSet<&str>,
    role_ids: &[String],
    is_bot: bool,
) -> ParticipantKind {
    if !ticket.opener_id.is_empty() && user_id == ticket.opener_id {
        ParticipantKind::Opener
    } else if !ticket.claimed_by.is_empty() && user_id == ticket.claimed_by {
        ParticipantKind::ClaimedStaff
    } else if role_ids.iter().any(|r| staff_role_ids.contains(r.as_str())) {
        ParticipantKind::Staff
    } else if is_bot {
        ParticipantKind::Bot
    } else {
        ParticipantKind::Other
    }
}

#[derive(Default)]
struct ObservedAuthor {
    username: String,
    global_name: String,
    avatar_url: String,
    is_bot: bool,
    message_count: usize,
}

#[allow(clippy::too_many_arguments)]
pub fn build_transcript_context<'a>(
    ticket: &'a TicketRecord,
    category: Option<&'a TicketCategory>,
    closed_by_id: &'a str,
    reason: &'a str,
    messages: &'a [ChannelMessageInfo],
    profiles: &HashMap<String, GuildMemberProfile>,
    guild_roles: &[GuildRoleDetails],
    fetch_warning: Option<&'a str>,
    generated_at: DateTime<Utc>,
) -> TranscriptContext<'a> {
    let staff_role_ids: HashSet<&str> = category
        .map(|c| c.staff_role_ids.iter().map(String::as_str).collect())
        .unwrap_or_default();

    let role_lookup: HashMap<&str, &GuildRoleDetails> =
        guild_roles.iter().map(|r| (r.id.as_str(), r)).collect();

    let mut observed: BTreeMap<String, ObservedAuthor> = BTreeMap::new();
    for msg in messages {
        if msg.author_id.is_empty() {
            continue;
        }
        let entry = observed.entry(msg.author_id.clone()).or_default();
        entry.message_count += 1;
        if entry.username.is_empty() && !msg.author_username.trim().is_empty() {
            entry.username = msg.author_username.trim().to_string();
        }
        if entry.global_name.is_empty() && !msg.author_global_name.trim().is_empty() {
            entry.global_name = msg.author_global_name.trim().to_string();
        }
        if entry.avatar_url.is_empty() && !msg.author_avatar_url.trim().is_empty() {
            entry.avatar_url = msg.author_avatar_url.trim().to_string();
        }
        if msg.author_is_bot {
            entry.is_bot = true;
        }
    }

    for special_id in [&ticket.opener_id, &ticket.claimed_by] {
        if !special_id.is_empty() {
            observed.entry(special_id.clone()).or_default();
        }
    }
    if !closed_by_id.is_empty() {
        observed.entry(closed_by_id.to_string()).or_default();
    }

    let mut participants = Vec::with_capacity(observed.len());
    let mut participant_map = BTreeMap::new();

    for (user_id, obs) in observed {
        let profile = profiles.get(&user_id);
        let username = non_empty(&[
            profile.map(|p| p.username.as_str()).unwrap_or(""),
            obs.username.as_str(),
        ])
        .to_string();
        let nickname = profile
            .map(|p| p.nickname.trim().to_string())
            .unwrap_or_default();
        let global_name = non_empty(&[
            profile.map(|p| p.global_name.as_str()).unwrap_or(""),
            obs.global_name.as_str(),
        ]);
        let display_name = non_empty(&[
            nickname.as_str(),
            global_name,
            username.as_str(),
            user_id.as_str(),
        ])
        .to_string();
        let avatar_url = non_empty(&[
            profile.map(|p| p.avatar_url.as_str()).unwrap_or(""),
            obs.avatar_url.as_str(),
        ])
        .to_string();
        let is_bot = obs.is_bot || profile.map(|p| p.is_bot).unwrap_or(false);
        let role_ids = profile.map(|p| p.role_ids.as_slice()).unwrap_or(&[]);
        let kind = classify_participant(&user_id, ticket, &staff_role_ids, role_ids, is_bot);

        let mut seen_roles = HashSet::new();
        let mut resolved_roles: Vec<&GuildRoleDetails> = Vec::new();
        for rid in role_ids {
            if rid == &ticket.guild_id || !seen_roles.insert(rid.as_str()) {
                continue;
            }
            if let Some(details) = role_lookup.get(rid.as_str()) {
                resolved_roles.push(*details);
            }
        }
        resolved_roles.sort_by(|a, b| {
            b.position
                .cmp(&a.position)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        });
        let roles = resolved_roles
            .into_iter()
            .map(|r| RoleBadge {
                id: r.id.clone(),
                name: r.name.clone(),
                color_hex: format_role_color_hex(r.color),
            })
            .collect();

        let participant = TranscriptParticipant {
            user_id: user_id.clone(),
            username,
            display_name,
            nickname,
            avatar_url,
            is_bot,
            kind,
            roles,
            message_count: obs.message_count,
        };
        participant_map.insert(user_id, participant.clone());
        participants.push(participant);
    }

    participants.sort_by(|a, b| {
        a.kind
            .cmp(&b.kind)
            .then_with(|| Reverse(a.message_count).cmp(&Reverse(b.message_count)))
            .then_with(|| {
                a.display_name
                    .to_lowercase()
                    .cmp(&b.display_name.to_lowercase())
            })
            .then_with(|| a.user_id.cmp(&b.user_id))
    });

    TranscriptContext {
        ticket,
        category,
        closed_by_id,
        reason,
        messages,
        fetch_warning,
        generated_at,
        participants,
        participant_map,
    }
}

fn render_avatar(avatar_url: &str, display_name: &str, size_class: &str) -> String {
    let initials = escape_html(&compute_initials(display_name));
    let alt = escape_html(display_name);
    if let Some(safe_url) = sanitize_url(avatar_url) {
        let escaped_url = escape_html(safe_url);
        format!(
            "<span class=\"avatar-wrap {size_class}\">\
             <img class=\"avatar-img\" src=\"{escaped_url}\" alt=\"{alt}\" loading=\"lazy\" \
             onerror=\"this.style.display='none';if(this.nextElementSibling)this.nextElementSibling.style.display='flex';\">\
             <span class=\"avatar-fallback\" style=\"display:none\">{initials}</span>\
             </span>"
        )
    } else {
        format!(
            "<span class=\"avatar-wrap {size_class}\">\
             <span class=\"avatar-fallback\">{initials}</span>\
             </span>"
        )
    }
}

fn render_role_chips(roles: &[RoleBadge]) -> String {
    if roles.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    for role in roles {
        let name = escape_html(&role.name);
        let color = escape_html(&role.color_hex);
        let _ = write!(
            out,
            "<span class=\"role-chip\" style=\"--role-color:{color};\"><span class=\"role-dot\"></span>{name}</span>"
        );
    }
    out
}

fn format_user_ref(ctx: &TranscriptContext<'_>, user_id: &str) -> String {
    if user_id.is_empty() {
        return "—".to_string();
    }
    if let Some(p) = ctx.participant_map.get(user_id) {
        if !p.username.is_empty() {
            return format!(
                "{} (@{})",
                escape_html(&p.display_name),
                escape_html(&p.username)
            );
        }
        return escape_html(&p.display_name);
    }
    escape_html(user_id)
}

fn count_attachments(messages: &[ChannelMessageInfo]) -> usize {
    messages
        .iter()
        .flat_map(|m| m.attachment_urls.iter())
        .filter(|u| sanitize_url(u).is_some())
        .count()
}

fn form_pairs<'a>(
    ticket: &'a TicketRecord,
    category: Option<&'a TicketCategory>,
) -> Vec<(String, &'a str)> {
    let mut pairs = Vec::new();
    for (idx, answer) in ticket.form_answers.iter().enumerate() {
        let label = category
            .and_then(|c| c.questions.get(idx))
            .map(|q| q.trim())
            .filter(|q| !q.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("Question {}", idx + 1));
        pairs.push((label, answer.as_str()));
    }
    pairs
}

pub fn render_simple_html(ctx: &TranscriptContext<'_>) -> String {
    let ticket_no = ctx.ticket.ticket_number;
    let category_name = ctx
        .category
        .map(|c| c.name.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Unknown");
    let status = if ctx.ticket.status.trim().is_empty() {
        "closed"
    } else {
        ctx.ticket.status.trim()
    };
    let generated_str = format_timestamp(ctx.generated_at);
    let total_attachments = count_attachments(ctx.messages);

    let mut html = String::with_capacity(16 * 1024);
    let _ = write!(
        html,
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Ticket #{ticket_no} Transcript (Simple)</title>
<style>
  :root {{
    color-scheme: light;
    --bg: #f4f6f9;
    --card: #ffffff;
    --border: #dfe4ec;
    --text: #1c2430;
    --muted: #5d6b7e;
    --accent: #4f5de6;
    --warn-bg: #fff6e5;
    --warn-border: #f0c36d;
    --warn-text: #7a4f01;
    --kind-opener: #1f8a4c;
    --kind-claimed: #4f5de6;
    --kind-staff: #0277a8;
    --kind-other: #5c6675;
    --kind-bot: #b86e00;
  }}
  * {{ box-sizing: border-box; }}
  body {{
    margin: 0;
    padding: 24px 16px 48px;
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Inter, Helvetica, Arial, sans-serif;
    background: var(--bg);
    color: var(--text);
    line-height: 1.5;
  }}
  .container {{ max-width: 1020px; margin: 0 auto; }}
  .card {{
    background: var(--card);
    border: 1px solid var(--border);
    border-radius: 12px;
    padding: 20px 24px;
    margin-bottom: 18px;
    box-shadow: 0 1px 2px rgba(16, 24, 40, 0.04);
  }}
  .header-top {{
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: center;
    gap: 12px;
    margin-bottom: 14px;
  }}
  h1 {{ margin: 0; font-size: 1.55rem; letter-spacing: -0.02em; }}
  h2 {{ margin: 0 0 14px; font-size: 1.05rem; letter-spacing: -0.01em; }}
  .status-pill {{
    display: inline-block;
    padding: 4px 10px;
    border-radius: 999px;
    background: #eef0ff;
    color: var(--accent);
    font-size: 0.78rem;
    font-weight: 700;
    text-transform: uppercase;
    letter-spacing: 0.04em;
  }}
  .meta-grid {{
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(210px, 1fr));
    gap: 10px 18px;
    font-size: 0.9rem;
  }}
  .meta-label {{ color: var(--muted); font-size: 0.78rem; font-weight: 600; text-transform: uppercase; letter-spacing: 0.03em; }}
  .meta-value {{ font-weight: 600; word-break: break-word; }}
  .warning-banner {{
    background: var(--warn-bg);
    border: 1px solid var(--warn-border);
    color: var(--warn-text);
    border-radius: 10px;
    padding: 12px 16px;
    margin-bottom: 18px;
    font-size: 0.9rem;
    font-weight: 500;
  }}
  table {{ width: 100%; border-collapse: collapse; font-size: 0.9rem; }}
  th, td {{ text-align: left; padding: 10px 12px; border-bottom: 1px solid var(--border); vertical-align: middle; }}
  th {{ font-size: 0.76rem; text-transform: uppercase; letter-spacing: 0.04em; color: var(--muted); background: #f8fafc; }}
  tr:last-child td {{ border-bottom: none; }}
  .table-wrap {{ overflow-x: auto; }}
  .user-cell {{ display: flex; align-items: center; gap: 10px; }}
  .avatar-wrap {{
    position: relative;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border-radius: 50%;
    overflow: hidden;
    flex-shrink: 0;
    background: linear-gradient(135deg, #5865f2, #3b82f6);
    color: #fff;
    font-weight: 700;
  }}
  .avatar-sm {{ width: 32px; height: 32px; font-size: 0.74rem; }}
  .avatar-md {{ width: 38px; height: 38px; font-size: 0.82rem; }}
  .avatar-img {{ width: 100%; height: 100%; object-fit: cover; display: block; }}
  .avatar-fallback {{ width: 100%; height: 100%; display: flex; align-items: center; justify-content: center; }}
  .sub-meta {{ color: var(--muted); font-size: 0.8rem; }}
  .kind-badge {{
    display: inline-block;
    padding: 2px 8px;
    border-radius: 999px;
    font-size: 0.74rem;
    font-weight: 700;
    color: #fff;
    white-space: nowrap;
  }}
  .kind-opener {{ background: var(--kind-opener); }}
  .kind-claimed {{ background: var(--kind-claimed); }}
  .kind-staff {{ background: var(--kind-staff); }}
  .kind-other {{ background: var(--kind-other); }}
  .kind-bot {{ background: var(--kind-bot); }}
  .role-list {{ display: flex; flex-wrap: wrap; gap: 5px; }}
  .role-chip {{
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 2px 8px;
    border-radius: 999px;
    border: 1px solid var(--border);
    background: #f8fafc;
    font-size: 0.75rem;
    font-weight: 600;
    white-space: nowrap;
  }}
  .role-dot {{ width: 8px; height: 8px; border-radius: 50%; background: var(--role-color, #99aab5); flex-shrink: 0; }}
  .msg-list {{ display: flex; flex-direction: column; gap: 12px; }}
  .msg {{
    display: flex;
    gap: 12px;
    padding: 12px 14px;
    border: 1px solid var(--border);
    border-radius: 10px;
    background: #fcfdff;
  }}
  .msg-body {{ min-width: 0; flex: 1; }}
  .msg-header {{ display: flex; flex-wrap: wrap; align-items: center; gap: 8px; margin-bottom: 4px; }}
  .msg-author {{ font-weight: 700; }}
  .msg-time {{ color: var(--muted); font-size: 0.78rem; margin-left: auto; }}
  .msg-content {{ margin: 0; white-space: pre-wrap; word-break: break-word; font-size: 0.94rem; }}
  .attachments {{ margin-top: 8px; display: flex; flex-wrap: wrap; gap: 8px; }}
  .att-link {{
    display: inline-block;
    padding: 4px 10px;
    border: 1px solid var(--border);
    border-radius: 6px;
    background: #f3f6fb;
    color: var(--accent);
    text-decoration: none;
    font-size: 0.82rem;
    font-weight: 600;
    word-break: break-all;
  }}
  .att-link:hover {{ text-decoration: underline; }}
  .empty {{ color: var(--muted); font-style: italic; margin: 0; }}
  @media (max-width: 768px) {{
    body {{ padding: 14px 10px 32px; }}
    .card {{ padding: 16px; }}
    .msg-time {{ margin-left: 0; width: 100%; }}
  }}
  @media print {{
    body {{ background: #fff; padding: 0; }}
    .card {{ box-shadow: none; border-color: #cbd5e1; break-inside: avoid; }}
    .msg {{ break-inside: avoid; }}
  }}
</style>
</head>
<body>
<div class="container">
  <section class="card">
    <div class="header-top">
      <h1>Ticket #{ticket_no}</h1>
      <span class="status-pill">{status_esc}</span>
    </div>
    <div class="meta-grid">
      <div><div class="meta-label">Category</div><div class="meta-value">{cat_esc}</div></div>
      <div><div class="meta-label">Guild / Channel</div><div class="meta-value">{guild_esc} / {channel_esc}</div></div>
      <div><div class="meta-label">Opener</div><div class="meta-value">{opener_ref}</div></div>
      <div><div class="meta-label">Claimed By</div><div class="meta-value">{claimer_ref}</div></div>
      <div><div class="meta-label">Closed By</div><div class="meta-value">{closer_ref}</div></div>
      <div><div class="meta-label">Close Reason</div><div class="meta-value">{reason_esc}</div></div>
      <div><div class="meta-label">Summary</div><div class="meta-value">{msg_count} messages · {part_count} participants · {total_attachments} attachments</div></div>
      <div><div class="meta-label">Generated</div><div class="meta-value">{gen_esc}</div></div>
    </div>
  </section>
"#,
        status_esc = escape_html(status),
        cat_esc = escape_html(category_name),
        guild_esc = escape_html(&ctx.ticket.guild_id),
        channel_esc = escape_html(&ctx.ticket.channel_id),
        opener_ref = format_user_ref(ctx, &ctx.ticket.opener_id),
        claimer_ref = format_user_ref(ctx, &ctx.ticket.claimed_by),
        closer_ref = format_user_ref(ctx, ctx.closed_by_id),
        reason_esc = if ctx.reason.trim().is_empty() {
            "—".to_string()
        } else {
            escape_html(ctx.reason)
        },
        msg_count = ctx.messages.len(),
        part_count = ctx.participants.len(),
        gen_esc = escape_html(&generated_str),
    );

    if let Some(warning) = ctx.fetch_warning.filter(|w| !w.trim().is_empty()) {
        let _ = writeln!(
            html,
            "  <div class=\"warning-banner\"><strong>Notice:</strong> {}</div>",
            escape_html(warning)
        );
    }

    let qas = form_pairs(ctx.ticket, ctx.category);
    if !qas.is_empty() {
        html.push_str("  <section class=\"card\">\n    <h2>Form Submission</h2>\n    <div class=\"table-wrap\"><table><thead><tr><th>Question</th><th>Answer</th></tr></thead><tbody>\n");
        for (q, a) in qas {
            let _ = writeln!(
                html,
                "      <tr><td><strong>{}</strong></td><td>{}</td></tr>",
                escape_html(&q),
                if a.trim().is_empty() {
                    "—".to_string()
                } else {
                    escape_html(a)
                }
            );
        }
        html.push_str("    </tbody></table></div>\n  </section>\n");
    }

    html.push_str("  <section class=\"card\">\n    <h2>Participants</h2>\n");
    if ctx.participants.is_empty() {
        html.push_str("    <p class=\"empty\">No participants recorded.</p>\n");
    } else {
        html.push_str("    <div class=\"table-wrap\"><table><thead><tr><th>User</th><th>Status</th><th>Roles</th><th>Messages</th></tr></thead><tbody>\n");
        for p in &ctx.participants {
            let avatar = render_avatar(&p.avatar_url, &p.display_name, "avatar-sm");
            let role_chips = render_role_chips(&p.roles);
            let mut sub_parts = Vec::new();
            if !p.username.is_empty() {
                sub_parts.push(format!("@{}", escape_html(&p.username)));
            }
            if !p.nickname.is_empty() {
                sub_parts.push(format!("Nick: {}", escape_html(&p.nickname)));
            }
            let _ = writeln!(
                html,
                "      <tr><td><div class=\"user-cell\">{avatar}<div><div><strong>{}</strong></div><div class=\"sub-meta\">{}</div></div></div></td><td><span class=\"kind-badge kind-{}\">{}</span></td><td><div class=\"role-list\">{}</div></td><td>{}</td></tr>",
                escape_html(&p.display_name),
                sub_parts.join(" · "),
                p.kind.css_key(),
                escape_html(p.kind.label()),
                if role_chips.is_empty() { "<span class=\"sub-meta\">—</span>".to_string() } else { role_chips },
                p.message_count
            );
        }
        html.push_str("    </tbody></table></div>\n");
    }
    html.push_str("  </section>\n");

    html.push_str("  <section class=\"card\">\n    <h2>Messages</h2>\n");
    if ctx.messages.is_empty() {
        html.push_str("    <p class=\"empty\">No messages were recorded in this ticket.</p>\n");
    } else {
        html.push_str("    <div class=\"msg-list\">\n");
        for msg in ctx.messages {
            let p = ctx.participant_map.get(&msg.author_id);
            let display_name = p.map(|u| u.display_name.as_str()).unwrap_or_else(|| {
                non_empty(&[
                    msg.author_global_name.as_str(),
                    msg.author_username.as_str(),
                    msg.author_id.as_str(),
                ])
            });
            let username = p
                .map(|u| u.username.as_str())
                .unwrap_or(msg.author_username.as_str());
            let avatar_url = p
                .map(|u| u.avatar_url.as_str())
                .unwrap_or(msg.author_avatar_url.as_str());
            let kind = p.map(|u| u.kind).unwrap_or(if msg.author_is_bot {
                ParticipantKind::Bot
            } else {
                ParticipantKind::Other
            });
            let avatar = render_avatar(avatar_url, display_name, "avatar-md");
            let time_str = escape_html(&format_timestamp(msg.timestamp));
            let user_meta = if username.is_empty() {
                String::new()
            } else {
                format!("<span class=\"sub-meta\">@{}</span>", escape_html(username))
            };
            let _ = write!(
                html,
                "      <article class=\"msg\">{avatar}<div class=\"msg-body\"><div class=\"msg-header\"><span class=\"msg-author\">{}</span>{user_meta}<span class=\"kind-badge kind-{}\">{}</span><time class=\"msg-time\">{time_str}</time></div>",
                escape_html(display_name),
                kind.css_key(),
                escape_html(kind.label()),
            );
            if !msg.content.is_empty() {
                let _ = write!(
                    html,
                    "<p class=\"msg-content\">{}</p>",
                    escape_html(&msg.content)
                );
            }
            let safe_atts: Vec<&str> = msg
                .attachment_urls
                .iter()
                .filter_map(|u| sanitize_url(u))
                .collect();
            if !safe_atts.is_empty() {
                html.push_str("<div class=\"attachments\">");
                for url in safe_atts {
                    let esc_url = escape_html(url);
                    let esc_name = escape_html(&attachment_filename(url));
                    let _ = write!(
                        html,
                        "<a class=\"att-link\" href=\"{esc_url}\" target=\"_blank\" rel=\"noopener noreferrer\">{esc_name}</a>"
                    );
                }
                html.push_str("</div>");
            }
            html.push_str("</div></article>\n");
        }
        html.push_str("    </div>\n");
    }
    html.push_str("  </section>\n</div>\n</body>\n</html>\n");
    html
}

pub fn render_rich_html(ctx: &TranscriptContext<'_>) -> String {
    let ticket_no = ctx.ticket.ticket_number;
    let category_name = ctx
        .category
        .map(|c| c.name.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("Unknown");
    let status = if ctx.ticket.status.trim().is_empty() {
        "closed"
    } else {
        ctx.ticket.status.trim()
    };
    let generated_str = format_timestamp(ctx.generated_at);
    let total_attachments = count_attachments(ctx.messages);

    let mut html = String::with_capacity(28 * 1024);
    let _ = write!(
        html,
        r#"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Ticket #{ticket_no} Transcript</title>
<style>
  :root {{
    color-scheme: dark;
    --bg: #1e1f22;
    --surface: #2b2d31;
    --surface-2: #313338;
    --surface-3: #383a40;
    --border: rgba(255, 255, 255, 0.08);
    --text: #f2f3f5;
    --muted: #b5bac1;
    --subtle: #949ba4;
    --blurple: #5865f2;
    --kind-opener: #3ba55d;
    --kind-claimed: #5865f2;
    --kind-staff: #00b0f4;
    --kind-other: #80848e;
    --kind-bot: #faa61a;
    --warn-bg: rgba(250, 166, 26, 0.12);
    --warn-border: rgba(250, 166, 26, 0.45);
    --warn-text: #ffd479;
    --radius: 14px;
    --shadow: 0 10px 30px rgba(0, 0, 0, 0.28);
  }}
  * {{ box-sizing: border-box; }}
  html {{ scroll-behavior: smooth; }}
  body {{
    margin: 0;
    font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Inter, Helvetica, Arial, sans-serif;
    background: radial-gradient(circle at top right, rgba(88, 101, 242, 0.14), transparent 36%), var(--bg);
    color: var(--text);
    line-height: 1.5;
  }}
  .page {{ max-width: 1180px; margin: 0 auto; padding: 24px 18px 64px; }}
  .hero {{
    background: linear-gradient(135deg, #27293d 0%, #2b2d31 55%, #23252a 100%);
    border: 1px solid rgba(88, 101, 242, 0.28);
    border-radius: 18px;
    padding: 24px 26px;
    box-shadow: var(--shadow);
    margin-bottom: 18px;
  }}
  .hero-top {{
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    align-items: flex-start;
    gap: 14px;
    margin-bottom: 18px;
  }}
  .hero-title-row {{ display: flex; flex-wrap: wrap; align-items: center; gap: 10px; }}
  .ticket-badge {{
    display: inline-flex;
    align-items: center;
    padding: 4px 12px;
    border-radius: 999px;
    background: rgba(88, 101, 242, 0.22);
    border: 1px solid rgba(88, 101, 242, 0.45);
    color: #c7cdfd;
    font-weight: 800;
    font-size: 0.84rem;
    letter-spacing: 0.03em;
  }}
  .category-chip {{
    display: inline-flex;
    align-items: center;
    padding: 4px 12px;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.07);
    border: 1px solid var(--border);
    color: var(--text);
    font-size: 0.82rem;
    font-weight: 600;
  }}
  h1 {{ margin: 0; font-size: 1.7rem; letter-spacing: -0.02em; }}
  .hero-sub {{ margin: 6px 0 0; color: var(--muted); font-size: 0.9rem; }}
  .hero-meta {{
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
    gap: 10px 18px;
    padding: 14px 16px;
    border-radius: 12px;
    background: rgba(0, 0, 0, 0.18);
    border: 1px solid var(--border);
    margin-bottom: 18px;
    font-size: 0.88rem;
  }}
  .meta-label {{ font-size: 0.72rem; text-transform: uppercase; letter-spacing: 0.06em; color: var(--subtle); font-weight: 700; }}
  .meta-value {{ color: var(--text); font-weight: 600; word-break: break-word; }}
  .kpi-grid {{
    display: grid;
    grid-template-columns: repeat(4, minmax(0, 1fr));
    gap: 12px;
  }}
  .kpi-card {{
    background: rgba(255, 255, 255, 0.04);
    border: 1px solid var(--border);
    border-radius: 12px;
    padding: 12px 14px;
  }}
  .kpi-label {{ font-size: 0.74rem; text-transform: uppercase; letter-spacing: 0.05em; color: var(--subtle); font-weight: 700; }}
  .kpi-value {{ font-size: 1.35rem; font-weight: 800; margin-top: 2px; color: #fff; text-transform: capitalize; }}
  .warning-banner {{
    background: var(--warn-bg);
    border: 1px solid var(--warn-border);
    color: var(--warn-text);
    border-radius: 12px;
    padding: 12px 16px;
    margin-bottom: 18px;
    font-size: 0.9rem;
  }}
  .panel {{
    background: var(--surface);
    border: 1px solid var(--border);
    border-radius: var(--radius);
    padding: 18px 20px;
    margin-bottom: 18px;
    box-shadow: 0 4px 16px rgba(0, 0, 0, 0.16);
  }}
  .panel-title {{
    margin: 0 0 14px;
    font-size: 0.95rem;
    text-transform: uppercase;
    letter-spacing: 0.06em;
    color: var(--muted);
    display: flex;
    align-items: center;
    justify-content: space-between;
  }}
  .qa-grid {{
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
    gap: 12px;
  }}
  .qa-card {{
    background: var(--surface-2);
    border: 1px solid var(--border);
    border-radius: 10px;
    padding: 12px 14px;
  }}
  .qa-q {{ font-size: 0.76rem; font-weight: 700; text-transform: uppercase; letter-spacing: 0.04em; color: #a3b0ff; margin-bottom: 4px; }}
  .qa-a {{ margin: 0; white-space: pre-wrap; word-break: break-word; color: var(--text); font-size: 0.92rem; }}
  .participant-grid {{
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(255px, 1fr));
    gap: 12px;
  }}
  .participant-card {{
    background: var(--surface-2);
    border: 1px solid var(--border);
    border-left: 4px solid var(--kind-accent, var(--kind-other));
    border-radius: 12px;
    padding: 12px;
    display: flex;
    flex-direction: column;
    gap: 8px;
    cursor: pointer;
    text-align: left;
    color: inherit;
    font: inherit;
    transition: transform 0.12s ease, border-color 0.12s ease, background 0.12s ease;
  }}
  .participant-card:hover {{ background: var(--surface-3); transform: translateY(-1px); }}
  .participant-card.active {{ outline: 2px solid var(--blurple); background: rgba(88, 101, 242, 0.14); }}
  .p-top {{ display: flex; align-items: center; gap: 10px; min-width: 0; }}
  .p-info {{ min-width: 0; flex: 1; }}
  .p-name {{ font-weight: 700; font-size: 0.95rem; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }}
  .p-handle {{ color: var(--subtle); font-size: 0.78rem; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }}
  .p-meta {{ display: flex; align-items: center; justify-content: space-between; gap: 8px; }}
  .count-pill {{
    font-size: 0.74rem;
    font-weight: 700;
    color: var(--muted);
    background: rgba(255, 255, 255, 0.06);
    border: 1px solid var(--border);
    border-radius: 999px;
    padding: 2px 8px;
    white-space: nowrap;
  }}
  .avatar-wrap {{
    position: relative;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    border-radius: 50%;
    overflow: hidden;
    flex-shrink: 0;
    background: linear-gradient(135deg, #5865f2, #3ba55d);
    color: #fff;
    font-weight: 800;
    box-shadow: 0 2px 8px rgba(0, 0, 0, 0.35);
  }}
  .avatar-md {{ width: 42px; height: 42px; font-size: 0.9rem; }}
  .avatar-img {{ width: 100%; height: 100%; object-fit: cover; display: block; }}
  .avatar-fallback {{ width: 100%; height: 100%; display: flex; align-items: center; justify-content: center; }}
  .kind-opener {{ --kind-accent: var(--kind-opener); }}
  .kind-claimed {{ --kind-accent: var(--kind-claimed); }}
  .kind-staff {{ --kind-accent: var(--kind-staff); }}
  .kind-other {{ --kind-accent: var(--kind-other); }}
  .kind-bot {{ --kind-accent: var(--kind-bot); }}
  .kind-badge {{
    display: inline-flex;
    align-items: center;
    padding: 2px 8px;
    border-radius: 999px;
    font-size: 0.72rem;
    font-weight: 800;
    letter-spacing: 0.02em;
    color: #fff;
    background: var(--kind-accent, var(--kind-other));
    white-space: nowrap;
  }}
  .role-list {{ display: flex; flex-wrap: wrap; gap: 5px; }}
  .role-chip {{
    display: inline-flex;
    align-items: center;
    gap: 5px;
    padding: 2px 8px;
    border-radius: 999px;
    background: rgba(255, 255, 255, 0.05);
    border: 1px solid rgba(255, 255, 255, 0.1);
    font-size: 0.72rem;
    font-weight: 600;
    color: var(--text);
    white-space: nowrap;
  }}
  .role-dot {{ width: 8px; height: 8px; border-radius: 50%; background: var(--role-color, #99aab5); flex-shrink: 0; }}
  .toolbar {{
    position: sticky;
    top: 10px;
    z-index: 20;
    background: rgba(43, 45, 49, 0.94);
    backdrop-filter: blur(10px);
    border: 1px solid var(--border);
    border-radius: 14px;
    padding: 12px 14px;
    margin-bottom: 18px;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.32);
  }}
  .search-wrap {{ flex: 1 1 220px; }}
  #search-input {{
    width: 100%;
    padding: 8px 12px;
    border-radius: 8px;
    border: 1px solid rgba(255, 255, 255, 0.12);
    background: var(--bg);
    color: var(--text);
    font-size: 0.9rem;
    outline: none;
  }}
  #search-input:focus {{ border-color: var(--blurple); box-shadow: 0 0 0 2px rgba(88, 101, 242, 0.25); }}
  .filter-group {{ display: flex; flex-wrap: wrap; gap: 6px; }}
  .filter-pill, .tool-btn {{
    padding: 6px 11px;
    border-radius: 999px;
    border: 1px solid var(--border);
    background: var(--surface-3);
    color: var(--muted);
    font-size: 0.78rem;
    font-weight: 700;
    cursor: pointer;
    transition: background 0.12s ease, color 0.12s ease, border-color 0.12s ease;
  }}
  .filter-pill:hover, .tool-btn:hover {{ color: #fff; background: #43464e; }}
  .filter-pill.active {{ background: var(--blurple); border-color: var(--blurple); color: #fff; }}
  .tool-actions {{ display: flex; flex-wrap: wrap; align-items: center; gap: 6px; margin-left: auto; }}
  #clear-user-btn {{ display: none; border-color: rgba(250, 166, 26, 0.5); color: #ffd479; }}
  #visible-count {{ font-size: 0.78rem; color: var(--subtle); font-weight: 600; white-space: nowrap; }}
  .stream {{ display: flex; flex-direction: column; gap: 10px; }}
  .message {{
    display: flex;
    gap: 14px;
    padding: 14px 16px;
    border-radius: 12px;
    background: var(--surface-2);
    border: 1px solid var(--border);
    border-left: 4px solid var(--kind-accent, var(--kind-other));
    transition: background 0.12s ease;
  }}
  .message:hover {{ background: #36383f; }}
  .message.hidden {{ display: none; }}
  .msg-body {{ min-width: 0; flex: 1; }}
  .msg-header {{ display: flex; flex-wrap: wrap; align-items: center; gap: 8px; margin-bottom: 5px; }}
  .msg-author {{ font-weight: 700; font-size: 0.98rem; color: #fff; }}
  .msg-handle {{ color: var(--subtle); font-size: 0.8rem; }}
  .msg-time {{ color: var(--subtle); font-size: 0.78rem; margin-left: auto; }}
  .msg-content {{ margin: 0; white-space: pre-wrap; word-break: break-word; color: #dbdee1; font-size: 0.95rem; }}
  .attachments {{ margin-top: 10px; display: flex; flex-wrap: wrap; gap: 10px; align-items: flex-start; }}
  .att-image-btn {{
    padding: 0;
    border: 1px solid var(--border);
    border-radius: 10px;
    overflow: hidden;
    background: var(--bg);
    cursor: zoom-in;
    max-width: 340px;
    display: inline-block;
  }}
  .att-image-btn img {{ display: block; max-width: 100%; max-height: 240px; object-fit: cover; }}
  .att-chip {{
    display: inline-flex;
    align-items: center;
    gap: 6px;
    padding: 7px 12px;
    border-radius: 8px;
    background: var(--bg);
    border: 1px solid rgba(255, 255, 255, 0.12);
    color: #96a4ff;
    text-decoration: none;
    font-size: 0.84rem;
    font-weight: 600;
    word-break: break-all;
  }}
  .att-chip:hover {{ border-color: var(--blurple); text-decoration: underline; }}
  .empty {{ color: var(--subtle); font-style: italic; margin: 0; }}
  #lightbox {{
    display: none;
    position: fixed;
    inset: 0;
    z-index: 100;
    background: rgba(0, 0, 0, 0.86);
    align-items: center;
    justify-content: center;
    padding: 24px;
  }}
  #lightbox.open {{ display: flex; }}
  #lightbox img {{ max-width: 92vw; max-height: 86vh; border-radius: 10px; box-shadow: 0 20px 60px rgba(0, 0, 0, 0.65); }}
  #lightbox-close {{
    position: absolute;
    top: 18px;
    right: 20px;
    width: 38px;
    height: 38px;
    border-radius: 50%;
    border: 1px solid rgba(255, 255, 255, 0.25);
    background: rgba(30, 31, 34, 0.9);
    color: #fff;
    font-size: 1.2rem;
    cursor: pointer;
  }}
  @media (max-width: 900px) {{
    .kpi-grid {{ grid-template-columns: repeat(2, minmax(0, 1fr)); }}
    .toolbar {{ position: static; }}
    .tool-actions {{ margin-left: 0; }}
    .msg-time {{ margin-left: 0; width: 100%; }}
  }}
  @media print {{
    body {{ background: #fff; color: #111; }}
    .toolbar, #lightbox {{ display: none !important; }}
    .hero, .panel, .message, .participant-card, .qa-card {{
      background: #fff !important;
      color: #111 !important;
      border-color: #cbd5e1 !important;
      box-shadow: none !important;
    }}
    .msg-content, .qa-a, .meta-value, .kpi-value, .msg-author {{ color: #111 !important; }}
    .message {{ break-inside: avoid; }}
  }}
</style>
</head>
<body>
<div class="page" id="top">
  <header class="hero">
    <div class="hero-top">
      <div>
        <div class="hero-title-row">
          <span class="ticket-badge">Ticket #{ticket_no}</span>
          <span class="category-chip">{cat_esc}</span>
        </div>
        <h1>Support Ticket Transcript</h1>
        <p class="hero-sub">Generated {gen_esc}</p>
      </div>
    </div>
    <div class="hero-meta">
      <div><div class="meta-label">Guild / Channel</div><div class="meta-value">{guild_esc} / {channel_esc}</div></div>
      <div><div class="meta-label">Opener</div><div class="meta-value">{opener_ref}</div></div>
      <div><div class="meta-label">Claimed By</div><div class="meta-value">{claimer_ref}</div></div>
      <div><div class="meta-label">Closed By</div><div class="meta-value">{closer_ref}</div></div>
      <div><div class="meta-label">Close Reason</div><div class="meta-value">{reason_esc}</div></div>
    </div>
    <div class="kpi-grid">
      <div class="kpi-card"><div class="kpi-label">Messages</div><div class="kpi-value">{msg_count}</div></div>
      <div class="kpi-card"><div class="kpi-label">Participants</div><div class="kpi-value">{part_count}</div></div>
      <div class="kpi-card"><div class="kpi-label">Attachments</div><div class="kpi-value">{total_attachments}</div></div>
      <div class="kpi-card"><div class="kpi-label">Status</div><div class="kpi-value">{status_esc}</div></div>
    </div>
  </header>
"#,
        cat_esc = escape_html(category_name),
        gen_esc = escape_html(&generated_str),
        guild_esc = escape_html(&ctx.ticket.guild_id),
        channel_esc = escape_html(&ctx.ticket.channel_id),
        opener_ref = format_user_ref(ctx, &ctx.ticket.opener_id),
        claimer_ref = format_user_ref(ctx, &ctx.ticket.claimed_by),
        closer_ref = format_user_ref(ctx, ctx.closed_by_id),
        reason_esc = if ctx.reason.trim().is_empty() {
            "—".to_string()
        } else {
            escape_html(ctx.reason)
        },
        msg_count = ctx.messages.len(),
        part_count = ctx.participants.len(),
        status_esc = escape_html(status),
    );

    if let Some(warning) = ctx.fetch_warning.filter(|w| !w.trim().is_empty()) {
        let _ = writeln!(
            html,
            "  <div class=\"warning-banner\"><strong>Fetch Warning:</strong> {}</div>",
            escape_html(warning)
        );
    }

    let qas = form_pairs(ctx.ticket, ctx.category);
    if !qas.is_empty() {
        html.push_str("  <section class=\"panel\">\n    <h2 class=\"panel-title\"><span>Form Submission</span></h2>\n    <div class=\"qa-grid\">\n");
        for (q, a) in qas {
            let _ = writeln!(
                html,
                "      <div class=\"qa-card\"><div class=\"qa-q\">{}</div><p class=\"qa-a\">{}</p></div>",
                escape_html(&q),
                if a.trim().is_empty() {
                    "—".to_string()
                } else {
                    escape_html(a)
                }
            );
        }
        html.push_str("    </div>\n  </section>\n");
    }

    html.push_str("  <section class=\"panel\">\n    <h2 class=\"panel-title\"><span>Participant Directory</span><span>Click a card to filter</span></h2>\n");
    if ctx.participants.is_empty() {
        html.push_str("    <p class=\"empty\">No participants recorded.</p>\n");
    } else {
        html.push_str("    <div class=\"participant-grid\">\n");
        for p in &ctx.participants {
            let avatar = render_avatar(&p.avatar_url, &p.display_name, "avatar-md");
            let role_chips = render_role_chips(&p.roles);
            let mut handle_parts = Vec::new();
            if !p.username.is_empty() {
                handle_parts.push(format!("@{}", escape_html(&p.username)));
            }
            if !p.nickname.is_empty() {
                handle_parts.push(format!("Nick: {}", escape_html(&p.nickname)));
            }
            let _ = writeln!(
                html,
                "      <button type=\"button\" class=\"participant-card kind-{}\" data-user-id=\"{}\"><div class=\"p-top\">{avatar}<div class=\"p-info\"><div class=\"p-name\">{}</div><div class=\"p-handle\">{}</div></div></div><div class=\"p-meta\"><span class=\"kind-badge kind-{}\">{}</span><span class=\"count-pill\">{} msg</span></div><div class=\"role-list\">{}</div></button>",
                p.kind.css_key(),
                escape_html(&p.user_id),
                escape_html(&p.display_name),
                handle_parts.join(" · "),
                p.kind.css_key(),
                escape_html(p.kind.label()),
                p.message_count,
                role_chips
            );
        }
        html.push_str("    </div>\n");
    }
    html.push_str("  </section>\n");

    html.push_str(
        r#"  <nav class="toolbar" aria-label="Transcript filters">
    <div class="search-wrap">
      <input id="search-input" type="search" placeholder="Search messages, users, nicknames, or attachments...">
    </div>
    <div class="filter-group">
      <button type="button" class="filter-pill active" data-kind="all">All</button>
      <button type="button" class="filter-pill" data-kind="opener">Opener</button>
      <button type="button" class="filter-pill" data-kind="claimed">Claimed Staff</button>
      <button type="button" class="filter-pill" data-kind="staff">Staff</button>
      <button type="button" class="filter-pill" data-kind="other">Other</button>
      <button type="button" class="filter-pill" data-kind="bot">Bot</button>
    </div>
    <div class="tool-actions">
      <button type="button" class="tool-btn" id="clear-user-btn">Clear User</button>
      <span id="visible-count"></span>
      <button type="button" class="tool-btn" id="jump-top-btn">Top</button>
      <button type="button" class="tool-btn" id="jump-bottom-btn">Bottom</button>
      <button type="button" class="tool-btn" id="print-btn">Print / Save</button>
    </div>
  </nav>
"#,
    );

    html.push_str("  <section class=\"panel\">\n    <h2 class=\"panel-title\"><span>Message Stream</span></h2>\n");
    if ctx.messages.is_empty() {
        html.push_str("    <p class=\"empty\">No messages were recorded in this ticket.</p>\n");
    } else {
        html.push_str("    <div class=\"stream\" id=\"message-stream\">\n");
        for msg in ctx.messages {
            let p = ctx.participant_map.get(&msg.author_id);
            let display_name = p.map(|u| u.display_name.as_str()).unwrap_or_else(|| {
                non_empty(&[
                    msg.author_global_name.as_str(),
                    msg.author_username.as_str(),
                    msg.author_id.as_str(),
                ])
            });
            let username = p
                .map(|u| u.username.as_str())
                .unwrap_or(msg.author_username.as_str());
            let nickname = p.map(|u| u.nickname.as_str()).unwrap_or("");
            let avatar_url = p
                .map(|u| u.avatar_url.as_str())
                .unwrap_or(msg.author_avatar_url.as_str());
            let kind = p.map(|u| u.kind).unwrap_or(if msg.author_is_bot {
                ParticipantKind::Bot
            } else {
                ParticipantKind::Other
            });
            let avatar = render_avatar(avatar_url, display_name, "avatar-md");
            let time_str = escape_html(&format_timestamp(msg.timestamp));
            let safe_atts: Vec<&str> = msg
                .attachment_urls
                .iter()
                .filter_map(|u| sanitize_url(u))
                .collect();
            let search_blob = format!(
                "{} {} {} {} {}",
                display_name,
                username,
                nickname,
                msg.content,
                safe_atts
                    .iter()
                    .map(|u| attachment_filename(u))
                    .collect::<Vec<_>>()
                    .join(" ")
            )
            .to_lowercase();
            let mut handle_meta = Vec::new();
            if !username.is_empty() {
                handle_meta.push(format!("@{}", escape_html(username)));
            }
            if !nickname.is_empty() {
                handle_meta.push(format!("Nick: {}", escape_html(nickname)));
            }
            let _ = write!(
                html,
                "      <article class=\"message kind-{}\" data-kind=\"{}\" data-user-id=\"{}\" data-search=\"{}\">{avatar}<div class=\"msg-body\"><div class=\"msg-header\"><span class=\"msg-author\">{}</span><span class=\"msg-handle\">{}</span><span class=\"kind-badge kind-{}\">{}</span><time class=\"msg-time\">{time_str}</time></div>",
                kind.css_key(),
                kind.css_key(),
                escape_html(&msg.author_id),
                escape_html(&search_blob),
                escape_html(display_name),
                handle_meta.join(" · "),
                kind.css_key(),
                escape_html(kind.label()),
            );
            if !msg.content.is_empty() {
                let _ = write!(
                    html,
                    "<p class=\"msg-content\">{}</p>",
                    escape_html(&msg.content)
                );
            }
            if !safe_atts.is_empty() {
                html.push_str("<div class=\"attachments\">");
                for url in safe_atts {
                    let esc_url = escape_html(url);
                    let esc_name = escape_html(&attachment_filename(url));
                    if is_image_url(url) {
                        let _ = write!(
                            html,
                            "<button type=\"button\" class=\"att-image-btn\" data-lightbox-src=\"{esc_url}\" data-lightbox-alt=\"{esc_name}\"><img src=\"{esc_url}\" alt=\"{esc_name}\" loading=\"lazy\"></button>"
                        );
                    } else {
                        let _ = write!(
                            html,
                            "<a class=\"att-chip\" href=\"{esc_url}\" target=\"_blank\" rel=\"noopener noreferrer\">{esc_name}</a>"
                        );
                    }
                }
                html.push_str("</div>");
            }
            html.push_str("</div></article>\n");
        }
        html.push_str("    </div>\n");
    }
    html.push_str("  </section>\n  <div id=\"bottom\"></div>\n</div>\n");

    html.push_str(
        r#"<div id="lightbox" role="dialog" aria-modal="true" aria-label="Attachment preview">
  <button type="button" id="lightbox-close" aria-label="Close preview">&times;</button>
  <img id="lightbox-img" src="" alt="">
</div>
<script>
(function() {
  var searchInput = document.getElementById('search-input');
  var filterPills = Array.prototype.slice.call(document.querySelectorAll('.filter-pill'));
  var participantCards = Array.prototype.slice.call(document.querySelectorAll('.participant-card'));
  var messages = Array.prototype.slice.call(document.querySelectorAll('.message'));
  var clearUserBtn = document.getElementById('clear-user-btn');
  var visibleCount = document.getElementById('visible-count');
  var activeKind = 'all';
  var activeUser = '';

  function applyFilters() {
    var q = (searchInput ? searchInput.value : '').trim().toLowerCase();
    var shown = 0;
    messages.forEach(function(el) {
      var kindMatch = activeKind === 'all' || el.getAttribute('data-kind') === activeKind;
      var userMatch = !activeUser || el.getAttribute('data-user-id') === activeUser;
      var textMatch = !q || (el.getAttribute('data-search') || '').indexOf(q) !== -1;
      var visible = kindMatch && userMatch && textMatch;
      el.classList.toggle('hidden', !visible);
      if (visible) shown++;
    });
    if (visibleCount) {
      visibleCount.textContent = shown + ' / ' + messages.length + ' shown';
    }
    if (clearUserBtn) {
      clearUserBtn.style.display = activeUser ? 'inline-block' : 'none';
    }
    participantCards.forEach(function(card) {
      card.classList.toggle('active', !!activeUser && card.getAttribute('data-user-id') === activeUser);
    });
  }

  filterPills.forEach(function(btn) {
    btn.addEventListener('click', function() {
      activeKind = btn.getAttribute('data-kind') || 'all';
      filterPills.forEach(function(p) { p.classList.toggle('active', p === btn); });
      applyFilters();
    });
  });

  participantCards.forEach(function(card) {
    card.addEventListener('click', function() {
      var uid = card.getAttribute('data-user-id') || '';
      activeUser = (activeUser === uid) ? '' : uid;
      applyFilters();
    });
  });

  if (clearUserBtn) {
    clearUserBtn.addEventListener('click', function() {
      activeUser = '';
      applyFilters();
    });
  }
  if (searchInput) {
    searchInput.addEventListener('input', applyFilters);
  }

  var jumpTop = document.getElementById('jump-top-btn');
  var jumpBottom = document.getElementById('jump-bottom-btn');
  var printBtn = document.getElementById('print-btn');
  if (jumpTop) jumpTop.addEventListener('click', function() { window.scrollTo({ top: 0, behavior: 'smooth' }); });
  if (jumpBottom) jumpBottom.addEventListener('click', function() {
    var b = document.getElementById('bottom');
    if (b) b.scrollIntoView({ behavior: 'smooth' });
  });
  if (printBtn) printBtn.addEventListener('click', function() { window.print(); });

  var lightbox = document.getElementById('lightbox');
  var lightboxImg = document.getElementById('lightbox-img');
  var lightboxClose = document.getElementById('lightbox-close');
  function closeLightbox() {
    if (!lightbox) return;
    lightbox.classList.remove('open');
    if (lightboxImg) lightboxImg.src = '';
  }
  document.querySelectorAll('.att-image-btn').forEach(function(btn) {
    btn.addEventListener('click', function() {
      var src = btn.getAttribute('data-lightbox-src');
      var alt = btn.getAttribute('data-lightbox-alt') || '';
      if (!lightbox || !lightboxImg || !src) return;
      lightboxImg.src = src;
      lightboxImg.alt = alt;
      lightbox.classList.add('open');
    });
  });
  if (lightboxClose) lightboxClose.addEventListener('click', closeLightbox);
  if (lightbox) {
    lightbox.addEventListener('click', function(e) {
      if (e.target === lightbox) closeLightbox();
    });
  }
  document.addEventListener('keydown', function(e) {
    if (e.key === 'Escape') closeLightbox();
  });

  applyFilters();
})();
</script>
</body>
</html>
"#,
    );

    html
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    fn sample_ticket() -> TicketRecord {
        TicketRecord {
            id: 1,
            guild_id: "100".to_string(),
            ticket_number: 42,
            category_id: 7,
            channel_id: "200".to_string(),
            opener_id: "u_opener".to_string(),
            status: "closed".to_string(),
            form_answers: vec!["Billing issue".to_string(), "Invoice #991".to_string()],
            claimed_by: "u_claimer".to_string(),
            closed_by: "u_claimer".to_string(),
            transcript: String::new(),
            created_at_ms: 1_700_000_000_000,
            closed_at_ms: Some(1_700_000_600_000),
        }
    }

    fn sample_category() -> TicketCategory {
        TicketCategory {
            id: 7,
            guild_id: "100".to_string(),
            slug: "billing".to_string(),
            name: "Billing Support".to_string(),
            description: "Help with payments".to_string(),
            staff_role_ids: vec!["r_staff".to_string()],
            log_channel_id: "300".to_string(),
            parent_category_id: "400".to_string(),
            questions: vec!["Topic".to_string(), "Invoice ID".to_string()],
            enabled: true,
            created_at_ms: 1_699_000_000_000,
        }
    }

    fn sample_roles() -> Vec<GuildRoleDetails> {
        vec![
            GuildRoleDetails {
                id: "100".to_string(),
                name: "@everyone".to_string(),
                color: 0,
                position: 0,
                ..Default::default()
            },
            GuildRoleDetails {
                id: "r_member".to_string(),
                name: "Member".to_string(),
                color: 0x3498db,
                position: 5,
                ..Default::default()
            },
            GuildRoleDetails {
                id: "r_staff".to_string(),
                name: "Support Team".to_string(),
                color: 0x2ecc71,
                position: 20,
                ..Default::default()
            },
            GuildRoleDetails {
                id: "r_lead".to_string(),
                name: "Lead Mod".to_string(),
                color: 0xe74c3c,
                position: 30,
                ..Default::default()
            },
        ]
    }

    fn sample_ts(offset_secs: i64) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 20, 12, 0, 0).unwrap()
            + chrono::Duration::seconds(offset_secs)
    }

    #[test]
    fn participant_classification_precedence() {
        let ticket = sample_ticket();
        let cat = sample_category();
        let roles = sample_roles();

        let messages = vec![
            ChannelMessageInfo {
                id: "1".to_string(),
                channel_id: "200".to_string(),
                author_id: "u_opener".to_string(),
                author_username: "alice".to_string(),
                author_global_name: "Alice".to_string(),
                author_avatar_url: "https://cdn.discordapp.com/avatars/1/a.png".to_string(),
                author_is_bot: false,
                content: "Need help".to_string(),
                attachment_urls: vec![],
                timestamp: sample_ts(0),
            },
            ChannelMessageInfo {
                id: "2".to_string(),
                channel_id: "200".to_string(),
                author_id: "u_claimer".to_string(),
                author_username: "bob".to_string(),
                author_global_name: "Bob".to_string(),
                author_avatar_url: String::new(),
                author_is_bot: false,
                content: "Claimed!".to_string(),
                attachment_urls: vec![],
                timestamp: sample_ts(10),
            },
            ChannelMessageInfo {
                id: "3".to_string(),
                channel_id: "200".to_string(),
                author_id: "u_staff".to_string(),
                author_username: "carol".to_string(),
                author_global_name: "Carol".to_string(),
                author_avatar_url: String::new(),
                author_is_bot: false,
                content: "Checking logs".to_string(),
                attachment_urls: vec![],
                timestamp: sample_ts(20),
            },
            ChannelMessageInfo {
                id: "4".to_string(),
                channel_id: "200".to_string(),
                author_id: "u_other".to_string(),
                author_username: "dave".to_string(),
                author_global_name: "Dave".to_string(),
                author_avatar_url: String::new(),
                author_is_bot: false,
                content: "I saw this too".to_string(),
                attachment_urls: vec![],
                timestamp: sample_ts(30),
            },
            ChannelMessageInfo {
                id: "5".to_string(),
                channel_id: "200".to_string(),
                author_id: "u_bot".to_string(),
                author_username: "keksebot".to_string(),
                author_global_name: "Kekse Bot".to_string(),
                author_avatar_url: String::new(),
                author_is_bot: true,
                content: "Ticket opened".to_string(),
                attachment_urls: vec![],
                timestamp: sample_ts(40),
            },
        ];

        let mut profiles = HashMap::new();
        profiles.insert(
            "u_opener".to_string(),
            GuildMemberProfile {
                user_id: "u_opener".to_string(),
                username: "alice".to_string(),
                global_name: "Alice G".to_string(),
                nickname: "Alice Nick".to_string(),
                avatar_url: "https://cdn.discordapp.com/avatars/1/a.png".to_string(),
                is_bot: false,
                role_ids: vec!["r_staff".to_string()],
            },
        );
        profiles.insert(
            "u_claimer".to_string(),
            GuildMemberProfile {
                user_id: "u_claimer".to_string(),
                username: "bob".to_string(),
                global_name: "Bob G".to_string(),
                nickname: "Bob Staff".to_string(),
                avatar_url: String::new(),
                is_bot: false,
                role_ids: vec!["r_staff".to_string(), "r_lead".to_string()],
            },
        );
        profiles.insert(
            "u_staff".to_string(),
            GuildMemberProfile {
                user_id: "u_staff".to_string(),
                username: "carol".to_string(),
                global_name: "Carol".to_string(),
                nickname: String::new(),
                avatar_url: String::new(),
                is_bot: false,
                role_ids: vec!["r_staff".to_string()],
            },
        );
        profiles.insert(
            "u_other".to_string(),
            GuildMemberProfile {
                user_id: "u_other".to_string(),
                username: "dave".to_string(),
                global_name: "Dave".to_string(),
                nickname: String::new(),
                avatar_url: String::new(),
                is_bot: false,
                role_ids: vec!["r_member".to_string()],
            },
        );

        let ctx = build_transcript_context(
            &ticket,
            Some(&cat),
            "u_claimer",
            "Resolved",
            &messages,
            &profiles,
            &roles,
            None,
            sample_ts(60),
        );

        assert_eq!(
            ctx.participant_map["u_opener"].kind,
            ParticipantKind::Opener
        );
        assert_eq!(
            ctx.participant_map["u_claimer"].kind,
            ParticipantKind::ClaimedStaff
        );
        assert_eq!(ctx.participant_map["u_staff"].kind, ParticipantKind::Staff);
        assert_eq!(ctx.participant_map["u_other"].kind, ParticipantKind::Other);
        assert_eq!(ctx.participant_map["u_bot"].kind, ParticipantKind::Bot);
        assert_eq!(ctx.participant_map["u_opener"].kind.label(), "Opener");
        assert_eq!(
            ctx.participant_map["u_claimer"].kind.label(),
            "Claimed Staff"
        );
        assert_eq!(ctx.participant_map["u_staff"].kind.label(), "Staff");
        assert_eq!(ctx.participant_map["u_other"].kind.label(), "Other");
        assert_eq!(ctx.participant_map["u_bot"].kind.label(), "Bot");
        assert_eq!(
            ctx.participants.iter().map(|p| p.kind).collect::<Vec<_>>(),
            vec![
                ParticipantKind::Opener,
                ParticipantKind::ClaimedStaff,
                ParticipantKind::Staff,
                ParticipantKind::Other,
                ParticipantKind::Bot,
            ]
        );
    }

    #[test]
    fn roles_exclude_everyone_and_sort_by_position() {
        let ticket = sample_ticket();
        let cat = sample_category();
        let roles = sample_roles();
        let messages = vec![ChannelMessageInfo {
            id: "1".to_string(),
            channel_id: "200".to_string(),
            author_id: "u_claimer".to_string(),
            author_username: "bob".to_string(),
            content: "hi".to_string(),
            timestamp: sample_ts(0),
            ..Default::default()
        }];
        let mut profiles = HashMap::new();
        profiles.insert(
            "u_claimer".to_string(),
            GuildMemberProfile {
                user_id: "u_claimer".to_string(),
                username: "bob".to_string(),
                role_ids: vec![
                    "100".to_string(),
                    "r_member".to_string(),
                    "r_staff".to_string(),
                    "r_lead".to_string(),
                ],
                ..Default::default()
            },
        );

        let ctx = build_transcript_context(
            &ticket,
            Some(&cat),
            "u_claimer",
            "Done",
            &messages,
            &profiles,
            &roles,
            None,
            sample_ts(10),
        );

        let bob = &ctx.participant_map["u_claimer"];
        assert_eq!(
            bob.roles,
            vec![
                RoleBadge {
                    id: "r_lead".to_string(),
                    name: "Lead Mod".to_string(),
                    color_hex: "#e74c3c".to_string(),
                },
                RoleBadge {
                    id: "r_staff".to_string(),
                    name: "Support Team".to_string(),
                    color_hex: "#2ecc71".to_string(),
                },
                RoleBadge {
                    id: "r_member".to_string(),
                    name: "Member".to_string(),
                    color_hex: "#3498db".to_string(),
                },
            ]
        );
    }

    #[test]
    fn xss_and_unsafe_urls_escaped_in_both_html_formats() {
        let mut ticket = sample_ticket();
        ticket.form_answers = vec!["<script>alert('form')</script>".to_string()];
        let cat = sample_category();
        let roles = vec![GuildRoleDetails {
            id: "r_staff".to_string(),
            name: "<img src=x onerror=alert('role')>".to_string(),
            color: 0xabcdef,
            position: 10,
            ..Default::default()
        }];
        let messages = vec![ChannelMessageInfo {
            id: "1".to_string(),
            channel_id: "200".to_string(),
            author_id: "u_opener".to_string(),
            author_username: "bad<script>user".to_string(),
            author_global_name: "Bad\"User'".to_string(),
            author_avatar_url: "javascript:alert(1)".to_string(),
            author_is_bot: false,
            content: "<script>alert('msg')</script>".to_string(),
            attachment_urls: vec![
                "javascript:alert(2)".to_string(),
                "https://cdn.discordapp.com/attachments/1/2/ok.png".to_string(),
            ],
            timestamp: sample_ts(0),
        }];
        let mut profiles = HashMap::new();
        profiles.insert(
            "u_opener".to_string(),
            GuildMemberProfile {
                user_id: "u_opener".to_string(),
                username: "bad<script>user".to_string(),
                global_name: "Bad\"User'".to_string(),
                nickname: "<b>Nick</b>".to_string(),
                avatar_url: "javascript:alert(1)".to_string(),
                role_ids: vec!["r_staff".to_string()],
                ..Default::default()
            },
        );

        let ctx = build_transcript_context(
            &ticket,
            Some(&cat),
            "u_claimer",
            "<script>alert('reason')</script>",
            &messages,
            &profiles,
            &roles,
            Some("<script>alert('warn')</script>"),
            sample_ts(10),
        );

        for html in [render_simple_html(&ctx), render_rich_html(&ctx)] {
            assert!(!html.contains("<script>alert("));
            assert!(!html.contains("javascript:alert("));
            assert!(!html.contains("<img src=x onerror=alert('role')>"));
            assert!(html.contains("&lt;script&gt;alert(&#39;msg&#39;)&lt;/script&gt;"));
            assert!(html.contains("&lt;script&gt;alert(&#39;reason&#39;)&lt;/script&gt;"));
            assert!(html.contains("&lt;script&gt;alert(&#39;form&#39;)&lt;/script&gt;"));
            assert!(html.contains("&lt;script&gt;alert(&#39;warn&#39;)&lt;/script&gt;"));
            assert!(html.contains("&lt;b&gt;Nick&lt;/b&gt;"));
            assert!(html.contains("https://cdn.discordapp.com/attachments/1/2/ok.png"));
        }

        assert_eq!(sanitize_url("javascript:alert(1)"), None);
        assert_eq!(sanitize_url("data:text/html,boom"), None);
        assert_eq!(
            sanitize_url("https://example.com/a.png"),
            Some("https://example.com/a.png")
        );
        assert_eq!(
            sanitize_url("http://example.com/a.png"),
            Some("http://example.com/a.png")
        );
        assert_eq!(
            escape_html("a&b<c>d\"e'f"),
            "a&amp;b&lt;c&gt;d&quot;e&#39;f"
        );
    }

    #[test]
    fn simple_html_contains_metadata_participants_and_messages() {
        let ticket = sample_ticket();
        let cat = sample_category();
        let roles = sample_roles();
        let messages = vec![
            ChannelMessageInfo {
                id: "1".to_string(),
                channel_id: "200".to_string(),
                author_id: "u_opener".to_string(),
                author_username: "alice".to_string(),
                author_global_name: "Alice".to_string(),
                author_avatar_url: "https://cdn.discordapp.com/avatars/1/a.png".to_string(),
                author_is_bot: false,
                content: "Hello support team".to_string(),
                attachment_urls: vec![
                    "https://cdn.discordapp.com/attachments/1/2/inv.pdf".to_string()
                ],
                timestamp: sample_ts(0),
            },
            ChannelMessageInfo {
                id: "2".to_string(),
                channel_id: "200".to_string(),
                author_id: "u_claimer".to_string(),
                author_username: "bob".to_string(),
                author_global_name: "Bob".to_string(),
                content: "Looking into it".to_string(),
                timestamp: sample_ts(15),
                ..Default::default()
            },
        ];
        let mut profiles = HashMap::new();
        profiles.insert(
            "u_opener".to_string(),
            GuildMemberProfile {
                user_id: "u_opener".to_string(),
                username: "alice".to_string(),
                global_name: "Alice Wonder".to_string(),
                nickname: "Ally".to_string(),
                avatar_url: "https://cdn.discordapp.com/avatars/1/a.png".to_string(),
                role_ids: vec!["r_member".to_string()],
                ..Default::default()
            },
        );
        profiles.insert(
            "u_claimer".to_string(),
            GuildMemberProfile {
                user_id: "u_claimer".to_string(),
                username: "bob".to_string(),
                global_name: "Bob Builder".to_string(),
                nickname: "Bobby".to_string(),
                avatar_url: String::new(),
                role_ids: vec!["r_staff".to_string()],
                ..Default::default()
            },
        );

        let ctx = build_transcript_context(
            &ticket,
            Some(&cat),
            "u_claimer",
            "Issue resolved",
            &messages,
            &profiles,
            &roles,
            Some("History truncated at 500 messages"),
            sample_ts(30),
        );

        let html = render_simple_html(&ctx);
        assert!(html.contains("<!DOCTYPE html>"));
        assert!(html.contains("Ticket #42"));
        assert!(html.contains("Billing Support"));
        assert!(html.contains("Issue resolved"));
        assert!(html.contains("History truncated at 500 messages"));
        assert!(html.contains("Invoice #991"));
        assert!(html.contains("Ally"));
        assert!(html.contains("@alice"));
        assert!(html.contains("Bobby"));
        assert!(html.contains("@bob"));
        assert!(html.contains("Opener"));
        assert!(html.contains("Claimed Staff"));
        assert!(html.contains("Support Team"));
        assert!(html.contains("Hello support team"));
        assert!(html.contains("Looking into it"));
        assert!(html.contains("https://cdn.discordapp.com/avatars/1/a.png"));
        assert!(html.contains("https://cdn.discordapp.com/attachments/1/2/inv.pdf"));
        assert!(html.contains("avatar-fallback"));
    }

    #[test]
    fn rich_html_contains_stats_filters_lightbox_and_participant_cards() {
        let ticket = sample_ticket();
        let cat = sample_category();
        let roles = sample_roles();
        let messages = vec![
            ChannelMessageInfo {
                id: "1".to_string(),
                channel_id: "200".to_string(),
                author_id: "u_opener".to_string(),
                author_username: "alice".to_string(),
                author_global_name: "Alice".to_string(),
                author_avatar_url: "https://cdn.discordapp.com/avatars/1/a.png".to_string(),
                author_is_bot: false,
                content: "Attached screenshot".to_string(),
                attachment_urls: vec![
                    "https://cdn.discordapp.com/attachments/1/2/shot.png".to_string()
                ],
                timestamp: sample_ts(0),
            },
            ChannelMessageInfo {
                id: "2".to_string(),
                channel_id: "200".to_string(),
                author_id: "u_claimer".to_string(),
                author_username: "bob".to_string(),
                author_global_name: "Bob".to_string(),
                content: "All fixed!".to_string(),
                timestamp: sample_ts(20),
                ..Default::default()
            },
        ];
        let mut profiles = HashMap::new();
        profiles.insert(
            "u_opener".to_string(),
            GuildMemberProfile {
                user_id: "u_opener".to_string(),
                username: "alice".to_string(),
                global_name: "Alice".to_string(),
                nickname: "Ally".to_string(),
                avatar_url: "https://cdn.discordapp.com/avatars/1/a.png".to_string(),
                role_ids: vec!["r_member".to_string()],
                ..Default::default()
            },
        );
        profiles.insert(
            "u_claimer".to_string(),
            GuildMemberProfile {
                user_id: "u_claimer".to_string(),
                username: "bob".to_string(),
                global_name: "Bob".to_string(),
                nickname: "Bobby".to_string(),
                role_ids: vec!["r_staff".to_string()],
                ..Default::default()
            },
        );

        let ctx = build_transcript_context(
            &ticket,
            Some(&cat),
            "u_claimer",
            "Resolved",
            &messages,
            &profiles,
            &roles,
            None,
            sample_ts(30),
        );

        let html = render_rich_html(&ctx);
        assert!(html.contains("<!DOCTYPE html>"));
        assert!(html.contains("<style>"));
        assert!(html.contains("<script>"));
        assert!(html.contains("Ticket #42"));
        assert!(html.contains("Messages"));
        assert!(html.contains("Participants"));
        assert!(html.contains("Attachments"));
        assert!(html.contains("search-input"));
        assert!(html.contains("filter-pill"));
        assert!(html.contains("participant-card"));
        assert!(html.contains("lightbox"));
        assert!(html.contains("Claimed Staff"));
        assert!(html.contains("Support Team"));
        assert!(html.contains("Ally"));
        assert!(html.contains("@alice"));
        assert!(html.contains("shot.png"));
    }

    #[test]
    fn self_contained_no_external_cdn_links() {
        let ticket = sample_ticket();
        let cat = sample_category();
        let roles = sample_roles();
        let messages = vec![ChannelMessageInfo {
            id: "1".to_string(),
            channel_id: "200".to_string(),
            author_id: "u_opener".to_string(),
            author_username: "alice".to_string(),
            content: "hi".to_string(),
            timestamp: sample_ts(0),
            ..Default::default()
        }];
        let ctx = build_transcript_context(
            &ticket,
            Some(&cat),
            "u_claimer",
            "Done",
            &messages,
            &HashMap::new(),
            &roles,
            None,
            sample_ts(10),
        );

        for html in [render_simple_html(&ctx), render_rich_html(&ctx)] {
            assert!(!html.contains("<link href=\"http"));
            assert!(!html.contains("<script src=\"http"));
            assert!(!html.contains("@import url("));
        }
    }

    #[test]
    fn escape_html_escapes_all_five_special_chars_and_preserves_unicode() {
        assert_eq!(escape_html(""), "");
        assert_eq!(escape_html("plain text 123"), "plain text 123");
        assert_eq!(escape_html("&<>\"'"), "&amp;&lt;&gt;&quot;&#39;");
        assert_eq!(
            escape_html("Café & <Bäckerei> \"🚀\" 'ok'"),
            "Café &amp; &lt;Bäckerei&gt; &quot;🚀&quot; &#39;ok&#39;"
        );
    }

    #[test]
    fn sanitize_url_accepts_http_https_and_rejects_unsafe_or_whitespace() {
        assert_eq!(
            sanitize_url("https://example.com/a.png"),
            Some("https://example.com/a.png")
        );
        assert_eq!(
            sanitize_url("http://example.com/path?x=1#y"),
            Some("http://example.com/path?x=1#y")
        );
        assert_eq!(
            sanitize_url("  HTTPS://EXAMPLE.COM/img.png  "),
            Some("HTTPS://EXAMPLE.COM/img.png")
        );
        assert_eq!(sanitize_url(""), None);
        assert_eq!(sanitize_url("   \t\n  "), None);
        assert_eq!(sanitize_url("https://example.com/has space.png"), None);
        assert_eq!(sanitize_url("https://example.com/a\nb.png"), None);
        assert_eq!(sanitize_url("https://example.com/a\tb.png"), None);
        assert_eq!(sanitize_url("https://example.com/a\0b.png"), None);
        assert_eq!(sanitize_url("javascript:alert(1)"), None);
        assert_eq!(sanitize_url("data:image/png;base64,abc"), None);
        assert_eq!(sanitize_url("ftp://example.com/file.png"), None);
        assert_eq!(sanitize_url("/relative/path.png"), None);
    }

    #[test]
    fn format_role_color_hex_handles_zero_padding_and_alpha_mask() {
        assert_eq!(format_role_color_hex(0), "#99aab5");
        assert_eq!(format_role_color_hex(0xff00_0000), "#99aab5");
        assert_eq!(format_role_color_hex(0x0000_0001), "#000001");
        assert_eq!(format_role_color_hex(0x0000_00ff), "#0000ff");
        assert_eq!(format_role_color_hex(0x00ab_cdef), "#abcdef");
        assert_eq!(format_role_color_hex(0xff12_3456), "#123456");
    }

    #[test]
    fn compute_initials_handles_multiword_single_unicode_and_empty() {
        assert_eq!(compute_initials("Alice Wonder"), "AW");
        assert_eq!(compute_initials("  bob   builder  "), "BB");
        assert_eq!(compute_initials("alice bob carol"), "AB");
        assert_eq!(compute_initials("[mod] alice"), "MA");
        assert_eq!(compute_initials("alice"), "AL");
        assert_eq!(compute_initials("x"), "X");
        assert_eq!(compute_initials("über mann"), "ÜM");
        assert_eq!(compute_initials("ßeta"), "SSE");
        assert_eq!(compute_initials("café"), "CA");
        assert_eq!(compute_initials(""), "?");
        assert_eq!(compute_initials("   "), "?");
        assert_eq!(compute_initials("..."), "?");
        assert_eq!(compute_initials("! !"), "?");
        assert_eq!(compute_initials("! a"), "A");
    }

    #[test]
    fn is_image_url_checks_extensions_ignoring_query_and_fragment() {
        assert!(is_image_url("https://cdn.example.com/a.png"));
        assert!(is_image_url("https://cdn.example.com/a.JPG"));
        assert!(is_image_url(
            "https://cdn.example.com/a.jpeg?size=1024&foo=bar"
        ));
        assert!(is_image_url("https://cdn.example.com/a.gif#preview"));
        assert!(is_image_url("https://cdn.example.com/a.WebP?v=2#top"));
        assert!(!is_image_url("https://cdn.example.com/doc.pdf"));
        assert!(!is_image_url("https://cdn.example.com/vector.svg"));
        assert!(!is_image_url("https://cdn.example.com/file.png.txt"));
        assert!(!is_image_url("https://cdn.example.com/doc.pdf?ext=.png"));
        assert!(!is_image_url("https://cdn.example.com/doc.pdf#.jpg"));
        assert!(!is_image_url("https://cdn.example.com/noext"));
    }

    #[test]
    fn attachment_filename_strips_query_fragment_and_falls_back() {
        assert_eq!(
            attachment_filename("https://cdn.example.com/1/2/report.pdf"),
            "report.pdf"
        );
        assert_eq!(
            attachment_filename("https://cdn.example.com/1/2/shot.png?ex=123&is=456"),
            "shot.png"
        );
        assert_eq!(
            attachment_filename("https://cdn.example.com/1/2/notes.txt#line10"),
            "notes.txt"
        );
        assert_eq!(
            attachment_filename("https://cdn.example.com/1/2/data.json?a=1#frag"),
            "data.json"
        );
        assert_eq!(
            attachment_filename("https://cdn.example.com/dir/"),
            "attachment"
        );
        assert_eq!(attachment_filename(""), "attachment");
        assert_eq!(attachment_filename("?only=query"), "attachment");
        assert_eq!(attachment_filename("#only-fragment"), "attachment");
        assert_eq!(
            attachment_filename("https://cdn.example.com/   "),
            "attachment"
        );
    }

    #[test]
    fn non_empty_returns_first_trimmed_value_or_empty() {
        assert_eq!(non_empty(&[]), "");
        assert_eq!(non_empty(&["", "   ", "\t\n"]), "");
        assert_eq!(non_empty(&["", "  first  ", "second"]), "first");
        assert_eq!(non_empty(&["alpha", "beta"]), "alpha");
    }

    #[test]
    fn form_pairs_uses_category_questions_and_falls_back_for_blank_or_missing() {
        let mut ticket = sample_ticket();
        ticket.form_answers = vec![
            "Billing".to_string(),
            "INV-42".to_string(),
            "Extra detail".to_string(),
        ];

        let mut cat = sample_category();
        cat.questions = vec!["  Topic  ".to_string(), "   ".to_string()];

        assert_eq!(
            form_pairs(&ticket, Some(&cat)),
            vec![
                ("Topic".to_string(), "Billing"),
                ("Question 2".to_string(), "INV-42"),
                ("Question 3".to_string(), "Extra detail"),
            ]
        );

        assert_eq!(
            form_pairs(&ticket, None),
            vec![
                ("Question 1".to_string(), "Billing"),
                ("Question 2".to_string(), "INV-42"),
                ("Question 3".to_string(), "Extra detail"),
            ]
        );

        ticket.form_answers.clear();
        assert_eq!(form_pairs(&ticket, Some(&cat)), vec![]);
    }
}
