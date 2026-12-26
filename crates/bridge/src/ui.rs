//! Runs UI steps on MMD's UI thread and answers the dialogs they open.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ffi::{CStr, c_char};
use std::ptr;

use mmd_protocol::{DialogAnswer, Outcome, Run, STARTING, Step};
use windows_sys::Win32::Foundation::{FALSE, HWND, LPARAM, TRUE, WPARAM};
use windows_sys::Win32::System::Threading::GetCurrentProcessId;
use windows_sys::Win32::UI::Controls::{BST_CHECKED, IsDlgButtonChecked};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{IsWindowEnabled, VK_RETURN};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    BM_SETCHECK, BS_AUTOCHECKBOX, BS_TYPEMASK, CB_GETCOUNT, CB_GETCURSEL, CB_GETLBTEXT,
    CB_GETLBTEXTLEN, CB_SETCURSEL, CBN_SELCHANGE, DestroyWindow, EnumWindows, GW_OWNER, GWL_STYLE,
    GWLP_WNDPROC, GetClassNameA, GetDlgItem, GetMenu, GetMenuState, GetWindow, GetWindowLongPtrA,
    GetWindowTextA, GetWindowThreadProcessId, IDCANCEL, IDOK, IDYES, InternalGetWindowText,
    IsWindowVisible, LB_SETCURSEL, MB_TYPEMASK, MB_YESNO, MB_YESNOCANCEL, MF_BYCOMMAND, MF_CHECKED,
    MF_GRAYED, SendMessageA, WM_COMMAND, WM_KEYDOWN, WM_SETTEXT,
};
use windows_sys::core::BOOL;

use crate::hooks;
use crate::layout::{self, Address, decode, model, state};
use crate::read;

const MODEL_COMBO: u16 = 436;
const ACCESSORY_COMBO: u16 = 471;
/// Bytes of code in the pinned executable.
const IMAGE: usize = 0x1b0000;

struct Session {
    files: VecDeque<String>,
    dialogs: Vec<DialogAnswer>,
    color: Option<[u8; 3]>,
    messages: Vec<String>,
    error: Option<String>,
}

thread_local! {
    static SESSION: RefCell<Option<Session>> = const { RefCell::new(None) };
    static MODAL: Cell<HWND> = const { Cell::new(ptr::null_mut()) };
    static MODAL_RESULT: Cell<Option<isize>> = const { Cell::new(None) };
    static MODELESS: Cell<HWND> = const { Cell::new(ptr::null_mut()) };
    /// Whether MMD is handling input of the person using it.
    static HANDLING_INPUT: Cell<bool> = const { Cell::new(false) };
}

/// Whether what MMD does right now is the work of a run.
pub(crate) fn running() -> bool {
    !HANDLING_INPUT.get() && SESSION.with_borrow(Option::is_some)
}

pub(crate) fn set_handling_input(handling: bool) {
    HANDLING_INPUT.set(handling);
}

fn session<T>(change: impl FnOnce(&mut Session) -> T) -> Option<T> {
    SESSION.with_borrow_mut(|session| session.as_mut().map(change))
}

pub(crate) fn fail(message: String) {
    session(|session| session.error.get_or_insert(message).len());
}

pub(crate) fn next_file() -> Option<String> {
    let file = session(|session| session.files.pop_front()).flatten();
    if file.is_none() {
        fail("MMD asked for a file that the request did not name".into());
    }
    file
}

pub(crate) fn color() -> Option<[u8; 3]> {
    session(|session| session.color).flatten()
}

pub(crate) fn accept_message(text: &str, style: u32) -> i32 {
    session(|session| session.messages.push(text.trim().to_owned()));
    match style & MB_TYPEMASK {
        MB_YESNO | MB_YESNOCANCEL => IDYES,
        _ => IDOK,
    }
}

pub(crate) fn is_hidden_dialog(window: HWND) -> bool {
    !window.is_null() && (window == MODAL.get() || window == MODELESS.get())
}

pub(crate) fn set_modeless(dialog: HWND) {
    MODELESS.set(dialog);
}

pub(crate) fn end_dialog(dialog: HWND, result: isize) -> bool {
    let ours = !dialog.is_null() && dialog == MODAL.get();
    if ours {
        MODAL_RESULT.set(Some(result));
    }
    ours
}

/// Stands in for the modal loop of `DialogBoxParamA`.
pub(crate) fn answer_dialog(template: u16, dialog: HWND) -> isize {
    let title = window_text(dialog);
    if dialog.is_null() {
        fail(format!("MMD could not create dialog {template}"));
        return -1;
    }
    MODAL.set(dialog);
    let answer = session(|session| {
        session.dialogs.iter().find(|answer| answer.templates.contains(&template)).cloned()
    });
    match answer.flatten() {
        Some(answer) => {
            for step in answer.steps {
                if let Err(error) = perform(dialog, &step) {
                    fail(format!("{title}: {error}"));
                    break;
                }
            }
            if MODAL_RESULT.get().is_none() {
                fail(format!("MMD did not accept the values for \"{title}\""));
            }
        }
        None => fail(format!("MMD opened an unexpected dialog, \"{title}\"")),
    }
    if MODAL_RESULT.get().is_none() {
        send(dialog, WM_COMMAND, IDCANCEL as usize, 0);
    }
    MODAL.set(ptr::null_mut());
    // SAFETY: `dialog` was created by this thread for this call.
    unsafe { DestroyWindow(dialog) };
    MODAL_RESULT.take().unwrap_or(IDCANCEL as isize)
}

/// Executes a [`Run`], pausing whenever a step waits for rendered frames.
pub(crate) struct Runner {
    steps: VecDeque<Step>,
    cleanup: Vec<Step>,
    error: Option<String>,
    frames: u32,
    frame_time: u64,
    selected_keys: usize,
}

impl Runner {
    pub(crate) fn new(run: Run) -> Result<Self, String> {
        if main()?.flag(state::RECORDING) {
            return Err("MMD is recording a video".into());
        }
        SESSION.set(Some(Session {
            files: run.files.into(),
            dialogs: run.dialogs,
            color: run.color,
            messages: Vec::new(),
            error: None,
        }));
        Ok(Self {
            steps: run.steps.into(),
            cleanup: run.cleanup,
            error: None,
            frames: 0,
            frame_time: 0,
            selected_keys: 0,
        })
    }

    /// Runs steps until done, or returns `None` to be called again next frame.
    pub(crate) fn advance(&mut self) -> Result<Option<()>, String> {
        loop {
            match self.work() {
                Ok(None) => return Ok(None),
                Ok(Some(())) => {}
                Err(error) => {
                    self.error.get_or_insert(error);
                    self.frames = 0;
                }
            }
            if self.cleanup.is_empty() {
                return self.error.take().map_or(Ok(Some(())), Err);
            }
            self.steps = std::mem::take(&mut self.cleanup).into();
        }
    }

    fn work(&mut self) -> Result<Option<()>, String> {
        let main = main()?;
        loop {
            if self.frames > 0 {
                let time = main.get(state::FRAME_TIME);
                if time != self.frame_time {
                    self.frame_time = time;
                    self.frames -= 1;
                }
                if self.frames > 0 {
                    return Ok(None);
                }
            }
            if let Some(error) = session(|session| session.error.take()).flatten() {
                return Err(error);
            }
            let Some(step) = self.steps.pop_front() else {
                return Ok(Some(()));
            };
            match step {
                Step::Frames(count) => {
                    // The frame in progress may predate the previous steps.
                    self.frames = count + 1;
                    self.frame_time = main.get(state::FRAME_TIME);
                }
                Step::SelectKeys(query) => {
                    self.selected_keys = read::select_keys(main, &query)?;
                    if self.selected_keys == 0 {
                        return Err("no keys match the selection".into());
                    }
                }
                step => perform(layout::window(main), &step)?,
            }
        }
    }

    pub(crate) fn finish(self, error: Option<String>) -> Result<Outcome, String> {
        let messages = SESSION.take().map_or_default(|session| session.messages);
        match error {
            None => Ok(Outcome { messages, selected_keys: self.selected_keys }),
            Some(error) if messages.is_empty() => Err(error),
            Some(error) => Err(format!("{error} (MMD said: {})", messages.join(" / "))),
        }
    }
}

fn perform(window: HWND, step: &Step) -> Result<(), String> {
    match step {
        Step::Command(id) => command(window, *id),
        Step::Type(id, text) => {
            type_text(control(window, *id)?, text);
            Ok(())
        }
        Step::Check(id, on) => {
            let button = control(window, *id)?;
            if checked(window, *id) == *on {
                return Ok(());
            }
            // SAFETY: `button` is a live control of this thread.
            let style = unsafe { GetWindowLongPtrA(button, GWL_STYLE) } as i32;
            if style & BS_TYPEMASK == BS_AUTOCHECKBOX {
                send(button, BM_SETCHECK, usize::from(*on), 0);
            }
            send(window, WM_COMMAND, usize::from(*id), button as isize);
            Ok(())
        }
        Step::Choose(id, index) => choose(window, *id, *index),
        Step::ChooseBone(id, slot, name) => {
            let model = read::model(main()?, *slot)?;
            choose(window, *id, read::listed_bone(model, name)?)
        }
        Step::ChooseText(id, text) => choose(window, *id, find_entry(window, *id, text)?),
        Step::Menu(id, on) => {
            if (menu_state(window, *id)? & MF_CHECKED != 0) == *on {
                return Ok(());
            }
            command(window, *id)
        }
        Step::SelectModel(None) => select(window, MODEL_COMBO, 0),
        Step::SelectModel(Some(slot)) => select(window, MODEL_COMBO, draw_order(*slot)?),
        Step::ChooseModel(id, slot) => choose(window, *id, draw_order(*slot)?),
        Step::SelectAccessory(slot) => {
            let order = read::accessory(main()?, *slot)?.get::<u8>(read::ACCESSORY_ORDER);
            select(window, ACCESSORY_COMBO, u32::from(order))
        }
        Step::FollowBone(frame, slot, bone) => read::follow_bone(main()?, *frame, *slot, bone),
        Step::Window(id, steps) => {
            command(window, *id)?;
            let dialog = MODELESS.get();
            if dialog.is_null() {
                return Err("MMD did not open the window; it may already be open".into());
            }
            let result = steps.iter().try_for_each(|step| perform(dialog, step));
            send(dialog, WM_COMMAND, IDCANCEL as usize, 0);
            MODELESS.set(ptr::null_mut());
            result
        }
        Step::MarkModified => {
            main()?.set(state::MODIFIED, 1u8);
            Ok(())
        }
        Step::Frames(_) | Step::SelectKeys(_) => Err("not allowed inside a dialog".into()),
    }
}

fn main() -> Result<Address, String> {
    layout::main().ok_or_else(|| STARTING.into())
}

/// The position of a model in the lists that start with an entry for none.
fn draw_order(slot: u8) -> Result<u32, String> {
    Ok(read::model(main()?, slot)?.get::<u8>(model::DRAW_ORDER).into())
}

fn command(window: HWND, id: u16) -> Result<(), String> {
    // SAFETY: `window` belongs to this thread.
    let button = unsafe { GetDlgItem(window, i32::from(id)) };
    if button.is_null() {
        // Dialogs handle IDOK and IDCANCEL even without such a button.
        if !is_hidden_dialog(window) && menu_state(window, id)? & MF_GRAYED != 0 {
            return Err(disabled("menu command", id));
        }
    } else {
        enabled(button, id)?;
    }
    send(window, WM_COMMAND, usize::from(id), button as isize);
    Ok(())
}

fn menu_state(window: HWND, id: u16) -> Result<u32, String> {
    // SAFETY: `window` belongs to this thread; a missing item yields -1.
    let state = unsafe { GetMenuState(GetMenu(window), u32::from(id), MF_BYCOMMAND) };
    if state == u32::MAX { Err(format!("MMD has no command {id}")) } else { Ok(state) }
}

fn control(window: HWND, id: u16) -> Result<HWND, String> {
    // SAFETY: `window` belongs to this thread.
    let control = unsafe { GetDlgItem(window, i32::from(id)) };
    if control.is_null() {
        return Err(format!("control {id} does not exist"));
    }
    enabled(control, id)?;
    Ok(control)
}

fn enabled(control: HWND, id: u16) -> Result<(), String> {
    // SAFETY: `control` is a live window.
    if unsafe { IsWindowEnabled(control) } == 0 {
        return Err(disabled("control", id));
    }
    Ok(())
}

fn disabled(what: &str, id: u16) -> String {
    if layout::main().is_some_and(|main| main.flag(state::PLAYING)) {
        return "MMD is playing; stop it with set_timeline first".into();
    }
    format!("MMD has {what} {id} disabled in this state")
}

fn type_text(edit: HWND, text: &str) {
    let mut bytes = text.as_bytes().to_vec();
    bytes.push(0);
    send(edit, WM_SETTEXT, 0, bytes.as_ptr() as isize);
    // MMD subclasses the edits whose values it commits on Enter.
    // SAFETY: `edit` is a live control of this thread.
    let procedure = unsafe { GetWindowLongPtrA(edit, GWLP_WNDPROC) } as usize;
    let base = hooks::base();
    if (base..base + IMAGE).contains(&procedure) {
        send(edit, WM_KEYDOWN, usize::from(VK_RETURN), 0);
    }
}

fn choose(window: HWND, id: u16, index: u32) -> Result<(), String> {
    let list = control(window, id)?;
    let mut class = [0u8; 16];
    // SAFETY: `class` is writable for the length passed.
    unsafe { GetClassNameA(list, class.as_mut_ptr(), class.len() as i32) };
    let set = if class.starts_with(b"ComboBox") { CB_SETCURSEL } else { LB_SETCURSEL };
    if send(list, set, index as usize, 0) < 0 {
        return Err(format!("list {id} has no entry {index}"));
    }
    let notification = usize::from(id) | (CBN_SELCHANGE as usize) << 16;
    send(window, WM_COMMAND, notification, list as isize);
    Ok(())
}

fn find_entry(window: HWND, id: u16, text: &str) -> Result<u32, String> {
    let list = control(window, id)?;
    let entries: Vec<String> = (0..send(list, CB_GETCOUNT, 0, 0) as usize)
        .map(|index| {
            // `CB_GETLBTEXTLEN` may overestimate but never underestimates.
            let length = send(list, CB_GETLBTEXTLEN, index, 0).max(0) as usize;
            let mut entry = vec![0u8; length + 1];
            send(list, CB_GETLBTEXT, index, entry.as_mut_ptr() as isize);
            decode(&entry)
        })
        .collect();
    let mut partial = (0..).zip(&entries).filter(|(_, entry)| entry.contains(text));
    let found = match (entries.iter().position(|entry| entry == text), partial.next()) {
        (Some(index), _) => Some(index as u32),
        (None, Some((index, _))) if partial.next().is_none() => Some(index),
        _ => None,
    };
    found.ok_or_else(|| format!("\"{text}\" is not one of: {}", entries.join(", ")))
}

fn select(window: HWND, id: u16, index: u32) -> Result<(), String> {
    if send(control(window, id)?, CB_GETCURSEL, 0, 0) == index as isize {
        return Ok(());
    }
    choose(window, id, index)
}

pub(crate) fn checked(window: HWND, id: u16) -> bool {
    // SAFETY: `window` belongs to this thread.
    unsafe { IsDlgButtonChecked(window, i32::from(id)) == BST_CHECKED }
}

fn send(window: HWND, message: u32, wparam: WPARAM, lparam: LPARAM) -> isize {
    // SAFETY: pointers passed in `lparam` outlive this synchronous call.
    unsafe { SendMessageA(window, message, wparam, lparam) }
}

pub(crate) fn window_text(window: HWND) -> String {
    let mut text = [0u8; 256];
    // SAFETY: `text` is writable for the length passed.
    unsafe { GetWindowTextA(window, text.as_mut_ptr(), text.len() as i32) };
    decode(&text)
}

/// The title of the dialog that keeps MMD's main loop from running. Must not send
/// messages, since the UI thread may be busy.
pub(crate) fn open_dialog() -> Option<String> {
    unsafe extern "system" fn visit(window: HWND, found: LPARAM) -> BOOL {
        let mut process = 0;
        let mut class = [0u8; 8];
        // SAFETY: the buffers are writable for the lengths passed.
        let ours = unsafe {
            GetWindowThreadProcessId(window, &raw mut process);
            GetClassNameA(window, class.as_mut_ptr(), class.len() as i32);
            process == GetCurrentProcessId() && IsWindowVisible(window) != 0
        };
        if !ours || !class.starts_with(b"#32770") {
            return TRUE;
        }
        // Tool windows such as the ground shadow one leave their owner enabled.
        // SAFETY: plain queries that accept any window.
        let modal = unsafe {
            let owner = GetWindow(window, GW_OWNER);
            owner.is_null() || IsWindowEnabled(owner) == 0
        };
        if !modal {
            return TRUE;
        }
        let mut title = [0u16; 256];
        // SAFETY: `title` is writable for the length passed, and `found` is the
        // option `open_dialog` passes to `EnumWindows`.
        unsafe {
            InternalGetWindowText(window, title.as_mut_ptr(), title.len() as i32);
            *(found as *mut Option<String>) = Some(wide_text(title.as_ptr()));
        }
        FALSE
    }
    let mut title = None::<String>;
    // SAFETY: `visit` only uses `title` during this call. Windows are listed from
    // the top, and a modal dialog is above what it blocks.
    unsafe { EnumWindows(Some(visit), &raw mut title as LPARAM) };
    title
}

pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

pub(crate) fn is_text(text: *const c_char, expected: &CStr) -> bool {
    // Window classes may be atoms, which are below 64 KiB.
    // SAFETY: larger values are NUL-terminated strings.
    text as usize > 0xffff && unsafe { CStr::from_ptr(text) } == expected
}

pub(crate) fn ansi_text(text: *const c_char) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: MMD passes NUL-terminated strings.
    decode(unsafe { CStr::from_ptr(text) }.to_bytes())
}

pub(crate) fn wide_text(text: *const u16) -> String {
    let mut units = Vec::new();
    if !text.is_null() {
        // SAFETY: MMD passes NUL-terminated strings.
        unsafe {
            while *text.add(units.len()) != 0 {
                units.push(*text.add(units.len()));
            }
        }
    }
    String::from_utf16_lossy(&units)
}
