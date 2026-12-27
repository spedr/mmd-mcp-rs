//! Finds, starts and enters the MMD process.

use std::ffi::OsStr;
use std::ffi::OsString;
use std::fmt::Write;
use std::fs::{self, File, OpenOptions};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread::sleep;
use std::time::{Duration, Instant};
use std::{io, mem, ptr};

use anyhow::{Context, Result, bail, ensure};
use sha2::{Digest, Sha256};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, INVALID_HANDLE_VALUE, WAIT_OBJECT_0};
use windows_sys::Win32::System::Diagnostics::Debug::WriteProcessMemory;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
use windows_sys::Win32::System::Memory::{
    MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAllocEx, VirtualFreeEx,
};
use windows_sys::Win32::System::Threading::{
    CreateRemoteThread, DETACHED_PROCESS, OpenProcess, PROCESS_CREATE_THREAD,
    PROCESS_QUERY_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_VM_OPERATION,
    PROCESS_VM_WRITE, QueryFullProcessImageNameW, WaitForInputIdle, WaitForSingleObject,
};
use windows_sys::core::w;

const EXE_NAME: &str = "MikuMikuDance.exe";
/// `MikuMikuDance` 9.32 x64. The bridge depends on this build's layout.
const EXE_SHA256: &str = "07516fd3bf1e6b1339836b6773a156f61bdd6f848eeb621fdda012375df313a1";
const PIPE_TIMEOUT: Duration = Duration::from_secs(10);
const TIMEOUT_MS: u32 = 30_000;

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: the handle is valid and owned by this value.
        unsafe { CloseHandle(self.0) };
    }
}

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain([0]).collect()
}

fn hash(path: &Path) -> Result<String> {
    let bytes = fs::read(path).with_context(|| format!("cannot read {}", path.display()))?;
    let mut text = String::new();
    for byte in Sha256::digest(bytes) {
        write!(text, "{byte:02x}")?;
    }
    Ok(text)
}

fn check_version(exe: &Path) -> Result<()> {
    ensure!(
        hash(exe)? == EXE_SHA256,
        "{} is not MikuMikuDance 9.32 x64, the only supported version",
        exe.display()
    );
    Ok(())
}

/// Process IDs of every running `MikuMikuDance.exe`.
pub(crate) fn running() -> Result<Vec<u32>> {
    // SAFETY: plain call; the result is checked below.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error()).context("cannot list processes");
    }
    let snapshot = Handle(snapshot);
    // SAFETY: the structure is plain data, and its size field is set as required.
    let mut entry: PROCESSENTRY32W = unsafe { mem::zeroed() };
    entry.dwSize = size_of::<PROCESSENTRY32W>() as u32;
    let mut pids = Vec::new();
    // SAFETY: `snapshot` and `entry` are valid for these calls.
    let mut more = unsafe { Process32FirstW(snapshot.0, &raw mut entry) };
    while more != 0 {
        let length = entry.szExeFile.iter().position(|&unit| unit == 0).unwrap_or(0);
        let name = OsString::from_wide(&entry.szExeFile[..length]);
        if name.eq_ignore_ascii_case(EXE_NAME) {
            pids.push(entry.th32ProcessID);
        }
        // SAFETY: as above.
        more = unsafe { Process32NextW(snapshot.0, &raw mut entry) };
    }
    Ok(pids)
}

pub(crate) fn start(exe: &Path) -> Result<u32> {
    check_version(exe)?;
    let folder = exe.parent().context("the MMD path has no folder")?;
    let child = Command::new(exe)
        .current_dir(folder)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(DETACHED_PROCESS)
        .spawn()
        .with_context(|| format!("cannot start {}", exe.display()))?;
    Ok(child.id())
}

fn image_path(pid: u32) -> Result<PathBuf> {
    // SAFETY: plain call; the result is checked below.
    let process = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if process.is_null() {
        return Err(io::Error::last_os_error()).context("cannot open the MMD process");
    }
    let process = Handle(process);
    let mut path = [0u16; 1024];
    let mut length = path.len() as u32;
    // SAFETY: `path` is writable for `length` units.
    let read =
        unsafe { QueryFullProcessImageNameW(process.0, 0, path.as_mut_ptr(), &raw mut length) };
    if read == 0 {
        return Err(io::Error::last_os_error()).context("cannot identify the MMD process");
    }
    Ok(OsString::from_wide(&path[..length as usize]).into())
}

/// Where the server keeps files for MMD. Exists once a bridge was staged.
fn folder() -> PathBuf {
    std::env::temp_dir().join("mmd-mcp-rs")
}

/// A path for a file that this server hands to MMD or gets from it, one at a time.
pub(crate) fn temporary(extension: &str) -> PathBuf {
    folder().join(format!("{}.{extension}", std::process::id()))
}

/// Copies the bridge to a path named after its contents. Builds and updates can
/// then replace the original while MMD still has a copy loaded.
fn stage_bridge() -> Result<PathBuf> {
    let source = std::env::current_exe()?.with_file_name("mmd_bridge.dll");
    let digest = hash(&source)?;
    let name = format!("mmd-mcp-rs-{}.dll", &digest[..16]);
    let folder = folder();
    fs::create_dir_all(&folder)?;
    let staged = folder.join(&name);
    // Anyone running as this user can write here, so the name proves nothing.
    if !staged.exists() || hash(&staged)? != digest {
        let partial = folder.join(format!("{name}.{}", std::process::id()));
        fs::copy(&source, &partial)?;
        fs::rename(&partial, &staged)?;
    }
    Ok(staged)
}

/// Opens the pipe of the bridge in MMD, loading the bridge if it is not there yet.
pub(crate) fn enter(pid: u32) -> Result<File> {
    check_version(&image_path(pid)?)?;
    let bridge = stage_bridge()?;
    let module = bridge.file_stem().context("the bridge has no name")?.to_string_lossy();
    let pipe = mmd_protocol::pipe_name(pid, &module);
    let open = || OpenOptions::new().read(true).write(true).open(&pipe);
    match open() {
        Ok(pipe) => return Ok(pipe),
        Err(error) if error.kind() == io::ErrorKind::NotFound => inject(pid, &bridge)?,
        // Another client is connecting at this moment.
        Err(_) => {}
    }
    let started = Instant::now();
    loop {
        match open() {
            Err(_) if started.elapsed() < PIPE_TIMEOUT => sleep(Duration::from_millis(5)),
            result => return result.context("the bridge inside MMD does not answer"),
        }
    }
}

fn inject(pid: u32, bridge: &Path) -> Result<()> {
    let access =
        PROCESS_CREATE_THREAD | PROCESS_QUERY_INFORMATION | PROCESS_VM_OPERATION | PROCESS_VM_WRITE;
    // SAFETY: plain call; the result is checked below.
    let process = unsafe { OpenProcess(access, 0, pid) };
    if process.is_null() {
        return Err(io::Error::last_os_error())
            .context("cannot open MMD; if it runs as administrator, this server must too");
    }
    let process = Handle(process);
    let path = wide(bridge.as_os_str());
    let size = path.len() * 2;
    // SAFETY: `kernel32` is mapped at the same address in every process, so its
    // `LoadLibraryW` is a valid thread entry in MMD, taking the path written into
    // memory allocated there. The memory is freed only after the thread ends.
    unsafe {
        WaitForInputIdle(process.0, TIMEOUT_MS);
        let load =
            GetProcAddress(GetModuleHandleW(w!("kernel32.dll")), c"LoadLibraryW".as_ptr().cast())
                .context("LoadLibraryW is missing")?;
        let remote =
            VirtualAllocEx(process.0, ptr::null(), size, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
        if remote.is_null() {
            return Err(io::Error::last_os_error()).context("cannot allocate memory in MMD");
        }
        let written =
            WriteProcessMemory(process.0, remote, path.as_ptr().cast(), size, ptr::null_mut());
        let entry = mem::transmute::<
            unsafe extern "system" fn() -> isize,
            unsafe extern "system" fn(*mut std::ffi::c_void) -> u32,
        >(load);
        let thread = if written == 0 {
            ptr::null_mut()
        } else {
            CreateRemoteThread(process.0, ptr::null(), 0, Some(entry), remote, 0, ptr::null_mut())
        };
        if thread.is_null() {
            let error = io::Error::last_os_error();
            VirtualFreeEx(process.0, remote, 0, MEM_RELEASE);
            return Err(error).context("cannot load the bridge into MMD");
        }
        let thread = Handle(thread);
        if WaitForSingleObject(thread.0, TIMEOUT_MS) != WAIT_OBJECT_0 {
            bail!("MMD did not load the bridge in time");
        }
        VirtualFreeEx(process.0, remote, 0, MEM_RELEASE);
    }
    Ok(())
}
