//! The named pipe server. Each connection carries one JSON value per line.

use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::os::windows::io::FromRawHandle;
use std::path::PathBuf;
use std::ptr;

use mmd_protocol::Response;
use windows_sys::Win32::Foundation::{ERROR_PIPE_CONNECTED, GetLastError, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::PIPE_ACCESS_DUPLEX;
use windows_sys::Win32::System::LibraryLoader::GetModuleFileNameW;
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
    PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};

use crate::{queue, ui};

const BUFFER: u32 = 1 << 20;

pub(crate) fn serve(module: usize) {
    let name = mmd_protocol::pipe_name(std::process::id(), &module_stem(module));
    let name = ui::wide(&name);
    loop {
        // SAFETY: `name` is NUL-terminated; null security attributes give the
        // default descriptor, which lets only this user write.
        let pipe = unsafe {
            CreateNamedPipeW(
                name.as_ptr(),
                PIPE_ACCESS_DUPLEX,
                PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
                PIPE_UNLIMITED_INSTANCES,
                BUFFER,
                BUFFER,
                0,
                ptr::null(),
            )
        };
        if pipe == INVALID_HANDLE_VALUE {
            return;
        }
        // SAFETY: `pipe` is the valid handle created above, owned by `File` from here.
        let (connected, file) = unsafe {
            let connected = ConnectNamedPipe(pipe, ptr::null_mut()) != 0
                || GetLastError() == ERROR_PIPE_CONNECTED;
            (connected, File::from_raw_handle(pipe))
        };
        if connected {
            std::thread::spawn(move || {
                // An error means the client went away, which ends the session.
                let _ = session(&file);
            });
        }
    }
}

fn session(pipe: &File) -> std::io::Result<()> {
    let mut lines = BufReader::new(pipe);
    let mut line = String::new();
    while lines.read_line(&mut line)? > 0 {
        let result: Result<Response, String> = match serde_json::from_str(&line) {
            Ok(request) => queue::call(request),
            Err(error) => Err(format!("invalid request: {error}")),
        };
        let mut reply = serde_json::to_vec(&result)?;
        reply.push(b'\n');
        let mut writer = pipe;
        writer.write_all(&reply)?;
        line.clear();
    }
    Ok(())
}

fn module_stem(module: usize) -> String {
    let mut path = [0u16; 1024];
    // SAFETY: `path` is writable for the length passed.
    let length = unsafe {
        GetModuleFileNameW(module as *mut _, path.as_mut_ptr(), path.len() as u32) as usize
    };
    PathBuf::from(String::from_utf16_lossy(&path[..length]))
        .file_stem()
        .map_or_default(|stem| stem.to_string_lossy().into_owned())
}
