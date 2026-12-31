用浏览器或桌面应用远程操作 Windows 和 Linux 电脑。使用方法见[使用指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/start.md)，自建服务见[部署指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/deploy.md)。

## 0.1.4 的变化

- 不登录也能使用。每台电脑都有一个 9 位的设备号，知道设备号和密码就能连接。在共享的电脑上点「复制，发给对方」，对方打开链接或把整段内容粘贴到自己的 Raydesk 就能连接。
- 随机密码每 24 小时自动更换，也可以手动更换，或在「设置」中改为每次使用后更换。需要长期使用同一个密码时，在「设置」中打开「固定密码」。它默认不启用。
- 登录改为可选。登录后，自己的电脑仍然可以不用密码直接连接。桌面应用保持登录 30 天。
- 桌面应用和网页的界面重新设计。首页左边是这台电脑，右边连接别的电脑，下面是常用电脑和上次的画面。控制时只有一个悬浮按钮，性能信息是画面顶部的一条半透明长条。
- 可以在「设置」中打开「开机自动启动」。它默认关闭。

升级前请注意：

- 先备份服务器的数据库并升级服务器，再升级所有电脑。新版服务器会改写数据库，之后不能再用旧版服务器打开它。
- 能访问服务器的人都可以用设备号和密码尝试连接。公网服务器请设置 `RAYDESK_SERVER_KEY`。
- 以前的「连接密码」现在叫「固定密码」，升级后默认停用，需要时在「设置」中打开，没有窗口的电脑请重新运行 `raydesk password`。启用后，不在组织中的人知道设备号和这个密码也能连接，太好猜的请先更改。还没有升级的电脑仍然只接受组织成员。
- 以前的「连接码」现在叫「随机密码」，不再每次使用后更换。想保持原来的行为，请在「设置」中改为「每次使用后」。

其他变化见[使用指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/start.md#从-013-升级)。从更早的版本升级还要看它后面的几节和[部署指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/deploy.md#从-010-升级)。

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
