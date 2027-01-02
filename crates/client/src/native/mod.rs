mod crypto;
mod host;
mod input;
pub(crate) mod parity;
mod path;
mod relay;
mod socket;
mod stream;
mod transport;
mod video;
mod viewer;
mod wire;

pub(crate) use host::{BURST_GAP, BURST_PACKETS, EncodedFrame, HostNativeHooks, run_host};
pub(crate) use viewer::{ViewerSessionIo, ViewerSinks, run_viewer};

use std::time::Instant;
use stream::{NativeStream, StreamEngine};

pub(crate) fn stream_pair() -> (NativeStream, StreamEngine) {
    stream::pair(Instant::now())
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::{
        host::HostSession,
        viewer::ViewerSession,
        wire::{Frame, InputFrame},
    };
    use crate::{
        gamepads::{Gamepad, Gamepads, Rumble, gamepad_pair},
        input_wire::Message,
        platform::Input,
        signal::{Signal, StartNative},
        steering::Steering,
        transfer::{
            Clipboard, Transfer, TransferEvent,
            wire::{Wire, WireChannel},
        },
        video_settings::{SettingsDesk, VideoReport, VideoSettings},
    };
    use anyhow::Result;
    use bytes::Bytes;
    use raydesk_server::relay::{NativeTicket, RelayHub};
    use std::{
        sync::{
            Arc, Mutex,
            atomic::{AtomicU64, Ordering},
        },
        time::Duration,
    };
    use tokio::{
        net::UdpSocket,
        sync::{mpsc, oneshot, watch},
        time::timeout,
    };
    use tokio_util::task::AbortOnDropHandle;

    const WAIT: Duration = Duration::from_secs(5);

    struct HostEnd {
        ready: oneshot::Receiver<()>,
        encoded: mpsc::Sender<EncodedFrame>,
        inputs: mpsc::Receiver<Message>,
        stream: NativeStream,
        _task: AbortOnDropHandle<Result<()>>,
    }

    fn start_host(signal: Signal, start: StartNative, queue: usize) -> HostEnd {
        let (stream, engine) = stream_pair();
        let (ready_tx, ready) = oneshot::channel();
        let (encoded, encoded_rx) = mpsc::channel(4);
        let (input_tx, inputs) = mpsc::channel(queue);
        let hooks = HostNativeHooks {
            ready_tx,
            encoded_rx,
            input_tx,
            steering: Steering::new(Instant::now(), 15).0,
            gamepads: gamepad_pair().0,
            sound_rx: mpsc::channel(1).1,
        };
        HostEnd {
            ready,
            encoded,
            inputs,
            stream,
            _task: AbortOnDropHandle::new(tokio::spawn(run_host(signal, start, engine, hooks))),
        }
    }

    struct ViewerEnd {
        ready: mpsc::UnboundedReceiver<bool>,
        input: mpsc::Sender<Input>,
        frames: mpsc::Receiver<(Vec<u8>, Instant)>,
        wire_bytes: Arc<AtomicU64>,
        rtt: Arc<Mutex<Option<f32>>>,
        stream: NativeStream,
        _loss: mpsc::Sender<()>,
        _task: AbortOnDropHandle<Result<()>>,
    }

    fn start_viewer(signal: Signal, start: StartNative) -> ViewerEnd {
        let (stream, engine) = stream_pair();
        let (input, input_rx) = mpsc::channel(64);
        let (frame_tx, frames) = mpsc::channel(8);
        let (loss, decode_loss_rx) = mpsc::channel(2);
        let (ready_tx, ready) = mpsc::unbounded_channel();
        let wire_bytes = Arc::new(AtomicU64::new(0));
        let rtt = Arc::new(Mutex::new(None));
        let last_rtt = rtt.clone();
        let io = ViewerSessionIo {
            input_rx,
            decode_loss_rx,
            settings: watch::channel(VideoSettings::default()).1,
            gamepads: watch::channel(Gamepads::default()).1,
            on_ready: Box::new(move |relay| {
                let _ = ready_tx.send(relay);
            }),
            sinks: ViewerSinks {
                frame_tx,
                wire_bytes: wire_bytes.clone(),
                spread_us: Default::default(),
                on_rtt: Box::new(move |ms| *last_rtt.lock().unwrap() = Some(ms)),
                on_report: Box::new(|_| {}),
                on_rumble: Box::new(|_| {}),
                on_sound: Box::new(|_| {}),
            },
        };
        ViewerEnd {
            ready,
            input,
            frames,
            wire_bytes,
            rtt,
            stream,
            _loss: loss,
            _task: AbortOnDropHandle::new(tokio::spawn(run_viewer(signal, start, engine, io))),
        }
    }

    fn start_hub() -> RelayHub {
        let clock = Arc::new(raydesk_server::SystemClock);
        RelayHub::start("127.0.0.1:0".parse().unwrap(), Some("127.0.0.1"), clock).unwrap()
    }

    fn direct_start() -> StartNative {
        StartNative {
            session_id: [0x55; 16],
            relay_addr: None,
            relay_token: None,
            relay: false,
            signaling_is_loopback: true,
        }
    }

    fn relay_start(ticket: &NativeTicket, token: [u8; 32], relay_addr: String) -> StartNative {
        StartNative {
            session_id: ticket.session_id,
            relay_addr: Some(relay_addr),
            relay_token: Some(token),
            relay: true,
            signaling_is_loopback: true,
        }
    }

    async fn connected(host: &mut HostEnd, viewer: &mut ViewerEnd) -> bool {
        let relay = timeout(WAIT, viewer.ready.recv()).await.unwrap().unwrap();
        timeout(WAIT, &mut host.ready).await.unwrap().unwrap();
        relay
    }

    fn key(code: &str) -> Input {
        Input::Key {
            code: code.into(),
            down: true,
        }
    }

    async fn next_key(inputs: &mut mpsc::Receiver<Message>) -> String {
        match timeout(WAIT, inputs.recv()).await.unwrap().unwrap() {
            Message::Ordered(Input::Key { code, down: true }) => code,
            _ => panic!("expected a pressed key"),
        }
    }

    async fn show(host: &HostEnd, viewer: &mut ViewerEnd, idr: Vec<u8>) {
        host.encoded
            .send(EncodedFrame {
                data: Bytes::from(idr.clone()),
                duration: Duration::from_millis(16),
            })
            .await
            .unwrap();
        let (shown, _) = timeout(WAIT, viewer.frames.recv()).await.unwrap().unwrap();
        assert_eq!(shown, idr);
    }

    async fn stream_and_upload(mut host: HostEnd, mut viewer: ViewerEnd) {
        // A frame of several fragments arrives bit-exact.
        let mut idr = vec![0, 0, 0, 1, 0x65];
        idr.extend((0..15_000).map(|i| (i % 251) as u8));
        show(&host, &mut viewer, idr).await;
        assert!(viewer.wire_bytes.load(Ordering::Relaxed) >= 15_000);

        let dir = tempfile::tempdir().unwrap();
        let body: Vec<u8> = (0..(1024 * 1024)).map(|i| ((i * 13) % 251) as u8).collect();
        let source = dir.path().join("bulk.bin");
        std::fs::write(&source, &body).unwrap();
        let inbox = dir.path().join("host");
        let _serving = AbortOnDropHandle::new(tokio::spawn(Wire::from_channel(host.stream).serve(
            inbox.clone(),
            Clipboard::memory(),
            |_| {},
        )));
        let (commands, command_rx) = mpsc::channel(4);
        let (event_tx, mut events) = mpsc::unbounded_channel();
        let _client =
            AbortOnDropHandle::new(tokio::spawn(Wire::from_channel(viewer.stream).client(
                dir.path().join("viewer"),
                command_rx,
                move |ev| event_tx.send(ev).is_ok(),
            )));

        // A key pressed during the upload does not wait for it.
        commands.send(Transfer::Upload(source)).await.unwrap();
        let pressed = Instant::now();
        viewer.input.send(key("KeyZ")).await.unwrap();
        assert_eq!(next_key(&mut host.inputs).await, "KeyZ");
        let waited = pressed.elapsed();
        assert!(
            waited < Duration::from_millis(250),
            "input stalled behind upload: {waited:?}"
        );

        loop {
            match timeout(WAIT * 2, events.recv()).await.unwrap().unwrap() {
                TransferEvent::Complete(_) => break,
                TransferEvent::Progress { .. } => {}
                other => panic!("unexpected {other:?}"),
            }
        }
        assert_eq!(std::fs::read(inbox.join("bulk.bin")).unwrap(), body);
        assert!(viewer.rtt.lock().unwrap().is_some());
    }

    #[tokio::test]
    async fn a_direct_session_carries_video_input_and_files() {
        let (host_signal, viewer_signal) = Signal::memory_pair();
        let mut host = start_host(host_signal, direct_start(), 64);
        let mut viewer = start_viewer(viewer_signal, direct_start());
        assert!(!connected(&mut host, &mut viewer).await);
        stream_and_upload(host, viewer).await;
    }

    #[tokio::test]
    async fn a_relayed_session_carries_video_input_and_files() {
        let hub = start_hub();
        let ticket = hub.open_native_session();
        let start = |token| relay_start(&ticket, token, hub.public_addr());
        let (host_signal, viewer_signal) = Signal::memory_pair();
        let mut host = start_host(host_signal, start(ticket.host_token), 64);
        let mut viewer = start_viewer(viewer_signal, start(ticket.viewer_token));
        assert!(connected(&mut host, &mut viewer).await);
        stream_and_upload(host, viewer).await;
    }

    #[tokio::test]
    async fn a_viewer_without_udp_reaches_a_udp_host_through_the_tcp_relay() {
        let hub = start_hub();
        let relay = hub.local_addr();
        let ticket = hub.open_native_session();

        // The proxy forwards TCP, its UDP port swallows every datagram.
        let proxy = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let proxy_addr = proxy.local_addr().unwrap();
        let _blackhole = UdpSocket::bind(proxy_addr).await.unwrap();
        let _proxying = AbortOnDropHandle::new(tokio::spawn(async move {
            while let Ok((mut client, _)) = proxy.accept().await {
                if let Ok(mut upstream) = tokio::net::TcpStream::connect(relay).await {
                    tokio::spawn(async move {
                        let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
                    });
                }
            }
        }));

        let (host_signal, viewer_signal) = Signal::memory_pair();
        let host_start = relay_start(&ticket, ticket.host_token, relay.to_string());
        let viewer_start = relay_start(&ticket, ticket.viewer_token, proxy_addr.to_string());
        let mut host = start_host(host_signal, host_start, 16);
        let mut viewer = start_viewer(viewer_signal, viewer_start);
        assert!(connected(&mut host, &mut viewer).await);

        show(&host, &mut viewer, vec![0, 0, 0, 1, 0x65, 1, 2, 3, 4, 5]).await;
        viewer.input.send(key("KeyT")).await.unwrap();
        assert_eq!(next_key(&mut host.inputs).await, "KeyT");
    }

    #[tokio::test]
    async fn inputs_wait_in_order_while_the_host_queue_is_full() {
        let (host_signal, viewer_signal) = Signal::memory_pair();
        let mut host = start_host(host_signal, direct_start(), 1);
        let mut viewer = start_viewer(viewer_signal, direct_start());
        connected(&mut host, &mut viewer).await;

        let codes = ["KeyA", "KeyB", "KeyC", "KeyD", "KeyE"];
        for code in codes {
            viewer.input.send(key(code)).await.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
        for code in codes {
            assert_eq!(next_key(&mut host.inputs).await, code);
        }
    }

    fn host_session(now: Instant) -> (NativeStream, HostSession, Steering, SettingsDesk) {
        let (stream, engine) = stream_pair();
        let (steering, desk) = Steering::new(now, 15);
        let input_tx = mpsc::channel(8).0;
        let host = HostSession::new(now, engine, input_tx, steering.clone(), gamepad_pair().0);
        (stream, host, steering, desk)
    }

    fn picture(packets: usize) -> Bytes {
        let mut data = vec![7; packets * wire::MAX_VIDEO_PAYLOAD];
        data[..5].copy_from_slice(&[0, 0, 0, 1, 0x65]);
        data.into()
    }

    fn names(frames: &[Frame]) -> Vec<String> {
        frames
            .iter()
            .map(|frame| match frame {
                Frame::VideoFrag(frag) => format!("video {}", frag.seq),
                Frame::VideoParity(_) => "parity".into(),
                Frame::InputAck { ack_order, .. } => format!("ack {ack_order}"),
                Frame::StreamData(_) => "file".into(),
                other => format!("{other:?}"),
            })
            .collect()
    }

    #[tokio::test]
    async fn acknowledgements_pass_video_repairs_pass_new_pictures_and_files_go_last() {
        let start = Instant::now();
        let at = |us| start + Duration::from_micros(us);
        let (mut files, mut host, _steering, _desk) = host_session(start);
        files.send_binary(vec![1; 1_000].into()).await.unwrap();
        host.on_encoded(picture(40), 0);

        let first: Vec<_> = (1..=32).map(|seq| format!("video {seq}")).collect();
        assert_eq!(names(&host.poll(at(0))), first);
        assert_eq!(host.deadline(at(0)), Some(at(1_000)));

        host.on_frame(Frame::VideoNack(vec![2, 3]), at(200));
        host.on_frame(
            Frame::Input(InputFrame {
                flags: wire::INPUT_FLAG_ORDERED,
                order: 1,
                sent_ts_us: 100,
                input: key("KeyA"),
            }),
            at(200),
        );
        assert_eq!(names(&host.poll(at(200))), ["ack 1"]);

        let mut second = vec!["video 2".to_owned(), "video 3".to_owned()];
        second.extend((33..=40).map(|seq| format!("video {seq}")));
        second.push("file".to_owned());
        assert_eq!(names(&host.poll(at(1_000))), second);

        // Pictures carry parity until hardly any losses are left, and always on long ways.
        host.on_encoded(picture(9), 0);
        let mut repaired: Vec<_> = (41..=49).map(|seq| format!("video {seq}")).collect();
        repaired.extend(vec!["parity".to_owned(); 2]);
        assert_eq!(names(&host.poll(at(20_000))), repaired);
        host.on_encoded(picture(2_000), 0);
        for ms in 21..200 {
            host.poll(at(ms * 1_000));
        }
        for (far, expected) in [(false, "video 2050"), (true, "video 2051 parity")] {
            host.far = far;
            host.on_encoded(picture(1), 0);
            let mut last = names(&host.poll(at(200_000)));
            last.retain(|name| name != "file");
            assert_eq!(last.join(" "), expected);
        }
    }

    #[test]
    fn a_link_that_was_full_gets_the_packets_of_a_picture_one_after_the_other() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let (_files, mut host, steering, _desk) = host_session(start);
        for (ms, highest_seq, total_lost) in [(0, 0, 0), (300, 200, 100)] {
            let ack = Frame::VideoAck {
                highest_seq,
                total_lost,
                rtt_us: 30_000,
                recv_rate_kbps: 0,
            };
            host.on_frame(ack, at(ms));
        }
        // At 1.6 Mbit/s, 20 packets of 1200 bytes may take 80 ms at the most.
        assert_eq!(steering.bitrate(), 1_600_000);
        host.on_encoded(picture(20), 0);
        let sent: Vec<_> = (300..380).map(|ms| host.poll(at(ms)).len()).collect();
        assert!(
            sent[0] < 8 && sent[1..].iter().all(|&count| count < 2),
            "{sent:?}"
        );
        assert_eq!(sent.iter().sum::<usize>(), 20);
        assert_eq!(sent.iter().rposition(|&count| count > 0).unwrap() / 10, 5);

        // After a while without losses the link counts as wide again.
        host.on_encoded(picture(20), 0);
        assert_eq!(host.poll(at(40_000)).len(), 20);
    }

    #[test]
    fn one_delayed_ping_keeps_the_bitrate_and_lasting_delay_reduces_it() {
        let start = Instant::now();
        let (_files, mut host, steering, _desk) = host_session(start);
        let (_downloads, engine) = stream_pair();
        let (frame_tx, _frames) = mpsc::channel(8);
        let sinks = ViewerSinks {
            frame_tx,
            wire_bytes: Arc::new(AtomicU64::new(0)),
            spread_us: Default::default(),
            on_rtt: Box::new(|_| {}),
            on_report: Box::new(|_| {}),
            on_rumble: Box::new(|_| {}),
            on_sound: Box::new(|_| {}),
        };
        let mut viewer = ViewerSession::new(start, engine, sinks);

        // Pings come back every 500 ms, pictures flow at 50 fps.
        let mut last = 0;
        let mut reduced = |pings: &[u64], from: u64| {
            let mut reduced = false;
            for ms in from..from + pings.len() as u64 * 500 {
                let now = start + Duration::from_millis(ms);
                if ms % 500 == 0 {
                    let rtt = pings[((ms - from) / 500) as usize];
                    viewer.on_rtt(Duration::from_millis(rtt));
                }
                if ms % 20 == 0 {
                    host.on_encoded(picture(1), ms * 1000);
                }
                for frame in host.poll(now) {
                    viewer.on_frame(frame, now, ms * 1000);
                }
                for frame in viewer.poll(now, ms * 1000) {
                    host.on_frame(frame, now);
                }
                let bitrate = steering.bitrate();
                reduced |= bitrate < last;
                last = bitrate;
            }
            reduced
        };
        assert!(!reduced(&[20; 8], 0));
        assert!(!reduced(&[60, 20, 20, 60, 20], 4_000));
        assert!(reduced(&[60, 60, 60], 6_500));
    }

    #[test]
    fn settings_reach_the_host_despite_losses_and_older_hosts_are_not_asked() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let (_files, mut host, steering, mut desk) = host_session(start);
        let (_downloads, engine) = stream_pair();
        let reports = Arc::new(Mutex::new(Vec::new()));
        let told = reports.clone();
        let sinks = ViewerSinks {
            frame_tx: mpsc::channel(8).0,
            wire_bytes: Arc::new(AtomicU64::new(0)),
            spread_us: Default::default(),
            on_rtt: Box::new(|_| {}),
            on_report: Box::new(move |report| told.lock().unwrap().push(report)),
            on_rumble: Box::new(|_| {}),
            on_sound: Box::new(|_| {}),
        };
        let mut viewer = ViewerSession::new(start, engine, sinks);
        let asked = |frames: Vec<Frame>| {
            frames
                .into_iter()
                .filter(|frame| matches!(frame, Frame::VideoSettings(_)))
                .collect::<Vec<_>>()
        };

        let wanted = VideoSettings {
            revision: 1,
            mbps: Some(2),
            ..Default::default()
        };
        viewer.set_video(wanted, at(0));
        assert!(asked(viewer.poll(at(0), 0)).is_empty());

        // The first report says that this host has settings.
        let report = |revision| VideoReport {
            revision,
            fps: 60,
            mbps: 15,
            ..Default::default()
        };
        desk.report.send_replace(report(0));
        for frame in host.poll(at(10)) {
            viewer.on_frame(frame, at(10), 0);
        }
        assert_eq!(*reports.lock().unwrap(), [report(0)]);

        // The first packet is lost, the next one arrives.
        assert_eq!(asked(viewer.poll(at(10), 0)).len(), 1);
        assert!(asked(viewer.poll(at(20), 0)).is_empty());
        assert!(viewer.deadline(at(20)) <= at(260));
        let again = asked(viewer.poll(at(260), 0));
        assert_eq!(again.len(), 1);
        for frame in again {
            host.on_frame(frame, at(260));
        }
        assert_eq!(*desk.settings.borrow_and_update(), wanted);
        assert!(steering.bitrate() <= 2_000_000);

        desk.report.send_replace(report(1));
        for frame in host.poll(at(300)) {
            viewer.on_frame(frame, at(300), 0);
        }
        assert!(asked(viewer.poll(at(900), 0)).is_empty());
    }

    #[test]
    fn gamepads_reach_only_hosts_that_take_them_and_survive_losses() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let (link, mut gamepads) = gamepad_pair();
        let (_files, engine) = stream_pair();
        let (steering, desk) = Steering::new(start, 15);
        let mut host = HostSession::new(start, engine, mpsc::channel(8).0, steering, link);
        let (_downloads, engine) = stream_pair();
        let turned = Arc::new(Mutex::new(Vec::new()));
        let motors = turned.clone();
        let sinks = ViewerSinks {
            frame_tx: mpsc::channel(8).0,
            wire_bytes: Arc::new(AtomicU64::new(0)),
            spread_us: Default::default(),
            on_rtt: Box::new(|_| {}),
            on_report: Box::new(|_| {}),
            on_rumble: Box::new(move |rumble| motors.lock().unwrap().push(rumble)),
            on_sound: Box::new(|_| {}),
        };
        let mut viewer = ViewerSession::new(start, engine, sinks);
        let states = |viewer: &mut ViewerSession, ms| {
            let mut frames = viewer.poll(at(ms), 0);
            frames.retain(|frame| matches!(frame, Frame::Gamepads(_)));
            frames
        };

        let pressed = Gamepad {
            buttons: 1,
            ..Default::default()
        };
        let state = Gamepads {
            seq: 1,
            pads: [Some(pressed), None, None, None],
        };
        viewer.set_gamepads(state, at(0));
        assert!(states(&mut viewer, 0).is_empty());

        desk.report.send_replace(VideoReport {
            fps: 60,
            mbps: 15,
            gamepads: true,
            ..Default::default()
        });
        for frame in host.poll(at(10)) {
            viewer.on_frame(frame, at(10), 0);
        }
        // The first message is lost, the copy arrives.
        assert_eq!(states(&mut viewer, 10).len(), 1);
        assert!(states(&mut viewer, 20).is_empty());
        assert!(viewer.deadline(at(20)) <= at(30));
        for frame in states(&mut viewer, 30) {
            host.on_frame(frame, at(30));
        }
        assert_eq!(*gamepads.state.borrow_and_update(), state);
        let sent = |viewer: &mut ViewerSession, range: std::ops::Range<u64>| -> usize {
            range.map(|ms| states(viewer, ms).len()).sum()
        };
        assert_eq!(sent(&mut viewer, 31..570), 2);
        // The network may fail for longer than that.
        assert_eq!(sent(&mut viewer, 10_000..11_000), 2);
        viewer.set_gamepads(
            Gamepads {
                seq: 2,
                ..Default::default()
            },
            at(11_000),
        );
        assert_eq!(sent(&mut viewer, 11_000..20_000), 4);

        let strong = Rumble {
            motors: [[255, 0], [0; 2], [0; 2], [0; 2]],
        };
        gamepads.rumble.send_replace(strong);
        for frame in host.poll(at(2000)) {
            viewer.on_frame(frame, at(2000), 0);
        }
        assert_eq!(*turned.lock().unwrap(), [strong]);
    }

    #[test]
    fn a_report_comes_again_in_case_the_first_one_was_lost() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let (_files, mut host, _steering, desk) = host_session(start);
        let mut sent = |ms| {
            let hidden = |frame| match frame {
                Frame::VideoReport(report) => report.pointer_hidden,
                _ => None,
            };
            let told: Vec<_> = host.poll(at(ms)).into_iter().filter_map(hidden).collect();
            (told, host.deadline(at(ms)))
        };
        let tell = |hidden| {
            desk.report
                .send_modify(|report| report.pointer_hidden = Some(hidden));
        };
        tell(true);
        assert_eq!(sent(0), (vec![true], Some(at(50))));
        assert!(sent(49).0.is_empty());
        assert_eq!(sent(50), (vec![true], None));
        assert!(sent(500).0.is_empty());
        // Only the newest one is worth repeating.
        tell(true);
        assert_eq!(sent(600).0, [true]);
        tell(false);
        assert_eq!(sent(620), (vec![false], Some(at(670))));
        assert_eq!(sent(670), (vec![false], None));
    }
}
