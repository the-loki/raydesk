# 验收范围

运行测试的系统为容器内的 Linux。容器不挂载宿主桌面、剪贴板、用户配置或真实文件。Windows 可交叉构建，运行效果须待实机验证。

| 公开接口 | 主要验证 | 边界 |
| --- | --- | --- |
| HTTP 和信令连接 | 身份、组织、配对、重连、撤权与中继配置 | 不代表公网部署已加固 |
| 被控端与桌面主控 | 读到的像素、接收到的输入、收发文件和剪贴板 | 虚拟桌面不覆盖全部合成器和驱动 |
| 浏览器主控 | 真实页面登录、建连、显示、操作和内容交换 | 单一浏览器不能代表其他浏览器的权限策略 |
| 媒体输入与输出 | 变动画面的帧率、编码、解码、输入反馈与资源占用 | 单机回环不含广域网抖动、硬件显示延时 |

性能目标参考 [Parsec 的延迟指南](https://support.parsec.app/hc/en-us/articles/32381352822804-Troubleshooting-Lag-Latency-and-Quality-Issues) 和[帧间隔测试条件](https://parsec.app/blog/steam-in-home-streaming-latency-test-versus-parsec-7884144b29f1)。首轮以 1920×1080、60 fps、最高 30 Mbit/s 为参照，单帧编码和解码分别争取低于 15 ms。记录分位数，单独报告输入到远端图像返回的时间。分项过线不能替代同条件实机对照。

## 复测 1080p 动态桌面

先在容器执行 `./dev cargo build --release --locked --workspace`，再单独运行下列命令。结果保存在 `target/qa/`，包含每次观测的原始毫秒数、分位数和截图。默认采样 100 次，使用 `env SAMPLES=300` 放在 `tests/perf.sh` 前可延长采样。不同实验请依次运行，避免相互争抢资源。

| 运行方式 | 采样点 |
| --- | --- |
| `./dev gpu tests/perf.sh --headed` | XTest 按键到 Chromium 窗口显示变色 |
| `./dev gpu tests/perf.sh --native` | XTest 按键到 GPUI 窗口显示变色，Xvfb 上默认使用 Mesa 软件 OpenGL |
| `./dev gpu tests/perf.sh` | 页面触发键盘事件到视频帧回调读到变色，另取 WebRTC 解码与抖动缓冲统计 |
| `./dev tests/perf.sh --cpu --headed --relay` | CPU 编码、强制 TURN 转发、Chromium 窗口 |

所有模式都可以追加 `--relay` 强制使用容器内 coturn。在没有 NVIDIA 运行时的环境中，移除 `gpu` 并加 `--cpu`。在 GPU 模式中查看被控端日志确认实际的编码器。GPUI 的 `--vulkan` 选项让图形库选择默认适配器，运行日志记录实际驱动。部分 Xvfb 驱动不能正确呈现 Vulkan 窗口，测试脚本默认仅对主控禁用 Vulkan。

测试程序在独立 X11 显示器中以 120 Hz 滚动桌面图案，顶端以格雷码标记不同帧，收到 X 键后立即切换色块。被控端以 60 fps、30 Mbit/s 目标码率采集并编码。窗口测试在第二个 X11 显示器读取一行像素，统计可区分的帧和输入反馈，采样间隔至少 0.5 ms。浏览器视频帧回调的时点还会受到合成和垂直同步影响，需与窗口观测分开解读。虚拟显示器没有物理扫描输出，不能测量鼠标硬件、物理显示或公网传播延迟。
