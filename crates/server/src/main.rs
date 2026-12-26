use anyhow::{Result, ensure};
use raydesk_server::{Config, router};
use std::{env, net::SocketAddr, path::Path};

fn option(key: &str) -> Option<String> {
    env::var(key).ok().filter(|v| !v.is_empty())
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<()> {
    let address: SocketAddr = option("RAYDESK_LISTEN")
        .unwrap_or_else(|| "127.0.0.1:9120".into())
        .parse()?;
    let mut config = Config::local(Path::new(
        &option("RAYDESK_DB").unwrap_or_else(|| "raydesk.db".into()),
    ));
    config.origin = option("RAYDESK_ORIGIN");
    ensure!(
        address.ip().is_loopback() || config.origin.is_some(),
        "configure RAYDESK_ORIGIN and a TLS proxy for non-loopback access"
    );
    config.signup_key = option("RAYDESK_SIGNUP_KEY");
    config.turn_secret = option("RAYDESK_TURN_SECRET");
    config.relay_only = option("RAYDESK_RELAY_ONLY").as_deref() == Some("1");
    config.ice_urls = option("RAYDESK_ICE")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect();
    let app = router(config)?;
    let listener = tokio::net::TcpListener::bind(address).await?;
    println!("Raydesk listening on {}", listener.local_addr()?);
    axum::serve(listener, app).await?;
    Ok(())
}
