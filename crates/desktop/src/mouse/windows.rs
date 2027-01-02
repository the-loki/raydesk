//! Confines the pointer to the middle of the window, which still gets its clicks.

use super::Moved;
use anyhow::{Context, Result, ensure};
use std::{mem::size_of, ptr::null_mut, sync::mpsc, thread::JoinHandle};
use windows_sys::{
    Win32::{
        Foundation::{HWND, POINT, RECT},
        System::Threading::GetCurrentThreadId,
        UI::{
            Input::{
                GetRawInputData, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RID_INPUT,
                RIDEV_INPUTSINK, RIDEV_REMOVE, RIM_TYPEMOUSE, RegisterRawInputDevices,
            },
            WindowsAndMessaging::{
                ClipCursor, CreateWindowExW, DestroyWindow, GetCursorPos, GetMessageW,
                GetSystemMetrics, GetWindowRect, HWND_MESSAGE, MSG, PostThreadMessageW,
                SM_CXSCREEN, SM_CYSCREEN, SetCursorPos, WM_INPUT, WM_QUIT,
            },
        },
    },
    w,
};

/// The flag of a device that tells places, such as a tablet or a virtual computer.
const MOVE_ABSOLUTE: u16 = 1;

pub(crate) struct Hold {
    number: u32,
    thread: Option<JoinHandle<()>>,
    /// Where the pointer was before, and is again afterwards.
    before: POINT,
}

pub(crate) fn capture(window: HWND, moved: Moved) -> Result<Hold> {
    let mut area = RECT::default();
    ensure!(
        unsafe { GetWindowRect(window, &mut area) } != 0,
        "the window has no place"
    );
    let mut before = POINT::default();
    ensure!(
        unsafe { GetCursorPos(&mut before) } != 0,
        "the pointer has no place"
    );
    let (started, ready) = mpsc::channel();
    let thread = std::thread::Builder::new()
        .name("mouse".into())
        .spawn(move || read(&moved, &started))?;
    let hold = Hold {
        number: ready.recv().context("the mouse cannot be read")?,
        thread: Some(thread),
        before,
    };
    let (x, y) = ((area.left + area.right) / 2, (area.top + area.bottom) / 2);
    let middle = RECT {
        left: x,
        top: y,
        right: x + 1,
        bottom: y + 1,
    };
    ensure!(
        unsafe { ClipCursor(&middle) } != 0,
        "the pointer cannot be held"
    );
    Ok(hold)
}

/// Movements go to a window that nobody sees, whichever window is in front.
fn read(moved: &Moved, started: &mpsc::Sender<u32>) {
    let none = null_mut();
    let sink = unsafe {
        CreateWindowExW(
            0,
            w!("Message"),
            w!(""),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            none,
            none,
            std::ptr::null(),
        )
    };
    if sink.is_null() {
        return;
    }
    let register = |flags, target| {
        let mouse = RAWINPUTDEVICE {
            usUsagePage: 1,
            usUsage: 2,
            dwFlags: flags,
            hwndTarget: target,
        };
        unsafe { RegisterRawInputDevices(&mouse, 1, size_of::<RAWINPUTDEVICE>() as u32) != 0 }
    };
    if register(RIDEV_INPUTSINK, sink) {
        let _ = started.send(unsafe { GetCurrentThreadId() });
        let mut message = MSG::default();
        let mut place = None;
        while unsafe { GetMessageW(&mut message, null_mut(), 0, 0) } > 0 {
            if message.message == WM_INPUT
                && let Some(by) = movement(message.lParam as HRAWINPUT, &mut place)
                && !moved.tell(by)
            {
                break;
            }
        }
        register(RIDEV_REMOVE, null_mut());
    }
    unsafe { DestroyWindow(sink) };
}

fn movement(input: HRAWINPUT, place: &mut Option<(i32, i32)>) -> Option<(f64, f64)> {
    let mut data = RAWINPUT::default();
    let mut size = size_of::<RAWINPUT>() as u32;
    let header = size_of::<RAWINPUTHEADER>() as u32;
    let read =
        unsafe { GetRawInputData(input, RID_INPUT, (&raw mut data).cast(), &mut size, header) };
    if read == u32::MAX || data.header.dwType != RIM_TYPEMOUSE {
        return None;
    }
    let mouse = unsafe { data.data.mouse };
    let now = (mouse.lLastX, mouse.lLastY);
    let by = if mouse.usFlags & MOVE_ABSOLUTE == 0 {
        (now.0.into(), now.1.into())
    } else {
        let before = place.replace(now)?;
        // Places are parts of the whole screen.
        let pixels =
            |by: i32, side| f64::from(by) * f64::from(unsafe { GetSystemMetrics(side) }) / 65536.0;
        (
            pixels(now.0 - before.0, SM_CXSCREEN),
            pixels(now.1 - before.1, SM_CYSCREEN),
        )
    };
    (by != (0.0, 0.0)).then_some(by)
}

impl Drop for Hold {
    fn drop(&mut self) {
        unsafe {
            ClipCursor(std::ptr::null());
            SetCursorPos(self.before.x, self.before.y);
            PostThreadMessageW(self.number, WM_QUIT, 0, 0);
        }
        // The program can read the mouse once at a time, so the thread has to give that up
        // before the next one asks for it.
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
