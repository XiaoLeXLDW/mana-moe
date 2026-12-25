use anyhow::{Context, Result};
use clap::Parser;
use std::path::PathBuf;

#[derive(Parser)]
#[command(version, about = "Mana Moe Cloud Relay")]
struct Args {
    #[arg(long)]
    config: PathBuf,
}

#[tokio::main]
async fn main() -> Result<()> {
    let path = Args::parse().config.canonicalize()?;
    let config = mana_core::read_json(&path).context("Read relay config")?;
    let dir = path.parent().context("Missing config directory")?;
    let host = config["host"].as_str().unwrap_or("127.0.0.1");
    let port = match config.get("port") {
        None => 18745,
        Some(v) => v
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .or_else(|| v.as_str()?.parse().ok())
            .context("Invalid relay port")?,
    };
    let token = config["token"]
        .as_str()
        .context("Relay config missing token")?;
    let state = config["state_dir"]
        .as_str()
        .map_or_else(|| dir.join("runtime"), PathBuf::from);
    let account = config["fcm_service_account"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map_or_else(|| dir.join("firebase-sa.json"), PathBuf::from);
    let app = mana_moe_relay::router_with_config(&state, token, &account, Some(&path))?;
    let listener = tokio::net::TcpListener::bind((host, port)).await?;
    axum::serve(listener, app).await?;
    Ok(())
}
