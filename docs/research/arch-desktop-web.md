# Raydesk 桌面端、Web 主控端与端到端测试套件架构深化探索报告 (`arch-desktop-web`)

## 探索范围与热点依据

近期提交热点高度集中在三大区域：
1. **GPUI 原生桌面应用 (`crates/desktop/src/*.rs`，共 7,893 行)**：`main.rs` (739 行)、`management.rs` (1,939 行)、`remote.rs` (1,680 行)、`sharing.rs` (1,600 行)、`theme.rs` (512 行)、`x11.rs` (536 行)、`field.rs` (439 行)、`wayland.rs` (282 行)、`selection.rs` (166 行)。
2. **Web 浏览器主控端 (`web/*`，共 5,965 行)**：`app.js` (1,024 行)、`session.js` (539 行)、`transfer.js` (413 行)、`index.html` (824 行)、`style.css` (3,141 行)。
3. **跨客户端端到端测试套件 (`tests/*.py`，共 4,900+ 行)**：`browser.py` (608 行)、`web_ux.py` (571 行)、`gpui_ux.py` (491 行)、`perf.py` (705 行)、`native.py` (320 行)、`reconnect.py` (195 行)、`native_wayland.py` (187 行)、`x11.py` (149 行)、`organizations.py` (136 行)、`management.py` (132 行)、`sharing.py` (130 行)、`handoff.py` (94 行) 等。

> **术语纪律**：本报告严格使用 `codebase-design` 词汇（**module**、**interface**、**implementation**、**depth**、**deep**、**shallow**、**seam**、**adapter**、**leverage**、**locality**）与 `GLOSSARY.md` 领域词汇（**账号**、**组织**、**被控机**、**主控端**、**配对码**、**控制会话**、**无人值守**、**收件箱**）。

---

## 候选深化项总览（按优先级排序）

| 排名 | 候选深化项 | 推荐强度 | 依赖类别 | 核心收益 |
| :--- | :--- | :--- | :--- | :--- |
| **1** | **GPUI 原生主控端控制会话状态机与零拷贝画布仲裁深化 (`remote.rs`)** | `Strong` | `in-process` | 修复 `drag_active` 永不为真及全屏提示过期不唤醒零拷贝画面的真实状态失步缺陷；将智能粘贴、黑边坐标映射与直通画布仲裁纳入窄 **interface** 直接测试 |
| **2** | **Web 浏览器主控端三栏工作台、筛选器与检查器状态模块深化 (`web/app.js`)** | `Strong` | `in-process` + `ports & adapters` | 修复筛选**被控机**后右侧检查器、`↑↓` 键盘导航与 `Enter` 直连仍命中隐藏机器的真实状态失步缺陷；在无浏览器环境下直接测试完整工作台状态机 |
| **3** | **GPUI 原生主控端工作台与组织管理模块深化 (`main.rs` + `management.rs`)** | `Strong` | `in-process` + `ports & adapters` | 消除 `Desk` 21 个裸露字段跨 4 文件互改；修复命令面板游标漂移及 3 处离线**被控机**连接判定矛盾；收拢裸 HTTP JSON 拼接 |
| **4** | **GPUI 被控机共享生命周期与防抢焦授权状态机深化 (`sharing.rs`)** | `Strong` | `in-process` + `ports & adapters` | 收拢分散在主窗、共享胶囊窗与授权窗的三处状态逻辑；统一 1000ms 防抢焦冷却与 60s 倒计时及停止共享复位**无人值守**不变量 |
| **5** | **Web 浏览器主控端控制会话输入冗余与收件箱流控引擎深化 (`web/session.js` + `web/transfer.js`)** | `Strong` | `local-substitutable` / `ports & adapters` | 将 `ADR-0003` 输入副本重传/排序/刷帧探测与 `16 KiB` 窗口流控状态机从 DOM 闭包解耦，替代在 Chromium 内猴子补丁 `RTCDataChannel.prototype.send` 的脆弱测法 |
| **6** | **端到端测试夹具与 GPUI 语义驱动模块深化 (`tests/*.py`)** | `Strong` | `local-substitutable` | 解除 `browser.py`/`native.py` 兼任测试脚本与工具库的耦合；把散落在 8+ 个脚本中的 GPUI 像素坐标与进程编排集中到单一深 **module**，大幅提升 **locality** |
| **7** | **Linux 零拷贝视频呈现与 Wayland 剪贴板管道缝隙解耦 (`selection.rs` + `wayland.rs` + `x11.rs`)** | `Worth exploring` | `local-substitutable` | 解除 Wayland 视频输出对剪贴板模块 `Selection` 的反向寄生；将 1x/2x 缩放能力约束收回 `Output` **seam** 内部，消除 `main.rs`/`remote.rs` 中 17 处平台条件编译泄漏 |
| **8** | **桌面端领域格式化/匹配逻辑与主题资产归位及共享契约收敛 (`theme.rs` + `shared`)** | `Speculative` | `in-process` | 将寄居在 `theme.rs` 配色/SVG 表中的领域逻辑归位至深工作台/会话 **module**，收敛跨端字节格式化（`GiB`）与**收件箱**路径默认值 |

---

## 详细候选分析

### 候选 1：GPUI 原生主控端控制会话状态机与零拷贝画布仲裁深化

- **Recommendation strength**: `Strong`
- **Dependency category**: `in-process`（纯内存状态迁移与几何计算；底层 Linux 零拷贝呈现已具备 `remote::Output` 这一拥有 `x11::Output` 与 `wayland::Output` 两个真实生产 **adapter** 的 **seam**）
- **Exact Files & Line Ranges**:
  - `crates/desktop/src/remote.rs`: `48-92` (`Remote` 27 个字段与 `allows_direct_surface`), `95-275` (`Desk::connect` 与 `viewer::Event` 事件循环), `335-547` (修饰键差分、原子 `Ctrl+V` 注入、`paste_id`/`remote_copy` 智能剪贴板守卫、黑边画布几何与 `0..65535` 坐标换算、4s 通知过期), `947-990` (`native_rect`), `1272-1505` (`Remote::render` 鼠标/滚轮/拖拽/全屏顶部胶囊唤醒), `1600-1669` (`allows_direct_surface` 孤立单元测试)

#### Problem
1. **“为可测性提取纯函数，但真实状态缺陷藏在调用处（无 locality）”的典型反例**：
   - `remote.rs:78-92` 提取了 7 参数布尔纯函数 `allows_direct_surface(dimensions, overlay, panel, has_popover, drag_active, fullscreen, has_message)`，并在 `1600-1669` 编写了覆盖 `drag_active = true` 的详尽单元测试。
   - **然而在整个代码库中，`Remote.drag_active` 从未被设为 `true`**：初始化为 `false`（`262` 行），`on_mouse_move` 设为 `false`（`1362` 行），`on_drop` 设为 `false`（`1419` 行），而 `drag_over::<ExternalPaths>`（`1323` 行）只是一个无状态样式闭包。单元测试全部通过，但实际拖入外部文件经过 X11/Wayland 零拷贝画布时，子表面根本不会退让。
   - 同样，全屏模式下底部状态提示（`message()`，`533-536` 行，4 秒有效期）会使 `allows_direct_surface` 返回 `false` 以免 X11/Wayland 子表面遮挡提示；但 4 秒到期时没有任何唤醒计时器触发重绘——在静止远端桌面上，全屏提示消失后零拷贝直通表面会一直停留在关闭状态，直到下一次收到新视频帧或键鼠事件。
2. **高复杂度领域状态机与 GPUI `&Window` 紧耦合，导致测试面被迫退化为双 Xvfb 像素点击**：
   - `Remote` 内含多套精密状态机：
     - **智能粘贴防串台状态机**：本地 `Ctrl+V` 上传剪贴板并记录 `paste_id`，期间任何按键按下（`456` 行）、鼠标点击（`508` 行）或窗口失焦 `reset()`（`342` 行）都会递增 `paste_id` 使迟到的 `Event::ClipboardReady(id)` 放弃自动注入 `Ctrl+V`；而一旦用户在会话内按过 `Ctrl+C`/`Ctrl+X`，`remote_copy` 置真（`461` 行），后续 `Ctrl+V` 直接发往**被控机**直到失焦重置。
     - **黑边（Letterbox）画布几何与输入整形**：`viewport`、`area`、`coords`、`point`（`469-528` 行）负责等比缩放留边、`0..65535` 归一化坐标钳制、多鼠标按键按住位掩码 `held: u8`（阻止窗外按下拖入画布的松开事件）以及 `wheel_steps` 细滚轮累积。
     - **全屏顶部磁吸胶囊唤醒迟滞**：`y <= 3px` 且水平距中心 `< 180px` 且 `held == 0` 时唤出，`y >= 48px` 收起（`1432-1444` 行）。
   - 因为这些方法直接接收 GPUI `&Window` 并在闭包内直接写 `mpsc::Sender`，没有任何内存态测试能跨过 **module** 的 **interface** 验证这些状态序列，只能依赖 `tests/native.py` 甚至用 `SIGSTOP` 挂起**被控机**进程（`native.py:67-80`）来模拟焦点切换竞态。

#### Deepening Solution
将**控制会话**的纯状态内核深化为不依赖 GPUI `Window` 句柄的深 **module**（如 `SessionCore`）：
- **窄 interface**：接收值类型的视口快照（窗口宽高、缩放因子、是否全屏、是否激活）、归一化之前的本地输入事件（按键、修饰键、指针坐标/按钮、滚轮增量、外部文件拖入/移出/放下）、`viewer::Event` 以及单调时钟 `Instant`；返回明确的副作用指令集（待发往输入队列的指令序列、待请求的 `Transfer`、当前零拷贝呈现目标 `Option<Rectangle>`、HUD 状态文案及下一次状态过期定时点）。
- **删除浅层纯函数暴露**：将 `allows_direct_surface`、`wheel_steps`、`key_code` 收归该深 **module** 内部 **implementation**（**deletion test**：删除裸露的 7 布尔参数函数后，状态修改与直通表面仲裁集中在同一处，从根源消除漏设 `drag_active` 这类调用失步）。
- GPUI 的 `Remote` 仅保留 `Task`、纹理句柄与 `Div` 树声明，将窗口事件翻译为 `SessionCore` 调用并执行返回的指令。

#### Wins (Locality / Leverage / Test Surface)
- **Locality**：零拷贝表面退让条件、拖拽状态、4 秒提示到期恢复、全屏胶囊迟滞与智能粘贴状态机全部收敛在同一 **module** 内，不再出现“纯函数测试全绿、外层状态从未置位”的割裂。
- **Leverage & Test Surface**：调用方与测试穿过同一个窄 **interface**。原本在 `tests/native.py` 中需要双 Xvfb + `SIGSTOP` + `xclip` 耗时十余秒才能覆盖的焦点打断粘贴、远端复制直通、黑边拖拽钳制、拖拽文件退让零拷贝表面与提示过期恢复，可在毫秒级内存测试中 100% 确定性覆盖；旧的 7 参数布尔表浅层单测可直接替换删除。

#### Before / After Structure
```mermaid
flowchart LR
  subgraph Before["深化前：浅纯函数 + 绑死 GPUI Window 的事件闭包"]
    W1["GPUI Window / Div 闭包"] -->|"漏设 drag_active / 无到期唤醒"| R1["Remote (27 个字段混杂 UI 与协议)"]
    R1 -->|"传 7 个裸 bool"| ADS["allows_direct_surface()"]
    R1 -->|"直接绑 &Window"| GEO["area() / coords() / point()"]
    R1 -->|"直接 try_send"| CH1["input / files mpsc"]
  end
  subgraph After["深化后：SessionCore 深模块将全部会话状态藏于窄接口后"]
    W2["GPUI Remote 视图与事件转发模块"] -->|"ViewportSnapshot + UiEvent + Instant"| SC["SessionCore (深 module)\n智能粘贴 · 坐标映射 · 零拷贝仲裁 · HUD 迟滞"]
    SC -->|"SessionEffects (Inputs / Transfers / NativeRect / WakeAt)"| W2
  end
```

#### ADR Check
- 完全符合 `0002-media.md`（保持整张桌面相对坐标换算及 1x/2x 呈现）与 `0003-repair.md`（保持 `wheelAt` 三行一刻度、细滚动按轴累计、失焦清空与输入队列原子预留语义），不改变任何线缆协议。

---

### 候选 2：Web 浏览器主控端三栏工作台、筛选器与检查器状态模块深化

- **Recommendation strength**: `Strong`
- **Dependency category**: `in-process`（工作台选择、筛选、检查器投影与命令面板状态机）+ `ports & adapters`（对 `/api/*` 管理请求定义窄 **seam**，生产用 `fetch` **adapter**，测试用内存 **adapter**）
- **Exact Files & Line Ranges**:
  - `web/app.js`: `76-92` (`api` 请求函数), `158-198` (顶层可变状态与 `deviceStatus`), `337-416` (`refresh`, `updateStatusBar`, `clearDeviceInspector`, `renderInspector`), `418-595` (`show`, `syncSelection`, `selectDevice`, `syncListHeaderAndEnrollTile`, `applyDeviceFilters`, `showDevices`), `759-999` (命令面板 `fuzzyMatch`/`renderPalette` 与全局键盘导航 `Arrow*`/`Enter`)

#### Problem
1. **用裸 DOM `.hidden` 属性充当筛选状态源，造成真实的选择与连接失步缺陷（零 locality）**：
   - `web/app.js` 把工作台状态拆散在 7 个模块全局变量（`profile`, `team`, `selectedDeviceId`, `userSelectedDevice`, `activeFilter`, `filterQuery`, `viewMode`）与 80+ 处 `$('...')` DOM 属性读写中。
   - 当用户点击状态筛选标签（`空闲` / `占用` / `离线`）或在 `#device-filter` 输入关键字时，`applyDeviceFilters()`（`473-483` 行）仅遍历 DOM 把不匹配的 `article.machine` 设为 `card.hidden = true`：
     1. **右侧属性检查器失步**：`renderInspector(org)`（`384` 行）从**未筛选**的 `org.devices` 中查找 `selectedDeviceId || org.devices[0]`，导致中间画布已筛选出 `"Build-Server"`，右侧检查器却仍显示已被隐藏的 `"Studio-Node"`。
     2. **键盘方向键导航失步**：全局 `keydown`（`985-989` 行）在**未筛选**的 `org.devices` 上计算 `(idx + delta) % org.devices.length`，按 `↑`/`↓` 时焦点会跳到屏幕上不可见的隐藏卡片上。
     3. **`Enter` 快捷发起控制会话失步**：全局 `Enter`（`991-997` 行）在**未筛选**的 `org.devices` 中查找 `selectedDeviceId` 或第一台空闲**被控机**，导致用户在筛选视图下按回车会误连到已被筛选条件排除的另一台**被控机**！
2. **命令面板与跨组织行为散落在 DOM 构建循环中，零模块级测试面**：
   - `renderPalette()`（`775-881` 行）把模糊匹配、权限过滤（所有者才显示添加设备/邀请成员）、**被控机**可连性判断与 `<button>` 节点拼装混在一起（且遗漏了跨**组织**切换命令，与桌面端命令面板不一致）。所有逻辑必须在完整 Chromium + `raydesk-server` 进程下通过 `tests/web_ux.py` 测试，没有任何快速确定性的 **module** **interface** 测试面。

#### Deepening Solution
提取无 DOM 依赖的浏览器工作台状态深 **module**（如 `web/workbench.js`）：
- **窄 interface**：管理 `Profile` 快照、当前**组织**、工作空间切换（我的设备 / **组织**管理）、筛选条件（状态标签 + 搜索词）、视图模式（卡片 / 列表）、当前选中**被控机**以及命令面板状态；对外只暴露语义动作（`setProfile`, `selectOrg`, `setFilter`, `moveSelection(delta)`, `quickConnectTarget()`, `openPalette`, `movePalette(delta)`, ` filteredDevices()`）并返回不可变的视图投影（可见**被控机**列表、自动校正后的选中项、检查器面板模式与字段、状态栏计数、命令面板条目）。
- **不变量内聚**：当筛选条件改变导致原 `selectedDeviceId` 不在可见列表中时，深 **module** 内部自动将有效选中项收敛至当前可见列表的首台空闲或首台**被控机**，方向键循环与 `Enter` 直连统一只作用于可见列表。
- `web/app.js` 仅承担薄 DOM 渲染与事件绑定职责，并向该深 **module** 注入 `/api/*` `fetch` **adapter**。

#### Wins (Locality / Leverage / Test Surface)
- **Locality**：筛选、选中、检查器投影、键盘方向键导航与回车直连共享单一数据源，彻底根除 DOM `.hidden` 与内存数组脱节导致的误连接缺陷。
- **Leverage & Test Surface**：无需启动 Chromium 或后端进程，即可直接通过 `workbench.js` 的 **interface** 在毫秒级脚本测试中覆盖多**组织**切换、角色权限投影、筛选后键盘导航与回车目标选择、轮询刷新保持用户手动选中项等全部极端情况。

#### Before / After Structure
```mermaid
flowchart LR
  subgraph Before["深化前：状态散落于全局变量与 DOM 属性"]
    FLT["applyDeviceFilters()"] -->|"仅改 DOM card.hidden"| DOM1["80+ 处 $('#id') DOM 节点"]
    KEY1["全局 Arrow / Enter"] -->|"读未筛选 org.devices"| RAW["全局变量 profile / selectedDeviceId"]
    INSP["renderInspector()"] -->|"读未筛选 org.devices"| RAW
  end
  subgraph After["深化后：Workbench 深模块统一持有筛选/选中/面板不变量"]
    UI2["app.js 薄 DOM 绑定"] -->|"语义动作 (setFilter / moveSelection / enter)"| WB["Workbench (深 module)\n组织 · 筛选 · 选中收敛 · 检查器投影 · 命令面板"]
    WB -->|"单一一致视图投影"| UI2
  end
```

#### ADR Check
- 不涉及媒体或传输线缆协议，完全遵守 `0001-session-boundary.md` 的**组织**角色与单活动**控制会话**占用展示语义（`device.busy`）。

---

### 候选 3：GPUI 原生主控端工作台与组织管理模块深化

- **Recommendation strength**: `Strong`
- **Dependency category**: `in-process`（工作台导航、命令面板与弹窗校验状态机）+ `ports & adapters`（深化 `raydesk_client::api::User` 为强类型领域管理 **seam**，生产用 HTTP **adapter**，测试用内存假实现 **adapter**）
- **Exact Files & Line Ranges**:
  - `crates/desktop/src/main.rs`: `184-209` (`Desk` 21 个 `pub(crate)` 字段), `223-262` (3 秒轮询守卫), `355-372` (`signed_out` 多字段手工复位), `387-439` (`Desk::key`)
  - `crates/desktop/src/management.rs`: `5-125` (`Action`, `Dialog`, `CommandPalette`, `first_available_device`, `palette_entries`), `128-235` (`update_profile`, `palette_key`, `execute_palette_item`), `656-862` (`edit`, `dismiss`, `dialog_key`, `submit`), `1376-1384` (设备行连接/重试按钮)
  - `crates/client/src/api.rs`: `173-204` (`User::post`, `User::delete` 暴露原始 URL 与 `serde_json::Value`)

#### Problem
1. **`Desk` 是跨 4 个文件裸露内部状态的浅结构**：
   - `main.rs:184-209` 将 21 个字段全部设为 `pub(crate)`，供 `main.rs`、`management.rs`、`sharing.rs`、`remote.rs` 直接读写。每次跨模式迁移（如登出 `signed_out` `main.rs:355`、打开本机共享 `sharing.rs:699`、发起连接 `remote.rs:95`）都必须手工清零 `dialog = None; palette = None; org_menu = false; management = false; status.clear(); revision += 1` 等一串布尔标志，极易遗漏。
2. **仅提取无状态纯函数导致真实交互缺陷藏在 GPUI 回调中（无 locality）**：
   - **命令面板游标漂移**：`CommandPalette`（`management.rs:22-25`）保存 `selected: usize`，但当用户在 `query: Entity<Field>` 中增删过滤字符时，`selected` 从未归零；`palette_key`（`174, 180` 行）直接执行 `(pal.selected + 1) % entries.len()`，在 `pal.selected >= entries.len()` 时产生错误的跳转索引。
   - **同一概念（离线被控机能否发起连接）在三处写出三种矛盾规则**：
     1. 工作台按 `Enter`（`main.rs:425-433`）调用 `first_available_device`（`management.rs:49-55`）：当**组织**内仅有 1 台离线且未占用的**被控机**时**允许连接**（支持早于下次轮询唤醒重连，`tests/reconnect.py:165` 依赖此规则）；
     2. 设备列表行按钮（`management.rs:1376-1384`）：无论**组织**有几台机器，离线行均显示 `"重试"` 且点击后**允许调用 `s.connect`**；
     3. 命令面板按 `Enter`（`execute_palette_item`，`management.rs:205-211`）：硬编码 `if device.online && !device.busy`，即便是唯一保存的离线**被控机**也**直接拒绝**并报错 `"该被控机离线"`！
3. **管理协议细节穿过 `api.rs` 的浅缝隙泄漏进桌面 UI 回调**：
   - `crates/client/src/api.rs` 的 `User` 只提供 `post(path, Value) -> Result<Value>` 与 `delete(path)` 两个薄透传方法（未通过 **deletion test**）；导致 `Desk::submit`（`management.rs:756-862`）在 GPUI 按钮回调内部混杂了表单空白裁剪规则（改密保留原空白、其余 `trim()`）、二次新密码比对、8 种 URL 路径手工拼接（`"/api/orgs/{org}/members/{id}"`）、无类型 `response["code"].as_str()` / `response["id"].as_i64()` 提取以及 GPUI 焦点回退。

#### Deepening Solution
1. **深化 `raydesk_client::api` 的管理操作 interface**：在 `User`（或可注入的管理 **seam**）上提供面向领域概念的强类型方法（修改密码、创建**组织**、凭邀请码加入**组织**、签发**配对码**、签发邀请码、重命名/忘记**被控机**、移除成员），隐藏所有 `"/api/..."` 路径与 JSON 字段结构。
2. **提取 GPUI 无关的桌面工作台状态机深 module（`DesktopHub`）**：集中管理登录态、活动**组织**保持（`update_profile` + `revision` 并发保护）、互斥浮层状态（用单一代数数据类型 `Overlay { None, OrgMenu, Dialog(DialogState), Palette(PaletteState) }` 替代多个可能同时为真的 `Option` / `bool`）、命令面板查询词同步重置游标、弹窗草稿校验，以及统一的**被控机**发起**控制会话**规则。

#### Wins (Locality / Leverage / Test Surface)
- **Locality**：用单一互斥枚举消除 `org_menu`、`dialog`、`palette`、`view_sharing` 之间的组合爆炸；统一全应用发起**控制会话**的判定口径；协议路径不再跨 **seam** 泄漏到桌面视图模块。
- **Leverage & Test Surface**：在生产环境注入 `raydesk_client::api::User` HTTP **adapter**，在测试中注入内存管理 **adapter**，无需启动 Xvfb 与 `xdotool`（`tests/management.py`），即可直接通过 `DesktopHub` 的 **interface** 完整测试登录失效退回、创建/切换**组织**、签发**配对码**、改密踢出、命令面板过滤与游标回绕。

#### Before / After Structure
```mermaid
flowchart TB
  subgraph Before["深化前：Desk 裸字段 + 浅 User::post/delete + 散落规则"]
    M1["main.rs (Desk 21 个 pub(crate) 字段)"] <--> MG1["management.rs (1939 行)"]
    MG1 -->|"手工拼 URL 与 Value['code']"| API1["client::api::User::post / delete (浅透传)"]
    MG1 -.->|"三套不一致连接规则 + 游标漂移"| M1
  end
  subgraph After["深化后：DesktopHub 深模块 + 强类型管理 Seam"]
    VIEW["GPUI 视图渲染与 Field 焦点模块"] -->|"用户输入 / 快捷键"| HUB["DesktopHub (深 module)\n互斥 Overlay · 统一连接规则 · 表单校验 · 命令面板"]
    HUB -->|"领域管理接口 (两个真实 adapter)"| PORT["AccountClient Seam\n(HTTP User Adapter / In-Memory Test Adapter)"]
  end
```

#### ADR Check
- 完全符合 `0001-session-boundary.md`（所有者管理成员与**被控机**登记、成员发起**控制会话**）。

---

### 候选 4：GPUI 被控机共享生命周期与防抢焦授权状态机深化

- **Recommendation strength**: `Strong`
- **Dependency category**: `in-process`（**被控机**共享、60s 授权倒计时、1000ms 防抢焦冷却、**收件箱**通知展开与断线重连退避状态机）+ `ports & adapters`（`serve_once` 宿主会话与 `Machine` 本地凭据存取）
- **Exact Files & Line Ranges**:
  - `crates/desktop/src/sharing.rs`: `9-25` (`consent_key_decision`, `consent_remaining_seconds`), `39-124` (`Sharing` 字段与状态圆点), `144-228` (Wayland `LayerShell` / X11 / Windows 浮窗开启与关闭), `243-478` (`SharingPillWindow`), `480-689` (`ConsentCardWindow`), `691-997` (`Desk` 上的共享控制与 `HostEvent` 循环), `1042-1556` (`Sharing::render` 内嵌重复授权卡)

#### Problem
1. **同一被控机授权与共享生命周期分裂在主窗与两个独立浮窗中**：
   - `Sharing` 结构体本身只管渲染（`1042-1556` 行），所有状态迁移（`pair`, `start_sharing`, `stop_sharing_any`, `decide`, `remove_pairing`, `sharing_key`）却全挂在 `Desk` 上直接改写 `self.sharing.*`。
   - **主窗口与授权浮窗重复实现同一张授权卡片，且 1000ms 防抢焦冷却在鼠标与键盘间不一致**：
     - `consent_key_decision`（`12-18` 行）规定请求到达的前 `1000ms` 内忽略键盘 `Enter`/`Space`（防止本地用户正在输入时弹窗抢走焦点导致误放行），`ConsentCardWindow`（`499-509, 677-686` 行）也据此在 1 秒后才将按钮文案从 `"允许连接"` 变为 `"允许 Enter"`；但两处鼠标 `on_click`（浮窗 `683` 行与主窗内嵌卡 `1272` 行）均未检查冷却状态，且主窗内嵌授权卡（`1216-1278` 行）完全重复编写了倒计时与批准/拒绝按钮。
     - `Escape` 快捷键语义分裂：在 `SharingPillWindow`（`411-420` 行）按 `Escape` 会拒绝待决请求或直接停止共享；在主窗口 `sharing_key`（`743-753` 行）按 `Escape` 则按 `pending -> is_active -> confirm_remove -> leave_sharing` 四级状态退回。
2. **核心安全不变量深埋在 GPUI 异步任务闭包内，无法跨接口测试**：
   - 60 秒超时自动拒绝（`832-854` 行 250ms 轮询协程）、**收件箱**收到文件后胶囊窗从 `276×36` 展开为 `276×58` 持续 10 秒（`118-123, 300-307` 行）、信令正常结束 350ms 重连 vs 异常断开 5s 退避重连（`916-935` 行），以及**停止共享时自动关闭无人值守**（`self.sharing.options.unattended = false`，`945` 行，契合 `0001-session-boundary.md` 中“**无人值守**由本地用户明确启用”的安全不变量）全部写死在 GPUI 协程中，除了两个 6 行算术函数外零单元测试。

#### Deepening Solution
1. **将 `Sharing` 深化为自包含的被控机共享状态机深 module**：私有化全部内部字段，通过窄 **interface** 接收领域事件（配对完成、`HostEvent::{Ready, Request, Active, FileReceived}`、连接断开结果、键盘/点击输入、时钟推进 `tick(Instant)`），统一裁决防抢焦冷却、60s 倒计时到期自动拒绝、10s **收件箱**文件提醒过期、停止共享强制复位**无人值守**，并输出单一声明式的窗口同步目标（`PillWindowState::{Hidden, Compact, ExpandedFile}` + `ConsentWindowState::{Hidden, Visible { user, org, remaining_secs, cooled }}`）。
2. **收敛浮窗生命周期协调器**：用单一幂等窗口同步器根据上述目标状态开关/缩放 `SharingPillWindow` 与 `ConsentCardWindow`，并提取共享的授权内容视图函数消除主窗与浮窗的重复授权卡片代码。

#### Wins (Locality / Leverage / Test Surface)
- **Locality**：**无人值守**复位、1000ms 防抢焦冷却、60s 超时拒绝、10s **收件箱**通知与 `Escape` 优先级只在一处定义，主窗口、共享胶囊窗与授权浮窗天然一致。
- **Leverage & Test Surface**：在纯内存测试中推进虚拟 `Instant` 即可毫秒级验证“0.5s 按回车被防抢焦拦截 -> 1.1s 按回车放行”、“60s 未响应自动发回 `false`”、“收到**收件箱**文件展开 10s 后收起”、“停止共享后**无人值守**自动归零”等全部关键路径，不再只能靠 `tests/sharing.py` 和 `tests/gpui_ux.py` 启动真实 Sway 合成器验证。

#### Before / After Structure
```mermaid
flowchart LR
  subgraph Before["深化前：三个窗口各自读取裸字段并触发 Desk 状态修改"]
    MW["主窗口 Sharing::render\n(内嵌重复授权卡)"] <--> D1["Desk + Sharing 裸字段\n+ 2 个后台 Timer/Loop Task"]
    PW["SharingPillWindow\n(自管 resize 与 Esc)"] <--> D1
    CW["ConsentCardWindow\n(自算倒计时与冷却)"] <--> D1
  end
  subgraph After["深化后：HostSharingCore 深模块驱动幂等浮窗投影"]
    EV["HostEvent / 用户输入 / Instant"] --> HSC["HostSharingCore (深 module)\n配对 · 无人值守复位 · 1s 防抢焦/60s 超时 · 10s 收件箱提醒"]
    HSC -->|"声明式主窗投影 + AuxWindowSpec"| SYNC["GPUI 窗口与视图薄同步器\n(主窗 + 胶囊窗 + 授权窗共用投影)"]
  end
```

#### ADR Check
- 直接强化并守护 `0001-session-boundary.md`（机器登记与**无人值守**为两项独立授权，每次停止共享自动复位**无人值守**，单活动**控制会话**由**被控机**本地确认或**无人值守**放行）。

---

### 候选 5：Web 浏览器主控端控制会话输入冗余与收件箱流控引擎深化

- **Recommendation strength**: `Strong`
- **Dependency category**: `local-substitutable` / `ports & adapters`（将 WebRTC 数据通道发送/缓冲水位与单调时钟抽象为窄传输 **seam**，生产注入 `RTCDataChannel` **adapter**，测试注入内存确定性通道与虚拟时钟 **adapter**）
- **Exact Files & Line Ranges**:
  - `web/session.js`: `6-539` (`connect()` 单一巨型闭包：HUD 四象限磁吸停靠与 3.2s 自动收起 `30-57, 236-351`、`getStats()` 遥测差分 `113-163`、`ADR-0003` 输入副本重传/序号绑定/视频停顿 `refresh` 探测 `353-424`、黑边坐标映射与多键位掩码及滚轮累积/智能粘贴守卫 `426-538`)
  - `web/transfer.js`: `1-413` (`pretty(bytes)` `5-9`、`transfers()` 单一巨型闭包：`16 KiB` 分块、5ms 延迟判据与 3 窗口 `sync`/`written` 流控 `101-147`、接收端 `1 MiB` 刷盘保底 `180-217`、最多 32 项剪贴板拉取 `285-322`、`pasteId` 焦点打断取消 `332-360`)
  - `tests/browser.py`: `140-158` (`exchange_files` 猴子补丁), `251-368` (`delayed_input`, `hold_pointer`, `lost_final_move` 猴子补丁)
  - `tests/large_files.py`: `37-58` (`window.showSaveFilePicker` 猴子补丁)

#### Problem
1. **高密度传输协议状态机被锁死在 DOM 闭包内部，迫使测试篡改浏览器全局原型**：
   - `web/session.js` 与 `web/transfer.js` 实现了非常考究的实时协议逻辑（`ADR-0003` 双通道输入冗余、40ms/90ms 自适应重传退避、`orderedMotion` 按钮序号锚定、`positionedWheel` 多模式滚轮刻度换算、`requestVideoFrameCallback` 画面停顿关键帧请求，以及 `16 KiB` 分块 + 3 窗口 `sync`/`written` 背压流控）。
   - 但这两套状态机完全没有独立的 **module** **interface**——它们全部嵌在 `connect()` 和 `transfers()` 两个直接操作 `$('route')`、`$('file-status')`、`$('progress')`、`$('tools')`、`video.getBoundingClientRect()` 的闭包里。
   - **直接恶果体现在测试套件中**：为了测试丢包重传、乱序去重、拖拽首尾坐标保持以及文件 `sync` 流控，`tests/browser.py`（`140-158`, `251-368` 行）不得不在真实 Chromium 页面中通过 `page.evaluate` **猴子补丁篡改 `RTCDataChannel.prototype.send`**，拦截并重排 JSON 字符串，再在 Xvfb 里等待数百毫秒真实时钟！一旦内部 JSON 序列化时机微调，测试猴子补丁就会脆弱断裂，且无法脱离完整浏览器与 X11 显示进程快速回归协议不变量。
2. **细节不一致**：`web/transfer.js:5-9` 的 `pretty(bytes)` 最高只格式化到 `MiB`（协议允许最大 `8 GiB` 文件，在浏览器列表中会显示为 `8192.0 MiB`，而桌面端 `theme.rs:242-256` 支持 `GiB`）。

#### Deepening Solution
在保持零打包原生 ES Module 架构不变的前提下，将协议核心与 HUD/DOM 绑定拆开为两个可独立测试的深 **module**：
1. **会话输入与重传引擎深 module（如 `web/input_channel.js`）**：封装 `0..65535` 黑边坐标映射、多按键位掩码、三种 `WheelEvent.deltaMode` 刻度累积、`remoteCopy` 智能粘贴状态、`orderedMotion`/`positionedWheel` 协商开关、槽位 `0` 与有序动作 `1..N` 的自适应重传调度及 `refreshVideo` 探测触发条件。通过注入轻量发送与定时器 **seam**（生产接 `control`/`pointer` `RTCDataChannel`，测试接内存队列与可控时钟），使全部 `ADR-0003` 时序不变量具备确定性测试面。
2. **收件箱与剪贴板流控引擎深 module（如 `web/transfer_protocol.js`）**：封装 `send`/`ready`/`sync`/`written`/`end`/`saved` 状态机、`16 KiB` 切片与 3 窗口流控、`1 MiB` 刷盘保底、`pasteId` 取消令牌与含 `GiB` 的字节格式化；DOM 抽屉与 `<progress>` 仅订阅状态回调并传入存储写入 **adapter**（内存 `Blob` vs `FileSystemWritableFileStream`）。

#### Wins (Locality / Leverage / Test Surface)
- **Locality**：`ADR-0003` 的输入可靠性逻辑与 HUD 胶囊四象限拖拽/悬停折叠 UI 彻底分离；**收件箱**流控协议与工具抽屉标签页切换彻底分离。
- **Leverage & Test Surface**：在纯 JS 运行时即可用虚拟时钟在数毫秒内穷尽测试丢包、乱序、64 槽位满载、900ms 过期、90ms 触发刷帧探测、3 窗口 `sync`/`written` 背压与磁盘满报错恢复，无需每次启动 Chromium + Xvfb 并猴子补丁 `RTCDataChannel.prototype.send`（`tests/browser.py` 只需保留端到端连通性冒烟验证）。

#### Before / After Structure
```mermaid
flowchart LR
  subgraph Before["深化前：协议重传/流控与 DOM 操作锁在同一大闭包"]
    C1["connect() 539 行闭包\nHUD 磁吸 + getStats + 输入重传 + 坐标换算"] --> DOMA["$('#session-hud') / video / RTCDataChannel"]
    T1["transfers() 413 行闭包\n16KiB 切片 + 3 窗口 sync 流控 + 抽屉 DOM"] --> DOMB["$('#tools') / $('#progress') / RTCDataChannel"]
    TST1["tests/browser.py"] -.->|"被迫篡改 RTCDataChannel.prototype.send"| DOMA
  end
  subgraph After["深化后：协议深模块通过窄传输 Seam 承接双 Adapter"]
    DOM2["session.js / transfer.js (薄 DOM 与 HUD 绑定)"] --> IC["InputEngine (深 module)\n坐标 · 滚轮 · 副本重传 · 刷帧探测"]
    DOM2 --> TP["TransferEngine (深 module)\n分块 · 3 窗口 sync 背压 · pasteId 取消"]
    IC -->|"Channel Seam"| AD["RTCDataChannel Adapter (生产)\nDeterministic Fake Channel (测试)"]
    TP -->|"Channel + Writer Seam"| AD
  end
```

#### ADR Check
- 100% 忠实保留 `0002-media.md` 与 `0003-repair.md` 的全部线缆格式、重传间隔（4ms / 20ms / 40ms / 90ms / 900ms）及 `{"type":"refresh"}` 探测次数上限（12 次），仅深化 **module** 内部 **seam** 以释放可测试性。

---

### 候选 6：端到端测试夹具与 GPUI 语义驱动模块深化

- **Recommendation strength**: `Strong`
- **Dependency category**: `local-substitutable`（容器内测试后端进程 `raydesk-server`、TURN 中继、Xvfb/Sway 显示环境与原生/浏览器自动化驱动）
- **Exact Files & Line Ranges**:
  - `tests/browser.py`: `16-138`（608 行浏览器验收脚本同时充当 16 个其他脚本的底层工具库）
  - `tests/native.py`: `13-39, 109-128`（320 行原生双显示验收脚本同时充当 8 个其他脚本的辅助库）
  - 硬编码 GPUI 窗口几何与按钮像素坐标散落于 8 个脚本：
    - `tests/management.py`: `12-15, 61-109` (`click(722, 31)`, `click(617, 80)`, `click(671, 80)`, `click(522, 290)`, `click(26, 98)`, `click(26, 433)` + 像素颜色嗅探判断登出)
    - `tests/sharing.py`: `25-118` (`click(727, 16)`, `click(497, 171)`, `(276, 36)`, `(308, 172)`, `(227, 147)`, `click(390, 208)`, `click(390, 284)`, `click(390, 203)`)
    - `tests/native.py`: `42-106, 134-224, 255-266` (`BAR_HEIGHT=26` -> `800x626`/`326`, `(489, 13)`, `(565, 13)`, `(630, 13)`, `(734, 126)`, `(685, 13)`, `(819, 20)`)
    - `tests/native_wayland.py`: `46-106, 154-158`（用 `np.where(bar==[225,29,72])` 搜索红色断开按钮像素再硬减 `116`/`181`/`257` 像素点击工具栏）
    - `tests/gpui_ux.py`: `16-31, 157-196, 297-488`（重复 Sway 合成器搭建 + 15+ 处硬编码坐标）
    - `tests/handoff.py`: `66-85` (`1422, 13`, `1526, 126`)
    - `tests/reconnect.py`: `125-171` (`746, 80`, `800, 626`, `400, 326` + RGB 阈值嗅探回主控台)
    - `tests/perf.py`: `79-91, 211-265, 355`（重复 Sway 搭建 + `WIDTH-150, 13`、`WIDTH-46, 126`、`WIDTH-54, 80`、`HEIGHT+26`）

#### Problem
1. **极低的布局变更 locality（改一个按钮宽度或顶栏高度需同步排查 8 个 Python 文件）**：
   - 同一个 GPUI 会话顶栏 `[文件]` 按钮与抽屉首行 `[下载]` 按钮，在 `native.py` 写死为 `(630, 13)` / `(734, 126)`，在 `gpui_ux.py` 写死为 `(630, 13)`，在 `handoff.py` 写死为 `(1422, 13)` / `(1526, 126)`，在 `perf.py` 写死为 `(WIDTH-150, 13)` / `(WIDTH-46, 126)`，在 `native_wayland.py` 又写成从红色断开按钮中心向左偏移 `116` 像素！
   - 同一个 `BAR_HEIGHT = 26` 硬编码在 `native.py`、`reconnect.py`、`perf.py` 的十几处窗口尺寸与点击纵坐标中；52px 侧栏、登录顶栏 `[本机共享]` `(727, 16)`、共享预设与浮窗按钮坐标在 `management.py`、`sharing.py`、`gpui_ux.py` 中多处重复。任何一次 UI 细节调整都会引发整套验收脚本的连锁坐标雪崩。
2. **测试脚本与测试基础设施职责混杂，底层编排重复 4–5 套**：
   - `tests/browser.py` 与 `tests/native.py` 既是顶层重型测试脚本，又是被 16 个文件交叉 `import` 的工具箱。
   - `xdo()` 调用封装重复定义 5 次；`^Raydesk$` 主窗口查找等待循环重复 4 次；嵌套 Sway Wayland 合成器配置与 socket 探活在 `gpui_ux.py` 与 `perf.py` 重复实现；注册测试**账号**并签发**配对码**在 `browser.py`、`native.py`、`management.py`、`gpui_ux.py`、`web_ux.py` 中各有不同写法。

#### Deepening Solution
构建独立的测试支撑深 **module**（如 `tests/harness.py` + `tests/gpui_driver.py`）：
1. **环境与账号编排深 module (`tests/harness.py`)**：集中封装 `process`、`wait_for`、`server`、`network` (TURN)、`x11_display`、`sway_compositor`、快速 HTTP **账号**注册/**组织**创建/**配对码**签发客户端，以及 `raydesk-host` 启停夹具；使 `tests/browser.py` 和 `tests/native.py` 恢复为纯粹的验收用例文件。
2. **GPUI 语义窗口驱动深 module (`tests/gpui_driver.py`)**：以窄领域动作 **interface**（如 `login(user, password)`, `switch_nav(tab)`, `click_add_device()`, `open_sharing()`, `select_fps_preset(fps)`, `toggle_unattended()`, `approve_consent()`, `toggle_session_drawer()`, `download_inbox_row(index)`, `push_clipboard()`, `pull_clipboard()`, `canvas_point(rx, ry)`）隐藏所有像素坐标与 X11/Wayland 截图/窗口几何换算——所有相对锚点（顶栏高度 `26`、侧栏宽度 `52`、右对齐按钮相对当前窗口宽度的偏移、浮窗尺寸 `276×36` / `308×172`）在全仓库唯一一处计算。

#### Wins (Locality / Leverage / Test Surface)
- **Locality**：GPUI 顶栏、侧栏、弹窗或浮窗的任何尺寸调整，只需更新 `tests/gpui_driver.py` 一处锚点常量，8+ 个端到端脚本零修改即可适配。
- **Leverage**：新增原生或跨端验收测试时直接调用领域级动作 **interface**，无需重新推算 `780 - 12 - 74 - 6 - 24` 这类像素算术或复制 Sway/Xvfb 启动样板。

#### Before / After Structure
```mermaid
flowchart TB
  subgraph Before["深化前：16 个测试交叉导入顶层测试文件并硬编码像素坐标"]
    B1["tests/browser.py (608 行测试 + 杂物工具)"]
    N1["tests/native.py (320 行测试 + 杂物工具)"]
    MGT["management.py\nclick(722,31) / click(617,80)"] --> B1 & N1
    SHR["sharing.py\nclick(727,16) / (227,147)"] --> B1 & N1
    GUX["gpui_ux.py\n自建 Sway + 15 处硬编码坐标"] --> B1
    PRF["perf.py\n自建 Sway + WIDTH-150,13"] --> B1 & N1
    HND["handoff.py / reconnect.py / native_wayland.py"] --> B1 & N1
  end
  subgraph After["深化后：独立测试夹具深模块与单一 GPUI 几何/动作驱动"]
    HAR["tests/harness.py (深 module)\nServer · TURN · Xvfb/Sway · HTTP 账号/配对码客户端"]
    DRV["tests/gpui_driver.py (深 module)\n语义动作接口 + 唯一窗口几何锚点换算"]
    SUITES["browser.py · native.py · management.py · sharing.py\ngpui_ux.py · handoff.py · reconnect.py · perf.py"] --> HAR & DRV
  end
```

#### ADR Check
- 纯测试基础设施深化，不改动产品协议，完整保留 `0001`–`0003` 全部真实容器、双 X11/Wayland 合成器与网络损伤验收覆盖度。

---

### 候选 7：Linux 零拷贝视频呈现与 Wayland 剪贴板管道缝隙解耦

- **Recommendation strength**: `Worth exploring`
- **Dependency category**: `local-substitutable`（X11 MIT-SHM 共享像素图与 Wayland `wl_shm` + `wp_viewporter` 子表面）
- **Exact Files & Line Ranges**:
  - `crates/desktop/src/selection.rs`: `38-66` (`Selection::new` 严格绑定 `WlDataDeviceManager` v3 / `WlSeat` v5，并附带 `Selection::video` 构造视频呈现器)
  - `crates/desktop/src/wayland.rs`: `106-150, 202-271` (`wayland::Output` 实现 `remote::Output`)
  - `crates/desktop/src/x11.rs`: `53-116, 325-363` (`x11::Output` 实现 `remote::Output` 及内部 2x 双线性放大 `double`)
  - `crates/desktop/src/remote.rs`: `11-34, 103-110, 947-990, 1272-1286` (`Output` **seam**、`native_rect` 泄漏缩放约束、12 处 `#[cfg(target_os = "linux")]`)
  - `crates/desktop/src/main.rs`: `5-12, 203-206, 226-229, 290-294, 596-598`（5 处 `#[cfg(target_os = "linux")]` 及 3s 账号轮询顺带驱动 `selection.dispatch()`）

#### Problem
1. **职责倒置：Wayland 视频零拷贝呈现器寄生在剪贴板模块 `Selection` 上**：
   - 在 `Desk::connect`（`remote.rs:104-110`）中，Wayland 视频输出通过 `self.selection.as_ref().and_then(|s| s.video(w))` 创建，原因仅仅是复用 `Selection` 绑定的外部 `wayland_client::Connection` 与 `GlobalList`。若某个 Wayland 合成器未满足 `WlDataDeviceManager` `3..=3` 或 `WlSeat` `5..=5` 版本约束导致 `Selection::new` 返回 `None`，**Wayland 零拷贝视频子表面也会随之静默失效**。此外，Wayland 剪贴板队列派发被塞进了 `Desk::new` 的 3 秒**账号**资料轮询循环（`main.rs:226-229`）。
2. **`remote::Output` 缝隙将具体 adapter 的缩放能力约束泄漏到了调用方 `Remote::native_rect`**：
   - `remote::Output` 是一个拥有 `x11::Output` 与 `wayland::Output` 两个真实生产 **adapter** 的有效 **seam**，但 `Remote::native_rect`（`remote.rs:948-990`）却在调用方替 X11 检查 `width == src_w || width == 2 * src_w`（因为知道 `x11.rs` 内部只实现了 1x 与 2x 放大），又替 Wayland 判断 `compositor_scales()` 为真时传逻辑像素、否则乘 `scale_factor()`！
   - 同时，平台分支未被封装在统一跨平台 **interface** 后，导致 `main.rs` 和 `remote.rs` 散布 17 处 `#[cfg(target_os = "linux")]`，甚至改变了 `Remote::render` 的函数签名（`remote.rs:1272`）。

#### Deepening Solution
建立跨平台统一签名的原生桌面集成深 **module**（如 `crates/desktop/src/platform_host.rs` 或 `native_io.rs`）：
- 在 Linux 下独立提取共享的 `WaylandSession`（仅持有外部 `wl_display` 连接与 `GlobalList`），分别独立构造 `wayland::Output`（或回退 `x11::Output`）与 `Selection`，互不绑架失败路径。
- 深化 `Output` **interface**：调用方只传入画布逻辑 `Bounds`、窗口 `scale_factor`、源视频分辨率以及“当前是否允许直通覆盖”布尔值；由 `x11::Output` 和 `wayland::Output` 各自在 **implementation** 内部决定坐标缩放与是否支持当前倍率（1x/2x vs `wp_viewporter` 任意缩放）。
- 非 Linux 平台提供统一签名的零开销空操作 **implementation**，彻底清除 `main.rs` 与 `remote.rs` 中的 17 处 `#[cfg(target_os = "linux")]`。

#### Wins (Locality / Leverage / Test Surface)
- **Locality**：X11 1x/2x 缩放限制留在 `x11.rs` 内，Wayland 视口缩放留在 `wayland.rs` 内，平台条件编译集中在一处模块入口，Wayland 视频直通不再受剪贴板协议版本牵连。
- **Leverage**：`main.rs` 与 `remote.rs` 在 Windows 与 Linux 上拥有完全一致的结构体字段与方法签名，跨平台编译检查更直接。

#### Before / After Structure
```mermaid
flowchart LR
  subgraph Before["深化前：Wayland 视频寄生于剪贴板，缩放细节与 cfg 宏外泄"]
    DESK1["main.rs / remote.rs\n(17 处 #[cfg(linux)] + native_rect 硬编码 2x 规则)"] --> SEL1["selection::Selection\n(剪贴板绑定失败则视频连带失效)"]
    SEL1 --> WL1["wayland::Output"]
    DESK1 --> X1["x11::Output"]
  end
  subgraph After["深化后：跨平台统一 NativeHost 缝隙 + 自治的 Output Adapters"]
    DESK2["main.rs / remote.rs\n(零 #[cfg] · 传逻辑 Bounds 与遮罩状态)"] --> NH["NativeSurface & Clipboard Seam"]
    NH --> WLC["Wayland Display Context"]
    WLC --> WL2["wayland::Output (自管 wp_viewporter)"]
    WLC --> SEL2["wayland::Selection (独立降级)"]
    NH --> X2["x11::Output (自管 1x/2x SHM 判定)"]
    NH --> WIN["非 Linux 空操作实现"]
  end
```

#### ADR Check
- 完全符合 `0002-media.md`（原生主控端共享显示缓冲区与缩放转换）。

---

### 候选 8：桌面端领域格式化/匹配逻辑与主题资产归位及共享契约收敛

- **Recommendation strength**: `Speculative`
- **Dependency category**: `in-process`
- **Exact Files & Line Ranges**:
  - `crates/desktop/src/theme.rs`: `212-298` (`device_status_for`, `format_bytes`, `format_mbps`, `format_telemetry`, `fuzzy_match` 混居在视觉色板与 28 个内嵌 SVG 图标字节表之间)
  - `crates/desktop/src/remote.rs`: `111, 550`（作为**主控端**却跨职责导入 `raydesk_client::host::HostOptions::default().inbox` 获取本地下载目录）
  - `crates/shared/src/lib.rs`: `20-41` (`Org.role` 与 `Member.role` 为裸 `String`，导致桌面端 `management.rs:89, 1185, 1399, 1525` 到处散落 `role == "owner"` 字符串比较)

#### Problem
- 因为此前 `management.rs` 与 `remote.rs` 紧耦合 GPUI `Window` 不便放测试，开发者把**被控机**状态判定、遥测文本拼装、字节单位换算与命令面板子序列模糊匹配全都塞进了 `theme.rs`；同时**主控端**下载目录借用了**被控机** `HostOptions::default().inbox`，**组织**角色用裸字符串 `"owner"` / `"member"` 在多处重复判断。
- 单独为此建新 crate 收益有限（Ponytail / YAGNI），但若与候选 1、候选 3 同步推进，顺手将这些领域规则归位能进一步厘清职责。

#### Deepening Solution
- 在执行候选 1 与候选 3 时，让 `theme.rs` 回归纯粹的视觉色板、字号尺寸常量与 SVG 图标资源表；将 `fuzzy_match`、`device_status` 归入桌面工作台深 **module**，将 `format_telemetry`、`format_mbps` 归入会话深 **module**；在 `raydesk-shared`（或 `raydesk-client` 公共路径函数）中收敛强类型角色枚举 `Role::{Owner, Member}` 与默认**收件箱**路径函数 `default_inbox_dir()`，并同步补齐 `web/transfer.js` 的 `GiB` 字节格式化。

#### Wins (Locality / Leverage / Test Surface)
- **Locality**：视觉主题文件只管视觉Token，领域规则回到各自所属的领域深 **module**，消除 `"owner"` 魔法字符串与**主控端**对 `host::HostOptions` 的反向依赖。

#### Before / After Structure
```
Before: theme.rs = [Light/Dark 色板 + SVG 图标字节] + [fuzzy_match + format_telemetry + device_status]
        remote.rs (主控端) ──借用──> client::host::HostOptions::default().inbox
After : theme.rs = [Light/Dark 色板 + 尺寸常量 + SVG 图标字节]
        DesktopHub / SessionCore = [拥有各自的领域匹配、状态与遥测格式化]
        shared / client = [Role 枚举 + default_inbox_dir()]
```

#### ADR Check
- 无任何冲突。

---

## 首要行动建议（Top Recommendation）

建议按**“先捕获已暴露真实状态缺陷的纯内存深模块，再立起测试夹具杠杆”**的顺序推进前三步：

1. **第一步先做候选 1（GPUI `remote.rs` 控制会话状态机深化）与候选 2（Web `web/app.js` 三栏工作台状态模块深化）**：
   - 这两项都是 **`in-process` 依赖**（改造风险最低、无需等待跨网络模块重构），且在本次探索中**均已揪出线上真实存在却被浅结构掩盖的状态失步缺陷**（GPUI 拖拽外部文件时 `drag_active` 永不为真导致零拷贝子表面不退让 + 全屏提示 4s 过期不自动恢复零拷贝表面；Web 端筛选**被控机**后右侧检查器、方向键导航与 `Enter` 直连仍作用于被隐藏的机器）。将它们深化为窄 **interface** 深 **module** 能立刻用毫秒级单元测试锁死修复并产生直接质量收益。
2. **第二步推进候选 6（`tests/*.py` 测试夹具与 GPUI 语义驱动深化）**：
   - 在继续重构 `management.rs`（候选 3）与 `sharing.rs`（候选 4）之前，先把散落在 8+ 个 Python 脚本中的硬编码 GPUI 像素坐标与进程编排收拢到单一 `harness` + `gpui_driver` 深 **module**，为后续全部桌面端与跨端深化提供高 **locality**、高 **leverage** 的回归安全网。
3. **第三步推进候选 3（GPUI 工作台与组织管理深化）、候选 4（GPUI 被控机共享与防抢焦授权深化）及候选 5（Web 会话输入重传与收件箱流控引擎深化）**：
   - 将桌面端与浏览器端剩余的大型 UI 闭包状态机全部沉淀到可独立跨 **interface** 验证的深 **module** 中，并视需要跟进候选 7 的 Linux 呈现/剪贴板 **seam** 清理。
