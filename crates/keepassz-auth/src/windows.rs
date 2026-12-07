//! Windows Hello through WinRT `IUserConsentVerifierInterop` (face, fingerprint, or PIN), only
//! together with TPM 2.0, and the Windows Hello credential (`KeyCredentialManager`) that keeps a
//! saved master password ([`crate::persist`]).
//!
//! Desktop apps calling plain `UserConsentVerifier::RequestVerificationAsync` have no
//! `CoreWindow`, which causes `CredentialUIBroker.exe` to spawn the Windows Hello dialog at
//! `(0, 0)` and frequently behind the active window.
//!
//! Because Passkey verification can also be triggered from a browser extension while the
//! KeePassZ desktop window is minimized, hidden in the tray, or on another monitor, each
//! prompt creates a transient, invisible, topmost anchor `HWND` positioned around the current
//! mouse cursor and passes it to `IUserConsentVerifierInterop::RequestVerificationForWindowAsync`.
//! While pumping Win32 messages on the auth thread, we also detect the spawned
//! `Credential Dialog Xaml Host` window on initial appearance to snap it to the exact
//! cursor-relative coordinates (cursor horizontally centered, ~70% down from the top where the
//! PIN input, Face/PIN switcher, and Cancel controls sit) and ensure it comes to the foreground.

use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Once};
use std::time::{Duration, Instant};

use windows::Security::Credentials::UI::{
    UserConsentVerificationResult, UserConsentVerifier, UserConsentVerifierAvailability,
};
use windows::Security::Credentials::{
    KeyCredentialCreationOption, KeyCredentialManager, KeyCredentialStatus,
};
use windows::Security::Cryptography::CryptographicBuffer;
use windows::Win32::Foundation::{
    COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, RPC_E_CHANGED_MODE, WPARAM,
};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MonitorFromPoint,
};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::System::TpmBaseServices::{
    TBS_SUCCESS, TPM_DEVICE_INFO, TPM_VERSION_20, Tbsi_GetDeviceInfo,
};
use windows::Win32::System::WinRT::{
    IUserConsentVerifierInterop, RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize,
};
use windows::Win32::UI::HiDpi::GetDpiForWindow;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, BringWindowToTop, CreateWindowExW, DefWindowProcW,
    DestroyWindow, DispatchMessageW, EnumWindows, GW_OWNER, GetClassNameW, GetCursorPos,
    GetForegroundWindow, GetMessageW, GetWindow, GetWindowRect, GetWindowThreadProcessId,
    HWND_TOPMOST, IsIconic, IsWindow, IsWindowVisible, KillTimer, LWA_ALPHA, MSG, PostMessageW,
    RegisterClassW, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetForegroundWindow,
    SetLayeredWindowAttributes, SetTimer, SetWindowPos, TranslateMessage, WM_APP, WM_TIMER,
    WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{Array, BOOL, HSTRING, PCWSTR, RuntimeType, w};
use windows_future::{AsyncOperationCompletedHandler, IAsyncOperation};

use crate::{AuthError, Availability, Method, Purpose, WINDOWS_REQUIREMENT};

const ANCHOR_CLASS_NAME: PCWSTR = w!("KeePassZWindowsHelloAnchor");
/// Name of the Windows Hello credential that wraps the saved master password's key.
const CREDENTIAL_NAME: &str = "KeePassZ Quick Unlock";
const WM_AUTH_COMPLETE: u32 = WM_APP + 1;
const TIMER_POSITION_DIALOG: usize = 1;
const POSITION_TIMER_MS: u32 = 15;
const POSITION_SETTLE_WINDOW: Duration = Duration::from_millis(300);
const POSITION_SEARCH_TIMEOUT: Duration = Duration::from_secs(5);

/// Approximate Windows 11 Hello dialog dimensions in 96-DPI logical pixels, used to size
/// the invisible owner anchor before the real XAML host reports its actual bounds.
const ESTIMATED_DIALOG_WIDTH_LOGICAL: i32 = 456;
const ESTIMATED_DIALOG_HEIGHT_LOGICAL: i32 = 430;
const WORK_AREA_MARGIN_LOGICAL: i32 = 8;

/// Target vertical anchor within the dialog (percentage from the top). Placing the cursor
/// around 70% down lands it directly on the lower interactive area (PIN box, Face/PIN
/// switcher, and just above Cancel).
const CURSOR_VERTICAL_PCT: i32 = 70;

const MIN_DIALOG_DIM_PX: i32 = 100;

/// Window class of the modern Windows Security / Windows Hello XAML dialog.
const CRED_DIALOG_CLASS: PCWSTR = w!("Credential Dialog Xaml Host");

/// Windows Hello and TPM 2.0, checked as a set: Quick Unlock keeps the master password with a
/// TPM-backed Windows Hello credential, so neither is any use without the other.
pub fn availability() -> Availability {
    let hello = matches!(
        UserConsentVerifier::CheckAvailabilityAsync().and_then(|op| op.join()),
        Ok(UserConsentVerifierAvailability::Available)
    );
    let credentials =
        hello && KeyCredentialManager::IsSupportedAsync().and_then(|op| op.join()) == Ok(true);
    if credentials && tpm20_present() {
        Availability::Available(Method::WindowsHello)
    } else {
        Availability::Unavailable(WINDOWS_REQUIREMENT.into())
    }
}

/// A TPM 2.0 is present and enabled (TPM Base Services; no admin rights needed).
fn tpm20_present() -> bool {
    let mut info = TPM_DEVICE_INFO::default();
    let rc = unsafe {
        Tbsi_GetDeviceInfo(
            size_of::<TPM_DEVICE_INFO>() as u32,
            (&raw mut info).cast::<c_void>(),
        )
    };
    rc == TBS_SUCCESS && info.tpmVersion == TPM_VERSION_20
}

pub fn authenticate(_purpose: Purpose, reason: &str) -> Result<(), AuthError> {
    let _ro = RoInitGuard::init_sta();
    let placement = capture_placement_context();

    let result = match AnchorWindow::create(placement) {
        Some(anchor) => authenticate_with_anchor(&anchor, placement, reason),
        None => UserConsentVerifier::RequestVerificationAsync(&HSTRING::from(reason))
            .and_then(|op| op.join())
            .map_err(|e| AuthError::Failed(e.to_string())),
    }?;

    map_verification_result(result)
}

fn map_verification_result(result: UserConsentVerificationResult) -> Result<(), AuthError> {
    match result {
        UserConsentVerificationResult::Verified => Ok(()),
        UserConsentVerificationResult::Canceled => Err(AuthError::Cancelled),
        UserConsentVerificationResult::RetriesExhausted => Err(AuthError::Denied),
        UserConsentVerificationResult::DeviceNotPresent
        | UserConsentVerificationResult::NotConfiguredForUser
        | UserConsentVerificationResult::DisabledByPolicy => Err(AuthError::Unavailable(
            "Windows Hello is not available for this account.".into(),
        )),
        UserConsentVerificationResult::DeviceBusy => Err(AuthError::Failed(
            "The Windows Hello device is busy.".into(),
        )),
        _ => Err(AuthError::Denied),
    }
}

fn authenticate_with_anchor(
    anchor: &AnchorWindow,
    placement: PlacementContext,
    reason: &str,
) -> Result<UserConsentVerificationResult, AuthError> {
    let msg = HSTRING::from(reason);
    let op: IAsyncOperation<UserConsentVerificationResult> = match windows::core::factory::<
        UserConsentVerifier,
        IUserConsentVerifierInterop,
    >()
    .and_then(|interop| unsafe { interop.RequestVerificationForWindowAsync(anchor.hwnd, &msg) })
    {
        Ok(op) => op,
        Err(_) => UserConsentVerifier::RequestVerificationAsync(&msg)
            .map_err(|e| AuthError::Failed(e.to_string()))?,
    };
    await_with_anchor(anchor, placement, op)
}

/// Wait for `op` while pumping messages on this thread, bringing the Windows Hello dialog it
/// may open to the cursor and to the front (see the module docs).
fn await_with_anchor<T: RuntimeType + 'static>(
    anchor: &AnchorWindow,
    placement: PlacementContext,
    op: IAsyncOperation<T>,
) -> Result<T, AuthError> {
    unsafe {
        bring_window_to_foreground(anchor.hwnd);
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }

    let done = Arc::new(AtomicBool::new(false));
    let done_cb = Arc::clone(&done);
    let anchor_raw = anchor.hwnd.0 as isize;
    op.SetCompleted(&AsyncOperationCompletedHandler::new(move |_, _| {
        done_cb.store(true, Ordering::Release);
        unsafe {
            let _ = PostMessageW(
                Some(HWND(anchor_raw as *mut c_void)),
                WM_AUTH_COMPLETE,
                WPARAM(0),
                LPARAM(0),
            );
        }
        Ok(())
    }))
    .map_err(|e| AuthError::Failed(e.to_string()))?;

    let started = Instant::now();
    let mut tracker = DialogPositionTracker::new(anchor.hwnd, placement, anchor.dpi, started);
    unsafe {
        let _ = SetTimer(
            Some(anchor.hwnd),
            TIMER_POSITION_DIALOG,
            POSITION_TIMER_MS,
            None,
        );
    }

    // Pump messages while the modal Windows Hello dialog runs so synchronous cross-process
    // SendMessages from CredentialUIBroker/DWM to `anchor.hwnd` never stall or deadlock.
    let mut msg = MSG::default();
    while !done.load(Ordering::Acquire) {
        let ret = unsafe { GetMessageW(&mut msg, None, 0, 0) }.0;
        if ret <= 0 {
            break;
        }
        if msg.hwnd == anchor.hwnd && msg.message == WM_AUTH_COMPLETE {
            break;
        }
        if msg.hwnd == anchor.hwnd
            && msg.message == WM_TIMER
            && msg.wParam == WPARAM(TIMER_POSITION_DIALOG)
        {
            tracker.tick();
            continue;
        }
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    tracker.stop();
    op.GetResults()
        .map_err(|e| AuthError::Failed(e.to_string()))
}

// ------------------------------------------------------------------------ saved master password

/// Sign `challenge` with the Windows Hello credential (creating or replacing it first when
/// `create` is set). Shows the Windows Hello dialog; creating the credential also verifies the
/// user.
pub fn hello_sign(challenge: &[u8], create: bool) -> Result<Vec<u8>, AuthError> {
    let _ro = RoInitGuard::init_sta();
    let placement = capture_placement_context();
    let anchor = AnchorWindow::create(placement);
    let name = HSTRING::from(CREDENTIAL_NAME);

    let retrieval = if create {
        let op = KeyCredentialManager::RequestCreateAsync(
            &name,
            KeyCredentialCreationOption::ReplaceExisting,
        )
        .map_err(failed)?;
        wait_for(anchor.as_ref(), placement, op)?
    } else {
        let op = KeyCredentialManager::OpenAsync(&name).map_err(failed)?;
        wait_for(anchor.as_ref(), placement, op)?
    };
    let status = retrieval.Status().map_err(failed)?;
    if status != KeyCredentialStatus::Success {
        return Err(map_credential_status(status));
    }
    let credential = retrieval.Credential().map_err(failed)?;

    let data = CryptographicBuffer::CreateFromByteArray(challenge).map_err(failed)?;
    let op = credential.RequestSignAsync(&data).map_err(failed)?;
    let result = wait_for(anchor.as_ref(), placement, op)?;
    let status = result.Status().map_err(failed)?;
    if status != KeyCredentialStatus::Success {
        return Err(map_credential_status(status));
    }
    let buffer = result.Result().map_err(failed)?;
    let mut signature = Array::<u8>::new();
    CryptographicBuffer::CopyToByteArray(&buffer, &mut signature).map_err(failed)?;
    Ok(signature.to_vec())
}

/// Delete the Windows Hello credential (best effort).
pub fn delete_hello_key() {
    if let Ok(op) = KeyCredentialManager::DeleteAsync(&HSTRING::from(CREDENTIAL_NAME)) {
        let _ = op.join();
    }
}

fn wait_for<T: RuntimeType + 'static>(
    anchor: Option<&AnchorWindow>,
    placement: PlacementContext,
    op: IAsyncOperation<T>,
) -> Result<T, AuthError> {
    match anchor {
        Some(anchor) => await_with_anchor(anchor, placement, op),
        None => op.join().map_err(failed),
    }
}

fn failed(e: windows::core::Error) -> AuthError {
    AuthError::Failed(e.to_string())
}

fn map_credential_status(status: KeyCredentialStatus) -> AuthError {
    match status {
        KeyCredentialStatus::NotFound => AuthError::KeyLost,
        KeyCredentialStatus::UserCanceled | KeyCredentialStatus::UserPrefersPassword => {
            AuthError::Cancelled
        }
        KeyCredentialStatus::SecurityDeviceLocked => AuthError::Failed(
            "Windows Hello is locked after too many attempts. Try again later.".into(),
        ),
        _ => AuthError::Failed("Windows Hello couldn’t complete the request.".into()),
    }
}

// ------------------------------------------------------------------------ placement & math

#[derive(Debug, Clone, Copy)]
struct PlacementContext {
    cursor: Option<POINT>,
    work_area: RECT,
}

fn capture_placement_context() -> PlacementContext {
    unsafe {
        let mut pt = POINT::default();
        let cursor = GetCursorPos(&mut pt).is_ok().then_some(pt);
        let probe = cursor.unwrap_or(POINT { x: 0, y: 0 });

        let mut hmon = MonitorFromPoint(probe, MONITOR_DEFAULTTONEAREST);
        if hmon.is_invalid() {
            hmon = MonitorFromPoint(POINT { x: 0, y: 0 }, MONITOR_DEFAULTTOPRIMARY);
        }

        let mut mi = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let work_area = if !hmon.is_invalid()
            && GetMonitorInfoW(hmon, &mut mi).as_bool()
            && mi.rcWork.right > mi.rcWork.left
            && mi.rcWork.bottom > mi.rcWork.top
        {
            mi.rcWork
        } else {
            RECT {
                left: 0,
                top: 0,
                right: 1920,
                bottom: 1080,
            }
        };

        PlacementContext { cursor, work_area }
    }
}

fn scale_px(logical: i32, dpi: u32) -> i32 {
    let dpi = if dpi == 0 { 96 } else { dpi };
    ((i64::from(logical) * i64::from(dpi) + 48) / 96) as i32
}

/// Computes the top-left origin of a dialog of size `(dialog_w, dialog_h)` so that:
/// - Horizontally, the cursor sits at the center of the dialog.
/// - Vertically, the cursor sits ~70% down from the top (over the PIN input / Face-PIN
///   switcher / Cancel region).
/// - The entire dialog stays clamped within `work_area` (respecting taskbars on any edge).
/// - When no cursor coordinate is available, centers within `work_area`.
fn compute_dialog_origin(
    cursor: Option<(i32, i32)>,
    work: RECT,
    dialog_w: i32,
    dialog_h: i32,
    margin: i32,
) -> (i32, i32) {
    let work_w = work.right - work.left;
    let work_h = work.bottom - work.top;

    let (desired_x, desired_y) = match cursor {
        Some((cx, cy)) => (
            cx - dialog_w / 2,
            cy - (dialog_h * CURSOR_VERTICAL_PCT) / 100,
        ),
        None => (
            work.left + (work_w - dialog_w) / 2,
            work.top + (work_h - dialog_h) / 2,
        ),
    };

    let margin_x = margin.max(0).min(((work_w - dialog_w) / 2).max(0));
    let margin_y = margin.max(0).min(((work_h - dialog_h) / 2).max(0));

    let min_x = work.left + margin_x;
    let max_x = work.right - margin_x - dialog_w;
    let x = if min_x <= max_x {
        desired_x.clamp(min_x, max_x)
    } else {
        work.left + (work_w - dialog_w) / 2
    };

    let min_y = work.top + margin_y;
    let max_y = work.bottom - margin_y - dialog_h;
    let y = if min_y <= max_y {
        desired_y.clamp(min_y, max_y)
    } else {
        work.top + (work_h - dialog_h) / 2
    };

    (x, y)
}

// ------------------------------------------------------------------------ anchor window

struct RoInitGuard {
    should_uninit: bool,
}

impl RoInitGuard {
    fn init_sta() -> Self {
        let res = unsafe { RoInitialize(RO_INIT_SINGLETHREADED) };
        let should_uninit = match res {
            Ok(()) => true,
            Err(e) if e.code() == RPC_E_CHANGED_MODE => false,
            Err(_) => false,
        };
        Self { should_uninit }
    }
}

impl Drop for RoInitGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe {
                RoUninitialize();
            }
        }
    }
}

struct AnchorWindow {
    hwnd: HWND,
    dpi: u32,
    prev_foreground: HWND,
}

impl AnchorWindow {
    fn create(placement: PlacementContext) -> Option<Self> {
        unsafe {
            let prev_foreground = GetForegroundWindow();
            let hinstance = register_anchor_class()?;

            let seed = placement.cursor.unwrap_or(POINT {
                x: placement.work_area.left,
                y: placement.work_area.top,
            });

            // Create initially hidden at the target monitor so we can configure 0% layered
            // alpha and read the exact per-monitor DPI before revealing it — zero flash.
            let hwnd = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TRANSPARENT,
                ANCHOR_CLASS_NAME,
                w!(""),
                WS_POPUP,
                seed.x,
                seed.y,
                1,
                1,
                None,
                None,
                Some(hinstance),
                None,
            )
            .ok()?;

            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 0, LWA_ALPHA);

            let dpi = match GetDpiForWindow(hwnd) {
                0 => 96,
                d => d,
            };
            let est_w = scale_px(ESTIMATED_DIALOG_WIDTH_LOGICAL, dpi);
            let est_h = scale_px(ESTIMATED_DIALOG_HEIGHT_LOGICAL, dpi);
            let margin = scale_px(WORK_AREA_MARGIN_LOGICAL, dpi);
            let cursor_xy = placement.cursor.map(|p| (p.x, p.y));
            let (x, y) =
                compute_dialog_origin(cursor_xy, placement.work_area, est_w, est_h, margin);

            let _ = SetWindowPos(hwnd, Some(HWND_TOPMOST), x, y, est_w, est_h, SWP_SHOWWINDOW);

            Some(Self {
                hwnd,
                dpi,
                prev_foreground,
            })
        }
    }
}

impl Drop for AnchorWindow {
    fn drop(&mut self) {
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_POSITION_DIALOG);
            // If our invisible anchor holds foreground right after Windows Hello closes,
            // return focus cleanly to whichever window was active beforehand (e.g. browser
            // for Passkey, or KeePassZ for Quick Unlock).
            let current_fg = GetForegroundWindow();
            if (current_fg == self.hwnd || current_fg.is_invalid())
                && !self.prev_foreground.is_invalid()
                && self.prev_foreground != self.hwnd
                && IsWindow(Some(self.prev_foreground)).as_bool()
                && IsWindowVisible(self.prev_foreground).as_bool()
                && !IsIconic(self.prev_foreground).as_bool()
            {
                let _ = SetForegroundWindow(self.prev_foreground);
            }
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

unsafe fn register_anchor_class() -> Option<HINSTANCE> {
    static REGISTER_ONCE: Once = Once::new();
    let module = unsafe { GetModuleHandleW(None).ok()? };
    let hinstance: HINSTANCE = module.into();
    REGISTER_ONCE.call_once(|| {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(anchor_wnd_proc),
            hInstance: hinstance,
            lpszClassName: ANCHOR_CLASS_NAME,
            ..Default::default()
        };
        unsafe {
            let _ = RegisterClassW(&wc);
        }
    });
    Some(hinstance)
}

unsafe extern "system" fn anchor_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

// ------------------------------------------------------------------------ dialog positioning

struct DialogPositionTracker {
    anchor: HWND,
    placement: PlacementContext,
    dpi: u32,
    started: Instant,
    first_seen: Option<Instant>,
    positioned_once: bool,
    stopped: bool,
}

impl DialogPositionTracker {
    fn new(anchor: HWND, placement: PlacementContext, dpi: u32, started: Instant) -> Self {
        Self {
            anchor,
            placement,
            dpi,
            started,
            first_seen: None,
            positioned_once: false,
            stopped: false,
        }
    }

    fn stop(&mut self) {
        if !self.stopped {
            self.stopped = true;
            unsafe {
                let _ = KillTimer(Some(self.anchor), TIMER_POSITION_DIALOG);
            }
        }
    }

    fn tick(&mut self) {
        if self.stopped {
            return;
        }
        if self.started.elapsed() >= POSITION_SEARCH_TIMEOUT {
            self.stop();
            return;
        }

        let Some(dialog_hwnd) = (unsafe { find_hello_dialog(self.anchor) }) else {
            return;
        };

        let first_seen = *self.first_seen.get_or_insert_with(Instant::now);

        // Once positioned, yield immediately if the user starts clicking/dragging so we never
        // fight manual repositioning.
        if self.positioned_once && unsafe { mouse_button_down() } {
            self.stop();
            return;
        }

        unsafe {
            let dialog_dpi = match GetDpiForWindow(dialog_hwnd) {
                0 => self.dpi,
                d => d,
            };
            if let Some((window_rect, frame_rect)) = visible_window_rect(dialog_hwnd, dialog_dpi) {
                let visible_w = frame_rect.right - frame_rect.left;
                let visible_h = frame_rect.bottom - frame_rect.top;
                let margin = scale_px(WORK_AREA_MARGIN_LOGICAL, dialog_dpi);
                let cursor_xy = self.placement.cursor.map(|p| (p.x, p.y));
                let (vis_x, vis_y) = compute_dialog_origin(
                    cursor_xy,
                    self.placement.work_area,
                    visible_w,
                    visible_h,
                    margin,
                );
                // Convert desired visible frame origin back to outer Win32 window coordinates.
                let target_x = vis_x + (window_rect.left - frame_rect.left);
                let target_y = vis_y + (window_rect.top - frame_rect.top);

                let needs_move = (window_rect.left - target_x).abs() > 2
                    || (window_rect.top - target_y).abs() > 2;
                let needs_focus = !self.positioned_once || GetForegroundWindow() != dialog_hwnd;

                if needs_move || !self.positioned_once {
                    let _ = SetWindowPos(
                        dialog_hwnd,
                        Some(HWND_TOPMOST),
                        target_x,
                        target_y,
                        0,
                        0,
                        SWP_NOSIZE | SWP_SHOWWINDOW,
                    );
                }
                if needs_focus {
                    bring_window_to_foreground(dialog_hwnd);
                }
                self.positioned_once = true;
            }
        }

        if first_seen.elapsed() >= POSITION_SETTLE_WINDOW {
            self.stop();
        }
    }
}

unsafe fn mouse_button_down() -> bool {
    unsafe {
        (GetAsyncKeyState(i32::from(VK_LBUTTON.0)) as u16 & 0x8000) != 0
            || (GetAsyncKeyState(i32::from(VK_RBUTTON.0)) as u16 & 0x8000) != 0
    }
}

unsafe fn visible_window_rect(hwnd: HWND, dpi: u32) -> Option<(RECT, RECT)> {
    let mut window_rect = RECT::default();
    unsafe { GetWindowRect(hwnd, &mut window_rect).ok()? };
    let mut frame_rect = window_rect;
    let _ = unsafe {
        DwmGetWindowAttribute(
            hwnd,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut frame_rect).cast::<c_void>(),
            size_of::<RECT>() as u32,
        )
    };
    // DWM always returns physical coordinates while GetWindowRect uses the caller's DPI
    // awareness space. Only apply the DWM frame inset when both rects are in the same space.
    let max_inset = scale_px(32, dpi);
    let plausible = frame_rect.right > frame_rect.left
        && frame_rect.bottom > frame_rect.top
        && (frame_rect.left - window_rect.left).abs() <= max_inset
        && (frame_rect.top - window_rect.top).abs() <= max_inset
        && (frame_rect.right - window_rect.right).abs() <= max_inset
        && (frame_rect.bottom - window_rect.bottom).abs() <= max_inset;
    if !plausible {
        frame_rect = window_rect;
    }
    Some((window_rect, frame_rect))
}

struct FindDialogState {
    anchor: HWND,
    owned: Option<HWND>,
    class_fallback: Option<HWND>,
}

unsafe fn find_hello_dialog(anchor: HWND) -> Option<HWND> {
    let mut state = FindDialogState {
        anchor,
        owned: None,
        class_fallback: None,
    };
    let _ = unsafe {
        EnumWindows(
            Some(enum_hello_dialog_proc),
            LPARAM((&raw mut state) as isize),
        )
    };
    state.owned.or(state.class_fallback)
}

unsafe extern "system" fn enum_hello_dialog_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let state = unsafe { &mut *(lparam.0 as *mut FindDialogState) };
    if hwnd == state.anchor {
        return BOOL(1);
    }
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() || unsafe { IsIconic(hwnd) }.as_bool() {
        return BOOL(1);
    }

    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err() {
        return BOOL(1);
    }
    if rect.right - rect.left < MIN_DIALOG_DIM_PX || rect.bottom - rect.top < MIN_DIALOG_DIM_PX {
        return BOOL(1);
    }

    if let Ok(owner) = unsafe { GetWindow(hwnd, GW_OWNER) }
        && owner == state.anchor
    {
        state.owned = Some(hwnd);
        return BOOL(0);
    }

    if state.class_fallback.is_none() {
        let mut class_buf = [0u16; 64];
        let len = unsafe { GetClassNameW(hwnd, &mut class_buf) } as usize;
        if &class_buf[..len] == unsafe { CRED_DIALOG_CLASS.as_wide() } {
            state.class_fallback = Some(hwnd);
        }
    }

    BOOL(1)
}

unsafe fn bring_window_to_foreground(hwnd: HWND) {
    unsafe {
        let _ = SetWindowPos(
            hwnd,
            Some(HWND_TOPMOST),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
        );
        if SetForegroundWindow(hwnd).as_bool() {
            return;
        }
        // When invoked from a background process (e.g. Passkey from a browser extension while
        // KeePassZ is behind the browser or in the tray), briefly attach to the foreground
        // thread's input queue so Windows grants foreground activation cleanly without injecting
        // synthetic keystrokes.
        let fg = GetForegroundWindow();
        if !fg.is_invalid() && fg != hwnd {
            let cur_tid = GetCurrentThreadId();
            let fg_tid = GetWindowThreadProcessId(fg, None);
            if fg_tid != 0 && fg_tid != cur_tid {
                let attached = AttachThreadInput(cur_tid, fg_tid, true).as_bool();
                let _ = BringWindowToTop(hwnd);
                let _ = SetForegroundWindow(hwnd);
                if attached {
                    let _ = AttachThreadInput(cur_tid, fg_tid, false);
                }
                return;
            }
        }
        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT {
            left,
            top,
            right,
            bottom,
        }
    }

    #[test]
    fn places_cursor_horizontally_centered_and_lower_third_vertically() {
        let work = rect(0, 0, 1920, 1040);
        let (x, y) = compute_dialog_origin(Some((960, 600)), work, 456, 420, 8);
        assert_eq!(x, 960 - 228);
        // 70% of 420 = 294 -> cursor sits 294px below top edge (slightly below center)
        assert_eq!(y, 600 - 294);
    }

    #[test]
    fn clamps_to_work_area_with_left_taskbar_and_top_right_extension_click() {
        // 4K 175% display with an 84px vertical taskbar on the left
        let work = rect(84, 0, 3840, 2160);
        // Cursor near top-right browser extension icon
        let (x, y) = compute_dialog_origin(Some((3700, 120)), work, 798, 735, 14);
        assert_eq!(x, 3840 - 14 - 798);
        assert_eq!(y, 14);

        // Cursor near left taskbar edge
        let (lx, ly) = compute_dialog_origin(Some((110, 2100)), work, 798, 735, 14);
        assert_eq!(lx, 84 + 14);
        assert_eq!(ly, 2160 - 14 - 735);
    }

    #[test]
    fn supports_negative_secondary_monitor_coordinates() {
        let work = rect(-1920, 0, 0, 1040);
        let (x, y) = compute_dialog_origin(Some((-960, 600)), work, 456, 420, 8);
        assert_eq!(x, -960 - 228);
        assert_eq!(y, 600 - 294);

        // Clamped to left edge of secondary monitor
        let (clamped_x, _) = compute_dialog_origin(Some((-1900, 600)), work, 456, 420, 8);
        assert_eq!(clamped_x, -1920 + 8);
    }

    #[test]
    fn falls_back_to_work_area_center_when_cursor_unavailable() {
        let work = rect(84, 0, 3840, 2160);
        let (x, y) = compute_dialog_origin(None, work, 800, 700, 14);
        assert_eq!(x, 84 + (3756 - 800) / 2);
        assert_eq!(y, (2160 - 700) / 2);
    }

    #[test]
    fn handles_work_area_smaller_than_dialog_without_panicking() {
        let tiny = rect(0, 0, 300, 200);
        let (x, y) = compute_dialog_origin(Some((150, 100)), tiny, 456, 420, 8);
        assert_eq!(x, (300 - 456) / 2);
        assert_eq!(y, (200 - 420) / 2);
    }

    #[test]
    fn scale_px_rounds_accurately() {
        assert_eq!(scale_px(456, 96), 456);
        assert_eq!(scale_px(456, 168), 798); // 175%
        assert_eq!(scale_px(456, 0), 456);
    }

    #[test]
    fn anchor_window_creates_positions_and_destroys_cleanly() {
        let placement = PlacementContext {
            cursor: Some(POINT { x: 960, y: 600 }),
            work_area: rect(0, 0, 1920, 1040),
        };
        let anchor = AnchorWindow::create(placement).expect("anchor window should be created");
        let hwnd = anchor.hwnd;
        unsafe {
            assert!(IsWindow(Some(hwnd)).as_bool());
            assert!(IsWindowVisible(hwnd).as_bool());
            let mut actual = RECT::default();
            GetWindowRect(hwnd, &mut actual).expect("GetWindowRect should succeed");
            let est_w = scale_px(ESTIMATED_DIALOG_WIDTH_LOGICAL, anchor.dpi);
            let est_h = scale_px(ESTIMATED_DIALOG_HEIGHT_LOGICAL, anchor.dpi);
            let margin = scale_px(WORK_AREA_MARGIN_LOGICAL, anchor.dpi);
            let (exp_x, exp_y) =
                compute_dialog_origin(Some((960, 600)), placement.work_area, est_w, est_h, margin);
            assert_eq!(actual.left, exp_x);
            assert_eq!(actual.top, exp_y);
            assert_eq!(actual.right - actual.left, est_w);
            assert_eq!(actual.bottom - actual.top, est_h);
        }
        drop(anchor);
        unsafe {
            assert!(!IsWindow(Some(hwnd)).as_bool());
        }
    }
}
