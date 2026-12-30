use super::*;
use std::process::Stdio;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};

const MISSING: &str = "error.clipboard.tool_missing";

pub async fn copy(mime: &str, data: &[u8]) -> Result<()> {
    let mut child = Command::new("wl-copy")
        .args(["--type", mime])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| t!(MISSING))?;
    child
        .stdin
        .take()
        .context(t!("error.clipboard.write"))?
        .write_all(data)
        .await?;
    ensure!(
        child.wait().await?.success(),
        t!("error.clipboard.write_wayland")
    );
    Ok(())
}

pub async fn paste(args: &[&str], limit: u64) -> Result<Vec<u8>> {
    let mut child = Command::new("wl-paste")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .with_context(|| t!(MISSING))?;
    let mut data = Vec::new();
    child
        .stdout
        .take()
        .context(t!("error.clipboard.read"))?
        .take(limit + 1)
        .read_to_end(&mut data)
        .await?;
    ensure!(data.len() as u64 <= limit, t!("error.clipboard.too_large"));
    ensure!(
        child.wait().await?.success(),
        t!("error.clipboard.read_wayland")
    );
    Ok(data)
}
