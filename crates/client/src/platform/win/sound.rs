//! Sound through the audio sessions of Windows.
use crate::sound::{MAX_WAITING, PIECE, RATE, SPARE, next_piece};
use anyhow::Result;
use std::{
    collections::VecDeque,
    ptr::null_mut,
    slice,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::HANDLE,
        Media::{Audio::*, Multimedia::WAVE_FORMAT_IEEE_FLOAT},
        System::{
            Com::*,
            Threading::{CreateEventW, WaitForSingleObject},
        },
    },
    core::{HSTRING, Owned},
};

/// The samples of a piece on one side.
const FRAMES: u32 = PIECE as u32 / 2;
/// Between two looks at which output the user has chosen.
const ASK: Duration = Duration::from_secs(1);

/// The thread may use what is below for as long as this exists.
struct Com;

impl Com {
    fn enter() -> Result<Self> {
        // SAFETY: Each success is followed by one call of the opposite on the same thread.
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.ok()?;
        Ok(Self)
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        // SAFETY: It was entered on this thread, as nothing here can be sent to another one.
        unsafe { CoUninitialize() }
    }
}

/// The output that the user has chosen, and its name.
fn output() -> Result<(IMMDevice, HSTRING)> {
    // SAFETY: The name belongs to the caller, who frees it once.
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
        let device = all.GetDefaultAudioEndpoint(eRender, eConsole)?;
        let text = device.GetId()?;
        let name = text.to_hstring();
        CoTaskMemFree(Some(text.0.cast()));
        Ok((device, name))
    }
}

/// A stream from or to the output. Whoever uses it drops it before the rest.
struct Line {
    client: IAudioClient,
    output: HSTRING,
    asked: Instant,
    _com: Com,
}

impl Line {
    fn open(flags: u32) -> Result<Self> {
        let com = Com::enter()?;
        let (device, output) = output()?;
        let format = WAVEFORMATEX {
            wFormatTag: WAVE_FORMAT_IEEE_FLOAT as u16,
            nChannels: 2,
            nSamplesPerSec: RATE,
            nAvgBytesPerSec: RATE * 8,
            nBlockAlign: 8,
            wBitsPerSample: 32,
            cbSize: 0,
        };
        let flags =
            flags | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;
        // In units of 100 ns.
        let room = i64::from(MAX_WAITING * FRAMES) * 10_000_000 / i64::from(RATE);
        // SAFETY: Windows copies the format.
        let client = unsafe {
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
            client.Initialize(AUDCLNT_SHAREMODE_SHARED, flags, room, 0, &format, None)?;
            client
        };
        Ok(Self {
            client,
            output,
            asked: Instant::now(),
            _com: com,
        })
    }

    /// Whether the user has chosen another output since.
    fn is_old(&mut self) -> Result<bool> {
        if self.asked.elapsed() < ASK {
            return Ok(false);
        }
        self.asked = Instant::now();
        Ok(output()?.1 != self.output)
    }
}

/// Hears everything that this computer plays.
pub(crate) struct Ear {
    capture: IAudioCaptureClient,
    heard: VecDeque<f32>,
    /// Windows passes nothing on while nobody plays anything, so this plays silence.
    silence: Speaker,
    line: Line,
    ready: Owned<HANDLE>,
}

impl Ear {
    /// Whether there is an output at all.
    pub fn exists() -> Result<()> {
        let _com = Com::enter()?;
        output().map(drop)
    }

    pub fn open() -> Result<Self> {
        let line = Line::open(AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK)?;
        // SAFETY: The event outlives the stream that sets it, as it is dropped after it.
        unsafe {
            let ready = Owned::new(CreateEventW(None, false, false, None)?);
            line.client.SetEventHandle(*ready)?;
            let ear = Self {
                capture: line.client.GetService()?,
                heard: VecDeque::new(),
                silence: Speaker::open()?,
                line,
                ready,
            };
            ear.line.client.Start()?;
            Ok(ear)
        }
    }

    /// Whether the user has chosen another output since.
    pub fn is_old(&mut self) -> Result<bool> {
        self.line.is_old()
    }

    /// The next piece, or nothing if it has not been played in this time.
    pub fn hear(&mut self, wait: Duration) -> Result<Option<[f32; PIECE]>> {
        if self.heard.len() < PIECE {
            self.silence.hush()?;
            // SAFETY: The event exists. Whatever ends the wait, the next step finds out more.
            unsafe { WaitForSingleObject(*self.ready, wait.as_millis() as u32) };
            self.take()?;
        }
        Ok(next_piece(&mut self.heard))
    }

    fn take(&mut self) -> Result<()> {
        // SAFETY: The samples are there from the one call until the other.
        unsafe {
            while self.capture.GetNextPacketSize()? > 0 {
                let (mut data, mut frames, mut flags) = (null_mut(), 0, 0);
                self.capture
                    .GetBuffer(&mut data, &mut frames, &mut flags, None, None)?;
                let count = frames as usize * 2;
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                    self.heard.extend(std::iter::repeat_n(0., count));
                } else {
                    self.heard
                        .extend(slice::from_raw_parts(data.cast::<f32>(), count));
                }
                self.capture.ReleaseBuffer(frames)?;
            }
        }
        Ok(())
    }
}

/// Plays sound on this computer.
pub(crate) struct Speaker {
    render: IAudioRenderClient,
    line: Line,
}

impl Speaker {
    pub fn open() -> Result<Self> {
        let line = Line::open(0)?;
        // SAFETY: The stream is initialized.
        unsafe {
            let render = line.client.GetService()?;
            line.client.Start()?;
            Ok(Self { render, line })
        }
    }

    /// How many samples are still to be played.
    pub fn waiting(&mut self) -> Result<usize> {
        if self.line.is_old()? {
            *self = Self::open()?;
        }
        // SAFETY: The stream is initialized.
        Ok(unsafe { self.line.client.GetCurrentPadding()? } as usize * 2)
    }

    pub fn play(&mut self, piece: &[f32; PIECE]) -> Result<()> {
        // The next piece may come late.
        if self.waiting()? == 0 {
            self.be_silent(SPARE as u32 / 2)?;
        }
        // SAFETY: There is room for so many samples from the one call until the other.
        unsafe {
            let room = self.render.GetBuffer(FRAMES)?;
            slice::from_raw_parts_mut(room.cast::<f32>(), PIECE).copy_from_slice(piece);
            self.render.ReleaseBuffer(FRAMES, 0)?;
        }
        Ok(())
    }

    /// Plays silence for as long as there is room for it.
    fn hush(&self) -> Result<()> {
        // SAFETY: The stream is initialized.
        let (all, waiting) = unsafe {
            let client = &self.line.client;
            (client.GetBufferSize()?, client.GetCurrentPadding()?)
        };
        self.be_silent(all - waiting)
    }

    fn be_silent(&self, frames: u32) -> Result<()> {
        // SAFETY: Windows does not read samples that are declared silent.
        unsafe {
            self.render.GetBuffer(frames)?;
            self.render
                .ReleaseBuffer(frames, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)?;
        }
        Ok(())
    }
}
