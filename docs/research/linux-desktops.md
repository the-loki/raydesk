# Linux 桌面能共享哪些画面，谁可以控制键鼠

调研日期为 2026 年 12 月 27 日。范围限于被控端已登录的图形会话。下面把上游接口、容器实测和 Raydesk 的建议分开记录。

**建议先支持原生 X11 的有人值守共享，再逐个验证 Wayland 后端。** 被控端应分别显示“可观看”和“可控制”。组织成员收藏的机器仍须单独授予访问权限。每次共享仍需本地用户同意，除非被控端已另行启用可撤销的无人值守权限。桌面系统还可能要求再次确认。

## 桌面能力与本地确认

| 环境 | 画面 | 远程键鼠 | 首次确认与恢复 |
| --- | --- | --- | --- |
| 原生 X11 | [XGetImage] 可读取根窗口的可见内容，鼠标图像需另行处理 | 先用 [XTestQueryExtension][XTEST] 确认扩展可用，再发送移动、按键和鼠标按钮事件 | [X 服务器]通常在连接时验证客户端身份。这两个接口没有逐次共享确认或门户令牌。重连时重新检查本地会话访问权，Raydesk 自己执行授权 |
| GNOME Wayland，门户后端 51.0 | [GNOME 投屏]支持显示器、窗口和虚拟显示器 | [GNOME 远程桌面]通过 Mutter 提供 EIS 和 D-Bus 键鼠事件 | 首次由本地对话框选择共享内容和设备，长期保存由[用户勾选][GNOME 确认]。后端先尝试恢复，无法恢复时可重新弹窗 |
| KDE Plasma Wayland，门户后端 6.8.4 | [KDE 投屏]支持输出、窗口和区域。组合控制会话可能共享整个工作区 | [KDE 远程桌面]通过 KWin 提供 EIS 和 D-Bus 键鼠事件 | 无有效恢复数据且未预授权时弹窗。[用户可允许下次免问][KDE 确认]。控制会话恢复会核对设备、是否共享画面、是否开剪贴板，变化时需再次确认 |
| 使用 xdg-desktop-portal-wlr 0.9.0 的 wlroots 合成器 | [wlr 门户]提供截图与投屏。可选显示器，[窗口支持]取决于合成器的捕获协议 | 此后端没有 `RemoteDesktop`。部分合成器另有[虚拟键盘]和[虚拟指针]扩展 | [选屏器]由本地配置决定，可要求选择，也可预设输出。[保存选屏]默认关闭，启用后仅[显示器输出]有恢复数据 |

[X 服务器]: https://www.x.org/guide/communication/
[XGetImage]: https://www.x.org/docs/X11/xlib.pdf#page=172
[XTEST]: https://www.x.org/docs/Xext/xtestlib.pdf#page=4
[GNOME 投屏]: https://github.com/GNOME/xdg-desktop-portal-gnome/blob/51.0/src/screencast.c#L466-L736
[GNOME 远程桌面]: https://github.com/GNOME/xdg-desktop-portal-gnome/blob/51.0/src/remotedesktop.c#L510-L1076
[GNOME 确认]: https://github.com/GNOME/xdg-desktop-portal-gnome/blob/51.0/src/remotedesktopdialog.c#L144-L193
[KDE 投屏]: https://github.com/KDE/xdg-desktop-portal-kde/blob/v6.8.4/src/screencast.cpp#L198-L385
[KDE 远程桌面]: https://github.com/KDE/xdg-desktop-portal-kde/blob/v6.8.4/src/remotedesktop.cpp#L176-L484
[KDE 确认]: https://github.com/KDE/xdg-desktop-portal-kde/blob/v6.8.4/src/RemoteDesktopDialog.qml#L15-L35
[wlr 门户]: https://github.com/emersion/xdg-desktop-portal-wlr/blob/v0.9.0/README.md
[窗口支持]: https://github.com/emersion/xdg-desktop-portal-wlr/blob/v0.9.0/src/screencast/wlr_screencast.c#L529-L555
[虚拟键盘]: https://github.com/swaywm/wlroots/blob/master/protocol/virtual-keyboard-unstable-v1.xml
[虚拟指针]: https://github.com/swaywm/wlr-protocols/blob/master/unstable/wlr-virtual-pointer-unstable-v1.xml
[选屏器]: https://github.com/emersion/xdg-desktop-portal-wlr/blob/v0.9.0/src/screencast/chooser.c#L205-L265
[显示器输出]: https://github.com/emersion/xdg-desktop-portal-wlr/blob/v0.9.0/src/screencast/screencast.c#L668-L679
[保存选屏]: https://github.com/emersion/xdg-desktop-portal-wlr/blob/v0.9.0/src/screencast/screencast.c#L149-L174

即使环境里有 `DISPLAY`，也可能只是 [Xwayland](https://wayland.freedesktop.org/docs/book/Xwayland.html)。它是合成器的客户端，不能据此认定能读到原生 Wayland 窗口。门户后端还可[按接口分别配置](https://flatpak.github.io/xdg-desktop-portal/docs/portals.conf.html)。[Sway 1.12](https://github.com/swaywm/sway/blob/1.12/sway/server.c#L94-L143) 把直接捕获和虚拟输入列为特权接口，对带安全上下文的客户端隐藏。建议按实际会话探测能力，拒绝授权后停止请求，不自动切换其他接口。

## Wayland 如何申请和恢复权限

1. **先确认可用范围。** 从用户会话总线的 `org.freedesktop.portal.Desktop` 读取各接口的 `version`、`AvailableSourceTypes`、`AvailableCursorModes` 和 `AvailableDeviceTypes`。只有投屏接口就只提供观看。按[请求规范](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Request.html)等待每次异步请求的 `Response`，只有返回码 0 表示成功。
2. **只看画面。** 用 [ScreenCast] 按顺序调用 `CreateSession`、`SelectSources` 和 `Start`。取得 `streams` 后，通过 `OpenPipeWireRemote` 返回的文件描述符读取所选流。版本 4 起可以在 `SelectSources` 请求保存与恢复。
3. **同时控制键鼠。** 用 [RemoteDesktop] 创建会话，调用 `SelectDevices` 请求键盘和指针，将同一个会话交给 `ScreenCast.SelectSources`，最后调用 `RemoteDesktop.Start`。用同一会话调用 `ScreenCast.OpenPipeWireRemote` 取流，只启用 `devices` 中实际获准的设备。组合会话的保存与恢复参数只能交给版本 2 起的 `RemoteDesktop.SelectDevices`。
4. **核对输入与画面的对应关系。** [RemoteDesktop] 版本 2 起推荐在成功启动后用 `ConnectToEIS` 接入 libei。每个会话只连接一次，成功后禁止混用 `Notify*`。旧后端可在获准后使用 `Notify*`。按 [ScreenCast] 返回的逻辑尺寸、位置和可选的 `mapping_id` 配对输入区域，多屏或缩放时不要直接照搬视频像素坐标。无法定位时暂停绝对指针控制。
5. **恢复失败就回到本地确认。** [ScreenCast] 和 [RemoteDesktop] 的 `persist_mode` 默认为 0。1 仅在应用运行期间有效，2 请求持续到撤销。只有 `Start` 返回 `restore_token` 才能保存。按一次性令牌处理，每次重连后保存最新返回值，缺失时清除旧值。用户撤销、显示器或窗口消失时可能需要重新选择。无人值守不能承诺跨注销、登录界面或锁屏仍可用。

[ScreenCast]: https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.ScreenCast.html
[RemoteDesktop]: https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.RemoteDesktop.html

建议临时令牌仅存内存，长期令牌仅存被控端当前用户的受保护存储中，两者都不发给服务器或主控端。关闭无人值守时清除保存的授权。用户停止共享或收到 [Session.Closed](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Session.html) 时，立即停止发送画面、拒绝后续输入、关闭流和会话。

## Linux 容器实测

以下为系统接口测试。容器没有挂载宿主桌面、输入设备或图形设备。每次测试只操作容器内自建的 800×600 虚拟桌面。Wayland 使用独立用户、会话总线和 Pixman 软件渲染。

| 测试环境 | 操作与结果 |
| --- | --- |
| Debian 13，[Xvfb](https://www.x.org/releases/X11R7.6/doc/xorg-docs/ReleaseNotes.pdf#page=4) 21.1.16 | 用 `xsetroot` 换两次背景，[xwd](https://manpages.debian.org/trixie/x11-apps/xwd.1.en.html) 读取根窗口，首像素依次为预期的 `#f02020`、`#20f020`。[xdotool](https://github.com/jordansissel/xdotool) 发送键鼠动作，[xev](https://manpages.debian.org/trixie/x11-utils/xev.1.en.html) 收到移动、左键按下与释放、字母 a 按下与释放 |
| Debian 13，Sway 1.10.1，wlroots 0.18.2 | 纯无头模式下，[grim](https://manpages.debian.org/trixie/grim/grim.1.en.html) 抓到测试窗口出现前后的两张不同图像。[wev](https://manpages.debian.org/trixie/wev/wev.1.en.html) 收到 [wtype](https://manpages.debian.org/trixie/wtype/wtype.1.en.html) 的按键，未收到 [wlrctl](https://manpages.debian.org/trixie/wlrctl/wlrctl.1.en.html) 单次调用发出的左键点击。在 Xvfb 中嵌套 Sway 后，Wayland 窗口收到指针位移、左键按放和字母 a 按放。此处使用合成器扩展 |
| 同上，门户 1.20.3，wlr 后端 0.7.1 | 门户提供 `ScreenCast`，没有 `RemoteDesktop`。缺少选屏工具时[自动选择输出](https://github.com/emersion/xdg-desktop-portal-wlr/blob/v0.7.1/src/screencast/wlr_screencast.c#L474-L510)。无头和嵌套模式均在 `Start` 返回 2，后端报告[未取得有效捕获格式](https://github.com/emersion/xdg-desktop-portal-wlr/blob/v0.7.1/src/screencast/screencast.c#L177-L190) |
| Debian 测试版软件包，Sway 1.12，wlroots 0.20.2，门户 1.22.1，wlr 后端 0.8.5，PipeWire 1.6.12 | 无头模式下使用[新版捕获协议](https://github.com/emersion/xdg-desktop-portal-wlr/blob/v0.8.5/src/screencast/wlr_screencast.c#L520-L545)。缺少选屏工具时 `SelectSources` 返回 1。在容器中模拟选中唯一输出后，`OpenPipeWireRemote` 返回连接，GStreamer 指定 `video/x-raw` 后读取到一帧 1,920,000 字节的 BGRx 画面。没有 `RemoteDesktop` |

**还验证了两种保存策略。** 最后一组默认配置下，请求长期保存未得到令牌。仅在测试环境让[后端允许临时保存](https://github.com/emersion/xdg-desktop-portal-wlr/blob/v0.8.5/src/screencast/screencast.c#L154-L170)后，同一总线连接两次创建会话，第二次提交上次返回的令牌，选屏器共调用一次。两次返回的字符串相同。[门户 1.22.1 的实现](https://github.com/flatpak/xdg-desktop-portal/blob/1.22.1/src/xdp-session-persistence.c#L179-L298)会消费旧记录并可用相同的值保存新记录，客户端不应靠字符串变化判断恢复是否成功。

**选屏行为有版本差异。** [0.9.0 手册](https://github.com/emersion/xdg-desktop-portal-wlr/blob/v0.9.0/xdg-desktop-portal-wlr.5.scd#L57-L65)仍说默认找不到工具时会自动选屏，[同版源码][选屏器]在候选工具全部失败后返回失败。两种结果都要处理，不能把没有弹窗视为用户同意。

## 仍需验证

可按[门户上游测试方法](https://flatpak.github.io/xdg-desktop-portal/docs/testing.html)在 Linux 容器内模拟拒绝、只授予部分设备、恢复失败和会话被关闭。上述 GNOME 和 KDE 结论来自上游源码，尚未实测其本地授权窗口、撤销、跨进程恢复或多屏缩放。也未验证实体显卡、硬件编码、登录或锁屏控制、端到端延迟和 Raydesk 客户端本身。宣称某个桌面可用前，应逐项验证首帧、授权内输入、拒绝后停止和撤销后无法重连。
