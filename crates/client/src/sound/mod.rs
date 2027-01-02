//! The sound of the shared computer, in pieces of 5 ms.
use crate::{
    platform::{Ear, Speaker},
    video_settings::VideoSettings,
};
use anyhow::{Result, ensure};
use bytes::Bytes;
use opus::{Application, Bitrate, Channels, Decoder, Encoder};
use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};
use tokio::{
    runtime::Handle,
    sync::{mpsc, watch},
};

pub(crate) const RATE: u32 = 48_000;
/// The samples of a piece, left and right in turn.
pub(crate) const PIECE: usize = 480;
const BITRATE: i32 = 128_000;
/// Pieces that go along once more with each new one. So nothing is missing after two losses in a
/// row, and nobody has to wait for anything.
const COPIES: usize = 2;
pub(crate) const MAX_PIECES: usize = COPIES + 1;
/// The most bytes of a piece that are taken from another computer.
pub(crate) const MAX_PIECE: usize = 360;
/// Silent pieces after which nothing is sent until something plays again. In shorter pauses the
/// controller goes on hearing silence, as its buffer would have to fill anew.
const QUIET: u32 = 10 * RATE / (PIECE as u32 / 2);
/// Between two looks at whether the sound is still wanted.
const LOOK: Duration = Duration::from_millis(100);
/// Between two attempts to reach the sound server.
const RETRY: Duration = Duration::from_secs(1);
/// The decoder makes something up for as many missing pieces. After more, it would only be late.
const MAX_MADE_UP: u32 = 10;
/// As many pieces may wait for a program that is busy. Older sound has no use any more.
pub(crate) const MAX_WAITING: u32 = 20;
/// The most samples that wait in the speakers. Some computers hand sound on every 21 ms only.
pub(crate) const MOST: usize = 8 * PIECE;
/// Enough samples to wait for a piece that comes late.
pub(crate) const SPARE: usize = 2 * PIECE;
/// The pieces after which the speakers are looked at again.
const SPAN: u32 = 200;

/// Takes the first piece of what was heard, once it is complete.
pub(crate) fn next_piece(heard: &mut VecDeque<f32>) -> Option<[f32; PIECE]> {
    let samples = (heard.len() >= PIECE).then(|| heard.drain(..PIECE))?;
    let mut piece = [0.; PIECE];
    for (to, from) in piece.iter_mut().zip(samples) {
        *to = from;
    }
    Some(piece)
}

/// The newest piece and those before it, the newest first.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Packet {
    pub seq: u32,
    pub pieces: Vec<Bytes>,
}

pub(crate) struct Packer {
    encoder: Encoder,
    last: Packet,
}

impl Packer {
    pub fn new() -> Result<Self> {
        // This mode looks ahead less than the others.
        let mut encoder = Encoder::new(RATE, Channels::Stereo, Application::LowDelay)?;
        encoder.set_bitrate(Bitrate::Bits(BITRATE))?;
        encoder.set_vbr(false)?;
        Ok(Self {
            encoder,
            last: Packet {
                seq: 0,
                pieces: Vec::new(),
            },
        })
    }

    pub fn pack(&mut self, samples: &[f32; PIECE]) -> Result<Packet> {
        let piece = self.encoder.encode_vec_float(samples, MAX_PIECE)?;
        self.last.seq = self.last.seq.wrapping_add(1);
        self.last.pieces.truncate(COPIES);
        self.last.pieces.insert(0, piece.into());
        Ok(self.last.clone())
    }

    /// Counts pieces that nobody gets, so that the next one still tells its time.
    fn skip(&mut self, pieces: u32) {
        self.last.seq = self.last.seq.wrapping_add(pieces);
        self.last.pieces.clear();
    }
}

pub(crate) struct Unpacker {
    decoder: Decoder,
    /// The newest piece that was played.
    last: Option<u32>,
}

impl Unpacker {
    pub fn new() -> Result<Self> {
        Ok(Self {
            decoder: Decoder::new(RATE, Channels::Stereo)?,
            last: None,
        })
    }

    /// Everything that can be played now. An old packet has nothing new.
    pub fn unpack(&mut self, packet: &Packet) -> Vec<[f32; PIECE]> {
        let last = self.last.unwrap_or(packet.seq.wrapping_sub(1));
        let new = packet.seq.wrapping_sub(last);
        if new as i32 <= 0 {
            return Vec::new();
        }
        self.last = Some(packet.seq);
        let known = packet.pieces.len() as u32;
        (0..if new > MAX_MADE_UP { known } else { new })
            .rev()
            .map(|age| {
                let piece = packet.pieces.get(age as usize);
                let piece = piece.map_or(&[][..], |piece| piece);
                self.decode(piece).unwrap_or([0.; PIECE])
            })
            .collect()
    }

    /// Makes something up that fits if there is nothing.
    fn decode(&mut self, piece: &[u8]) -> Result<[f32; PIECE]> {
        let mut samples = [0.; PIECE];
        let count = self.decoder.decode_float(piece, &mut samples, false)?;
        ensure!(count == PIECE / 2, "a piece of another length");
        Ok(samples)
    }
}

/// Sends what this computer plays for as long as the controller wants it. Ends with the session.
pub(crate) fn send(mut settings: watch::Receiver<VideoSettings>, out: mpsc::Sender<Packet>) {
    let runtime = Handle::current();
    let mut told = false;
    let mut packer = None;
    let mut last = Instant::now();
    while runtime
        .block_on(settings.wait_for(|wanted| wanted.sound))
        .is_ok()
        && !out.is_closed()
    {
        if let Err(error) = listen(&settings, &out, &mut packer, &mut last) {
            if !std::mem::replace(&mut told, true) {
                eprintln!(
                    "{}",
                    t!("status.sound.silent", reason = format!("{error:#}"))
                );
            }
            std::thread::sleep(RETRY);
        }
    }
}

/// Goes on until nobody wants the sound or the user chooses another output.
fn listen(
    settings: &watch::Receiver<VideoSettings>,
    out: &mpsc::Sender<Packet>,
    packer: &mut Option<Packer>,
    last: &mut Instant,
) -> Result<()> {
    let mut ear = Ear::open()?;
    let packer = match packer {
        Some(packer) => packer,
        None => packer.insert(Packer::new()?),
    };
    packer.skip((last.elapsed().as_millis() / 5) as u32);
    let mut quiet = 0;
    while settings.borrow().sound && !out.is_closed() && !ear.is_old()? {
        let Some(piece) = ear.hear(LOOK)? else {
            continue;
        };
        *last = Instant::now();
        quiet = match piece.iter().all(|sample| *sample == 0.) {
            true => quiet + 1,
            false => 0,
        };
        if quiet > QUIET {
            packer.skip(1);
        } else {
            // Sound that the transport does not take in time is of no use later.
            let _ = out.try_send(packer.pack(&piece)?);
        }
    }
    Ok(())
}

/// Keeps few pieces waiting in the speakers, however many came at once.
#[derive(Default)]
struct Level {
    /// The fewest samples that waited lately.
    lowest: usize,
    seen: u32,
    /// How many pieces are left out.
    excess: usize,
}

impl Level {
    /// Whether the next piece follows those that wait, as the sound would fall behind the picture.
    fn takes(&mut self, waiting: usize) -> bool {
        self.lowest = match self.seen {
            0 => waiting,
            _ => self.lowest.min(waiting),
        };
        self.seen += 1;
        if self.seen == SPAN {
            self.seen = 0;
            self.excess = self.lowest.saturating_sub(SPARE) / PIECE;
        }
        if self.excess > 0 {
            self.excess -= 1;
            return false;
        }
        waiting + PIECE <= MOST
    }
}

/// Plays what arrives until the session ends.
pub(crate) fn play(packets: std::sync::mpsc::Receiver<Packet>) -> Result<()> {
    let mut unpacker = Unpacker::new()?;
    let mut playing: Option<(Speaker, Level)> = None;
    let mut told = false;
    let mut next_try = Instant::now();
    while let Ok(packet) = packets.recv() {
        if playing.is_none() && Instant::now() < next_try {
            continue;
        }
        let mut play = || {
            let (speaker, level) = match &mut playing {
                Some(playing) => playing,
                None => {
                    let speaker = Speaker::open()?;
                    // What came meanwhile is old by now.
                    packets.try_iter().for_each(drop);
                    playing.insert((speaker, Level::default()))
                }
            };
            for piece in unpacker.unpack(&packet) {
                if level.takes(speaker.waiting()?) {
                    speaker.play(&piece)?;
                }
            }
            Ok::<_, anyhow::Error>(())
        };
        if let Err(error) = play() {
            playing = None;
            next_try = Instant::now() + RETRY;
            if !std::mem::replace(&mut told, true) {
                eprintln!("{}", t!("status.sound.mute", reason = format!("{error:#}")));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tone of 440 Hz on the left and silence on the right.
    fn tone(pieces: usize) -> Vec<[f32; PIECE]> {
        let sample = |i: usize| (i as f32 * 440. / RATE as f32 * std::f32::consts::TAU).sin() / 2.;
        let piece = |n: usize| {
            std::array::from_fn(|i| match i % 2 {
                0 => sample(n * PIECE / 2 + i / 2),
                _ => 0.,
            })
        };
        (0..pieces).map(piece).collect()
    }

    fn packed(pieces: usize) -> Vec<Packet> {
        let mut packer = Packer::new().unwrap();
        let pack = |samples| packer.pack(samples).unwrap();
        tone(pieces).iter().map(pack).collect()
    }

    fn played<'a>(packets: impl IntoIterator<Item = &'a Packet>) -> Vec<[f32; PIECE]> {
        let mut unpacker = Unpacker::new().unwrap();
        let played = packets.into_iter();
        played.flat_map(|packet| unpacker.unpack(packet)).collect()
    }

    fn loudness(pieces: &[[f32; PIECE]], side: usize) -> f32 {
        let samples = pieces.iter().flatten().skip(side).step_by(2);
        let squares: Vec<f32> = samples.map(|sample| sample * sample).collect();
        (squares.iter().sum::<f32>() / squares.len() as f32).sqrt()
    }

    #[test]
    fn a_tone_arrives_on_its_side_and_as_loud_as_it_was() {
        let packets = packed(40);
        let bytes: usize = packets[9].pieces.iter().map(|piece| piece.len()).sum();
        assert_eq!(bytes, 240);
        let played = played(&packets);
        assert_eq!(played.len(), 40);
        let [left, right] = [0, 1].map(|side| loudness(&played[5..], side));
        assert!((left - 0.354).abs() < 0.02, "{left}");
        assert!(right < 0.01, "{right}");
    }

    /// Nobody else may play anything meanwhile.
    #[test]
    #[ignore = "needs speakers"]
    fn what_the_speakers_play_is_heard() {
        let (mut ear, mut speaker) = (Ear::open().unwrap(), Speaker::open().unwrap());
        let (mut next, mut heard) = (Instant::now(), Vec::new());
        let mut level = Level::default();
        for piece in tone(1000) {
            if level.takes(speaker.waiting().unwrap()) {
                speaker.play(&piece).unwrap();
            }
            next += Duration::from_millis(5);
            while let Some(wait) = next.checked_duration_since(Instant::now()) {
                heard.extend(ear.hear(wait).unwrap());
            }
        }
        let [left, right] = [0, 1].map(|side| loudness(&heard[heard.len() - 200..], side));
        assert!((left - 0.354).abs() < 0.02, "{left}");
        assert!(right < 0.01, "{right}");
    }

    #[test]
    fn two_losses_in_a_row_and_late_packets_change_nothing() {
        let packets = packed(20);
        let all = played(&packets);
        let some = packets
            .iter()
            .filter(|packet| ![6, 7, 11].contains(&packet.seq));
        assert!(played(some) == all);

        let mut mixed = packets.clone();
        mixed.swap(8, 9);
        mixed.insert(15, packets[3].clone());
        assert!(played(&mixed) == all);
    }

    #[test]
    fn longer_gaps_are_filled_for_a_moment_only() {
        let packets = packed(1000);
        let after = |missing: usize| {
            let some = packets[..10].iter().chain(&packets[10 + missing..]);
            played(some).len()
        };
        assert_eq!(after(4), 1000);
        // After more, sound that was made up would only be late.
        assert_eq!(after(900), 10 + 3 + 89);
    }

    /// Lets so many pieces come at once, each time as many are played, and tells how many were
    /// played of each hundred and how many wait in the end.
    fn speakers(at_once: usize, mut waiting: usize) -> (Vec<usize>, usize) {
        let mut level = Level::default();
        let mut hundred = || {
            let taken = (0..100 / at_once).map(|_| {
                let take = |_: &usize| {
                    let takes = level.takes(waiting * PIECE);
                    waiting += usize::from(takes);
                    takes
                };
                let taken = (0..at_once).filter(take).count();
                waiting = waiting.saturating_sub(at_once);
                taken
            });
            taken.sum()
        };
        let played = (0..10).map(|_| hundred()).collect();
        (played, waiting)
    }

    #[test]
    fn what_waits_in_the_speakers_shrinks_to_what_is_needed() {
        assert_eq!(speakers(1, 2), (vec![100; 10], 2));
        // After a delay of the network, all that it held back comes together.
        let (played, waiting) = speakers(1, 7);
        assert_eq!((played.iter().sum::<usize>(), waiting), (995, 2));
        // Sound that always comes in such portions needs the room.
        assert_eq!(speakers(5, 1), (vec![100; 10], 1));
        // The speakers stand still.
        let mut level = Level::default();
        assert!(!level.takes(MOST));
    }

    #[test]
    fn a_pause_is_neither_a_loss_nor_a_delay() {
        for (pause, heard) in [(4, 5), (1000, 1)] {
            let (mut packer, mut unpacker) = (Packer::new().unwrap(), Unpacker::new().unwrap());
            let samples = &tone(1)[0];
            let before = packer.pack(samples).unwrap();
            packer.skip(pause);
            let after = packer.pack(samples).unwrap();
            assert_eq!(after.seq - before.seq, pause + 1);
            assert_eq!(unpacker.unpack(&before).len(), 1);
            assert_eq!(unpacker.unpack(&after).len(), heard);
        }
    }

    #[test]
    fn nonsense_from_the_other_computer_is_silence() {
        let wrong = Packet {
            seq: u32::MAX,
            pieces: vec![Bytes::from_static(&[255; 7])],
        };
        let mut unpacker = Unpacker::new().unwrap();
        assert_eq!(unpacker.unpack(&wrong), [[0.; PIECE]]);
        // The numbers go on from the beginning after the last one.
        let [first, ..] = &packed(1)[..] else {
            unreachable!()
        };
        let next = Packet {
            seq: 0,
            ..first.clone()
        };
        assert_eq!(unpacker.unpack(&next).len(), 1);
        assert_eq!(unpacker.unpack(&next).len(), 0);
    }
}
