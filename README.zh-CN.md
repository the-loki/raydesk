<p align="center">
  <img src="web/logo.svg" width="88" alt="">
</p>

<h1 align="center">Raydesk</h1>

<p align="center">
  用桌面应用或浏览器控制 Linux 和 Windows 电脑，<br>
  经过你自己的服务器。
</p>

<p align="center">
  <a href="README.md">English</a> · <b>简体中文</b>
</p>

<p align="center">
  <a href="https://github.com/the-loki/raydesk/releases/latest"><img alt="最新版本" src="https://img.shields.io/github/v/release/the-loki/raydesk?color=141416&label=release"></a>
  <a href="LICENSE"><img alt="MIT 许可证" src="https://img.shields.io/badge/license-MIT-141416"></a>
  <img alt="Linux 和 Windows" src="https://img.shields.io/badge/platform-Linux%20%7C%20Windows-141416">
</p>

<p align="center">
  <a href="https://github.com/the-loki/raydesk/releases/latest">下载</a> ·
  <a href="#开始使用">开始使用</a> ·
  <a href="#支持的系统">支持的系统</a> ·
  <a href="#安全">安全</a> ·
  <a href="#文档">文档</a>
</p>

![KDE Plasma 上的 Raydesk 正在控制另一台 Plasma 电脑，悬浮按钮旁展开了会话菜单，顶部一行显示延迟、帧率和码率](docs/images/session.zh-CN.webp)

## 特点

- **不需要账号。** 每台电脑都有一个设备号，知道设备号和密码就能连接。
- **自己的电脑一点就开。** 登录后添加一次，以后在哪里都能直接打开，不用输入密码。
- **对方不用安装。** 用 Chromium 或 Firefox 也能控制电脑，手机上也可以。
- **直连并且加密。** 网络允许时两端直接相连，否则由服务器里的中继转发，中继看不到内容。
- **流畅。** 用 NVENC 和 VA-API 硬件编码，没有时用软件编码，最高每秒 120 帧。
- **共用剪贴板。** 在一台电脑上复制文字、图片或文件，在另一台上粘贴。把文件拖到画面上就会发送。
- **服务器很小。** 一个程序包含网页、账号和中继，数据就是一个 SQLite 文件。
- **没有遥测。** Raydesk 只和你的服务器以及你连接的电脑通信。

![KDE Plasma 上的主窗口：左边是这台电脑的开关、设备号和密码，右边是其他电脑](docs/images/home.zh-CN.webp)

## 开始使用

### 1. 运行服务器

想先试一试，从[发布页面](https://github.com/the-loki/raydesk/releases/latest)安装 `raydesk-server`，然后启动：

```sh
raydesk-server
```

打开 <http://localhost:9120>。它只监听本机，数据保存在当前目录的 `raydesk.db`。

给可信局域网中的其他电脑使用时，指定地址并自己定一个密钥：

```sh
RAYDESK_LISTEN=192.0.2.10:9120 RAYDESK_SERVER_KEY=自己定一个长密钥 raydesk-server
```

放到公网上时，用 Docker Compose 运行，它会配置好 HTTPS。需要一个域名和一个公网 IPv4 地址，并放行 TCP 80、443、3478 和 UDP 443、3478：

```sh
git clone https://github.com/the-loki/raydesk.git && cd raydesk
deploy/build.sh
deploy/init.sh desk.example.com 203.0.113.5
cd deploy && docker compose up -d --no-build
```

服务器密钥在 `deploy/.env` 里，使用这台服务器的每个人都要填写一次。

### 2. 安装应用

| 系统 | 安装 |
| --- | --- |
| Arch Linux | `sudo pacman -U ./raydesk-*.pkg.tar.zst` |
| Debian 12 和 13 | `sudo apt install ./raydesk_*.deb` |
| Windows x86-64 | 解压 zip 后运行 `raydesk.exe`。程序没有签名，SmartScreen 会先询问。 |

每个版本都附有 `SHA256SUMS` 和构建证明，可以这样核对：`gh attestation verify 文件名 --repo the-loki/raydesk`。

### 3. 连接

1. 在要控制的电脑上启动 Raydesk，填写服务器地址，打开「共享这台电脑」。
2. 点「复制，发给对方」，把这段内容发出去。里面有设备号、密码和一个链接。
3. 对方在浏览器中打开链接，或把整段内容粘贴到自己的 Raydesk。

想不输密码就连接自己的电脑，在每台电脑上登录同一个账号，再点「添加电脑」。

没有打开窗口的电脑可以在终端中共享：

```sh
raydesk run --server https://desk.example.com
```

服务器设有密钥时，先把它写入 `~/.config/raydesk/settings.json`：`{"key": "服务器的密钥"}`。

![在 KDE Plasma 的浏览器中控制同一台电脑](docs/images/browser.zh-CN.webp)

## 支持的系统

| | 控制别的电脑 | 被控制 |
| --- | --- | --- |
| Linux，X11 | 支持 | 支持，在 Xfce 和 MATE 上测试过 |
| Linux，Wayland | 支持 | GNOME 和 KDE Plasma 使用桌面门户，Sway 使用 wlroots 协议 |
| Windows x86-64 | 试验性 | 试验性。发布前只做过构建、扫描和启动检查，还没有在真实桌面上用过 |
| Chromium、Firefox | 支持，电脑和手机都可以 | – |

不支持传输声音，也不能操作登录屏和 Windows 的提权窗口（UAC）。被控制的电脑需要有人登录到桌面。

## 安全

- 密码由被控制的电脑自己核对。服务器只转交，不保存。
- 随机密码每 24 小时更换，也可以改为每次使用后更换。固定密码默认关闭，由你自己设置。连续输错五次后，那台电脑一分钟内不接受任何密码。
- 桌面应用用 X25519 和 ChaCha20-Poly1305 对画面、输入和文件做端到端加密。浏览器使用 WebRTC。
- 服务器负责让两端互相认识，也提供网页，所以它的管理员必须是你信任的人。离开可信的网络时请使用 HTTPS。

请只连接你有权操作的电脑。连接的人能使用桌面、剪贴板和收件箱中的文件。细节见[连接权限和数据去向](docs/trust.md)，已经核对的内容和尚未解决的问题见[安全审查](docs/security-review.md)。

## 性能

在 1080p、每秒 60 帧、NVENC 编码时，从按键到控制端画面变化，桌面应用的中位数是 5.3 毫秒（95% 在 11.9 毫秒以内），Chromium 是 22.4 毫秒。两端在同一台机器上，所以真实的网络和显示器还要另加时间。这些数字来自 0.1.0，[测量方法](docs/performance.md)另有说明。

## 文档

- [使用指南](docs/start.md)：连接、密码、剪贴板和文件、画面设置、终端
- [运行服务器](docs/deploy.md)：Docker Compose、反向代理、环境变量、备份
- [连接权限和数据去向](docs/trust.md)和[安全审查](docs/security-review.md)
- [性能实测](docs/performance.md)和[复现测试](docs/validation.md)
- [术语](GLOSSARY.md)和设计决策：[授权](docs/adr/0001-session-boundary.md)、[媒体](docs/adr/0002-media.md)、[丢包](docs/adr/0003-repair.md)、[中继](docs/adr/0004-embedded-relay.md)

## 从源码构建

构建和测试都在容器中进行，只需要 Docker：

```sh
./dev image                # 包含全部工具的镜像
./dev cargo build --release --locked --workspace
./dev tests/linux.sh       # 全部测试
deploy/packages.sh 13      # 安装包：12 和 13 是 Debian，另有 arch、windows
```

| Crate | |
| --- | --- |
| `crates/client` | 采集、编码、传输、剪贴板和文件 |
| `crates/desktop` | `raydesk` 程序，界面使用 [GPUI](https://www.gpui.rs) |
| `crates/server` | `raydesk-server` 程序，包含 `web/` 中的网页 |
| `crates/shared` | 两者之间交换的数据 |

## 许可证

[MIT](LICENSE)。界面字体是 [Aileron](https://dotcolon.net/fonts/aileron/)，作者以 CC0 1.0 发布。安装包附有其他组件的许可证。
