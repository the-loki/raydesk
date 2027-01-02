用浏览器或桌面应用远程操作 Windows 和 Linux 电脑。使用方法见[使用指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/start.md)，自建服务见[部署指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/deploy.md)。

## 0.1.7 的变化

- **界面重新设计，桌面应用和网页一致。** 窗口更小。首页只有三部分：顶部的地址栏连接任何一台电脑，中间是各台电脑上次的画面，底部是这台电脑的共享开关。
- **一个地址栏连接所有电脑。** 输入设备号、名称的一部分，或直接粘贴对方发来的整段内容，再按回车。
- **会话菜单更快。** 点悬浮按钮展开一层菜单，对方屏幕、分辨率、帧率、码率和显示方式都在里面，后面写着现在的值。顶部的性能条改为半透明。
- **连接后自动最大化**，断开后恢复原来的大小。也可以在「设置」中改为一连上就全屏。
- **保持登录。** 桌面应用可以保存账号密码，登录过期后自动重新登录。网页登录默认保持 30 天。
- **上次的画面不再丢失。** 桌面应用重启后仍然显示各台电脑上次的画面。

账号密码以明文保存在仅当前用户可读的设置文件中，「保存密码」默认打开，从下一次登录起生效。不想保存时，请在登录前关闭它。上次的画面也保存在本机，退出登录或移除电脑时删除。详见[信任说明](https://github.com/the-loki/raydesk/blob/v${version}/docs/trust.md)。

从 0.1.4 或更新的版本升级没有先后要求，新旧版本可以混用。网页的新界面随服务器升级。原来各项功能的新位置见[使用指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/start.md#从-016-升级)。从更早的版本升级，请先看[使用指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/start.md#从-013-升级)中的说明和它后面的几节，以及[部署指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/deploy.md#从-010-升级)。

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
