# Raydesk 使用指南

只在有权操作的机器上使用。被控电脑需要已有的图形登录会话。整个组织中的成员都可以请求连接，连接后能查看屏幕、操作键鼠、读取及写入剪贴板、传输文件。请核对服务器、组织和连接者身份。

## 安装

从[发布页面](https://github.com/the-loki/raydesk/releases)下载。`raydesk` 是桌面应用，可主控，也可共享本机。`raydesk-host` 是命令行被控端，`raydesk-server` 是服务端。

- **Arch Linux** 先更新系统，再运行 `sudo pacman -U ./raydesk-版本-1-x86_64.pkg.tar.zst`。界面使用中文，系统没有中文字体时请安装 `noto-fonts-cjk`。
- **Debian 12 或 13** 运行 `sudo apt install ./文件名.deb`，文件名中的 `deb12` 或 `deb13` 要与系统一致。
- **Windows x86-64** 解压后运行 `raydesk.exe`。程序没有代码签名，SmartScreen 会提示来源未知。

安装前可用发布页面中的 `SHA256SUMS` 核对文件。只想用浏览器主控时无需安装。

## 连接第一台电脑

1. 在主控电脑打开管理员提供的 Raydesk HTTPS 地址，或启动桌面应用 `raydesk` 并填写同一个地址。注册或登录。新账号会得到一个自己的组织。注册密钥由服务管理员提供。
2. 组织所有者选择「添加设备」，将一次性配对码交给被控电脑前的使用者。配对码只使用一次，10 分钟内有效。
3. 在被控电脑启动 `raydesk`，选择「本机共享」，填写服务器、名称和配对码。登记后，选择画面帧率上限并开始共享。默认逐次确认。系统提示录屏或远程控制时，核实请求并选择要共享的屏幕。
4. 回到主控电脑，在「我的设备」中选择在线机器并连接。在被控电脑按「允许本次连接」。同一时间一台机器只接受一个主控。服务器保留设备登记，关闭被控程序后设备会显示为离线。
5. 用工具栏断开，桌面主控也可以按 Ctrl+Alt+Esc 或 Ctrl+Shift+F12。断开会同时退出全屏。部分系统会拦截快捷键。被控端可以按 Esc 停止共享，或直接关闭应用。

「组织管理」可用来创建组织、邀请成员或输入邀请码加入组织。移除成员会结束其连接。「忘记设备」会移除整个组织中的登记。被控端也可在停止共享后选择「解除配对」。

在账号旁边选择「修改密码」，输入当前密码和两次新密码。新密码至少 12 个字符，最多 256 字节。保存后所有主控都需要用新密码登录，该账号发起的控制连接会断开。组织、设备登记和本机共享设置会保留。若要停止被控端提供共享，请在被控电脑上停止共享或解除配对。

## 剪贴板和文件

- 在远程画面按 Ctrl+V，把本机内容传到远端后粘贴。传输期间切换焦点、点击或操作其他键会取消待执行的粘贴。工具栏提供单独发送和取回的操作。浏览器需要安全上下文和剪贴板权限。
- 在远端按 Ctrl+C 或 Ctrl+X 后，保持在远程画面中按 Ctrl+V 会直接粘贴远端内容，本机剪贴板保持原样。切回本机窗口再返回后，Ctrl+V 恢复从本机粘贴。若要把远端内容带回本机，请在工具栏取回剪贴板。
- 文本上限 1 MiB，图片采用 PNG，上限 16 MiB。文件剪贴板一次至多 32 个普通文件。浏览器取回远端文件时会启动下载。
- 在浏览器里粘贴本机文件后，请核对提示中的文件数量。部分浏览器只会交给网页第一个文件。传多个文件时可在「文件」面板中一次选中全部文件。
- 在「文件」面板选择文件或直接拖入。桌面端默认目录为系统下载目录中的 Raydesk，找不到下载目录时使用主目录中的 Raydesk。主动下载的远端文件限于收件箱。重名文件会另存。
- 单个普通文件最大 8 GiB。浏览器中大于 64 MiB 的下载需要浏览器提供直接写入所选文件的接口，文件剪贴板取回超过此大小时请改用桌面端。断开会中止传输，已成功接收的文件会保留。

## 选择画质

共享前可选 30 FPS 和 5 Mbit/s、60 FPS 和 15 Mbit/s、120 FPS 和 30 Mbit/s 三组上限。实际码率随反馈变化。高刷优先使用硬件编码和有余量的网络，静止桌面会降低更新频率。原生桌面应用使用低延迟加密直连/中继协议，浏览器使用 WebRTC 回退；服务端开启内置单端口中继（`:3478` UDP/TCP）后，直连失败时两端均会自动切换中继并在 UDP 受限时回退 TCP。信令服务中断会关闭当前控制会话。

## 命令行被控端

Linux 解压包中的程序在 `bin/` 目录，Windows 在解压目录。下文使用已安装的 Linux 命令名。解压运行时，Linux 使用 `./bin/raydesk-host`，Windows PowerShell 使用 `.\raydesk-host.exe`。配对码在提示后输入。请勿把包含设备凭据的配置文件发送给他人。

```sh
raydesk-host pair --server https://desk.example.org --name Studio
raydesk-host run
```

默认模式在终端提示时输入 `yes` 允许本次连接。已配对的机器只需运行第二行。也可选择 `raydesk-host run --fps 60 --mbps 15 --inbox /path/to/inbox`。使用 `--cpu` 强制软件编码。

**无人值守仅适用于信任全部组织成员的机器。** 桌面应用中的开关只对本次共享有效。命令行使用 `raydesk-host run --unattended`，按 Ctrl+C 停止。再次上线需重新启动程序。Wayland 桌面仍可能要求本地授权，能否记住取决于桌面门户。Windows 只面向当前用户的交互桌面，不支持登录屏、UAC 安全桌面或提权。Windows 版本在 Linux 容器交叉构建，发布前只检查能否启动，尚未在真实桌面上验证共享与控制。

Debian 或 Arch Linux 安装 `raydesk-host` 包后，使用 systemd 用户会话的桌面可选用用户服务。先完成配对和桌面授权，停止其他本机共享实例，再按需执行。服务由当前用户启用，随图形会话结束而停止。

```sh
systemctl --user daemon-reload
systemctl --user enable --now raydesk-host.service
systemctl --user status raydesk-host.service
```

停止并取消后续登录时共享，按需解除配对。

```sh
systemctl --user disable --now raydesk-host.service
raydesk-host unpair
```

离线执行 `raydesk-host unpair --local` 只能清除本地信息，仍需让组织所有者忘记该设备。Linux 配置通常位于 `~/.config/raydesk/machine.json`，Windows 通常位于 `%APPDATA%\raydesk\machine.json`。

## 环境与排查

- Debian 安装包可用 `sudo apt install ./对应文件.deb` 安装。常规 Linux 解压包需发行版提供相同主版本的 FFmpeg、PipeWire 和桌面图形库。原生主控需要可用的图形驱动，Wayland 剪贴板建议安装 `wl-clipboard`。
- 名称以 `-openh264.tar.gz` 结尾的 Linux 包可在无 FFmpeg 的 Debian 12、13 amd64 桌面使用。它保留对 PipeWire 和图形库的依赖。该包和 Windows 版都可在被控端尝试 NVIDIA NVENC 硬件编码，初始化失败时使用内置的 OpenH264。连接时浏览器需支持 WebRTC H.264。需要 VA-API 或 VP8 的场景请用常规 Linux 版。
- 桌面主控可使用 NVIDIA NVDEC 解码，无法使用时回退到软件。若显卡正在处理其他任务，可在启动主控前设置环境变量 `RAYDESK_DECODER=cpu` 强制软件解码。此选项与被控端的 `--cpu` 编码选项相互独立。浏览器自行管理解码。
- GNOME、Plasma 需要 PipeWire、xdg-desktop-portal 和桌面对应的门户后端。支持虚拟键鼠与屏幕复制协议的 wlroots 桌面可直接使用。设置 `RAYDESK_CAPTURE=portal` 可以指定桌面门户。X11 需要 XTest。
- 浏览器建议使用支持 WebRTC H.264 的 Chromium。Linux 被控端也能通过带 libvpx 编码器的 FFmpeg 为仅支持 VP8 等格式的浏览器提供画面。Firefox 可以用剪贴板面板中的文本框发送文字。
- 若设备离线，检查服务器地址、机器配对和本地共享状态。若只能在同一网络连接，检查服务端内置中继的 `3478`（UDP 与 TCP）端口及 `RAYDESK_PUBLIC_IP` 配置。系统不信任证书时请联系管理员核实证书链。
- 自托管资料与源码见 [Raydesk 仓库](https://github.com/the-loki/raydesk)。单机试用可在 Linux 上启动 `raydesk-server`，用同一机器的浏览器访问 `http://127.0.0.1:9120`。跨机访问应使用 HTTPS 和可信域名。
