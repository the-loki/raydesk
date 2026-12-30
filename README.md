# Raydesk

用浏览器或 Rust + GPUI 桌面应用，远程操作组织里的 Windows 和 Linux 电脑。一个账号可以加入多个组织。被控机只需配对一次，离线时仍会保留在列表中，在线时实时区分空闲与占用状态。

[连接第一台电脑](docs/start.md) · [自托管服务](docs/deploy.md) · [连接权限和数据去向](docs/trust.md) · [性能实测](docs/performance.md) · [复现测试](docs/validation.md)

![GPUI 主控连接 Xfce，顶部性能指标条、188px 悬浮会话菜单与按需展开的「文件与收件箱」浮层显示之前由浏览器上传的操作说明](docs/images/xfce-handoff-native.webp)

[浏览器里的同一台机器](docs/images/xfce-handoff-browser.webp) · [桌面端共享设置](docs/images/sharing.webp)

上图来自[跨端测试](docs/validation.md#x11-桌面实测)。浏览器先发送文件并保存远端文档。断开后，用全新配置的 GPUI 主控端登录同一账号，选择已登记被控机，取回文件并继续编辑。截图时文档已保存，画面静止后会自动降低更新频率。

## 开始使用

1. **准备服务。** 自托管可用 [Docker Compose 部署指南](docs/deploy.md)。服务包包含 Raydesk、Caddy 和 coturn 镜像。已有服务时，使用管理员提供的 HTTPS 地址和注册码。
2. **登记被控机与成员。** 从浏览器或桌面主控端登录（统一采用中调暮色板岩蓝 Twilight Slate 外观与定制 Raydesk 标志）。主工作台采用窄导航栏（浏览器 `56px`、桌面端 `54px`）与 `16:10` 主视觉设备卡片。组织所有者选择「添加设备」签发一次性配对码，在被控机进入双栏「本机共享」工作台（或运行 `raydesk-host pair`）填入服务器、设备名和配对码完成登记；也可以签发一次性邀请码邀请其他账号加入组织。
3. **连接。** 在被控机开始共享，从主控端的「我的设备」选择空闲机器直接连接（或按 `Enter` 快捷连接），也可按 `Ctrl+K` 跨组织搜索直连。桌面端开始共享后会弹出暮色毛玻璃悬浮胶囊「Raydesk 共享」，默认在屏幕右下角弹出单一权威的「Raydesk 授权」卡片确认（含 60 秒倒计时条与 1 秒防误触冷却，超时自动拒绝；主窗口仅保留安静的状态横幅）。信任该组织的所有成员时，可在被控端按次开启无人值守，停止共享后自动关闭。
4. **操作。** 控制会话默认铺满整屏画面，不含固定顶栏或常驻侧边面板。画面上提供可在任意位置自由拖动的 `36×36` 悬浮 Raydesk 标志按钮，点击仅展开 `188px` 紧凑单列会话菜单（默认不弹出任何功能面板）：可按需开关顶部单行半透明性能指标条（默认关闭，支持 `Ctrl+Shift+M` 切换，展示直连/中继、编解码、解码耗时、网络延迟、分辨率、帧率与码率）、切换全屏或断开会话；仅在明确点击「组合键」「剪贴板」或「文件与收件箱」时，才在菜单侧边弹出对应的小巧独立浮层（发送 `Ctrl+Alt+Del`、`Win / Super`、`Alt+Tab`、`PrintScreen`，一键读写剪贴板，或浏览与下载远端收件箱文件）。将文件拖放到远程画面任意位置即可直接上传，并在角落显示自动收起的轻量传输微提示。在画面上直接操作键鼠，用 `Ctrl+V` 从本机粘贴，或在远端连续使用 `Ctrl+C`、`Ctrl+V` 在远端复制粘贴。桌面主控端也可按 `Ctrl+Alt+Esc` 或 `Ctrl+Shift+F12` 断开，浏览器端支持 `Ctrl+Alt+Esc` 断开。

共享需要已有的图形登录会话。请只连接有权操作的机器。组织内的所有成员都有权请求控制会话，获准后能操作桌面、读写剪贴板并访问远端收件箱。登录屏、Windows UAC 安全桌面和提权操作不在支持范围内。

## 平台

| 环境 | 主控端 | 被控机与验证范围 |
| --- | --- | --- |
| Linux X11 | GPUI（X11 共享内存呈现、悬浮窗口） | 屏幕共享、XTest 输入、剪贴板、在线改分辨率。用 Xvfb、Xfce 和 MATE 验证。 |
| Linux Wayland | 原生 GPUI（Wayland 子表面共享内存呈现、LayerShell 悬浮窗） | GNOME、Plasma 使用桌面门户与 PipeWire。Sway 使用 wlroots 协议。三种桌面均在容器里验证。 |
| Windows x86-64 | GPUI | 主显示器通过 DXGI 采集，可回退 GDI。仅在 Linux 容器交叉构建，尚未做 Windows 运行验证。 |
| 浏览器 | Chromium、Firefox（暮色板岩蓝工作台、16:10 设备卡片、零内联 CSP、可自由拖动悬浮标志与紧凑会话菜单、可开关性能指标条） | 仅作主控端。在 Linux 上验证实际视频、键鼠、剪贴板、文件和中继。Firefox 的测试配置使用 Linux 被控端提供的 VP8。 |

Wayland 能否记住授权取决于桌面门户；不支持 LayerShell 的合成器自动回退到普通悬浮窗。其他合成器需提供兼容的接口。浏览器剪贴板受权限和格式支持限制，文件从剪贴板取回时网页会启动下载。桌面主控端与网页统一采用中调暮色板岩蓝（Twilight Slate）主题，活动会话中的悬浮标志、紧凑菜单、按需功能浮层与性能指标条均采用半透明毛玻璃以贴合远端画面。参见[文件大小限制和桌面环境要求](docs/start.md#剪贴板和文件)。

## 架构与性能

- **服务端与工作区**使用 Rust（`shared`、`server`、`client`、`desktop` 四个 crate）、Axum 和 SQLite。服务端二进制内置零内联脚本/样式的网页主控端，无需单独部署前端。它统一管理账号、组织、邀请码、配对码、被控机在线/占用状态与短暂重连窗口，以及活动控制会话的实时授权复查。
- **连接**使用 WebRTC 的 ICE 协商直连，直连失败自动尝试已配置的 TURN 中继。视频、键鼠、文件使用不同的传输通道，支持有序拖拽定位与带坐标滚轮。原生主控端支持按需 XOR FEC 冗余、丢包重传和受限重排，文件传输受阻时可随加密 RTCP 反馈补发未确认的输入；浏览器端支持输入重试与停顿触发的关键帧刷新。
- **画面**优先使用 H.264。常规 Linux 版支持 NVIDIA NVENC、VA-API 和 x264；浏览器缺少 H.264 时，可用 libvpx 软件编码 VP8。Windows 和[无需 FFmpeg 的可选 Linux 版](docs/validation.md#openh264-构建)按需加载 NVIDIA 驱动，硬件编码初始化失败时改用 OpenH264。桌面主控端支持 NVDEC 硬件解码和软件回退，按窗口大小缩放，X11 和 Wayland 均可通过共享内存直出呈现（X11 为自由拖动的悬浮标志动态更新圆角镂空，Wayland 使用子表面定位徽标），并在打开会话菜单或性能指标条时自动让出与恢复。
- **画质选择**提供 30（5 Mbit/s）、60（15 Mbit/s）和 120 FPS（30 Mbit/s）三档上限。码率与分辨率随网络反馈自适应，静止画面自动降低刷新频率。实际帧率和延迟取决于桌面、编解码器、显示和网络，详见[验证范围](docs/validation.md)。

以下为 0.1.0 基线（界面改版和模块重构前）的 1080p、NVENC 直连实测。每行三轮共 360 次按键，在主控窗口读到远端对应的画面变化时停止计时。两端和虚拟桌面在同一台 Linux 机器的容器中共享四个逻辑 CPU。

| 版本 | 主控与虚拟显示 | 帧率上限 | 窗口动画 FPS | P50 毫秒 | P95 毫秒 |
| --- | --- | --- | ---: | ---: | ---: |
| 0.1.0 交付版 | GPUI · Xvfb | 默认 60 FPS | 60.05–60.06 | 5.31 | 11.86 |
| 0.1.0 交付版 | Chromium · Xvfb | 默认 60 FPS | 60.03–60.04 | 22.41 | 31.26 |
| 0.1.0 交付版 | Chromium · Xorg 120 Hz | 默认 60 FPS | 60.08–60.11 | 6.58 | 13.27 |
| 更新前 | GPUI · Xvfb | 默认 60 FPS | 60.06–60.09 | 5.41 | 11.95 |
| 更新前 | Chromium · Xvfb | 默认 60 FPS | 60.03–60.04 | 26.65 | 34.12 |
| 更新前 | GPUI · Xvfb | 120 FPS | 117.71–120.08 | 5.24 | 8.26 |
| 更新前 | Chromium · Xorg 120 Hz | 120 FPS | 118.29–120.02 | 16.59 | 20.71 |

测试未计入物理屏幕扫描和公网传输，显示刷新率和同机其他任务会影响结果。详见[测量方法、资源用量与不同负载下的表现](docs/performance.md)。

## 源码构建与测试

开发和测试使用 Linux 容器。需要 Docker，不需要在宿主机安装 Rust、浏览器或桌面测试环境。

```sh
./dev image
./dev tests/linux.sh
./dev cargo build --release --locked --workspace --bins --example codec_bench
./dev python deploy/package.py
./dev python tests/packages.py
```

默认套件包含 Rust 单元测试与契约测试、GPUI 与 Chromium 实际控制、强制中继、剪贴板、文件往返、组织管理和 Sway。另提供前端核心模块与界面回归测试（`tests/web_modules.py`、`tests/web_ux.py`、`tests/gpui_ux.py`、`tests/test_gpui_driver.py`）。其他桌面、Firefox、隔离网络、弱网、图像对比、独立安装及 Windows 交叉构建的命令见[测试说明](docs/validation.md)。打包产物位于 `dist/`。

单机试用可在兼容的 Linux 系统上运行 `raydesk-server`，打开 `http://127.0.0.1:9120`。默认只监听本机。部署到其他机器时使用可信的 HTTPS 服务。

[术语](GLOSSARY.md) · [授权决策](docs/adr/0001-session-boundary.md) · [媒体协商](docs/adr/0002-media.md) · [丢包修复](docs/adr/0003-repair.md)
