# 服务端内置单端口动态鉴权中继

`raydesk-server` 在进程内直接提供单端口（默认 `:3478` UDP + TCP）的 STUN/TURN 与 `native-v1` 二进制中继，彻底移除外部 `coturn` 容器、静态共享密钥 `RAYDESK_TURN_SECRET`、手写 ICE 列表 `RAYDESK_ICE` 以及 `49160–49223/udp` 端口段。

## 背景与动因

外部 `coturn` 部署要求维护第三个容器、额外开放 64 个中继 UDP 端口，并在服务端与中继间共享长期静态密钥。即使使用带有效期的 HMAC 凭证，泄露的凭证在到期前仍可请求转发，且难以在成员移除、退出登录、修改密码或设备解绑时毫秒级同步吊销。同时，原生低延迟协议 `native-v1` 需要轻量二进制转发而非完整 TURN 封装。将中继内置于 `raydesk-server` 后，信令授权边界（见 [0001-session-boundary.md](0001-session-boundary.md)）可以直接控制中继生命周期。

## 单端口首字节分流（RFC 7983 / RFC 5766）

中继在 `RAYDESK_RELAY_LISTEN` 指定的同一端口上同时监听 UDP 与 TCP，严格按报文首字节高两位实现零冲突分流：

| 首字节 | 高两位 | UDP `:3478` | TCP `:3478` |
| --- | --- | --- | --- |
| `0x00..=0x03` | `0b00` | STUN / TURN 控制报文（校验魔数 `0x2112A442`） | TURN-over-TCP 会话（遵循 RFC 5766 §11.5 4 字节对齐） |
| `0x40..=0x7F` | `0b01` | TURN `ChannelData`（`0x4000..=0x7FFF`） | 已完成 `Allocate` 后的 TURN `ChannelData`（首包拒绝） |
| `0xD2` | `0b11` | `native-v1` 二进制中继帧 `[0xD2, op, len_be, body]` | `native-v1` TCP 中继会话（同 4 字节帧头） |
| `0xC1` 及其他 | — | 静默丢弃（`0xC1` 仅用于客户端直连） | 立即关闭连接 |

`native-v1` 二进制中继支持 `Register`（`0x01`）、`RegAck`（`0x02`）、`Forward`（`0x03`）和 `Keepalive`（`0x04`），并可在同会话双方之间透明桥接 UDP↔UDP、TCP↔TCP 与 UDP↔TCP。

## 虚拟中继端口与零 SSRF 结构

`raydesk-server` 从不向外部任意 IP 或端口发起出站 UDP 套接字，每个 TURN `Allocate` 仅在内存中从 `49152–65535` 分配一个**虚拟中继端口**（返回 `XOR-RELAYED-ADDRESS = (relayed_ip, vport)`）：

- 每个活动会话消耗 **0 个额外文件描述符**，无需映射 `49160–49223/udp` 端口段。
- 即使凭证泄露，中继也**只能**把报文投递给同一活动会话中已认证的对端连接，从结构上彻底消除对内网、回环、云元数据地址（如 `169.254.169.254`）或第三方主机的 SSRF 与放大反射风险。

## 动态鉴权与防滥用约束

- **无状态 IP 绑定 Nonce**：服务端启动时随机生成 `nonce_key`，TURN `NONCE` 由时间戳与客户端源 IP 经 HMAC-SHA256 截断生成（有效期 300 秒）。未认证 `Allocate` 探测返回 `401 Unauthorized` 时分配零堆内存，抵御 Nonce 表耗尽攻击；过期返回 `438 Stale Nonce`。
- **按会话与角色隔离的动态凭证**：仅当被控机接受连接且授权复查通过后，才向 `RelayHub` 申请当前会话的临时凭证（WebRTC 为主控与被控分别生成独立随机 `username`/`password`；`native-v1` 生成独立 32 字节 `relayToken`）。凭证仅在建连后的 **30 秒握手窗口**内可用于首次 `Allocate` 或 `Register`；已建分配可在会话存活期间从原五元组 `Refresh`。
- **严格同会话对端校验与防劫持**：
  - TURN `CreatePermission` 与 `ChannelBind` 逐项校验目标 `XOR-PEER-ADDRESS`，任何非同一会话另一角色已分配虚拟地址的请求一律返回 `403 Forbidden`；`Send` 与 `ChannelData` 仅在双方权限与同会话配对有效时内存直转，否则静默丢弃。
  - 每个 `(session_id, role)` 最多持有 1 个 UDP 与 1 个 TCP TURN 分配（全局上限 256 个分配、256 条 TCP 连接）。TCP 连接从接入起必须在 10 秒内完成 `Allocate` 或 `Register`，期间收发数据不延长期限。出站队列有界且非阻塞，队列满时丢弃该包，不关闭连接，也不删除已有分配。
  - `native-v1` 的 `Register` 采用常量时间比对令牌；一经绑定源端点，后续不同 IP:port 的冒充注册或转发均被拒绝或丢弃。
- **RAII 毫秒级撤权**：会话句柄 `RelaySessionGuard` 绑定在信令连接栈帧中。无论主控断开、被控断开、退出登录、修改密码、移除成员、忘记设备、解除配对还是心跳超时，信令协程退出触发 `Drop` 即刻清除所有凭证、虚拟端口与端点索引，并通过 `watch` 通道立即关闭关联的 TCP 中继套接字。

## 取舍与边界

- Compose 部署缩减为 `raydesk-server` 与 `raydesk-edge` 两个非 root 只读容器，`.env` 仅保留 `RAYDESK_SERVER_KEY` 一项长期密钥。
- `RelayHub` 为单机进程内状态，适合中小规模自托管部署，不跨节点共享中继分配。
- 默认提供 `:3478` 上的 UDP 与 TCP 中继，未在 `:3478` 上配置 TURN over TLS；仅放行 HTTPS 代理的受限网络仍可能无法直连 `:3478`。
