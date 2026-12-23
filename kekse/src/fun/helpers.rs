use crate::bot::types::{InstallationContextType, Interaction, InteractionContextType};

/// Returns all supported Discord interaction contexts (Servers, Bot DMs, Group DMs).
pub fn all_contexts() -> Vec<InteractionContextType> {
    vec![
        InteractionContextType::Guild,
        InteractionContextType::BotDm,
        InteractionContextType::PrivateChannel,
    ]
}

/// Returns both Guild and User installation contexts so commands work everywhere.
pub fn all_installations() -> Vec<InstallationContextType> {
    vec![
        InstallationContextType::Guild,
        InstallationContextType::User,
    ]
}

/// Extracts `(user_id, display_name, avatar_url)` uniformly across Guilds, Bot DMs, and Group DMs.
pub fn invoker_info(interaction: &Interaction) -> (String, String, String) {
    let user = interaction
        .member
        .as_ref()
        .and_then(|m| m.user.as_ref())
        .or(interaction.user.as_ref());
    let id = user.map(|u| u.id.clone()).unwrap_or_default();
    let display_name = interaction
        .member
        .as_ref()
        .map(|m| m.nick.trim())
        .filter(|n| !n.is_empty())
        .map(ToString::to_string)
        .or_else(|| {
            user.map(|u| {
                if !u.global_name.trim().is_empty() {
                    u.global_name.trim().to_string()
                } else {
                    u.username.trim().to_string()
                }
            })
        })
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Someone".to_string());
    let avatar_url = user.map(|u| u.avatar_url.clone()).unwrap_or_default();
    (id, display_name, avatar_url)
}

/// Returns English ordinal formatting for positive counts (`1st`, `2nd`, `3rd`, `7th`, `11th`, `21st`).
pub fn ordinal(n: i64) -> String {
    let abs = n.unsigned_abs();
    let suffix = match (abs % 100, abs % 10) {
        (11..=13, _) => "th",
        (_, 1) => "st",
        (_, 2) => "nd",
        (_, 3) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

/// Renders a crisp block progress bar (`0..=100`).
pub fn progress_bar(percent: u8, width: usize) -> String {
    let clamped = percent.min(100) as usize;
    let filled = (clamped * width + 50) / 100;
    let empty = width.saturating_sub(filled);
    format!("{}{}", "█".repeat(filled), "░".repeat(empty))
}

use std::sync::{Arc, OnceLock};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

const MAX_CONCURRENT_RENDERS: usize = 4;
const RENDER_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(15);

fn render_semaphore() -> &'static Arc<Semaphore> {
    static SEM: OnceLock<Arc<Semaphore>> = OnceLock::new();
    SEM.get_or_init(|| Arc::new(Semaphore::new(MAX_CONCURRENT_RENDERS)))
}

pub fn try_acquire_render_permit() -> Option<OwnedSemaphorePermit> {
    Arc::clone(render_semaphore()).try_acquire_owned().ok()
}

pub async fn run_bounded_render<F, T>(f: F) -> Result<T, String>
where
    F: FnOnce() -> Result<T, String> + Send + 'static,
    T: Send + 'static,
{
    let Some(permit) = try_acquire_render_permit() else {
        return Err("Image renderer is busy right now. Please try again in a moment.".to_string());
    };
    match tokio::time::timeout(
        RENDER_TIMEOUT,
        tokio::task::spawn_blocking(move || {
            let _permit = permit;
            f()
        }),
    )
    .await
    {
        Ok(Ok(res)) => res,
        Ok(Err(err)) => Err(format!("Render task failed: {err}")),
        Err(_) => Err("Image rendering timed out. Please try again.".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bot::types::{Member, User};

    #[test]
    fn helpers_format_ordinals_bars_and_invoker_info() {
        assert_eq!(ordinal(1), "1st");
        assert_eq!(ordinal(2), "2nd");
        assert_eq!(ordinal(3), "3rd");
        assert_eq!(ordinal(4), "4th");
        assert_eq!(ordinal(11), "11th");
        assert_eq!(ordinal(12), "12th");
        assert_eq!(ordinal(13), "13th");
        assert_eq!(ordinal(21), "21st");
        assert_eq!(ordinal(102), "102nd");

        assert_eq!(progress_bar(0, 10), "░░░░░░░░░░");
        assert_eq!(progress_bar(50, 10), "█████░░░░░");
        assert_eq!(progress_bar(100, 10), "██████████");

        let dm_int = Interaction {
            user: Some(User {
                id: "u1".to_string(),
                username: "alice".to_string(),
                global_name: "Alice".to_string(),
                avatar_url: "https://cdn.discordapp.com/a.png".to_string(),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(
            invoker_info(&dm_int),
            (
                "u1".to_string(),
                "Alice".to_string(),
                "https://cdn.discordapp.com/a.png".to_string()
            )
        );

        let guild_int = Interaction {
            member: Some(Member {
                nick: "Cookie".to_string(),
                user: Some(User {
                    id: "u2".to_string(),
                    username: "bob".to_string(),
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert_eq!(invoker_info(&guild_int).1, "Cookie");
    }
}
