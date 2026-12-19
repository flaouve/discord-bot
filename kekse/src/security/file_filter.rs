use std::collections::HashSet;
use std::sync::Arc;

use chrono::Duration;
use tracing::warn;

use crate::bot::{
    truncate_runes, AttachmentInfo, DiscordClient, EscalationTrigger, ModAuditEntry,
    ModAuditLogger, QuarantineEnforcer,
};
use crate::config::SecurityConfig;
use crate::store::{BypassScope, RuleRepo, SecurityRepo, SecuritySettings, WarningRepo};

use super::enforce_filter_action;

pub const DANGEROUS_EXTENSIONS: &[&str] = &[
    "exe", "scr", "bat", "cmd", "vbs", "vbe", "js", "jse", "ps1", "msi", "hta", "cpl", "pif",
    "com", "jar", "apk", "iso", "dll", "lnk", "reg", "psm1", "psd1", "wsf", "wsh", "sh", "dmg",
    "elf",
];

pub fn normalize_extension(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Extension cannot be empty.".to_string());
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err(format!("Extension `{trimmed}` cannot contain whitespace."));
    }
    if trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains("..") {
        return Err(format!(
            "Extension `{trimmed}` contains invalid path characters."
        ));
    }

    let without_dot = trimmed.strip_prefix('.').unwrap_or(trimmed);
    if without_dot.is_empty() || without_dot.contains('.') {
        return Err(format!(
            "Extension `{trimmed}` must be a single valid extension (e.g. `.png`)."
        ));
    }
    if !without_dot
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(format!(
            "Extension `{trimmed}` contains unsupported characters."
        ));
    }

    Ok(format!(".{}", without_dot.to_ascii_lowercase()))
}

pub fn parse_extension_list(raw: &str) -> Result<Vec<String>, String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for part in raw.split([',', ';', '\n', '\r']) {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        let norm = normalize_extension(trimmed)?;
        if seen.insert(norm.clone()) {
            out.push(norm);
        }
    }
    if out.is_empty() {
        return Err(
            "At least one valid file extension is required (e.g. `.png, .jpg`).".to_string(),
        );
    }
    Ok(out)
}

pub fn effective_allowed_extensions(settings: &SecuritySettings) -> Vec<String> {
    settings
        .allowed_extensions
        .iter()
        .filter_map(|ext| normalize_extension(ext).ok())
        .collect()
}

fn is_disallowed_filename_char(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{200B}'
                | '\u{200C}'
                | '\u{200D}'
                | '\u{200E}'
                | '\u{200F}'
                | '\u{FEFF}'
                | '\u{2060}'
                | '\u{00AD}'
                | '\u{180E}'
                | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}'
        )
}

pub fn normalize_dangerous_extensions(raw: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for item in raw {
        let cleaned = item.trim().trim_start_matches('.').to_ascii_lowercase();
        if cleaned.is_empty()
            || !cleaned
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
        {
            continue;
        }
        if !out.contains(&cleaned) {
            out.push(cleaned);
        }
    }
    out
}

pub fn check_filename(filename: &str, allowed_extensions: &[String]) -> Result<(), String> {
    check_filename_with_extra_dangerous(filename, allowed_extensions, &[])
}

pub fn check_filename_with_extra_dangerous(
    filename: &str,
    allowed_extensions: &[String],
    extra_dangerous: &[String],
) -> Result<(), String> {
    if filename.chars().any(is_disallowed_filename_char) {
        return Err("Filename contains disallowed control or invisible characters.".to_string());
    }

    let clean = filename.trim();
    if clean.is_empty() {
        return Err("Attachment is missing a filename.".to_string());
    }

    let basename = clean
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(clean)
        .split(['?', '#'])
        .next()
        .unwrap_or(clean)
        .trim();

    if basename.is_empty() {
        return Err("Attachment is missing a filename.".to_string());
    }

    let lower = basename.to_ascii_lowercase();
    let segments: Vec<&str> = lower.split('.').collect();
    if segments.len() < 2 {
        return Err(format!("File `{basename}` has no extension."));
    }

    let last = segments.last().copied().unwrap_or("");
    if last.is_empty() {
        return Err(format!("File `{basename}` has an empty extension."));
    }
    if segments.len() == 2 && segments[0].is_empty() {
        return Err(format!("File `{basename}` has no base filename."));
    }

    // Check any intermediate segments for dangerous double-extension traps (e.g. payload.exe.png).
    if segments.len() > 2 {
        for &seg in &segments[1..segments.len() - 1] {
            if DANGEROUS_EXTENSIONS.contains(&seg) || extra_dangerous.iter().any(|ext| ext == seg) {
                return Err(format!(
                    "Dangerous double extension `.{seg}` detected in `{basename}`."
                ));
            }
        }
    }

    if extra_dangerous.iter().any(|ext| ext == last) {
        return Err(format!(
            "Dangerous file extension `.{last}` detected in `{basename}`."
        ));
    }

    let final_ext = format!(".{last}");
    if !allowed_extensions
        .iter()
        .any(|allowed| allowed.eq_ignore_ascii_case(&final_ext))
    {
        return Err(format!(
            "File extension `{final_ext}` on `{basename}` is not in the allowlist."
        ));
    }

    Ok(())
}

pub fn check_attachments(
    attachments: &[AttachmentInfo],
    allowed_extensions: &[String],
) -> Result<(), String> {
    check_attachments_with_extra_dangerous(attachments, allowed_extensions, &[])
}

pub fn check_attachments_with_extra_dangerous(
    attachments: &[AttachmentInfo],
    allowed_extensions: &[String],
    extra_dangerous: &[String],
) -> Result<(), String> {
    for att in attachments {
        let candidate = if !att.filename.trim().is_empty() {
            att.filename.as_str()
        } else {
            att.url.as_str()
        };
        check_filename_with_extra_dangerous(candidate, allowed_extensions, extra_dangerous)?;
    }
    Ok(())
}

#[derive(Clone)]
pub struct FileFilterService {
    security: Arc<SecurityRepo>,
    rules: Arc<RuleRepo>,
    warnings: Option<Arc<WarningRepo>>,
    quarantine: Option<Arc<dyn QuarantineEnforcer>>,
    escalation: Option<Arc<dyn EscalationTrigger>>,
    audit: Option<Arc<dyn ModAuditLogger>>,
    extra_dangerous_extensions: Vec<String>,
    filter_timeout_duration: Duration,
}

impl FileFilterService {
    pub fn new(
        security: Arc<SecurityRepo>,
        rules: Arc<RuleRepo>,
        warnings: Option<Arc<WarningRepo>>,
        quarantine: Option<Arc<dyn QuarantineEnforcer>>,
        escalation: Option<Arc<dyn EscalationTrigger>>,
        audit: Option<Arc<dyn ModAuditLogger>>,
    ) -> Self {
        Self {
            security,
            rules,
            warnings,
            quarantine,
            escalation,
            audit,
            extra_dangerous_extensions: Vec::new(),
            filter_timeout_duration: Duration::minutes(10),
        }
    }

    pub fn with_security_config(mut self, cfg: &SecurityConfig) -> Self {
        self.extra_dangerous_extensions =
            normalize_dangerous_extensions(&cfg.extra_dangerous_extensions);
        self.filter_timeout_duration = Duration::from_std(cfg.filter_timeout_duration)
            .unwrap_or_else(|_| Duration::minutes(10))
            .max(Duration::seconds(1));
        self
    }

    /// Returns `true` if the message violated the file filter and was deleted.
    #[allow(clippy::too_many_arguments)]
    pub async fn inspect_message(
        &self,
        client: Arc<dyn DiscordClient>,
        guild_id: &str,
        channel_id: &str,
        message_id: &str,
        author_id: &str,
        webhook_id: Option<&str>,
        member_roles: &[String],
        attachments: &[AttachmentInfo],
    ) -> bool {
        if guild_id.is_empty()
            || channel_id.is_empty()
            || message_id.is_empty()
            || attachments.is_empty()
            || webhook_id.is_some()
        {
            return false;
        }

        let bot_id = client.bot_user_id();
        if author_id.is_empty() || (!bot_id.is_empty() && author_id == bot_id) {
            return false;
        }

        let settings = match self.security.get_settings(guild_id).await {
            Ok(s) => s,
            Err(err) => {
                warn!(guild_id, error = %err, "failed to load security settings for file filter");
                return false;
            }
        };

        if !settings.file_filter_enabled {
            return false;
        }

        if self
            .security
            .is_bypassed(
                guild_id,
                channel_id,
                author_id,
                member_roles,
                BypassScope::FileFilter.as_str(),
            )
            .await
            .unwrap_or(false)
        {
            return false;
        }

        let allowed = effective_allowed_extensions(&settings);
        let Err(violation_reason) = check_attachments_with_extra_dangerous(
            attachments,
            &allowed,
            &self.extra_dangerous_extensions,
        ) else {
            return false;
        };

        if let Err(err) = client.message_delete(channel_id, message_id).await {
            warn!(
                guild_id,
                channel_id,
                message_id,
                error = %err,
                "failed to delete disallowed attachment message"
            );
        }

        let action_summary = enforce_filter_action(
            client.clone(),
            &settings,
            &settings.file_action,
            guild_id,
            author_id,
            &violation_reason,
            self.filter_timeout_duration,
            &self.rules,
            self.warnings.as_ref(),
            self.quarantine.as_ref(),
            self.escalation.as_ref(),
            self.audit.as_ref(),
        )
        .await;

        if let Some(audit) = &self.audit {
            audit
                .log_bot_action(
                    client,
                    ModAuditEntry {
                        guild_id: guild_id.to_string(),
                        event_type: "bot_file_filter".to_string(),
                        action: format!("File Filter ({})", settings.file_action),
                        target_id: author_id.to_string(),
                        moderator_id: if bot_id.is_empty() {
                            "system".to_string()
                        } else {
                            bot_id
                        },
                        reason: truncate_runes(&violation_reason, 512),
                        details: truncate_runes(
                            &format!("Channel: <#{channel_id}> | {action_summary}"),
                            1024,
                        ),
                    },
                )
                .await;
        }

        true
    }
}
