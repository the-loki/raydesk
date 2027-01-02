//! The X11 clipboard. Whoever copies something also serves it: here a thread of its own does, until
//! another application copies something, so the contents outlive the session that brought them.
use super::{linux::Formats, *};
use std::{collections::HashMap, os::fd::AsRawFd, thread, time::Duration};
use x11rb::{
    CURRENT_TIME, NONE,
    connection::Connection,
    protocol::{
        Event,
        xfixes::{self, ConnectionExt as _},
        xproto::{
            AtomEnum, ChangeWindowAttributesAux, ConnectionExt, CreateWindowAux, EventMask,
            PropMode, Property, SELECTION_NOTIFY_EVENT, SelectionNotifyEvent,
            SelectionRequestEvent, WindowClass,
        },
    },
    rust_connection::RustConnection,
    wrapper::ConnectionExt as _,
};

/// Every server takes messages of this size. Larger contents go in parts.
const PART: usize = 128 * 1024;
/// How long an application may take for its next answer.
const PATIENCE: Duration = Duration::from_secs(3);

x11rb::atom_manager! {
    Atoms: AtomCookies {
        CLIPBOARD,
        TARGETS,
        INCR,
        RAYDESK_CLIPBOARD,
    }
}

struct Window {
    conn: RustConnection,
    id: u32,
    atoms: Atoms,
}

pub(super) fn is_available() -> bool {
    x11rb::connect(None).is_ok()
}

/// The names of the formats that the clipboard has.
pub(super) fn formats() -> Result<Vec<String>> {
    let window = Window::open()?;
    let owner = window.conn.get_selection_owner(window.atoms.CLIPBOARD)?;
    if owner.reply()?.owner == NONE {
        return Ok(vec![]);
    }
    let atoms = window.convert(window.atoms.TARGETS, 64 * 1024)?;
    let (atoms, _) = atoms.as_chunks::<4>();
    let names = atoms
        .iter()
        .map(|atom| window.conn.get_atom_name(u32::from_ne_bytes(*atom)))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(names
        .into_iter()
        .filter_map(|name| String::from_utf8(name.reply().ok()?.name).ok())
        .collect())
}

pub(super) fn read(format: &str, limit: u64) -> Result<Vec<u8>> {
    let window = Window::open()?;
    let format = window.atom(format)?;
    window.convert(format, limit)
}

pub(super) fn watch() -> Result<watch::Receiver<()>> {
    let window = Window::open()?;
    let (conn, clipboard) = (&window.conn, window.atoms.CLIPBOARD);
    conn.xfixes_query_version(5, 0)?.reply()?;
    // The clipboard is empty after its owner has gone.
    let events = xfixes::SelectionEventMask::SET_SELECTION_OWNER
        | xfixes::SelectionEventMask::SELECTION_WINDOW_DESTROY
        | xfixes::SelectionEventMask::SELECTION_CLIENT_CLOSE;
    conn.xfixes_select_selection_input(window.id, clipboard, events)?
        .check()?;
    let (changes, watched) = watch::channel(());
    thread::Builder::new()
        .name("clipboard watch".into())
        .spawn(move || {
            while !changes.is_closed()
                && let Ok(event) = window.wait()
            {
                if let Some(Event::XfixesSelectionNotify(_)) = event {
                    changes.send_replace(());
                }
            }
        })?;
    Ok(watched)
}

/// Takes the clipboard over.
pub(super) fn offer(formats: Formats) -> Result<()> {
    let window = Window::open()?;
    let (conn, clipboard) = (&window.conn, window.atoms.CLIPBOARD);
    let formats = formats
        .into_iter()
        .map(|(name, data)| Ok((window.atom(name)?, data)))
        .collect::<Result<Vec<_>>>()?;
    conn.set_selection_owner(window.id, clipboard, CURRENT_TIME)?;
    ensure!(
        conn.get_selection_owner(clipboard)?.reply()?.owner == window.id,
        t!("error.clipboard.write")
    );
    thread::Builder::new()
        .name("clipboard".into())
        .spawn(move || window.serve(&formats))?;
    Ok(())
}

impl Window {
    fn open() -> Result<Self> {
        let (conn, screen) = x11rb::connect(None)?;
        let atoms = Atoms::new(&conn)?.reply()?;
        let id = conn.generate_id()?;
        conn.create_window(
            0,
            id,
            conn.setup().roots[screen].root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_ONLY,
            0,
            &CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE),
        )?;
        Ok(Self { conn, id, atoms })
    }

    fn atom(&self, name: &str) -> Result<u32> {
        let cookie = self.conn.intern_atom(false, name.as_bytes())?;
        Ok(cookie.reply()?.atom)
    }

    /// Asks the owner of the clipboard for its contents in one format.
    fn convert(&self, format: u32, limit: u64) -> Result<Vec<u8>> {
        let place = self.atoms.RAYDESK_CLIPBOARD;
        self.conn
            .convert_selection(self.id, self.atoms.CLIPBOARD, format, place, CURRENT_TIME)?;
        self.conn.flush()?;
        let take = || -> Result<_> {
            let length = u32::try_from(limit / 4 + 1)?;
            let part = self
                .conn
                .get_property(true, self.id, place, AtomEnum::ANY, 0, length)?
                .reply()?;
            ensure!(part.bytes_after == 0, t!("error.transfer.too_large"));
            Ok(part)
        };
        let mut data = Vec::new();
        let mut in_parts = false;
        loop {
            match self.next_event()? {
                Event::SelectionNotify(answer) => {
                    ensure!(answer.property != NONE, t!("error.clipboard.nothing"));
                    let whole = take()?;
                    if whole.type_ != self.atoms.INCR {
                        return Ok(whole.value);
                    }
                    in_parts = true;
                }
                Event::PropertyNotify(change)
                    if in_parts && change.atom == place && change.state == Property::NEW_VALUE =>
                {
                    let part = take()?.value;
                    if part.is_empty() {
                        return Ok(data);
                    }
                    data.extend(part);
                    ensure!(data.len() as u64 <= limit, t!("error.transfer.too_large"));
                }
                _ => {}
            }
        }
    }

    fn next_event(&self) -> Result<Event> {
        self.wait()?.context(t!("error.clipboard.read"))
    }

    /// The next event, or nothing if there is none for a while.
    fn wait(&self) -> Result<Option<Event>> {
        loop {
            if let Some(event) = self.conn.poll_for_event()? {
                return Ok(Some(event));
            }
            let mut socket = libc::pollfd {
                fd: self.conn.stream().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // The connection keeps this descriptor open throughout the bounded wait.
            let ready = unsafe { libc::poll(&mut socket, 1, PATIENCE.as_millis() as i32) };
            if ready == 0 {
                return Ok(None);
            }
        }
    }

    fn serve(&self, formats: &[(u32, Vec<u8>)]) -> Result<()> {
        // What is left of the contents that other windows are reading in parts.
        let mut reading: HashMap<(u32, u32), (u32, &[u8])> = HashMap::new();
        let mut owner = true;
        while owner || !reading.is_empty() {
            match self.conn.wait_for_event()? {
                Event::SelectionClear(_) => owner = false,
                Event::SelectionRequest(request) => {
                    if let Some(data) = self.answer(&request, formats)? {
                        reading.insert((request.requestor, request.property), data);
                    }
                }
                Event::PropertyNotify(change) if change.state == Property::DELETE => {
                    let reader = (change.window, change.atom);
                    if let Some((format, data)) = reading.get_mut(&reader) {
                        let (part, rest) = data.split_at(data.len().min(PART));
                        self.put(reader, *format, part)?;
                        *data = rest;
                        // An empty part ends the contents.
                        if part.is_empty() {
                            reading.remove(&reader);
                        }
                    }
                }
                Event::DestroyNotify(gone) => {
                    reading.retain(|(window, _), _| *window != gone.window);
                }
                Event::Error(error) => {
                    reading.retain(|(window, _), _| *window != error.bad_value);
                }
                _ => {}
            }
            self.conn.flush()?;
        }
        // The server may drop what it has not handled yet when the connection closes, and with it
        // the last answer.
        self.conn.sync()?;
        Ok(())
    }

    /// Hands the contents over, or returns them if they have to go in parts.
    fn answer<'a>(
        &self,
        request: &SelectionRequestEvent,
        formats: &'a [(u32, Vec<u8>)],
    ) -> Result<Option<(u32, &'a [u8])>> {
        let (window, mut place, format) = (request.requestor, request.property, request.target);
        let mut in_parts = None;
        if format == self.atoms.TARGETS {
            let names: Vec<_> = formats
                .iter()
                .map(|(name, _)| *name)
                .chain([format])
                .collect();
            self.conn.change_property32(
                PropMode::REPLACE,
                window,
                place,
                AtomEnum::ATOM,
                &names,
            )?;
        } else if let Some((_, data)) = formats.iter().find(|(name, _)| *name == format) {
            if data.len() <= PART {
                self.put((window, place), format, data)?;
            } else {
                let events = EventMask::PROPERTY_CHANGE | EventMask::STRUCTURE_NOTIFY;
                self.conn.change_window_attributes(
                    window,
                    &ChangeWindowAttributesAux::new().event_mask(events),
                )?;
                let size = [data.len() as u32];
                self.conn.change_property32(
                    PropMode::REPLACE,
                    window,
                    place,
                    self.atoms.INCR,
                    &size,
                )?;
                in_parts = Some((format, &data[..]));
            }
        } else {
            place = NONE;
        }
        self.conn.send_event(
            false,
            window,
            EventMask::NO_EVENT,
            SelectionNotifyEvent {
                response_type: SELECTION_NOTIFY_EVENT,
                sequence: 0,
                time: request.time,
                requestor: window,
                selection: request.selection,
                target: format,
                property: place,
            },
        )?;
        Ok(in_parts)
    }

    fn put(&self, (window, place): (u32, u32), format: u32, data: &[u8]) -> Result<()> {
        self.conn
            .change_property8(PropMode::REPLACE, window, place, format, data)?;
        Ok(())
    }
}
