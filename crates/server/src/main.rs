use anyhow::{Result, ensure};
use raydesk_server::{Config, router};
use std::{env, net::SocketAddr, path::Path};

fn option(key: &str) -> Option<String> {
    env::var(key).ok().filter(|v| !v.is_empty())
}

#[tokio::main(worker_threads = 2)]
async fn main() -> Result<()> {
    ensure!(
        option("RAYDESK_SIGNUP_KEY").is_none(),
        "rename RAYDESK_SIGNUP_KEY to RAYDESK_SERVER_KEY, which signing in needs as well"
    );
    let address: SocketAddr = option("RAYDESK_LISTEN")
        .unwrap_or_else(|| "127.0.0.1:9120".into())
        .parse()?;
    let mut config = Config::local(Path::new(
        &option("RAYDESK_DB").unwrap_or_else(|| "raydesk.db".into()),
    ));
    config.origin = option("RAYDESK_ORIGIN");
    config.server_key = option("RAYDESK_SERVER_KEY");
    config.relay_listen = option("RAYDESK_RELAY_LISTEN")
        .map(|raw| raw.parse::<SocketAddr>())
        .transpose()?;
    config.public_ip = option("RAYDESK_PUBLIC_IP");
    ensure!(
        address.ip().is_loopback()
            || config.public_ip.is_some()
            || config.relay_listen.is_none_or(|v| !v.ip().is_unspecified()),
        "other computers need RAYDESK_PUBLIC_IP when RAYDESK_RELAY_LISTEN is unspecified"
    );
    config.relay_only = option("RAYDESK_RELAY_ONLY").as_deref() == Some("1");
    let app = router(config)?;
    let listener = tokio::net::TcpListener::bind(address).await?;
    println!("Raydesk listening on {}", listener.local_addr()?);
    axum::serve(listener, app).await?;
    Ok(())
}
