use super::*;
use std::process::Stdio;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};

const MISSING: &str = "当前桌面需要安装 wl-clipboard 才能交换剪贴板";

pub async fn copy(mime: &str, data: &[u8]) -> Result<()> {
    let mut child = Command::new("wl-copy")
        .args(["--type", mime])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .context(MISSING)?;
    child
        .stdin
        .take()
        .context("无法写入剪贴板")?
        .write_all(data)
        .await?;
    ensure!(child.wait().await?.success(), "无法写入 Wayland 剪贴板");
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
        .context(MISSING)?;
    let mut data = Vec::new();
    child
        .stdout
        .take()
        .context("无法读取剪贴板")?
        .take(limit + 1)
        .read_to_end(&mut data)
        .await?;
    ensure!(data.len() as u64 <= limit, "剪贴板内容超出大小限制");
    ensure!(child.wait().await?.success(), "无法读取 Wayland 剪贴板");
    Ok(data)
}
