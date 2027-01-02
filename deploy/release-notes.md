用浏览器或桌面应用远程操作 Windows 和 Linux 电脑。使用方法见[使用指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/start.md)，自建服务见[部署指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/deploy.md)。

## 0.1.9 的变化

这一版没有新功能，界面和用法都和 0.1.8 一样，主要是整理内部结构和修复问题。

- **在 GNOME 和 Plasma 上，会话中选的帧率会生效。** 以前被控端设为 30 帧时，主控端选 60 或 120 帧，画面仍然只有 30 帧。
- **更容易直连。** 先经中继接通后，两端继续寻找直连路径的时间从 10 秒延长到 30 秒，找到后自动切换。两端都升级后才完全生效。
- **共享更稳。** 退出组织时关闭窗口，本机不再停止共享。保存设置失败或一次会话中断，不再显示成服务器断开。
- **迟到的回答不再出错地方。** 关闭对话框或窗口后才到的回答，不会再写进下一个对话框。桌面应用和网页都已修复。
- **X11 上粘贴不再偶尔卡住。** 一个程序正在粘贴、另一个程序恰好复制时，粘贴的程序可能一直等待。
- **KDE 和 GNOME 能认出窗口。** 任务栏和标题栏现在显示 Raydesk 的图标，不再是通用图标。

没有新的权限、外部连接和依赖，保存在本机的内容也没有变化。详见[安全审查](https://github.com/the-loki/raydesk/blob/v${version}/docs/security-review.md#019-的变化)。

从 0.1.4 或更新的版本升级没有先后要求，新旧版本可以混用。网页随服务器升级。从 0.1.7 升级时，各项功能的新位置见[使用指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/start.md#从-017-升级)。从更早的版本升级，请先看[使用指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/start.md#从-013-升级)中的说明和它后面的几节，以及[部署指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/deploy.md#从-010-升级)。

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
