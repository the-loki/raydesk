# Raydesk 代码库、UI 表面、GPUI 0.3.0 窗口/浮窗能力与测试契约全量技术盘点

> **盘点范围**：`GLOSSARY.md`、`docs/`（含 `conventions.md`、`start.md`、`trust.md`、`adr/0001..0003`）、`web/`、`crates/{desktop,client,server,shared}/`、`Cargo.lock` 及 `gpui 0.3.0` / `gpui_platform_linux 0.3.0` / `gpui_platform_windows 0.3.0` 底层源码、`tests/` 全量脚本。
> **核心目标**：为从零重塑 Raydesk 全端 UX（包含精致浮窗形态、会话悬浮胶囊 HUD、被控端本机共享悬浮条/来访授权卡片、Web 与 GPUI 跨端统一设计系统）提供 100% 精确的技术边界、底层能力矩阵与 E2E 测试迁移契约。

---

## 1. 领域模型、工程规范与架构红线（不可破坏的契约）

### 1.1 标准领域术语（`GLOSSARY.md`）
所有新增与重设计的界面文案、状态提示、代码命名必须严格对齐以下受控词汇：

| 术语 | 定义与界面约束 | 禁用词 / 注意事项 |
| --- | --- | --- |
| **账号** | 个人登录身份；一个账号可参加多个**组织** | 密码修改会吊销该账号全端登录会话与活动控制连接，但不影响已登记设备凭据 |
| **组织** | 共同管理一组**被控机**的成员范围；角色仅分 `owner`（所有者）与 `member`（成员） | 所有者可添加/重命名/忘记设备、邀请/移除成员；成员可查看设备并发起连接 |
| **被控机** | 登记在一个**组织**中的机器，离线亦保留在设备列表 | 凭据持久化在 `~/.config/raydesk/machine.json`（Linux）或 `%APPDATA%\raydesk\machine.json`（Windows），权限须为 `0600` |
| **主控端** | 成员用来查看画面、输入和交换文件的桌面应用（`raydesk`）或浏览器（`web/`） | 两种主控端共用同一套服务端 API 与 WebRTC 数据面 |
| **配对码** | 所有者在指定**组织**下签发、供一台**被控机**首次登记的一次性凭证（10 分钟有效） | **严禁使用「设备密码」** |
| **控制会话** | 一名成员通过**主控端**连接一台**被控机**的临时授权；断开后仍保留设备登记 | **单会话互斥**：同一台被控机同一时刻只接受 1 个活动控制会话 |
| **无人值守** | 由**被控机**本地用户明确启用、允许已获组织授权成员免逐次确认的工作方式 | 桌面端 GUI 的无人值守开关**仅对当次共享有效**，停止共享后必须自动复位为 `false` |
| **收件箱** | 本机供接收传入文件的专用目录（默认 `~/Downloads/Raydesk` 或 `~/Raydesk`） | 发送方只能提供纯文件名；主控端主动列出/下载的范围严格限于远端收件箱普通文件 |

### 1.2 源码文本规范（`docs/conventions.md`）
- **铁律**：代码注释、日志、错误提示与测试名称必须**直接描述行为本身**，**严禁引用任何文档、ADR、Issue 或 PR 编号**（禁止出现 `See docs/...`、`ADR-0002`、`Fixes #42`、`issue_42_...`）。
- Commit message 与 PR 描述可以引用 Issue（如 `Fixes #42`）。

### 1.3 核心传输与安全红线（`docs/adr/0001..0003` & `docs/trust.md`）
1. **信令即会话生命周期（ADR 0001）**：
   - 控制面信令 WebSocket（`/api/host` 与 `/api/control/{device}`）不仅负责 SDP/ICE 交换，还承担**约每秒一次的实时权限复查**。
   - 移除组织成员、忘记设备、被控端解除配对、主控账号修改密码或信令断开，都会在约 1 秒内强制终止媒体、键鼠与文件传输。UX 重设计不得引入绕过信令保活的“断线静默保持控制”逻辑。
   - 未获批准前的挂起授权请求最多等待 **60 秒**（`crates/server/src/signal.rs:205`），超时自动关闭。
2. **统一 WebRTC 媒体与双通道/四通道分工（ADR 0002 & 0003）**：
   - 视频轨道：H.264（优先，支持 NVENC/VA-API/x264/OpenH264 编码，原生主控支持 NVDEC/FFmpeg/OpenH264 零额外显示延迟解码；Linux 常规版被控端对无 H.264 浏览器如 Firefox 自动回退 `libvpx` VP8）。支持动态码率（`Rate`）与低码率自适应半分辨率缩放（`PictureScale`，短边 ≥ 540px 时可临时宽高减半，坐标仍按整屏 `0..=65535` 归一化映射）。
   - 数据通道（DataChannels）：
     - `control`（有序可靠）：按键、鼠标按键、滚轮、焦点失焦 `reset`。
     - `pointer`（无序不可靠，Web `maxRetransmits: 0` / 原生 `maxPacketLifeTime: 35ms`）：高频鼠标移动 `move`（含 `orderedMotion` 下的 `order` 锚点）、有序输入的快速冗余副本 `{order, input}`、十进制序号 ACK，以及浏览器画面停顿恢复请求 `{"type":"refresh"}`。
     - `files`（有序可靠，16 KiB 分块）：文件上传 `send`、收件箱列表 `list`、下载 `get`、剪贴板推送/拉取 `text`/`png`/`copy`（最多 32 个文件），带 `sync`/`written` 应用层流控防止浏览器大文件写入爆内存。
     - `repair-v1`（仅原生主控，无序，`maxPacketLifeTime: 40ms`）：NACK 后 5 秒窗口内每 16 个 RTP 包发送 1 个异或冗余修复块；同时原生主控在协商 `inputFeedback=1` 后通过 SRTCP 复合报文附带 `RDSK` APP 包在文件传输拥塞 SCTP 时补发延迟键鼠输入。
3. **Web 严格安全头与 CSP 边界（`crates/server/src/lib.rs:430-467`）**：
   - 服务端强制校验 `Host` 与 `Origin` 头（非回环地址强制要求 `RAYDESK_ORIGIN=https://...` 并自动附加 `Secure` Cookie，`SameSite=Strict; HttpOnly; Max-Age=86400`）。
   - **关键前端约束 — CSP 头**：
     ```text
     default-src 'self'; connect-src 'self'; img-src 'self' blob:; media-src 'self' blob:; frame-ancestors 'none'; base-uri 'none'; form-action 'self'; object-src 'none'
     ```
     - **严禁内联 `<script>`、内联 `<style>` 标签以及任何 HTML/JS 内联 `style="..."` 属性（包括 `element.style.foo = ...`！）**——因为未开启 `'unsafe-inline'`，任何内联样式操作都会被浏览器 CSP 拦截并触发测试中的 `console`/`pageerror` 告警！所有动态视觉状态必须通过 CSS class、HTML 属性（如 `hidden`、`data-*`、`aria-*`）或 SVG 属性驱动（若确需 CSS 变量动态坐标，须评估 CSP `style-src 'self'` 或使用 `<canvas>` / SVG 属性，切勿盲目写 `el.style.*`）。
     - **严禁 `data:` URI 图片或外部字体/CDN**（`img-src` 仅允许 `'self'` 和 `blob:`）。所有新增图标/插画/JS/CSS 模块若放入 `web/`，**必须同步在 `crates/server/src/web.rs` 注册静态路由**（`tests/browser.py:verify_assets` 会遍历 `web/` 目录下所有文件并逐一请求校验字节一致性！）。

---

## 2. 服务端 HTTP / WebSocket API 与数据模型清单

### 2.1 共享数据结构（`crates/shared/src/lib.rs`）
- `Profile`: `{ id: i64, name: String, orgs: Vec<Org> }`
- `Org`: `{ id: i64, name: String, role: "owner" | "member", devices: Vec<Device>, members: Vec<Member> }`
  - **注意**：`crates/server/src/lib.rs:309` 中**仅当 `org.role == "owner"` 时才填充 `org.members` 列表**；普通 `member` 收到的 `org.members` 为空数组 `[]`！UI 设计在普通成员视角下不能假设能拿到完整成员名单。
- `Device`: `{ id: i64, name: String, online: bool }`
- `Member`: `{ id: i64, name: String, role: "owner" | "member" }`
- `Enrollment`: `{ id: i64, token: String, organization: String }`

### 2.2 全量服务端路由表（`crates/server/src/{lib,orgs,signal,web}.rs`）

| 方法 & 路径 | 鉴权 | 请求体 / 参数 | 响应 | 业务规则与限制 |
| --- | --- | --- | --- | --- |
| `POST /api/register` | 无（可选 `signupKey`） | `{ name, password, signupKey? }` | `200 {"id"}` + `Set-Cookie: raydesk=...` | 账号名 3–32 字符（字母/数字/汉字/`._-`）；密码 12–256 字符/字节；自动创建默认组织 `"{name} 的设备"`；同一账号每分钟限流 8 次、全局 Argon2 并发信号量 4 |
| `POST /api/login` | 无 | `{ name, password }` | `200 {"id"}` + `Set-Cookie` | 错误统一返回 `401`（前端映射为 `"用户名或密码不正确"`） |
| `POST /api/password` | Cookie | `{ currentPassword, newPassword }` | `204` + 清空 Cookie | 新旧密码不能相同；成功后**删除该账号全部 `sessions`**，所有在线主控端在 1s 内掉线 |
| `POST /api/logout` | Cookie | `{}` | `204` + 清空 Cookie | 仅吊销当前 Cookie 会话 |
| `GET /api/session` | 可选 Cookie | — | 未登录 `204`；已登录 `200 Profile` | Web 与 GPUI 主控端轮询入口（Web 每 2s、GPUI 每 3s） |
| `GET /api/me` | Cookie | — | `200 Profile` 或 `401` | 严格鉴权版 Profile 读取 |
| `POST /api/orgs` | Cookie | `{ name }` | `200 {"id": org_id}` | 名称 1–64 可见字符 |
| `POST /api/orgs/{org}/invites` | Owner Cookie | `{}` | `200 {"code", "expires"}` | 一次性邀请码，有效期 600s（10 分钟） |
| `POST /api/join` | Cookie | `{ code }` | `200 {"id": org_id}` | 消费邀请码成为 `member`；重复加入返回 `409` |
| `DELETE /api/orgs/{org}/members/{user}` | Owner Cookie | — | `204` | 仅可移除 `member`（不可移除 `owner`）；被移除成员的活动会话在 ~1s 内强制断开 |
| `POST /api/orgs/{org}/pairings` | Owner Cookie | `{}` | `200 {"code", "expires"}` | 一次性配对码，有效期 600s（10 分钟） |
| `POST /api/pair` | 配对码 | `{ name, code }` | `200 Enrollment` | 被控机首次登记，签发持久化 `Bearer` 设备 token |
| `POST /api/devices/{id}` | Owner Cookie | `{ name }` | `204` | 重命名被控机（1–64 可见字符） |
| `DELETE /api/devices/{id}` | Owner Cookie | — | `204` | 忘记设备，立即失效凭据并切断当前会话 |
| `DELETE /api/host` | `Bearer <device_token>` | — | `204` | 被控机主动解除配对，从组织删除自身记录 |
| `GET /api/host` (WS) | `Bearer <device_token>` | 信令帧（上限 64 KiB） | `{"type":"ready"}` → `{"type":"request","user"}` | 被控端发送 `{"type":"accept"}` 后服务端向两端下发 `{"type":"start","iceServers":[...],"relay":bool}` 并转发 `offer`/`answer`/`candidate`（最多 256 条信令消息，15s 心跳超时） |
| `GET /api/control/{device}` (WS) | Cookie | 信令帧（上限 64 KiB） | `404 设备离线` / `409 已有成员正在使用这台设备` / `403 无权限` | 消费当前被控机的单次挂起槽位（支持 1s 窗口等待被控机上一会话刚结束重连） |

---

## 3. 现有 UI 表面与交互流全盘点

### 3.1 Web 主控端（`web/index.html`, `style.css`, `app.js`, `session.js`, `transfer.js`）
当前采用**单页三视图互斥架构**（通过 `[hidden]` 切换 3 个顶层 `<main>`）+ **2 个原生模态 `<dialog>`** + **1 个底部固定 `#toast`**：

1. **登录 / 注册视图（`main#entry`）**：
   - 左右分栏（左 49% 深蓝渐变品牌插画区 `.brand`，`<800px` 移动端隐藏；右侧居中表单 `form#auth`，宽 `374px`）。
   - 支持「登录 Raydesk」与「创建 Raydesk 账号」原位切换（`#switch-auth`），注册态展开 `#signup-label`（注册码输入框）。
2. **工作台视图（`main#desk`）**：
   - 左侧边栏 `.sidebar`（宽 `262px`，移动端变为顶部折叠栏）：Logo、当前组织下拉框 `select#org`、双导航按钮（`#devices-tab`「我的设备」/ `#org-tab`「组织管理」，带 `aria-pressed`）、底部账号首字母头像 `#avatar` + 用户名 `#account` + 「修改密码」`#change-password` + 「退出登录」`#logout`。
   - **子视图 A：我的设备（`section#fleet`）**：
     - 顶栏标题 `<h1>我的设备</h1>` + 所有者可见的 `#pair`（`+ 添加设备`）。
     - 空状态 `#empty`（插画 + 区分所有者/普通成员的引导文案）。
     - 设备卡片网格 `#devices`（自适应列宽 `minmax(370px, 1fr)`）：每张 `article.machine[.online]` 含纯 CSS 绘制的显示器图标 `.monitor`、设备名 `<h2>`、绿/灰圆点在线状态 `<p>`（「在线」/「离线」）、主按钮「连接」（离线时 `disabled`），以及所有者专属底栏 `.manage`（「重命名」与「忘记设备」按钮，`aria-label` 分别为 `"重命名 <name>"` 和 `"忘记 <name>"`）。
   - **子视图 B：组织管理（`section#team`）**：
     - 顶栏当前组织名称 `h1#team-title` + 所有者可见的 `#invite`「邀请成员」。
     - 成员列表卡片 `.members`：`ul#people`（首字母圆标、姓名、角色「所有者」/「成员」、所有者对普通成员可见的「移除」按钮 `aria-label="移除 <name>"`）与权限说明 `#membership`。
     - 底部操作行 `.team-actions`：`#create-org`「创建组织」、`#join-org`「加入组织」。
   - **后台静默轮询**：当已登录、`#session` 隐藏、页面可见且无打开的 `dialog[open]` 时，每 **2000 ms** 调 `GET /api/session`，JSON 变化时重绘。
3. **远程控制会话视图（`main#session`）**：
   - 常规模式下为两行布局：顶部常驻深色工具栏 `.toolbar` + 下方全黑舞台 `section#stage`。
   - `.toolbar` 内容：Logo、设备名 `#device-title`、路由与往返延迟 `#route`（如 `直连  2 ms` / `中继  18 ms`）、画质与解码统计 `#quality`（如 `1920 × 1080   60 fps   解码 1.2 ms`，每秒通过 `pc.getStats()` 更新，`<800px` 隐藏）、四个操作按钮：`#clipboard`「剪贴板」、`#files`「文件」、`#fullscreen`「全屏」/「退出全屏」、红色 `#end`「断开」。
   - **全屏悬浮机制（`#session:fullscreen`）**：进入全屏后 `.toolbar` 变为顶部绝对定位并默认 `translateY(-100%)` 隐藏，屏幕顶部中央露出 `84×10px` 半透明拉手 `button#reveal`；点击 `#reveal` 或鼠标无按键移入顶部中央 `y <= 3px && |x - innerWidth/2| < 160px` 时滑出工具栏（`.show-bar`），鼠标下移离开 `toolbar.offsetHeight + 18px` 后自动收起。
   - **舞台与右侧抽屉（`section#stage` + `aside#tools`）**：
     - `video#screen`（`object-fit: contain; cursor: crosshair; tabindex="0"`）承载画面与全部指针捕获/滚轮累计/键盘事件；连接建立期叠加居中状态文案 `p#waiting`（`等待被控端授权…` → `正在建立加密连接…` → `等待远端画面…`）。
     - 右侧覆盖式白色抽屉 `aside#tools`（宽 `374px`，关闭按钮 `#tools-close` `×`），内部切换两个子面板：
       - `#file-tools`（文件传输）：支持 `<input type="file" multiple id="upload">` 选择文件，或**直接将外部文件拖拽释放到 `#stage` 画面上**上传；下方展示「远端收件箱」列表 `ul#inbox`（文件名、大小、下载按钮 `aria-label="下载 <name>"`）与 `#reload-files`「刷新」；底部共用 `p#file-status` 与 `<progress id="progress">`。
       - `#clip-tools`（剪贴板）：`#send-clip`「发送到远端」（读取 `navigator.clipboard` PNG/文本）、`#pull-clip`「取回到本机」（支持文本、PNG、以及多文件逐一下载；若浏览器拒绝剪贴板写入则自动回填到文本框选中或触发 PNG 下载）、Firefox/HTTP 兜底的手动传递文本框 `textarea#clip-text` + `#send-text`「发送文本」。
     - **智能粘贴状态机**：焦点在 `video#screen` 时按 `Ctrl+V` / `Cmd+V` 捕获浏览器 `paste` 事件，自动推送文本/PNG/文件到远端并在完成后注入远端 `Ctrl+V`（期间任何点击、按键或失焦都会递增 `pasteId` 取消延迟粘贴，绝不误贴到其他焦点！）；在远端按过 `Ctrl+C` / `Ctrl+X` 后置 `remoteCopy = true`，后续会话内 `Ctrl+V` 直接透传给远端而不覆盖本机剪贴板，直到切出窗口失焦重置。
4. **原生 `<dialog>` 弹窗**：
   - `dialog#pairing`：复用于展示「添加设备」配对码与「邀请成员」邀请码，只读输入框 `#pair-code` + 一键复制按钮 `#copy-code`。
   - `dialog#edit`：通用参数化弹窗，复用于「创建组织」「加入组织」「重命名设备」「忘记设备」（危险红按钮 `.danger`）「移除成员」（危险红按钮）以及「修改密码」（展开 `fieldset#password-fields` 三密码框），带行内报错 `p#edit-error[role="alert"]`。

### 3.2 GPUI 原生桌面端（`crates/desktop/src/*.rs`）
当前采用**单 OS 窗口（默认 `1040×712`，最小 `800×650`）五态根视图互斥替换架构**（`Desk::render` 按优先级 `remote > sharing > dialog > devices > login` 渲染单一根视图，**没有任何浮层弹窗或多窗口**）：

1. **登录 / 注册视图（`Desk::login` in `main.rs`）**：
   - 左 46% 深蓝插画栏 + 右侧 `342px` 表单（比 Web 多一个顶部「服务器地址」输入框，默认读取 `RAYDESK_SERVER` 或 `http://127.0.0.1:9120`）。
   - **右上角固定入口按钮 `"本机共享"`（`id="host"`）**：无需登录账号即可直接进入被控机配对与共享界面。
   - 键盘支持：`Tab` / `Shift+Tab` 循环切换输入框，`Enter` 提交登录/注册。
2. **主控工作台视图（`Desk::devices` / `machines` / `members` in `management.rs`）**：
   - 左侧边栏（宽 `236px`）：品牌头、可滚动的组织切换按钮列表（`("org", i)`）、视图切换按钮 `"组织管理"` / `"返回我的设备"`（`id="manage"`）、`"本机共享"` 入口按钮（`id="host"`）、底部用户名 + `"修改密码"` + `"退出"`。
   - 右侧内容区：
     - **我的设备**：顶栏标题 + 所有者 `"添加设备"`（`id="pair-code"`）、统计副标题 `"{total} 台设备 · {online} 台在线"`、设备行卡片列表（Logo、名称、绿/灰在线状态点、所有者 `"重命名"` / `"忘记"` 按钮、`"连接"` / 离线时显示 `"重试"` 按钮）。**按 `Enter` 键可直接快捷连接唯一保存的设备或第一台在线设备！**
     - **组织管理**：顶栏 `"创建组织"` / `"加入组织"`、当前组织名与所有者 `"邀请成员"`、成员卡片列表（名称、角色、所有者可见的红色 `"移除"` 按钮）。
   - **后台静默轮询**：当不处于 `busy`、`remote` 或 `dialog` 时，每 **3000 ms** 轮询 `/api/session`（并在 Linux Wayland 下顺带驱动 `selection.dispatch()`）。
3. **全屏覆盖式对话框视图（`Dialog::render` in `management.rs`）**：
   - **当前痛点**：打开任何弹窗（配对码、邀请码、改名、忘记、建组、加组、移除成员、改密码）时，**整个窗口内容被替换为浅灰底色 + 居中 `470px` 白卡片**，丢失背后的设备列表上下文！
   - 键盘支持：`Esc` 取消/关闭，`Ctrl+C` 复制配对码/邀请码，`Tab` 切换输入框，`Enter` 提交。
4. **被控机「本机共享」视图（`Sharing::render` in `sharing.rs`）**：
   - 同样占满整个 `1040×712` 大窗口（左 40% 深蓝说明栏 + 右侧 `354px` 控制区；未共享时右上角显示 `"返回主控"`）：
     - **未登记态**（无 `machine.json`）：填写服务器地址、本机名称、一次性配对码 → `"登记本机"`。
     - **已登记待机态**：展示所属组织名、设备编号与服务器地址；三档画质上限切换按钮（`30 FPS` / 5 Mbps、`60 FPS` / 15 Mbps [默认]、`120 FPS` / 30 Mbps）；`"无人值守 已开启/已关闭"` 胶囊开关；`"开始共享"` 主按钮（支持 `Enter` 键直接启动）；`"解除配对"` 按钮（二次确认态 `confirm_remove`）。
     - **共享运行态（`active`）**：显示在线状态（`"已上线，等待连接"` / `"正在与「{user}」共享桌面"`）、画质上限提示、以及醒目红色 `"停止共享 Esc"` 按钮。
     - **来访连接确认态（`pending.is_some()`）**：调用 `w.activate_window()` 唤起主窗口，在表单内联插入 `"「{user}」请求控制本机"` + `"拒绝"`（或按 `Esc`）与 `"允许本次连接"` 双按钮。**当前痛点**：既没有独立置顶小浮窗/通知卡片，开启共享后也占着 `1040×712` 巨型窗口无法退化为精致的屏幕边缘共享状态条！
5. **远程控制会话视图（`Remote::render` in `remote.rs`）**：
   - 窗口模式下顶部常驻 `58px` 白色工具栏（Logo、设备名、状态或 `直连/中继 · {fps} FPS`、`"发送剪贴板"`、`"获取剪贴板"`、`"文件"`、`"全屏"`、浅红底 `"断开"`）。**当前痛点**：相比 Web 端缺少 RTT 毫秒数、远端分辨率与解码耗时/硬件解码器指示，也缺少发送特殊按键（如 `Ctrl+Alt+Del` / `Super`）入口。
   - 右侧内嵌式 `"文件传输"` 侧栏（宽 `292px`，展开时挤压左侧画面视口宽度！）：调用 `cx.prompt_for_paths` 原生系统文件选择器上传，或**直接从操作系统拖拽文件释放到画面（`.on_drop::<ExternalPaths>`）**上传；列出远端收件箱并一键下载到本地收件箱目录。
   - 全屏模式下顶部 `58px` 工具栏隐藏，与 Web 端完全一致的鼠标移入屏幕顶部中央 `y <= 3px, |x - center| < 160px` 唤出悬浮顶栏 `overlay`，无顶栏时状态提示以左下角深色胶囊 `bottom_4/left_4` 闪现 4 秒。
   - 断开快捷键：`Ctrl+Alt+Esc` 或 `Ctrl+Shift+F12`（GNOME 下常用后者避免被系统拦截）。

---

## 4. GPUI `0.3.0` 窗口、精致浮窗与覆盖层能力深度核查（源码级结论）

经直接核查锁定的 `gpui 0.3.0`、`gpui_platform_linux 0.3.0` 与 `gpui_platform_windows 0.3.0` 源码，Raydesk 当前只用了 GPUI 不到 15% 的窗口与表现层能力。以下是**跨平台精确能力矩阵与平台陷阱**：

### 4.1 多窗口与窗口类型矩阵（`cx.open_window` & `WindowKind`）
GPUI `0.3.0` 原生支持在同一进程内通过 `cx.open_window(WindowOptions { ... }, |w, cx| ...)` 开启、聚焦、调整大小和销毁**任意多个独立 OS 窗口**（共享同一个 `App` 状态树与 `Entity<T>` 模型，可跨窗口 `cx.notify()` 实时同步状态！）。

| `WindowKind` / 特性 | Linux X11 (`gpui_platform_linux`) | Linux Wayland (`gpui_platform_linux`) | Windows (`gpui_platform_windows`) | UX 适用场景与跨平台结论 |
| --- | --- | --- | --- | --- |
| `WindowKind::Normal` | 标准顶层窗口 | 标准 `xdg_toplevel` | 标准 `WS_EX_APPWINDOW` | 主控台（Device Hub）与独立远程会话窗口 |
| `WindowKind::Floating` | 自动设置 `WM_TRANSIENT_FOR` 指向当前焦点父窗口，WM 将其保持在父窗口之上 | `xdg_toplevel` + `toplevel.set_parent(xdg_parent)`，合成器保持在父窗口之上 | **注意**：源码中未设 `WS_EX_TOPMOST` 或 `parent_hwnd`，退化为普通窗口 | 适合有父窗口附属关系的工具小窗（Windows 如需置顶应改用 `PopUp`） |
| `WindowKind::PopUp` | **`override_redirect = 1`** + `_NET_WM_WINDOW_TYPE_NOTIFICATION`：无边框、全局置顶、精确服从屏幕 `Bounds`！但**绕过 WM 焦点与 `_NET_WM_MOVERESIZE` 拖拽** | **注意**：源码中回退为普通 `xdg_toplevel`（不置顶、无绝对屏幕坐标控制） | **`WS_EX_TOOLWINDOW \| WS_EX_TOPMOST` + `WINDOW_STYLE(0)` + `hide_dwm_border`**：完美无边框、不在任务栏占坑、全局置顶浮窗！ | **极适合 Windows & X11 的全局置顶悬浮共享条 / 来访授权卡片**；Wayland 需配合 `LayerShell` 或回退方案 |
| `WindowKind::LayerShell(LayerShellOptions)` | 仅编译于 Wayland 特性（X11 不可用） | 基于 `zwlr_layer_shell_v1`：支持 **`Layer::Overlay` / `Top`**、屏幕四边 `Anchor`、边距 `margin`、`exclusive_zone`、`KeyboardInteractivity::{None, OnDemand, Exclusive}`！<br>⚠️ **GNOME (Mutter) 不支持该协议**，返回 `Err(LayerShellNotSupportedError)`；Sway / wlroots / KDE Plasma 完美支持！ | 不可用 | Wayland 下实现屏幕顶部/角落置顶「正在共享迷你胶囊」和「来访授权浮窗」的王牌能力，调用时**必须对 `Err` 做 `WindowKind::Floating`/`Normal` 优雅降级**（兼容 GNOME）！ |
| `WindowKind::AnchoredPopup(PopupOptions)` | ❌ 返回 `Err(PopupNotSupportedError)` | ✅ 原生 `xdg_popup` + `xdg_positioner`（支持锚点对齐、屏幕边缘自动 `SLIDE`/`FLIP`/`RESIZE`、输入 grab 与动态 `reposition`） | ❌ 返回 `Err(PopupNotSupportedError)` | 菜单/Popover 在 Wayland 可出窗边界，在 X11/Windows **必须回退到窗内 `deferred(anchored()...)`** |
| `WindowKind::Dialog` | `WM_TRANSIENT_FOR` + `_NET_WM_WINDOW_TYPE_DIALOG` + `_NET_WM_STATE_MODAL` | `xdg_dialog_v1.set_modal()` + 阻塞父窗口输入 | `EnableWindow(parent, false)` + `WS_POPUP \| WS_CAPTION \| WS_EX_DLGMODALFRAME` | 原生模态子窗口（但通常窗内毛玻璃遮罩 Modal 视觉更统一精致） |

### 4.2 无边框窗口（CSD）、自定义标题栏与跨平台拖拽陷阱（必读！）
如果我们要制作**精致的无系统丑陋标题栏浮窗 / 自定义一体化标题栏**：
1. **隐藏系统标题栏的配置方式因平台而异**：
   - **Windows**：设置 `WindowOptions { titlebar: Some(TitlebarOptions { title: Some("Raydesk".into()), appears_transparent: true, .. }), .. }` 即可隐藏默认 Win32 标题栏并保留窗口阴影与圆角。
   - **Linux（X11 & Wayland）**：`TitlebarOptions::appears_transparent` 在 Linux 下被忽略！必须设置 `WindowOptions { window_decorations: Some(WindowDecorations::Client), .. }`。
     - **裸 Xvfb 兼容细节**：在无合成器的裸 X11（如部分自动化测试环境 Xvfb）中，`client_side_decorations_supported` 为 `false`，GPUI 会自动安全回退为 `Decorations::Server`。渲染代码中可通过 `matches!(w.window_decorations(), Decorations::Client { .. })` 判断是否需要自绘窗口控制按钮（最小化/最大化/关闭）及 `w.set_client_inset(px(...))` 阴影内边距！
2. **⚠️ 跨平台自定义拖拽移动窗口的源码级陷阱（双钩子法则）**：
   - 在 **Linux（X11 与 Wayland）** 上：`PlatformWindow::on_hit_test_window_control` 是**空实现 `{}`**！拖拽自定义标题栏或浮窗胶囊必须在 `on_mouse_down(MouseButton::Left, ...)` 中显式调用 **`w.start_window_move()`**（自绘边缘缩放调 `w.start_window_resize(ResizeEdge)`）。（注：X11 `WindowKind::PopUp` 因 `override_redirect=1` 不受 WM 接管，不能依赖 `_NET_WM_MOVERESIZE`）。
   - 在 **Windows** 上：`PlatformWindow::start_window_move()` 与 `start_window_resize()` 是**空实现 `{}`**（`gpui-0.3.0/src/platform.rs:1472-1479`）！Windows 完全依赖 `WM_NCHITTEST` 回调查询 GPUI 元素的 **`WindowControlArea`**！
   - **跨平台标准写法（同时兼容 Linux X11 + Wayland + Windows）**：
     ```rust
     div()
         .id("drag-region")
         .window_control_area(WindowControlArea::Drag) // Windows: 映射为 HTCAPTION 原生丝滑拖拽与贴靠
         .on_mouse_down(MouseButton::Left, |_, w, _| {
             w.start_window_move(); // Linux X11 & Wayland: 触发 _NET_WM_MOVERESIZE / xdg_toplevel._move
         })
     ```
     同理，自定义关闭/最大化/最小化按钮在 Windows 上可标记 `WindowControlArea::Close` / `Max` / `Min`（支持 Win11 悬停最大化布局菜单！）。
3. **动态窗口尺寸变形（`w.resize(size(px(w), px(h)))`）**：
   - X11、Wayland（含 `xdg_toplevel`、`xdg_popup`、`zwlr_layer_surface_v1`）与 Windows **全部实现了 `w.resize(Size<Pixels>)`**！这意味着同一个「本机共享窗口」在配对/设置态可以是 `420×520` 的精致卡片窗，点击「开始共享」后既可缩小变形为 `360×64` 的紧凑悬浮迷你胶囊窗，也可拆分为独立迷你浮窗！

### 4.3 透明、背景模糊（毛玻璃）、阴影、动画与窗内浮层原语
GPUI `0.3.0` 已内置丰富的现代 UI 原语，无需引入任何第三方 UI 组件库：
- **窗口级透明与毛玻璃（`WindowBackgroundAppearance`）**：
  - `Transparent`：X11（32-bit ARGB visual）、Wayland（`transparent: true` + 清空 opaque region）、Windows（DirectComposition）三端均支持真 Alpha 透明。*注意：在无合成器的裸 Xvfb 下透明区域底色为黑，仅应在 `Decorations::Client` 生效时启用圆角外透明阴影边距。*
  - `Blurred` / `MicaBackdrop` / `MicaAltBackdrop`：Wayland 原生实现了最新的 `ext-background-effect-v1` 与 KDE `org_kde_kwin_blur` 背景高斯模糊协议；Windows 支持 Acrylic Blur 与 Win11 Mica / MicaAlt 材质！
- **鼠标穿透区域（`w.set_input_region(Some(&[Bounds<Pixels>]))`）**：
  - **仅 Wayland 已实现**，X11 与 Windows 在 GPUI `0.3.0` 中为空操作 `{}`。因此**不要依赖整屏透明大窗 + `set_input_region` 镂空**的方案，而应使用紧凑尺寸的浮窗或窗内浮层。
- **窗内悬浮层与防溢出定位（In-Window Floating Overlays）**：
  - `deferred(child).with_priority(z)`：脱离父容器裁剪与绘制顺序，在顶层按 `priority` 叠放绘制（适合模态弹窗、Command Palette `Ctrl+K`、悬浮 HUD 抽屉、下拉菜单、Toast）。
  - `anchored()`：支持 `.position(point)` 或 `.attach(target_bounds, Anchor)`、`.offset(...)`、`.snap_to_window_with_margin(...)`，当靠近窗口边缘时自动翻转方向或贴边防裁切！
  - `.occlude()` / `.occlude_mouse()`：**极其重要**——在任何悬浮在远程画面或列表上方的胶囊按钮、抽屉、弹窗根 `Div` 上调用 `.occlude()`，即可阻断鼠标点击、悬停和滚轮事件穿透到底层远程桌面画布！
- **视觉质感与动效原语**：
  - 多层柔和阴影：`.shadow_xs()` / `.shadow_sm()` / `.shadow_md()` / `.shadow_lg()` / `.shadow_xl()` / `.shadow_2xl()` 或自定义 `.shadow(vec![BoxShadow { color, offset, blur_radius, spread_radius }])`。
  - 渐变与透明度：`bg(linear_gradient(angle, color_stop(...), color_stop(...)))`、`.opacity(f32)`、虚线边框 `.border_dashed()`、独立圆角、SVG 矢量图标着色 `svg().path("...").text_color(...)`。
  - **物理弹簧与缓动动画（`AnimationExt`）**：内置 `.with_animation(id, Animation::new(dur).with_easing(...), ...)` 与 **`.with_spring(id, SpringAnimation::new(...), ...)`**（跨目标变化保持位置与速度连续，且自动遵守系统 `reduce_motion` 无障碍设置！）。
  - **拖拽高亮反馈**：除现有的 `.on_drop::<ExternalPaths>(...)` 外，GPUI `Div` 原生提供 `.drag_over::<ExternalPaths>(|style, _, _, _| ...)`，可在用户拖入外部文件悬停在远程画面上时立即展示精致的全屏「松开以发送到远端收件箱」高亮投放区（当前代码未用，体验提升极大）！
  - **原生 AccessKit 无障碍树（`StatefulInteractiveElement`）**：GPUI `0.3.0` 已在 Linux (`accesskit_unix` / AT-SPI) 与 Windows (`accesskit_windows` / UIA) 接入 AccessKit，所有带 `.id(...)` 的元素均支持 `.role(accesskit::Role::Button)`、`.accessibility_id("...")`、`.aria_label("...")`、`.aria_selected(...)`、`.aria_expanded(...)`、`.aria_toggled(...)`。

### 4.4 🚨 Linux 零拷贝直通视频子表面对窗内浮层的硬约束（架构级必读！）
在 `crates/desktop/src/{remote,x11,wayland}.rs` 中，Raydesk 为了在 Linux 上实现 4K/120FPS 极低 CPU/GPU 开销的零拷贝视频显示，设计了**原生子窗口/子表面直通渲染路径（Direct Shared Presentation）**：
- **X11 (`x11.rs`)**：在 GPUI 主窗口内创建一个输入穿透（`SK::INPUT` 为空矩形集）的 **X11 子窗口（`child: xproto::Window`）**，解码器直接解码进 MIT-SHM 共享内存 Pixmap 并由 X Server 交换背景显示，完全绕过 `wgpu` 纹理上传！
- **Wayland (`wayland.rs`)**：在 GPUI 主 `wl_surface` 上创建一个输入穿透的 **`WlSubsurface` + `WpViewport`**（绑定 3 个 `memfd` `DisplayBuffer` 槽位），解码器直接写入 `wl_shm` 缓冲区提交给 Wayland 合成器缩放合成，完全绕过 `wgpu`！

**⚠️ 致命层级关系与设计法则**：
无论是 X11 的原生子窗口还是 Wayland 的 `WlSubsurface`，在合成器Z轴上都位于**父窗口 GPUI `wgpu` 画布的正上方**！
1. 如果在 GPUI 同一窗口内把一个**常驻可见的窗内悬浮胶囊 HUD** 直接画在视频画面矩形（`area`）内部：
   - 若 `Remote::native_rect()` 仍返回 `Some(rect)`：该 GPUI 胶囊会被 X11 视频子窗口 / Wayland `WlSubsurface` **彻底遮挡而看不见**！
   - 若因此让 `native_rect()` 永久返回 `None`：则会**永久退化回每帧 CPU→GPU `RenderImage` 纹理上传**，不仅毁掉 4K/高刷零拷贝性能，还会**直接导致 `tests/native.py`（断言 X11 子窗口存在及 `"X11 direct decode"` 日志）和 `tests/native_wayland.py`（断言 `/proc/<pid>/maps` 存在 3 个 `/memfd:raydesk-video` 及 `"Wayland direct decode"` 日志）全部失败**！
2. **安全且优雅的三种 UX 架构解法（可组合使用）**：
   - **解法 A（推荐用于默认观看态 + 悬停/快捷键唤出态）**：正如当前 `remote.rs:488-496` 对全屏 `self.overlay` 和全屏 Toast `self.message()` 所做的那样——**常规观看态下画面区域保持 100% 纯净零遮挡**（顶部窄标题栏/极简状态栏位于视频 `area` 之外，或全屏下完全收起仅留边缘触发区），此时 `native_rect()` 返回 `Some(rect)` 享受 100% 零拷贝直通解码；**仅当用户主动唤出悬浮 HUD 控制舱 / 展开悬浮文件与剪贴板抽屉 / 出现短暂 Toast 叠加在视频之上时**，`native_rect()` 返回 `None`，无缝无缝切回 `RenderImage` GPU 合成渲染浮层与阴影，收起浮层后瞬间恢复零拷贝子表面！
   - **解法 B（推荐用于侧边/边缘抽屉）**：在 Wayland 下 `o.compositor_scales() == true`，即使右侧文件面板打开调整了 `area`，`WlSubsurface` 也能通过 `WpViewport` 实时无损跟随缩放（`tests/native_wayland.py:55-68` 专门测试了打开文件面板时视频跟随缩放且不销毁 `memfd`！）；在 X11 下打开右侧面板时 `native_rect` 自动在 `self.panel && !compositor_scales` 时切换为 `RenderImage` 缩放。
   - **解法 C（推荐用于被控端「正在共享」悬浮胶囊 & 「来访连接授权」卡片）**：直接采用 **独立的 GPUI 小尺寸浮窗**（Wayland 优先尝试 `LayerShell(Layer::Overlay)` 失败回退 `Floating`/`Normal` + CSD；Windows/X11 使用 `PopUp` 或紧凑 CSD `Floating` 窗），彻底与主控窗口解耦！

---

## 5. `crates/client` 与 `crates/server` 已接线能力与轻量增强接口机会

### 5.1 已完整接线、开箱即用的底层能力清单
以下能力在 `crates/client` 与 `crates/server` 中已经 100% 实现并经过严格压力测试，UI 重设计可直接编排呈现：
- **身份与安全**：注册（含可选管理员注册码）、登录、登出、修改密码（全端踢下线）、Cookie/内存会话管理、2–3 秒会话有效性与设备状态同步。
- **多组织协作**：多组织自由切换、创建新组织、签发 10 分钟一次性成员邀请码、凭邀请码加入组织、所有者实时移除成员（即时切断活动连接）。
- **设备生命周期**：所有者签发 10 分钟一次性配对码、被控端凭配对码登记并持久化 `machine.json`、所有者在线/离线重命名设备、所有者忘记设备、被控端本机主动解除配对（含 CLI `--local` 离线清除与自动清理 Wayland 门户恢复令牌 `grants/`）。
- **本机共享与授权控制**：30/60/120 FPS 与 5/15/30（CLI 最高 100）Mbit/s 预设、当次共享级「无人值守」开关、逐次来访连接请求通知（含请求者账号名 `user`）与允许/拒绝回调、随时停止共享、断线自动退避重连（正常结束 350ms 立即重新上线待命，异常 5s 重试）。
- **远程画面与输入**：自适应窗口缩放与黑边信箱（Letterbox）精确坐标换算、远端分辨率在线热切换、全屏切换与边缘唤出、双向键盘物理扫描码映射、多键同时按下防卡键（窗口失焦自动发送 `Input::Reset` 释放所有按下键鼠）、高精度触控板像素滚动累计与标准滚轮刻度、弱网丢包 FEC 修复与输入低延迟重传/SRTCP 补发。
- **剪贴板与大文件交换**：
  - 剪贴板支持 UTF-8 文本（≤ 1 MiB）、PNG 图像（≤ 16 MiB，最大 `8192×8192` 且 ≤ 16MP）、多文件剪贴板（单次 ≤ 32 个普通文件，单文件 ≤ 8 GiB）。
  - 智能 `Ctrl+V`（本机剪贴板同步后自动在远端触发粘贴，远端内部 `Ctrl+C/X` 后保持远端本地粘贴语义，焦点变化自动取消未完成的延迟粘贴）。
  - 文件传输：支持多文件选择器上传、**外部文件直接拖放（Drag & Drop）到远程画面上传**、列出远端收件箱文件（最多 1024 项，拒绝符号链接/硬链接/非法文件名，重名自动编号 `stem (1).ext`）、从远端收件箱下载文件（单文件最高 8 GiB；Web 端 > 64 MiB 自动调用 `window.showSaveFilePicker` 流式直写磁盘）。

### 5.2 高价值、零协议破坏的轻量级后端/客户端 Hook 增强建议
在不触碰 ADR `0001`–`0003` 任何协议字节的前提下，只需极小改动（各 5–25 行 Rust 代码）即可为新 UX 解锁专业级体验：

1. **为 GPUI 主控端补齐实时会话遥测 HUD 数据（`viewer::Event::Stats`）**：
   - *现状差距*：Web 端每秒通过 `pc.getStats()` 展示 `直连/中继 + RTT ms + 分辨率 W×H + FPS + 解码 ms`；而 GPUI `viewer::Event` 目前只有 `Event::Ready { relay }` 和 `Event::Frame`，导致 GPUI 工具栏只能显示 `直连 · 60 FPS`。
   - *轻量 Hook*：`crates/client/src/viewer/video.rs:102-119` 内部**已经计算了**解码器后端名称 `decoder.backend()`（如 `"NVDEC"` / `"FFmpeg"` / `"OpenH264"`）、单帧平均解码微秒数 `decode_us` 与排队耗时 `queue_us`，且帧宽高 `(f.width, f.height)` 就在 `Captured` 上！只需在 `viewer::Event` 增加一个每秒触发一次的轻量事件（如 `Event::Stats { decoder: &'static str, decode_ms: f32, rtt_ms: Option<u32>, bitrate_kbps: u32 }`），GPUI 悬浮 HUD 胶囊就能展示媲美 Parsec 的专业实时遥测面板（连接路径、RTT、分辨率、FPS、解码器硬件加速标识、解码延迟）！
2. **文件传输细粒度进度与被控端收件提醒（`viewer::Event` & `host::HostEvent`）**：
   - *现状差距*：`viewer::Event::Progress(u8)` 只有一个百分比数字，不含当前文件名、传输方向（上传/下载）和已传字节数；同时被控端 `HostEvent` 只有 `Ready` / `Request` / `Active`，当主控端发来文件存入收件箱时，被控端 UI 没有任何提示。
   - *轻量 Hook*：在 `crates/client/src/transfer/wire.rs` 中将客户端进度扩展为携带 `{ name, transferred, total, upload: bool }`，并在服务端 `Wire::serve` 完成 `Received::File(path)` 落盘时向 `HostEvent` 发送一条 `HostEvent::FileReceived { name, size, path }`，被控端悬浮共享条即可弹出「已收到文件 `xxx.pdf` · 点击打开所在文件夹」的温暖反馈！
3. **一键「打开本机收件箱目录」能力**：
   - GPUI `0.3.0` 的 `App` / `Platform` **已内置跨平台 `cx.reveal_path(path)` 与 `cx.open_url(...)`**（Linux 自动走 XDG Activation + 文件管理器，Windows 走系统 Explorer 定位）！在 GPUI 主控端下载完成提示和被控端本机共享面板中增加「打开收件箱」按钮仅需 1 行调用。
4. **远程特殊组合键快捷注入菜单（无需改任何协议）**：
   - `crates/client/src/platform/mod.rs:251-285` 的 `keycode()` **已经完整支持** `ControlLeft`、`AltLeft`、`ShiftLeft`、`MetaLeft`（Win/Super 键）、`Delete`、`Escape`、`Tab`、`PrintScreen`、`CapsLock`、`ContextMenu`、`F1`–`F12`！
   - Web 端 `session.js` 和 GPUI 端 `remote.rs` 均可在悬浮 HUD 控制舱中直接提供一键发送 **`Ctrl+Alt+Del`**、**`Win/Super` 键**、**`Alt+Tab`**、**`PrintScreen`** 的快捷菜单（依次向 `input` 通道发送 `down: true` 与 `down: false` 即可）。同时顺手补齐 `crates/desktop/src/remote.rs:647` `key_code()` 中漏映射的 `PrintScreen` / `CapsLock` / `ContextMenu` 等本地按键。
5. **（可选）设备列表实时展示「空闲在线 vs 使用中」状态**：
   - `crates/server/src/signal.rs:14` 的内存表 `Hosts` 类型为 `HashMap<i64, Option<oneshot::Sender<Call>>>`：当设备在线待命时值为 `Some(tx)`，当已有成员正在连接或控制时 `slot.take()` 后值为 `None`！
   - 若在 `raydesk_shared::Device` 上增加 `#[serde(default)] pub busy: bool`（在 `crates/server/src/lib.rs:304` 读取 `hosts.get(&id)` 即可顺带算出，零数据库改动、向后完全兼容），主控端设备卡片即可直接区分**「在线 · 空闲」**与**「在线 · 使用中」**！

---

## 6. 全量自动化测试耦合契约清单（`tests/` 破坏性风险地图）

Raydesk 拥有一套极其严密的真实容器化 E2E 与性能基准测试套件（见 `tests/linux.sh`）。**任何 UI 重设计如果盲目删除选择器或改变默认行为而不迁移对应测试钩子，将直接导致 CI 红灯。** 以下为逐文件梳理的全部耦合点：

### 6.1 Web 主控端 DOM / ARIA / 文案 / 几何测试契约

| 耦合类别 | 具体选择器 / 角色 / 断言条件 | 依赖它的测试文件 | 重设计兼容与迁移约束 |
| --- | --- | --- | --- |
| **静态资源一致性** | 遍历 `web/` 下所有文件并断言 `GET /<name>`（`index.html` 为 `/`）响应字节与磁盘完全一致；**监听 `pageerror` 与 `console` 的 `warning`/`error` 必须为 0** | `browser.py`, `deploy.py`, `firefox.py`, `large_files.py`, `browser_paste.py` | `web/` 新增/删改任何文件必须同步更新 `crates/server/src/web.rs`；严禁触发任何 CSP warning 或未捕获异常 |
| **响应式零横向溢出** | `document.documentElement.scrollWidth <= innerWidth`（在 `360×740`、`410×880` 窄屏视口下断言！） | `organizations.py` | 新 Web UI 必须保持移动端窄屏（`360px` 宽）无水平滚动条 |
| **认证表单契约** | `button` `"注册账号"` / `"创建账号"` / `"登录"` (exact) / `"退出登录"`；`label` `"用户名"` / `"密码"` / `"注册码"` (exact)；错误文案 `"请向服务管理员索取注册码"` | `browser.py`, `organizations.py`, `deploy.py`, `portals.py`, `networks.py`, `perf.py` | 保持语义化 `<label>` 关联（或 `aria-label`）与标准按钮无障碍名称，或同步更新 `tests/browser.py:enroll` 等辅助函数 |
| **工作台与设备卡片** | `heading` `"我的设备"`、`<device.name>`（如 `"Studio Linux"` / `"绘图工作站"`）；`button` `"添加设备"` / `#pair`、`button` `"连接"` (exact, 离线时必须 `disabled`!)；所有者操作 `button` `"重命名 <device.name>"`、`"忘记 <device.name>"`；空状态 `#empty` 可见性 | `browser.py`, `organizations.py`, `consent.py`, `reconnect.py`, `deploy.py` | 设备在线前 `"连接"` 按钮必须处于 `disabled` 状态（所有测试用 `expect(connect).to_be_enabled()` 等待设备上线！） |
| **组织与账号管理** | `select#org`（`select_option(label=...)`）；`button` `"组织管理"` / `"我的设备"` / `"创建组织"` / `"加入组织"` / `"邀请成员"` / `"移除 <member.name>"` / `"修改密码"`；弹窗 `role="dialog"` 内的 `label`（`"配对码"`、`"邀请码"`、`"组织名称"`、`"设备名称"`、`"当前密码"`、`"新密码"`、`"确认新密码"`）、提交按钮（`"创建"`、`"加入"`、`"保存"`、`"忘记设备"`、`"移除成员"`、`"保存并退出"`）、错误 `role="alert"`（`"两次输入的新密码不一致"`、`"当前密码不正确"`）及 `Escape` 关闭并清空表单 | `browser.py`, `organizations.py`, `deploy.py` | 原生 `<dialog>`（或具有 `role="dialog"` 且支持 `Escape` 关闭重置的模态层）及上述 `aria-label` 极具语义价值，建议保留或集中更新 `organizations.py` |
| **会话舞台与 `<video>`** | `#session`（未连接/拒绝/断开后必须 `to_be_hidden()`！）；唯一 `<video>` 元素（测试直接用 `page.locator("video")` / `document.querySelector("video")` 读取 `videoWidth`/`videoHeight`、`srcObject`、计算 `bounding_box()` 进行点击/拖拽/Letterbox 黑边点击忽略测试/键盘聚焦与派发 `ClipboardEvent('paste')`！） | `browser.py`, `browser_paste.py`, `consent.py`, `handoff.py`, `x11.py`, `wayland.py`, `portals.py`, `reconnect.py`, `perf.py`, `firefox.py` | **核心契约**：会话页必须保留 `<video>` 元素与 `#session` 容器，断开后必须清空 `video.srcObject = null` 并隐藏 `#session`；`video` 必须可 `focus()` 且黑边区域（`object-fit: contain` 留白区）点击不误发远端坐标 |
| **会话 HUD / 工具栏** | `#route`（必须包含 `"直连"` 或 `"中继"` 文本！）；`button` `"全屏"` / `"退出全屏"`、`"文件"`、`"剪贴板"`、`"断开"` / `#end` | `browser.py`, `firefox.py`, `networks.py`, `deploy.py`, `x11.py`, `perf.py` | **全屏契约（`browser.py:495-505`）**：点击 `"全屏"` 后 `document.fullscreenElement === document.getElementById('session')`，此时 `<video>` 占满 `innerWidth × innerHeight` 且 `.toolbar` 默认隐藏到屏幕顶部之外（`bottom < 2`），鼠标移至 `(x, 1)` 顶部边缘可唤出并点击 `"退出全屏"` |
| **文件与剪贴板面板** | `button` `"关闭工具面板"`；文件上传 `label` `"发送文件"` / `#upload`；刷新 `#reload-files`；下载按钮 `button` `"下载 <filename>"`；剪贴板 `button` `"发送到远端"` / `"取回到本机"`；手动输入 `#clip-text` + `#send-text`；状态 `#file-status`（精确断言 `"已更新远端剪贴板"`、`"已复制到本机"`、`"已发送 <name>"`、`"已接收 <name>"`、`"文件已更改，请刷新列表"`，断开后必须清空！）；通知 `#toast`（精确断言 `"已发送 N 个文件到远端剪贴板"`） | `browser.py`, `browser_paste.py`, `large_files.py`, `firefox.py`, `handoff.py`, `x11.py`, `portals.py`, `perf.py` | 这些状态文案与 ID 在 8 个 E2E 测试中被密集断言，若改版为悬浮抽屉/浮窗，保留对应元素 ID / `aria-label` 与核心状态文案可实现零回归平滑演进 |

### 6.2 GPUI 原生桌面端硬编码像素坐标、颜色探针与窗口契约（高危重灾区！）

由于旧版 GPUI 界面未暴露自动化测试钩子，现有 Python 测试大量使用 **`xdotool` 硬编码窗口相对像素坐标点击** 和 **`ImageGrab.getpixel` 硬编码坐标颜色断言**！**一旦 UX 重新设计布局、尺寸、配色或拆分为多浮窗，以下位置 100% 需要同步迁移更新**：

1. **窗口查找、默认尺寸与键盘流假设**：
   - `xdotool search --onlyvisible --name Raydesk`（所有原生测试通过窗口标题 `"Raydesk"` 查找主窗口；`native_wayland.py:114` 通过查找 `width >= 1040` 的 XWayland/外层窗口定位；`perf.py:242` 在 Sway 下查找 `width == WIDTH` 的窗口）。**注意**：如果进程同时开启多个标题都叫 `"Raydesk"` 的浮窗，`splitlines()[0]` 或 `[-1]` 可能选错窗口！新设计的辅助浮窗应使用区分标题（如 `"Raydesk 共享"`）或延后按需创建。
   - 默认窗口尺寸 `1040×712`，最小尺寸 `800×650`（`native.py:276` 断言退出全屏后恢复 `1040x712`）。
   - **黄金键盘快捷流（强烈建议在新 UX 中完整保留！）**：
     - 启动应用后焦点默认在「用户名」输入框 → 输入用户名 → `Tab` 切到「密码」 → 输入密码 → `Enter` 登录（`native.py`, `native_wayland.py`, `management.py`, `reconnect.py`, `perf.py` 全部依赖此免坐标键盘登录流！）。
     - 登录后在设备列表页直接按 **`Enter`** 立即连接第一台在线（或唯一已保存）设备（`native.py`, `native_wayland.py`, `handoff.py`, `reconnect.py`, `perf.py` 全部依赖！）。
     - 弹窗内 `Ctrl+C` 复制配对码/邀请码，`Esc` 关闭弹窗（`management.py`）。
     - 被控端本机共享页：未配对时焦点在「本机名称」→ `Tab` 到「配对码」→ `Enter` 登记 → 已登记页按 `Enter` 开始共享 → 来访请求时按 `Esc` 拒绝、共享中按 `Esc` 停止共享（`sharing.py`）。
     - 会话中断开快捷键：`Ctrl+Alt+Esc` 与 `Ctrl+Shift+F12`（`native.py`, `native_wayland.py`, `handoff.py`, `x11.py`, `reconnect.py`）。
2. **硬编码窗口像素点击坐标全表（旧布局 `1040×712` 基准）**：
   - `tests/management.py`（基于 `1040×712` 主窗口）：
     - `(945, 50)`：点击「添加设备」
     - `(806, 184)`：点击第一台设备的「重命名」
     - `(885, 184)`：点击第一台设备的「忘记」
     - `(681, 413)`：点击确认弹窗中的「忘记设备」/「移除成员」确认按钮
     - `(105, 547)`：点击左侧栏「组织管理」
     - `(825, 50)`：点击组织管理顶栏「创建组织」
     - `(949, 50)`：点击组织管理顶栏「加入组织」
     - `(942, 122)`：点击「邀请成员」
     - `(950, 272)`：点击第二个成员行的「移除」
     - `(132, 668)`：点击左下角「修改密码」
     - `getpixel((79, 210))`：采样左侧深蓝品牌栏像素（`R<50, G<60, B>70`）判断是否已退回登录页！
   - `tests/sharing.py`（基于 `1040×712` 主窗口）：
     - `(946, 46)`：登录页右上角点击「本机共享」
     - `(850, 355)`：本机共享页点击 `120 FPS` 档位按钮
     - `(820, 466)`：来访连接确认态点击「允许本次连接」
     - `(842, 420)`：点击切换「无人值守」开关
     - `(734, 580)`：点击「解除配对」
     - `(735, 453)`：点击「确认解除配对」
   - `tests/native.py` / `tests/handoff.py` / `tests/reconnect.py` / `tests/perf.py`（远程会话工具栏高度 `58px` 耦合！）：
     - **工具栏高度 `58px` 硬编码**：`native.py:143-196` 将窗口设为 `800×658`（= `800×600` 视频 + `58px` 顶栏）或 `1600×1258`，并直接检查 X11 子窗口几何位置 `bounds == (0, 58, 800, 600)`！`perf.py:246` 同样将窗口设为 `WIDTH × (HEIGHT + 58)`！
     - `native.py`（`800×658` 或 `1040×712` 下）：`(655, 28)`「发送剪贴板」、`(770, 28)`「获取剪贴板」、`(862, 27)`「文件」、`(993, 305)` 下载第一个收件箱文件、`(927, 28)`「全屏」、全屏下移至 `(576, 1)` 唤出顶栏并点击 `(1038, 28)`「退出全屏」；采样 `(352, 320)` 检测远端桌面蓝/绿/红背景色，全屏采样 `(340, 12)` 检测顶栏隐藏（深蓝视频像素）与唤出（浅白顶栏像素 `R>220`）。
     - `native_wayland.py:45-53`：**通过颜色扫描定位按钮**——在截图中查找 RGB 精确等于 `[255, 233, 235]`（`0xffe9eb`，当前「断开」按钮背景色！）的像素块中心，再向左偏移 `dx = 136`（「文件」）、`dx = 223`（「获取剪贴板」）、`dx = 338`（「发送剪贴板」）点击！
     - `handoff.py:66-71`（`1572×958` 窗口下）：`(1394, 27)`「文件」、`(1525, 305)`「下载」。
     - `reconnect.py:131` & `153`：`(717, 184)` 点击第一台设备的「连接」；采样 `(400, 350)` 亮度 `> 210` 判断已断开回到浅色设备列表页！
     - `perf.py:86-90` & `261`：`WIDTH - 178, 28` 点击「文件」，`WIDTH - 47, 305` 点击「下载」；采样 `(WIDTH - 105, 178)` 蓝色按钮像素判断「连接」按钮已点亮可用！
3. **底层渲染与 CLI 日志字符串契约（严禁误删或改名！）**：
   - `RAYDESK_RENDER_LOG=1` 下 `stderr` 日志断言：
     - `"First video surface {w}x{h}"`（`remote.rs:94` → `reconnect.py:180`）
     - `"X11 shared pixmap {w}x{h}"` / `"X11 shared image {w}x{h}"`（`x11.rs:141` → `native.py:178`）
     - `"X11 direct decode {w}x{h}"`（`x11.rs:285` → `native.py:180`, `handoff.py:65`）
     - `"Wayland shared video {w}x{h}"` & `"Wayland direct decode {w}x{h}"`（`wayland.rs:171,264` → `native_wayland.py:178`）
     - `"/memfd:raydesk-video"` 映射数量：会话中精确为 `3`，断开后精确归 `0`（`native_wayland.py:140,159`）
     - `"Video decoder {backend}"` 及 `"decoded=... decode_us=... queue_us=... direct=... eligible=..."`（`viewer/video.rs:104,113` → `perf.py:282-286`）
   - 被控端与 CLI `raydesk-host` 日志/参数断言：
     - CLI 子命令与参数：`raydesk-host [--config <path>] pair --server <url> --name <name>`、`run [--unattended] [--inbox <dir>] [--fps <n>] [--mbps <n>] [--cpu]`、`unpair [--local]`。
     - `stderr` 关键字：`"已上线"`、`"输入 yes"`、`"连接结束"`、`"{codec} {backend} {w}x{h} {fps}fps"`（如 `"1152x800 120fps"` / `"1152x800 60fps"`，`sharing.py:72,85`）。

---

## 7. 面向从零重塑 UX 的核心技术机会与落地建议

1. **大胆拥抱 GPUI 多窗口与精致浮窗架构（同时兼容三端）**：
   - **主控台（Control Hub）与远程会话窗口分离（或可拆分独立窗口）**：通过 `cx.open_window` 让每个「远程控制会话」拥有独立的沉浸式窗口，主控台窗口可随时切回查看其他组织/设备或保持在后台。
   - **被控机「正在共享」迷你悬浮胶囊 & 「来访连接授权」置顶浮窗**：
     - 不再让被控端共享状态霸占 `1040×712` 巨窗！开始共享后可变形（`w.resize`）或开启一个精致紧凑的**悬浮状态胶囊窗**（展示绿点脉冲、组织/主控者名称、实时传输提示、一键「停止共享 `Esc`」）。
     - 当收到 `HostEvent::Request { user, reply }` 时，弹出聚焦醒目的**独立来访授权卡片浮窗**（Wayland 优先尝试 `WindowKind::LayerShell(Overlay)` 并在 GNOME 下自动 fallback 到 `WindowKind::Floating` + CSD；Windows 与 X11 使用 `WindowKind::PopUp` 或 CSD `Floating`），明确展示请求者身份、权限范围与倒计时，支持 `Esc` 一键拒绝。
   - **远程会话零边框画布（Zero-Chrome Canvas）+ 悬浮胶囊 HUD（Floating Pill HUD）**：
     - Web 端与 GPUI 端统一采用**默认沉浸式无干扰远程画布 + 顶部边缘轻触/快捷键唤出的精致悬浮胶囊 HUD**（取代笨重的全宽常驻工具栏！）。
     - **性能双赢**：在 GPUI Linux（X11/Wayland）下，当悬浮胶囊自动收起（或折叠为不遮挡视频 `area` 的极窄边缘指示条）时，视频画布可 **100% 占满窗口并保持 X11 SHM 子窗口 / Wayland `WlSubsurface` 零拷贝直通解码**（甚至连以前窗口模式下损失的 `58px` 顶栏空间都能彻底释放或按需配置）；当鼠标移至顶部唤出悬浮胶囊或打开悬浮文件/剪贴板面板时，`native_rect()` 自动瞬时切至 `RenderImage` 合成多层阴影与半透明卡片，收起后立即恢复零拷贝！
2. **用语义化无障碍树（AccessKit）与确定性快捷键升级原生 UI 测试策略**：
   - 在重写 GPUI 界面组件时，统一在封装的 `button` / `Field` / `Dialog` / `Tab` 辅助构造函数中挂载 GPUI `0.3.0` 原生的 `.role(...)`、`.accessibility_id("...")` 和 `.aria_label("...")`，并完整保留现有的黄金键盘导航链路（登录 `Tab`/`Enter`、设备列表 `Enter` 直连、共享 `Enter`/`Esc`、会话 `Ctrl+Alt+Esc` / `Ctrl+Shift+F12`）。
   - 在重构 GPUI 布局的同时，按本报告 **§6.2 清单** 一次性同步更新 `tests/{management,sharing,native,native_wayland,handoff,reconnect,perf}.py` 中的坐标/探针（或封装统一的测试辅助定位器），即可在彻底焕新 UI 形态的同时保持 `tests/linux.sh` 全绿通过！
