# Raydesk 核心客户端、传输协议、信令服务端与共享领域模型深模块架构勘探报告

- **勘探范围**：`crates/shared/`、`crates/server/`（含 `tests/api.rs`）、`crates/client/`（含 `tests/` 与 `bin/raydesk-host.rs`），并交叉核对跨模块调用方 `crates/desktop/` 与 `web/`。
- **架构词汇纪律**：严格使用 `codebase-design` 词汇（**module**、**interface**、**implementation**、**depth**、**deep**、**shallow**、**seam**、**adapter**、**leverage**、**locality**）与 `GLOSSARY.md` 领域词汇（**账号**、**组织**、**被控机**、**主控端**、**配对码**、**控制会话**、**无人值守**、**收件箱**）。
- **ADR 基线**：完全遵循 `0001`（信令连接绑定**控制会话**生命周期与单会话独占）、`0002`（原生与浏览器**主控端**共用 WebRTC ICE/DTLS/TURN 及 H.264/VP8 媒体协商与自适应码率/分辨率）、`0003`（`repair-v1` 异或冗余、双通道控制指令排序去重、`RDSK` SRTCP 输入补发与浏览器 `refresh` 恢复）。所有深化建议保持既有网络报文格式不变。

---

## 0. 已具备高 Depth 的现有模块（保持不动 · YAGNI）

在扫描过程中，以下 **module** 已经展现出极佳的 **depth**（窄 **interface** 隐藏大量复杂 **implementation**，且可直接通过外部 **interface** 测试），无需拆分或包裹：

1. **编解码与零拷贝显示缓冲模块（`crates/client/src/codec/`）**：`Encoder`（`reopen` / `encode` / `refresh` / `bitrate` / `size`）与 `Decoder`（`new` / `decode_to_display`）通过极小的 **interface** 隐藏了 FFmpeg、VA-API、动态加载 NVENC/NVDEC、OpenH264 多切片策略、AVX2 加速的 I420→BGRA 任意比例面积滤波缩放以及 `DisplayBuffer` 引用计数零拷贝退役逻辑，并在 `crates/client/tests/codec.rs` 中直接通过该 **interface** 完成验证。
2. **单包异或修复编解码模块（`crates/client/src/repair.rs`）**：`encode` 与 `History::remember` / `recover` 以 2 个核心操作完整封装 16 包分组异或、序号回绕与帧尾 marker 还原，完全 **in-process** 且测试完备。

---

## 1. 候选深化机会总览（按优先级排序）

| 排名 | 候选标题 | 推荐强度 | 依赖类别 | 核心痛点与收益 |
| --- | --- | --- | --- | --- |
| **#1** | 深化**控制会话**信令协议、协商握手与服务端在线**被控机**注册表模块 | `Strong` | `ports & adapters` + `in-process` | 消除横跨 5 个 Rust 文件的 `serde_json::Value` 裸字符串信令与 `Option<Option<Sender>>` 状态泄漏，让握手与超时/限流策略可 **in-process** 确定性测试 |
| **#2** | 统一双向**控制会话**输入可靠性、指针合并与本机按键生命周期模块 | `Strong` | `in-process` | 将散落在 `viewer/mod.rs`、`input_wire.rs`、`feedback.rs`、`host.rs`、`platform/mod.rs` 的双通道+SRTCP 输入状态机收敛为单一深模块，填补发送端与 `Controls` 零单测空白 |
| **#3** | 深化**账号**与**组织**管理客户端及共享领域契约模块 | `Strong` | `ports & adapters` + `local-substitutable` | 废除 `User::post(path, Value)` / `delete(path)` 浅层透传，将 URL 路由、`Role` 枚举、**配对码**/成员请求响应结构与校验规则收敛进 `raydesk-shared` 与类型化 `User` **interface** |
| **#4** | 将**主控端** RTP 视频重排、H.264 组帧、FEC 恢复与 NACK/PLI 反馈深化为单一 **in-process** 组帧模块 | `Strong` | `in-process` | 解除 `Reorder` 与 `AccessUnit` 对实时 WebRTC `TrackRemote` / `RTCPeerConnection` 副作用的直接耦合，消除 55ms 窗口、512 包跳变与 RFC 6184 分片重组零单测盲区 |
| **#5** | 收敛**被控机**自适应采集调度、半分辨率缩放与静止画面精化策略模块 | `Worth exploring` | `in-process` | 解决 `rate.rs` 与 `host.rs::produce`/`stream` 各持一半自适应状态导致的 **locality** 断裂，使 2s 带宽探测保护期、文本精化帧与分批平滑节奏可无阻塞测试 |
| **#6** | 解除 `host ↔ transfer ↔ viewer` 循环依赖并内聚**收件箱**与数据通道传输模块 | `Worth exploring` | `local-substitutable` + `ports & adapters` | 将散落在 `wire.rs` 的**收件箱**目录分页枚举收回 `transfer/mod.rs`，在 `Wire` 内部引入双 **adapter** 通道 **seam**，无需拉起完整 WebRTC ICE 即可测试传输异常与批次恢复 |
| **#7** | 为服务端**账号**会话、**配对码**过期与登录限流引入可控时钟 **seam** | `Worth exploring` | `local-substitutable` | 保留捆绑 SQLite `:memory:` 本地替身（不加多余存储抽象），通过窄时钟 **seam** 让 10 分钟**配对码**过期、24 小时会话失效与 60 秒限流窗口首次具备确定性测试 |

---

## Candidate #1：深化**控制会话**信令协议、协商握手与服务端在线**被控机**注册表模块

- **Recommendation strength**: `Strong`
- **Dependency category**: `ports & adapters`（跨网络信令传输注入双 **adapter**：生产 WebSocket + 测试内存双工通道）+ `in-process`（共享信令类型与服务端**被控机**注册表状态机）
- **Exact Files & Line Ranges**:
  - `crates/shared/src/lib.rs:1-49`（缺少任何信令报文与协商能力类型）
  - `crates/client/src/signal.rs:1-74`（`Signal` 浅层透传裸 `mpsc::Receiver<Value>` / `Sender<Value>`）
  - `crates/client/src/peer.rs:56-107, 159-255`（`Remote::receive` 暂存候选、手写 `start["iceServers"]` 解析、原地修改 SDP `Value` 注入能力字段）
  - `crates/client/src/host.rs:76-119, 174-179`（手写 `"authorization"` 头与 `"ready"` → `"request"` → `"accept"` → `"start"` → `"offer"` 步骤编排）
  - `crates/client/src/viewer/mod.rs:167-177, 232`（手写 `"/api/control/{device}"`、`"cookie"` 头与 `"start"` 等待）
  - `crates/server/src/signal.rs:13-267`（裸 `type Hosts = Arc<Mutex<HashMap<i64, Option<oneshot::Sender<Call>>>>>`、无类型 JSON 转发、60s/15s/256 条限制与 TURN 凭证签发混写于 Axum WebSocket 回调中）
  - `crates/server/src/lib.rs:50-51, 265-276`（`me` 在 SQLite 行遍历内逐行锁 `app.hosts` 并用 `Option::is_none` 反推 `online`/`busy`）
  - `crates/server/src/orgs.rs:195-203`（`forget` 删除设备记录后未同步驱逐 `Hosts` 中的空闲连接）
  - 跨端契约参照：`web/session.js:11-13, 156-221`

### Problem

1. **`crates/client/src/signal.rs` 未通过删除测试（典型 Shallow Module）**：`Signal` 的 **interface** 暴露了裸 `incoming: mpsc::Receiver<Value>`、`outgoing: mpsc::Sender<Value>`，还要求调用方自己拼接 `"authorization"` / `"cookie"` 请求头与 `"/api/host"` / `"/api/control/{device}"` 路径。删除 `Signal` 并不会暴露被隐藏的领域规则，因为所有状态顺序和报文结构原本就散落在调用方。
2. **信令协议缺乏 Locality，不变量跨越 5 个模块泄漏**：理解一次**控制会话**的建立需要在 `crates/server/src/signal.rs`、`crates/client/src/signal.rs`、`crates/client/src/peer.rs`、`crates/client/src/host.rs`、`crates/client/src/viewer/mod.rs`（以及 `web/session.js`）之间来回跳转。所有报文（`ready`、`request`、`accept`、`start`、`offer`、`answer`、`candidate`）以及附着在 SDP JSON 上的能力标志（`orderedMotion: bool`、`positionedWheel: bool`、`refreshVideo: bool`、`inputFeedback: 1`）全靠手写字符串键和动态 `serde_json::Value` 拼接。其中 `peer.rs:240` 在应答中写入 `"refreshVideo": true`，但 `peer.rs:62-66` 的 `InputCapabilities` 甚至没有对应字段，整型 `1` 与布尔 `true` 混用也没有类型约束。
3. **服务端 `Hosts` 数据结构越过 Seam 泄漏内部编码**：`crates/server/src/signal.rs:13` 将在线**被控机**表暴露为裸类型别名 `Arc<Mutex<HashMap<i64, Option<oneshot::Sender<Call>>>>>`。`crates/server/src/lib.rs:269` 在持有 `app.db` 互斥锁遍历设备查询结果时，逐行获取 `app.hosts` 锁，并用极其隐晦的 `.get(&id).map(Option::is_none)` 解码三种业务状态（无键 = 离线，`Some(Some(_))` = 在线空闲，`Some(None)` = 正在进行**控制会话**）。同时，**组织**所有者调用 `orgs::forget`（`orgs.rs:195`）或**被控机**调用 `signal::unpair`（`signal.rs:39`）删除数据库记录时，无法通过窄 **interface** 立即摘除 `Hosts` 注册项，只能等 `wait_for_viewer` 每 2 秒轮询数据库才被动退出。
4. **信令状态机与 Axum WebSocket I/O 紧耦合导致异常分支难以测试**：60 秒授权确认超时、15 秒心跳失联断开、单次会话最多 256 条信令报文上限、未接受前非法报文拒绝等规则直接嵌在 `axum::extract::ws::WebSocket` 循环中，测试必须启动真实 TCP 端口与 WebSocket 客户端。

### Deepening Solution

1. **在 `crates/shared` 中建立类型化信令与能力模型**：定义与现有 JSON 线格式 100% 兼容（兼容 `web/session.js` 浏览器**主控端**）的信令报文枚举（如服务端下发的 `ready` / `request` / `start`、**被控机**与**主控端**收发的 `accept` / `offer` / `answer` / `candidate`）、`IceServer` 配置与 `SessionCapabilities` 结构（统一封装 `orderedMotion`、`positionedWheel`、`refreshVideo`、`inputFeedback` 的序列化细节）。
2. **在 `crates/client` 中合并 `signal.rs` 与 `peer.rs` 的握手编排**：对外不再暴露裸 `Value` 通道或 HTTP 头字符串，而是针对**被控机**和**主控端**提供角色化的**控制会话**握手 **interface**（内部封装候选早到暂存、认证头构造、同意/拒绝流转与 SDP 能力读写）；在内部传输 **seam** 提供 WebSocket 生产 **adapter** 与内存通道测试 **adapter**。
3. **在 `crates/server/src/signal.rs` 中将 `Hosts` 深化为独立模块**：用窄 **interface**（登记在线、快照查询某组设备的在线/忙碌状态、配对**主控端**呼叫并支持短暂重连等待、在撤销登记时立即驱逐）隐藏内部 `HashMap` 与 `Notify` 同步细节，消除 `lib.rs` 在持有数据库锁期间反复锁 `hosts` 的交叉锁路径；同时将**控制会话**信令中继规则（状态转换、256 条上限、授权重验与超时判定）与底层 Axum `WebSocket` 帧读写分离。

### Wins (Locality, Leverage & Test Surface)

- **Locality**：信令字段名、能力标志序列化格式集中在 `crates/shared` 一处；在线/忙碌状态与单会话互斥不变量完全收敛在服务端注册表 **module** 内，不再泄漏 `Option<Option<Sender>>` 编码。
- **Leverage**：`host.rs`、`viewer/mod.rs`、`peer.rs` 与 `server/src/signal.rs` 共享同一套强类型信令契约，新增或修改协商能力只需改一处类型定义即可获得编译器全链路检查。
- **Test Surface**：保留少量端到端 WebSocket 冒烟测试的同时，可直接通过内存传输 **adapter** 与注册表 **interface** 在毫秒级确定性验证：候选早于 SDP 到达的缓存上限（64 条）、256 条信令风暴熔断、60 秒未确认超时、撤销设备登记瞬间驱逐在线状态、以及并发**主控端**抢占时的 409 冲突行为。

### Before / After Diagram Structure

```mermaid
flowchart LR
  subgraph Before["深化前：5 个浅层位置共享裸 serde_json::Value 与裸 HashMap"]
    H1["client::host.rs\n手写 Bearer 头 + ready/request/accept/start"] --> S1["client::signal.rs\n浅层 Value 通道"]
    V1["client::viewer/mod.rs\n手写 Cookie 头 + start"] --> S1
    H1 --> P1["client::peer.rs\n原地篡改 SDP Value 注入能力键"]
    V1 --> P1
    SS1["server::signal.rs\nWebSocket 循环混写 JSON 校验 + TURN 签发"] <--> HM["裸 Hosts 类型别名\nHashMap<i64, Option<Sender>>"]
    SL1["server::lib.rs::me\n持 DB 锁逐行读 Option::is_none"] --> HM
  end

  subgraph After["深化后：共享强类型信令契约 + 角色化握手深模块 + 封装注册表"]
    SH["raydesk_shared::signal\n强类型信令报文 + IceServer + SessionCapabilities"]
    CS["client::session_handshake\n窄角色化握手与协商 Interface\n(内部 WebSocket / 内存双 Adapter)"]
    SR["server::HostRegistry & SignalRelay\n窄注册/抢占/驱逐/状态快照 Interface"]
    SH --> CS
    SH --> SR
  end
```

### ADR Alignment Check

- **完全符合 ADR-0001、ADR-0002、ADR-0003**：信令继续承载**控制会话**的唯一准入、保活与即时撤权（ADR-0001），JSON 线格式与 `iceServers`、`orderedMotion`、`positionedWheel`、`refreshVideo`、`inputFeedback=1` 字段与浏览器 `web/session.js` 完全兼容（ADR-0002/0003），零协议破坏。

---

## Candidate #2：统一双向**控制会话**输入可靠性、指针合并与本机按键生命周期模块

- **Recommendation strength**: `Strong`
- **Dependency category**: `in-process`（纯状态机与时间驱动逻辑，加上 `platform::Controls` 现有的 4 个跨平台 `Inject` **adapter** + 测试记录 **adapter**）
- **Exact Files & Line Ranges**:
  - `crates/client/src/viewer/mod.rs:116-123, 206-217, 253-355`（嵌在 `Session::run` 内部长达 105 行的**主控端**发送、序号分配、能力降级、重传定时器与十进制确认取消逻辑）
  - `crates/client/src/input_wire.rs:1-109`（仅包含接收端 `Message::parse` 与 `Sequence::deliver`，无任何自身单元测试）
  - `crates/client/src/input_wire/feedback.rs:1-208`（`Pending` SRTCP `RDSK` APP 复合包重传队列与 `recover` 解析）
  - `crates/client/src/host.rs:124-128, 142-173, 206-225, 293-303`（在数据通道回调与 RTCP 循环中手写 `br#"{"type":"refresh"}"#` 匹配、十进制确认回复、RTCP 复合包向下转型恢复）
  - `crates/client/src/platform/mod.rs:97-225`（网络 JSON `Input` 枚举与网络 `seq: u32` 定义在 `platform` 中；`Controls` 按键/鼠标状态跟踪与 `Drop` 自动释放逻辑无独立单测）

### Problem

1. **同一协议的发送端与接收端被拆散在 5 个文件中（严重缺乏 Locality）**：ADR-0003 规定的控制指令可靠性机制（有序 `control` + 无序 `pointer` 提前副本 + 十进制序号确认 + `orderedMotion` 拖拽屏障 + `positionedWheel` 定位滚轮降级 + `RDSK` SRTCP 拥塞补发）是一个高度内聚的双端协议：
   - 接收端排序去重 `Sequence` 在 `input_wire.rs`；
   - SRTCP 补发打包在 `input_wire/feedback.rs`；
   - **主控端**发送状态机（`order` 递增、槽位 `MOTION = 0` 覆盖旧移动、`after_pointer` 拖拽屏障、`WheelAt` 向 `Wheel` 降级、有序指令 `4ms → 90ms..900ms` 重试、静止指针 `20ms → +80ms → +450ms` 补发、`COPY_LIMIT=64` 上限、收到十进制确认后同时清理 `copies` 与 `feedback`）却硬编码在 `viewer/mod.rs:253-355` 的异步会话主循环里；
   - **被控机**收到副本后的十进制确认回写、`{"type":"refresh"}` 拦截与 RTCP 恢复分发又散落在 `host.rs`；
   - 网络报文结构 `Input`（含网络序号 `seq: u32`）反而定义在操作系统注入模块 `platform/mod.rs` 中，导致 `input_wire.rs:71` 与 `platform/mod.rs:157` 两处重复实现 `seq.wrapping_sub(...) as i32 <= 0` 回绕比较。
2. **核心状态机因嵌在 WebRTC I/O 循环内而处于零 Rust 单测状态**：因为**主控端**输入发送逻辑与 `RTCDataChannel`、`tokio::time::sleep_until` 直接绑死在 `viewer/mod.rs`，Rust 测试套件中**没有任何测试**覆盖原生**主控端**的 `orderedMotion` 拖拽序号绑定、`WheelAt` 能力降级、静止指针 `[20, 80, 450]ms` 阶梯补发、确认取消联动等关键行为（目前仅靠重量级容器浏览器脚本间接覆盖 JS 版实现）。
3. **`platform::Controls` 已有真实多 Adapter Seam 却未通过其 Interface 测试**：`platform/mod.rs:134` 的内部 `Inject` **seam** 拥有 4 个生产 **adapter**（`x11::Pointer`、`wlr::VirtualInput`、`portal::PortalInput`、`win::KeyboardMouse`），完全符合“两个以上 **adapter** 即真实 **seam**”原则，但 `Controls::apply` 的重复抬键忽略、滚轮 `[-8, 8]` 限幅、失焦 `Reset` 与断开 `Drop` 自动释放仍按下的键鼠等不变量却没有任何 **in-process** 测试（仅在 `#[ignore]` 的真实 X11 测试中顺带触及）。

### Deepening Solution

1. **将 `input_wire` 深化为完整的双向控制指令协议深模块**：
   - 将网络报文模型（及能力协商后的发送/接收规则）统一归入 `input_wire`。
   - 提供**主控端**发送状态机（接收 `SessionCapabilities`、输入事件、确认号与显式 `Instant`，内部直接联动 `feedback::Pending`，返回需向 `control`/`pointer` 发出的数据与下一次唤醒时间点，无 I/O 副作用）。
   - 提供**被控机**接收状态机（统一处理 `control` 报文、`pointer` 报文与 RTCP `RDSK` 报文，内部完成 `refresh` 识别、十进制确认生成与 `Sequence` 顺序投递）。
2. **厘清 `input_wire` 与 `platform::Controls` 的职责 Seam，并为 `Controls` 补齐基于 `Inject` 测试 Adapter 的接口测试**：`Controls` 专注于本机物理键位映射、按下集合维护与 `Reset`/`Drop` 释放安全保障。

### Wins (Locality, Leverage & Test Surface)

- **Locality**：所有控制指令序号、拖拽屏障、滚轮降级、重传退避、确认与 SRTCP 补发规则全部集中在 `crates/client/src/input_wire/` 一个 **module** 内；修改任一输入协议细节无需同时翻改 `viewer/mod.rs`、`host.rs` 和 `platform/mod.rs`。
- **Leverage**：`viewer/mod.rs` 减少约 100 行复杂定时器与 `BTreeMap` 账本代码，`host.rs` 无需手写字节匹配 `{"type":"refresh"}` 或解析确认号。
- **Test Surface**：可在 **in-process** 环境下将发送状态机与接收状态机直接对接，注入任意丢包、乱序、SCTP 停顿与虚拟时钟推进，在微秒内确定性验证拖拽按下/移动/松开乱序还原、滚轮降级、64 条窗口饱和与 `Controls` 断连自动松键。

### Before / After Diagram Structure

```mermaid
flowchart TB
  subgraph Before["深化前：同一输入协议散落 5 处，发送端与 Controls 无单测"]
    VM["viewer/mod.rs (105 行内联)\norder / MOTION=0 / after_pointer / 重传计时 / ack 解析"]
    FB["input_wire/feedback.rs\nPending SRTCP APP 打包"]
    IW["input_wire.rs\n仅接收端 Message::parse + Sequence"]
    HR["host.rs (内联回调)\nrefresh 字节匹配 + 十进制 ack 回写 + RTCP recover"]
    PL["platform/mod.rs\n网络 Input 枚举 + 重复 seq 判重 + Controls"]
    VM --> FB
    VM -. "WebRTC 数据通道" .-> HR
    FB -. "SRTCP" .-> HR
    HR --> IW --> PL
  end

  subgraph After["深化后：双向内聚 input_wire 深模块 + 职责清晰的 Controls"]
    V2["viewer/mod.rs\n薄事件泵"] --> IWS["input_wire::Sender\n序号/拖拽屏障/降级/双路重传/SRTCP 联动\n(纯 Instant 驱动，返回待发动作)"]
    IWS <== "同一模块内共享契约与双端对拍单测" ==> IWR["input_wire::Receiver\ncontrol/pointer/SRTCP 统一入口\n输出已排序 Input + ack + refresh 信号"]
    H2["host.rs\n薄事件泵"] --> IWR
    IWR --> C2["platform::Controls\n键位映射 + 按下状态跟踪 + Drop 释放\n(4 个 OS Inject Adapter + 测试 Adapter)"]
  end
```

### ADR Alignment Check

- **完全符合 ADR-0003**：严格保持 `control` / `pointer` 数据格式、十进制序号确认文本、`orderedMotion`、`positionedWheel`、`{"type":"refresh"}` 与 `RDSK` SRTCP APP 复合包线格式与计时参数完全一致，浏览器 `web/session.js` 无需改动即可互通。

---

## Candidate #3：深化**账号**与**组织**管理客户端及共享领域契约模块

- **Recommendation strength**: `Strong`
- **Dependency category**: `ports & adapters`（客户端与服务端跨 HTTP 交互，同时可为桌面端管理界面提供内存测试 **adapter**）+ `local-substitutable`（服务端捆绑 SQLite `:memory:`）
- **Exact Files & Line Ranges**:
  - `crates/client/src/api.rs:19-23, 70-77, 101-218`（`User::post(&self, path: &str, body: Value)` 与 `User::delete(&self, path: &str)` 浅层透传）
  - `crates/desktop/src/management.rs:793-855`（桌面**主控端**管理模块直接手写 8 条 `/api/...` 路径、驼峰 JSON 字段及 `response["code"].as_str()` / `response["id"].as_i64()` 动态取值）
  - `crates/shared/src/lib.rs:13-49`（`Org.role` 与 `Member.role` 为裸 `String`，缺少管理请求/响应模型与领域校验规则）
  - `crates/server/src/lib.rs:175-191, 219-256, 263-376`（私有 `Credentials`、`PasswordChange`、密码/账号名校验规则及字符串 `"owner"` 比较）
  - `crates/server/src/orgs.rs:18-203`（私有 `Named`、`Code`、`Pair`、`label()` 1..=64 可见字符校验，返回无类型 `Json<Value>`）

### Problem

1. **`User::post` 与 `User::delete` 未通过删除测试（Shallow Pass-Through）**：`crates/client/src/api.rs` 中的 `User` 对登录和注销提供了语义化方法（`profile`、`logout`），却把其余全部领域操作退化为 `post(&self, path: &str, body: Value) -> Result<Value>` 和 `delete(&self, path: &str)`。这意味着调用方（`crates/desktop/src/management.rs` 与测试）必须亲自记住每一条 URL 模板（`"/api/password"`、`"/api/orgs/{id}/pairings"`、`"/api/orgs/{org}/members/{id}"` 等）、每一个 JSON 键的大小写约定（`currentPassword` / `newPassword`）以及返回 JSON 中哪个动作返回 `{"code": ..., "expires": ...}`、哪个返回 `{"id": ...}`、哪个返回 `204 No Content`。
2. **共享领域模型（`crates/shared`）过于贫血，领域不变量散落**：
   - `Org` 和 `Member` 中的成员身份在数据库约束（`schema.sql:14`）中明确只有 `'owner'` 与 `'member'` 两种，但在 `crates/shared/src/lib.rs:23, 40` 中却是任意 `String`，导致 `crates/server` 与 `crates/desktop` 到处散落 `role == "owner"` 字符串字面量。
   - **账号**名称（3..=32 个字母/数字/汉字/`._-`）、密码长度（至少 12 字符、最多 256 字节）、**组织**与**被控机**显示名称（1..=64 个非控制字符）等核心领域规则只写在 `crates/server` 的 HTTP 处理函数内部，客户端无法复用同一校验逻辑。
   - `crates/server/src/orgs.rs` 的处理函数返回 `Result<Json<Value>>` 而非强类型响应结构，编译器无法防止服务端与客户端字段漂移。

### Deepening Solution

1. **充实 `crates/shared` 的共享领域模型与校验规则**：在 `raydesk-shared` 中定义 `Role` 枚举（`Owner` / `Member`，序列化保持 `"owner"` / `"member"`）、一次性签发凭证响应（如含 `code` 与 `expires` 的邀请码/**配对码**票据）、创建实体标识响应、以及**账号**名/密码/名称标签的共享校验函数与请求负载结构。
2. **将 `crates/client/src/api.rs::User` 深化为完整的领域管理客户端**：删除裸 `User::post` 与 `User::delete` 公共入口，替换为明确的领域方法（修改密码、创建**组织**、签发成员邀请码、加入**组织**、移除成员、签发**配对码**、重命名**被控机**、移除**被控机**）。`crates/server` 同步使用 `raydesk-shared` 中的请求/响应类型替代私有重复结构体与 `Json<Value>`。

### Wins (Locality, Leverage & Test Surface)

- **Locality**：HTTP 路由表、JSON 字段名与基础输入合法性规则收敛在 `raydesk-shared` + `raydesk-client::api` + `raydesk-server` 契约处，不再泄漏到 GPUI 界面代码中。
- **Leverage**：`crates/desktop/src/management.rs` 彻底摆脱 `serde_json::json!` 与 `Value` 下标读取，所有管理动作均由 Rust 类型系统端到端校验。
- **Test Surface**：在 `crates/client/tests/client.rs` 中即可直接通过 `User` 的窄领域 **interface** 针对内存 SQLite 服务端完整覆盖全部**账号**、**组织**、成员与**被控机**生命周期，而无需依赖桌面 GUI 测试才能发现路径或字段拼写错误。

### Before / After Diagram Structure

```mermaid
flowchart LR
  subgraph Before["深化前：UI 直接拼接路由字符串与裸 JSON Value"]
    DM1["desktop::management.rs\n手写 /api/orgs/{id}/pairings\njson!({currentPassword:...})\nresponse['code'].as_str()"] --> U1["client::api::User\n浅层 post(path, Value) / delete(path)"]
    U1 --> SV1["server::{lib,orgs}.rs\n私有结构体 + Json<Value> 返回\n散落 'owner' 字符串与校验"]
  end

  subgraph After["深化后：共享领域模型 + 深领域管理 Interface"]
    SH3["raydesk_shared\nRole 枚举 + 领域校验 + 强类型请求/响应契约"]
    DM2["desktop::management.rs\n调用类型化领域动作，零 JSON/URL 细节"] --> U2["client::api::User\n深领域管理 Interface\n(create_org / issue_pairing / change_password ...)"]
    U2 --> SV2["server::{lib,orgs}.rs\n共享请求/响应类型与校验"]
    SH3 --> U2
    SH3 --> SV2
  end
```

### ADR Alignment Check

- **完全符合 ADR-0001..0003**：不涉及 WebRTC 数据面改动；HTTP JSON 字段与状态码保持与 `web/app.js` 100% 兼容。

---

## Candidate #4：将**主控端** RTP 视频重排、H.264 组帧、FEC 恢复与 NACK/PLI 反馈深化为单一 **in-process** 组帧模块

- **Recommendation strength**: `Strong`
- **Dependency category**: `in-process`（纯内存报文重排、异或恢复、RFC 6184 组帧与反馈决策，零 I/O 依赖）
- **Exact Files & Line Ranges**:
  - `crates/client/src/viewer/reorder.rs:1-115`（`Reorder` 直接绑定 `&TrackRemote` 与 `&RTCPeerConnection`，零单元测试）
  - `crates/client/src/viewer/video.rs:14-63, 189-256`（`AccessUnit` RFC 6184 解包器与 `receive` 主循环中的序号连续性、`wait_idr`、250ms PLI 节流逻辑，组帧与丢包恢复部分零单元测试）
  - `crates/client/src/repair.rs:39-97`（`History` 在 `Reorder` 内部调用）

### Problem

1. **纯协议算法与实时 WebRTC I/O 副作用强耦合，违背“返回结果而非产生副作用”原则**：`Reorder::read`（`reorder.rs:52-57`）在方法签名中直接接收 `&TrackRemote` 与 `&RTCPeerConnection`，在等待超时和发现序号缺口时直接调用 `track.read_rtp().await` 和 `pc.write_rtcp(&[Box::new(TransportLayerNack { ... })]).await`。紧接着外层 `video::receive`（`video.rs:212-254`）又维护了第二套 `next: Option<u16>` 序号连续性检查、`stamp` 时间戳检查、`AccessUnit` 分片状态、`wait_idr` 标志以及每 250ms 写一次 `pc.write_rtcp(PictureLossIndication)` 的副作用。
2. **职责切分过碎且缺失 Locality**：从“收到乱序/缺损的 RTP 包与 `repair-v1` 校验块”到“产出完整可解码 H.264 访问单元并决定是否发 NACK/PLI”本质上是同一个接收组帧问题，却被拆成 `reorder.rs` 和 `video.rs` 两半，两边各自追踪 `u16` 序号且各自直接写 RTCP。
3. **关键丢包恢复路径在单元测试中完全空白**：由于无法在不启动两端的完整 WebRTC ICE/DTLS/SRTP 连接的情况下调用 `Reorder::read`，以下全部核心不变量目前**零单元测试**：
   - 55ms 乱序等待窗口到期后跳过缺口继续推进；
   - 超过 512 包序号跳变时的队列清空重置；
   - `u16::MAX → 0` 序号回绕时的缺口计算与 1..=32 包 NACK 生成；
   - `repair-v1` 校验块补齐暂存队列中唯一缺失包并立即释放后续连续包；
   - RFC 6184 单 NAL、STAP-A（类型 24）聚合包、FU-A（类型 28）分片包重组、残缺帧丢弃、8 MiB 上限保护，以及解码队列满（`try_send` 失败）或硬件解码切换时强制等待下一个 IDR 关键帧并按 250ms 节流请求 PLI。

### Deepening Solution

将 `Reorder`、`repair::History` 协同、`AccessUnit`（RFC 6184 解包）、`wait_idr` 门控以及 NACK/PLI 节流合并为一个统一的 **in-process** 视频接收组帧深模块（例如 `VideoAssembler`）。其窄 **interface** 仅接收显式时间 `Instant` 与输入事件（到达 RTP `Packet`、到达 `repair-v1` 字节块、等待截止时间到期、解码器请求关键帧），并**返回纯值结果**（产出的完整 H.264 帧字节、待发送的 NACK 序号列表或 PLI 指示、当前重排截止时间 `Option<Instant>`）。`viewer/video.rs::receive` 退化为一个极薄的 25 行异步 I/O 调度循环，负责把 `TrackRemote` / `repair` 通道数据喂给组帧器并执行返回的 `write_rtcp` 与解码投递。

### Wins (Locality, Leverage & Test Surface)

- **Locality**：消除 `reorder.rs` 与 `video.rs` 重复的序号跟踪与分散的 RTCP 反馈策略，所有 RTP→H.264 组帧与丢包恢复规则集中在一处。
- **Leverage**：组帧模块完全脱离 `webrtc` 运行时连接对象，任何未来的分包扩展或缓冲策略演进都无需触碰异步任务与锁。
- **Test Surface**：无需启动任何 WebRTC 连接或真实线程睡眠，即可在纯内存测试中覆盖序号回绕、55ms 窗口超时、512 包跳变、FEC 修复块解救卡顿帧、STAP-A/FU-A 畸形包防御以及 250ms PLI 节流。

### Before / After Diagram Structure

```mermaid
flowchart LR
  subgraph Before["深化前：重排与组帧拆成两半且直接读写 WebRTC 连接"]
    TR["TrackRemote / repair 通道"] --> RO["viewer::reorder::Reorder\n内部 await read_rtp + 直接 pc.write_rtcp(NACK)"]
    RO --> VR["viewer::video::receive + AccessUnit\n二次追踪 seq + wait_idr + 直接 pc.write_rtcp(PLI)"]
    RO -.-> PC1["RTCPeerConnection"]
    VR -.-> PC1
  end

  subgraph After["深化后：纯 In-Process 组帧深模块 + 薄 I/O 泵"]
    IO["video::receive 薄异步 I/O 泵\n(TrackRemote / repair / RTCPWriter / Decoder 队列)"]
    VA["viewer::VideoAssembler (In-Process 深模块)\n重排窗口(55ms/512) + FEC History + RFC 6184 AccessUnit + IDR/NACK/PLI 决策\n输入: (RTP/Repair/Timeout/DecoderLoss, Instant)\n输出: AssemblerOutput { frame, nack, pli, deadline }"]
    IO --> VA --> IO
  end
```

### ADR Alignment Check

- **完全符合 ADR-0002 与 ADR-0003**：严格保留 512 包窗口、55ms 等待时限、RTP marker 帧尾判定、`repair-v1` 恢复条件、NACK 单次立即请求与 250ms PLI 关键帧恢复行为。

---

## Candidate #5：收敛**被控机**自适应采集调度、半分辨率缩放与静止画面精化策略模块

- **Recommendation strength**: `Worth exploring`
- **Dependency category**: `in-process`（纯时间与帧统计驱动的调度策略）
- **Exact Files & Line Ranges**:
  - `crates/client/src/rate.rs:1-224`（包含 `VideoBudget`、`PictureScale`、`Rate`，仅占自适应策略的一半）
  - `crates/client/src/host.rs:248-569`（`stream` 与 `produce` 共 320 行，将另一半紧密耦合的自适应策略与阻塞屏幕采集、线程休眠、编码器重建和 RTP 分批发送混写在一起）

### Problem

1. **典型的“提取了部分纯结构体用于测试，但真正的协同规则留在调用方（缺乏 Locality）”**：
   `rate.rs` 提取并测试了 `Rate`、`VideoBudget` 和 `PictureScale`，但阅读 ADR-0002 的自适应视频规则时，必须在 `rate.rs` 与 `host.rs::produce`（215 行单函数）之间反复横跳，因为另一半核心决策变量全留在 `produce` 与 `stream` 局部变量里：
   - 初始码率低于上限时最多 2 秒的带宽探测宽限期（`probe_until` 门控 `scale.observe`）；
   - 禁止在静止清晰桌面上为了向上探测更高码率而重建/模糊画面（`desired != bitrate && (moving || desired < bitrate)`）；
   - 输入触发提前采集时的半帧借用上限与原始时钟对齐（`host.rs:384-393`，防止输入引起帧率突发）；
   - 大面积重绘稀疏采样估计 `large_change`（`4 * 997` 步长）与静止桌面小字精化计数器 `refine`（500ms 零等待轮询、1.5 帧周期 `enc.refresh`、低码率 `<2 Mbps` 下 `fps * 4` 精化帧、OpenH264 跳帧返回空包时的关键帧保留重试）；
   - 短边 `>= 540` 像素才允许 `Captured::half` 减半，以及保留最后一张全尺寸画面 `previous` 供恢复分辨率时无需等待新重绘立即重编；
   - `stream` 中的 250ms 浏览器 `refresh` 节流、5 秒 NACK 触发冗余窗口以及 `> 32` 包且（原生修复通道或 TURN 中继路径）时的 1ms 分批发送平滑判定。
2. **组合策略无法通过现有 Interface 快速验证**：上述 12 个状态变量与 `std::thread::sleep`、`runtime.block_on(tx.reserve())`、`Capture::frame_timeout`、`Encoder::reopen` 交织在同一循环内，导致“探测期内不误降分辨率”“静止桌面码率上探不重编、降速立即生效”“OpenH264 跳掉关键帧后下一拍补发关键帧”等组合不变量没有任何单元测试。

### Deepening Solution

将 `rate.rs` 深化为完整的**被控机**自适应画面调度与发送节奏控制器（把 `VideoBudget`、`PictureScale`、带宽探测宽限期、码率应用门控、`refine` 静止精化状态机、全尺寸帧缓存与半分辨率切换判定、输入提前唤醒截止时间计算以及 RTP 突发分批/冗余窗口判定全部收归同一 **in-process** **module**）。`host.rs::produce` 与 `stream` 仅保留薄执行循环：按控制器给出的截止时间调用 `Capture`、按控制器指令调用 `Encoder`（`reopen`/`encode`/`refresh`/`bitrate`）与写入 RTP/校验块。

### Wins (Locality, Leverage & Test Surface)

- **Locality**：ADR-0002 与 ADR-0003 中所有关于**被控机**码率、分辨率、精化帧与发送突发控制的规则 100% 集中在单个深 **module** 中。
- **Leverage**：`host.rs` 从 569 行大幅瘦身，关注点清晰聚焦于会话生命周期编排与硬件资源驱动。
- **Test Surface**：旧的零散 `PictureScale`/`VideoBudget` 小测试可升级为针对完整自适应调度器 **interface** 的行为测试，直接用虚拟 `Instant` 验证输入唤醒借帧、2 秒探测保护、半尺寸降档与全尺寸静止恢复全过程。

### Before / After Diagram Structure

```mermaid
flowchart TB
  subgraph Before["深化前：自适应策略一分为二，调用方 produce/stream 堆积 12+ 状态变量"]
    R1["rate.rs\nRate / VideoBudget / PictureScale"]
    HP["host.rs::produce (215 行)\n混写 sleep + Capture + Encoder\n+ probe_until + moving + refine + large_change + 540px + previous"]
    HS["host.rs::stream (90 行)\n混写 RTCP + allow_refresh(250ms) + repair_until(5s) + 32包分批节奏"]
    R1 --> HP
    R1 --> HS
  end

  subgraph After["深化后：内聚的自适应画面与发送控制器 + 薄执行循环"]
    AC["rate (深化后的自适应视频调度深模块)\n统一管理码率/预算/探测保护/半尺寸切换/静止精化/输入借帧/分批与冗余节奏\n(纯 Instant 驱动 In-Process Interface)"]
    HE["host.rs 薄媒体执行循环\n驱动 Capture + Encoder + TrackLocalStaticRTP"]
    AC <--> HE
  end
```

### ADR Alignment Check

- **完全符合 ADR-0002 与 ADR-0003**：所有阈值（4 Mbps 起步、2s 探测、540px 短边下限、320ms/30 次恢复、250ms `refresh` 间隔、5s 冗余窗口、32 包 1ms 分批）原样保留并获得确定性测试保护。

---

## Candidate #6：解除 `host ↔ transfer ↔ viewer` 循环依赖并内聚**收件箱**与数据通道传输模块

- **Recommendation strength**: `Worth exploring`
- **Dependency category**: `local-substitutable`（真实临时目录文件系统测试**收件箱**）+ `ports & adapters`（`Wire` 内部通道 **seam** 提供 `RTCDataChannel` 生产 **adapter** 与内存通道测试 **adapter**）
- **Exact Files & Line Ranges**:
  - `crates/client/src/transfer/mod.rs:1-250`（定义 `Offer`、`check_name`、`Incoming`、`Outgoing`，但缺少**收件箱**列表枚举）
  - `crates/client/src/transfer/wire.rs:1-477`（反向依赖 `crate::host::HostEvent` 与 `crate::viewer::{Event, FileInfo, Transfer}`；在第 239-263 行直接内联操作文件系统枚举**收件箱**目录；直接绑死 `Arc<RTCDataChannel>`）
  - `crates/client/src/transfer/wire.rs:479-640`（为了测试文件上传下载协议，被迫通过 55 行 `channel_pair()` 拉起两个完整 WebRTC `RTCPeerConnection`）

### Problem

1. **模块间反向依赖形成 `host ↔ transfer ↔ viewer` 循环耦合**：`transfer` 本应是供**被控机**与**主控端**共同复用的底层文件/**收件箱**/剪贴板交换模块，但 `transfer/wire.rs` 却向上导入了 `crate::host::HostEvent`（第 222、229、270 行）和 `crate::viewer::{Event, FileInfo, Transfer}`（第 307 行），甚至在协议内部拼接 UI 提示文案（`"已发送 {name}"`、`"已复制到本机剪贴板"`）。
2. ****收件箱**领域概念缺乏 Locality**：**收件箱**的安全写入（`Incoming` 拒绝符号链接、同名自动编号 `stem (i).ext`）、安全读取（`Outgoing::inbox` `O_NOFOLLOW` 与拒绝硬链接）和文件名安全校验（`check_name`）位于 `transfer/mod.rs`；而**收件箱**目录读取、符号链接检查、1024 项上限截断与 48 项分页切片却散落在 `transfer/wire.rs:239-263` 的网络报文分支里。
3. **硬绑定 `Arc<RTCDataChannel>` 放大了协议测试成本**：`Wire` 实际只用到数据通道的 4 个基础能力（发二进制、发文本、查询打开状态、缓冲水位等待），却直接持有 `Arc<RTCDataChannel>`，导致 `wire.rs` 的测试必须经历完整的 WebRTC SDP 创建与 ICE 收集，难以快速穷举 `sync`/`written` 进度失配、32 文件复制批次中途取消、通道半开报错等异常分支。

### Deepening Solution

1. **在 `transfer/mod.rs` 中完整内聚**收件箱**（`Inbox`）职责**：将**收件箱**的目录枚举（非链接校验、`check_name` 过滤、普通文件筛选、1024 上限）、安全打开待下载文件、创建原子接收任务统一收归 `transfer` 核心类型。
2. **切断向上依赖，由 `transfer` 定义自有传输指令与结果事件**：将 `FileInfo`、传输请求与进度/完成通知定义在 `transfer` 模块自身，`host` 与 `viewer` 仅消费或重导出它们，使依赖方向变为单向无环（`{host, viewer} → transfer`）。
3. **在 `transfer::wire` 内部设立窄消息通道 Seam**：保留外部调用方式不变，内部对帧收发与缓冲水位控制提取窄 **seam**（两个真实 **adapter**：生产环境 `Arc<RTCDataChannel>` 与测试环境内存双工队列）。

### Wins (Locality, Leverage & Test Surface)

- **Locality**：所有**收件箱**文件系统安全不变量（防符号链接、防硬链接、防保留设备名、同名避让、列表过滤）全部集中在 `transfer/mod.rs` 一处。
- **Leverage**：彻底消除 `host ↔ transfer ↔ viewer` 循环依赖，模块层次变为清晰的有向无环图。
- **Test Surface**：通过内存通道 **adapter** + `tempfile` 临时**收件箱**，可在几毫秒内覆盖多文件剪贴板批次中断恢复、`sync`/`written` 流控校验失败、超大目录分页与对端 `error` 取消不二次回写错误等全部分支（保留 1 个真实 WebRTC 数据通道集成测试即可）。

### Before / After Diagram Structure

```mermaid
flowchart TB
  subgraph Before["深化前：host <-> transfer <-> viewer 循环依赖且测试需完整 WebRTC"]
    H6["client::host"] <--> W6["transfer::wire\n内联 fs::read_dir 收件箱列表\n绑死 Arc<RTCDataChannel>"]
    V6["client::viewer"] <--> W6
    W6 --> TM6["transfer::mod\n仅 Incoming / Outgoing / check_name"]
  end

  subgraph After["深化后：单向依赖 + 内聚 Inbox + 双 Adapter 内部通道 Seam"]
    H6B["client::host"] --> TR6["client::transfer (自包含深模块)\n自有 TransferCommand / TransferEvent / FileInfo\n内聚 Inbox(list + begin_incoming + open_outgoing)\n内部通道 Seam: RTCDataChannel Adapter | 内存测试 Adapter"]
    V6B["client::viewer"] --> TR6
  end
```

### ADR Alignment Check

- **完全符合 ADR-0001..0003**：`files` 数据通道的 JSON 控制帧（`send`/`ready`/`sync`/`written`/`end`/`saved`/`get`/`list`/`items`/`pull`/`error`）与 16 KiB 分片大小与浏览器 `web/transfer.js` 保持完全一致。

---

## Candidate #7：为服务端**账号**会话、**配对码**过期与登录限流引入可控时钟 Seam

- **Recommendation strength**: `Worth exploring`
- **Dependency category**: `local-substitutable`（继续使用捆绑 SQLite `:memory:` 作为真实持久化替身，绝不为 SQLite 增加单 **adapter** 假 **seam**；仅对时间源注入生产系统时钟与测试可控时钟两个真实 **adapter**）
- **Exact Files & Line Ranges**:
  - `crates/server/src/lib.rs:128-133, 152-173, 456-475`（全局自由函数 `now()` 硬编码 `SystemTime::now()`，直接被会话查询、24 小时过期清理和 60 秒 8 次登录限流 `App::capacity` 调用）
  - `crates/server/src/orgs.rs:59-70, 84-94`（邀请码与**配对码** 600 秒有效期直接调用 `now()`）
  - `crates/server/src/signal.rs:101, 250`（**控制会话**权限核验与 TURN 3600 秒临时凭证直接调用 `now()`）
  - `crates/server/tests/api.rs:1-656`（没有任何测试覆盖**配对码**/邀请码过期、登录会话 24 小时过期或登录限流窗口 60 秒自动恢复）

### Problem

`crates/server` 依托捆绑的 SQLite `:memory:` 已经具备极佳的 **local-substitutable** 测试基础（无需也不应引入单 **adapter** 的数据库 **seam**）。但服务端所有安全时效不变量——**配对码**与成员邀请码 10 分钟过期（`now() + 600`）、**账号**登录会话 24 小时过期（`now() + 86400`）、会话过期后自动终止正在进行的**控制会话**（ADR-0001）、以及单**账号**每 60 秒最多 8 次密码尝试的限流窗口退避（`*start + 60 > now`）——全部直接调用全局 `SystemTime::now()`。这导致任何与时间推进相关的安全失效规则都无法在测试套件中通过 `Config` / `router` 的外部 **interface** 被验证。

### Deepening Solution

遵循“两个 **adapter** 才是真实 **seam**”与“接收依赖而非内部创建依赖”原则，在服务端 `Config`（或内部时间源）上提供一个默认使用系统时钟、测试可推进的窄时钟 **seam**（结合 `tokio::time::pause()` 处理异步定时器），替换散落的全局 `now()` 自由函数，继续直接使用 SQLite `:memory:` 执行全部持久化逻辑。

### Wins (Locality, Leverage & Test Surface)

- **Locality & Leverage**：不增加任何多余的存储间接跳转，改动极小（约 20 行），却打通了服务端全部基于时间戳的安全策略与 TURN 凭证有效期控制。
- **Test Surface**：在 `crates/server/tests/api.rs` 中可直接通过 HTTP + WebSocket **interface** 推进时钟，确定性验证：10 分钟后**配对码**无法再登记**被控机**、24 小时会话到期瞬间正在进行的**控制会话**信令立即断开（验证 ADR-0001 核心安全承诺）、以及 60 秒后正常**账号**从 `429 Too Many Requests` 恢复登录。

### Before / After Diagram Structure

```mermaid
flowchart LR
  subgraph Before["深化前：硬编码全局 SystemTime::now() 阻塞安全时效测试"]
    N1["全局 fn now() -> SystemTime::now()"] --> A1["账号会话 86400s 校验 & 60s 限流"]
    N1 --> O1["配对码 / 邀请码 600s 校验"]
    N1 --> S7["控制会话持续鉴权 & TURN 3600s 凭证"]
  end

  subgraph After["深化后：Config 窄时钟 Seam + SQLite :memory: 本地替身"]
    CK["Clock Seam\n(SystemClock 生产 Adapter | ManualClock 测试 Adapter)"] --> APP["raydesk_server::router(Config)\n保留真实 SQLite :memory:，零多余存储抽象"]
  end
```

### ADR Alignment Check

- **完全符合 ADR-0001**：不仅无冲突，反而首次让 ADR-0001 中“会话过期/撤权时信令立即终止连接”的时间过期分支在自动化测试中可被直接验证。

---

## 2. 首要推荐落地顺序（Top Recommendation）

1. **优先实施 Candidate #1 + Candidate #3（共享契约与跨端 Seam 收敛）**：先在 `crates/shared` 中补齐强类型信令报文、`SessionCapabilities`、`Role` 与管理请求/响应模型，随即深化 `crates/client/src/api.rs::User`、`crates/client/src/signal.rs` + `peer.rs` 握手编排与 `crates/server/src/signal.rs` 的**被控机**注册表（连带顺手纳入 **Candidate #7** 的可控时钟 **seam**）。这一步能一次性消除跨 `shared` / `server` / `client` / `desktop` 最广泛的 `serde_json::Value` 字符串泄漏与交叉锁隐患。
2. **紧接着实施 Candidate #2 + Candidate #4（核心实时协议状态机 In-Process 深化）**：将**控制会话**双向输入状态机（`input_wire`）与**主控端** RTP 视频重排组帧器（`VideoAssembler`）彻底脱离实时 WebRTC I/O 副作用，补齐目前完全空白的乱序恢复、拖拽屏障、滚轮降级、55ms 重排窗口与 RFC 6184 组帧确定性单测。
3. **最后实施 Candidate #5 + Candidate #6（媒体自适应内聚与传输解环）**：将**被控机**自适应画面调度策略收敛进 `rate`，并将**收件箱**内聚回 `transfer` 同时切断 `host ↔ transfer ↔ viewer` 循环依赖。
