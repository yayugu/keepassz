//! Windows system tray backend using native Win32 `Shell_NotifyIconW`.
//!
//! Runs a dedicated hidden top-level Win32 message window on a background thread so:
//! - Left-clicking the tray icon immediately emits [`TrayEvent::Activate`].
//! - Right-clicking shows a native context menu (`Open KeePassZ` / `Quit KeePassZ`).
//! - `TaskbarCreated` restores the tray icon automatically if `explorer.exe` restarts.
//! - `WM_SETTINGCHANGE` refreshes the Color or Monochrome light/dark icon live.

use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use keepassz_core::{TrayIconStyle, TrayIconTheme};
use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CREATESTRUCTW, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW,
    DefWindowProcW, DestroyIcon, DestroyMenu, DestroyWindow, DispatchMessageW, GWLP_USERDATA,
    GetCursorPos, GetMessageW, GetSystemMetrics, GetWindowLongPtrW, HICON, IMAGE_ICON,
    LR_DEFAULTCOLOR, LR_SHARED, LoadImageW, MF_SEPARATOR, MF_STRING, MSG, PostMessageW,
    PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SM_CXSMICON, SM_CYSMICON,
    SetForegroundWindow, SetMenuDefaultItem, SetWindowLongPtrW, TPM_BOTTOMALIGN, TPM_LEFTALIGN,
    TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage, WM_APP,
    WM_CONTEXTMENU, WM_CREATE, WM_DESTROY, WM_LBUTTONUP, WM_NCCREATE, WM_NULL, WM_RBUTTONUP,
    WM_SETTINGCHANGE, WNDCLASSW, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
};
use windows::core::{PCWSTR, w};

use super::TrayEvent;
use super::icon;
use crate::app_icon;

const TRAY_ICON_ID: u32 = 1;
const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
const WM_TRAY_SHUTDOWN: u32 = WM_APP + 2;
const WM_TRAY_UPDATE_ICON: u32 = WM_APP + 3;

const CMD_OPEN: usize = 1001;
const CMD_QUIT: usize = 1002;

const WINDOW_CLASS_NAME: PCWSTR = w!("KeePassZTrayMessageWindow");

struct TrayWindowState {
    tx: async_channel::Sender<TrayEvent>,
    appearance: Arc<Mutex<(TrayIconStyle, TrayIconTheme)>>,
    taskbar_created_msg: u32,
    icon_added: bool,
    /// Dynamic `HICON` created via `CreateIconFromResourceEx` (for Monochrome mode); must be
    /// freed with `DestroyIcon` after replacing or removing from the tray.
    owned_hicon: Option<HICON>,
}

pub struct PlatformTray {
    hwnd_raw: Arc<AtomicIsize>,
    appearance: Arc<Mutex<(TrayIconStyle, TrayIconTheme)>>,
    thread: Option<JoinHandle<()>>,
}

impl PlatformTray {
    pub fn start(
        style: TrayIconStyle,
        theme: TrayIconTheme,
        tx: async_channel::Sender<TrayEvent>,
    ) -> Self {
        let hwnd_raw = Arc::new(AtomicIsize::new(0));
        let appearance = Arc::new(Mutex::new((style, theme)));
        let hwnd_bg = Arc::clone(&hwnd_raw);
        let appearance_bg = Arc::clone(&appearance);

        let thread = std::thread::Builder::new()
            .name("keepassz-win-tray".into())
            .spawn(move || run_tray_loop(tx, hwnd_bg, appearance_bg))
            .ok();

        Self {
            hwnd_raw,
            appearance,
            thread,
        }
    }

    pub fn set_icon_appearance(&self, style: TrayIconStyle, theme: TrayIconTheme) {
        if let Ok(mut guard) = self.appearance.lock() {
            *guard = (style, theme);
        }
        let raw = self.hwnd_raw.load(Ordering::SeqCst);
        if raw != 0 {
            let hwnd = HWND(raw as *mut c_void);
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_TRAY_UPDATE_ICON, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn refresh_labels(&self) {
        // Context menu is rebuilt fresh on each right-click using the active locale.
    }

    pub fn shutdown(&mut self) {
        let raw = self.hwnd_raw.swap(0, Ordering::SeqCst);
        if raw != 0 {
            let hwnd = HWND(raw as *mut c_void);
            unsafe {
                let _ = PostMessageW(Some(hwnd), WM_TRAY_SHUTDOWN, WPARAM(0), LPARAM(0));
            }
        }
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

fn run_tray_loop(
    tx: async_channel::Sender<TrayEvent>,
    hwnd_slot: Arc<AtomicIsize>,
    appearance: Arc<Mutex<(TrayIconStyle, TrayIconTheme)>>,
) {
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            let _ = tx.try_send(TrayEvent::AvailabilityChanged(false));
            return;
        };
        let hinstance: HINSTANCE = module.into();

        let wc = WNDCLASSW {
            lpfnWndProc: Some(tray_wnd_proc),
            hInstance: hinstance,
            lpszClassName: WINDOW_CLASS_NAME,
            ..Default::default()
        };
        let _ = RegisterClassW(&wc);

        let taskbar_created_msg = RegisterWindowMessageW(w!("TaskbarCreated"));
        let state = Box::new(TrayWindowState {
            tx: tx.clone(),
            appearance,
            taskbar_created_msg,
            icon_added: false,
            owned_hicon: None,
        });
        let state_ptr = Box::into_raw(state);

        // Hidden top-level window (not HWND_MESSAGE) so we receive the `TaskbarCreated`
        // broadcast after `explorer.exe` restarts and `WM_SETTINGCHANGE` on theme switches.
        let Ok(hwnd) = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            WINDOW_CLASS_NAME,
            w!("KeePassZ Tray"),
            WS_OVERLAPPED,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(hinstance),
            Some(state_ptr.cast::<c_void>()),
        ) else {
            drop(Box::from_raw(state_ptr));
            let _ = tx.try_send(TrayEvent::AvailabilityChanged(false));
            return;
        };

        hwnd_slot.store(hwnd.0 as isize, Ordering::SeqCst);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }

        hwnd_slot.store(0, Ordering::SeqCst);
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        if msg == WM_NCCREATE {
            let cs = &*(lparam.0 as *const CREATESTRUCTW);
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, cs.lpCreateParams as isize);
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }

        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut TrayWindowState;
        if ptr.is_null() {
            return DefWindowProcW(hwnd, msg, wparam, lparam);
        }
        let state = &mut *ptr;

        if msg == WM_CREATE {
            state.icon_added = add_or_update_tray_icon(hwnd, state, false);
            let _ = state
                .tx
                .try_send(TrayEvent::AvailabilityChanged(state.icon_added));
            return LRESULT(0);
        }

        if state.taskbar_created_msg != 0 && msg == state.taskbar_created_msg {
            state.icon_added = add_or_update_tray_icon(hwnd, state, false);
            let _ = state
                .tx
                .try_send(TrayEvent::AvailabilityChanged(state.icon_added));
            return LRESULT(0);
        }

        match msg {
            WM_TRAY_CALLBACK => {
                let mouse_msg = (lparam.0 as u32) & 0xffff;
                match mouse_msg {
                    WM_LBUTTONUP => {
                        let _ = state.tx.try_send(TrayEvent::Activate);
                    }
                    WM_RBUTTONUP | WM_CONTEXTMENU => {
                        show_context_menu(hwnd, &state.tx);
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_SETTINGCHANGE | WM_TRAY_UPDATE_ICON => {
                if state.icon_added {
                    let _ = add_or_update_tray_icon(hwnd, state, true);
                }
                LRESULT(0)
            }
            WM_TRAY_SHUTDOWN => {
                if state.icon_added {
                    remove_tray_icon(hwnd);
                    state.icon_added = false;
                }
                if let Some(old) = state.owned_hicon.take() {
                    let _ = DestroyIcon(old);
                }
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                if state.icon_added {
                    remove_tray_icon(hwnd);
                    state.icon_added = false;
                }
                if let Some(old) = state.owned_hicon.take() {
                    let _ = DestroyIcon(old);
                }
                SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                drop(Box::from_raw(ptr));
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

unsafe fn add_or_update_tray_icon(hwnd: HWND, state: &mut TrayWindowState, modify: bool) -> bool {
    unsafe {
        let (style, theme) = state
            .appearance
            .lock()
            .map(|g| *g)
            .unwrap_or((TrayIconStyle::Color, TrayIconTheme::System));
        let (hicon, new_owned) = load_tray_icon(style, theme);

        let mut nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ICON_ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY_CALLBACK,
            hIcon: hicon,
            ..Default::default()
        };
        write_wide_tip(&mut nid.szTip, "KeePassZ");

        let message = if modify { NIM_MODIFY } else { NIM_ADD };
        let ok = Shell_NotifyIconW(message, &nid).as_bool();

        // Free any previous dynamically created monochrome HICON after Shell_NotifyIconW has
        // switched to the new handle.
        if let Some(old) = state.owned_hicon.take() {
            let _ = DestroyIcon(old);
        }
        state.owned_hicon = new_owned;
        ok
    }
}

unsafe fn remove_tray_icon(hwnd: HWND) {
    unsafe {
        let nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ICON_ID,
            ..Default::default()
        };
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

unsafe fn show_context_menu(hwnd: HWND, tx: &async_channel::Sender<TrayEvent>) {
    unsafe {
        let Ok(menu) = CreatePopupMenu() else {
            return;
        };
        let open_wide: Vec<u16> = crate::i18n::ts("tray.open_keepassz")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let quit_wide: Vec<u16> = crate::i18n::ts("tray.quit_keepassz")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN, PCWSTR(open_wide.as_ptr()));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT, PCWSTR(quit_wide.as_ptr()));
        let _ = SetMenuDefaultItem(menu, CMD_OPEN as u32, 0);

        let mut pt = POINT::default();
        let _ = GetCursorPos(&mut pt);

        // Required by Win32 so clicking outside the menu dismisses it immediately.
        let _ = SetForegroundWindow(hwnd);
        let cmd = TrackPopupMenu(
            menu,
            TPM_RIGHTBUTTON | TPM_LEFTALIGN | TPM_BOTTOMALIGN | TPM_RETURNCMD | TPM_NONOTIFY,
            pt.x,
            pt.y,
            None,
            hwnd,
            None,
        );
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        let _ = DestroyMenu(menu);

        match cmd.0 as usize {
            CMD_OPEN => {
                let _ = tx.try_send(TrayEvent::Activate);
            }
            CMD_QUIT => {
                let _ = tx.try_send(TrayEvent::Quit);
            }
            _ => {}
        }
    }
}

/// Load the tray `HICON` matching `(style, theme)` and the live Windows taskbar theme.
///
/// Returns `(hicon, owned_hicon)` where `owned_hicon` is `Some(hicon)` if the caller must later
/// call `DestroyIcon`.
unsafe fn load_tray_icon(style: TrayIconStyle, theme: TrayIconTheme) -> (HICON, Option<HICON>) {
    unsafe {
        let os_dark = app_icon::is_taskbar_dark();
        let for_dark_panel = icon::resolve_for_dark_panel(theme, os_dark);
        let cx = GetSystemMetrics(SM_CXSMICON).max(16);
        let cy = GetSystemMetrics(SM_CYSMICON).max(16);

        if style == TrayIconStyle::Monochrome {
            let side = cx.max(cy) as u32;
            if let Some(png) = icon::render_png(style, theme, os_dark, side)
                && let Ok(hicon) =
                    CreateIconFromResourceEx(&png, true, 0x00030000, cx, cy, LR_DEFAULTCOLOR)
            {
                return (hicon, Some(hicon));
            }
        }

        let Ok(module) = GetModuleHandleW(None) else {
            return (HICON::default(), None);
        };
        let res_id = if for_dark_panel {
            app_icon::ICON_RES_DARK
        } else {
            app_icon::ICON_RES_LIGHT
        };
        let res_name = PCWSTR(usize::from(res_id) as *const u16);
        let hicon = LoadImageW(Some(module.into()), res_name, IMAGE_ICON, cx, cy, LR_SHARED)
            .map(|h| HICON(h.0))
            .unwrap_or_default();
        (hicon, None)
    }
}

fn write_wide_tip(dst: &mut [u16; 128], text: &str) {
    for (slot, ch) in dst.iter_mut().take(127).zip(text.encode_utf16()) {
        *slot = ch;
    }
}
