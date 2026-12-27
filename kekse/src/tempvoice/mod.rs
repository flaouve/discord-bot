use std::sync::Arc;

use crate::bot::queue::ActiveOperationGuard;
use crate::bot::Router;
use crate::store::{GuildRepo, TempVoiceRepo};

pub mod panel;
pub mod service;

pub use panel::tempvoice_command_def;
pub use service::{
    render_channel_name, sanitize_channel_name, validate_bitrate_kbps, validate_user_limit,
    RoomError, TempVoiceService, DEFAULT_CREATE_COOLDOWN,
};

pub const TEMPVOICE_UI_PREFIX: &str = "tv_ui:";
pub const TEMPVOICE_MODAL_PREFIX: &str = "tv_modal:";

pub fn register(
    router: &Router,
    repo: Arc<TempVoiceRepo>,
    guilds: Arc<GuildRepo>,
    suppression: Option<Arc<ActiveOperationGuard>>,
    default_embed_color: u32,
) -> Arc<TempVoiceService> {
    let svc = Arc::new(TempVoiceService::new(
        repo,
        guilds,
        suppression,
        default_embed_color,
    ));

    let cmd_svc = Arc::clone(&svc);
    router.register_command(tempvoice_command_def(), 0, move |client, interaction| {
        let svc = Arc::clone(&cmd_svc);
        Box::pin(async move { svc.handle_command(client, interaction).await })
    });

    let ui_svc = Arc::clone(&svc);
    router.register_component(TEMPVOICE_UI_PREFIX, move |client, interaction| {
        let svc = Arc::clone(&ui_svc);
        Box::pin(async move { svc.handle_component(client, interaction).await })
    });

    let modal_svc = Arc::clone(&svc);
    router.register_modal(TEMPVOICE_MODAL_PREFIX, move |client, interaction| {
        let svc = Arc::clone(&modal_svc);
        Box::pin(async move { svc.handle_modal(client, interaction).await })
    });

    let voice_svc = Arc::clone(&svc);
    router.register_voice_state_update(move |client, ev| {
        let svc = Arc::clone(&voice_svc);
        Box::pin(async move { svc.on_voice_state_update(client, ev).await })
    });

    let del_svc = Arc::clone(&svc);
    router.register_channel_delete(move |client, ev| {
        let svc = Arc::clone(&del_svc);
        Box::pin(async move { svc.on_channel_delete(client, ev).await })
    });

    svc
}
