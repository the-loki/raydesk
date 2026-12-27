# Raydesk

用浏览器或 Rust + GPUI 桌面应用，远程操作组织里的 Windows 和 Linux 电脑。一个账号可以加入多个组织。设备只需配对一次，离线时仍会保留在列表中。

[连接第一台电脑](docs/start.md) · [自托管服务](docs/deploy.md) · [连接权限和数据去向](docs/trust.md) · [性能实测](docs/performance.md) · [复现测试](docs/validation.md)

![GPUI 主控连接 Xfce，文件面板中显示之前由浏览器上传的操作说明](docs/images/xfce-handoff-native.webp)

[浏览器里的同一台机器](docs/images/xfce-handoff-browser.webp) · [桌面端共享设置](docs/images/sharing.webp)

上图来自[跨端测试](docs/validation.md)。浏览器先发送文件并保存远端文档。断开后，用全新配置的 GPUI 主控登录同一账号，选择已登记设备，取回文件并继续编辑。截图时文档已保存，画面静止后会自动降低更新频率。

## 开始使用

1. **准备服务。** 自托管可用 [Docker Compose 部署指南](docs/deploy.md)。服务包包含 Raydesk、Caddy 和 coturn 镜像。已有服务时，使用管理员提供的 HTTPS 地址和注册码。
2. **登记机器。** 从浏览器或桌面主控登录。组织所有者选择「添加设备」。在被控电脑的 Raydesk 中打开「本机共享」，填入服务器、设备名和一次性配对码。
3. **连接。** 在被控电脑开始共享，从主控的「我的设备」连接。默认每次都要在被控端确认。信任该组织的所有成员时，可以在被控端主动开启无人值守。
4. **操作。** 在画面上操作键鼠。用 Ctrl+V 从本机粘贴，或在远端连续使用 Ctrl+C、Ctrl+V 在远端复制粘贴。工具栏支持取回剪贴板、发送文件、下载收件箱文件、切换全屏和断开。桌面主控也可以用 Ctrl+Shift+F12 断开。

共享需要已有的图形登录会话。请只连接有权操作的机器。组织内的所有成员都有权请求连接，获准后能操作桌面并读写剪贴板。登录屏、Windows UAC 安全桌面和提权操作不在支持范围内。

## 平台

| 环境 | 主控 | 被控与验证范围 |
| --- | --- | --- |
| Linux X11 | GPUI | 屏幕共享、XTest 输入、剪贴板、在线改分辨率。用 Xvfb、Xfce 和 MATE 验证。 |
| Linux Wayland | 原生 GPUI | GNOME、Plasma 使用桌面门户与 PipeWire。Sway 使用 wlroots 协议。三种桌面均在容器里验证。 |
| Windows x86-64 | GPUI | 主显示器通过 DXGI 采集，可回退 GDI。仅在 Linux 容器交叉构建，尚未做 Windows 运行验证。 |
| 浏览器 | Chromium、Firefox | 仅作主控。在 Linux 上验证实际视频、键鼠、剪贴板、文件和中继。Firefox 的测试配置使用 Linux 被控端提供的 VP8。 |

Wayland 能否记住授权取决于桌面门户。其他合成器需提供兼容的接口。浏览器剪贴板受权限和格式支持限制。文件从剪贴板取回时，网页会启动下载。参见[文件大小限制和桌面环境要求](docs/start.md#剪贴板和文件)。

## 架构与性能

- **服务端**使用 Rust、Axum 和 SQLite。服务端二进制内置网页，无需单独部署前端。它管理账号、组织、邀请、配对和会话授权。
- **连接**使用 WebRTC 的 ICE 协商直连，直连失败自动尝试已配置的 TURN 中继。视频、键鼠、文件使用不同的传输通道。原生主控支持按需冗余、丢包重传和受限重排。文件传输受阻时，桌面端可随加密媒体反馈补发未确认的输入。
- **画面**优先使用 H.264。常规 Linux 版支持 NVIDIA NVENC、VA-API 和 x264。浏览器缺少 H.264 时，可用 libvpx 软件编码 VP8。Windows 和[无需 FFmpeg 的可选 Linux 版](docs/validation.md#openh264-构建)按需加载 NVIDIA 驱动，硬件编码初始化失败时改用 OpenH264。桌面主控支持 NVDEC 硬件解码和软件回退，按窗口大小缩放。X11 和 Wayland 均可通过共享内存呈现。
- **画质选择**提供 30、60 和 120 FPS 三档上限。码率随反馈调整，静止画面减少刷新。实际帧率和延迟取决于桌面、编解码器、显示和网络，详见[验证范围](docs/validation.md)。

在同机 Linux 容器的 1080p60 默认档，使用 NVENC 直连时，从按键到窗口可见的 P50 / P95 为 GPUI 9.87 / 21.68 毫秒，Chromium 24.50 / 36.90 毫秒。两端和虚拟桌面合用四个 CPU 核。测试未计入物理屏幕和公网延迟，详见[每档帧率、画质、资源占用与负载影响](docs/performance.md)。

## 源码构建与测试

开发和测试使用 Linux 容器。需要 Docker，不需要在宿主机安装 Rust、浏览器或桌面测试环境。

```sh
./dev image
./dev tests/linux.sh
./dev cargo build --release --locked --workspace --bins --example codec_bench
./dev python deploy/package.py
./dev python tests/packages.py
```

默认套件包含 Rust 测试、GPUI 与 Chromium 实际控制、强制中继、剪贴板、文件往返、组织管理和 Sway。其他桌面、Firefox、隔离网络、弱网、图像对比、独立安装及 Windows 交叉构建的命令见[测试说明](docs/validation.md)。打包产物位于 `dist/`。

单机试用可在兼容的 Linux 系统上运行 `raydesk-server`，打开 `http://127.0.0.1:9120`。默认只监听本机。部署到其他机器时使用可信的 HTTPS 服务。

[术语](GLOSSARY.md) · [授权决策](docs/adr/0001-session-boundary.md) · [媒体协商](docs/adr/0002-media.md) · [丢包修复](docs/adr/0003-repair.md)
