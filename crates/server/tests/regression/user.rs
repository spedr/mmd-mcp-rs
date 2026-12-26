//! Stands in for the person in front of MMD.

use std::ptr;
use std::thread::sleep;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::CloseHandle;
use windows_sys::Win32::System::Threading::{
    OpenThread, ResumeThread, SuspendThread, THREAD_SUSPEND_RESUME,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    FindWindowExW, GetWindowThreadProcessId, IDCANCEL, IsWindowVisible, PostMessageW, SendMessageW,
    WM_CLOSE, WM_COMMAND,
};
use windows_sys::core::{PCWSTR, w};

pub(crate) const OUTPUT_SIZE: u16 = 212;
pub(crate) const GROUND_SHADOW: u16 = 248;
pub(crate) const SELECT_ALL_BONES: u16 = 494;
pub(crate) const COPY_POSE: u16 = 496;
pub(crate) const PASTE_POSE: u16 = 497;

/// Window handles are numbers here, so that a test can act from another thread.
#[derive(Clone, Copy)]
pub(crate) struct User {
    mmd: u32,
    window: usize,
}

fn find(class: PCWSTR, mmd: u32) -> Option<usize> {
    let mut window = ptr::null_mut();
    loop {
        let mut process = 0;
        // SAFETY: plain window queries with valid arguments.
        let visible = unsafe {
            window = FindWindowExW(ptr::null_mut(), window, class, ptr::null());
            GetWindowThreadProcessId(window, &raw mut process);
            IsWindowVisible(window) != 0
        };
        if window.is_null() {
            return None;
        }
        if process == mmd && visible {
            return Some(window as usize);
        }
    }
}

impl User {
    pub(crate) fn of(mmd: u32) -> Self {
        Self { mmd, window: find(w!("Polygon Movie Maker"), mmd).expect("MMD has a window") }
    }

    /// Presses a button of the main window.
    pub(crate) fn press(self, button: u16) {
        // SAFETY: a command for a live window.
        unsafe { SendMessageW(self.window as *mut _, WM_COMMAND, button.into(), 0) };
    }

    /// Chooses a menu item that opens a dialog, and waits for it.
    pub(crate) fn choose(self, item: u16) {
        // SAFETY: a command for a live window.
        unsafe { PostMessageW(self.window as *mut _, WM_COMMAND, item.into(), 0) };
        assert!(self.dialog().is_some(), "MMD did not open a dialog");
    }

    pub(crate) fn close_window(self) {
        // SAFETY: a request for a live window.
        unsafe { PostMessageW(self.window as *mut _, WM_CLOSE, 0, 0) };
    }

    fn dialog(self) -> Option<usize> {
        let started = Instant::now();
        while started.elapsed() < Duration::from_secs(5) {
            if let Some(dialog) = find(w!("#32770"), self.mmd) {
                return Some(dialog);
            }
            sleep(Duration::from_millis(20));
        }
        None
    }

    /// Cancels the open dialog, or returns false if none appears.
    pub(crate) fn cancel_dialog(self) -> bool {
        let Some(dialog) = self.dialog() else { return false };
        // SAFETY: a command for a live window.
        unsafe { PostMessageW(dialog as *mut _, WM_COMMAND, IDCANCEL as usize, 0) };
        true
    }

    /// Keeps MMD's UI thread busy.
    pub(crate) fn freeze(self, time: Duration) {
        // SAFETY: the thread is resumed before its handle is closed.
        unsafe {
            let thread = GetWindowThreadProcessId(self.window as *mut _, ptr::null_mut());
            let thread = OpenThread(THREAD_SUSPEND_RESUME, 0, thread);
            assert!(!thread.is_null(), "cannot open MMD's UI thread");
            SuspendThread(thread);
            sleep(time);
            ResumeThread(thread);
            CloseHandle(thread);
        }
    }
}
