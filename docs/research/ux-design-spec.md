# Raydesk 跨端 UX 与视觉设计系统定稿规范（Definitive UX & Design System Specification）

> **状态**：定稿规范（供 `web-ux`、`gpui-ux` 与测试迁移直接按此落地实现）  
> **适用范围**：Web 浏览器**主控端**（`web/`）与 GPUI 原生桌面应用（`crates/desktop/`：**主控端** + **被控机**本机共享与精致浮窗）  
> **前置输入**：UX 竞品调研报告（`ux-research-report.md`）+ 代码与 GPUI `0.3.0` 能力盘点报告（`codebase-ux-audit.md`）+ 核心遥测/进度 Hook（`feat/ux-core-hooks`）  
> **铁律约束**：
> 1. 全量界面文案严格遵守 [`GLOSSARY.md`](../../GLOSSARY.md)（**账号、组织、被控机、主控端、配对码、控制会话、无人值守、收件箱**；严禁出现「设备密码」）。
> 2. 全量源码注释、日志、错误消息与测试函数名严格遵守 [`docs/conventions.md`](../../docs/conventions.md)（直接陈述行为，严禁引用文档、ADR、Issue 或 PR 编号）。
> 3. Web 端严格遵守服务端 CSP（`default-src 'self'`，无 `'unsafe-inline'`）：**零内联 `<style>`/`<script>`、零 `element.style.*` 动态赋值、零 `data:` URI 图片、零外部 CDN 请求**。
> 4. GPUI Linux 端严格保留 **X11 MIT-SHM 子窗口与 Wayland `WlSubsurface` 零拷贝直通视频解码**（`native_rect()` 状态机见 §4.3.2）。

---

## 1. 设计哲学与视觉美学定位：Obsidian Precision Studio（墨曜石精密工作室）

Raydesk 是一款实测 P50 延迟低至 **5.24 ms**、支持 **120 FPS** 硬件编解码与自托管零第三方遥测的精密远程桌面工具。全新设计系统彻底抛弃旧版「巨幅蓝色营销海报 + 刺眼大白框表单 + 挤压画面的常驻顶栏/侧边栏」，确立 **Obsidian Precision Studio** 视觉语言：

1. **暗色光学优先（Dark-First Optical Focus）**：采用微带冷蓝调的墨曜石阶梯表面（`#06080D` → `#0B0F17` → `#111827` → `#1A2333`），消除远程画面四周的白色眩光，让远端桌面内容成为唯一视觉焦点。
2. **双描边光学悬浮材质（Dual-Hairline Optical HUD Glass）**：所有悬浮于桌面或远端画面之上的胶囊 HUD、悬浮抽屉与独立浮窗，一律采用 **「内层 `1px` 半透明高光白边 + 外层 `1px` 深邃黑廓阴影」** 双描边结构——无论底层远端桌面是纯白办公文档（`#FFFFFF`）还是纯黑全屏终端（`#000000`），悬浮控件边缘始终锐利清晰。
3. **高密度工具感与等宽仪表美学**：摒弃空洞留白与装饰插画，所有动态数字（延迟 `ms`、帧率 `FPS`、分辨率、码率、**配对码**、倒计时、文件字节进度）强制使用等宽字体与 `tabular-nums`，数值刷新零宽度抖动。
4. **纯矢量线性图标（Zero Emojis）**：严禁在任何生产 UI 控件中使用系统 Emoji；全端统一采用 `1.75px` 描边粗细、`round` 端点/拐角的纯净单色 SVG 矢量图标。

---

## 2. 跨端统一设计令牌（Design Tokens — Web CSS ↔ GPUI Rust）

### 2.1 色彩令牌矩阵（全部通过 WCAG AA 4.5:1+ 文本对比度校验）

| 语义角色 | Web CSS 变量 (`web/style.css`) | GPUI Rust 常量 (`rgb` / `hsla`) | 色值 (Hex / RGBA) | 使用规范 |
| :--- | :--- | :--- | :--- | :--- |
| **视频画布光学底色** | `--bg-canvas` | `BG_CANVAS` | `#06080D` | **控制会话**舞台与黑边留白区（Letterbox）唯一背景 |
| **应用主背景** | `--bg-app` | `BG_APP` | `#0B0F17` | 主控台底层背景、左侧**组织**切换轨底色、GPUI 隐形会话顶栏底色 |
| **一级容器表面** | `--bg-surface-1` | `BG_SURFACE_1` | `#111827` | 登录卡片、**被控机**行卡片、成员表容器、待机共享卡片 |
| **二级控件/悬停表面** | `--bg-surface-2` | `BG_SURFACE_2` | `#1A2333` | 输入框底色、列表行 Hover、分段选择器底槽、次级按钮底色 |
| **三级激活/选中表面** | `--bg-surface-3` | `BG_SURFACE_3` | `#243047` | 当前激活**组织**项、命令面板选中行、按下态反馈 |
| **光学悬浮 HUD 表面** | `--bg-hud` | `BG_HUD` | `rgba(13, 18, 28, 0.88)`<br>*(GPUI 无合成器回退 `#101622`)* | 会话悬浮胶囊、文件/剪贴板悬浮抽屉、诊断微卡、GPUI 迷你共享浮条与授权浮卡（Web 叠加 `backdrop-filter: blur(14px)`） |
| **模态遮罩层** | `--bg-scrim` | `BG_SCRIM` | `rgba(4, 7, 13, 0.72)` | 模态弹窗与 `Ctrl+K` 命令面板背景遮罩 |
| **精细常规边框** | `--border-subtle` | `BORDER_SUBTLE` | `rgba(255, 255, 255, 0.08)` (`#222D40`) | 卡片外框、区域分割线 |
| **悬浮 HUD 内高光边** | `--border-hud` | `BORDER_HUD` | `rgba(255, 255, 255, 0.15)` (`#2F3D56`) | 所有浮层/浮窗的 `1px` 内描边（配合深黑外阴影构成双描边） |
| **焦点高亮环** | `--ring-focus` | `RING_FOCUS` | `#3B82F6` (`2px solid`, `offset 2px`) | 所有键盘聚焦态（严禁移除 `outline` 而不提供焦点环） |
| **主文本** | `--text-primary` | `TEXT_PRIMARY` | `#F8FAFC` | 标题、**被控机**名、输入框文本、主按钮文字（对比度 `16.2:1`） |
| **次级文本** | `--text-secondary` | `TEXT_SECONDARY` | `#94A3B8` | 状态说明、**组织**副标题、表头、快捷键标签（对比度 `6.8:1`） |
| **弱化辅助文本** | `--text-muted` | `TEXT_MUTED` | `#64748B` | 占位符、禁用按钮文案、离线辅助标记（仅用于大字或辅标，正文禁用） |
| **品牌主操作蓝** | `--accent-primary` | `ACCENT_PRIMARY` | `#2563EB`（Hover `#3B82F6`） | `连接`、`登录`、`开始共享`、`允许本次连接` 主 CTA |
| **在线 / 直连翠绿** | `--status-online` | `STATUS_ONLINE` | `#22C55E`（底纹 `rgba(34,197,94,0.14)`） | `在线 · 空闲`、ICE `直连`、正在共享呼吸圆点 |
| **占用 / 无人值守琥珀** | `--status-warning` | `STATUS_WARNING` | `#F59E0B`（底纹 `rgba(245,158,11,0.15)`） | `控制会话占用中`、**无人值守**安全护栏、TURN `中继` 标识 |
| **断开 / 危险玫瑰红** | `--status-danger` | `STATUS_DANGER` | `#E11D48`（Hover `#F43F5E`；浅底徽标 `#3B121D` / 文本 `#FDA4AF`） | `断开`、`停止共享`、`拒绝`、`忘记设备`、`移除成员` |

> **GPUI 测试色彩锚点提示**：在 GPUI 会话顶栏右侧的 `断开` 按钮上，使用独特的固定实色底色（例如 `rgb(0x4c1420)` 或 `rgb(0xe11d48)`，全界面唯一），使 `tests/native_wayland.py` 中的像素扫描定位逻辑只需替换该 RGB 常量与按钮中心偏移 `dx` 即可 100% 稳定命中。

### 2.2 字体排印、尺寸阶梯与动效令牌

- **无衬线界面字体 (`--font-sans`)**：
  `'Inter', 'Noto Sans CJK SC', 'PingFang SC', 'HarmonyOS Sans SC', 'Microsoft YaHei UI', system-ui, -apple-system, sans-serif`
  *(注：严禁加载 Google Fonts 等外部字体链接；容器镜像 `raydesk-test` 已内置 `fonts-noto-cjk`，渲染清晰稳定。)*
- **等宽遥测与凭证字体 (`--font-mono`)**：
  `'JetBrains Mono', 'Noto Sans Mono CJK SC', 'DejaVu Sans Mono', 'SF Mono', 'Consolas', monospace`
  - 所有数字、**配对码**、邀请码、延迟、帧率、字节大小必须附加 `font-variant-numeric: tabular-nums`。
- **字号梯度（收敛为 5 级）**：
  - `11px` (`0.6875rem`, 字重 `600`, 字距 `0.03em`)：胶囊状态角标、`kbd` 快捷键提示、诊断表头
  - `13px` (`0.8125rem`, 字重 `500`)：HUD 工具栏按钮、次级元数据、表格辅列
  - `14px` (`0.875rem`, 字重 `400/500`)：标准正文、表单输入框、**被控机**列表主文案
  - `16px` (`1rem`, 字重 `600`)：模态弹窗标题、侧栏分组主标题、**被控机**卡片标题
  - `20px–24px` (`1.25rem–1.5rem`, 字重 `600/700`)：工作台顶栏主标题（`20px`）、一次性**配对码**高亮串（`24px --font-mono`）
- **圆角与阴影**：
  - 按钮 / 输入框 / `kbd`：`6px` (`--radius-sm`)
  - 设备行卡片 / 信息面板：`10px` (`--radius-md`)
  - 模态弹窗 / 悬浮文件抽屉 / 来访授权浮卡：`14px` (`--radius-lg`)
  - 悬浮会话胶囊 HUD / 状态徽标：`9999px` (`--radius-pill`)
  - 双描边浮层阴影：`box-shadow: 0 0 0 1px rgba(0, 0, 0, 0.75), 0 16px 38px -6px rgba(0, 0, 0, 0.65)`
- **动效纪律**：
  - 浮层入场：`150ms cubic-bezier(0.16, 1, 0.3, 1)`（仅限 `opacity` 与 `transform`）；退场：`110ms ease-in`。
  - 全局支持 `@media (prefers-reduced-motion: reduce)`（GPUI 使用内置遵守系统无障碍设置的 `.with_animation` / `.with_spring`）。

### 2.3 纯矢量 SVG 图标集（统一 `24×24` viewBox, `1.75px` stroke, 零 Emoji）

Web 端在 `index.html` 顶部内置隐藏 `<svg hidden><symbol id="i-...">` 精灵表（或静态 `.svg` 文件并在 `crates/server/src/web.rs` 注册），GPUI 端将对应 SVG 置于编译期嵌入资源通过 `svg().path(...)` 渲染：
- 核心图标清单（18 枚）：`logo`（品牌双屏连接标志）、`monitor`（被控机）、`org`（组织图层）、`search`（搜索 / `Ctrl+K`）、`plus`（添加设备 / 新建）、`link`（直连闪电/链路）、`relay`（中继转发）、`gauge`（遥测诊断）、`keyboard`（特殊按键）、`clipboard`（剪贴板）、`folder`（文件与收件箱）、`upload`（上传）、`download`（下载）、`refresh`（刷新）、`maximize` / `minimize`（全屏 / 退出全屏）、`power`（安全断开 / 停止共享）、`shield`（来访授权与无人值守安全护栏）、`grip`（六点浮窗拖拽把手）。

---

## 3. 全局空间与精致浮窗形态总览

| 界面场景 | Web 浏览器主控端形态 | GPUI 原生桌面端形态 | 核心 UX 升级价值 |
| :--- | :--- | :--- | :--- |
| **1. 登录与注册 (`Auth`)** | 全屏深邃网格背景 + 居中 `420px` 精密登录卡 | `1040×712` 主窗深邃背景 + 居中 `420px` 登录卡 + 顶部服务器地址胶囊 + 右上角 **`本机共享`** 快捷入口 | 砍掉浪费半屏的蓝色海报，首屏聚焦凭证输入，100% 保留免坐标 `Tab`/`Enter` 登录流 |
| **2. 主控调度台 (`Hub`)** | 左侧 `240px` **组织**轨 + 右侧高密度单行**被控机**工作台（`<800px` 自适应折叠顶栏，`360px` 零横向滚动） | 左侧 `236px` **组织**轨（底部带 `本机共享` 实时状态卡）+ 右侧高密度单行**被控机**列表 | 新增 `在线 · 空闲` / `控制会话占用中` (`busy`) / `离线` 三态直读；保留 `Enter` 秒连第一台空闲设备 |
| **3. 快速命令与模态弹窗** | `Ctrl/Cmd+K` 悬浮命令面板 + 半透明暗色遮罩 `<dialog>`（配对码/邀请码/编辑/确认） | `Ctrl/Cmd+K` 窗内 `deferred` 命令面板 + 窗内 `deferred` 半透明遮罩模态卡（**不再整窗替换为空白灰屏！**） | 签发**配对码**或重命名设备时保留背后设备列表上下文，跨**组织**找机器仅需 1 秒 |
| **4. 远程控制会话 (`Session`)** | `100vw×100vh` `#06080D` 零边框画布 + **四向磁吸三态悬浮胶囊 HUD** + 右上角**非挤压悬浮文件/剪贴板抽屉** | 窗口模式 `36px` 隐形深色顶栏（全屏 `0px` 顶边唤出悬浮胶囊）+ `100%` 零拷贝视频区 + **按需 GPU 合成的右上角非挤压悬浮抽屉与诊断/按键浮卡** | 彻底消除右侧 ~300px 白侧栏对远端画面的挤压，同时在 Linux 下 100% 保住 X11 SHM / Wayland 零拷贝直通性能 |
| **5. 被控机待机配置 (`Host Setup`)** | *不适用（浏览器仅作主控端）* | 主窗内紧凑单卡片：服务器/设备名/**配对码**登记、`30/60/120 FPS` 分段开关、会话级**无人值守**琥珀色护栏、一键 `打开收件箱` | 权责边界一目了然，停止共享自动复位**无人值守** |
| **6. 被控机正在共享浮条 (`"Raydesk 共享"`)** | *不适用* | **独立无边框置顶迷你浮窗（`388×58px`）**：开始共享后主窗自动最小化/隐藏，屏幕右上浮现精致胶囊，显示状态/控制者**账号**/收件通知 + `[展开]` + `[停止共享 Esc]` | 本地用户日常办公零遮挡，被控制时状态醒目可信，0.2 秒一键切断 |
| **7. 被控机来访授权浮卡 (`"Raydesk 授权"`)** | *不适用* | **独立无边框置顶授权浮卡（`408×264px`）**：收到连接请求立即置顶弹出，展示请求者**账号**、60s 倒计时、权限清单、防回车盲批保护 + `[拒绝 Esc]` / `[允许本次连接]` | 即使主窗在后台也绝不漏接连接请求，且杜绝打字时敲回车误放行 |

---

## 4. 各核心界面与交互详细规格

### 4.1 界面一：精密工作室登录与注册（`Auth / Entry`）

- **布局结构**：
  - 视口居中单卡片（宽 `420px`，移动端 `calc(100vw - 32px)`，`padding: 28px`，`--bg-surface-1`，`1px solid --border-subtle`）。
  - **卡片头部**：Raydesk 矢量双屏图标 + 标题（登录态 `登录 Raydesk` / 注册态 `创建 Raydesk 账号`）+ 副标题 `连接并操作已授权组织内的被控机`。
  - **GPUI 专属顶栏条**：
    - 卡片上方或内部首行紧凑胶囊展示 `服务器地址` 输入框（默认 `RAYDESK_SERVER` 或 `http://127.0.0.1:9120`）。
    - 窗口右上角固定幽灵胶囊按钮 **`[本机共享]`**（`id="host"`，无需登录**账号**即可点击切换至本机配对/共享面板）。
  - **表单字段与无障碍契约**：
    - 显式关联 `<label>`：`用户名`、`密码`、以及注册态下展开的 `注册码`（占位提示 `若服务端未启用注册限制可留空`；若服务端返回需注册码错误，行内 `role="alert"` 精确提示 `请向服务管理员索取注册码`）。
    - 主提交按钮：登录态文案精确为 **`登录`**，注册态文案精确为 **`创建账号`**；下方切换按钮文案精确为 **`注册账号`**（登录态下）与 **`返回登录`**（注册态下）。
  - **GPUI 黄金键盘流（强制保留）**：启动窗口后输入焦点**默认落在 `用户名` 输入框** → 按 `Tab` 聚焦 `密码` → 按 `Enter` 直接提交登录！

### 4.2 界面二：精密主控调度台（`Control Hub` — `我的设备` & `组织管理`）

#### 4.2.1 左侧组织与全局导航轨（宽 `240px` Web / `236px` GPUI）
1. **顶部品牌与快速命令触发器**：
   - 左侧 Raydesk 标志，右侧或次行全宽搜索触发条：`[🔍 搜索被控机或命令...  Ctrl+K]`（点击唤出命令面板）。
2. **组织切换区（`组织`）**：
   - 直观展示当前**账号**所属的全部**组织**列表（每项显示组织名、当前角色微标 `所有者`、在线/总设备数如 `2/4`），一键切换。
   - **Web 测试兼容细节**：在组织轨头部保留语义化 `<select id="org" aria-label="当前组织">`（用精密暗色样式融入侧栏头部，与下方快捷组织列表双向同步），确保 `organizations.py` 的 `page.locator("#org").select_option(label=...)` 原生零改动通过！
3. **视图导航区**：
   - `我的设备`（`#devices-tab`, `aria-pressed="true|false"`）
   - `组织管理`（`#org-tab`, `aria-pressed="true|false"`）
4. **GPUI 专属「本机共享」实时状态入口卡**（位于侧栏中部偏下）：
   - 未登记态：`本机共享 · 未登记` → 点击进入配对。
   - 已登记待机态：`本机共享 · 待机中` → 点击进入共享开关。
   - 正在共享态：翠绿呼吸点 `本机共享中 · 120 FPS`（或 `正在与 alice 共享`）→ 点击聚焦/唤出置顶迷你共享浮条。
5. **底部账号栏**：
   - 首字母几何头像徽标（`#avatar`）+ **账号**名（`#account`）+ 图标/文字按钮 `修改密码`（`#change-password`）与 `退出登录`（`#logout`）。

#### 4.2.2 主工作区 A：`我的设备`（`section#fleet`）
- **顶栏**：左侧 `<h1>我的设备</h1>` + 实时统计胶囊（如 `4 台被控机 · 2 台在线空闲`）；右侧当 `org.role == "owner"` 时显示主操作按钮 **`+ 添加设备`**（Web `id="pair"`, `aria-label="添加设备"`；GPUI 文案 `"添加设备"`）。
- **高密度被控机行卡片（`article.machine`）**：
  采用**单列高密度横向行卡片**（宽屏最大舒适容器宽 `960px`，每行高 `64px`，间距 `8px`；`<640px` 窄屏自动折行确保 `360px` 零横向溢出）：
  - **左侧**：矢量显示器状态图标（在线亮蓝绿微光，离线暗灰）+ **被控机**名称 `<h2>` + 状态徽标 `<p>`（**双重编码：圆点色彩 + 明确状态词**）：
    1. `device.online && !device.busy`：翠绿圆点 + **`在线 · 空闲`**
    2. `device.online && device.busy`：琥珀圆点 + **`控制会话占用中`**
    3. `!device.online`：石板灰圆点 + **`离线`**
  - **右侧操作组**：
    - 当 `org.role == "owner"` 时：紧凑幽灵按钮 `重命名`（`aria-label="重命名 <device.name>"`）与危险幽灵按钮 `忘记设备`（Web `aria-label="忘记 <device.name>"`；GPUI 按钮 `"忘记"`）。
    - 主连接按钮 **`连接`**（精确无障碍名称 `"连接"`）：
      - 当 `device.online && !device.busy` 时：**可点击启用态**（`--accent-primary`）。
      - 当 `!device.online || device.busy` 时：**Web 端必须设置 `disabled = true`**（保持按钮文案仍为 `"连接"`，状态说明由左侧 `离线` / `控制会话占用中` 徽标承担，从而 100% 兼容所有测试的 `get_by_role("button", name="连接", exact=True)` + `expect(connect).to_be_enabled()`！）。
  - **GPUI 黄金键盘直连（强制保留）**：在设备列表页未打开弹窗时按下 **`Enter`**，立即对当前选中或第一台 `online && !busy` 的**被控机**发起**控制会话**！
- **空状态（`#empty`）**：当 `org.devices.is_empty()` 时，居中展示精密线框示意图，区分 `owner`（`当前组织尚无被控机，点击「添加设备」签发一次性配对码`）与 `member`（`当前组织尚无已登记的被控机，请联系组织所有者添加`）。

#### 4.2.3 主工作区 B：`组织管理`（`section#team`）
- **顶栏**：左侧当前组织标题 `h1#team-title` + 角色徽标（`所有者` / `成员`）；右侧操作组：`创建组织`（`#create-org`）、`加入组织`（`#join-org`），以及 `owner` 可见的主按钮 `邀请成员`（`#invite`）。
- **所有者 vs 普通成员视角严格适配**（针对服务端 `member` 视角下 `org.members == []` 的数据契约）：
  - **当 `org.role == "owner"` 时**：渲染完整高密度成员表 `ul#people`（头像首字母、账号名、`所有者` / `成员` 角色标签、以及对 `member` 行显示的红色幽灵按钮 `移除`，`aria-label="移除 <member.name>"`）。
  - **当 `org.role == "member"` 时**：**不渲染空白成员列表框**，而是渲染一张清晰的权限边界说明卡（`#membership`）：`您是「<组织名>」的成员。您可以查看并请求连接本组织内的全部在线被控机；成员名单管理与配对码签发仅限组织所有者操作。`

#### 4.2.4 `Ctrl/Cmd + K` 全局悬浮命令面板与半透明模态弹窗
1. **命令面板（`Ctrl+K` / `Cmd+K`）**：
   - 视口上方 `18%` 居中弹出 `560px` 宽双描边毛玻璃卡片，顶部实时模糊搜索框，分组列出：
     - **跨组织被控机直连**：匹配所有所属**组织**内的**被控机**，右侧显示 `[所属组织名 · 在线状态]`，按 `Enter` 自动切换到该组织并发起连接（仅空闲在线机器可直连）。
     - **快捷动作**：`添加设备（签发一次性配对码）`、`邀请成员`、`创建新组织`、`凭邀请码加入组织`、`本机共享设置（GPUI）`、`修改账号密码`。
   - `↑` / `↓` 移动高亮项，`Enter` 执行，`Esc` 或点击遮罩关闭并归还焦点。
2. **保留上下文的半透明模态弹窗（Web `<dialog>` / GPUI `deferred` Modal Scrim）**：
   - **彻底废除 GPUI 旧版把整个窗口替换成灰底白块的做法**！GPUI 在 `Desk::render` 底层继续渲染当前工作台视图，并在顶层叠加 `deferred(scrim_and_card).with_priority(100)`（根容器调 `.occlude()` 阻断下层点击）。
   - **引导式配对码 / 邀请码弹窗（`dialog#pairing`）**：
     - 顶部清晰徽标：`目标组织：<组织名>` + `10 分钟内有效 · 一次性凭证`。
     - 核心只读展示框 `#pair-code`（`24px --font-mono`，居中高亮，关联 `<label>` 为 `配对码` 或 `邀请码`）+ 一键 `复制` 按钮 `#copy-code`（GPUI 同时支持直接按 `Ctrl+C` 复制，`Esc` 关闭）。
     - 配对模式下附带折叠/紧凑命令行辅助提示：`raydesk-host pair --server <origin> --name <主机名>`（不含明文配对码，符合安全规范）。
   - **通用参数化编辑与危险确认弹窗（`dialog#edit`）**：
     - 统一承载 `创建组织`（`组织名称` → `创建`）、`加入组织`（`邀请码` → `加入`）、`重命名设备`（`设备名称` → `保存`）、`忘记设备`（危险红确认按钮 `忘记设备`）、`移除成员`（危险红确认按钮 `移除成员`）、`修改密码`（`当前密码` / `新密码` / `确认新密码` → `保存并退出`，行内错误 `role="alert"`）。所有弹窗支持 `Esc` 关闭并清空输入与报错状态。

---

### 4.3 界面三：活动远程控制会话（`100% Zero-Chrome Canvas` + `Magnetic Floating HUD`）

#### 4.3.1 Web 浏览器端零内联 CSP 合规架构（`main#session`）

> **⚠️ CSP 零违规铁律**：`crates/server/src/lib.rs` 下发的 CSP 头无 `'unsafe-inline'`。**严禁在 JS 中写任何 `el.style.left = ...` 或在 HTML 中写 `style="..."`！** 所有悬浮胶囊停靠位置、三态展开、抽屉显隐、拖拽蒙层全部通过 **`data-*` 属性 + 纯 CSS 选择器** 驱动！

1. **100% 零边框全视口舞台（`section#stage`）**：
   - `#session` 为 `position: fixed; inset: 0; background: var(--bg-canvas); overflow: hidden;`。
   - `video#screen` 占满 `100% × 100%`（`object-fit: contain; outline: none;`），完全不被任何工具条或侧边栏挤压像素！保留现有精准的 Letterbox 黑边坐标边界忽略计算与智能 `paste` / `remoteCopy` 剪贴板状态机。
   - 连接建立与等待期居中展示精致呼吸脉冲加载卡（承载 `p#waiting`：`等待被控端授权…` → `正在建立加密连接…` → `等待远端画面…`，附快捷 `[取消连接]`）。
2. **四向磁吸 · 三态变形悬浮胶囊 HUD（`header.toolbar` + `button#reveal`）**：
   - **四向磁吸停靠（纯 CSS `data-dock` 驱动，零 `el.style`）**：
     - `.toolbar` 支持 4 个预设磁吸锚点：`data-dock="top-center"`（默认，`top: 12px; left: 50%; transform: translateX(-50%)`）、`data-dock="top-left"`（`top: 12px; left: 16px`）、`data-dock="top-right"`（`top: 12px; right: 16px`）、`data-dock="bottom-center"`（`bottom: 16px; left: 50%; transform: translateX(-50%)`）。
     - 用户按住胶囊左侧六点拖拽把手（`.hud-grip`）拖动并松开鼠标时，JS 根据松手点 `(clientX, clientY)` 距离四个锚点的欧氏距离计算最近象限，仅更新 `toolbar.dataset.dock = nearestDock` 并存入 `localStorage`（若需避免隐私残留也可仅存会话内存）——丝滑避开远端被遮挡的标签页且 **100% 零 CSP 告警**！
   - **三种精密形态（`data-hud-state="tucked" | "compact" | "expanded"`）**：
     - **形态 A — 全屏贴边隐藏态（`tucked` / `#session:fullscreen` 默认态）**：
       - 进入全屏（`document.fullscreenElement === session`）时，`.toolbar` 默认收起至屏幕顶边之外（`transform: translate(-50%, -140%)`，满足 `browser.py:501` 对 `.toolbar` `bottom < 2` 且 `<video>` 占满全屏的断言！），顶边中央仅留 `96×8px` 微光感应条 `button#reveal`；当鼠标移至屏幕顶边 `(x, y <= 4)` 或点击 `#reveal` 时，附加 `.show-bar` 滑入悬浮胶囊！
     - **形态 B — 紧凑遥测胶囊态（`compact`，窗口模式空闲 4 秒无 HUD 悬停自动收拢，高 `36px`）**：
       - 仅展示核心状态与高频逃生键：`[⠿ 磁吸把手] [🟢 #device-title] │ [#route: 直连 5 ms] · [60 fps] [▾ 展开] │ [全屏] [断开]`。
     - **形态 C — 展开精密控制舱态（`expanded`，鼠标移入胶囊或点击展开/子菜单时，高 `40px`）**：
       - 平滑展现完整操作按钮组（严格保留测试无障碍名称）：
         1. **遥测诊断触发芯片**（包含 `#route` 与 `#quality` 核心读数）：点击在胶囊正下方锚定弹出 **「链路与媒体诊断微卡」**（展示传输路径 `ICE 直连` / `TURN 中继`、往返延迟 `ms`、远端分辨率 `W×H`、实时帧率及静止节能提示、解码耗时 `ms`）。
         2. **`按键`**（`aria-expanded`）：弹出特殊组合键微菜单——一键向远端注入 **`Ctrl + Alt + Del`**、**`Win / Super`**、**`Alt + Tab`**、**`PrintScreen`**。
         3. **`剪贴板`**（`#clipboard`）：打开右上角悬浮剪贴板面板（或锚定卡片）。
         4. **`文件`**（`#files`，活动传输时显示蓝色进度点）：打开右上角悬浮文件与**收件箱**抽屉。
         5. **`全屏` / `退出全屏`**（`#fullscreen`）。
         6. **`断开`**（`#end`，高辨识度玫瑰红胶囊按钮，左侧带 `1px` 分割线防误触）。
3. **非挤压式右上角悬浮「文件与收件箱 / 剪贴板」抽屉卡（`aside#tools`）**：
   - `position: fixed; top: 60px; right: 14px; width: 356px; max-height: calc(100vh - 76px);`（移动端 `<480px` 自适应 `left: 10px; right: 10px; width: auto;`），采用 `--bg-hud` 双描边暗色毛玻璃材质，**绝不改变底层 `video#screen` 布局尺寸**！
   - 内部顶部设分段页签 `[文件与收件箱] [剪贴板]` + 右上角关闭按钮 `#tools-close`（`aria-label="关闭工具面板"`）：
     - **文件与远端收件箱页 (`#file-tools`)**：
       - 虚线拖拽投放框 + `发送文件` 按钮（`<label for="upload">发送文件</label><input id="upload" type="file" multiple>`）。
       - 全画布拖拽感应：将本地文件拖入 `#stage` 时，`#stage[data-drop="active"]` 显示全屏双虚线发光提示框 `松开鼠标，发送文件至远端「收件箱」`。
       - 实时传输状态条：`p#file-status`（精确保持 `"已发送 <name>"`、`"已接收 <name>"`、`"文件已更改，请刷新列表"` 等测试契约文案）+ 细粒度字节进度 `<progress id="progress">`。
       - `远端收件箱` 列表（`ul#inbox` + `#reload-files` `刷新`）：每项展示纯净矢量文件图标、文件名、格式化体积及右侧 `[下载]` 按钮（`aria-label="下载 <name>"`）。
     - **剪贴板同步页 (`#clip-tools`)**：
       - 顶部状态横幅：`Ctrl+V 智能直粘已启用（在画面按 Ctrl+V 直接粘贴本机内容）`。
       - 双显式操作按钮：`发送到远端`（`#send-clip`）与 `取回到本机`（`#pull-clip`），状态反馈统一写入 `#file-status`（保持 `"已更新远端剪贴板"`、`"已复制到本机"` 精确文案）与底部悬浮胶囊 `#toast`（保持 `"已发送 N 个文件到远端剪贴板"` 精确文案）。
       - 跨浏览器兜底文本区：`textarea#clip-text` + `发送文本`（`#send-text`），方便 Firefox 或无剪贴板权限环境直传多行文本。

#### 4.3.2 GPUI 原生端零拷贝直通 + 窗内精致浮层架构（`crates/desktop/src/remote.rs`）

为了在 Linux（X11 & Wayland）上 **100% 保住 4K/120Hz 硬件零拷贝子表面直通解码**，同时彻底消灭丑陋的 `58px` 白色大顶栏和挤压画面的 `292px` 白色侧边栏：

1. **窗口模式 `36px` 隐形精密顶栏（Stealth HUD Strip）+ 全屏 `0px` 自动唤出悬浮胶囊**：
   - **窗口模式下**：顶部采用仅 **`36px` 高**（`const BAR_HEIGHT: f32 = 36.0;`，背景 `#0B0F17` 与 `#06080D` 视频舞台浑然一体）的极简精密状态控制栏，位于视频 `area`（`y = 36..window_height`）正上方：
     - 左侧：品牌微标 + **被控机**名 + 实时遥测芯片（接入 `viewer::Event::Stats`：`🟢 直连 · 1920×1080 · 120 FPS · NVDEC 0.6ms`，点击芯片展开悬浮诊断微卡！）+ **行内瞬态微提示徽标**（如 `✓ 已发送剪贴板` / `正在上传 64%`）。
     - **关键性能与测试保证**：因为 `Ctrl+V` 完成后的 `"已发送剪贴板"` 状态直接显示在这条 `36px` 顶栏内，**不会叠加到 `y >= 36` 的视频 `area` 上**，因此 `native.py:191` 的 `assert child, "Clipboard status obscured the unscaled X11 video"` 零遮挡 100% 通过！
     - 右侧紧凑按钮组：`[⌨ 按键]`、`[发送剪贴板]`、`[获取剪贴板]`、`[文件]`、`[全屏]`、以及固定唯一玫瑰红底色的 **`[断开]`**（如背景 `rgb(0x4c1420)` 或 `rgb(0xe11d48)`）。
   - **全屏模式下（`w.is_fullscreen()`）**：`area` 占满 `0..window_height` **100% 屏幕像素**！默认顶栏完全隐藏（零遮挡零拷贝），鼠标移至屏幕顶边中央 `y <= 3.0 && |x - center| < 180.0` 时，通过 `deferred(...).occlude()` 在顶边中央浮现双描边悬浮胶囊 HUD（`self.overlay = true`）。
2. **`Remote::native_rect()` 零拷贝与 GPU 浮层动态切换状态机**：
   - 将 **「文件与远端收件箱抽屉（`self.panel`）」**、**「链路诊断微卡 / 特殊按键菜单（`self.popover`）」** 与 **「外部文件拖入高亮蒙层（`self.drag_active` via `.drag_over::<ExternalPaths>`）」** 全部升级为**不挤压 `self.area(w)` 宽度的顶层 `deferred(...).with_priority(50).occlude()` 悬浮毛玻璃卡片**（右上角 `340px` 宽，距边 `12px`）！
   - `native_rect()` 判定条件精确定义为：
     ```rust
     let has_canvas_overlay = self.overlay
         || self.panel
         || self.popover.is_some()
         || self.drag_active
         || (w.is_fullscreen() && self.message().is_some());
     if has_canvas_overlay || self.dimensions.0 == 0 {
         return None;
     }
     ```
   - **效果**：
     - 99% 的正常远程操作时间内，`has_canvas_overlay == false`，X11 MIT-SHM Pixmap 子窗口与 Wayland `WlSubsurface` (`3 × memfd`) 全速零拷贝运行！
     - 当用户点击 `[文件]` 滑出右上角 `340px` 暗色悬浮抽屉时，`area` 不缩放变形，`native_rect()` 瞬时返回 `None` 隐藏原生子表面，改由 GPUI `RenderImage` 在底层绘制完整清晰远端画面、上层叠加带柔和阴影的 `340px` 悬浮文件抽屉（同时在 `native_wayland.py:61` 测试中，暗色 `340px` 悬浮抽屉遮盖了右侧约 33% 的纯红测试画面，令 `red_area()` 变为 `~0.67 * original`，完美落在 `0.2 < red_area < 0.88` 断言区间内；再次点击 `[文件]` 关闭抽屉后，`native_rect()` 立即恢复 `Some(rect)` 重建 3 个 `memfd` 零拷贝直通，`red_area() > 0.96 * original` 瞬间恢复！）。
   - 下载完成后在文件抽屉底部提供 **`[打开本机收件箱]`** 按钮（直接调用 GPUI `cx.reveal_path(&inbox_dir)`）。
   - 完整保留 `Ctrl+Alt+Esc` 与 `Ctrl+Shift+F12` 紧急断开快捷键。

---

### 4.4 界面四：GPUI 被控机「本机共享」与双精致浮窗体系（`crates/desktop/src/sharing.rs`）

#### 4.4.1 待机与首次配对面板（嵌入主窗居中 `460px` 精密卡片）
- **未登记态**：单卡片三字段（`服务器地址`、`本机名称` 默认主机名、`配对码` 大写等宽输入框）+ `[登记本机]`（保留 `本机名称` → `Tab` `配对码` → `Enter` 键盘登记流！）。右上角提供 `[返回主控]`。
- **已登记待机态**：
  - 顶部设备身份牌：设备名、所属**组织**徽标、服务器地址、以及一键 **`[打开收件箱]`** 按钮（`cx.reveal_path`）。
  - **画面帧率与码率上限**（三档等宽分段控制器）：`30 FPS · 5M` | `60 FPS · 15M` | `120 FPS · 30M`。
  - **当次无人值守开关与琥珀色安全护栏**：
    - 胶囊开关行：`无人值守`（副文案：关闭时显示 `默认每次连接需在本机弹窗确认`）。
    - 开启时原位展开琥珀色边框警示盒：`仅对本次共享有效：该组织内的所有成员均可直接连接并操作屏幕、键鼠、剪贴板与收件箱。停止共享后自动关闭。`
  - 底部主按钮：**`[开始本机共享]`**（支持直接按 `Enter` 启动！）+ 低权重危险操作 `[解除配对]`（带行内二次确认 `[确认解除配对]`）。

#### 4.4.2 独立浮窗 A：正在共享迷你悬浮胶囊窗（窗口标题 `"Raydesk 共享"`，默认尺寸 `388×58px`）
当用户点击 `[开始本机共享]` 进入 `active` 状态后：
1. **跨平台精致无边框浮窗创建策略（`open_sharing_pill_window`）**：
   - **标题区分铁律**：窗口 `TitlebarOptions.title` / `app_id` 必须设为 **`"Raydesk 共享"`**（与主窗口 `"Raydesk"` 明确区分，防止 `xdotool search --name Raydesk` 选错窗口或尺寸匹配混乱；若在无多窗合成能力的极端回退环境，也支持保留主窗同步状态）。
   - **Wayland**：优先尝试 `WindowKind::LayerShell(LayerShellOptions { namespace: "raydesk-sharing".into(), layer: Layer::Overlay, anchor: Anchor::TOP | Anchor::RIGHT, margin: Some((px(16.), px(16.), px(0.), px(0.))), keyboard_interactivity: KeyboardInteractivity::OnDemand, .. })`；**若返回 `Err`（如 GNOME Mutter），立即自动 fallback 到 `WindowKind::Floating` + `WindowDecorations::Client`**！
   - **Windows**：使用 `WindowKind::PopUp`（`WS_EX_TOOLWINDOW | WS_EX_TOPMOST` 无边框置顶且不占任务栏）+ 默认定位于主屏幕右上角 `(screen_w - 408, 20)`。
   - **Linux X11**：使用 `WindowKind::Floating` + `WindowDecorations::Client` + `WindowBackgroundAppearance::Transparent`（定位于屏幕右上角；在渲染时检查 `matches!(w.window_decorations(), Decorations::Client { .. })`，在无合成器裸 Xvfb 下自动回退不透明直角 `#111827` 填充，彻底消除裸 X11 透明黑边！）。
   - **跨平台双拖拽钩子（必写）**：胶囊左侧拖拽手柄与标题空白区同时挂载 `.window_control_area(WindowControlArea::Drag)`（Windows 原生拖拽）与 `.on_mouse_down(MouseButton::Left, |_, w, _| w.start_window_move())`（Linux X11/Wayland 原生拖拽）！
2. **浮条内容与交互**：
   - **待命态**：左侧蓝色/琥珀色（无人值守时）呼吸圆点 + `本机共享已上线` + 副标 `等待连接 · 120 FPS` + 右侧 `[主窗口]`（唤回/展开完整视图）+ 玫瑰红 **`[停止共享 Esc]`**。
   - **活动控制态（有成员接入）**：高醒目翠绿发光描边 + 实心绿点 + **`<账号名> 正在控制本机`** + 副标 `<组织名> · 120 FPS`（当收到 `HostEvent::FileReceived { name, .. }` 时，副标切换 8 秒高亮提示 `📥 已收到 <name> [打开]`，点击直开**收件箱**目录！）+ 右侧高优先级 **`[停止共享 Esc]`**。
   - 按下 `Esc` 键立即停止本机共享、销毁迷你浮窗并恢复/唤醒主窗口待机卡片（且将 `unattended` 复位为 `false`）。

#### 4.4.3 独立浮窗 B：高信任来访连接授权浮卡（窗口标题 `"Raydesk 授权"`，默认尺寸 `408×264px`）
当 `HostEvent::Request { user, reply }` 到达且未开启**无人值守**时：
1. **窗口弹出与置顶**：按与 §4.4.2 相同的跨平台置顶浮窗策略（Wayland `LayerShell(Overlay)` `Anchor::TOP | Anchor::RIGHT` margin `(88px, 16px)` → GNOME fallback `Floating` + CSD；Windows `PopUp`；X11 `Floating`/`PopUp` + CSD），在屏幕右上/偏中醒目弹出独立授权浮卡（同时主窗口若可见也同步渲染内联授权横幅，确保无论测试点击主窗还是浮卡均 100% 响应！）。
2. **信息层级与防抢焦盲批护栏（Anti-Clickjacking Guardrail）**：
   - 顶部：盾牌安全图标 + `收到远程控制会话请求` + 右侧 **60 秒实时倒计时胶囊**（`59s` → `0s` 自动拒绝关闭，对齐服务端 `signal.rs:205` 60 秒挂起上限）。
   - 核心身份区：高亮展示 **`来访账号：<user>`** 与 **`所属组织：<organization>`**。
   - 权限契约清单（紧凑两行）：
     - `• 查看当前屏幕画面并控制键盘与鼠标`
     - `• 读写剪贴板及向本机「收件箱」收发文件`
   - **防误触键盘护栏**：浮卡弹出后的前 **`1000 ms` 冷却期内忽略 `Enter` / `Space` 键自动批准**（防止本地用户正在打字敲回车瞬间误放行！），而 **`Esc` 键在任何时刻均可立即安全拒绝**！
   - 底部双按钮：左侧幽灵次按钮 **`[拒绝 (Esc)]`**，右侧主品牌蓝按钮 **`[允许本次连接]`**。

---

## 5. 核心 Hook 数据结构对接表（对齐 `feat/ux-core-hooks`）

`web-ux` 与 `gpui-ux` 直接消费以下由 `core-hooks` 落地的轻量字段与事件（零网络协议变更）：

1. **设备繁忙态（Web & GPUI 共享）**：
   - `raydesk_shared::Device { pub id: i64, pub name: String, pub online: bool, #[serde(default)] pub busy: bool }`
   - UI 映射：`!online` → `离线`（禁用连接）；`online && busy` → `控制会话占用中`（琥珀色徽标，Web 端 `connect.disabled = true`）；`online && !busy` → `在线 · 空闲`（翠绿徽标，启用连接）。
2. **GPUI 主控端 1Hz 会话遥测**：
   - `raydesk_client::viewer::Event::Stats { decoder: &'static str, width: u32, height: u32, fps: u32, decode_ms: f32, bitrate_kbps: u32 }`（结合 `Event::Ready { relay }` 的直连/中继标志）。
   - UI 映射：在 GPUI `36px` 隐形顶栏与全屏悬浮胶囊展示 `直连/中继 · {width}×{height} · {fps} FPS · {decoder}`，点击弹出诊断微卡展示 `decode_ms` 与 `bitrate_kbps` Mbps 换算值。
3. **细粒度文件进度与被控机收件通知**：
   - 主控端传输进度携带 `{ name, transferred, total, upload }`：悬浮文件抽屉展示精确文件名、已传/总字节格式化进度条，顶栏显示紧凑百分比微标。
   - 被控机 `HostEvent::FileReceived { name, bytes, path }`：在 `"Raydesk 共享"` 迷你浮窗与主窗共享面板显示收件提醒，支持一键 `cx.reveal_path(&path)`。

---

## 6. 全量 E2E 自动化测试兼容与精确迁移契约

### 6.1 Web 主控端零回归保留清单（无需修改现有 Web Python 测试即可全绿！）
`web-ux` 重写 `web/{index.html,style.css,app.js,session.js,transfer.js}` 时**必须 100% 保留以下 DOM / ARIA / 文案契约**：
1. **静态路由与 CSP**：`web/` 下所有文件均在 `crates/server/src/web.rs` 注册；运行期间 `console` `warning`/`error` 与 `pageerror` 为 **0**；`360×740` 视口下 `documentElement.scrollWidth <= innerWidth`。
2. **认证页**：`<label>` 精确匹配 `"用户名"`、`"密码"`、`"注册码"`；按钮精确匹配 `"登录"`、`"注册账号"`、`"创建账号"`、`"退出登录"`；缺注册码提示包含 `"请向服务管理员索取注册码"`。
3. **工作台与组织**：保留 `<select id="org">`；导航按钮 `"我的设备"` / `"组织管理"`；主标题 `<h1>我的设备</h1>`；空状态 `#empty`；所有者按钮 `"添加设备"` (`#pair`)、`"重命名 <name>"`、`"忘记 <name>"`；设备卡片主按钮精确为 `"连接"` 且 `!online || busy` 时 `disabled`；组织操作按钮 `"创建组织"`、`"加入组织"`、`"邀请成员"`、`"移除 <name>"`、`"修改密码"`；`<dialog>` 内的 `label`（`"配对码"`、`"邀请码"`、`"组织名称"`、`"设备名称"`、`"当前密码"`、`"新密码"`、`"确认新密码"`）、提交按钮（`"创建"`、`"加入"`、`"保存"`、`"忘记设备"`、`"移除成员"`、`"保存并退出"`）与 `role="alert"` 错误提示。
4. **会话、全屏、文件与剪贴板**：
   - `#session` 未连接/断开后 `hidden = true` 并清空 `video.srcObject = null`；唯一 `<video id="screen">` 可聚焦且保持 Letterbox 黑边点击忽略。
   - `#route` 包含 `"直连"` 或 `"中继"`；按钮 `"全屏"` / `"退出全屏"`、`"文件"`、`"剪贴板"`、`"断开"` (`#end`)。
   - 全屏下 `document.fullscreenElement === document.getElementById('session')`，默认 `.toolbar` 隐藏至顶边外（`getBoundingClientRect().bottom < 2`），鼠标移至 `(x, 1)` 顶部边缘唤出工具栏。
   - 悬浮工具抽屉保留关闭按钮 `"关闭工具面板"`、上传 `<label>` `"发送文件"` (`#upload`)、`#reload-files`、下载按钮 `"下载 <filename>"`、剪贴板按钮 `"发送到远端"` (`#send-clip`) / `"取回到本机"` (`#pull-clip`)、手动框 `#clip-text` + `#send-text`、状态 `#file-status`（精确保留 `"已更新远端剪贴板"`、`"已复制到本机"`、`"已发送 <name>"`、`"已接收 <name>"`、`"文件已更改，请刷新列表"`，断开清空）与 `#toast`（`"已发送 N 个文件到远端剪贴板"`）。

### 6.2 GPUI 原生端测试同步迁移精确清单（由 `gpui-ux` 同步更新对应测试坐标/探针）
1. **必须 100% 保留不变的底层契约**：
   - 主窗口标题保持 `"Raydesk"`，默认尺寸保持 **`1040×712`**（最小 `800×628` 或 `800×636`），辅助浮窗使用独立标题 `"Raydesk 共享"` / `"Raydesk 授权"`。
   - 完整保留黄金免坐标键盘链路（登录 `用户名 → Tab → 密码 → Enter`；设备列表 `Enter` 直连；弹窗 `Ctrl+C` 复制 / `Esc` 关闭；本机共享配对 `Tab`/`Enter`、启动 `Enter`、拒绝/停止 `Esc`；会话断开 `Ctrl+Alt+Esc` / `Ctrl+Shift+F12`）。
   - 完整保留全部 `RAYDESK_RENDER_LOG` 与 `raydesk-host` 日志字符串（`"First video surface"`、`"X11 shared ..."`、`"X11 direct decode ..."`、`"Wayland shared video ..."`、`"Wayland direct decode ..."`、`"/memfd:raydesk-video"` == 3 → 0）。
   - 所有交互组件统一挂载 GPUI `0.3.0` 原生 AccessKit 属性（`.role(...)`、`.accessibility_id(...)`、`.aria_label(...)`）。
2. **需随新暗色布局同步更新的 7 个测试脚本探针点**：
   - `tests/native.py` & `tests/perf.py`：
     - 窗口模式会话隐形顶栏高度由 `58px` 升级为 `36px`（`BAR_HEIGHT = 36`）→ 更新 `native.py` 中窗口测试尺寸 `800×636`（子窗口 `(0, 36, 800, 600)`）、`800×628`（子窗口 `(6, 36, 789, 592)`）、`1600×1236`（子窗口 `(0, 36, 1600, 1200)`）及顶栏按钮点击 `y = 18` 与对应 `x` 坐标；全屏唤出顶栏像素断言改为检测暗色 HUD 胶囊（从远端桌面亮蓝背景变为暗色胶囊像素）；`perf.py` 窗口高度设为 `HEIGHT + 36` 并同步 `[文件]`/`[下载]` 坐标及连接按钮蓝色像素采样坐标。
   - `tests/native_wayland.py`：
     - 第 `48` 行断开按钮像素扫描 RGB 由旧版浅粉 `[255, 233, 235]` 更新为新暗色顶栏唯一的 `断开` 按钮实色 RGB（及对应的 `文件` / `获取剪贴板` / `发送剪贴板` 水平中心间距 `dx`）。
     - 第 `160` 行断开返回主控台像素断言：由旧版白底 `min(rgb) > 210` 更新为从纯红远端画面切回墨曜石暗色主控台（`rgb[0] < 55 and rgb[2] >= rgb[0]`）。
   - `tests/reconnect.py`：
     - 第 `131` 行设备行 `[连接]` 按钮坐标与第 `153` 行断开返回暗色设备列表页像素断言同步对齐新主控台布局。
   - `tests/handoff.py`：
     - 第 `66–71` 行 `1572×958` 窗口下点击顶栏 `[文件]`（`y = 18`）与右上角悬浮文件抽屉第一项 `[下载]` 按钮坐标同步对齐。
   - `tests/management.py`：
     - 更新 `1040×712` 主控台各按钮（`添加设备`、`重命名`、`忘记`、模态确认按钮、`组织管理`、`创建组织`、`加入组织`、`邀请成员`、`移除`、`修改密码`）坐标，并将改密踢回登录页的像素/状态断言对齐新登录卡布局。
   - `tests/sharing.py`：
     - 更新登录页右上角 `[本机共享]`、待机卡 `120 FPS`、`无人值守`、`解除配对` 坐标，以及来访连接授权浮卡（或同步主窗内联授权区）的 `[允许本次连接]` 点击坐标。
