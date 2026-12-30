I read `relay.rs` and `native/*` in full, plus `host.rs`, `peer.rs`, client and server `signal.rs`, `input_wire.rs` and `viewer/*`. I skimmed `rate.rs`, `transfer/*`, the rest of the server, `shared` and the tests. I built and ran nothing from the repo. 

**Main result:** the extracted state machines are mostly sound and tested. The bugs are in how `run_host` / `run_viewer` drive them. Fix bugs 1–5 before refactoring; deepenings A–C then give those fixes one home.

`native/` below means `crates/client/src/native/`.

# Bugs, by impact

**1. Native file transfer collapses to 2 Mbit/s on WAN and never recovers.** `native/stream.rs:23-29, 534-536, 683-703`. Confidence: high.
- The rate only rises when `srtt < 5 ms`, but every `poll_send` containing a retransmit halves it. Above 5 ms RTT it can only fall.
- The initial RTO is 60 ms. With 60–120 ms RTT, every chunk is retransmitted once before its ack arrives. A clean RTT sample needs `retransmits == 0`, and RTO growth needs `>= 2`, so neither ever happens.
- I checked this with a small Python model of the sender, not the real code:

| RTT | Loss | Goodput |
|---|---|---|
| 50 ms | none | 5.1 Mbit/s |
| 70–150 ms | none | about 1.06 Mbit/s, floor reached at 61 ms |
| 20 ms | 0.5% | 2.2 Mbit/s |

- Fix: seed RTO from the path RTT, back off at most once per RTT, and allow recovery at any RTT.
- Separately, `Wire::send` caps unacked data at 32 KiB (`transfer/wire.rs:193`), so the ADR's 64 KiB window is never filled.

**2. Lost key or button releases leave input stuck on the host.** Confidence: high for (a) and (b), medium for (c).
- **(a)** `native/input.rs:114-117` silently drops an unacked event after 900 ms, but the session survives 10 s of silence. Trigger: release a key during an outage longer than 0.9 s. Every direct→relay demotion needs at least 1.5 s of silence, so it qualifies. The key stays held until a repeat press and release, a focus-loss `Reset`, or disconnect. `tests/netem.sh --outage` only covers 0.5 s.
- **(b)** `native/mod.rs:1163-1171` ignores the `input_tx.try_send` result and still acks. Trigger: the 256-slot queue fills while `platform::start` waits on a Wayland portal dialog, since the viewer is already Ready. The browser path acks only after a successful enqueue (`host.rs:258`).
- **(c)** `native/input.rs:193` acks events more than 64 ahead without storing them.
- Fix: send an ordered `Reset` after an expiry, and never ack an event that was not accepted. ADR 0003's 900 ms expiry can stay.

**3. One RTT spike cuts video bitrate by 20%.** Confidence: high.
- `VideoAck` carries the last ping RTT (`native/mod.rs:641`). Pings run every 500 ms, while `Rate` accepts a sample about every 250 ms, so each RTT is counted twice.
- `Rate::update` treats two consecutive elevated samples as sustained congestion (`rate.rs:473`). A single ping 23–48 ms above baseline therefore triggers the cut, and probing upward waits 8 s.
- The test `a_single_delayed_report_never_restarts_the_encoder` asserts the opposite, but calls `update` directly.
- ADR 0002 says InputAck RTT feeds rate control. In code it only reaches the UI.

**4. On Windows, one ICMP reply can end the session.** `native/mod.rs:674, 1002` (`res?` on `recv_from`). Confidence: high for ConnectionReset, medium for oversized datagrams.
- Windows returns `ConnectionReset` after an ICMP port-unreachable. The locked `webrtc-util` 0.17.5 documents and ignores this (`conn_udp_listener.rs:179`). Neither mio nor this repo handles it.
- Trigger: probing a candidate address where some other machine answers "port closed".
- A datagram over 2048 bytes should also error on Windows (`WSAEMSGSIZE`). Anyone who can reach the port could then kill the session.
- Fix: ignore per-datagram receive errors.

**5. Unneeded switch to TCP relay.** `native/mod.rs:122-130, 512-526, 623, 919`. Confidence: high.
- The 350 ms fallback timer starts before the signaling handshake, and nothing reads UDP during it.
- Trigger: DNS plus the offer/answer round trip takes longer than 350 ms. The first `poll_timers` starts TCP while the UDP RegAck sits unread. The TCP completion handler then overrides a working UDP relay.

**6. Anonymous clients can block all TCP relay.** `crates/server/src/relay.rs:82, 1662, 1851-1860`. Confidence: high.
- The 10 s limit restarts on every message. 256 connections each sending a STUN Binding every 9 s hold every slot, and there is no per-IP cap.
- Fix: one absolute deadline until Allocate succeeds.

**7. A full outbound queue closes the TURN/TCP connection.** `relay.rs:1886-1890` (same pattern at 1813). Confidence: high on the logic, low on frequency.
- Trigger: a browser on TURN/TCP with a saturated downlink sends Refresh or CreatePermission while 256 packets are queued.
- The allocation is deleted, and re-Allocate is refused once the 30 s ticket has expired (line 949).
- Fix: drop the reply instead of closing.

**Lower priority:**
- `native/video.rs:107`: frames over 512 fragments (about 590 KB) overwrite their own NACK history before being sent. I don't know how often encoders emit frames that large.
- `native/stream.rs:582-594` says "wake now" in a case where `:739` refuses to send, which busy-loops. It needs a slow receiver, because of the 32 KiB cap.
- `relay.rs:1659`: `accept` errors such as EMFILE spin without a delay.
- `native/path.rs:495, 592`: after 10 s on relay, direct probing stops for good. This may be intentional.

# Deepening candidates, by payoff

**A. Make `TransportIo` a deep module. Strong, high confidence.**
- **Files:** `native/mod.rs:68-595, 669-759, 1000-1089`.
- **Friction:** both loops reach into `transport.tcp_relay`, `tcp_connecting`, `udp_reg_retries`, `tcp_fallback_at` and `path.set_relay_mode`.
  - The UDP, TCP, TCP-connected and TCP-lost arms are near-identical in both loops, about 85 lines each.
  - TCP-connect completion exists three times (533, 747, 1069). Bugs 4 and 5 currently need fixing in several places.
- **Change:** the interface becomes `establish`, `send`, `recv`, `process`, `deadline`, `poll`. Keep `recv` (cancel-safe) separate from `process` (which awaits sends), otherwise `select!` can drop a received frame.
- **Size:** about −150/+80 lines.
- **Tests:** late RegAck, TCP loss and receive errors become testable without video, input or file setup.

**B. One causal input state machine. Strong, high confidence.**
- **Files:** `native/input.rs:148-250`, `input_wire.rs:49-108`.
- **Friction:** ADR 0003 says the host reuses the same causal-order state machine, but there are two. Motion coalescing, the pending map and the apply loop are copied, with separate limits (`MAX_INFLIGHT` and `COPY_LIMIT`, both 64). Only the native copy has a gap timeout.
- **Change:** `NativeInputReceiver` keeps the ack and gap timer and delegates ordering to `Sequence`. "Accepted" becomes part of the result, so an ack cannot precede acceptance.
- **Size:** about −60 lines.
- **Tests:** one drag/barrier suite covers both transports, and the bug 2 fix lands once.

**C. Pull the send schedule out of `run_host`. Strong, medium-high confidence.**
- **Files:** `native/mod.rs:912-995, 1092-1115, 1149-1202`; `rate.rs:246-300`.
- **Friction:** ADR 0003's P0/P1/P2 priority and 32-per-ms burst rules live in loose locals (`retx_queue`, `fresh_video`, `burst_clock`, `burst_sent`).
  - `handle_host_frame` takes 10 arguments and `handle_viewer_frame` takes 8.
  - The only priority check is a real-socket test asserting input arrives in under 250 ms.
- **Change:** a socket-free host session struct with `on_frame`, `on_encoded`, `poll(now)` and `deadline`. The viewer gets the same shape only if it falls out naturally.
- **Size:** about 200 lines moved, little net change.
- **Tests:** priority, pacing and RTT-feed behaviour (bug 3) run on a fake clock.

**D. Share the host desktop-session driver. Worth exploring, high confidence.**
- **Files:** `host.rs:137-199` and `277-338`.
- **Friction:** desktop start, Active event, stop token, input worker and file task are duplicated. ADR 0002 says there should not be two business pipelines, and the copies have already diverged on acks (bug 2b).
- **Change:** one function taking the input receiver, a per-transport delivery closure and a `Wire`.
- **Size:** about −50 lines.
- **Tests:** modest gain, since `platform::start` is still not injectable.

**E. Simplify the TURN handlers inside `relay.rs`. Worth exploring, high confidence.**
- **Files:** `relay.rs:790-1303, 1601-1645, 1865-1918`.
- **Friction:**
  - 24 call sites build `signed_error(type, tx_id, code, reason, &ha1)` by hand.
  - Three handlers repeat the authenticate-and-match-allocation prologue.
  - The 401 challenge is written twice (799 and 1396), as is the nonce HMAC (715 and 735).
  - `RelayState` owns the `UdpSocket`, so handlers that already return plain outcomes can only be tested through sockets.
- **Change:** handlers return `Result<Reply, Reject>` and one place signs. Move the socket out of the state. Split STUN codec, TURN and native into private files. `RelayHub`'s interface stays the same.
- **Size:** about −200 lines, plus moves.
- **Tests:** expiry, quota and full-queue cases without sockets. Keep the socket tests.

**F. Move the `0xD2` frame and role into `shared`. Worth exploring, medium confidence.**
- **Files:** `relay.rs:26-30, 86, 90-115, 1556-1570`; `native/wire.rs:7-12, 49-125`; `native/crypto.rs:16-42`; `native/path.rs:155-205`.
- **Friction:** opcodes, the 1320 limit, the 49- and 21-byte lengths and the role byte are defined on both sides. The server's `NATIVE_*` constants are `pub` only for tests.
- **Why not Strong:** the client's end-to-end tests already run against the real `RelayHub`, so drift would be caught.
- **Size:** about −80 net.

**G. Delete dead and pass-through code. Strong, high confidence, about −120 lines.**
- **Server:** `NativeEndpoint.last_seen` is written six times and never read. `RelayHub::relayed_ip()` has no callers.
- **Fields sent but never used by the receiver:** `probe_id`, `path_tag`, `capture_ts_us`, `last_good_frame_id`, `recv_rate_kbps`, `STREAM_FLAG_FIN`. Removing them changes the wire format, so do it before `native-v1` has deployed users, or leave them. ADR 0003 mentions the capture timestamp.
- **Test-only:** `AssemblerStep.deadline` is read only by tests; production uses `assembler.deadline()`.
- **Shallow:** the `SignalTransport` trait only unwraps a struct. A `TransportChannels` argument does the same job.
- **Misplaced:** `TransportMode` is in `shared` with serde derives, but only the server uses it.
- **Repeated:** `native/path.rs` builds the same ping six times.

# Leave alone

- **`RelayHub` external interface:** small and deep. Dropping the guard revokes everything.
- **`HostRegistry` and `SignalRelay`** (server `signal.rs`): deep, socket-free and well tested.
- **`native/crypto.rs`:** small interface. The replay window updates only after authentication, and that is tested.
- **`PathState`:** a good clock-driven module. Its problems come from the callers (A).
- **`VideoSender` / `NativeVideoAssembler`:** cohesive. A lost PLI recovers through the 1 s heartbeat frame.
- **`WireChannel`:** a real seam with two production adapters.
- **`CaptureScheduler` / `produce`:** already shared by both transports.
- **WebRTC vs native NACK/FEC:** no duplication. The browser path uses the library responder.
- **Client STUN Binding parser:** about 80 lines against a frozen RFC, so sharing gains little.
- **STUN builder in `crates/server/tests/relay.rs`:** a useful independent check on the server's codec.
- **UDP relay endpoint pinning after NAT rebinding:** decided in ADR 0004.
