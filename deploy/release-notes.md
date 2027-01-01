用浏览器或桌面应用远程操作 Windows 和 Linux 电脑。使用方法见[使用指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/start.md)，自建服务见[部署指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/deploy.md)。

## 0.1.6 的变化

- **两台电脑共用剪贴板。** 在一边复制，就能在另一边直接粘贴，不用点菜单，也没有提示。文本、图片和在对方电脑上复制的、合计不超过 16 MiB 的文件都会自动过来。本机复制的文件在按 `Ctrl+V` 时发送。密码管理器标为机密的内容不会自动送出。
- **会话中可以调整画面。** 会话菜单的「画面设置」可以改变对方屏幕的分辨率、传输的分辨率、显示方式（适应窗口、拉伸或原始大小）、帧率和码率，立即生效，断开后对方屏幕自动恢复。
- **画面信息更完整。** 顶部的性能条增加了总延迟、编码和解码的耗时，以及正在使用的编解码器。打开它不再影响流畅度。
- **延迟更低。** 颜色转换和缩放改用向量指令，画面不能留在显卡上处理时，1080p 每帧约少用 4 毫秒。程序不再依赖 `libswscale`。
- 修复了剪贴板的多个问题：表格单元格被粘贴成图片，约 12 MB 的图片传送失败，文件在 Thunar、Nemo、Nautilus 和 Caja 中无法粘贴，网络较慢时连续按 `Ctrl+V` 会漏掉、紧接着的按键会抢在粘贴之前，断开后剪贴板被清空，一个没有响应的程序会让后面的粘贴等约 30 秒。

自动共用剪贴板意味着，连接期间你复制的文本和图片会送到对方电脑。刚连接时，本机剪贴板中的内容会代替对方的。详见[使用指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/start.md#剪贴板和文件)和[信任说明](https://github.com/the-loki/raydesk/blob/v${version}/docs/trust.md)。

两边都升级后才能自动共用剪贴板和调整画面，用浏览器控制时还要升级服务器。从 0.1.4 或 0.1.5 升级没有先后要求，新旧版本可以混用，和旧版本连接时剪贴板仍按 `Ctrl+V` 发送、从会话菜单取回。从更早的版本升级，请先看[使用指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/start.md#从-013-升级)中的说明和它后面的几节，以及[部署指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/deploy.md#从-010-升级)。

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
