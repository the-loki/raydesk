//! Sound through PulseAudio, or through PipeWire, which offers the same interface.
use crate::sound::{MAX_WAITING, MOST, PIECE, RATE, SPARE, next_piece};
use anyhow::{Result, anyhow, ensure};
use std::{
    cell::RefCell,
    collections::VecDeque,
    ffi::{CStr, CString, c_char, c_int, c_void},
    ptr::{self, NonNull, null, null_mut},
    rc::Rc,
    time::{Duration, Instant},
};

/// What the library hides.
#[repr(C)]
struct Opaque([u8; 0]);

#[repr(C)]
struct SampleSpec {
    format: c_int,
    rate: u32,
    channels: u8,
}

#[repr(C)]
struct BufferAttr {
    maxlength: u32,
    tlength: u32,
    prebuf: u32,
    minreq: u32,
    fragsize: u32,
}

/// What the server tells about itself, as far as it is of interest here.
#[repr(C)]
struct ServerInfo {
    names: [*const c_char; 4],
    format: SampleSpec,
    output: *const c_char,
}

type OnServer = extern "C" fn(*mut Opaque, *const ServerInfo, *mut c_void);

#[link(name = "pulse")]
unsafe extern "C" {
    fn pa_mainloop_new() -> *mut Opaque;
    fn pa_mainloop_free(m: *mut Opaque);
    fn pa_mainloop_get_api(m: *mut Opaque) -> *mut Opaque;
    fn pa_mainloop_prepare(m: *mut Opaque, timeout_us: c_int) -> c_int;
    fn pa_mainloop_poll(m: *mut Opaque) -> c_int;
    fn pa_mainloop_dispatch(m: *mut Opaque) -> c_int;
    fn pa_context_new(api: *mut Opaque, name: *const c_char) -> *mut Opaque;
    fn pa_context_unref(c: *mut Opaque);
    fn pa_context_connect(
        c: *mut Opaque,
        server: *const c_char,
        flags: c_int,
        spawn: *const c_void,
    ) -> c_int;
    fn pa_context_disconnect(c: *mut Opaque);
    fn pa_context_get_state(c: *const Opaque) -> c_int;
    fn pa_context_errno(c: *const Opaque) -> c_int;
    fn pa_context_get_server_info(
        c: *mut Opaque,
        on_server: OnServer,
        data: *mut c_void,
    ) -> *mut Opaque;
    fn pa_operation_unref(o: *mut Opaque);
    fn pa_strerror(error: c_int) -> *const c_char;
    fn pa_stream_new(
        c: *mut Opaque,
        name: *const c_char,
        spec: *const SampleSpec,
        map: *const c_void,
    ) -> *mut Opaque;
    fn pa_stream_unref(s: *mut Opaque);
    fn pa_stream_get_state(s: *const Opaque) -> c_int;
    fn pa_stream_connect_record(
        s: *mut Opaque,
        device: *const c_char,
        attr: *const BufferAttr,
        flags: c_int,
    ) -> c_int;
    fn pa_stream_connect_playback(
        s: *mut Opaque,
        device: *const c_char,
        attr: *const BufferAttr,
        flags: c_int,
        volume: *const c_void,
        sync: *mut Opaque,
    ) -> c_int;
    fn pa_stream_disconnect(s: *mut Opaque) -> c_int;
    fn pa_stream_peek(s: *mut Opaque, data: *mut *const c_void, bytes: *mut usize) -> c_int;
    fn pa_stream_drop(s: *mut Opaque) -> c_int;
    fn pa_stream_get_device_name(s: *const Opaque) -> *const c_char;
    fn pa_stream_get_buffer_attr(s: *const Opaque) -> *const BufferAttr;
    fn pa_stream_writable_size(s: *const Opaque) -> usize;
    fn pa_stream_write(
        s: *mut Opaque,
        data: *const c_void,
        bytes: usize,
        free: *const c_void,
        offset: i64,
        seek: c_int,
    ) -> c_int;
}

const NO_AUTOSPAWN: c_int = 1;
/// Both let the server work in steps as short as the pieces, one for each direction.
const ADJUST_LATENCY: c_int = 0x2000;
const EARLY_REQUESTS: c_int = 0x4000;
const FLOAT32: c_int = 5;
/// The states of a connection and of a stream in which they work.
const CONNECTED: c_int = 4;
const STREAMING: c_int = 2;
const DEFAULT: u32 = u32::MAX;
const PIECE_BYTES: u32 = bytes(PIECE);
/// How long the sound server may take to answer.
const PATIENCE: Duration = Duration::from_secs(2);
/// Between two questions which output the user has chosen.
const ASK: Duration = Duration::from_secs(1);

const fn bytes(samples: usize) -> u32 {
    (samples * size_of::<f32>()) as u32
}

/// A connection to the sound server with one stream. Whoever uses it also drives it.
struct Line {
    main: NonNull<Opaque>,
    context: *mut Opaque,
    stream: *mut Opaque,
}

impl Drop for Line {
    fn drop(&mut self) {
        // SAFETY: All of them were made by the library, and nothing uses them any more.
        unsafe {
            if !self.stream.is_null() {
                pa_stream_disconnect(self.stream);
                pa_stream_unref(self.stream);
            }
            if !self.context.is_null() {
                pa_context_disconnect(self.context);
                pa_context_unref(self.context);
            }
            pa_mainloop_free(self.main.as_ptr());
        }
    }
}

impl Line {
    fn connect() -> Result<Self> {
        // SAFETY: The name is a C string, and each pointer is checked before it is used.
        let line = unsafe {
            let main = NonNull::new(pa_mainloop_new()).ok_or_else(|| anyhow!("PulseAudio"))?;
            let context = pa_context_new(pa_mainloop_get_api(main.as_ptr()), c"Raydesk".as_ptr());
            Self {
                main,
                context,
                stream: null_mut(),
            }
        };
        ensure!(!line.context.is_null(), "PulseAudio");
        // SAFETY: The context exists. No server means the one of the user.
        line.check(unsafe { pa_context_connect(line.context, null(), NO_AUTOSPAWN, null()) })?;
        line.wait(|line| unsafe { pa_context_get_state(line.context) } == CONNECTED)?;
        Ok(line)
    }

    /// Adds the stream, which the function connects.
    fn stream(mut self, connect: impl FnOnce(*mut Opaque) -> c_int) -> Result<Self> {
        let spec = SampleSpec {
            format: FLOAT32,
            rate: RATE,
            channels: 2,
        };
        // SAFETY: The library copies what it needs of the name and of the format.
        self.stream = unsafe { pa_stream_new(self.context, c"Raydesk".as_ptr(), &spec, null()) };
        ensure!(!self.stream.is_null(), self.error());
        self.check(connect(self.stream))?;
        self.wait(|line| unsafe { pa_stream_get_state(line.stream) } == STREAMING)?;
        Ok(self)
    }

    fn error(&self) -> anyhow::Error {
        // SAFETY: The library returns a text that stays.
        let text = unsafe { CStr::from_ptr(pa_strerror(pa_context_errno(self.context))) };
        anyhow!("PulseAudio: {}", text.to_string_lossy())
    }

    fn check(&self, result: c_int) -> Result<()> {
        if result < 0 {
            Err(self.error())
        } else {
            Ok(())
        }
    }

    fn wait(&self, is_done: impl Fn(&Self) -> bool) -> Result<()> {
        let start = Instant::now();
        while !is_done(self) {
            ensure!(start.elapsed() < PATIENCE, t!("error.sound.no_answer"));
            self.turn(Duration::from_millis(50))?;
        }
        Ok(())
    }

    /// Lets the library work on what has arrived, and waits for something for so long at most.
    /// Tells whether there was anything.
    fn turn(&self, wait: Duration) -> Result<bool> {
        // SAFETY: These belong together in this order, and a poll that fails is not dispatched.
        let result = unsafe {
            let main = self.main.as_ptr();
            match pa_mainloop_prepare(main, wait.as_micros() as c_int) {
                0.. => match pa_mainloop_poll(main) {
                    0.. => pa_mainloop_dispatch(main),
                    failed => failed,
                },
                failed => failed,
            }
        };
        self.check(result)?;
        // SAFETY: The context exists, and so does the stream where it is asked.
        let fails = unsafe {
            pa_context_get_state(self.context) > CONNECTED
                || !self.stream.is_null() && pa_stream_get_state(self.stream) > STREAMING
        };
        if fails {
            Err(self.error())
        } else {
            Ok(result > 0)
        }
    }

    /// One turn reads or sends no more than a part of a message.
    fn settle(&self) -> Result<()> {
        while self.turn(Duration::ZERO)? {}
        Ok(())
    }
}

/// Hears everything that this computer plays.
pub(crate) struct Ear {
    line: Line,
    heard: VecDeque<f32>,
    /// The library writes here as long as there is the line, which is dropped first.
    output: Rc<RefCell<Output>>,
    asked: Instant,
}

/// The output that the user has chosen. Its name is empty if there is none.
#[derive(Default)]
struct Output {
    name: Option<CString>,
    is_new: bool,
}

extern "C" fn on_server(_: *mut Opaque, info: *const ServerInfo, output: *mut c_void) {
    // SAFETY: The question came with an output. The library returns texts, or nothing if it failed.
    unsafe {
        let Some(info) = info.as_ref() else { return };
        let name = match info.output.is_null() {
            true => c"",
            false => CStr::from_ptr(info.output),
        };
        let mut output = (*output.cast::<RefCell<Output>>()).borrow_mut();
        output.is_new |= output.name.as_deref().is_some_and(|last| last != name);
        output.name = Some(name.into());
    }
}

/// Asks for the output that the user has chosen. The answer comes in a turn of the line.
fn ask(line: &Line, output: &Rc<RefCell<Output>>) {
    // SAFETY: Whoever asks keeps the output for longer than the line.
    unsafe {
        let output = Rc::as_ptr(output).cast_mut().cast();
        let asked = pa_context_get_server_info(line.context, on_server, output);
        if !asked.is_null() {
            pa_operation_unref(asked);
        }
    }
}

impl Ear {
    /// Whether there is a sound server at all.
    pub fn exists() -> Result<()> {
        Line::connect().map(drop)
    }

    pub fn open() -> Result<Self> {
        let output = Rc::default();
        let line = Line::connect()?;
        ask(&line, &output);
        line.wait(|_| output.borrow().name.is_some())?;
        let name = output.borrow().name.clone().unwrap_or_default();
        ensure!(!name.is_empty(), t!("error.sound.no_output"));
        // Older servers give a microphone to those who ask for the default monitor.
        let monitor = CString::new([name.to_bytes(), b".monitor"].concat())?;
        let attr = BufferAttr {
            maxlength: MAX_WAITING * PIECE_BYTES,
            tlength: DEFAULT,
            prebuf: DEFAULT,
            minreq: DEFAULT,
            fragsize: PIECE_BYTES,
        };
        // SAFETY: The library copies the name and the numbers.
        let line = line.stream(|stream| unsafe {
            pa_stream_connect_record(stream, monitor.as_ptr(), &attr, ADJUST_LATENCY)
        })?;
        // SAFETY: The stream is connected, and the library returns a text or nothing.
        let given = unsafe { pa_stream_get_device_name(line.stream) };
        let given = (!given.is_null()).then(|| unsafe { CStr::from_ptr(given) });
        let is_monitor = given.is_none_or(|given| given.to_bytes().ends_with(b".monitor"));
        ensure!(is_monitor, t!("error.sound.not_output"));
        Ok(Self {
            line,
            heard: VecDeque::new(),
            output,
            asked: Instant::now(),
        })
    }

    /// Whether the user has chosen another output since.
    pub fn is_old(&mut self) -> Result<bool> {
        if self.asked.elapsed() >= ASK {
            self.asked = Instant::now();
            ask(&self.line, &self.output);
        }
        Ok(self.output.borrow().is_new)
    }

    /// The next piece, or nothing if it has not been played in this time.
    pub fn hear(&mut self, wait: Duration) -> Result<Option<[f32; PIECE]>> {
        if self.heard.len() < PIECE {
            self.line.turn(wait)?;
            self.take()?;
        }
        Ok(next_piece(&mut self.heard))
    }

    fn take(&mut self) -> Result<()> {
        loop {
            let (mut data, mut bytes) = (null(), 0);
            // SAFETY: The library fills in where the samples are until they are dropped.
            self.line
                .check(unsafe { pa_stream_peek(self.line.stream, &mut data, &mut bytes) })?;
            if bytes == 0 {
                return Ok(());
            }
            let count = bytes / size_of::<f32>();
            if data.is_null() {
                // A part that the server has lost.
                self.heard.extend(std::iter::repeat_n(0., count));
            } else {
                // SAFETY: There are so many bytes. They may begin anywhere.
                let read = |i| unsafe { ptr::read_unaligned(data.cast::<f32>().add(i)) };
                self.heard.extend((0..count).map(read));
            }
            // SAFETY: It follows a peek that returned something.
            self.line
                .check(unsafe { pa_stream_drop(self.line.stream) })?;
        }
    }
}

/// Plays sound on this computer.
pub(crate) struct Speaker(Line);

impl Speaker {
    pub fn open() -> Result<Self> {
        let attr = BufferAttr {
            maxlength: DEFAULT,
            tlength: bytes(MOST),
            prebuf: bytes(SPARE),
            minreq: PIECE_BYTES,
            fragsize: DEFAULT,
        };
        // SAFETY: The library copies the numbers. No device means the one that the user has chosen.
        let line = Line::connect()?.stream(|stream| unsafe {
            pa_stream_connect_playback(stream, null(), &attr, EARLY_REQUESTS, null(), null_mut())
        })?;
        Ok(Self(line))
    }

    /// How many samples are still to be played.
    pub fn waiting(&mut self) -> Result<usize> {
        self.0.settle()?;
        // SAFETY: The stream is connected, so its buffer is known.
        let (all, room) = unsafe {
            let attr = pa_stream_get_buffer_attr(self.0.stream);
            (
                (*attr).tlength as usize,
                pa_stream_writable_size(self.0.stream),
            )
        };
        Ok(all.saturating_sub(room) / size_of::<f32>())
    }

    pub fn play(&mut self, piece: &[f32; PIECE]) -> Result<()> {
        // SAFETY: The library copies the samples, as it gets no function to free them.
        self.0.check(unsafe {
            pa_stream_write(
                self.0.stream,
                piece.as_ptr().cast(),
                size_of_val(piece),
                null(),
                0,
                0,
            )
        })?;
        self.0.settle()
    }
}
