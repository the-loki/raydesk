# 文件、图片和文本的剪贴板边界

[调研 #4](https://github.com/the-loki/raydesk/issues/4) · 2026-12-27

建议把“发送到远端”和“复制到本机”做成两个明确动作。会话按方向分别授权剪贴板和文件传输，任一端缺少能力就禁用对应动作。剪贴板只交换 UTF-8 纯文本与 PNG。复制文件复用文件传输流程，用户确认后才传输文件内容。剪贴板出现文件名、路径或网址都不触发自动读取。

## 各端能做什么

| 环境 | 文本与图片 | 文件及前提 |
| --- | --- | --- |
| 浏览器主控 | 在安全上下文中用 `readText()` / `writeText()`，图片用 `read()` / `write()` 和 `ClipboardItem`。按实际类型选取 `image/png`。W3C 草案列出的基本格式还有 `text/html`，首版忽略富文本。[W3C 草案](https://www.w3.org/TR/clipboard-apis/) · [MDN](https://developer.mozilla.org/en-US/docs/Web/API/Clipboard_API) | 从用户粘贴或拖放事件中同步取得 `File`，也提供多文件选择。网页自定义格式没有通用的文件管理器粘贴语义。[DataTransfer.files](https://developer.mozilla.org/en-US/docs/Web/API/DataTransfer/files) · [Chrome 自定义格式](https://developer.chrome.com/blog/web-custom-formats-for-the-async-clipboard-api) |
| Windows 桌面 | `CF_UNICODETEXT` 在本地处理结尾 NUL 与 CRLF，位图用 `CF_DIBV5` / `CF_DIB`，与传输用的 PNG 互转。[Win32 标准格式](https://learn.microsoft.com/en-us/windows/win32/dataxchg/standard-clipboard-formats) | `CF_HDROP` 包含本机现有文件的路径，可用 `DragQueryFileW` 枚举。虚拟文件需另做 `CFSTR_FILEDESCRIPTOR` 与 `CFSTR_FILECONTENTS`，建议先只支持已落盘文件。[Windows Shell 格式](https://learn.microsoft.com/en-us/windows/win32/shell/clipboard) |
| Linux X11 | 使用显式复制的 `CLIPBOARD`，不抓取鼠标选区 `PRIMARY`。查询可用格式，文本走 GTK 文本接口，图片读取或提供纹理，按需转换 PNG。拥有剪贴板时保持事件循环运行。[ICCCM](https://xorg.freedesktop.org/archive/current/doc/xorg-docs/icccm/icccm.html) · [GTK](https://docs.gtk.org/gdk4/class.Clipboard.html) · [Qt](https://doc.qt.io/qt-6/qclipboard.html) | `text/uri-list` 是一列 URL。仅将本地文件引用作为待确认项，各文件管理器支持情况需另测。[QMimeData](https://doc.qt.io/qt-6/qmimedata.html) |
| Linux Wayland | 普通窗口在获得或保持键盘焦点时收到选择更新，丢失焦点后本次数据引用失效。设置选择需带触发事件序号。后台被控端优先申请远程桌面会话的剪贴板授权。[Wayland 核心协议](https://wayland.freedesktop.org/docs/html/apa.html) · [XDG Clipboard](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Clipboard.html) | 沙箱应用可通过 `application/vnd.portal.filetransfer` 传递本机 portal 的临时标识，在本机调用 `RetrieveFiles` 取得可访问文件。该标识不发往远端。[XDG FileTransfer](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.FileTransfer.html) |

## 手势、会话与失败处理

- **浏览器。** 部署用 HTTPS，回环地址可用于开发。Chromium 读取可能弹出权限请求，写入需授权或短暂用户激活，嵌入时还需允许相应的 Permissions Policy。Firefox 与 Safari 不支持同名的剪贴板权限查询，读取可能要求再次点击粘贴，写入依赖用户手势。先收齐数据，再让用户点击复制，避免等网络返回时手势失效。拒绝或缺少 API 时，保留原生粘贴区、可手动选中的文本和图片下载。[安全上下文](https://developer.mozilla.org/en-US/docs/Web/Security/Defenses/Secure_Contexts) · [各浏览器的权限差异](https://developer.mozilla.org/en-US/docs/Web/API/Clipboard_API#security_considerations) · [WebKit](https://webkit.org/blog/10855/async-clipboard-api/)
- **Windows。** 在目标用户的交互会话中运行剪贴板助手，检查窗口站的 `WINSTA_ACCESSCLIPBOARD` 权限。服务默认使用非交互窗口站。用有效窗口句柄短时打开剪贴板，占用时有限重试，复制所需数据后及时关闭，避免持锁等待网络。[窗口站](https://learn.microsoft.com/en-us/windows/win32/winstation/window-stations) · [访问权限](https://learn.microsoft.com/en-us/windows/win32/winstation/window-station-security-and-access-rights) · [服务隔离](https://learn.microsoft.com/en-us/windows/win32/services/interactive-services) · [OpenClipboard](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-openclipboard)
- **Wayland 被控端。** 在同一 `RemoteDesktop` 会话的 `Start` 前调用 `RequestClipboard`，仅在返回 `clipboard_enabled=true` 时启用。读取时按 MIME 类型通过 `SelectionRead` 取得文件描述符。写入时先 `SetSelection` 声明类型，收到 `SelectionTransfer` 后用对应序号调用 `SelectionWrite`，成功或失败都调用 `SelectionWriteDone`。接口缺失或授权失败时关闭本次会话的剪贴板功能，保留独立文件收发。特权协议 `ext-data-control` 不能当作普遍可用的后备。[RemoteDesktop](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.RemoteDesktop.html) · [Clipboard](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Clipboard.html) · [协议原文](https://raw.githubusercontent.com/wayland-mirror/wayland-protocols/main/staging/ext-data-control/ext-data-control-v1.xml)

## 如何复制文件并限制读写

1. **发送方确认来源。** 网页仅处理本次选中、拖入或粘贴得到的文件对象，选择器不会给网页真实路径。桌面端只允许本地选定的普通文件，保留打开的只读句柄，排除目录、链接、设备与网络路径。粘贴时显示名称、大小和目标设备再确认。对端只能接受或拒绝本次会话的传输编号，不能要求打开指定路径。[文件选择控件](https://developer.mozilla.org/en-US/docs/Web/HTML/Reference/Elements/input/file) · [剪贴板输入不可信](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getclipboarddata)
2. **限制内容。** 每次收发核对当前会话、方向、权限与有效期，限制文件数、累计字节、图片像素和解码内存。核对实际收到的长度与类型，不能只看声明的 MIME 类型。日志不记录剪贴板内容与完整路径。取消、断连、撤权或失败即停止传输并清理未完成文件。[OWASP 文件上传建议](https://cheatsheetseries.owasp.org/cheatsheets/File_Upload_Cheat_Sheet.html)
3. **接收方控制目的地。** 网页由用户点击下载，支持时也可点击另存为。桌面端在本地私有接收目录中使用本地生成的唯一文件名，远端名称只作显示。用户另存时拒绝路径分隔符、控制字符、`..`、冒号和系统保留名。Linux 可相对已打开的目录用 `openat2` 限制在目录下并禁止跟随链接，以 `O_CREAT | O_EXCL` 新建。Windows 选择受保护且无[重解析点](https://learn.microsoft.com/en-us/windows/win32/fileio/reparse-points)的目录，以 `CREATE_NEW` 新建。重名或无法确认边界时停止，避免覆盖。[网页下载](https://developer.mozilla.org/en-US/docs/Web/HTML/Reference/Elements/a#download) · [另存为](https://developer.mozilla.org/en-US/docs/Web/API/Window/showSaveFilePicker) · [openat2](https://man7.org/linux/man-pages/man2/openat2.2.html) · [open](https://man7.org/linux/man-pages/man2/open.2.html) · [Windows 文件名](https://learn.microsoft.com/en-us/windows/win32/fileio/naming-a-file) · [CreateFileW](https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-createfilew)
4. **完成后才能粘贴。** 桌面端可按用户操作将已保存的本机文件重新发布为 `CF_HDROP` 或本地文件 URI。复制保留源文件。网页只承诺提供下载入口。文本中出现类似路径的内容，始终按文本处理。

## Linux 容器实测

在 Debian 13 容器中用 Python Playwright 1.66.1 驱动 Chromium 156.0.8078.159。临时页面由容器内回环地址提供。分别用 Xvfb + xclip 0.13 和 Sway 1.10.1 无头合成器 + wl-clipboard 2.2.1 验证，Chromium 各自使用 X11 与原生 Wayland 后端。以下结果在两个环境中重复通过。

| 操作 | 观察结果 |
| --- | --- |
| 预先授予网页剪贴板读写权限，复制“测试文本”和 2 × 3 像素的 PNG | 网页能读回文字与图片尺寸。独立进程读到相同中文，图片具有 PNG 文件签名。按 Ctrl+V 收到可信粘贴事件，图片呈现为 `image.png` 文件。 |
| 通过 xclip 或 wl-copy 提供 `text/uri-list`，内容为一个本机测试文件的 URI，再按 Ctrl+V | 网页收到名为 `clip-transfer.txt` 的 `File`，9 个字节与原文件一致，纯文本字段为空。该版本的 `ClipboardItem.supports()` 对 `text/uri-list` 和 `application/octet-stream` 都返回 `false`。 |
| 用 Playwright 给文件选择控件设置同一测试文件，再点击 Blob 下载 | 控件仅显示 `C:\fakepath\clip-transfer.txt`。下载建议文件名一致，下载内容逐字节相同。 |
| 在新浏览器上下文拒绝读取权限，再由外部进程写入中文 | 网页 `readText()` 抛出 `NotAllowedError`，用户快捷键触发的粘贴事件仍带有中文。改用模拟的非回环 HTTP 来源时，`navigator.clipboard` 不存在。 |

**两条验收建议**

- 图片和普通文件都可能通过 `clipboardData.files` 出现。明确区分“粘贴图片”和“发送文件”，核对内容再按相应权限处理。只凭 `files.length` 会把截图误判为文件传输。
- 用独立进程读取系统剪贴板。Sway 下只用 Playwright 点击，网页能自行读回新文本，`wl-paste` 却读到旧内容。让按钮获得焦点，再用 `wtype` 通过合成器按下 Enter，外部进程才读到新文本。[Chromium 的 Wayland 实现](https://raw.githubusercontent.com/chromium/chromium/main/ui/ozone/platform/wayland/host/wayland_clipboard.cc)会查找键盘、鼠标或触摸事件的序号。

这些测试验证了浏览器与本地桌面的互通。尚未验证 Raydesk 跨机传输、真实桌面的 RemoteDesktop Portal 授权、文件管理器互操作、Firefox 或 Safari。Windows 仅依据文档评估。
