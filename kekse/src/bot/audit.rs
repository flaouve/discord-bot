use std::sync::Arc;

use async_trait::async_trait;

use super::client::DiscordClient;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModAuditEntry {
    pub guild_id: String,
    pub event_type: String,
    pub action: String,
    pub target_id: String,
    pub moderator_id: String,
    pub reason: String,
    pub details: String,
}

#[async_trait]
pub trait ModAuditLogger: Send + Sync {
    async fn log_moderation(&self, client: Arc<dyn DiscordClient>, entry: ModAuditEntry);
    fn mark_mod_action(&self, guild_id: &str, user_id: &str, action: &str);
    fn clear_mod_action(&self, guild_id: &str, user_id: &str, action: &str);

    async fn log_bot_action(&self, client: Arc<dyn DiscordClient>, entry: ModAuditEntry) {
        self.log_moderation(client, entry).await;
    }
}
