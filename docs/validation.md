# 验收范围

运行测试的系统为容器内的 Linux。容器不挂载宿主桌面、剪贴板、用户配置或真实文件。Windows 程序交叉构建，发布流程在 GitHub 的 Windows 环境中检查能否启动，共享与控制的效果须待实机验证。

| 公开接口 | 主要验证 | 边界 |
| --- | --- | --- |
| HTTP 和信令连接 | 身份、组织、登记、不登录的连接、重连、撤权与中继配置 | 不代表公网部署已加固 |
| 被控端与桌面主控 | 读到的像素、接收到的输入、收发文件和剪贴板 | 虚拟桌面不覆盖全部合成器和驱动 |
| 浏览器主控 | 真实页面登录、建连、显示、操作和内容交换 | 单一浏览器不能代表其他浏览器的权限策略 |
| 媒体输入与输出 | 变动画面的帧率、编码、解码、输入反馈与资源占用 | 单机回环不含广域网抖动、硬件显示延时 |

性能目标参考 [Parsec 的延迟指南](https://support.parsec.app/hc/en-us/articles/32381352822804-Troubleshooting-Lag-Latency-and-Quality-Issues) 和[帧间隔测试条件](https://parsec.app/blog/steam-in-home-streaming-latency-test-versus-parsec-7884144b29f1)。首轮以 1920×1080、60 fps、最高 30 Mbit/s 为参照，单帧编码和解码分别争取低于 15 ms。记录分位数，单独报告输入到远端图像返回的时间。分项过线不能替代同条件实机对照。

## 限制构建和测试的 CPU

在 Linux 上可以给所有开发容器指定同一组逻辑 CPU。先根据主机 CPU 拓扑选择编号。以下示例只使用 4 至 7，多个测试容器也共享这四个编号。使用支持 `--cpuset-cpus` 的 Docker 构建器。手动调用 `docker build` 时也需传入该选项。

```sh
export RAYDESK_CPUSET=4-7
export DOCKER_BUILDKIT=0
./dev sh -c 'nproc && grep Cpus_allowed_list /proc/self/status'
```

`./dev`、服务镜像构建、网络模拟、独立安装和测试用 Compose 配置都读取 `RAYDESK_CPUSET`。生产环境的 Compose 配置独立于测试限制。

`./dev` 把容器的 `/tmp` 放在内存里，测试用的数据库也在其中。其他程序占满磁盘时，写入不会停顿，也就不会超过下文的 2 秒等待。

## 登录与连接权限

`tests/organizations.py` 先检查网页在服务器需要密钥时给出提示、拒绝错误的密钥并记住正确的密钥，再在独立 Chromium 用户配置中实际注册、邀请和移除成员，切换控制者，再从手机尺寸的视口改密。原连接必须断开，已登记的机器应在重新登录后保留。`tests/management.py` 覆盖 GPUI 的改密、保存的密码（登录过期后自动重新登录、退出后再次登录、在别处改密后不再使用）、关闭「保存密码」和另一台主控改密时的退出。被控程序在会话结束后重新登记，信令服务在机器短暂离线时最多等待 2 秒，这段时间内仍把它列为在线，遇到占用立即返回。

`tests/access.py` 在终端共享的机器上检查：登记账号直接进入，组织成员用随机密码反复进入，没有账号的浏览器用设备号和随机密码进入没有登记的机器，`--single-use` 的随机密码只能用一次，设备号和随机密码在重启后不变，随机密码满 24 小时后自动更换（测试把保存的生成时间改早），用 `raydesk password` 启用的固定密码可以反复使用，停用后被拒绝，错误的密码被拒绝，会话中和离线重试时都能用 Ctrl+C 停止。`tests/sharing.py` 在桌面应用中检查首次设置服务器、手动更换、每次使用后更换和每天更换随机密码，启用、停用、重新启用和更改固定密码，共享开关、两个密码与登录在重启后的恢复，加入和移出组织，以及开机自动启动。`tests/native.py --fullscreen` 检查桌面主控端不登录时用设备号和密码连接，以及从首页再次进入。服务端的 `guests` 集成测试检查没有服务器密钥时的拒绝、陌生人不能占用机器，以及登记账号优先。

## 界面走查

以下测试按真实坐标点击界面、读取屏幕像素，并在 `target/qa/` 保存截图，随 `tests/linux.sh` 运行。

- `tests/gpui_ux.py` 在嵌套 Sway 中依次走过首页、登录、账号、程序设置、拖动悬浮按钮、性能条、会话菜单、收件箱和按键列表，检查菜单关闭后视频恢复直出，断开后首页出现上次的画面，窗口四角透出后面的桌面，可以拖动、改变大小，并用自己的按钮关闭，再从被控端检查悬浮条、收到的文件和停止共享。
- `tests/web_ux.py` 在宽屏和手机尺寸的 Chromium 中检查同样的流程，以及用链接或整段内容连接、键盘操作和焦点。
- `tests/languages.py` 要求两种语言的文案完全对应、没有多余的键，并确认切换后界面上没有另一种语言。
- `tests/tray.py` 用一个替代的系统托盘检查图标、菜单和没有窗口时的共享。

## 复测 1080p 动态桌面

先在容器执行 `./dev cargo build --release --locked --workspace`，再单独运行下列命令。结果保存在 `target/qa/`，包含每次观测的原始毫秒数、分位数和截图。默认采样 100 次，使用 `env SAMPLES=300` 放在 `tests/perf.sh` 前可延长采样。不同实验请依次运行，避免相互争抢资源。

| 运行方式 | 采样点 |
| --- | --- |
| `./dev gpu tests/perf.sh --headed` | XTest 按键到 Chromium 窗口显示变色 |
| `./dev gpu tests/perf.sh --native` | XTest 按键到 GPUI 窗口显示变色，Xvfb 上默认使用 Mesa 软件 OpenGL |
| `./dev gpu tests/perf.sh` | 页面触发键盘事件到视频帧回调读到变色，另取 WebRTC 解码与抖动缓冲统计 |
| `./dev tests/perf.sh --cpu --headed --relay` | CPU 编码、强制 TURN 转发、Chromium 窗口 |

所有模式都可以追加 `--relay` 强制使用 `raydesk-server` 内置动态鉴权中继。在没有 NVIDIA 运行时的环境中，移除 `gpu` 并加 `--cpu`。在 GPU 模式中查看被控端日志确认实际的编码器。GPUI 的 `--vulkan` 选项让图形库选择默认适配器，运行日志记录实际驱动。部分 Xvfb 驱动不能正确呈现 Vulkan 窗口，测试脚本默认仅对主控禁用 Vulkan。

测试程序在独立 X11 显示器中以 120 Hz 滚动桌面图案，顶端以格雷码标记不同帧，收到 X 键后立即切换色块并写入 8 位按键序号。观察器要求色块和序号同时匹配，过滤键盘自动重复，模拟网络时会校验延迟下界。被控端默认以 60 fps、30 Mbit/s 目标码率采集并编码。可用 `env FPS=120 MBPS=30` 在 `tests/perf.sh` 前切换到 120 fps，测试图案更新率随之提高到 240 Hz。实际帧率单独测量。窗口测试在第二个 X11 显示器读取一行像素，统计可区分的帧和输入反馈，采样间隔至少 0.5 ms。浏览器视频帧回调的时点还会受到合成和垂直同步影响，需与窗口观测分开解读。虚拟显示器没有物理扫描输出，不能测量鼠标硬件、物理显示或公网传播延迟。

窗口测试的 `wireMbps` 基于按键采样期间容器所有网络接口发送字节数的增量，包含媒体、协议开销、信令和同时传输的文件。可用 `MAX_WIRE_MBPS` 设置上限。中继模式还包含中继服务器的转发流量。编码器日志的 `video` 记录压缩码流，可能包含 RTP 打包时移除的 H.264 填充数据，这两个数值不能直接比较。

在无丢包回环环境运行 `./dev gpu env SAMPLES=128 CHECK_STEADY_STREAM=1 tests/perf.sh`。Chromium 在预热后读取接收统计，检查超过十秒的持续运动中没有额外关键帧、丢包和画面丢失请求。窗口画质测试和丢包重传测试分别运行。

### 桌面应用中的三档共享配置

`SAMPLES=120 REPEATS=3 tests/benchmarks.sh presets` 在 X11 上用 NVIDIA 编码，分别对 GPUI 和 Chromium 窗口测量 30 FPS 与 5 Mbit/s、60 FPS 与 15 Mbit/s、120 FPS 与 30 Mbit/s 这三档。每轮均使用全尺寸 1080p 画面。浏览器的窗口呈现还受显示刷新率限制。命令行被控端传入与应用一致的帧率和码率参数，实际输出会随内容和网络反馈改变。

在没有 NVIDIA 显卡的环境里，`SAMPLES=120 REPEATS=3 tests/benchmarks.sh cpu-default` 以 x264 软件编码复测默认档，`SAMPLES=120 REPEATS=3 tests/benchmarks.sh vaapi-default` 通过选中的渲染节点做 VA-API 硬件编码。两组都需要 FFmpeg 常规版，主控和被控端共用四核时可对照 CPU 用量、内存、发送带宽与输入反馈。

### Chromium 的虚拟显示刷新率

```sh
docker build ${RAYDESK_CPUSET:+--cpuset-cpus="$RAYDESK_CPUSET"} \
    -f deploy/high-hz.Dockerfile -t raydesk-high-hz .
RAYDESK_IMAGE=raydesk-high-hz SAMPLES=120 REPEATS=3 tests/benchmarks.sh refresh refresh-default
```

先构建默认的 `raydesk-test` 开发镜像和发布版程序。若开发镜像另有名称，添加 `--build-arg BASE=镜像名`。这个可选镜像增加 Xorg、虚拟显示驱动和 xrandr。测试容器中没有宿主机的桌面套接字。被控桌面始终是独立的 1920×1080 Xvfb。`refresh` 组的源动画目标为 240 Hz，编码上限为 120 FPS、30 Mbit/s。`refresh-default` 组的源动画目标为 120 Hz，使用默认的 60 FPS、15 Mbit/s 上限，偶数轮调换两种显示环境的测试顺序。

两组都在真实 Chromium 窗口中播放相同的画面，浏览器参数相同。第一组使用 Xvfb，第二组使用 [Xorg 自定义显示模式](https://xorg.freedesktop.org/archive/current/doc/man/man5/xorg.conf.5.xhtml)和虚拟驱动。Xorg 的 1920×1270 显示区域为浏览器边框和工具栏留出高度，视频保持 1920×1080。测试检查 xrandr 当前选中的 120 Hz 模式，不关闭浏览器帧率限制。

- `animationHz` 在播放开始后，以 100 个浏览器动画帧回调间隔计算，反映当时的回调频率。
- `receivedFps` 和 `decodeFps` 用输入采样前后两次 WebRTC 接收统计的帧数差除以统计时间差。
- `distinctFps` 仍然只数实际窗口像素中出现的不同动画帧。虚拟显示测试不包含物理屏幕扫描。

## 画质对照

`--headed` 和 `--native` 窗口模式在完成延迟采样后额外截取八对画面，用顶端格雷码恢复原始时刻，把已知的匀速滚动偏移还原到相同位置。以 FFmpeg 的 SSIM 滤镜比较转换为灰度的 1920×920 区域，排除顶端测试标记和窗口装饰，报告 `ssimY` 的原始数值及分位数。控制器上的光标等可见内容也会影响结果。该数值仅描述本组滚动图案的亮度保真度，不代表色度、所有应用或整段会话的平均画质。可用 `MIN_SSIM_Y` 检查中位数。

### 多区域快速滚动

```sh
./dev gpu env SAMPLES=160 FPS=120 MBPS=30 tests/perf.sh --native --stages --panels
SAMPLES=160 REPEATS=3 tests/benchmarks.sh panels
```

X11 的 `--panels` 模式将标记下方的内容分成 96 像素高的区域。相邻区域向相反方向滚动，每组的速度依次为 480、960、1440、1920、2400、2880 像素每秒。画质计算用帧编号逐区对齐源图像，再对整个比较区域评分。此组用于检查同屏多个区域快速变化时的传输和回显。它仍是可以复现的合成图案，不涵盖真实游戏和视频的所有画面。

用 `./dev gpu cargo test --locked -p raydesk-client --lib nvenc_adapts -- --ignored --nocapture` 检查 NVENC 在 4、1、8 Mbit/s 之间切换的表现。每档编码 90 张变化的彩色方块图，后 60 张按发送端的采集时钟计算有效码率。实际网络流量由窗口测试另外测量。

### 恢复分辨率

```sh
./dev gpu cargo test --locked -p raydesk-client --lib nvenc_handles -- --ignored
./dev gpu env SAMPLES=80 MBPS=1 MAX_WIRE_MBPS=1.5 tests/perf.sh --native --panels --settle --stages
./dev gpu env SAMPLES=80 MBPS=1 MAX_WIRE_MBPS=1.5 tests/perf.sh --headed --panels --settle --stages
SAMPLES=80 REPEATS=3 tests/benchmarks.sh recovery
```

这组测试把编码器的目标设为 1 Mbit/s，不在网络上额外限速。起始桌面与主控显示区域都是 1920×1080。测试先确认不同尺寸的视频都实际经过编码，再通过主控发送 S 键停止画面变化。读到对应图像后，在第 0.25、1、2、3、4 和 6 秒记录窗口亮度相似度。要求编码器回到原分辨率，第 4 秒的 `settledY` 高于 0.88。滚动期间的按键延迟、帧率、画质和流量分别统计，不含恢复期。

`videoSizes` 记录每次打开编码器的分辨率，汇总时去重，另用 `resizedRuns` 记录发生过调整的轮数。可设置 `REQUIRE_FULL_SIZE=1` 检查会话是否全程保持原始分辨率。单独运行 `nvenc_handles` 时，用同一个解码器接收 1080p、540p、1080p 三段真实间隔的画面，确认每张都能解码。

### 静止画面和单次重绘

```sh
./dev gpu env MBPS=15 MIN_SSIM_Y=0.92 tests/perf.sh --native --idle --long
./dev env MBPS=15 MIN_SSIM_Y=0.92 tests/perf.sh --headed --idle --cpu
SAMPLES=20 REPEATS=1 tests/benchmarks.sh repaint
```

静止测试从首次看到标记起采样 8.5 秒，附加 `--long` 延长至 41 秒。记录 3.5 秒之后容器所有接口的累计发送速率，包括控制和信令。最后通过主控按键切换一次整屏内容，在 1.5 秒后检查新标记和画质。阈值适用于启动 1.5 秒后的各次检查和重绘后的单次检查。

`repaint` 组通过原生和浏览器主控测量静止后的首次输入回显。1080p 设为 60 FPS 和 15 Mbit/s 上限，4K 设为 60 FPS 和 30 Mbit/s 上限。在上一次画面返回至少 1.9 秒后，再按键切换整张桌面。每次按键应对应唯一一次重绘和一次画面变化。该组的帧率只反映测试按键频率。可以在 `tests/perf.sh` 前设置 `BIN` 指向不同版本的程序目录，复用同一测试脚本对比两版。

重绘组在每次按键发出前和窗口像素匹配后，读取测试容器内 `/proc/net/snmp` 的 IPv4 UDP `RcvbufErrors` 计数。原始记录的 `udpReceiveDrops` 逐次保存差值。它能反映[接收缓冲区不足时的丢包](https://github.com/torvalds/linux/blob/master/net/ipv4/udp.c)，范围包括容器内的所有 IPv4 UDP 套接字。它不统计链路上的全部丢包，也不区分应用或连接。两次读计数都在输入延迟计时区间外。

在能稳定进行 4K 采集和硬件编解码的机器上，用以下命令检查大画面更新期间的本地丢包与回显。每次测试使用新的结果目录。下面的上限适用于这次同机对照，其他硬件和网络需另行定标。

```sh
./dev gpu env BIN=target/release VIDEO_SIZE=3840x2160 SOURCE_HZ=60 \
    FPS=60 MBPS=30 SAMPLES=20 MAX_UDP_DROPS=0 MAX_P95_MS=80 \
    RAYDESK_RESULT="target/qa/repaint-4k-$(date +%s)/native/1" \
    tests/perf.sh --native --repaint --stages
./dev gpu env BIN=target/release VIDEO_SIZE=3840x2160 SOURCE_HZ=60 \
    FPS=60 MBPS=30 SAMPLES=20 MAX_UDP_DROPS=0 MAX_P95_MS=80 \
    RAYDESK_RESULT="target/qa/repaint-4k-$(date +%s)/chromium-relay/1" \
    tests/perf.sh --headed --relay --repaint --stages
```

第二条命令用 Chromium 窗口经内置 TURN 中继连接。移除 `--relay` 即可检查浏览器直连。原生主控和浏览器中继在大帧上会分批发送，详见[丢包处理](adr/0003-repair.md)。

被控端只跳过逐字节相等的画面。当画面连续约一个半帧间隔没有变化时，开始补充细节。关键帧和大幅画面变化后，通常用不超过 1.5 秒的帧数预算，低于 2 Mbit/s 时最多用 4 秒的帧数预算。之后静止桌面通常每秒仅发送一次。此策略保留一张原始画面供比较，1080p 约占 7.9 MiB。丢包时仍会按接收端请求发送关键帧。

## 复测桌面门户

每个镜像均启动专用的 D-Bus、虚拟显示器、合成器和 PipeWire 实例。浏览器连接后先取消系统授权，检查连接关闭和远端没有输入。第二次同意共享并记住选择，验证 Chromium 收到 1024×768 画面、点击坐标、大小写与颜色变化。传输 2 MiB 文件时并发操作桌面，确认那里复制的文字自动到达主控端。断开重连后确认授权可恢复，双向交换文本、PNG 与文件，断开后仍能粘贴收到的内容。被控端以 30 FPS 启动，主控在会话中改选 60 FPS 后，确认门户每秒送来的画面随之增多。只对临时桌面的授权对话框发送测试操作。

```sh
for name in gnome kde; do
    docker build ${RAYDESK_CPUSET:+--cpuset-cpus="$RAYDESK_CPUSET"} --build-arg TEST_UID="$(id -u)" --target "$name" -t "raydesk-$name" -f deploy/desktops.Dockerfile .
done
RAYDESK_IMAGE=raydesk-gnome ./dev env CARGO_TARGET_DIR=target/trixie cargo build --locked --workspace --bins
RAYDESK_IMAGE=raydesk-gnome ./dev env BIN=target/trixie/debug xvfb-run -a -s "-screen 0 1200x900x24" dbus-run-session -- tests/portals.sh gnome
RAYDESK_IMAGE=raydesk-kde RAYDESK_RENDER_NODE=/dev/dri/renderD129 ./dev render env BIN=target/trixie/debug xvfb-run -a -s "-screen 0 1200x900x24" dbus-run-session -- tests/portals.sh kde
```

KWin 虚拟显示需要可用的 OpenGL 合成。将 `RAYDESK_RENDER_NODE` 改成当前机器上 Mesa 支持的渲染节点。这里的 AMD 节点通过，NVIDIA 容器的虚拟合成器在开启录屏时退出。GNOME 使用软件渲染。该组镜像基于 Debian 13，FFmpeg 主版本与默认测试镜像不同，使用单独的构建目录。

### 模拟设备

容器里的桌面没有自己的屏幕，收不到[模拟设备](adr/0008-emulated-devices.md)的事件，上面的命令因此走桌面自己的输入通道。下面的命令在虚拟机中启动真实的 Xorg、Sway、Plasma 和 GNOME 会话，用模拟设备重复同样的检查。运行它需要 `/dev/kvm`，不会接触本机正在使用的桌面。第一条命令用容器镜像制作虚拟机的磁盘，只需运行一次。

```sh
tests/seat.sh image
RAYDESK_IMAGE=raydesk-gnome ./dev env CARGO_TARGET_DIR=target/trixie cargo build --locked
for desktop in x11 sway kde gnome; do
    BIN=target/trixie/debug tests/seat.sh "$desktop"
done
```

每次运行都确认桌面收到的按键、按钮和位置来自模拟设备。X11 还检查键盘布局，以及屏幕切换到另一个终端后输入不会跟过去。X11 和 Sway 检查左手鼠标，Sway 也检查自然滚动。这两个桌面还从浏览器和桌面应用各操作一次手柄，检查游戏读到的状态和传回的震动。桌面应用读取的是测试创建的索尼手柄，浏览器没有可用的手柄，由页面中的假手柄代替。命令可以写在桌面名称之后，日志和全部输入事件在 `target/seat/out`。

Plasma 同时共享全部屏幕，GNOME 共享其中一个，测试选择第二个。下面的命令为虚拟机接上第二个屏幕，检查点击落在正确的屏幕和位置。GNOME 给它的默认分辨率太大，软件编码跟不上，所以先改小。

```sh
export SEAT_KERNEL=video=Virtual-2:1024x768e BIN=target/trixie/debug
check="python -u tests/seat/screens.py && python tests/seat/devices.py"
tests/seat.sh kde "$check"
tests/seat.sh gnome "gdctl set -L -M Virtual-1 --mode 1024x768@60.004 \
    -L --primary -M Virtual-2 --mode 1280x768@59.870 --right-of Virtual-1 && $check"
```

### 门户动态画面

```sh
RAYDESK_IMAGE=raydesk-gnome ./dev env CARGO_TARGET_DIR=target/trixie cargo build --locked --release --workspace --bins
RAYDESK_IMAGE=raydesk-gnome SAMPLES=100 REPEATS=3 tests/benchmarks.sh gnome
RAYDESK_IMAGE=raydesk-kde RAYDESK_RENDER_NODE=/dev/dri/renderD129 SAMPLES=100 REPEATS=3 tests/benchmarks.sh kde
RAYDESK_IMAGE=raydesk-gnome SAMPLES=85 REPEATS=3 tests/benchmarks.sh gnome-auto
RAYDESK_IMAGE=raydesk-kde RAYDESK_RENDER_NODE=/dev/dri/renderD129 SAMPLES=85 REPEATS=3 tests/benchmarks.sh kde-auto
RAYDESK_IMAGE=raydesk-gnome ./dev env BIN=target/trixie/release SOURCE_HZ=120 tests/perf.sh --gnome --native --cpu --stages
RAYDESK_IMAGE=raydesk-gnome ./dev env BIN=target/trixie/release MBPS=15 MIN_SSIM_Y=.92 tests/perf.sh --gnome --native --cpu --idle
```

在 1920×1080 的独立合成器中显示动态 GTK 应用。桌面授权后通过 PipeWire 捕获画面，控制端在另一块虚拟屏幕通过 GPUI 或 Chromium 操作。`gnome` 和 `kde` 组用 x264 软件编码，码率上限 30 Mbit/s。`gnome-auto` 和 `kde-auto` 组使用应用默认的 60 FPS、15 Mbit/s 上限，分别向容器提供 NVIDIA 驱动和 AMD 渲染节点，检查实际选用的硬件编码器。`gnome-auto` 组还会保持默认档不变，将虚拟屏幕提升至 120 Hz，两种主控各测一次。默认 60 Hz，可单独改变 GNOME 嵌套屏幕的刷新率。参见 [Mutter 虚拟显示配置](https://raw.githubusercontent.com/GNOME/mutter/48.7/src/backends/meta-monitor-manager-dummy.c) 和 [KWin 虚拟显示](https://raw.githubusercontent.com/KDE/kwin/v6.3.6/src/backends/virtual/virtual_output.cpp)。

虚拟输出并不总有外层可截图窗口。这两组以原始背景图为画质参照，依据主控窗口中的帧编号还原横向位移。应用绘制、合成器采样、编码和窗口显示的时刻可能不同。测试记录的 `sourceFps` 是应用画面编号变化频率，`distinctFps` 是主控窗口画面编号变化频率。延迟从主控实际按键计到该窗口出现对应像素。

遇到空缓冲区时，采集线程使用 [PipeWire 条件等待](https://docs.pipewire.org/group__pw__thread__loop.html) 释放锁，最多等一帧，有新画面就唤醒。向门户协商最高采集频率时预留约 40% 的余量。60 FPS 档请求最高 84 FPS，只保留最新的未读画面，编码仍按所选档位限速。主控端在会话中换了帧率时，按新的档位重新协商，画面不中断。桌面可以协商更低的值。Mutter 48 从[输出模式读取刷新率](https://raw.githubusercontent.com/GNOME/mutter/48.7/src/backends/meta-screen-cast-monitor-stream-src.c)，在[录屏调度](https://raw.githubusercontent.com/GNOME/mutter/48.7/src/backends/meta-screen-cast-stream-src.c)中按协商结果检查相邻帧间隔。GNOME 组还在 120 Hz 输出下分别测试 60 和 120 FPS 两档。

在与本次测量相近的 GNOME 120 Hz 环境中，可以用以下命令检查默认档的动画帧率和分辨率。54 FPS 是本次对照的验证目标。60 Hz 虚拟屏幕上的结果单独列出。

```sh
RAYDESK_IMAGE=raydesk-gnome ./dev gpu env BIN=target/trixie/release \
    SOURCE_HZ=120 FPS=60 MBPS=15 SAMPLES=85 MIN_FPS=54 REQUIRE_FULL_SIZE=1 \
    tests/perf.sh --gnome --native --stages
```

被控端约每五秒输出一次本地统计。`receivedHz` 包含后端接收的画面，`overwrittenHz` 计数被更新的 PipeWire 缓冲区替换的未读画面，`changedHz` 统计提交编码的不同画面，`encodedHz` 还包括关键帧重发、静止细节补充等。各项单位均为每秒帧数。采集耗时包含等待新图像的时间。日志时间段可包含预热阶段，与按键采样窗口不完全重合。可以在持续运动时设置 `MAX_REPEAT_HZ=5` 检查输出和变动帧率之差。

各统计段还包含平均采集耗时 `captureAvgMs`、平均编码耗时 `encodeAvgMs` 和编码码率 `codecMbps`。编码耗时包含被控端缩放、初始化和向发送队列提交图像。可以用 `MAX_AVG_ENCODE_MS` 检查各段均值的中位数。逐帧编码分位数由独立的 `codec_bench` 测量。

## 从 Linux 交叉构建 Windows 程序

```sh
docker build ${RAYDESK_CPUSET:+--cpuset-cpus="$RAYDESK_CPUSET"} -t raydesk-win-build -f deploy/windows.Dockerfile .
RAYDESK_IMAGE=raydesk-win-build ./dev deploy/windows-build.sh
```

脚本在 Linux 容器内用 Wine 运行 Microsoft SDK 的 FXC 编译器，为 GPUI 生成 16 个 Direct3D 着色器。只检查着色器格式、交叉编译结果、导入库和重定位表，未运行 Windows 版 Raydesk。旧版 GNU ld 会把线程局部变量的偏移误标为地址，Windows 随机化加载地址时会改坏它们，程序一启动就崩溃。Wine 按固定地址加载程序，发现不了这个问题，因此脚本拒绝含 32 位地址重定位的程序。两个 x64 程序位于 `target/x86_64-pc-windows-gnu/release/`。Windows 被控端支持主显示器 DXGI 桌面复制，创建失败时回退到 GDI。可选用 NVENC 编码，软件编解码使用 OpenH264。导入表检查确保启动程序无需安装 NVIDIA 驱动。需在已登录用户的交互式桌面中运行。程序不尝试控制安全桌面或提升操作权限。

## OpenH264 构建

```sh
./dev tests/portable.sh
./dev python deploy/package.py portable
./dev python tests/packages.py portable
tests/packages.sh 12 --portable
tests/packages.sh 13 --portable
SAMPLES=160 REPEATS=3 tests/benchmarks.sh portable
```

在 Debian 12 构建容器中使用 `--features raydesk-client/portable-h264`，将产物放到独立的 `target/portable`，保留默认构建。轻量版使用与 Windows 版相同的 H.264 模块。两者都不提供 VA-API 和 VP8。上面的两次解压测试在不同 Debian 版本启动一个干净桌面，检查系统动态库列表中没有 FFmpeg 编解码库，再运行 GPUI、被控端和服务端。

以下附加测试需要 NVIDIA 显卡和驱动。测试直接加载驱动的版本，依次检查颜色、刷新、动态码率、分辨率切换和两种真实主控。无驱动环境的自动回退在 `tests/portable.sh` 中单独检查。

```sh
./dev gpu env CARGO_TARGET_DIR=target/portable cargo test --locked --release -p raydesk-client --features portable-h264 --test codec nvenc -- --ignored
./dev gpu env CARGO_TARGET_DIR=target/portable cargo test --locked --release -p raydesk-client --features portable-h264 --lib nvenc -- --ignored --nocapture --test-threads=1
SAMPLES=160 REPEATS=3 tests/benchmarks.sh nvenc-portable
```

默认 Linux 单元测试还会在 FFmpeg 和 OpenH264 之间双向传递 H.264 码流，检查显示顺序、颜色、帧边缘像素和静止画面重发。码率压力测试连续提交 180 张变化的彩色方块图，按 60 FPS 计算流量，再请求关键帧并检查最后一次变更。跳帧会降低实际帧率。在 Linux 上运行编解码模块不覆盖 Windows 的采集、输入或呈现。

## 连续断流后的输入与画面

```sh
SAMPLES=60 REPEATS=3 tests/benchmarks.sh outage
```

在独立容器的回环接口上，使用每方向 2 ms 延迟、160 Mbit/s 的网络模拟。在采样中点，网络模拟进程将丢包率固定为 100%，半秒后恢复原配置。只给网络模拟进程修改容器网络的权限，被测程序在放弃该权限后运行。测试桌面使用多区域滚动图案。

主控在断流开始时按键。测试要求按键序号和色块都匹配，且后续操作继续生效。`outageMs` 记录网络模拟的持续时间，`interruptedMs` 记录这一次按键到回显的时间，包含中断期间的等待。三种观测分别为 GPUI 窗口、Chromium 窗口和 Chromium 视频帧回调。回调测试还检查浏览器接收统计，允许通过重传补全丢包，或通过关键帧恢复。浏览器窗口、视频帧回调和鼠标断网试验还用 `refreshRequests` 记录数据通道上发出的画面刷新请求。检查只观察发送次数，不改写数据包。

## 复测自动中继

先用 `./dev cargo build --locked --workspace` 编译，再依次运行 `tests/networks.sh` 和 `TURN_TRANSPORT=tcp tests/networks.sh`。两个脚本均通过 Docker Compose 启动三个容器。被控端与主控端分别位于没有默认路由的内部网络，只有运行 `raydesk-server`（含内置 `:3478` 中继）的服务节点接入两个网络。测试用的回环代理只转发 HTTP 和信令，不传媒体或控制指令。

Chromium（WebRTC）和 GPUI（`native-v1`）依次连接同一台设备。测试检查服务端未强制中继、Chromium 选中的链路为中继、两个窗口都能显示远端画面，并能通过点击和按键改变远端颜色。TCP 用例在两个隔离网段的 `:3478/udp` 端口放置黑洞丢包器并仅转发 TCP `:3478`，验证 Chromium 自动回退 TURN-TCP 以及 GPUI `native-v1` 在 350 ms 后自动从 UDP 切换到 `0xD2`-over-TCP 中继。

## 复测部署

执行 `deploy/build.sh`、`./dev cargo build --locked --workspace` 和 `tests/deploy.sh`。使用支持 Compose `!reset` 的 Docker Compose。部署仅包含 `server`（内置动态鉴权中继）和 `edge` 两个容器，测试不发布端口，使用内部域名、临时 CA 和随机生成的服务器密钥。Chromium 检查服务器密钥和会话 Cookie，通过 HTTPS、WSS 和强制中继控制真实的 X11 会话。测试在控制期间重启服务，确认旧会话关闭、被控端重新上线、主控重新连接后可以继续操作。最后另开浏览器登录，验证设备仍在列表内。临时卷会随测试清理。未在公网申请证书，也未测跨运营商 NAT。

## 原生 Wayland 主控

`./dev xvfb-run -a -s "-screen 0 1280x900x24" dbus-run-session -- tests/wayland.sh --native` 在嵌套 Sway 中启动 GPUI，关闭 XWayland，主控进程不设置 DISPLAY。测试从外层窗口输入，在合成器内读取像素，对端使用独立 X11 桌面。末尾可加 `--relay`。测试覆盖登录、已登记机器、画面、鼠标、键盘、断开和跨桌面文本、PNG、文件剪贴板。这里的 Vulkan 适配器是 Mesa llvmpipe。禁用 Vulkan 后该 Sway 虚拟环境未绘出窗口。

在桌面门户测试的两个镜像内也可以启动原生 GPUI 主控。GNOME Shell 和 KWin 使用各自的嵌套显示器，主控以 Wayland 窗口运行。GNOME 不让程序在后台使用 Wayland 剪贴板，主控在那里通过 Xwayland 写入。Xvfb 负责向最外层嵌套窗口提供输入，另一个独立 Xvfb 作为被控桌面。

```sh
RAYDESK_IMAGE=raydesk-gnome ./dev env BIN=target/trixie/debug xvfb-run -a -s "-screen 0 1280x900x24" dbus-run-session -- tests/portals.sh gnome --native
RAYDESK_IMAGE=raydesk-kde RAYDESK_RENDER_NODE=/dev/dri/renderD129 ./dev render env BIN=target/trixie/debug xvfb-run -a -s "-screen 0 1280x900x24" dbus-run-session -- tests/portals.sh kde --native
```

三种 Wayland 主控都验证了远端应用收到 Ctrl+V 的实际内容，以及文本、图片、文件的双向交换。主控在窗口创建时登记 Wayland 数据设备，窗口得到焦点或按下 Ctrl+V 时从当前选择读取。对端复制的文字和图片不经操作就出现在主控的剪贴板中。无法使用普通本机剪贴板接口时，主控使用 `wl-clipboard`，它会短暂取得焦点，因此只用于主动操作，不自动互通。被控端若被桌面门户拒绝剪贴板授权，不启用该路径。

Wayland 主控可在独立的[子表面](https://wayland.freedesktop.org/docs/html/apa.html)提交视频。子表面的输入区域为空，GPUI 接收全部键鼠事件。通过 [wp_viewporter](https://wayland.app/protocols/viewporter) 按窗口中的逻辑坐标设置位置与大小。三个共享缓冲区轮换使用，合成器释放前保持只读。表面隐藏或尺寸改变时，解码线程持有的旧映射停止接受写入。不支持所需协议时仍可使用 GPUI 纹理。

```sh
./dev env EXPECT_WAYLAND_SHM=1 CYCLES=12 xvfb-run -a -s "-screen 0 1280x900x24" dbus-run-session -- tests/wayland.sh --native
./dev env RAYDESK_WAYLAND_SHM=0 xvfb-run -a -s "-screen 0 1280x900x24" dbus-run-session -- tests/wayland.sh --native
SAMPLES=160 REPEATS=3 tests/benchmarks.sh sway-viewer
```

第一项检查共享呈现和直接解码。第二项强制使用 GPUI 纹理。两项都会开合会话菜单，检查视频面积和输入，逐次验证断开后设备列表重新可见。wlroots 采集和 Wayland 视频呈现使用固定长度的匿名内存文件。测试在主控进程的 `/proc/<pid>/maps` 中检查共享视频的三块 `memfd:raydesk-video` 映射，并验证每次断开后映射数降为零。

最后一项用 X11 被控端和 Sway 内的 GPUI 主控，在外层虚拟显示器观察最终像素。主控合成器采用 Pixman，测试环境约 60 Hz，即使被控端编码 120 FPS 也应以实际观察到的帧率为准。

要单独检查外层显示器的影响，使用前文[高刷新率测试镜像](#chromium-的虚拟显示刷新率)。以下三次均由独立的 X11 被控端发送 1080p 画面。前两次将 Sway 嵌在 Xvfb 或 120 Hz Xorg 里，第三次在同一 Xorg 模式下直接运行 X11 主控。

```sh
export RAYDESK_IMAGE=raydesk-high-hz
./dev gpu env FPS=120 MBPS=30 SAMPLES=90 tests/perf.sh --native --stages --sway-viewer
./dev gpu env FPS=120 MBPS=30 SAMPLES=90 tests/perf.sh --native --stages --sway-viewer --xorg120
./dev gpu env FPS=120 MBPS=30 SAMPLES=90 tests/perf.sh --native --stages --xorg120
```

测试用 xrandr 验证 Xorg 的当前模式，用 swaymsg 记录 Sway 输出的尺寸和报告的刷新率。嵌套输出可能返回 0，表示此处没有可用的刷新率读数。原始记录中的 `outerDisplay` 表示外层环境，`swayRefreshHz` 来自合成器，`encodedHz` 来自被控端，`distinctFps` 来自主控窗口像素。不同外层环境或合成器刷新率的样本不能合并。

本次容器中的 GNOME 将 Ctrl+Alt+Esc 分配给了系统面板切换，故用 Ctrl+Shift+F12 断开。其他桌面使用 Ctrl+Alt+Esc。两种快捷键之外，均可使用会话菜单中的「断开」。

## 原生主控硬件解码

带有 NVIDIA 头文件的开发镜像会编入可选的 NVDEC 支持。只在运行时访问驱动，成品不依赖 CUDA 工具包。无驱动时常规版使用 FFmpeg，轻量版和 Windows 构建使用 OpenH264。设置 `RAYDESK_DECODER=cpu` 可单独关闭主控硬件解码。`RAYDESK_DECODER=nvdec` 用于验证硬件路径，禁止回退。

```sh
./dev cargo test --locked -p raydesk-client --test codec viewer_without -- --ignored
./dev gpu cargo test --locked -p raydesk-client --test codec nvdec_ -- --ignored --test-threads=1
./dev gpu env RAYDESK_DECODER=nvdec cargo test --locked -p raydesk-client --test codec -- --test-threads=1
./dev gpu env CARGO_TARGET_DIR=target/portable cargo test --release --locked -p raydesk-client --features portable-h264 --test codec nvdec_ -- --ignored --test-threads=1
SAMPLES=90 REPEATS=3 tests/benchmarks.sh decoder
```

最后一项要求预先构建常规和轻量两个版本的 release 程序。它固定 NVENC 编码，在同一主控上切换软件和硬件解码，隔轮调换测试顺序。检查 1080p60、1080p120 和 4K60，4K 源动画目标为 60 Hz。汇总拒绝混合不同解码路径的轮次。

开启 `RAYDESK_RENDER_LOG=1` 时，原生主控只在收到完整图片后记录实际解码器。每隔约一秒汇总一次解码耗时、进入解码队列到开始处理的时长，以及尺寸匹配共享缓冲区时直接写入的帧数。报告的平均值使用所有完整统计段的帧总数加权计算，含连接后的预热阶段。浏览器的解码数据来自浏览器接口，具体可用字段由浏览器决定。

## 硬件编码与回退

Linux 常规版默认按 NVENC、可用 VA-API 渲染节点、x264 的次序初始化编码器。`raydesk run --cpu` 可以强制使用软件编码。可用 `RAYDESK_RENDER_NODE` 选择一个 VA-API 节点。具体的 H.264 支持取决于硬件与发行版提供的驱动。本次在 AMD gfx1036 上实际验证了 VA-API，Intel 设备尚未实测。

```sh
./dev cargo build --locked --release --workspace --bins --example codec_bench
./dev target/release/examples/codec_bench cpu
./dev gpu cargo test --locked -p raydesk-client --test codec nvenc -- --ignored
./dev gpu target/release/examples/codec_bench nvenc
export RAYDESK_RENDER_NODE=/dev/dri/renderD129
./dev render cargo test --locked -p raydesk-client --test codec vaapi -- --ignored
./dev render target/release/examples/codec_bench vaapi
./dev render tests/perf.sh --headed
./dev gpu target/release/examples/codec_bench nvenc --4k
./dev gpu env MAX_DECODE_MS=4 target/portable/release/examples/codec_bench nvenc --laptop
./dev env MAX_DECODE_MS=4 target/portable/release/examples/codec_bench cpu --half
./dev env MAX_DECODE_MS=6 target/portable/release/examples/codec_bench cpu --window
./dev target/portable/release/examples/codec_bench cpu --4k --window
```

编解码基准在预热 30 帧后记录 600 帧耗时，包含像素格式转换、设备传输和编码器输出等待。每帧都解码并验证测试色块，另行打印实际解码器。该结果不含采集、传输与窗口呈现时间。构建环境需要驱动支持，`./dev render` 把选定的渲染节点交给容器，`./dev gpu` 使用 NVIDIA 容器运行时。

编解码基准默认使用 1920×1080，追加 `--4k` 切换为 3840×2160，或用 `--laptop` 测试 1366×768。用 `--half` 把输出宽高减半，或用 `--window` 缩放到窗口中常见的 1040×585。最后四条命令需要先运行 OpenH264 构建。`MAX_ENCODE_MS` 和 `MAX_DECODE_MS` 可用于检查对应阶段的 P95 耗时。

两种构建都按屏幕实际宽度把 I420 直接转换为 BGRA，支持 AVX2 的处理器在运行时选择加速路径。单元测试检查每个按行处理的函数在两种路径下逐字节一致，并把 638、640、1366、1920 像素宽度的输出与 OpenH264 的 RGBA 输出比较。缩小时先按像素覆盖面积处理各平面，精确半尺寸时复用原始的色度采样。两种构建都用相同码流解码的完整图像作为参照，独立计算细条纹、颜色边界和带行填充的图像在不同缩放比例下应有的颜色。

下面的命令单独测量颜色转换和缩放，每项取 40 次的中位数。在 Ryzen 7 8845HS 虚拟机中，1080p 画面从 BGRA 转为 NV12 约 0.3 毫秒，解码后转为 BGRA 约 0.5 毫秒，缩放到 1040×585 约 0.9 毫秒，把屏幕缩小到四分之三约 1.3 毫秒。

```sh
./dev cargo test --locked --release -p raydesk-client --lib pixel_speed -- --ignored --nocapture
```

X11 采集端交替使用两块共享内存。只有旧帧的读取者全部释放后，X 服务器才能再次写入对应的缓冲区。没有可用缓冲区或 MIT-SHM 不可用时使用普通截图。NVENC 通过 FFmpeg 的只读缓冲区持有最新一帧，静止时也能响应关键帧请求。硬件测试逐帧检查旧缓冲区可用、新解码器能读到最新颜色，并检查关闭后的引用释放。

画面留在显卡上的路径需要真实的 Xorg 和同一张显卡上的 VA-API，Xvfb 和 Xwayland 不能共享这种缓冲区。在这样的图形会话中运行下面的测试。它在屏幕左上角显示一个换色的小窗口，检查每种颜色、光标、半尺寸画面和静止重发，约两秒后恢复鼠标位置。

```sh
cargo test --locked -p raydesk-client --test x11 graphics_card -- --ignored
```

在 Radeon 780M 虚拟机的 2560×1440 Xfce 桌面上，用 Chromium 主控 7 秒，鼠标持续移动，并有一个 300×200 的窗口每秒换色 60 次。从主存编码时约 13 FPS，每帧采集约 60 毫秒。画面留在显卡上时为 53 至 59 FPS，每帧采集约 2 毫秒，编码约 9 毫秒。桌面静止时每秒只重发一帧，码率接近 0。

## 模拟延迟与丢包

`tests/netem.sh` 只对一次性容器的回环接口配置网络条件，配置完成后丢弃网络管理权限，以普通用户运行主控和被控端。测试使用 Docker 内部网络。需要内核支持 netem。请勿在宿主网络命名空间运行流量控制命令。

```sh
SAMPLES=100 LOSS=0.5% DELAY=10ms RATE=60mbit tests/netem.sh --headed
SAMPLES=100 LOSS=0.5% DELAY=10ms RATE=60mbit tests/netem.sh --native
SAMPLES=180 LOSS=0.2% DELAY=10ms RATE=12mbit MIN_FPS=44 MAX_P95_MS=130 MIN_SSIM_Y=0.91 tests/netem.sh --headed
SAMPLES=180 LOSS=0.2% DELAY=10ms RATE=12mbit MIN_FPS=44 MAX_P95_MS=130 MIN_SSIM_Y=0.91 tests/netem.sh --native
```

主控、被控端和服务端在同一容器。延迟按每次经过回环接口叠加，直连单程增加约 10 ms，往返增加约 20 ms。60 Mbit/s 队列由该接口的所有流量共享。丢包为随机抽样，多次结果有差异。可用 `MIN_FPS` 和 `MAX_P95_MS` 对可见帧率和输入反馈时间设定断言。

## 一边传文件一边操作桌面

窗口测试可加 `--upload` 或 `--download`。默认传输 8 MiB，桌面主控通过文件剪贴板上传，其他方向通过会话菜单操作。计时从触发操作到目标文件的最后修改时间，结束时逐字节对照。报告中的 `transferRt` 只统计在这段时间内发出的按键，`MAX_P95_MS` 同时检查传输期间和全程。若所有按键都发生在传输结束后，测试会失败，需使用更大的文件。画质样本取自按键测量之后。

```sh
for viewer in --native --headed; do
    for direction in --upload --download; do
        SAMPLES=105 MBPS=15 RATE=20mbit LOSS=0.1% MIN_FPS=51 MAX_P95_MS=130 tests/netem.sh "$viewer" "$direction"
    done
done
./dev gpu env SAMPLES=60 TRANSFER_MIB=48 MBPS=15 tests/perf.sh --native --upload
```

原生发送端只允许 32 KiB 的待发数据。浏览器发送时除了检查本地发送队列，还在文件握手用时至少 5 ms 且对端支持时按接收进度等待确认。最多允许三个 16 KiB 分片尚未确认。确认代表对端已接收分片，只有最终保存成功才报告传输完成。

## X11 呈现与缩放

Linux 主控在解码后将像素格式转换和缩小合并，按窗口可用空间保持比例。X11 按解码尺寸呈现时使用无输入区域的子窗口，由 GPUI 接收键鼠事件。支持 [MIT-SHM 共享像素图](https://xorg.freedesktop.org/archive/X11R7.7/doc/xextproto/shm.html) 且格式为 ZPixmap 时轮换背景图，服务器确认上一轮重绘后再复用旧图。只支持共享图像时改用 ShmPutImage。当视频降到显示区域宽高的一半，按像素中心做双线性插值，直接写入下一张共享图，不另分配中间图。可用分辨率上限同解码器。其他放大比例、显示面板或扩展不可用时回退到 GPUI 纹理。

性能条打开时，画面仍走上面的共享路径，只有顶部 26 个逻辑像素高的一条留给窗口：X11 在子窗口的形状里挖掉它，Wayland 用 `wp_viewport` 的源矩形跳过它。GPUI 在那里画出画面的前几行，再叠上性能条。内容没变就不重画，两次重画之间至少隔 50 毫秒，并且至少是上一次重画所用时间的四倍。会话菜单、通知和拖放提示打开时，整幅画面改由 GPUI 纹理呈现。测试用的 wlroots 0.15 软件渲染忽略源矩形的起点，所以 Sway 测试的截图里，性能条下方的画面会整体下移，GNOME 和 KDE 中位置正确。

用 `RAYDESK_X11_SHM=put` 强制上传共享图像，用 `RAYDESK_X11_SHM=0` 强制使用 GPUI 纹理，用 `RAYDESK_RENDER_LOG=1` 检查实际路径。`tests/native.py` 通过 `EXPECT_XSHM=pixmap` 或 `EXPECT_XSHM=image` 检查相应路径，以及窗口重绘、原尺寸与奇数宽度缩放、两倍放大、其他放大比例的纹理回退、各尺寸的指针坐标和实际键盘输入。它还在会话菜单中逐项更改画面设置，检查拉伸和原始大小下的指针坐标、保存的选择，以及对方屏幕改变分辨率后在断开时恢复。画面中已有远端光标，所以本机光标只在画面上隐藏。截图不包含光标，要检查这一点，请给 Xvfb 加上 `-fbdir 目录`，并把 `FRAMEBUFFER` 设为同一目录。Wayland 主控的测试也支持它。

常规版和 OpenH264 版均可把解码后的颜色转换结果直接写入 X11 的空闲共享像素图。画面用引用计数保持只读，直到显示服务器确认换图并且所有读者释放旧图。显示区域不超过 1920×1080 像素时使用两个缓冲区。更大画面按需写入第三块共享区，4K 时最多多占约 31.6 MiB，申请失败时仍可使用前两块。可选的共享缓冲区都在使用中时解码到独立内存。叠加 `EXPECT_DIRECT_DECODE=1` 检查 800×600 和 789×592 两种尺寸实际发生直接写入。

下列测试在同一专用显示器的上半区和下半区交替呈现两种路径。预热 10 次后每种测量 200 次，包含写入共享内存和等待 X 服务器确认绘制。每次另触发一次局部重绘并检查像素值。它只测显示步骤，不含网络、解码和屏幕扫描。

```sh
for size in 1920x2160 3840x4320; do
    ./dev xvfb-run -a -s "-screen 0 ${size}x24" cargo test -p raydesk --release --locked redraw_latest -- --ignored --nocapture
done
```


`./dev gpu env FPS=120 MBPS=30 SAMPLES=125 tests/perf.sh --native --scaled` 将 1920×1080 桌面缩至 960×540。质量参考图先按滚动时差校正，再按 2×2 像素区域平均缩小。结果与原尺寸组分别记录。

`tests/browser.py` 还在活跃会话中通过 RandR 把远端 X11 根窗口从 800×600 缩至 640×360 再复原。两次均验证实际视频尺寸、指针位置、按键和点击反馈。

## 分段耗时、进程资源与重复连接

在窗口测试后加 `--stages`，观察器会额外在被控桌面读取一行像素，用按键序号记录从主控按键到被控应用重绘的时间 `toHost` 和从重绘到主控窗口可见的时间 `toViewer`。两次读取引入额外开销，分位数不能直接相加。全程由同一观察器使用单调时钟计时。

`usage.host` 和 `usage.controller` 覆盖应用进程，不含 X 服务器或合成器。浏览器统计合并隔离容器中测试期间持续存在的浏览器进程。每个 CPU 核满载计作 1，内存记录结束时的 RSS 和按比例分摊共享页面后的 PSS，未计入独立显存。动态桌面在按键采样期间统计，静态桌面从 3.5 秒后统计。无法读取内存分摊数据时 PSS 留空。

机器上还在跑其他工作时，可在报告中对照每轮的 CPU 负载、帧率和 P95。测试只在计时起止点读累计计数，原始值位于 `usage.system`，汇总位于 `loadByRun`。计数不可用时留空。比较负载时需保持机器、CPU 集合、编解码、场景与目标帧率一致。

- `busyCores` 由 [Linux 每个 CPU 的计数](https://man7.org/linux/man-pages/man5/proc_stat.5.html)计算，仅包含允许使用的 CPU。按忙碌时间计，排除空闲和 I/O 等待。
- `containerCores` 由 [cgroup v2 的 CPU 时间](https://docs.kernel.org/admin-guide/cgroup-v2.html#cpu-interface-files)计算，覆盖整个测试容器，包括两端、服务、虚拟桌面和测量程序。`otherCores` 取这两项之差估算同组 CPU 上的外部负载。采样精度、系统中断和同时多线程都会影响解读。
- `pressurePct` 取容器 [CPU 压力统计](https://docs.kernel.org/accounting/psi.html) 中 `some total` 的增量除以本轮时长，以百分比表示。容器自身的任务也会竞争 CPU。这个数值不能直接从输入延迟中扣除。

```sh
./dev gpu env SAMPLES=160 FPS=120 tests/perf.sh --native --scaled --stages
./dev gpu env SAMPLES=100 tests/perf.sh --headed --stages
./dev env BIN=target/release MAX_STANDBY_MIB=40 xvfb-run -a -s "-screen 0 800x600x24" python -u tests/reconnect.py
./dev gpu env BIN=target/release xvfb-run -a -s "-screen 0 800x600x24" python -u tests/reconnect.py --relay
./dev env BIN=target/release CYCLES=48 VK_ICD_FILENAMES=/dev/null xvfb-run -a -s "-screen 0 1152x800x24" dbus-run-session -- python -u tests/reconnect.py --native
./dev gpu env BIN=target/release MAX_CONNECT_MS=1500 VK_ICD_FILENAMES=/dev/null xvfb-run -a -s "-screen 0 1152x800x24" dbus-run-session -- python -u tests/reconnect.py --native --relay
```

重复连接测试在同一被控进程下执行 12 次真实浏览器会话。每次验证首帧、点击和键盘，每三次会话中两次正常断开、一次直接关闭标签页。比较断开后文件描述符和线程数，记录每次等待下一次连接时的资源占用。可用 `CYCLES` 延长实验，用 `MAX_STANDBY_MIB` 断言末次断开后的被控端 PSS。

服务端在密码计算结束后通知 glibc 回收空闲页。设置 `MAX_SERVER_DELTA_MIB=8` 可检查所有客户端退出后，服务端 PSS 相比首次登录前的增量是否小于等于 8 MiB。报告同时记录 `anonymousMiB`，即 Linux 按比例分摊的匿名内存，便于区分应用分配和加载的库。

原生主控重复连接测试使用两个独立的 X 服务器。登录时设备已登记且离线，开始共享后在列表再次刷新前按回车连接。中继组使用鼠标点击设备行。每次在窗口中读到首帧像素后立即点击，确认点击与键盘生效，再按 Ctrl+Shift+F12。测试检查视频子窗口消失并在一秒内看到设备列表，记录主控、被控端和服务端的线程数、文件描述符和内存。可用 `MAX_CONNECT_MS` 检查首帧时间中位数。首帧时间包含测试输入操作，按 1 毫秒间隔轮询窗口像素，不能用作会话内的按键延迟。

可将被控端改为 3840×2160，用 800×600 的视频区域查看，反复连接后分别对比主控和被控的空闲匿名内存。下列命令要求每轮断开后相比首次连接前的增长不超过 15 MiB。

```sh
./dev env BIN=target/release HOST_SIZE=3840x2160 MAX_IDLE_ANON_MIB=15 VK_ICD_FILENAMES=/dev/null xvfb-run -a -s "-screen 0 1152x800x24" dbus-run-session -- python -u tests/reconnect.py --native
```

Linux 的两个客户端程序在启动线程前将 [glibc 的大块映射阈值](https://sourceware.org/glibc/manual/latest/html_node/Malloc-Tunable-Parameters.html) 设为 512 KiB，避免多次解码高分辨率图像后在工作线程的堆上留下整帧空闲页。设置 `MALLOC_MMAP_THRESHOLD_`、`MALLOC_TRIM_THRESHOLD_` 或使用 `GLIBC_TUNABLES` 指定 glibc 分配器参数会跳过程序内设置。其他 C 运行库和 Windows 沿用系统分配策略。

## 安装包与独立安装测试

构建、打包和 Linux 安装测试均在容器中进行。`deploy/packages.sh` 为一个系统准备固定摘要的构建镜像，编译后检查包的内容，产物写入 `dist/`。`tests/packages.sh` 在干净的 Debian 或 Arch Linux 容器中安装这些包，并实际控制一次桌面。

```sh
deploy/packages.sh 12
deploy/packages.sh 13
deploy/packages.sh arch
deploy/packages.sh windows
tests/packages.sh 12
tests/packages.sh 13
tests/packages.sh arch
```

`dist/` 下的两个 Linux 压缩包分别对应 Debian 12、13 的动态库。每个系统同时生成桌面、命令行被控端和服务端三个可单独安装的包，Debian 为 deb，Arch Linux 为 `pkg.tar.zst`。安装命令行被控端会放置一个可选的 systemd 用户服务，默认不启用。Windows 压缩包包含桌面应用与命令行被控端。

`.github/workflows/release.yml` 对每个拉取请求运行同样的步骤，并增加[安全审核](security-review.md#发布门禁)，以及在 Windows 上用 Microsoft Defender 扫描和启动程序的 `tests/windows.ps1`。推送 `v` 加版本号的标签后，全部任务通过才会发布。`deploy/release.py` 收集安装包，生成依赖清单、`SHA256SUMS` 和发布说明，由 `tests/release.py` 检查。

打包器从当前锁文件对应的目标依赖图提取组件名称、版本、上游地址和本地附带的授权文本。安装包测试解包后比对文件摘要和依赖。独立环境使用精简的 Debian 或 Arch Linux 镜像，安装 X11 测试依赖和本地产物，检查桌面文件与服务单元。运行时只挂载测试脚本和输出目录，调用 `/usr/bin` 中的程序。测试网络无公网出口，保留 ICE 需要的非回环接口。

### 离线安装页和完整压缩包

所有平台、轻量版、服务镜像包和实测结果都准备好后，可以额外生成完整压缩包。将已检查的原始记录单独整理为 `dist/raydesk-版本-tests.zip`，隐藏含凭据的截图、环境和日志。下面的示例只收入汇总数据。

```sh
version=$(./dev python deploy/package.py version)
./dev python tests/report.py target/qa/benchmarks/combined.json "dist/raydesk-$version-report.html"
test -f "dist/raydesk-$version-tests.zip" || ./dev python -m zipfile -c "dist/raydesk-$version-tests.zip" target/qa/benchmarks/combined.json
./dev python deploy/assemble.py
./dev python tests/delivery.py dist
```

打开 `dist/index.html` 可以按系统选择安装包。完整压缩包以 `-all.zip` 结尾，只装入预先列明的文件。旁边的 `.sha256` 用于核对整个包，包内的 `SHA256SUMS` 用于核对各文件。校验和可以发现字节差异，不能代替可信分发。测试会在断网的 Chromium 中打开安装页并核对下载项与归档内容。

## X11 桌面实测

```sh
docker build ${RAYDESK_CPUSET:+--cpuset-cpus="$RAYDESK_CPUSET"} -f deploy/x11.Dockerfile -t raydesk-xorg .
for desktop in xfce mate; do
    RAYDESK_IMAGE=raydesk-xorg ./dev env BIN=target/release tests/x11.sh "$desktop"
    RAYDESK_IMAGE=raydesk-xorg ./dev env BIN=target/release tests/x11.sh "$desktop" --native
done
RAYDESK_IMAGE=raydesk-xorg ./dev env BIN=target/release tests/x11.sh mate --relay
RAYDESK_IMAGE=raydesk-xorg ./dev env BIN=target/release tests/x11.sh xfce --handoff
RAYDESK_IMAGE=raydesk-xorg ./dev env BIN=target/release tests/x11.sh mate --relay --handoff
```

加上 `--handoff` 后，Chromium 在编辑器里粘贴中文并保存，通过会话菜单上传一份副本。断开后，GPUI 在另一块虚拟显示器使用新的本地配置登录同一账号，从原设备列表发起连接。测试要求下载的文件逐字节一致，并验证 GPUI 在同一远端文档末尾追加的内容已经写入磁盘。截图保存在 `target/qa/`。

Xfce 和 MATE 分别启动独立会话和窗口管理器。Chromium 主控连接到该桌面，用鼠标定位、键盘输入、粘贴中文并保存 Mousepad 或 Pluma 的文件。测试读取磁盘内容并验证取回的剪贴板，检查首帧后的连接路径。加 `--native` 则在该桌面运行 GPUI 主控，控制另一个独立 X11 显示器并检查断开快捷键。

## 剪贴板互通

```sh
for mode in "" --relay --web; do
    ./dev env VK_ICD_FILENAMES=/dev/null dbus-run-session -- python -u tests/clipboard.py $mode
done
```

主控端和被控端各用一个独立的 X11 显示器，测试在两边像用户一样复制，不使用会话菜单，再检查另一边的剪贴板和一个真实文本编辑器中的内容。覆盖的情形有：两边轮流复制且内容不会再传回来源、用鼠标在远端复制后立即粘贴、机密内容留在原处、复制了内容的程序退出后继续粘贴、表格单元格、图片、超过 11 MiB 的图片、分段缓慢提供数据的程序、不再响应的程序、网络停顿时连续快速按键、终端快捷键、超限内容、特殊文件名，以及断开后继续粘贴。默认测试桌面主控，`--web` 测试 Chromium，文件的情形只在桌面主控中测试。

与旧版本互通、传输途中又复制了新内容等情形由 `crates/client/src/transfer/wire/tests/automatic.rs` 和 `tests/web_modules_clipboard.mjs` 检查。Windows 剪贴板的读写、变化通知和机密标记用 Wine 运行 `raydesk-client` 的 `--ignored` 测试检查，没有在 Windows 实机上验证。

## 声音

```sh
./dev xvfb-run -a -s '-screen 0 1280x900x24' dbus-run-session -- python -u tests/sound.py
```

被控机和主控端各用一个独立的声音服务，输出设备是没有人听的虚拟设备。测试在一边放 440 Hz 的声音，从另一边的输出设备录下来，检查响度、音高、左右声道和断音，再用短促的声音测量延迟。最后从会话菜单静音，确认没有程序还在采集，打开后重新听到，被控机换了输出设备后也能听到。`--web` 只测浏览器，`--native` 只测桌面应用，`--pipewire` 改用 PipeWire，需要 `pipewire-pulse`，在 Debian 12 和 13 中各运行一次。这时被控机像虚拟机那样每 21 毫秒交出一批声音，延迟因此更长。延迟从被控机的输出设备算到主控端的输出设备，两端在同一台机器上，不含网络和真实声卡的缓冲。

Windows 的播放和采集用 Wine 10 运行 `raydesk-client` 的 `what_the_speakers_play_is_heard` 测试检查，输出设备由 PulseAudio 提供。没有在 Windows 实机上验证。

`short_waits_end_in_time` 检查定时精度，`a_capture_waits_for_the_screen_to_change` 检查桌面复制是否等到画面变化才返回。Wine 的定时器本来就准确，也没有桌面复制，所以两项需要在真实的 Windows 桌面上运行。GitHub 的 Windows Server 2025 上两项均通过。

## 浏览器系统剪贴板

```sh
for mode in --direct --relay; do
    ./dev env BIN=target/release xvfb-run -a -s '-screen 0 800x600x24' dbus-run-session -- python tests/browser_paste.py "$mode"
    ./dev env BIN=target/release xvfb-run -a -s '-screen 0 800x600x24' dbus-run-session -- python tests/browser_paste.py --firefox "$mode"
done
```

Firefox 需先在开发容器中执行 `./dev playwright install firefox`。测试让被控端和浏览器各用一个独立的 X11 显示器。用 xclip 在主控端写入中文、PNG 和包含两个本地文件的 URI 列表，再用 xdotool 在真实浏览器窗口按 Ctrl+V。核对远端粘贴事件、文字内容、图片尺寸与像素、文件字节和被控端本地路径。另检查手动文本框中的粘贴只修改本机内容。

在本次环境中，Chromium 向网页提供了两个文件，Firefox 只提供第一个。测试独立记录浏览器粘贴事件中的文件名，再核对实际接收的文件与提示数量。两款浏览器还要通过「发送文件」一次上传两个文件，逐一核对内容。

## 浏览器大文件

```sh
./dev env BIN=target/release xvfb-run -a -s '-screen 0 800x600x24' python -u tests/large_files.py --relay
```

默认套件使用直连。上述命令强制中继。上传 65 MiB 加 4 字节的文件，比对收件箱内容，再用 Chromium 的源私有文件系统写回并比对文件名、长度和 SHA-256。测试替代系统文件选择器，使用真实可写文件流，在第一次写入延迟两秒，期间仍需通过点击和键盘反馈检查。再次下载时注入磁盘配额错误，验证旧文件仍在，并在同一连接上验证列表过期、刷新和重试。

## 浏览器鼠标操作

Chromium 和 Firefox 都在比远端画面更宽的窗口中检查黑边点击、黑边滚轮、拖出画面松开、左键和右键同时按住再依次松开。测试在被控端记录应用收到的按钮事件并比对坐标。主控按 [Pointer Events 的组合按钮规则](https://www.w3.org/TR/pointerevents3/#chorded-buttons) 在指针移动时也检查按键状态。另一组测试刻意让位置先于按钮到达，验证拖拽起点、终点和最后一次移动。

## 鼠标移动反馈

```sh
SAMPLES=160 REPEATS=3 tests/benchmarks.sh pointer pointer-network
SAMPLES=60 REPEATS=3 tests/benchmarks.sh pointer-outage
```

分别在 GPUI 和 Chromium 主控窗口用 XTest 移动鼠标。被控应用只在收到下一处指定坐标时改变色块与序号，丢弃无关移动和重复坐标。观察器检查主控窗口中的返回画面，不使用本地光标位置作为终点。每次等待上一条反馈后再移动，测量单次定位及停下时的响应。`pointer-network` 使用与 `network` 相同的 10 ms 单向延迟、0.5% 随机丢包和 60 Mbit/s 限速。独立运行 `./dev tests/perf.sh --source` 检查测试应用。

`pointer-outage` 在指定的一次移动前中断环回链路 500 ms，检查远端在恢复后仍能收到最后的位置，单独记录这次输入到画面变化的耗时。两种主控都只为最后一个位置安排补发，约在 20、100、550 ms 时各尝试一次。新位置会替换旧位置，按钮、带位置的滚轮和重置输入会取消待发的移动。被控端按位置序号去重。持续断网或连续丢失全部副本仍可能导致位置不同步。

## Firefox 主控

```sh
./dev playwright install firefox
./dev env BIN=target/release xvfb-run -a -s '-screen 0 800x600x24' python -u tests/firefox.py
./dev env BIN=target/release xvfb-run -a -s '-screen 0 800x600x24' python -u tests/firefox.py --relay
./dev env SAMPLES=120 tests/perf.sh --cpu --firefox
./dev env SAMPLES=120 tests/perf.sh --cpu --firefox --headed
```

使用 Playwright 对应的 Linux Firefox，独立浏览器配置不加载 WebRTC H.264 插件。测试通过页面注册、登录和登记，用 VP8 检查远端画面、键鼠、路径、2 MiB 文件收发和文本框发送中文。额外的性能测试分别记录视频帧回调的时刻、实际窗口中的变色和帧率。两种浏览器的窗口测试均按测试色块定位视频上边缘，避免标题栏高度影响画质对比。会话菜单的异步剪贴板读写在 Chromium 中授权验证。两款浏览器均实测了[从独立系统剪贴板粘贴文字、PNG 和文件](#浏览器系统剪贴板)。

## 重复实验

`tests/benchmarks.sh` 串行启动容器，默认三轮，每组每轮 160 次或自定义次数。每轮自动保留原始记录、分位数和本地日志。用新的 `RESULTS` 目录名隔离不同批次，防止上一次实验的记录参与汇总。日志仅用于本地排查。

```sh
SAMPLES=160 REPEATS=3 tests/benchmarks.sh cpu
SAMPLES=160 REPEATS=3 tests/benchmarks.sh nvenc relay stages
RAYDESK_RENDER_NODE=/dev/dri/renderD129 SAMPLES=160 REPEATS=3 tests/benchmarks.sh vaapi
SAMPLES=160 REPEATS=3 tests/benchmarks.sh firefox
SAMPLES=160 REPEATS=3 tests/benchmarks.sh network limited transfer
REPEATS=1 tests/benchmarks.sh idle
./dev python tests/results.py target/qa/benchmarks
```

`nvenc`、`relay`、`stages`、`network`、`limited`、`transfer` 和 `idle` 使用 NVIDIA 容器运行时。网络组分别使用上文的 60 和 12 Mbit/s 条件，并发文件组使用 20 Mbit/s 条件。默认输出目录为 `target/qa/benchmarks`。汇总工具按场景核对编码器、尺寸、路径、带宽等条件，将多轮输入样本合并后排序，取最接近 `(样本数-1)×分位` 的下标，恰好居中时向上取整。帧率报告各轮最小值和最大值。资源用量取各轮中位数。独立帧率实验和分段实验不混合计算。

完成测量后，可以在容器内生成离线交互报告。打开输出的 HTML，按主控端筛选或搜索编码器、桌面及测试场景。生成的单个文件包含汇总结果和本地脚本，不需要服务器。

```sh
./dev python tests/results.py target/qa/benchmarks
./dev python tests/report.py target/qa/benchmarks/combined.json target/qa/report.html
```

## 主控显示服务器阻塞

```sh
./dev gpu env SAMPLES=110 FPS=120 MBPS=30 MAX_P95_MS=95 tests/perf.sh --native --stages --slow-display
```

这里仅在主控测试专用的 Xvfb 上周期性独占显示服务器 13 毫秒，随后释放至少 0.5 毫秒。被控桌面独立运行，目标为 120 fps。测试同时观察远端按键序号和主控显示序号。X11 请求和观察器本身也会等待显示服务器，因此分段时间包含这部分等待，不能推算实际显示器扫描时间。该实验专门检查画面更新持续堆积时是否还可操作，单独记录。

## 测试应用重绘

```sh
./dev tests/perf.sh --source
./dev gpu env SAMPLES=40 FPS=120 MBPS=30 tests/perf.sh --native --stages --slow-source
```

`--stages` 在测试应用收到每个按键时使用单调时钟记录时间，不记录键值。`toApp` 统计按键发出到测试应用收键，`redraw` 统计收键到测试桌面像素可见。两者之和即 `toHost`。测试动画在每次重绘后等待 X 服务器处理完成，避免绘图请求无限排队。应用的绘图与调度压力仍包含在延迟中。默认每帧绘制一遍背景，`--slow-source` 改为重复绘制 32 遍。`--source` 则只测测试应用，在独立虚拟显示器被阻塞再释放后验证能及时响应。

## 离线服务包

```sh
deploy/bundle.sh
BIN=target/release tests/services.sh
```

在开发镜像、Rust 依赖和主控二进制就绪后执行。`deploy/bundle.sh` 每次先用当前源码构建服务镜像，按工作区版本标记镜像，再将 `docker image save` 的输出交给 Linux 打包容器。离线包只包含指定的镜像、配置模板、初始化脚本、说明和组件声明。自动检查标签、架构、非 root 用户、归档文件及初始化权限。`tests/services.sh` 在临时目录解包，加载归档镜像，在隔离的 Compose 项目中用包内的配方复测 HTTPS、WSS、中继和重启后的持久化。重启后还要通过 HTTPS 获取网页主控的每个文件，与工作区版本逐字节比对。验证结束时只清理这次生成的临时目录、项目及其卷。

## 大屏与不同呈现尺寸

```sh
./dev gpu env VIDEO_SIZE=2560x1440 SAMPLES=90 tests/perf.sh --native --stages
./dev gpu env VIDEO_SIZE=3840x2160 SAMPLES=90 tests/perf.sh --native --stages
./dev gpu env VIDEO_SIZE=3840x2160 SAMPLES=90 tests/perf.sh --native --scaled --stages
./dev gpu env VIDEO_SIZE=3840x2160 SAMPLES=90 tests/perf.sh --headed
./dev gpu env VIDEO_SIZE=3840x2160 SOURCE_HZ=60 SAMPLES=90 tests/perf.sh --native --stages
SAMPLES=90 REPEATS=3 tests/benchmarks.sh large
SAMPLES=90 REPEATS=3 tests/benchmarks.sh window
```

`VIDEO_SIZE` 可选 1920×1080、2560×1440 和 3840×2160，使用小写 `x` 分隔宽高。默认以 60 fps、最高 30 Mbit/s 发送原始桌面分辨率。图案中的窗口和背景图块随屏幕面积增加。去除顶端 160 行标记后，在剩余整幅图像上比较亮度。`--scaled` 在原生主控上以一半宽高显示，4K 对应 1920×1080。

`--window` 使用 GPUI 的初始窗口 1040×712，视频区域为 1040×585。比较画质时先还原滚动位置，按完整画面缩放参考图，再裁去标记所在的行，保留非整数比例下的像素对齐。测试组 `window` 分别用 NVENC 和轻量版 OpenH264 编码，包含 1080p 和 4K 两种源。

`SOURCE_HZ` 可选 60、120、240，指定测试桌面尝试重绘的频率，滚动速度始终为每秒 480 像素。默认值取决于目标帧率，60 fps 及以下使用 120 Hz，更高帧率使用 240 Hz。X 服务器繁忙时源端可能跳过重绘。同一目标帧率下，60 Hz 源与 120 Hz 源的结果分开报告。可用 `FIRST_ROUND=2 REPEATS=3` 只运行第 2 和第 3 轮。

在 `--stages` 窗口测试中，`sourceFps` 在 X 服务器处理完一次动画重绘后计数，`distinctFps` 只计算主控端窗口里的格雷码变化。两者使用相同的观测时间段，首尾可能差一帧。单独响应按键和补发同一画面都不增加动画计数。

窗口模式另报 `inputOnlyFrames`，记录格雷码没变、按键序号变化且与预期色块匹配的次数。`visibleFps` 将这些更新和动画变化相加后除以测量秒数。两项都按观察器实际读到的画面计算。汇总表的 `fps` 仍只使用动画变化。

## 原生 Wayland 动态桌面

```sh
./dev xvfb-run -a -s "-screen 0 1280x900x24" dbus-run-session -- tests/wayland.sh --capture
./dev gpu env SAMPLES=100 tests/perf.sh --sway --native --stages
./dev gpu env SAMPLES=100 tests/perf.sh --sway --headed --stages
SAMPLES=100 REPEATS=3 tests/benchmarks.sh sway
```

`--capture` 检查通用 BGRA 布局是否直接引用共享内存，以及保存的旧帧能否在下一次采集和关闭会话后保持原样。静止桌面应暂停重复截图，仅移动指针就能得到新画面。单击与按键分别触发两次不同的应用重绘。该用例随 `tests/linux.sh` 运行。

该组在独立的 Xvfb 中运行嵌套 Sway，使用 Pixman 合成并禁用 XWayland。原生 GTK 测试程序与 Raydesk 被控端都只连接 Wayland。两者复用了 X11 组预先生成的背景图和相同的标记规则。默认测试频率为 60 Hz。主控在另一个 Xvfb 中，按键和回显仍在主控的实际窗口观测。日志须确认使用了 wlroots 采集接口。测试镜像中的 `python3-gi-cairo` 用于绘制测试图案。

外层虚拟显示和录屏的更新顺序由合成器决定。Sway 组的 `sourceFps` 统计测试程序完成绘图的次数，`toHost` 在测试程序完成按键对应的绘图时取样，`toViewer` 包含后续合成和采集时间。该分界与 X11 组不同，原始记录按桌面分别汇总。窗口回显的计时起止点相同。
