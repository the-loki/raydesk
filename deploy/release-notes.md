用浏览器或桌面应用远程操作 Windows 和 Linux 电脑。使用方法见[使用指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/start.md)，自建服务见[部署指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/deploy.md)。

## 0.1.5 的变化

- 控制 Linux 的 X11 桌面更流畅。使用 VA-API 硬件编码时，画面一直留在显卡上，不再逐帧读回内存。在一台 2560×1440 的虚拟机上，帧率从每秒 13 帧提高到 53 至 59 帧。显卡或 X 服务器不支持时自动退回原来的方式。
- 控制时只显示一个光标。画面中已经有对方电脑的光标，本机光标移到画面上会隐藏，移到悬浮按钮、菜单或画面外时恢复。桌面应用和网页都是如此。
- 更新了两个依赖，修复 RUSTSEC-2026-0752 和 RUSTSEC-2026-0751。同一用户会话中的程序可能使托盘图标停止响应。

流畅度的改进要升级被控的电脑才有效。光标的改进在桌面应用中要升级主控的电脑，在浏览器中要升级服务器。从 0.1.4 升级没有先后要求，新旧版本可以混用。从更早的版本升级，请先看[使用指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/start.md#从-013-升级)中的说明和它后面的几节，以及[部署指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/deploy.md#从-010-升级)。

## 下载

| 系统 | 桌面应用 | 服务端 |
| --- | --- | --- |
| Arch Linux | `raydesk-${version}-1-x86_64.pkg.tar.zst` | `raydesk-server-${version}-1-x86_64.pkg.tar.zst` |
| Debian 12 | `raydesk_${version}-1.deb12_amd64.deb` | `raydesk-server_${version}-1.deb12_amd64.deb` |
| Debian 13 | `raydesk_${version}-1.deb13_amd64.deb` | `raydesk-server_${version}-1.deb13_amd64.deb` |
| Windows x86-64 | `raydesk-${version}-windows-x86_64.zip` | 无 |

- Arch Linux 用 `sudo pacman -U ./文件名` 安装，需先将系统更新到最新。
- Debian 用 `sudo apt install ./文件名` 安装。`raydesk-${version}-debian12-amd64.tar.gz` 和 `debian13` 压缩包含相同的程序，可解压运行，依赖库需自行安装。
- Windows 解压后运行 `raydesk.exe`。

## 核对下载

将 `SHA256SUMS` 和下载的文件放在同一目录。

```sh
sha256sum --check --ignore-missing SHA256SUMS
gh attestation verify 文件名 --repo the-loki/raydesk
```

第一条命令核对文件内容，第二条命令用 [GitHub CLI](https://cli.github.com) 核对文件由本仓库的发布流程构建。Windows 可用 PowerShell 的 `Get-FileHash 文件名` 查看摘要。`raydesk-${version}.cdx.json` 按 CycloneDX 格式列出全部 Rust 依赖及摘要。

## 已知限制

- Windows 程序没有代码签名，首次运行时 SmartScreen 会提示来源未知。请先核对摘要。
- Windows 版在 Linux 上交叉构建，发布前只做过病毒扫描、启动和托盘检查，尚未在真实桌面上验证共享与控制。
- Arch Linux 软件包依赖构建时的 FFmpeg 主版本。系统升级 FFmpeg 主版本后需要新的 Raydesk 软件包。
- GNOME 需要安装 AppIndicator 扩展才显示托盘。没有托盘时，关闭窗口会退出程序。
- 本次发布不含服务端容器镜像。需要容器部署时请按部署指南从源码构建。
