mod app;

use anyhow::Result;
use assumption_zero::live;

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    if std::env::args().any(|a| a == "--version") {
        println!(
            "assumption-zero {} rustc {}",
            env!("CARGO_PKG_VERSION"),
            env!("RUSTC_VERSION")
        );
        return Ok(());
    }
    let log = match std::env::var("LOG_EVENTS")
        .unwrap_or_else(|_| "false".into())
        .to_lowercase()
        .as_str()
    {
        "true" => true,
        "false" => false,
        _ => anyhow::bail!("LOG_EVENTS must be true or false"),
    };
    match std::env::var("EXECUTION_MODE")
        .unwrap_or_else(|_| "Replay".into())
        .to_lowercase()
        .as_str()
    {
        "simulatedexchange" => assumption_zero::simulation::run().await,
        "replay" => app::replay::run(log).await,
        "seeddata" => live::capture(log).await,
        "normalexecution" => live::normal(log).await,
        _ => anyhow::bail!("EXECUTION_MODE must be Replay, SeedData, or NormalExecution"),
    }
}
