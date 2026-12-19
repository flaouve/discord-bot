use tracing::error;
use tracing::level_filters::LevelFilter;

fn init_logger(filter: LevelFilter) {
    let _ = tracing_subscriber::fmt()
        .json()
        .with_max_level(filter)
        .with_writer(std::io::stdout)
        .try_init();
}

#[tokio::main]
async fn main() {
    let cfg = match kekse_bot::config::load_async().await {
        Ok(cfg) => cfg,
        Err(err) => {
            init_logger(LevelFilter::INFO);
            error!(error = %err, "failed to load configuration");
            std::process::exit(1);
        }
    };

    init_logger(cfg.log_level.to_level_filter());

    if let Err(err) = kekse_bot::run(cfg).await {
        error!(error = %err, "bot exited with error");
        std::process::exit(1);
    }
}
