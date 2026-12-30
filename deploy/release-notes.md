用浏览器或桌面应用远程操作 Windows 和 Linux 电脑。使用方法见[使用指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/start.md)，自建服务见[部署指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/deploy.md)。

## 0.1.3 的变化

- 共享只剩一个开关，打开后会记住，随程序恢复。授权弹窗和无人值守都已移除。
- 登记电脑的账号可以直接连接，被控机上不需要任何操作。
- 组织中的其他账号连接时，要输入被控机的连接码或连接密码。连接码是「本机共享」页上的 8 位数字，每次使用后自动更换。连接密码由被控机的使用者设置，可以反复使用，默认没有。使用方法见[使用指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/start.md#让其他账号连接)。

升级前请注意：

- 先升级服务器，再升级所有电脑。新旧版本混用时，其他账号可能无法连接。
- 只升级服务器不会改变旧版电脑的行为。开着无人值守的旧版电脑仍然接受组织的所有成员，请先关闭它的共享，升级后再打开。
- 以前逐次确认的电脑，升级后不再询问，只要共享开关是打开的，登记它的账号就能直接连接。请为这个账号使用独立的强密码。
- 以前登记的电脑，在只有一名成员的组织中归该成员所有，即使当初是别人用配对码登记的。如果不应由该成员直接连接，请重新登记。组织有多名成员时，所有账号都要输入连接码或连接密码。要让自己的账号直接连接，请解除配对后重新登记。

从 0.1.0 升级还要看[使用指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/start.md#从-010-升级)和[部署指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/deploy.md#从-010-升级)。服务器要先把 `RAYDESK_SIGNUP_KEY` 改名为 `RAYDESK_SERVER_KEY`。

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
