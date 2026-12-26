//! Import-table hooks. All of them pass through unless a run is in progress on
//! the calling thread, so MMD behaves normally for the person using it.

use std::arch::naked_asm;
use std::ffi::{c_char, c_void};
use std::mem::transmute;
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};

use windows_sys::Win32::Foundation::{HINSTANCE, HWND, LPARAM};
use windows_sys::Win32::System::LibraryLoader::{
    FindResourceA, GetModuleHandleW, LoadResource, LockResource, SizeofResource,
};
use windows_sys::Win32::System::Memory::{PAGE_READWRITE, VirtualProtect};
use windows_sys::Win32::UI::Controls::Dialogs::{CHOOSECOLORA, OPENFILENAMEW};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateDialogIndirectParamA, DLGPROC, MSG, RT_DIALOG, SW_SHOWNOACTIVATE, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_VISIBLE,
};
use windows_sys::core::BOOL;

use crate::{queue, ui};

/// An import-table slot and the function it held before the hook.
struct Import {
    rva: usize,
    original: AtomicUsize,
}

impl Import {
    const fn new(rva: usize) -> Self {
        Self { rva, original: AtomicUsize::new(0) }
    }

    fn get(&self) -> usize {
        self.original.load(Ordering::Relaxed)
    }

    fn replace(&self, hook: *const c_void) {
        let slot = (base() + self.rva) as *mut usize;
        let mut protection = 0;
        // SAFETY: `slot` is an import-table entry of the pinned executable. The
        // aligned store is atomic, so MMD sees either the old or the new target.
        unsafe {
            self.original.store(slot.read(), Ordering::Relaxed);
            VirtualProtect(slot.cast(), 8, PAGE_READWRITE, &raw mut protection);
            slot.write_volatile(hook as usize);
            VirtualProtect(slot.cast(), 8, protection, &raw mut protection);
        }
    }
}

static GET_OPEN_FILE_NAME: Import = Import::new(0x128090);
static GET_SAVE_FILE_NAME: Import = Import::new(0x128098);
static CHOOSE_COLOR: Import = Import::new(0x1280a0);
static SHOW_WINDOW: Import = Import::new(0x1285f0);
static DIALOG_BOX_PARAM: Import = Import::new(0x128600);
static MESSAGE_BOX_A: Import = Import::new(0x128618);
static END_DIALOG: Import = Import::new(0x128650);
static CREATE_WINDOW_EX_A: Import = Import::new(0x128678);
static MESSAGE_BOX_W: Import = Import::new(0x128708);
static CREATE_DIALOG_PARAM: Import = Import::new(0x128750);
static PEEK_MESSAGE: Import = Import::new(0x1287d8);

static PEEK_MESSAGE_ORIGINAL: AtomicUsize = AtomicUsize::new(0);
/// Where `PeekMessageA` returns to in MMD's main loop.
static MAIN_LOOP: AtomicUsize = AtomicUsize::new(0);

pub(crate) fn base() -> usize {
    // SAFETY: a null name asks for the main executable, which is never unloaded.
    unsafe { GetModuleHandleW(ptr::null()) as usize }
}

pub(crate) fn install() {
    GET_OPEN_FILE_NAME.replace(get_open_file_name as *const c_void);
    GET_SAVE_FILE_NAME.replace(get_save_file_name as *const c_void);
    CHOOSE_COLOR.replace(choose_color as *const c_void);
    SHOW_WINDOW.replace(show_window as *const c_void);
    DIALOG_BOX_PARAM.replace(dialog_box_param as *const c_void);
    MESSAGE_BOX_A.replace(message_box_a as *const c_void);
    END_DIALOG.replace(end_dialog as *const c_void);
    CREATE_WINDOW_EX_A.replace(create_window_ex_a as *const c_void);
    MESSAGE_BOX_W.replace(message_box_w as *const c_void);
    CREATE_DIALOG_PARAM.replace(create_dialog_param as *const c_void);

    let slot = (base() + PEEK_MESSAGE.rva) as *const usize;
    // SAFETY: `slot` is the import-table entry for `PeekMessageA`.
    PEEK_MESSAGE_ORIGINAL.store(unsafe { slot.read() }, Ordering::Relaxed);
    MAIN_LOOP.store(base() + 0xdb46b, Ordering::Relaxed);
    PEEK_MESSAGE.replace(peek_message as *const c_void);
}

/// Picks out the calls of MMD's main loop: others are nested loops in the middle
/// of an operation. Either way, the target sees the original arguments.
#[unsafe(naked)]
extern "system" fn peek_message() {
    naked_asm!(
        "mov rax, [rsp]",
        "cmp rax, [rip + {main_loop}]",
        "je {main_loop_peek}",
        "jmp [rip + {original}]",
        main_loop = sym MAIN_LOOP,
        main_loop_peek = sym main_loop_peek,
        original = sym PEEK_MESSAGE_ORIGINAL,
    )
}

/// Serves requests between frames. MMD then dispatches the message it gets, or
/// computes a frame if there is none.
unsafe extern "system" fn main_loop_peek(
    message: *mut MSG,
    window: HWND,
    first: u32,
    last: u32,
    remove: u32,
) -> BOOL {
    type Original = unsafe extern "system" fn(*mut MSG, HWND, u32, u32, u32) -> BOOL;
    ui::set_handling_input(false);
    queue::drain();
    // SAFETY: the slot held a function of this type, called with MMD's arguments.
    let found = unsafe {
        let original = PEEK_MESSAGE_ORIGINAL.load(Ordering::Relaxed);
        transmute::<usize, Original>(original)(message, window, first, last, remove)
    };
    ui::set_handling_input(found != 0);
    found
}

type FileDialog = unsafe extern "system" fn(*mut OPENFILENAMEW) -> BOOL;

unsafe extern "system" fn get_open_file_name(dialog: *mut OPENFILENAMEW) -> BOOL {
    // SAFETY: the slot held a function of this type, called with MMD's argument.
    unsafe { file_name(dialog, transmute::<usize, FileDialog>(GET_OPEN_FILE_NAME.get())) }
}

unsafe extern "system" fn get_save_file_name(dialog: *mut OPENFILENAMEW) -> BOOL {
    // SAFETY: the slot held a function of this type, called with MMD's argument.
    unsafe { file_name(dialog, transmute::<usize, FileDialog>(GET_SAVE_FILE_NAME.get())) }
}

unsafe fn file_name(dialog: *mut OPENFILENAMEW, original: FileDialog) -> BOOL {
    if !ui::running() {
        // SAFETY: forwards MMD's own call.
        return unsafe { original(dialog) };
    }
    let Some(path) = ui::next_file() else {
        return 0;
    };
    let path = ui::wide(&path);
    // SAFETY: MMD passes a valid structure whose `lpstrFile` holds `nMaxFile` units.
    unsafe {
        let dialog = &mut *dialog;
        if path.len() > dialog.nMaxFile as usize {
            ui::fail(format!("MMD paths are limited to {} characters", dialog.nMaxFile - 1));
            return 0;
        }
        ptr::copy_nonoverlapping(path.as_ptr(), dialog.lpstrFile, path.len());
        let separator = u16::from(b'\\');
        let name = path.iter().rposition(|&unit| unit == separator).map_or(0, |at| at + 1);
        let dot = path.iter().rposition(|&unit| unit == u16::from(b'.'));
        dialog.nFileOffset = name as u16;
        dialog.nFileExtension = dot.filter(|&at| at > name).map_or(0, |at| at as u16 + 1);
    }
    1
}

unsafe extern "system" fn choose_color(dialog: *mut CHOOSECOLORA) -> BOOL {
    if !ui::running() {
        type Original = unsafe extern "system" fn(*mut CHOOSECOLORA) -> BOOL;
        // SAFETY: the slot held a function of this type, called with MMD's argument.
        return unsafe { transmute::<usize, Original>(CHOOSE_COLOR.get())(dialog) };
    }
    let Some([red, green, blue]) = ui::color() else {
        return 0;
    };
    // SAFETY: MMD passes a valid structure.
    unsafe { (*dialog).rgbResult = u32::from_le_bytes([red, green, blue, 0]) };
    1
}

unsafe extern "system" fn show_window(window: HWND, command: i32) -> BOOL {
    type Original = unsafe extern "system" fn(HWND, i32) -> BOOL;
    if ui::running() && ui::is_hidden_dialog(window) {
        return 0;
    }
    let command = if ui::running() && command == 5 { SW_SHOWNOACTIVATE } else { command };
    // SAFETY: the slot held a function of this type, called with MMD's arguments.
    unsafe { transmute::<usize, Original>(SHOW_WINDOW.get())(window, command) }
}

/// Keeps the window MMD renders exports into from covering the desktop.
unsafe extern "system" fn create_window_ex_a(
    mut extended_style: u32,
    class: *const c_char,
    name: *const c_char,
    style: u32,
    mut x: i32,
    y: i32,
    width: i32,
    height: i32,
    parent: HWND,
    menu: *mut c_void,
    instance: HINSTANCE,
    parameter: *const c_void,
) -> HWND {
    type Original = unsafe extern "system" fn(
        u32,
        *const c_char,
        *const c_char,
        u32,
        i32,
        i32,
        i32,
        i32,
        HWND,
        *mut c_void,
        HINSTANCE,
        *const c_void,
    ) -> HWND;
    if ui::running() && ui::is_text(class, c"RecWindow") {
        extended_style |= WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW;
        x = -32000;
    }
    // SAFETY: the slot held a function of this type, called with MMD's arguments.
    unsafe {
        transmute::<usize, Original>(CREATE_WINDOW_EX_A.get())(
            extended_style,
            class,
            name,
            style,
            x,
            y,
            width,
            height,
            parent,
            menu,
            instance,
            parameter,
        )
    }
}

unsafe extern "system" fn message_box_a(
    owner: HWND,
    text: *const c_char,
    caption: *const c_char,
    style: u32,
) -> i32 {
    type Original = unsafe extern "system" fn(HWND, *const c_char, *const c_char, u32) -> i32;
    if ui::running() {
        return ui::accept_message(&ui::ansi_text(text), style);
    }
    // SAFETY: the slot held a function of this type, called with MMD's arguments.
    unsafe { transmute::<usize, Original>(MESSAGE_BOX_A.get())(owner, text, caption, style) }
}

unsafe extern "system" fn message_box_w(
    owner: HWND,
    text: *const u16,
    caption: *const u16,
    style: u32,
) -> i32 {
    type Original = unsafe extern "system" fn(HWND, *const u16, *const u16, u32) -> i32;
    if ui::running() {
        return ui::accept_message(&ui::wide_text(text), style);
    }
    // SAFETY: the slot held a function of this type, called with MMD's arguments.
    unsafe { transmute::<usize, Original>(MESSAGE_BOX_W.get())(owner, text, caption, style) }
}

unsafe extern "system" fn dialog_box_param(
    instance: HINSTANCE,
    template: *const c_char,
    parent: HWND,
    procedure: DLGPROC,
    parameter: LPARAM,
) -> isize {
    type Original =
        unsafe extern "system" fn(HINSTANCE, *const c_char, HWND, DLGPROC, LPARAM) -> isize;
    if ui::running() {
        // SAFETY: MMD's arguments, valid for the matching `DialogBoxParamA` call.
        let dialog = unsafe { hidden_dialog(instance, template, parent, procedure, parameter) };
        return ui::answer_dialog(template as usize as u16, dialog);
    }
    // SAFETY: the slot held a function of this type, called with MMD's arguments.
    unsafe {
        transmute::<usize, Original>(DIALOG_BOX_PARAM.get())(
            instance, template, parent, procedure, parameter,
        )
    }
}

unsafe extern "system" fn create_dialog_param(
    instance: HINSTANCE,
    template: *const c_char,
    parent: HWND,
    procedure: DLGPROC,
    parameter: LPARAM,
) -> HWND {
    type Original =
        unsafe extern "system" fn(HINSTANCE, *const c_char, HWND, DLGPROC, LPARAM) -> HWND;
    if ui::running() {
        // SAFETY: MMD's arguments, valid for the matching `CreateDialogParamA` call.
        let dialog = unsafe { hidden_dialog(instance, template, parent, procedure, parameter) };
        ui::set_modeless(dialog);
        return dialog;
    }
    // SAFETY: the slot held a function of this type, called with MMD's arguments.
    unsafe {
        transmute::<usize, Original>(CREATE_DIALOG_PARAM.get())(
            instance, template, parent, procedure, parameter,
        )
    }
}

unsafe extern "system" fn end_dialog(dialog: HWND, result: isize) -> BOOL {
    type Original = unsafe extern "system" fn(HWND, isize) -> BOOL;
    if ui::end_dialog(dialog, result) {
        return 1;
    }
    // SAFETY: the slot held a function of this type, called with MMD's arguments.
    unsafe { transmute::<usize, Original>(END_DIALOG.get())(dialog, result) }
}

/// Creates a dialog from MMD's template with `WS_VISIBLE` cleared.
unsafe fn hidden_dialog(
    instance: HINSTANCE,
    template: *const c_char,
    parent: HWND,
    procedure: DLGPROC,
    parameter: LPARAM,
) -> HWND {
    // SAFETY: the resource stays mapped for the life of the executable, and the
    // copy is DWORD-aligned as `CreateDialogIndirectParamA` requires.
    unsafe {
        let resource = FindResourceA(instance, template.cast(), RT_DIALOG.cast());
        let size = SizeofResource(instance, resource) as usize;
        let data = LockResource(LoadResource(instance, resource)).cast::<u8>();
        if data.is_null() {
            return ptr::null_mut();
        }
        let mut copy = vec![0u32; size.div_ceil(4)];
        ptr::copy_nonoverlapping(data, copy.as_mut_ptr().cast(), size);
        // DLGTEMPLATEEX starts with version 1 and signature 0xffff.
        let style = if copy[0] == 0xffff_0001 { 3 } else { 0 };
        copy[style] &= !WS_VISIBLE;
        CreateDialogIndirectParamA(instance, copy.as_ptr().cast(), parent, procedure, parameter)
    }
}
