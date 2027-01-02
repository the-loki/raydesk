用浏览器或桌面应用远程操作 Windows 和 Linux 电脑。使用方法见[使用指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/start.md)，自建服务见[部署指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/deploy.md)。

## 0.1.8 的变化

- **全新的浅色界面，桌面应用和网页一致。** 左边固定是这台电脑的开关、设备号和密码，右边是各台电脑的列表，点一下就连接，不再用大图占满窗口。不再提供深色界面。
- **服务器密钥更容易找到。** 左下方的「服务器」一直显示连接状态，点开就能查看和更换地址与密钥。网页上也有这一项。
- **性能监控重新设计。** 顶部一行小字，分开写出编码器、解码器和视频格式，延迟用绿色、琥珀色和红色表示快慢。底色为半透明的深灰，鼠标移开后变淡。
- **更小的圆角。** 窗口和里面的元素都使用同样的小圆角。在 Linux 上，主窗口改为自己绘制标题栏，GNOME 的 Wayland 会话因此也有了最小化和关闭按钮。控制别的电脑时和以前一样由桌面决定，在 GNOME 的 Wayland 会话中没有标题栏，可以从会话菜单断开。

没有新的权限、外部连接和依赖，保存在本机的内容也没有变化。详见[安全审查](https://github.com/the-loki/raydesk/blob/v${version}/docs/security-review.md#018-的变化)。

从 0.1.4 或更新的版本升级没有先后要求，新旧版本可以混用。网页的新界面随服务器升级。原来各项功能的新位置见[使用指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/start.md#从-017-升级)。从更早的版本升级，请先看[使用指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/start.md#从-013-升级)中的说明和它后面的几节，以及[部署指南](https://github.com/the-loki/raydesk/blob/v${version}/docs/deploy.md#从-010-升级)。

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
