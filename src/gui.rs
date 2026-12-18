use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use log::info;

use crate::frontend::{push_action, GamepadAction, GamepadButton, GuiAction, InputDeviceMode, InputProfile, KeyBindings, ScaleMode, ScanlinesMode};

pub const ID_FILE_INSERT: usize = 1000;
pub const ID_FILE_OPEN: usize = 1001;
pub const ID_FILE_RESET: usize = 1002;
pub const ID_FILE_EJECT: usize = 1004;
pub const ID_FILE_EXIT: usize = 1003;

pub const ID_PHYSICAL_DRIVE_BOOT_BASE: usize = 1100;
pub const ID_PHYSICAL_DRIVE_SWAP_BASE: usize = 1130;

pub const ID_PROFILE_STANDARD: usize = 1010;
pub const ID_PROFILE_WASD: usize = 1011;
pub const ID_PROFILE_NUMPAD: usize = 1012;
pub const ID_PROFILE_CUSTOM: usize = 1015;
pub const ID_CONTROLS_EDIT_INI: usize = 1016;
pub const ID_CONTROLS_RELOAD_INI: usize = 1017;
pub const ID_CONTROLS_INFO: usize = 1013;
pub const ID_CONTROLS_RELEASE_MOUSE: usize = 1014;
pub const ID_INPUT_DEVICE_GAMEPAD: usize = 1060;
pub const ID_INPUT_DEVICE_MOUSE: usize = 1061;
pub const ID_MOUSE_SENS_25: usize = 1090;
pub const ID_MOUSE_SENS_50: usize = 1091;
pub const ID_MOUSE_SENS_75: usize = 1092;
pub const ID_MOUSE_SENS_100: usize = 1093;
pub const ID_MOUSE_SENS_150: usize = 1094;
pub const ID_PAD_SPEED_LOW: usize = 1095;
pub const ID_PAD_SPEED_MEDIUM: usize = 1096;
pub const ID_PAD_SPEED_HIGH: usize = 1097;
pub const ID_CTRL_CROSSHAIR_OFF: usize = 1098;
pub const ID_CTRL_CROSSHAIR_AUTO: usize = 1099;
pub const ID_CTRL_CROSSHAIR_ALWAYS: usize = 1160;

pub const ID_AUDIO_MUTE: usize = 1020;
pub const ID_AUDIO_VOL_UP: usize = 1021;
pub const ID_AUDIO_VOL_DOWN: usize = 1022;
pub const ID_AUDIO_LATENCY_LOW: usize = 1023;
pub const ID_AUDIO_LATENCY_NORMAL: usize = 1024;
pub const ID_AUDIO_LATENCY_HIGH: usize = 1025;
pub const ID_AUDIO_LATENCY_SAFE: usize = 1026;

pub const ID_GAMEPAD_BTN1_BASE: usize = 1400;  // 1400..1412
pub const ID_GAMEPAD_BTN2_BASE: usize = 1420;  // 1420..1432
pub const ID_GAMEPAD_BTN12_BASE: usize = 1440; // 1440..1452
pub const ID_GAMEPAD_SPEED_BASE: usize = 1460; // 1460..1472

pub const ID_VIDEO_FULLSCREEN: usize = 1030;
pub const ID_VIDEO_SCREENSHOT: usize = 1031;
pub const ID_VIDEO_PAL: usize = 1032;
pub const ID_VIDEO_NTSC: usize = 1033;
pub const ID_VIDEO_EXCLUSIVE_FULLSCREEN: usize = 1034;
pub const ID_VIDEO_DEINTERLACE: usize = 1035;
pub const ID_VIDEO_SCALE_FIT_WINDOW: usize = 1036;
pub const ID_VIDEO_SCALE_FIT_HEIGHT: usize = 1037;
pub const ID_VIDEO_SCALE_INTEGER: usize = 1038;
pub const ID_VIDEO_SCANLINES_OFF: usize = 1045;
pub const ID_VIDEO_SCANLINES_LIGHT: usize = 1046;
pub const ID_VIDEO_SCANLINES_MEDIUM: usize = 1047;
pub const ID_VIDEO_SCANLINES_STRONG: usize = 1048;
pub const ID_EMU_WAITSTATES: usize = 1050;
pub const ID_EMU_DVC: usize = 1051;
pub const ID_EMU_AUTO_BOOT: usize = 1052;

pub const ID_HELP_CONTROLS: usize = 1040;
pub const ID_HELP_ABOUT: usize = 1041;
pub const ID_HELP_FEEDBACK: usize = 1042;
pub const ID_HELP_CHECK_UPDATES: usize = 1043;
pub const ID_HELP_AUTO_UPDATE: usize = 1044;
pub const ID_FILE_CLEAR_NVRAM: usize = 1005;

pub const ID_STATE_QUICK_SAVE: usize = 1070;
pub const ID_STATE_QUICK_LOAD: usize = 1071;
pub const ID_STATE_SAVE_BASE: usize = 1072; // 1072..1076 (Slots 1..5)
pub const ID_STATE_LOAD_BASE: usize = 1080; // 1080..1084 (Slots 1..5)

pub const ID_RECENT_IMAGE_BASE: usize = 1200;
pub const ID_RECENT_CLEAR: usize = 1210;
pub const ID_BIOS_SELECT: usize = 1300;
pub const ID_BIOS_OPEN_FOLDER: usize = 1301;
pub const ID_BIOS_INFO: usize = 1302;
pub const ID_DVC_SELECT: usize = 1303;
pub const ID_DVC_OPEN_FOLDER: usize = 1304;
pub const ID_BIOS_SWITCH_BASE: usize = 1310;
pub use crate::frontend::MAX_RECENT_IMAGES;

// Win32 Constants
const MF_STRING: u32 = 0x0000_0000;
const MF_POPUP: u32 = 0x0000_0010;
const MF_SEPARATOR: u32 = 0x0000_0800;
const MF_BYCOMMAND: u32 = 0x0000_0000;
const MF_BYPOSITION: u32 = 0x0000_0400;
const MF_CHECKED: u32 = 0x0000_0008;
const MF_UNCHECKED: u32 = 0x0000_0000;
const MF_GRAYED: u32 = 0x0000_0001;

const WM_COMMAND: u32 = 0x0111;
const WM_TIMER: u32 = 0x0113;
const WM_ENTERMENULOOP: u32 = 0x0211;
const WM_EXITMENULOOP: u32 = 0x0212;
const WM_ENTERSIZEMOVE: u32 = 0x0231;
const WM_EXITSIZEMOVE: u32 = 0x0232;
const RDW_INTERNALPAINT: u32 = 0x0002;
const MODAL_TIMER_ID: usize = 0x0CD1;
const MODAL_TIMER_MS: u32 = 10;
const WM_SETICON: u32 = 0x0080;
const ICON_SMALL: usize = 0;
const ICON_BIG: usize = 1;
const IMAGE_ICON: u32 = 1;
const LR_LOADFROMFILE: u32 = 0x0000_0010;
const LR_SHARED: u32 = 0x0000_8000;
const GWLP_WNDPROC: i32 = -4;

const MB_OK: u32 = 0x0000_0000;
const MB_YESNO: u32 = 0x0000_0004;
#[allow(dead_code)]
const MB_YESNOCANCEL: u32 = 0x0000_0003;
const MB_ICONINFORMATION: u32 = 0x0000_0040;
const MB_ICONQUESTION: u32 = 0x0000_0020;
const MB_ICONWARNING: u32 = 0x0000_0030;
const IDYES: i32 = 6;
#[allow(dead_code)]
const IDNO: i32 = 7;

#[repr(C)]
#[allow(non_snake_case)]
pub struct OPENFILENAMEW {
    pub lStructSize: u32,
    pub hwndOwner: *mut std::ffi::c_void,
    pub hInstance: *mut std::ffi::c_void,
    pub lpstrFilter: *const u16,
    pub lpstrCustomFilter: *mut u16,
    pub nMaxCustFilter: u32,
    pub nFilterIndex: u32,
    pub lpstrFile: *mut u16,
    pub nMaxFile: u32,
    pub lpstrFileTitle: *mut u16,
    pub nMaxFileTitle: u32,
    pub lpstrInitialDir: *const u16,
    pub lpstrTitle: *const u16,
    pub Flags: u32,
    pub nFileOffset: u16,
    pub nFileExtension: u16,
    pub lpstrDefExt: *const u16,
    pub lCustData: usize,
    pub lpfnHook: *mut std::ffi::c_void,
    pub lpTemplateName: *const u16,
    pub pvReserved: *mut std::ffi::c_void,
    pub dwReserved: u32,
    pub FlagsEx: u32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn CreateMenu() -> *mut std::ffi::c_void;
    fn CreatePopupMenu() -> *mut std::ffi::c_void;
    fn AppendMenuW(hmenu: *mut std::ffi::c_void, uflags: u32, uid: usize, lpitem: *const u16) -> i32;
    fn SetMenu(hwnd: *mut std::ffi::c_void, hmenu: *mut std::ffi::c_void) -> i32;
    fn DrawMenuBar(hwnd: *mut std::ffi::c_void) -> i32;
    fn CheckMenuItem(hmenu: *mut std::ffi::c_void, uid: u32, ucheck: u32) -> u32;
    fn MessageBoxW(hwnd: *mut std::ffi::c_void, lptext: *const u16, lpcaption: *const u16, utype: u32) -> i32;
    fn SetWindowLongPtrW(hwnd: *mut std::ffi::c_void, nindex: i32, dwnewlong: isize) -> isize;
    fn CallWindowProcW(prev: isize, hwnd: *mut std::ffi::c_void, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn PostMessageW(hwnd: *mut std::ffi::c_void, msg: u32, wparam: usize, lparam: isize) -> i32;
    fn SetTimer(hwnd: *mut std::ffi::c_void, id: usize, elapse: u32, func: *mut std::ffi::c_void) -> usize;
    fn KillTimer(hwnd: *mut std::ffi::c_void, id: usize) -> i32;
    fn RedrawWindow(hwnd: *mut std::ffi::c_void, rect: *const std::ffi::c_void, region: *mut std::ffi::c_void, flags: u32) -> i32;
    fn EndMenu() -> i32;
    fn SendMessageW(hwnd: *mut std::ffi::c_void, msg: u32, wparam: usize, lparam: isize) -> isize;
    fn LoadImageW(hinst: *mut std::ffi::c_void, name: *const u16, utype: u32, cx: i32, cy: i32, fu_load: u32) -> *mut std::ffi::c_void;
    fn DeleteMenu(hmenu: *mut std::ffi::c_void, uposition: u32, uflags: u32) -> i32;
    fn GetMenuItemCount(hmenu: *mut std::ffi::c_void) -> i32;
}

#[link(name = "comdlg32")]
unsafe extern "system" {
    fn GetOpenFileNameW(lpofn: *mut OPENFILENAMEW) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetLogicalDrives() -> u32;
    fn GetDriveTypeW(lpRootPathName: *const u16) -> u32;
    fn GetModuleHandleW(lpmodulename: *const u16) -> *mut std::ffi::c_void;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn ShellExecuteW(
        hwnd: *mut std::ffi::c_void,
        lpoperation: *const u16,
        lpfile: *const u16,
        lpparameters: *const u16,
        lpdirectory: *const u16,
        nshowcmd: i32,
    ) -> *mut std::ffi::c_void;
}

pub fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
}

pub fn get_optical_drives() -> Vec<char> {
    let mut drives = Vec::new();
    #[cfg(target_os = "windows")]
    unsafe {
        let mask = GetLogicalDrives();
        for i in 0..26 {
            if (mask & (1 << i)) != 0 {
                let letter = (b'A' + i as u8) as char;
                let root = format!("{}:\\", letter);
                let wide_root = to_wide(&root);
                if GetDriveTypeW(wide_root.as_ptr()) == 5 { // 5 = DRIVE_CDROM
                    drives.push(letter);
                }
            }
        }
    }
    drives
}

// Records an opened image and refreshes the Recent Disc Images menu
pub fn add_recent_image(path: &std::path::Path) {
    crate::frontend::add_recent_image(path);
    refresh_recent_menu();
}

pub fn refresh_recent_menu() {
    unsafe {
        if !RECENT_MENU_HANDLE.is_null() {
            rebuild_recent_menu_items(RECENT_MENU_HANDLE);
            if !OWNER_HWND.is_null() {
                DrawMenuBar(OWNER_HWND);
            }
        }
    }
}

pub fn set_window_icon(hwnd: *mut std::ffi::c_void) {
    if hwnd.is_null() { return; }
    unsafe {
        let hinstance = GetModuleHandleW(std::ptr::null());
        // Load embedded resource icon (ID 1 compiled by winres)
        let mut hicon_big = LoadImageW(hinstance, 1 as *const u16, IMAGE_ICON, 32, 32, LR_SHARED);
        let mut hicon_small = LoadImageW(hinstance, 1 as *const u16, IMAGE_ICON, 16, 16, LR_SHARED);

        // Fallback to loading icon.ico from current directory if needed
        if (hicon_big.is_null() || hicon_small.is_null()) && std::path::Path::new("icon.ico").exists() {
            let wide_ico = to_wide("icon.ico");
            if hicon_big.is_null() {
                hicon_big = LoadImageW(std::ptr::null_mut(), wide_ico.as_ptr(), IMAGE_ICON, 32, 32, LR_LOADFROMFILE | LR_SHARED);
            }
            if hicon_small.is_null() {
                hicon_small = LoadImageW(std::ptr::null_mut(), wide_ico.as_ptr(), IMAGE_ICON, 16, 16, LR_LOADFROMFILE | LR_SHARED);
            }
        }

        if !hicon_big.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_BIG, hicon_big as isize);
        }
        if !hicon_small.is_null() {
            SendMessageW(hwnd, WM_SETICON, ICON_SMALL, hicon_small as isize);
        }
    }
}

static mut PREV_WNDPROC: isize = 0;
static mut MENU_HANDLE: *mut std::ffi::c_void = std::ptr::null_mut();
static mut OWNER_HWND: *mut std::ffi::c_void = std::ptr::null_mut();
static mut RECENT_MENU_HANDLE: *mut std::ffi::c_void = std::ptr::null_mut();
static mut BIOS_MENU_HANDLE: *mut std::ffi::c_void = std::ptr::null_mut();
static mut DVC_MENU_HANDLE: *mut std::ffi::c_void = std::ptr::null_mut();
static AVAILABLE_BIOSES: std::sync::Mutex<Vec<(PathBuf, String)>> = std::sync::Mutex::new(Vec::new());
static ACTIVE_BIOS_PATH: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

pub fn rebuild_bios_menu_items(menu: *mut std::ffi::c_void) {
    if menu.is_null() { return; }
    unsafe {
        let count = GetMenuItemCount(menu);
        for _ in 0..count {
            DeleteMenu(menu, 0, MF_BYPOSITION);
        }
        let list = AVAILABLE_BIOSES.lock().unwrap().clone();
        let active = ACTIVE_BIOS_PATH.lock().unwrap().clone();
        let active_canon = active.as_ref().and_then(|p| std::fs::canonicalize(p).ok());

        for (idx, (p, label)) in list.iter().enumerate().take(20) {
            let id = ID_BIOS_SWITCH_BASE + idx;
            let is_active = active.as_ref().map_or(false, |a| a == p)
                || active_canon.as_ref().map_or(false, |ac| {
                    std::fs::canonicalize(p).ok().as_ref() == Some(ac)
                });
            let mut flags = MF_STRING;
            if is_active {
                flags |= MF_CHECKED;
            }
            AppendMenuW(menu, flags, id, to_wide(label).as_ptr());
        }
        if !list.is_empty() {
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
        }
        AppendMenuW(menu, MF_STRING, ID_BIOS_SELECT, to_wide("Select Other BIOS ROM or ZIP...\tCtrl+B").as_ptr());
        AppendMenuW(menu, MF_STRING, ID_BIOS_OPEN_FOLDER, to_wide("Open 'bios/' Folder in Explorer...").as_ptr());
        AppendMenuW(menu, MF_STRING, ID_BIOS_INFO, to_wide("System BIOS & Hardware Info...").as_ptr());
    }
}

pub fn update_bios_menu(hwnd: *mut std::ffi::c_void, active_path: &std::path::Path, available: &[(PathBuf, String)]) {
    *AVAILABLE_BIOSES.lock().unwrap() = available.to_vec();
    *ACTIVE_BIOS_PATH.lock().unwrap() = Some(active_path.to_path_buf());
    unsafe {
        if !BIOS_MENU_HANDLE.is_null() {
            rebuild_bios_menu_items(BIOS_MENU_HANDLE);
            if !hwnd.is_null() {
                DrawMenuBar(hwnd);
            }
        }
    }
}

pub fn rebuild_recent_menu_items(menu: *mut std::ffi::c_void) {
    if menu.is_null() { return; }
    unsafe {
        let count = GetMenuItemCount(menu);
        for _ in 0..count {
            DeleteMenu(menu, 0, MF_BYPOSITION);
        }
        let list = crate::frontend::recent_images();
        if list.is_empty() {
            AppendMenuW(menu, MF_STRING | MF_GRAYED, 0, to_wide("(No recent disc images)").as_ptr());
        } else {
            for (i, p) in list.iter().enumerate().take(MAX_RECENT_IMAGES) {
                let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.to_string_lossy().to_string());
                let label = format!("&{} {}", (i + 1) % 10, name);
                AppendMenuW(menu, MF_STRING, ID_RECENT_IMAGE_BASE + i, to_wide(&label).as_ptr());
            }
            AppendMenuW(menu, MF_SEPARATOR, 0, std::ptr::null());
            AppendMenuW(menu, MF_STRING, ID_RECENT_CLEAR, to_wide("Clear Recent Images History").as_ptr());
        }
    }
}

// --run-in-menu: menus, dialogs and move/size loops block winit's loop, so a timer drives emulation through WM_PAINT
static RUN_IN_MODAL: AtomicBool = AtomicBool::new(false);
static MODAL_DEPTH: AtomicU32 = AtomicU32::new(0);
static TIMER_PAINT: AtomicBool = AtomicBool::new(false);

pub fn set_run_in_modal(on: bool) {
    RUN_IN_MODAL.store(on, Ordering::Relaxed);
}

// True while a Win32 modal loop (menu, dialog, move/size) is running
pub fn modal_active() -> bool {
    MODAL_DEPTH.load(Ordering::Relaxed) > 0
}

// True once per WM_PAINT that the modal timer asked for
pub fn take_timer_paint() -> bool {
    TIMER_PAINT.swap(false, Ordering::Relaxed)
}

// Closes an open menu so a quit requested during the menu loop takes effect
pub fn end_menu() {
    unsafe {
        EndMenu();
    }
}

fn modal_begin(hwnd: *mut std::ffi::c_void) {
    if MODAL_DEPTH.fetch_add(1, Ordering::Relaxed) == 0 && RUN_IN_MODAL.load(Ordering::Relaxed) {
        unsafe {
            SetTimer(hwnd, MODAL_TIMER_ID, MODAL_TIMER_MS, std::ptr::null_mut());
        }
    }
}

fn modal_end(hwnd: *mut std::ffi::c_void) {
    let prev = MODAL_DEPTH.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |d| Some(d.saturating_sub(1))).unwrap_or(0);
    if prev == 1 {
        unsafe {
            KillTimer(hwnd, MODAL_TIMER_ID);
        }
    }
}

// Runs a modal dialog with the modal timer active
fn modal<R>(hwnd: *mut std::ffi::c_void, f: impl FnOnce() -> R) -> R {
    modal_begin(hwnd);
    let r = f();
    modal_end(hwnd);
    r
}

pub fn update_input_device_menu(mode: InputDeviceMode) {
    unsafe {
        if !MENU_HANDLE.is_null() {
            CheckMenuItem(
                MENU_HANDLE,
                ID_INPUT_DEVICE_GAMEPAD as u32,
                MF_BYCOMMAND | if mode == InputDeviceMode::Gamepad { MF_CHECKED } else { MF_UNCHECKED },
            );
            CheckMenuItem(
                MENU_HANDLE,
                ID_INPUT_DEVICE_MOUSE as u32,
                MF_BYCOMMAND | if mode == InputDeviceMode::Mouse { MF_CHECKED } else { MF_UNCHECKED },
            );
            if !OWNER_HWND.is_null() {
                DrawMenuBar(OWNER_HWND);
            }
        }
    }
}

pub fn update_mouse_sensitivity_menu(sens: f32) {
    unsafe {
        if !MENU_HANDLE.is_null() {
            let is_close = |target: f32| (sens - target).abs() < 0.08;
            CheckMenuItem(MENU_HANDLE, ID_MOUSE_SENS_25 as u32, MF_BYCOMMAND | if is_close(0.25) { MF_CHECKED } else { MF_UNCHECKED });
            CheckMenuItem(MENU_HANDLE, ID_MOUSE_SENS_50 as u32, MF_BYCOMMAND | if is_close(0.50) { MF_CHECKED } else { MF_UNCHECKED });
            CheckMenuItem(MENU_HANDLE, ID_MOUSE_SENS_75 as u32, MF_BYCOMMAND | if is_close(0.75) { MF_CHECKED } else { MF_UNCHECKED });
            CheckMenuItem(MENU_HANDLE, ID_MOUSE_SENS_100 as u32, MF_BYCOMMAND | if is_close(1.00) { MF_CHECKED } else { MF_UNCHECKED });
            CheckMenuItem(MENU_HANDLE, ID_MOUSE_SENS_150 as u32, MF_BYCOMMAND | if is_close(1.50) { MF_CHECKED } else { MF_UNCHECKED });
            if !OWNER_HWND.is_null() {
                DrawMenuBar(OWNER_HWND);
            }
        }
    }
}

pub fn update_profile_menu(profile: InputProfile) {
    unsafe {
        if !MENU_HANDLE.is_null() {
            CheckMenuItem(
                MENU_HANDLE,
                ID_PROFILE_STANDARD as u32,
                MF_BYCOMMAND | if profile == InputProfile::Standard { MF_CHECKED } else { MF_UNCHECKED },
            );
            CheckMenuItem(
                MENU_HANDLE,
                ID_PROFILE_WASD as u32,
                MF_BYCOMMAND | if profile == InputProfile::Wasd { MF_CHECKED } else { MF_UNCHECKED },
            );
            CheckMenuItem(
                MENU_HANDLE,
                ID_PROFILE_NUMPAD as u32,
                MF_BYCOMMAND | if profile == InputProfile::Numpad { MF_CHECKED } else { MF_UNCHECKED },
            );
            CheckMenuItem(
                MENU_HANDLE,
                ID_PROFILE_CUSTOM as u32,
                MF_BYCOMMAND | if profile == InputProfile::Custom { MF_CHECKED } else { MF_UNCHECKED },
            );
            if !OWNER_HWND.is_null() {
                DrawMenuBar(OWNER_HWND);
            }
        }
    }
}

pub fn update_video_menu(mode: crate::mcd212::VideoMode) {
    unsafe {
        if !MENU_HANDLE.is_null() {
            CheckMenuItem(
                MENU_HANDLE,
                ID_VIDEO_PAL as u32,
                MF_BYCOMMAND | if mode == crate::mcd212::VideoMode::Pal { MF_CHECKED } else { MF_UNCHECKED },
            );
            CheckMenuItem(
                MENU_HANDLE,
                ID_VIDEO_NTSC as u32,
                MF_BYCOMMAND | if mode == crate::mcd212::VideoMode::Ntsc { MF_CHECKED } else { MF_UNCHECKED },
            );
            if !OWNER_HWND.is_null() {
                DrawMenuBar(OWNER_HWND);
            }
        }
    }
}

pub fn update_waitstates_menu(enabled: bool) {
    unsafe {
        if !MENU_HANDLE.is_null() {
            CheckMenuItem(
                MENU_HANDLE,
                ID_EMU_WAITSTATES as u32,
                MF_BYCOMMAND | if enabled { MF_CHECKED } else { MF_UNCHECKED },
            );
            if !OWNER_HWND.is_null() {
                DrawMenuBar(OWNER_HWND);
            }
        }
    }
}

pub fn update_dvc_menu(fitted: bool) {
    unsafe {
        if !MENU_HANDLE.is_null() {
            CheckMenuItem(
                MENU_HANDLE,
                ID_EMU_DVC as u32,
                MF_BYCOMMAND | if fitted { MF_CHECKED } else { MF_UNCHECKED },
            );
            if !OWNER_HWND.is_null() {
                DrawMenuBar(OWNER_HWND);
            }
        }
    }
}

pub fn update_pad_speed_menu(speed: crate::input_script::PadSpeed) {
    unsafe {
        if !MENU_HANDLE.is_null() {
            for (id, target) in [
                (ID_PAD_SPEED_LOW, crate::input_script::PadSpeed::Low),
                (ID_PAD_SPEED_MEDIUM, crate::input_script::PadSpeed::Medium),
                (ID_PAD_SPEED_HIGH, crate::input_script::PadSpeed::High),
            ] {
                CheckMenuItem(
                    MENU_HANDLE,
                    id as u32,
                    MF_BYCOMMAND | if speed == target { MF_CHECKED } else { MF_UNCHECKED },
                );
            }
            if !OWNER_HWND.is_null() {
                DrawMenuBar(OWNER_HWND);
            }
        }
    }
}

pub fn update_audio_latency_menu(latency: crate::audio::AudioLatency) {
    unsafe {
        if !MENU_HANDLE.is_null() {
            for (id, target) in [
                (ID_AUDIO_LATENCY_LOW, crate::audio::AudioLatency::Low),
                (ID_AUDIO_LATENCY_NORMAL, crate::audio::AudioLatency::Normal),
                (ID_AUDIO_LATENCY_HIGH, crate::audio::AudioLatency::High),
                (ID_AUDIO_LATENCY_SAFE, crate::audio::AudioLatency::Safe),
            ] {
                CheckMenuItem(
                    MENU_HANDLE,
                    id as u32,
                    MF_BYCOMMAND | if latency == target { MF_CHECKED } else { MF_UNCHECKED },
                );
            }
            if !OWNER_HWND.is_null() {
                DrawMenuBar(OWNER_HWND);
            }
        }
    }
}

pub fn update_gamepad_mapping_menu(bindings: &KeyBindings) {
    unsafe {
        if !MENU_HANDLE.is_null() {
            for (base, active) in [
                (ID_GAMEPAD_BTN1_BASE, bindings.pad_btn1),
                (ID_GAMEPAD_BTN2_BASE, bindings.pad_btn2),
                (ID_GAMEPAD_BTN12_BASE, bindings.pad_btn12),
                (ID_GAMEPAD_SPEED_BASE, bindings.pad_speed_btn),
            ] {
                for (i, &btn) in GamepadButton::ALL.iter().enumerate() {
                    CheckMenuItem(
                        MENU_HANDLE,
                        (base + i) as u32,
                        MF_BYCOMMAND | if btn == active { MF_CHECKED } else { MF_UNCHECKED },
                    );
                }
            }
            if !OWNER_HWND.is_null() {
                DrawMenuBar(OWNER_HWND);
            }
        }
    }
}

pub fn update_exclusive_fullscreen_menu(enabled: bool) {
    unsafe {
        if !MENU_HANDLE.is_null() {
            CheckMenuItem(
                MENU_HANDLE,
                ID_VIDEO_EXCLUSIVE_FULLSCREEN as u32,
                MF_BYCOMMAND | if enabled { MF_CHECKED } else { MF_UNCHECKED },
            );
            if !OWNER_HWND.is_null() {
                DrawMenuBar(OWNER_HWND);
            }
        }
    }
}

pub fn update_deinterlace_menu(enabled: bool) {
    unsafe {
        if !MENU_HANDLE.is_null() {
            CheckMenuItem(
                MENU_HANDLE,
                ID_VIDEO_DEINTERLACE as u32,
                MF_BYCOMMAND | if enabled { MF_CHECKED } else { MF_UNCHECKED },
            );
            if !OWNER_HWND.is_null() {
                DrawMenuBar(OWNER_HWND);
            }
        }
    }
}

pub fn update_scale_mode_menu(mode: ScaleMode) {
    unsafe {
        if !MENU_HANDLE.is_null() {
            for (id, target) in [
                (ID_VIDEO_SCALE_FIT_WINDOW, ScaleMode::FitWindow),
                (ID_VIDEO_SCALE_FIT_HEIGHT, ScaleMode::FitHeight),
                (ID_VIDEO_SCALE_INTEGER, ScaleMode::Integer),
            ] {
                CheckMenuItem(
                    MENU_HANDLE,
                    id as u32,
                    MF_BYCOMMAND | if mode == target { MF_CHECKED } else { MF_UNCHECKED },
                );
            }
            if !OWNER_HWND.is_null() {
                DrawMenuBar(OWNER_HWND);
            }
        }
    }
}

pub fn update_scanlines_menu(mode: ScanlinesMode) {
    unsafe {
        if !MENU_HANDLE.is_null() {
            for (id, target) in [
                (ID_VIDEO_SCANLINES_OFF, ScanlinesMode::Off),
                (ID_VIDEO_SCANLINES_LIGHT, ScanlinesMode::Light),
                (ID_VIDEO_SCANLINES_MEDIUM, ScanlinesMode::Medium),
                (ID_VIDEO_SCANLINES_STRONG, ScanlinesMode::Strong),
            ] {
                CheckMenuItem(
                    MENU_HANDLE,
                    id as u32,
                    MF_BYCOMMAND | if mode == target { MF_CHECKED } else { MF_UNCHECKED },
                );
            }
            if !OWNER_HWND.is_null() {
                DrawMenuBar(OWNER_HWND);
            }
        }
    }
}

pub fn update_auto_boot_menu(enabled: bool) {
    unsafe {
        if !MENU_HANDLE.is_null() {
            CheckMenuItem(
                MENU_HANDLE,
                ID_EMU_AUTO_BOOT as u32,
                MF_BYCOMMAND | if enabled { MF_CHECKED } else { MF_UNCHECKED },
            );
            if !OWNER_HWND.is_null() {
                DrawMenuBar(OWNER_HWND);
            }
        }
    }
}

pub fn update_auto_update_menu(enabled: bool) {
    unsafe {
        if !MENU_HANDLE.is_null() {
            CheckMenuItem(
                MENU_HANDLE,
                ID_HELP_AUTO_UPDATE as u32,
                MF_BYCOMMAND | if enabled { MF_CHECKED } else { MF_UNCHECKED },
            );
            if !OWNER_HWND.is_null() {
                DrawMenuBar(OWNER_HWND);
            }
        }
    }
}

pub fn update_crosshair_menu(mode: crate::mcd212::CrosshairMode) {
    use crate::mcd212::CrosshairMode;
    unsafe {
        if !MENU_HANDLE.is_null() {
            for (id, target) in [
                (ID_CTRL_CROSSHAIR_OFF, CrosshairMode::Off),
                (ID_CTRL_CROSSHAIR_AUTO, CrosshairMode::Auto),
                (ID_CTRL_CROSSHAIR_ALWAYS, CrosshairMode::Always),
            ] {
                CheckMenuItem(
                    MENU_HANDLE,
                    id as u32,
                    MF_BYCOMMAND | if mode == target { MF_CHECKED } else { MF_UNCHECKED },
                );
            }
            if !OWNER_HWND.is_null() {
                DrawMenuBar(OWNER_HWND);
            }
        }
    }
}

unsafe extern "system" fn custom_wndproc(
    hwnd: *mut std::ffi::c_void,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> isize {
    match msg {
        WM_ENTERMENULOOP | WM_ENTERSIZEMOVE => modal_begin(hwnd),
        WM_EXITMENULOOP | WM_EXITSIZEMOVE => modal_end(hwnd),
        WM_TIMER if wparam == MODAL_TIMER_ID => {
            TIMER_PAINT.store(true, Ordering::Relaxed);
            unsafe {
                RedrawWindow(hwnd, std::ptr::null(), std::ptr::null_mut(), RDW_INTERNALPAINT);
            }
            return 0;
        }
        _ => {}
    }
    if msg == WM_COMMAND {
        let menu_id = (wparam & 0xFFFF) as usize;
        if menu_id >= ID_PHYSICAL_DRIVE_BOOT_BASE && menu_id < ID_PHYSICAL_DRIVE_BOOT_BASE + 26 {
            let letter = (b'A' + (menu_id - ID_PHYSICAL_DRIVE_BOOT_BASE) as u8) as char;
            push_action(GuiAction::OpenDisc(PathBuf::from(format!("{}:", letter))));
            return 0;
        }
        if menu_id >= ID_PHYSICAL_DRIVE_SWAP_BASE && menu_id < ID_PHYSICAL_DRIVE_SWAP_BASE + 26 {
            let letter = (b'A' + (menu_id - ID_PHYSICAL_DRIVE_SWAP_BASE) as u8) as char;
            push_action(GuiAction::InsertDisc(PathBuf::from(format!("{}:", letter))));
            return 0;
        }
        if menu_id >= ID_RECENT_IMAGE_BASE && menu_id < ID_RECENT_IMAGE_BASE + MAX_RECENT_IMAGES {
            let idx = menu_id - ID_RECENT_IMAGE_BASE;
            let list = crate::frontend::recent_images();
            if let Some(path) = list.get(idx) {
                push_action(GuiAction::OpenDisc(path.clone()));
            }
            return 0;
        }
        if menu_id == ID_RECENT_CLEAR {
            crate::frontend::clear_recent_images();
            refresh_recent_menu();
            return 0;
        }
        if menu_id >= ID_STATE_SAVE_BASE && menu_id < ID_STATE_SAVE_BASE + 5 {
            let slot = (menu_id - ID_STATE_SAVE_BASE) + 1;
            push_action(GuiAction::SaveState(slot));
            return 0;
        }
        if menu_id >= ID_STATE_LOAD_BASE && menu_id < ID_STATE_LOAD_BASE + 5 {
            let slot = (menu_id - ID_STATE_LOAD_BASE) + 1;
            push_action(GuiAction::LoadState(slot));
            return 0;
        }
        if menu_id >= ID_BIOS_SWITCH_BASE && menu_id < ID_BIOS_SWITCH_BASE + 20 {
            let idx = menu_id - ID_BIOS_SWITCH_BASE;
            let list = AVAILABLE_BIOSES.lock().unwrap().clone();
            if let Some((path, _)) = list.get(idx) {
                push_action(GuiAction::SelectBios(path.clone()));
            }
            return 0;
        }
        match menu_id {
            ID_BIOS_SELECT => {
                if let Some(path) = modal(hwnd, || open_bios_dialog(hwnd)) {
                    push_action(GuiAction::SelectBios(path));
                }
                return 0;
            }
            ID_BIOS_OPEN_FOLDER => {
                push_action(GuiAction::OpenBiosFolder);
                return 0;
            }
            ID_BIOS_INFO => {
                push_action(GuiAction::ShowBiosInfo);
                return 0;
            }
            ID_DVC_SELECT => {
                if let Some(path) = modal(hwnd, || open_dvc_dialog(hwnd)) {
                    push_action(GuiAction::SelectDvc(path));
                }
                return 0;
            }
            ID_DVC_OPEN_FOLDER => {
                push_action(GuiAction::OpenDvcFolder);
                return 0;
            }
            ID_STATE_QUICK_SAVE => {
                push_action(GuiAction::SaveState(1));
                return 0;
            }
            ID_STATE_QUICK_LOAD => {
                push_action(GuiAction::LoadState(1));
                return 0;
            }
            ID_FILE_INSERT => {
                if let Some(path) = modal(hwnd, || open_file_dialog(hwnd)) {
                    push_action(GuiAction::InsertDisc(path));
                }
                return 0;
            }
            ID_FILE_OPEN => {
                if let Some(path) = modal(hwnd, || open_file_dialog(hwnd)) {
                    push_action(GuiAction::OpenDisc(path));
                }
                return 0;
            }
            ID_FILE_EJECT => {
                push_action(GuiAction::EjectDisc);
                return 0;
            }
            ID_FILE_RESET => {
                push_action(GuiAction::Reset);
                return 0;
            }
            ID_FILE_EXIT => {
                push_action(GuiAction::Exit);
                return 0;
            }
            ID_PROFILE_STANDARD => {
                push_action(GuiAction::SetProfile(InputProfile::Standard));
                return 0;
            }
            ID_PROFILE_WASD => {
                push_action(GuiAction::SetProfile(InputProfile::Wasd));
                return 0;
            }
            ID_PROFILE_NUMPAD => {
                push_action(GuiAction::SetProfile(InputProfile::Numpad));
                return 0;
            }
            ID_PROFILE_CUSTOM => {
                push_action(GuiAction::SetProfile(InputProfile::Custom));
                return 0;
            }
            ID_INPUT_DEVICE_GAMEPAD => {
                push_action(GuiAction::SetInputDevice(InputDeviceMode::Gamepad));
                return 0;
            }
            ID_INPUT_DEVICE_MOUSE => {
                push_action(GuiAction::SetInputDevice(InputDeviceMode::Mouse));
                return 0;
            }
            ID_MOUSE_SENS_25 => {
                push_action(GuiAction::SetMouseSensitivity(0.25));
                return 0;
            }
            ID_MOUSE_SENS_50 => {
                push_action(GuiAction::SetMouseSensitivity(0.50));
                return 0;
            }
            ID_MOUSE_SENS_75 => {
                push_action(GuiAction::SetMouseSensitivity(0.75));
                return 0;
            }
            ID_MOUSE_SENS_100 => {
                push_action(GuiAction::SetMouseSensitivity(1.00));
                return 0;
            }
            ID_MOUSE_SENS_150 => {
                push_action(GuiAction::SetMouseSensitivity(1.50));
                return 0;
            }
            ID_PAD_SPEED_LOW => {
                push_action(GuiAction::SetPadSpeed(crate::input_script::PadSpeed::Low));
                return 0;
            }
            ID_PAD_SPEED_MEDIUM => {
                push_action(GuiAction::SetPadSpeed(crate::input_script::PadSpeed::Medium));
                return 0;
            }
            ID_PAD_SPEED_HIGH => {
                push_action(GuiAction::SetPadSpeed(crate::input_script::PadSpeed::High));
                return 0;
            }
            ID_CTRL_CROSSHAIR_OFF => {
                push_action(GuiAction::SetCrosshair(crate::mcd212::CrosshairMode::Off));
                return 0;
            }
            ID_CTRL_CROSSHAIR_AUTO => {
                push_action(GuiAction::SetCrosshair(crate::mcd212::CrosshairMode::Auto));
                return 0;
            }
            ID_CTRL_CROSSHAIR_ALWAYS => {
                push_action(GuiAction::SetCrosshair(crate::mcd212::CrosshairMode::Always));
                return 0;
            }
            ID_CONTROLS_EDIT_INI => {
                let _ = std::process::Command::new("notepad.exe").arg("opencdi_controls.ini").spawn();
                push_action(GuiAction::SetProfile(InputProfile::Custom));
                return 0;
            }
            ID_CONTROLS_RELOAD_INI => {
                push_action(GuiAction::ReloadControls);
                return 0;
            }
            ID_CONTROLS_INFO => {
                modal(hwnd, || show_controls_dialog(hwnd));
                return 0;
            }
            ID_CONTROLS_RELEASE_MOUSE => {
                push_action(GuiAction::ToggleReleaseMouse);
                return 0;
            }
            ID_AUDIO_MUTE => {
                push_action(GuiAction::ToggleMute);
                return 0;
            }
            ID_AUDIO_VOL_UP => {
                push_action(GuiAction::VolumeUp);
                return 0;
            }
            ID_AUDIO_VOL_DOWN => {
                push_action(GuiAction::VolumeDown);
                return 0;
            }
            ID_AUDIO_LATENCY_LOW => {
                push_action(GuiAction::SetAudioLatency(crate::audio::AudioLatency::Low));
                return 0;
            }
            ID_AUDIO_LATENCY_NORMAL => {
                push_action(GuiAction::SetAudioLatency(crate::audio::AudioLatency::Normal));
                return 0;
            }
            ID_AUDIO_LATENCY_HIGH => {
                push_action(GuiAction::SetAudioLatency(crate::audio::AudioLatency::High));
                return 0;
            }
            ID_AUDIO_LATENCY_SAFE => {
                push_action(GuiAction::SetAudioLatency(crate::audio::AudioLatency::Safe));
                return 0;
            }
            id if (ID_GAMEPAD_BTN1_BASE..ID_GAMEPAD_BTN1_BASE + GamepadButton::ALL.len()).contains(&id) => {
                push_action(GuiAction::SetGamepadButton(GamepadAction::Btn1, GamepadButton::ALL[id - ID_GAMEPAD_BTN1_BASE]));
                return 0;
            }
            id if (ID_GAMEPAD_BTN2_BASE..ID_GAMEPAD_BTN2_BASE + GamepadButton::ALL.len()).contains(&id) => {
                push_action(GuiAction::SetGamepadButton(GamepadAction::Btn2, GamepadButton::ALL[id - ID_GAMEPAD_BTN2_BASE]));
                return 0;
            }
            id if (ID_GAMEPAD_BTN12_BASE..ID_GAMEPAD_BTN12_BASE + GamepadButton::ALL.len()).contains(&id) => {
                push_action(GuiAction::SetGamepadButton(GamepadAction::Btn12, GamepadButton::ALL[id - ID_GAMEPAD_BTN12_BASE]));
                return 0;
            }
            id if (ID_GAMEPAD_SPEED_BASE..ID_GAMEPAD_SPEED_BASE + GamepadButton::ALL.len()).contains(&id) => {
                push_action(GuiAction::SetGamepadButton(GamepadAction::SpeedSwitch, GamepadButton::ALL[id - ID_GAMEPAD_SPEED_BASE]));
                return 0;
            }
            ID_VIDEO_FULLSCREEN => {
                push_action(GuiAction::ToggleFullscreen);
                return 0;
            }
            ID_VIDEO_EXCLUSIVE_FULLSCREEN => {
                push_action(GuiAction::ToggleExclusiveFullscreen);
                return 0;
            }
            ID_VIDEO_DEINTERLACE => {
                push_action(GuiAction::ToggleDeinterlace);
                return 0;
            }
            ID_VIDEO_SCALE_FIT_WINDOW => {
                push_action(GuiAction::SetScaleMode(ScaleMode::FitWindow));
                return 0;
            }
            ID_VIDEO_SCALE_FIT_HEIGHT => {
                push_action(GuiAction::SetScaleMode(ScaleMode::FitHeight));
                return 0;
            }
            ID_VIDEO_SCALE_INTEGER => {
                push_action(GuiAction::SetScaleMode(ScaleMode::Integer));
                return 0;
            }
            ID_VIDEO_SCANLINES_OFF => {
                push_action(GuiAction::SetScanlines(ScanlinesMode::Off));
                return 0;
            }
            ID_VIDEO_SCANLINES_LIGHT => {
                push_action(GuiAction::SetScanlines(ScanlinesMode::Light));
                return 0;
            }
            ID_VIDEO_SCANLINES_MEDIUM => {
                push_action(GuiAction::SetScanlines(ScanlinesMode::Medium));
                return 0;
            }
            ID_VIDEO_SCANLINES_STRONG => {
                push_action(GuiAction::SetScanlines(ScanlinesMode::Strong));
                return 0;
            }
            ID_VIDEO_SCREENSHOT => {
                push_action(GuiAction::TakeScreenshot);
                return 0;
            }
            ID_VIDEO_PAL => {
                push_action(GuiAction::SetVideoMode(crate::mcd212::VideoMode::Pal));
                return 0;
            }
            ID_VIDEO_NTSC => {
                push_action(GuiAction::SetVideoMode(crate::mcd212::VideoMode::Ntsc));
                return 0;
            }
            ID_EMU_WAITSTATES => {
                push_action(GuiAction::ToggleWaitStates);
                return 0;
            }
            ID_EMU_DVC => {
                push_action(GuiAction::ToggleDvc);
                return 0;
            }
            ID_EMU_AUTO_BOOT => {
                push_action(GuiAction::ToggleAutoBoot);
                return 0;
            }
            ID_HELP_CONTROLS => {
                modal(hwnd, || show_controls_dialog(hwnd));
                return 0;
            }
            ID_FILE_CLEAR_NVRAM => {
                let confirm = unsafe {
                    MessageBoxW(
                        hwnd,
                        to_wide("Are you sure you want to clear console memory (NVRAM)?\n\nAll saved games in NVRAM will be erased and the console will be reset to factory defaults.").as_ptr(),
                        to_wide("OpenCDi - Clear Console Memory").as_ptr(),
                        MB_YESNO | MB_ICONQUESTION,
                    )
                };
                if confirm == IDYES {
                    push_action(GuiAction::ClearNvram);
                }
                return 0;
            }
            ID_HELP_FEEDBACK => {
                open_feedback_url();
                return 0;
            }
            ID_HELP_ABOUT => {
                modal(hwnd, || show_about_dialog(hwnd));
                return 0;
            }
            ID_HELP_CHECK_UPDATES => {
                push_action(GuiAction::CheckForUpdates);
                return 0;
            }
            ID_HELP_AUTO_UPDATE => {
                push_action(GuiAction::ToggleAutoUpdate);
                return 0;
            }
            _ => {}
        }
    }

    unsafe {
        if PREV_WNDPROC != 0 {
            CallWindowProcW(PREV_WNDPROC, hwnd, msg, wparam, lparam)
        } else {
            0
        }
    }
}

// Queue a menu command so its modal dialog runs from the window procedure, outside winit's event handler
pub fn post_menu_command(hwnd: *mut std::ffi::c_void, menu_id: usize) {
    if !hwnd.is_null() {
        unsafe {
            PostMessageW(hwnd, WM_COMMAND, menu_id, 0);
        }
    }
}

pub fn attach_gui_menu(
    hwnd: *mut std::ffi::c_void,
    current_profile: InputProfile,
    current_device_mode: InputDeviceMode,
    current_video_mode: crate::mcd212::VideoMode,
    current_mouse_sensitivity: f32,
    show_menu: bool,
    active_bios_path: &std::path::Path,
    available_bioses: &[(PathBuf, String)],
    dvc_fitted: bool,
) {
    *AVAILABLE_BIOSES.lock().unwrap() = available_bioses.to_vec();
    *ACTIVE_BIOS_PATH.lock().unwrap() = Some(active_bios_path.to_path_buf());
    if hwnd.is_null() {
        return;
    }

    unsafe {
        OWNER_HWND = hwnd;

        let main_menu = CreateMenu();
        if main_menu.is_null() {
            return;
        }
        MENU_HANDLE = main_menu;

        // 1. File Menu
        let file_menu = CreatePopupMenu();
        AppendMenuW(file_menu, MF_STRING, ID_FILE_INSERT, to_wide("Insert Disc Image (Hot-swap)...\tCtrl+I").as_ptr());
        AppendMenuW(file_menu, MF_STRING, ID_FILE_OPEN, to_wide("Open Disc Image && Restart Console...\tCtrl+O").as_ptr());

        // Submenu: Recent Disc Images
        let recent_menu = CreatePopupMenu();
        RECENT_MENU_HANDLE = recent_menu;
        rebuild_recent_menu_items(recent_menu);
        AppendMenuW(file_menu, MF_POPUP, recent_menu as usize, to_wide("Recent Disc Images").as_ptr());

        AppendMenuW(file_menu, MF_STRING, ID_FILE_EJECT, to_wide("Eject Disc").as_ptr());
        AppendMenuW(file_menu, MF_STRING | MF_CHECKED, ID_EMU_AUTO_BOOT, to_wide("Auto-boot Disc from BIOS").as_ptr());

        // Submenu: System BIOS
        AppendMenuW(file_menu, MF_SEPARATOR, 0, std::ptr::null());
        let bios_menu = CreatePopupMenu();
        BIOS_MENU_HANDLE = bios_menu;
        rebuild_bios_menu_items(bios_menu);
        AppendMenuW(file_menu, MF_POPUP, bios_menu as usize, to_wide("System BIOS").as_ptr());

        // Submenu: Digital Video Cartridge (DVC)
        let dvc_menu = CreatePopupMenu();
        DVC_MENU_HANDLE = dvc_menu;
        let dvc_flag = if dvc_fitted { MF_STRING | MF_CHECKED } else { MF_STRING };
        AppendMenuW(dvc_menu, dvc_flag, ID_EMU_DVC, to_wide("Enable Digital Video Cartridge (DVC)").as_ptr());
        AppendMenuW(dvc_menu, MF_STRING, ID_DVC_SELECT, to_wide("Select DVC ROM (vmpega.rom / impega.rom)...").as_ptr());
        AppendMenuW(dvc_menu, MF_STRING, ID_DVC_OPEN_FOLDER, to_wide("Open 'dvc/' / 'bios/' Folder in Explorer...").as_ptr());
        AppendMenuW(file_menu, MF_POPUP, dvc_menu as usize, to_wide("Digital Video Cartridge (DVC)").as_ptr());

        let optical_drives = get_optical_drives();
        if !optical_drives.is_empty() {
            AppendMenuW(file_menu, MF_SEPARATOR, 0, std::ptr::null());
            let drives_submenu = CreatePopupMenu();
            for &letter in &optical_drives {
                let boot_id = ID_PHYSICAL_DRIVE_BOOT_BASE + (letter as usize - 'A' as usize);
                let swap_id = ID_PHYSICAL_DRIVE_SWAP_BASE + (letter as usize - 'A' as usize);

                let single_drive_menu = CreatePopupMenu();
                AppendMenuW(
                    single_drive_menu,
                    MF_STRING,
                    boot_id,
                    to_wide(&format!("Boot Real Disc ({}:) & Restart", letter)).as_ptr(),
                );
                AppendMenuW(
                    single_drive_menu,
                    MF_STRING,
                    swap_id,
                    to_wide(&format!("Hot-swap Real Disc ({}:)", letter)).as_ptr(),
                );

                AppendMenuW(
                    drives_submenu,
                    MF_POPUP,
                    single_drive_menu as usize,
                    to_wide(&format!("Optical Drive ({}:)", letter)).as_ptr(),
                );
            }
            AppendMenuW(file_menu, MF_POPUP, drives_submenu as usize, to_wide("Real Optical CD Drives").as_ptr());
        }

        AppendMenuW(file_menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(file_menu, MF_STRING, ID_STATE_QUICK_SAVE, to_wide("Quick Save State (Current Slot)\tF2").as_ptr());
        AppendMenuW(file_menu, MF_STRING, ID_STATE_QUICK_LOAD, to_wide("Quick Load State (Current Slot)\tF4").as_ptr());

        let save_state_menu = CreatePopupMenu();
        let load_state_menu = CreatePopupMenu();
        for slot in 1..=5 {
            let label = format!("Slot &{}", slot);
            AppendMenuW(save_state_menu, MF_STRING, ID_STATE_SAVE_BASE + (slot - 1), to_wide(&label).as_ptr());
            AppendMenuW(load_state_menu, MF_STRING, ID_STATE_LOAD_BASE + (slot - 1), to_wide(&label).as_ptr());
        }
        AppendMenuW(file_menu, MF_POPUP, save_state_menu as usize, to_wide("Save State to Slot").as_ptr());
        AppendMenuW(file_menu, MF_POPUP, load_state_menu as usize, to_wide("Load State from Slot").as_ptr());

        AppendMenuW(file_menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(file_menu, MF_STRING, ID_FILE_CLEAR_NVRAM, to_wide("Clear Console Memory (Reset NVRAM)...").as_ptr());
        AppendMenuW(file_menu, MF_STRING, ID_FILE_RESET, to_wide("Restart Console (Reset)\tF5 / H").as_ptr());
        AppendMenuW(file_menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(file_menu, MF_STRING, ID_FILE_EXIT, to_wide("Exit\tEsc").as_ptr());
        AppendMenuW(main_menu, MF_POPUP, file_menu as usize, to_wide("File").as_ptr());

        // 2. Controls Menu
        let controls_menu = CreatePopupMenu();

        let device_menu = CreatePopupMenu();
        AppendMenuW(device_menu, MF_STRING, ID_INPUT_DEVICE_GAMEPAD, to_wide("CD-i Gamepad (USB Controller / Keyboard)\tF9").as_ptr());
        AppendMenuW(device_menu, MF_STRING, ID_INPUT_DEVICE_MOUSE, to_wide("Philips CD-i Mouse (Host Cursor)\tF9").as_ptr());
        AppendMenuW(controls_menu, MF_POPUP, device_menu as usize, to_wide("Input Device (Exclusive)").as_ptr());

        let crosshair_menu = CreatePopupMenu();
        AppendMenuW(crosshair_menu, MF_STRING | MF_CHECKED, ID_CTRL_CROSSHAIR_OFF, to_wide("Off\tF3").as_ptr());
        AppendMenuW(crosshair_menu, MF_STRING, ID_CTRL_CROSSHAIR_AUTO, to_wide("Auto (When Game Hides Cursor)\tF3").as_ptr());
        AppendMenuW(crosshair_menu, MF_STRING, ID_CTRL_CROSSHAIR_ALWAYS, to_wide("Always Visible\tF3").as_ptr());
        AppendMenuW(controls_menu, MF_POPUP, crosshair_menu as usize, to_wide("Lightgun Crosshair (F3)").as_ptr());

        let sens_menu = CreatePopupMenu();
        AppendMenuW(sens_menu, MF_STRING, ID_MOUSE_SENS_25, to_wide("Very Low (25%)").as_ptr());
        AppendMenuW(sens_menu, MF_STRING, ID_MOUSE_SENS_50, to_wide("Low (50% - Recommended)").as_ptr());
        AppendMenuW(sens_menu, MF_STRING, ID_MOUSE_SENS_75, to_wide("Medium (75%)").as_ptr());
        AppendMenuW(sens_menu, MF_STRING, ID_MOUSE_SENS_100, to_wide("Normal (100% Raw)").as_ptr());
        AppendMenuW(sens_menu, MF_STRING, ID_MOUSE_SENS_150, to_wide("High (150%)").as_ptr());
        AppendMenuW(controls_menu, MF_POPUP, sens_menu as usize, to_wide("Mouse Sensitivity").as_ptr());

        let pad_speed_menu = CreatePopupMenu();
        AppendMenuW(pad_speed_menu, MF_STRING, ID_PAD_SPEED_LOW, to_wide("Speed 1/3 — Slow (Precise)\tTab / L1").as_ptr());
        AppendMenuW(pad_speed_menu, MF_STRING | MF_CHECKED, ID_PAD_SPEED_MEDIUM, to_wide("Speed 2/3 — Medium (Default)\tTab / L1").as_ptr());
        AppendMenuW(pad_speed_menu, MF_STRING, ID_PAD_SPEED_HIGH, to_wide("Speed 3/3 — Fast\tTab / L1").as_ptr());
        AppendMenuW(controls_menu, MF_POPUP, pad_speed_menu as usize, to_wide("CD-i Gamepad Speed (22ER9021)").as_ptr());

        let pad_map_menu = CreatePopupMenu();
        for (title, base) in [
            ("CD-i Button 1", ID_GAMEPAD_BTN1_BASE),
            ("CD-i Button 2", ID_GAMEPAD_BTN2_BASE),
            ("CD-i Button 1+2 (Combined)", ID_GAMEPAD_BTN12_BASE),
            ("CD-i Pad Speed Switch (1/2/3)", ID_GAMEPAD_SPEED_BASE),
        ] {
            let sub = CreatePopupMenu();
            for (i, &btn) in GamepadButton::ALL.iter().enumerate() {
                AppendMenuW(sub, MF_STRING, base + i, to_wide(btn.label()).as_ptr());
            }
            AppendMenuW(pad_map_menu, MF_POPUP, sub as usize, to_wide(title).as_ptr());
        }
        AppendMenuW(controls_menu, MF_POPUP, pad_map_menu as usize, to_wide("Gamepad Button Mapping").as_ptr());
        AppendMenuW(controls_menu, MF_SEPARATOR, 0, std::ptr::null());

        AppendMenuW(controls_menu, MF_STRING, ID_PROFILE_STANDARD, to_wide("Key Profile: Standard (Arrow Keys + Z / X)").as_ptr());
        AppendMenuW(controls_menu, MF_STRING, ID_PROFILE_WASD, to_wide("Key Profile: WASD + J / K (PC Style)").as_ptr());
        AppendMenuW(controls_menu, MF_STRING, ID_PROFILE_NUMPAD, to_wide("Key Profile: Numpad (8 4 6 2 + 1 / 0)").as_ptr());
        AppendMenuW(controls_menu, MF_STRING, ID_PROFILE_CUSTOM, to_wide("Key Profile: Custom (opencdi_controls.ini)").as_ptr());
        AppendMenuW(controls_menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(controls_menu, MF_STRING, ID_CONTROLS_EDIT_INI, to_wide("Edit Controls in Notepad...").as_ptr());
        AppendMenuW(controls_menu, MF_STRING, ID_CONTROLS_RELOAD_INI, to_wide("Reload Controls from INI").as_ptr());
        AppendMenuW(controls_menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(controls_menu, MF_STRING, ID_CONTROLS_RELEASE_MOUSE, to_wide("Release / Capture Mouse\tMiddle Click").as_ptr());
        AppendMenuW(controls_menu, MF_STRING, ID_CONTROLS_INFO, to_wide("View Controls Configuration...").as_ptr());
        AppendMenuW(main_menu, MF_POPUP, controls_menu as usize, to_wide("Controls").as_ptr());

        // 3. Audio Menu
        let audio_menu = CreatePopupMenu();
        AppendMenuW(audio_menu, MF_STRING, ID_AUDIO_MUTE, to_wide("Mute / Unmute Audio\tM").as_ptr());
        AppendMenuW(audio_menu, MF_STRING, ID_AUDIO_VOL_UP, to_wide("Volume Up (+)\t+").as_ptr());
        AppendMenuW(audio_menu, MF_STRING, ID_AUDIO_VOL_DOWN, to_wide("Volume Down (-)\t-").as_ptr());
        AppendMenuW(audio_menu, MF_SEPARATOR, 0, std::ptr::null());
        let latency_menu = CreatePopupMenu();
        AppendMenuW(latency_menu, MF_STRING, ID_AUDIO_LATENCY_LOW, to_wide("Low (~32 ms — Tightest SFX)").as_ptr());
        AppendMenuW(latency_menu, MF_STRING | MF_CHECKED, ID_AUDIO_LATENCY_NORMAL, to_wide("Normal (~46 ms — Default)").as_ptr());
        AppendMenuW(latency_menu, MF_STRING, ID_AUDIO_LATENCY_HIGH, to_wide("High (~93 ms)").as_ptr());
        AppendMenuW(latency_menu, MF_STRING, ID_AUDIO_LATENCY_SAFE, to_wide("Safe (~186 ms — Maximum Buffer)").as_ptr());
        AppendMenuW(audio_menu, MF_POPUP, latency_menu as usize, to_wide("Audio Latency (Buffer)").as_ptr());
        AppendMenuW(main_menu, MF_POPUP, audio_menu as usize, to_wide("Audio").as_ptr());

        // 4. Video Menu
        let video_menu = CreatePopupMenu();
        AppendMenuW(video_menu, MF_STRING, ID_VIDEO_FULLSCREEN, to_wide("Fullscreen\tF11 / Alt+Enter").as_ptr());
        AppendMenuW(video_menu, MF_STRING, ID_VIDEO_EXCLUSIVE_FULLSCREEN, to_wide("Exclusive Fullscreen (Lower Latency)").as_ptr());
        AppendMenuW(video_menu, MF_STRING, ID_VIDEO_DEINTERLACE, to_wide("De-interlacing (Motion-Adaptive FMV)").as_ptr());
        let scanlines_menu = CreatePopupMenu();
        AppendMenuW(scanlines_menu, MF_STRING | MF_CHECKED, ID_VIDEO_SCANLINES_OFF, to_wide(ScanlinesMode::Off.label()).as_ptr());
        AppendMenuW(scanlines_menu, MF_STRING, ID_VIDEO_SCANLINES_LIGHT, to_wide(ScanlinesMode::Light.label()).as_ptr());
        AppendMenuW(scanlines_menu, MF_STRING, ID_VIDEO_SCANLINES_MEDIUM, to_wide(ScanlinesMode::Medium.label()).as_ptr());
        AppendMenuW(scanlines_menu, MF_STRING, ID_VIDEO_SCANLINES_STRONG, to_wide(ScanlinesMode::Strong.label()).as_ptr());
        AppendMenuW(video_menu, MF_POPUP, scanlines_menu as usize, to_wide("CRT Scanlines").as_ptr());
        let scale_menu = CreatePopupMenu();
        AppendMenuW(scale_menu, MF_STRING | MF_CHECKED, ID_VIDEO_SCALE_FIT_WINDOW, to_wide(ScaleMode::FitWindow.label()).as_ptr());
        AppendMenuW(scale_menu, MF_STRING, ID_VIDEO_SCALE_FIT_HEIGHT, to_wide(ScaleMode::FitHeight.label()).as_ptr());
        AppendMenuW(scale_menu, MF_STRING, ID_VIDEO_SCALE_INTEGER, to_wide(ScaleMode::Integer.label()).as_ptr());
        AppendMenuW(video_menu, MF_POPUP, scale_menu as usize, to_wide("Display Scaling").as_ptr());
        AppendMenuW(video_menu, MF_STRING, ID_VIDEO_SCREENSHOT, to_wide("Save Screenshot (PNG)\tF12").as_ptr());
        AppendMenuW(video_menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(video_menu, MF_STRING, ID_VIDEO_PAL, to_wide("PAL (50 Hz) [CD-i 220 Standard]").as_ptr());
        AppendMenuW(video_menu, MF_STRING, ID_VIDEO_NTSC, to_wide("NTSC (60 Hz)").as_ptr());
        AppendMenuW(video_menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(video_menu, MF_STRING | MF_CHECKED, ID_EMU_WAITSTATES, to_wide("Authentic Hardware Speed (Wait-States)").as_ptr());
        AppendMenuW(video_menu, MF_STRING | MF_CHECKED, ID_EMU_DVC, to_wide("Digital Video Cartridge (DVC) [vmpega.rom]").as_ptr());
        AppendMenuW(main_menu, MF_POPUP, video_menu as usize, to_wide("Video").as_ptr());

        // 5. Help Menu
        let help_menu = CreatePopupMenu();
        AppendMenuW(help_menu, MF_STRING, ID_HELP_CONTROLS, to_wide("Controls Guide...").as_ptr());
        AppendMenuW(help_menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(help_menu, MF_STRING, ID_HELP_CHECK_UPDATES, to_wide("Check for Updates...").as_ptr());
        AppendMenuW(help_menu, MF_STRING | MF_CHECKED, ID_HELP_AUTO_UPDATE, to_wide("Auto-Update on Startup").as_ptr());
        AppendMenuW(help_menu, MF_SEPARATOR, 0, std::ptr::null());
        AppendMenuW(help_menu, MF_STRING, ID_HELP_ABOUT, to_wide("About OpenCDi...").as_ptr());
        AppendMenuW(main_menu, MF_POPUP, help_menu as usize, to_wide("Help").as_ptr());

        // 6. Prominent Top-Level Send Feedback Button
        AppendMenuW(main_menu, MF_STRING, ID_HELP_FEEDBACK, to_wide("Send Feedback (F1)").as_ptr());

        if show_menu {
            SetMenu(hwnd, main_menu);
            DrawMenuBar(hwnd);
        } else {
            SetMenu(hwnd, std::ptr::null_mut());
        }
        set_window_icon(hwnd);

        update_input_device_menu(current_device_mode);
        update_profile_menu(current_profile);
        update_video_menu(current_video_mode);
        update_mouse_sensitivity_menu(current_mouse_sensitivity);

        // Subclass window procedure
        let prev = SetWindowLongPtrW(hwnd, GWLP_WNDPROC, custom_wndproc as *const () as usize as isize);
        PREV_WNDPROC = prev;
        info!("Win32 Native Menu attached (visible={}) and window subclassed successfully.", show_menu);
    }
}

pub fn set_menu_visible(hwnd: *mut std::ffi::c_void, visible: bool) {
    if hwnd.is_null() {
        return;
    }
    unsafe {
        if visible {
            if !MENU_HANDLE.is_null() {
                SetMenu(hwnd, MENU_HANDLE);
            }
        } else {
            SetMenu(hwnd, std::ptr::null_mut());
        }
        DrawMenuBar(hwnd);
    }
}

pub fn open_file_dialog(owner: *mut std::ffi::c_void) -> Option<PathBuf> {
    let mut file_buf = [0u16; 1024];

    // Filter string: "CD-i Disc Images (*.chd, *.iso, *.bin, *.cue)\0*.chd;*.iso;*.bin;*.cue\0All Files (*.*)\0*.*\0\0"
    let mut filter: Vec<u16> = Vec::new();
    filter.extend(OsStr::new("CD-i Disc Images (*.chd;*.iso;*.bin;*.cue)").encode_wide());
    filter.push(0);
    filter.extend(OsStr::new("*.chd;*.iso;*.bin;*.cue").encode_wide());
    filter.push(0);
    filter.extend(OsStr::new("All Files (*.*)").encode_wide());
    filter.push(0);
    filter.extend(OsStr::new("*.*").encode_wide());
    filter.push(0);
    filter.push(0);

    let title = to_wide("Select CD-i Disc Image (CHD / ISO / BIN / CUE)");

    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = owner;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = file_buf.as_mut_ptr();
    ofn.nMaxFile = file_buf.len() as u32;
    ofn.lpstrTitle = title.as_ptr();
    ofn.Flags = 0x00000800 | 0x00001000 | 0x00000004 | 0x00000008; // OFN_PATHMUSTEXIST | OFN_FILEMUSTEXIST | OFN_HIDEREADONLY | OFN_NOCHANGEDIR

    unsafe {
        if GetOpenFileNameW(&mut ofn) != 0 {
            let len = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
            let os_string = OsString::from_wide(&file_buf[..len]);
            Some(PathBuf::from(os_string))
        } else {
            None
        }
    }
}

pub fn show_controls_dialog(owner: *mut std::ffi::c_void) {
    let text = to_wide(
        "OpenCDi - Philips CD-i Controls Configuration\n\
        =================================================\n\n\
        Quick control profiles available under the 'Controls' menu:\n\n\
        1. STANDARD PROFILE (Default):\n\
           • Directional Movement / D-Pad: Arrow Keys\n\
           • Button 1 (Action / Confirm): [Z]\n\
           • Button 2 (Jump / Action 2): [X]\n\
           • Button 1+2 (Combined / Button 3): [C]\n\n\
        2. WASD PROFILE (PC Style):\n\
           • Movement: [W] [A] [S] [D]\n\
           • Button 1: [J]  |  Button 2: [K]  |  Button 1+2: [U]\n\n\
        3. NUMPAD PROFILE:\n\
           • Movement: [8] [4] [6] [2]\n\
           • Button 1: [1]  |  Button 2: [0]  |  Button 1+2: [3]\n\n\
        4. CUSTOM PROFILE:\n\
           • Configurable via 'Controls -> Edit Controls in Notepad...'\n\
           • Map any key (up/down/left/right/btn1/btn2/btn12) or gamepad button in opencdi_controls.ini\n\n\
        MOUSE & TOUCH:\n\
           • Move host mouse to move the on-screen pointer or cursor.\n\
           • Left Click = Button 1 (also locks / captures mouse if released).\n\
           • Right Click = Button 2\n\
           • Middle Click: Lock / release host mouse cursor to/from the window.\n\
           • Controls -> Mouse Sensitivity: adjust speed multiplier (25% - 150%).\n\n\
        LIGHTGUN GAMES (MAD DOG MCCREE / MAD DOG II):\n\
           • Select Mouse mode (F9) and press F3 to cycle the Lightgun Crosshair overlay (Off / Auto / Always).\n\
           • When calibrating a Lightgun ('GUN' controller), shoot the 4 targets in order:\n\
             Bottom-Right -> Top-Left -> Bottom-Right -> Top-Left.\n\n\
        USB GAMEPAD / XBOX / PLAYSTATION (Remappable via Controls -> Gamepad Button Mapping):\n\
           • D-Pad or Left Analog Stick = Movement\n\
           • Default Button 1 = A / Cross (South)\n\
           • Default Button 2 = B / Circle (East)\n\
           • Default Button 1+2 (Combined) = X / Square (West)\n\
           • Default Pad Speed Switch = L1 / LB (cycles 3-level CD-i Gamepad speed)\n\n\
        KEYBOARD SHORTCUTS:\n\
           • F11 or Alt+Enter: Fullscreen (Borderless default, Exclusive optional in Video menu)\n\
           • F3: Cycle Lightgun Crosshair overlay (Off / Auto / Always)\n\
           • Tab: Cycle 3-Level CD-i Gamepad Speed (1 Slow / 2 Medium / 3 Fast)\n\
           • F5 or H: Restart console (Reset)\n\
           • F2 / F4: Quick Save / Quick Load state (current slot)\n\
           • F6 / F7: Previous / Next save state slot (0 - 999)\n\
           • F9: Switch Active Input Device (Gamepad <-> Mouse)\n\
           • P: Pause  |  Space (hold): Fast-forward\n\
           • F8: Screenshot (BMP)  |  F12: Screenshot (PNG)\n\
           • Ctrl+I: Insert disc  |  Ctrl+O: Open disc image and restart\n\
           • M: Mute / Unmute audio  |  + / - : Adjust volume\n\
           • L: Video levels studio (black 16) / full (black 0)\n\
           • Esc: Quit"
    );
    let title = to_wide("OpenCDi - Controls & Key Mapping Guide");
    unsafe {
        MessageBoxW(owner, text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONINFORMATION);
    }
}

// Warning box for a disc image or drive that failed to load
pub fn show_disc_error(owner: *mut std::ffi::c_void, text: &str) {
    let text = to_wide(text);
    let title = to_wide("OpenCDi - Errore Lettura Disco");
    modal(owner, || unsafe {
        MessageBoxW(owner, text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONWARNING);
    });
}

pub fn show_about_dialog(owner: *mut std::ffi::c_void) {
    let text = to_wide(
        "OpenCDi - Philips CD-i Emulator\n\
        Version: 0.4.6 (High Performance Edition)\n\
        GitHub: https://github.com/sigsantilio/opencdi\n\n\
        Project Lead & Maintainer:\n\
        • Gianluca \"sigsantilio\"\n\n\
        Core Contributors:\n\
        • ArnoldDeRuiter (Libretro core, Mono-IV, Savestates, macOS standalone)\n\
        • whatever-industries (macOS app, motion-adaptive de-interlacer, CD-i hardware research)\n\
        • OpenCDi Community & Testers\n\n\
        Built with Rust, winit, Win32 OpenGL & softbuffer\n\n\
        Key Emulation Features:\n\
        • Philips SCC68070 Microprocessor & OS-9 CD-RTOS kernel\n\
        • Philips MCD-212 Video Display Controller (Planes A & B, ICA/DCA display lists)\n\
        • CDIC CD-i Controller & ADPCM Audio Decoder (Levels A, B, C stereo/mono)\n\
        • Motorola 68HC05 Slave Microcontroller (HLE keyboard, mouse, RTC, NVRAM)\n\
        • Digital Video Cartridge (DVC / MPEG-1) for Full Motion Video titles\n\
        • Win32 GUI menu with disc hot-swapping and configurable controls\n\
        • Direct USB gamepad (XInput / DirectInput) and precise mouse capture\n\n\
        Special Thanks & Acknowledgements:\n\
        • whatever-industries (E-Di emulator: MIT motion-adaptive de-interlacer & CD-i hardware research)\n\
        • The MAME Team (BSD-3-Clause CD-i drivers: cdi, mcd212, cdicdic, scc68070)\n\
        • The CDi_MiSTer project (ash2020) for FPGA hardware research\n\
        • The CD-i preservation community"
    );
    let title = to_wide("About OpenCDi");
    unsafe {
        MessageBoxW(owner, text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONINFORMATION);
    }
}

pub fn open_feedback_url() {
    unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            to_wide("open").as_ptr(),
            to_wide("https://cdi-tester-feedback.pages.dev/").as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        );
    }
}

pub fn show_nvram_cleared_dialog(owner: *mut std::ffi::c_void) {
    let text = to_wide(
        "Console memory (NVRAM) has been cleared successfully.\n\n\
        All saved games and preferences have been reset to factory defaults.\n\
        The console has been restarted."
    );
    let title = to_wide("OpenCDi - Memory Cleared");
    unsafe {
        MessageBoxW(owner, text.as_ptr(), title.as_ptr(), MB_OK | MB_ICONINFORMATION);
    }
}

pub fn open_bios_dialog(owner: *mut std::ffi::c_void) -> Option<PathBuf> {
    let mut file_buf = [0u16; 1024];
    let mut filter: Vec<u16> = Vec::new();
    filter.extend(OsStr::new("CD-i BIOS Images (*.rom;*.bin;*.zip)").encode_wide());
    filter.push(0);
    filter.extend(OsStr::new("*.rom;*.bin;*.zip").encode_wide());
    filter.push(0);
    filter.extend(OsStr::new("All Files (*.*)").encode_wide());
    filter.push(0);
    filter.extend(OsStr::new("*.*").encode_wide());
    filter.push(0);
    filter.push(0);

    let title = to_wide("Select Philips CD-i System BIOS ROM or ZIP");
    let init_dir = if std::path::Path::new("bios").is_dir() {
        Some(to_wide("bios"))
    } else {
        None
    };

    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = owner;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = file_buf.as_mut_ptr();
    ofn.nMaxFile = file_buf.len() as u32;
    ofn.lpstrTitle = title.as_ptr();
    if let Some(ref d) = init_dir {
        ofn.lpstrInitialDir = d.as_ptr();
    }
    ofn.Flags = 0x00000800 | 0x00001000 | 0x00000004 | 0x00000008;

    unsafe {
        if GetOpenFileNameW(&mut ofn) != 0 {
            let len = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
            let os_string = OsString::from_wide(&file_buf[..len]);
            Some(PathBuf::from(os_string))
        } else {
            None
        }
    }
}

pub fn open_dvc_dialog(owner: *mut std::ffi::c_void) -> Option<PathBuf> {
    let mut file_buf = [0u16; 1024];
    let mut filter: Vec<u16> = Vec::new();
    filter.extend(OsStr::new("CD-i Digital Video Cartridge ROM (*.rom;*.bin;*.zip)").encode_wide());
    filter.push(0);
    filter.extend(OsStr::new("*.rom;*.bin;*.zip").encode_wide());
    filter.push(0);
    filter.extend(OsStr::new("All Files (*.*)").encode_wide());
    filter.push(0);
    filter.extend(OsStr::new("*.*").encode_wide());
    filter.push(0);
    filter.push(0);

    let title = to_wide("Select Digital Video Cartridge (DVC) ROM (vmpega.rom / impega.rom)");
    let init_dir = if std::path::Path::new("dvc").is_dir() {
        Some(to_wide("dvc"))
    } else if std::path::Path::new("bios").is_dir() {
        Some(to_wide("bios"))
    } else {
        None
    };

    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.hwndOwner = owner;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = file_buf.as_mut_ptr();
    ofn.nMaxFile = file_buf.len() as u32;
    ofn.lpstrTitle = title.as_ptr();
    if let Some(ref d) = init_dir {
        ofn.lpstrInitialDir = d.as_ptr();
    }
    ofn.Flags = 0x00000800 | 0x00001000 | 0x00000004 | 0x00000008;

    unsafe {
        if GetOpenFileNameW(&mut ofn) != 0 {
            let len = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
            let os_string = OsString::from_wide(&file_buf[..len]);
            Some(PathBuf::from(os_string))
        } else {
            None
        }
    }
}

pub fn open_folder(path: &std::path::Path) {
    if !path.exists() {
        let _ = std::fs::create_dir_all(path);
    }
    let path_str = path.to_string_lossy().to_string();
    let _ = std::process::Command::new("explorer.exe").arg(&path_str).spawn();
}

pub fn show_bios_info(
    owner: *mut std::ffi::c_void,
    bios_path: &std::path::Path,
    report: Option<&crate::bios::Report>,
    board: crate::bus::BoardKind,
    dvc_active: bool,
    dvc_path: Option<&std::path::Path>,
) {
    let model_name = report.and_then(|r| r.known.map(|k| k.model)).unwrap_or("Unknown Philips CD-i System");
    let sha1 = report.map(|r| r.sha1.as_str()).unwrap_or("N/A");
    let status = report.map(|r| format!("{:?}", r.status)).unwrap_or_else(|| "Unknown".into());
    let note = report.and_then(|r| r.known.map(|k| k.note)).unwrap_or("");
    let board_str = match board {
        crate::bus::BoardKind::Mono1 => "Mono-I (CD-i 205, 210, 220, 200)",
        crate::bus::BoardKind::Mono4 => "Mono-IV (CD-i 450, 490, 910)",
    };
    let dvc_str = if dvc_active {
        format!("Fitted & Active ({})", dvc_path.map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|| "Default cartridge".into()))
    } else {
        "Disabled / Not present".to_string()
    };

    let text = format!(
        "OpenCDi - System BIOS & Hardware Information\n        =================================================\n\n        • Model: {}\n        • Architecture Board: {}\n        • Active File: {}\n        • Integrity Status: {}\n        • SHA-1 (CPU word order): {}\n        • Digital Video Cartridge (DVC): {}\n        {}\n        You can switch to another BIOS at any time via 'System BIOS -> Select Other BIOS ROM or ZIP' (Ctrl+B).",
        model_name,
        board_str,
        bios_path.display(),
        status,
        sha1,
        dvc_str,
        if note.is_empty() { String::new() } else { format!("• Note: {}\n", note) },
    );

    unsafe {
        MessageBoxW(
            owner,
            to_wide(&text).as_ptr(),
            to_wide("OpenCDi - System BIOS Information").as_ptr(),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}
