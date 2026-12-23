pub mod chance;
pub mod confess;
pub mod fonts;
pub mod games;
pub mod gif;
pub mod helpers;
pub mod image_engine;
pub mod interactive;
pub mod media;
pub mod social;

use std::sync::Arc;

use crate::bot::Router;
use crate::store::FunRepo;

pub use chance::{register_chance, ChanceService};
pub use confess::{register_confess, ConfessService};
pub use games::{register_games, GamesService};
pub use gif::{GifProvider, HttpGifProvider};
pub use interactive::{register_interactive, InteractiveService};
pub use media::{register_media, HttpImageFetcher, ImageFetcher, MediaService};
pub use social::{register_social, SocialService};

/// Bundles all interactive, social, media, chance, and mini-game services.
#[derive(Clone)]
pub struct FunService {
    pub interactive: Arc<InteractiveService>,
    pub media: Arc<MediaService>,
    pub social: Arc<SocialService>,
    pub confess: Arc<ConfessService>,
    pub chance: Arc<ChanceService>,
    pub games: Arc<GamesService>,
}

/// Registers the full Fun, Interactive & Social suite using live HTTP providers.
pub fn register(
    router: &Router,
    fun_repo: Arc<FunRepo>,
    default_embed_color: u32,
) -> Arc<FunService> {
    let gif_provider: Arc<dyn GifProvider> = Arc::new(HttpGifProvider::new());
    let image_fetcher: Arc<dyn ImageFetcher> =
        Arc::new(HttpImageFetcher::new().expect("failed to build SSRF-safe HttpImageFetcher"));
    register_with_providers(
        router,
        fun_repo,
        gif_provider,
        image_fetcher,
        default_embed_color,
    )
}

/// Registers the full Fun, Interactive & Social suite with injected GIF and image providers.
pub fn register_with_providers(
    router: &Router,
    fun_repo: Arc<FunRepo>,
    gif_provider: Arc<dyn GifProvider>,
    image_fetcher: Arc<dyn ImageFetcher>,
    default_embed_color: u32,
) -> Arc<FunService> {
    let interactive = Arc::new(
        InteractiveService::new(fun_repo.clone(), gif_provider, default_embed_color)
            .with_image_fetcher(image_fetcher.clone()),
    );
    let media = Arc::new(MediaService::new(image_fetcher, default_embed_color));
    let social = Arc::new(SocialService::new(fun_repo.clone(), default_embed_color));
    let confess = Arc::new(ConfessService::new(fun_repo.clone(), default_embed_color));
    let chance = Arc::new(ChanceService::new(fun_repo.clone(), default_embed_color));
    let games = Arc::new(GamesService::new(fun_repo, default_embed_color));

    register_interactive(router, interactive.clone());
    register_media(router, media.clone());
    register_social(router, social.clone());
    register_confess(router, confess.clone());
    register_chance(router, chance.clone());
    register_games(router, games.clone());

    Arc::new(FunService {
        interactive,
        media,
        social,
        confess,
        chance,
        games,
    })
}
