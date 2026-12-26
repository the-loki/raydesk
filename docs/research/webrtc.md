# 直连失败后的 WebRTC 中继与传输保护

[调研问题 #5](https://github.com/the-loki/raydesk/issues/5) · 2026-12-27 · 设计建议与验收方案，本文未执行 Raydesk 端到端测试。

**建议让两端在同一个 WebRTC 会话里并行探测直连与 TURN 路径。** 浏览器主控使用原生 WebRTC，Rust 主控与被控端共用 `webrtc` 0.17.5。上游将 [0.17.x 定为维护中的 Tokio API](https://github.com/webrtc-rs/webrtc/blob/v0.17.5/README.md#L70-L83)，[0.17.5](https://github.com/webrtc-rs/webrtc/releases/tag/v0.17.5) 修正了 TURN 候选对统计等问题。下文按该版本核对，GPUI 负责桌面交互，网络与文件等待放在 Tokio 任务中。

## 选路与恢复

1. 两端获准加入会话后，取得自托管 STUN、TURN 地址及临时凭据。浏览器用 `iceTransportPolicy: "all"`，Rust 在 `RTCConfiguration` 中设置 `ice_servers` 和 `RTCIceTransportPolicy::All`。ICE 通常优先本地或反射地址，直连不可用时可选中中继。Trickle ICE 允许边收集边检查，能减少串行等待。候选排序无法保证最低时延，直连成功前也可能已分配中继资源。[ICE 候选优先级](https://datatracker.ietf.org/doc/html/rfc8445#section-5.1.2.2) · [Trickle ICE](https://datatracker.ietf.org/doc/html/rfc8838#section-1) · [W3C 策略](https://www.w3.org/TR/webrtc/#dom-rtcicetransportpolicy) · [Rust 配置](https://github.com/webrtc-rs/webrtc/blob/v0.17.5/webrtc/src/peer_connection/configuration.rs)
2. 建议由主控发起 offer，预先声明接收视频并创建数据通道。双方通过已鉴权信令传递 SDP、候选和本轮结束标志。对端 SDP 设置成功前，按会话及协商轮次有界暂存候选，成功后依次添加，丢弃旧轮次。浏览器和 Rust 都会拒绝过早添加的候选。[W3C 添加候选](https://www.w3.org/TR/webrtc/#dom-peerconnection-addicecandidate) · [Rust 接收候选](https://github.com/webrtc-rs/webrtc/blob/v0.17.5/webrtc/src/peer_connection/mod.rs#L1534-L1558)
3. **检查 Rust 发往浏览器的媒体标识。** [`RTCIceCandidate::to_json()`](https://github.com/webrtc-rs/webrtc/blob/v0.17.5/webrtc/src/ice_transport/ice_candidate.rs#L118-L129) 默认写入空字符串 `sdpMid`、索引 0 和空值 `usernameFragment`。当 `sdpMid` 为 `""` 而非 `null` 且没有匹配的媒体段时，[浏览器会拒绝该候选](https://www.w3.org/TR/webrtc/#dom-peerconnection-addicecandidate)。按当轮 SDP 填真实 mid 和索引。若已确认 BUNDLE 对应的媒体段索引为 0，也可省略空字符串字段并保留 `sdpMLineIndex: 0`。
4. 建连后的短暂断网先暂停输入并释放按键，持续失败时重新检查会话授权、更新 ICE 服务器凭据，由一端发起 ICE restart 并完成新一轮 offer/answer。仍失败则明确结束或重建会话，限制重试次数。Rust 更新服务器配置后于下次收集候选时生效。[浏览器重启](https://www.w3.org/TR/webrtc/#dom-rtcpeerconnection-restartice) · [Rust 重启与配置生效时机](https://github.com/webrtc-rs/webrtc/blob/v0.17.5/webrtc/src/peer_connection/mod.rs#L600-L674)

## 中继部署和信任边界

- 建议优先部署 `turn:turn.example.org:3478?transport=udp`，需要跨越受限网络时提供 `turn:turn.example.org:3478?transport=tcp` 和持有效证书的 `turns:turn.example.org:5349?transport=tcp`。Rust 该版本支持这三种客户端链路，排除 `turns:` over UDP。普通 WebRTC UDP 分配下，客户端经 TCP/TLS 访问 TURN 时，中继到对端仍走 UDP。[TURN URI](https://datatracker.ietf.org/doc/html/rfc7065) · [Rust 支持范围](https://github.com/webrtc-rs/webrtc/blob/v0.17.5/ice/src/agent/agent_gather.rs#L696-L806) · [TURN 传输](https://datatracker.ietf.org/doc/html/rfc8656#section-3.1)
- 放通启用的监听端口及 `min-port` 到 `max-port` 的 UDP 中继范围。coturn 位于 NAT 后时设置 `external-ip=公网地址/内网地址` 并保持端口映射一致。按部署需要限制配额、带宽及目标地址，避免开放匿名中继或向敏感内网转发。[coturn 4.19.2 网络配置](https://github.com/coturn/coturn/blob/4.19.2/examples/etc/turnserver.conf#L117-L168) · [配额](https://github.com/coturn/coturn/blob/4.19.2/examples/etc/turnserver.conf#L458-L485) · [地址限制](https://github.com/coturn/coturn/blob/4.19.2/examples/etc/turnserver.conf#L745-L770)
- coturn 配置 `realm`、`use-auth-secret` 和受保护的 `static-auth-secret`。授权服务按端签发 `username = 到期的 Unix 秒数 + ":" + 随机标识`，`credential = Base64(HMAC-SHA1(共享密钥, username 的 UTF-8 字节))`。共享密钥仅保存在授权服务和 coturn，客户端经 HTTPS/WSS 获得地址、用户名、凭据及到期时间。日志排除密钥、临时凭据和完整 SDP。[coturn 凭据格式](https://github.com/coturn/coturn/blob/4.19.2/man/man1/turnserver.1#L1320-L1345) · [到期时间定义](https://github.com/coturn/coturn/wiki/turnserver#turn-rest-api)
- 建议同步时钟，长期会话在凭据过期前复核授权、换发凭据并预留重连时间。TURN 分配有独立的刷新和过期机制，业务撤权时立即停止输入、媒体及传输并关闭端点连接，同时拒绝续签。[TURN Refresh](https://datatracker.ietf.org/doc/html/rfc8656#section-8)
- 媒体用 DTLS-SRTP 协商密钥并由 SRTP/SRTCP 保护，数据通道走 SCTP over DTLS。TURN 转发加密载荷，可观察端点地址、时序和流量。保持 [Rust 证书指纹校验](https://github.com/webrtc-rs/webrtc/blob/v0.17.5/webrtc/src/dtls_transport/mod.rs#L396-L423) 开启，信令绑定组织、成员、设备、会话及获准的操作。若需抵御主动篡改信令的服务，还需独立可信的身份与指纹绑定。只信任自托管信令时，应公开这一前提。[WebRTC 身份与信令信任](https://datatracker.ietf.org/doc/html/rfc8827#section-4.3) · [通信保护](https://datatracker.ietf.org/doc/html/rfc8827#section-6.5)

## 让传文件时的桌面仍可操作

| 负载 | 建议传输方式 | 接收或排队策略 |
| --- | --- | --- |
| 桌面画面 | 首选 VP8 视频轨，Rust 将编码帧交给 `TrackLocalStaticSample::write_sample`，浏览器用视频元素渲染 | 采集端只保留最新待编码画面。拥塞时先降文件速率，再调帧率和码率，关注关键帧恢复。 |
| 鼠标移动 | 独立数据通道，浏览器 `ordered: false, maxRetransmits: 0`，Rust 对应 `Some(false)`、`Some(0)` | 合并高频事件，传绝对位置和序号，丢弃陈旧坐标。 |
| 键盘、鼠标按键、滚轮 | 可靠有序的控制通道 | 按下、释放附带必要坐标及序号，避免跨通道乱序造成误点。 |
| 剪贴板和文件 | 与输入分开的可靠有序通道 | 按授权限制大小，文件流式分片。接收方确认长度及内容校验通过后，才向发送方确认完成。 |

[WebRTC 视频编解码要求](https://datatracker.ietf.org/doc/html/rfc7742#section-5) · [Rust VP8 示例](https://github.com/webrtc-rs/webrtc/blob/v0.17.5/examples/examples/play-from-disk-vpx/play-from-disk-vpx.rs#L151-L208) · [W3C 通道选项](https://www.w3.org/TR/webrtc/#dom-rtcdatachannelinit) · [Rust 可靠性映射](https://github.com/webrtc-rs/webrtc/blob/v0.17.5/webrtc/src/data_channel/mod.rs#L210-L239)

同一 SCTP 关联下的通道共享拥塞窗口。未确认支持消息交错时，建议每条消息连同协议头最多 16 KiB，并服从更小的协商上限。单独开文件通道仍需背压。[SCTP 拥塞控制与分片建议](https://datatracker.ietf.org/doc/html/rfc8831) · [浏览器消息上限](https://www.w3.org/TR/webrtc/#dom-rtcsctptransport-maxmessagesize)

可先试用 256 KiB 高水位、64 KiB 低水位，再依据并发时的交互延迟调整。文件通道只设一个写入者，先订阅低水位和关闭事件，再检查队列。加入下一片会越过高水位时暂停读文件，收到低水位通知后复查，处理取消、超时及关闭。控制发送端应用队列和接收端未落盘数据量。浏览器用 `bufferedAmount`、`bufferedAmountLowThreshold`、`bufferedamountlow`，Rust 用 `buffered_amount`、`set_buffered_amount_low_threshold`、`on_buffered_amount_low`。排队成功仅说明本端接受消息。[W3C 低水位事件](https://www.w3.org/TR/webrtc/#dom-rtcdatachannel-bufferedamountlowthreshold) · [Rust 背压示例](https://github.com/webrtc-rs/webrtc/tree/v0.17.5/examples/examples/data-channels-flow-control)

## Linux 容器验收方案

在隔离的 Linux 容器网络中分别运行授权和信令服务、coturn、带可交互测试窗口的 Rust 被控端、真实 Chromium 主控。再用 Rust 桌面主控复跑同一组场景。固定镜像、浏览器版本和配置，在每个场景创建新会话。每次成功建连后从主控发出鼠标与键盘输入，核对远端应用及返回视频的变化，双向交换测试文本和文件。

| 场景 | 可复现条件 | 验收证据 |
| --- | --- | --- |
| 直连 | 两端同网段，允许互通，`all`，不配置 TURN | 选中候选对两侧均无 `relay`，输入生效且画面随之变化。 |
| 候选乱序 | 信令测试端先交付候选再交付 SDP，Rust 发出的候选按协商结果补齐媒体标识 | 浏览器在设置 SDP 后成功添加本轮候选，旧轮候选未被使用，实际画面可见。 |
| 自动回退 | 两端分别接入互相隔离的子网，只能访问各自可达的信令与中继服务，维持 `all`，确认有直连候选 | 至少一端实际选中 `relay`。同样隔离下移除 TURN 应建连失败。 |
| 强制中继 | 同网段，浏览器用 `relay`，Rust 用 [`RTCIceTransportPolicy::Relay`](https://github.com/webrtc-rs/webrtc/blob/v0.17.5/webrtc/src/ice_transport/ice_gatherer.rs#L82-L94) | 两端本地选中候选均为 `relay`。分三轮只配置 UDP、TCP 或 TLS/TCP 服务，逐项记录结果。 |
| 凭据与撤权 | 强制中继时用已过期凭据新建会话，另以有效凭据连接后撤销授权 | 过期凭据无法新建中继连接，有效凭据可以。初次 [401 质询](https://github.com/coturn/coturn/blob/4.19.2/man/man1/turnserver.1#L1355-L1365) 属于正常流程，需核对最终分配结果。撤权后输入失效、传输中止、不能续签。 |
| 背压与恢复 | 限制到 5 Mbit/s，双向分别传 32 MiB 固定文件，记录水位，随后在另一轮传输中断网 | 观察暂停和恢复，完整文件两端校验值一致。断线后可取消、无误报完成、无按键残留。重新协商时旧候选被丢弃。 |

**如何证明选路。** 在业务有流量时，浏览器沿 `getStats()` 中每个活动 `transport.selectedCandidatePairId` 找到候选对，再按 `localCandidateId` 和 `remoteCandidateId` 读取两侧 `candidateType`。缺失时记录为未知。仅本地中继候选的 `relayProtocol` 能说明本端如何连向 TURN。Rust 端读取 `pc.sctp().transport().ice_transport().get_selected_candidate_pair().await` 的 `local.typ` 与 `remote.typ`。只收集到中继候选或观察到 TURN 分配，均不足以证明实际走了中继。[W3C 选中候选对](https://www.w3.org/TR/webrtc-stats/#dom-rtctransportstats-selectedcandidatepairid) · [中继协议](https://www.w3.org/TR/webrtc-stats/#dom-rtcicecandidatestats-relayprotocol) · [Rust 选中候选对](https://github.com/webrtc-rs/webrtc/blob/v0.17.5/webrtc/src/ice_transport/mod.rs#L77-L99)

**如何衡量交互延迟。** 让远端窗口在单击时翻转指定色块，主控在同一个单调时钟上记录发出输入至视频首次呈现对应色块的时差。按路径分别测空闲和传文件两种负载，每组至少 100 次，报告样本数、失败次数、p50、p95、首帧时间及最大队列。另记 [ICE 往返时间](https://www.w3.org/TR/webrtc-stats/#dom-rtcicecandidatepairstats-currentroundtriptime) 和 [解码帧计数](https://www.w3.org/TR/webrtc-stats/#dom-rtcinboundrtpstreamstats-framesdecoded) 用于定位问题。容器测量只覆盖指定拓扑、负载和实现，公网时延、Windows 行为仍需单独验证。
