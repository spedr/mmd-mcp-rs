//! The in-process half of `mmd-mcp-rs`: a DLL loaded into `MikuMikuDance` 9.32 x64.
//!
//! A pipe thread queues requests, and the UI thread serves them between frames.
//! Edits go through MMD's own command handlers, with dialogs answered in
//! process, so validation, undo and the visible UI stay MMD's.

mod hooks;
mod layout;
mod pipe;
mod queue;
mod read;
mod ui;

use std::ffi::c_void;

use windows_sys::Win32::Foundation::{HMODULE, TRUE};
use windows_sys::Win32::System::SystemServices::DLL_PROCESS_ATTACH;
use windows_sys::core::BOOL;

#[unsafe(no_mangle)]
extern "system" fn DllMain(module: HMODULE, reason: u32, _reserved: *mut c_void) -> BOOL {
    if reason == DLL_PROCESS_ATTACH {
        let module = module as usize;
        std::thread::spawn(move || {
            hooks::install();
            pipe::serve(module);
        });
    }
    TRUE
}
