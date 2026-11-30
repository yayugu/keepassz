//! Windows system tray backend using native Win32 `Shell_NotifyIconW`.
//!
//! Runs a dedicated hidden top-level Win32 message window on a background thread so:
//! - Left-clicking the tray icon immediately emits [`TrayEvent::Activate`].
//! - Right-clicking shows a native context menu (`Open KeePassZ` / `Quit KeePassZ`).
//! - `TaskbarCreated` restores the tray icon automatically if `explorer.exe` restarts.
//! - `WM_SETTINGCHANGE` refreshes the embedded light/dark taskbar icon live.

use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::Arc;
use std::thread::JoinHandle;

use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW,
    Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::{
    AppendMenuW, CREATESTRUCTW, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu,
    DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetCursorPos, GetMessageW, GetSystemMetrics,
    GetWindowLongPtrW, HICON, IMAGE_ICON, LR_SHARED, LoadImageW, MF_SEPARATOR, MF_STRING, MSG,
    PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SM_CXSMICON,
    SM_CYSMICON, SetForegroundWindow, SetMenuDefaultItem, SetWindowLongPtrW, TPM_BOTTOMALIGN,
    TPM_LEFTALIGN, TPM_NONOTIFY, TPM_RETURNCMD, TPM_RIGHTBUTTON, TrackPopupMenu, TranslateMessage,
    WM_APP, WM_CONTEXTMENU, WM_CREATE, WM_DESTROY, WM_LBUTTONUP, WM_NCCREATE, WM_NULL,
    WM_RBUTTONUP, WM_SETTINGCHANGE, WNDCLASSW, WS_EX_TOOLWINDOW, WS_OVERLAPPED,
};
use windows::core::{PCWSTR, w};

use super::TrayEvent;
use crate::app_icon;

const TRAY_ICON_ID: u32 = 1;
const WM_TRAY_CALLBACK: u32 = WM_APP + 1;
const WM_TRAY_SHUTDOWN: u32 = WM_APP + 2;

const CMD_OPEN: usize = 1001;
const CMD_QUIT: usize = 1002;

const WINDOW_CLASS_NAME: PCWSTR = w!("KeePassZTrayMessageWindow");

struct TrayWindowState {
    tx: async_channel::Sender<TrayEvent>,
    taskbar_created_msg: u32,
    icon_added: bool,
}

pub struct PlatformTray {
    hwnd_raw: Arc<AtomicIsize>,
    thread: Option<JoinHandle<()>>,
}

impl PlatformTray {
    pub fn start(tx: async_channel::Sender<TrayEvent>) -> Self {
        let hwnd_raw = Arc::new(AtomicIsize::new(0));
        let hwnd_bg = Arc::clone(&hwnd_raw);

        let thread = std::thread::Builder::new()
            .name("keepassz-win-tray".into())
            .spawn(move || run_tray_loop(tx, hwnd_bg))
            .ok();

        Self { hwnd_raw, thread }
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

fn run_tray_loop(tx: async_channel::Sender<TrayEvent>, hwnd_slot: Arc<AtomicIsize>) {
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
            taskbar_created_msg,
            icon_added: false,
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
            state.icon_added = add_or_update_tray_icon(hwnd, false);
            let _ = state
                .tx
                .try_send(TrayEvent::AvailabilityChanged(state.icon_added));
            return LRESULT(0);
        }

        if state.taskbar_created_msg != 0 && msg == state.taskbar_created_msg {
            state.icon_added = add_or_update_tray_icon(hwnd, false);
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
            WM_SETTINGCHANGE => {
                if state.icon_added {
                    let _ = add_or_update_tray_icon(hwnd, true);
                }
                LRESULT(0)
            }
            WM_TRAY_SHUTDOWN => {
                if state.icon_added {
                    remove_tray_icon(hwnd);
                    state.icon_added = false;
                }
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                if state.icon_added {
                    remove_tray_icon(hwnd);
                    state.icon_added = false;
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

unsafe fn add_or_update_tray_icon(hwnd: HWND, modify: bool) -> bool {
    unsafe {
        let mut nid = NOTIFYICONDATAW {
            cbSize: size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_ICON_ID,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_TRAY_CALLBACK,
            hIcon: load_tray_icon(),
            ..Default::default()
        };
        write_wide_tip(&mut nid.szTip, "KeePassZ");

        let message = if modify { NIM_MODIFY } else { NIM_ADD };
        Shell_NotifyIconW(message, &nid).as_bool()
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
        let _ = AppendMenuW(menu, MF_STRING, CMD_OPEN, w!("Open KeePassZ"));
        let _ = AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null());
        let _ = AppendMenuW(menu, MF_STRING, CMD_QUIT, w!("Quit KeePassZ"));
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

unsafe fn load_tray_icon() -> HICON {
    unsafe {
        let Ok(module) = GetModuleHandleW(None) else {
            return HICON::default();
        };
        let res_id = app_icon::taskbar_icon_resource_id();
        let res_name = PCWSTR(usize::from(res_id) as *const u16);
        let cx = GetSystemMetrics(SM_CXSMICON).max(16);
        let cy = GetSystemMetrics(SM_CYSMICON).max(16);
        LoadImageW(Some(module.into()), res_name, IMAGE_ICON, cx, cy, LR_SHARED)
            .map(|h| HICON(h.0))
            .unwrap_or_default()
    }
}

fn write_wide_tip(dst: &mut [u16; 128], text: &str) {
    for (slot, ch) in dst.iter_mut().take(127).zip(text.encode_utf16()) {
        *slot = ch;
    }
}
