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
//! mouse cursor and passes it to `IUserConsentVerifierInterop::RequestVerificationForWindowAsync`
//! (and, for the saved master password, to `KeyCredentialManager.RequestCreateForWindowAsync` /
//! `KeyCredential.RequestSignForWindowAsync`; without an owner that dialog opens in the middle of
//! the screen).
//! While pumping Win32 messages on the auth thread, we also detect the spawned
//! `Credential Dialog Xaml Host` window and bring it to the foreground with the cursor on the
//! left button of its footer: OK once Windows Hello has recognized a face ("select OK to
//! continue"), empty footer space while Cancel stands alone on the right — never Cancel. The
//! same rule holds for every prompt (Quick Unlock, Keep after restart, passkeys from the
//! browser). The dialog changes height as it goes (face recognized, sign-in options opened)
//! while its footer stays at the bottom, so we keep following it for as long as it is up,
//! holding the footer at the cursor, until the user drags it elsewhere.

use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Once, OnceLock};
use std::time::{Duration, Instant};

use windows::Security::Credentials::UI::{
    UserConsentVerificationResult, UserConsentVerifier, UserConsentVerifierAvailability,
};
use windows::Security::Credentials::{
    KeyCredential, KeyCredentialCreationOption, KeyCredentialManager, KeyCredentialOperationResult,
    KeyCredentialRetrievalResult, KeyCredentialStatus,
};
use windows::Security::Cryptography::CryptographicBuffer;
use windows::Storage::Streams::IBuffer;
use windows::Win32::Foundation::{
    COLORREF, E_POINTER, HINSTANCE, HWND, LPARAM, LRESULT, POINT, RECT, RPC_E_CHANGED_MODE, WPARAM,
};
use windows::Win32::Graphics::Dwm::{DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTOPRIMARY, MONITORINFO,
    MonitorFromPoint,
};
use windows::Win32::System::LibraryLoader::{
    GetModuleHandleW, GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
};
use windows::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
use windows::Win32::System::TpmBaseServices::{
    TBS_SUCCESS, TPM_DEVICE_INFO, TPM_VERSION_20, Tbsi_GetDeviceInfo,
};
use windows::Win32::System::WinRT::{
    IUserConsentVerifierInterop, RO_INIT_SINGLETHREADED, RoInitialize, RoUninitialize,
};
use windows::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow,
    SetThreadDpiAwarenessContext,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, BringWindowToTop, CreateWindowExW, DefWindowProcW,
    DestroyWindow, DispatchMessageW, EnumWindows, GW_OWNER, GetClassNameW, GetCursorPos,
    GetForegroundWindow, GetMessageW, GetWindow, GetWindowRect, GetWindowThreadProcessId,
    HWND_TOPMOST, IsIconic, IsWindow, IsWindowVisible, KillTimer, LWA_ALPHA, MSG, PostMessageW,
    RegisterClassW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW,
    SetForegroundWindow, SetLayeredWindowAttributes, SetTimer, SetWindowPos, TranslateMessage,
    WM_APP, WM_TIMER, WNDCLASSW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
    WS_POPUP,
};
use windows::core::{
    Array, BOOL, GUID, HRESULT, HSTRING, IInspectable, IInspectable_Vtbl, IUnknown, Interface,
    PCWSTR, RuntimeType, s, w,
};
use windows_future::{AsyncOperationCompletedHandler, IAsyncOperation};

use crate::{AuthError, Availability, Method, Purpose, WINDOWS_REQUIREMENT};

const ANCHOR_CLASS_NAME: PCWSTR = w!("KeePassZWindowsHelloAnchor");
/// Name of the Windows Hello credential that wraps the saved master password's key.
const CREDENTIAL_NAME: &str = "KeePassZ Quick Unlock";
const WM_AUTH_COMPLETE: u32 = WM_APP + 1;
const TIMER_POSITION_DIALOG: usize = 1;
const POSITION_TIMER_MS: u32 = 15;
/// For this long after the dialog shows up it is pulled to the foreground if it isn't there.
const FOREGROUND_SETTLE_WINDOW: Duration = Duration::from_millis(300);
/// Give up when no dialog has shown up by then (a request that shows none). Once one has, it
/// is looked for again for as long as the prompt runs: it hides and comes back between steps.
const POSITION_SEARCH_TIMEOUT: Duration = Duration::from_secs(10);
/// Moves smaller than this (rounding) are left alone.
const POSITION_TOLERANCE_PX: i32 = 2;

/// Approximate Windows 11 Hello dialog dimensions in 96-DPI logical pixels, used to size
/// the invisible owner anchor before the real XAML host reports its actual bounds.
const ESTIMATED_DIALOG_WIDTH_LOGICAL: i32 = 456;
const ESTIMATED_DIALOG_HEIGHT_LOGICAL: i32 = 430;
const WORK_AREA_MARGIN_LOGICAL: i32 = 8;

/// The dialog's footer in 96-DPI logical pixels: 24 px padding around 32 px buttons, 8 px
/// apart, two equal halves. It stays at the bottom whatever the dialog shows above it. With two
/// buttons the left one is OK and the right one Cancel; Cancel alone sits in the right half.
const FOOTER_PADDING_LOGICAL: i32 = 24;
const FOOTER_BUTTON_GAP_LOGICAL: i32 = 8;
const FOOTER_BUTTON_HEIGHT_LOGICAL: i32 = 32;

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
    let _dpi = PhysicalPixelsGuard::enter();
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
    let _dpi = PhysicalPixelsGuard::enter();
    let placement = capture_placement_context();
    let anchor = AnchorWindow::create(placement);
    let name = HSTRING::from(CREDENTIAL_NAME);

    // With an owner window the dialog opens over the anchor; without one Windows puts it in
    // the middle of the screen.
    let owner = anchor.as_ref().map(|a| a.hwnd);

    let retrieval = if create {
        let op = match owner.and_then(|w| request_create_for_window(w, &name).ok()) {
            Some(op) => op,
            None => KeyCredentialManager::RequestCreateAsync(
                &name,
                KeyCredentialCreationOption::ReplaceExisting,
            )
            .map_err(failed)?,
        };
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
    let op = match owner.and_then(|w| request_sign_for_window(&credential, w, &data).ok()) {
        Some(op) => op,
        None => credential.RequestSignAsync(&data).map_err(failed)?,
    };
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

// ------------------------------------------------------------------------ owner window for keys

// `KeyCredentialManager.RequestCreateForWindowAsync` and `KeyCredential.RequestSignForWindowAsync`
// (Windows 11 24H2, UniversalApiContract 19) are the same requests with an owner window, as
// `IUserConsentVerifierInterop` gives `UserConsentVerifier`. The `windows` crate's metadata
// predates them, so they are called through their vtables. Older Windows answers
// `E_NOINTERFACE` and the plain requests are used.

const IID_KEY_CREDENTIAL_WITH_WINDOW: GUID =
    GUID::from_u128(0x050deb3b_b19c_4635_9df6_5650d66c62b1);
const IID_KEY_CREDENTIAL_MANAGER_CREATE_WITH_WINDOW_STATICS: GUID =
    GUID::from_u128(0x30b1b9c9_61ef_43e8_88ac_cc433b38d1a6);

/// `Windows.UI.WindowId`.
#[repr(C)]
#[derive(Clone, Copy)]
struct WindowId {
    value: u64,
}

#[repr(C)]
struct KeyCredentialWithWindowVtbl {
    base: IInspectable_Vtbl,
    request_sign_for_window_async: unsafe extern "system" fn(
        this: *mut c_void,
        window: WindowId,
        data: *mut c_void,
        operation: *mut *mut c_void,
    ) -> HRESULT,
}

#[repr(C)]
struct KeyCredentialManagerCreateWithWindowStaticsVtbl {
    base: IInspectable_Vtbl,
    request_create_for_window_async: unsafe extern "system" fn(
        this: *mut c_void,
        window: WindowId,
        name: *mut c_void,
        option: KeyCredentialCreationOption,
        operation: *mut *mut c_void,
    ) -> HRESULT,
}

/// `credential.RequestSignForWindowAsync(owner, data)`.
fn request_sign_for_window(
    credential: &KeyCredential,
    owner: HWND,
    data: &IBuffer,
) -> windows::core::Result<IAsyncOperation<KeyCredentialOperationResult>> {
    unsafe {
        let with_window = query(credential, &IID_KEY_CREDENTIAL_WITH_WINDOW)?;
        let this = with_window.as_raw();
        let vtbl = &**(this as *const *const KeyCredentialWithWindowVtbl);
        let mut op = std::ptr::null_mut();
        (vtbl.request_sign_for_window_async)(this, window_id(owner), data.as_raw(), &mut op)
            .ok()?;
        operation(op)
    }
}

/// `KeyCredentialManager.RequestCreateForWindowAsync(owner, name, ReplaceExisting)`.
fn request_create_for_window(
    owner: HWND,
    name: &HSTRING,
) -> windows::core::Result<IAsyncOperation<KeyCredentialRetrievalResult>> {
    unsafe {
        let factory = windows::core::factory::<KeyCredentialManager, IInspectable>()?;
        let statics = query(
            &factory,
            &IID_KEY_CREDENTIAL_MANAGER_CREATE_WITH_WINDOW_STATICS,
        )?;
        let this = statics.as_raw();
        let vtbl = &**(this as *const *const KeyCredentialManagerCreateWithWindowStaticsVtbl);
        let mut op = std::ptr::null_mut();
        (vtbl.request_create_for_window_async)(
            this,
            window_id(owner),
            std::mem::transmute_copy::<HSTRING, *mut c_void>(name),
            KeyCredentialCreationOption::ReplaceExisting,
            &mut op,
        )
        .ok()?;
        operation(op)
    }
}

unsafe fn query(object: &impl Interface, iid: &GUID) -> windows::core::Result<IUnknown> {
    let mut raw = std::ptr::null_mut();
    unsafe {
        object.query(iid, &mut raw).ok()?;
        Ok(IUnknown::from_raw(raw))
    }
}

unsafe fn operation<T: RuntimeType + 'static>(
    raw: *mut c_void,
) -> windows::core::Result<IAsyncOperation<T>> {
    if raw.is_null() {
        return Err(E_POINTER.into());
    }
    Ok(unsafe { IAsyncOperation::from_raw(raw) })
}

/// The `Windows.UI.WindowId` of `hwnd`: `GetWindowIdFromWindow` where Windows has it, else the
/// handle's value (which is what it returns for a top-level window).
fn window_id(hwnd: HWND) -> WindowId {
    type GetWindowIdFromWindowFn = unsafe extern "system" fn(HWND, *mut WindowId) -> HRESULT;
    static GET_WINDOW_ID: OnceLock<Option<GetWindowIdFromWindowFn>> = OnceLock::new();
    let get = GET_WINDOW_ID.get_or_init(|| unsafe {
        let module = LoadLibraryExW(
            w!("ext-ms-win-windowing-external-l1-1-0.dll"),
            None,
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
        .ok()?;
        let proc = GetProcAddress(module, s!("GetWindowIdFromWindow"))?;
        Some(std::mem::transmute::<
            unsafe extern "system" fn() -> isize,
            GetWindowIdFromWindowFn,
        >(proc))
    });
    if let Some(get) = get {
        let mut id = WindowId { value: 0 };
        if unsafe { get(hwnd, &mut id) }.is_ok() && id.value != 0 {
            return id;
        }
    }
    WindowId {
        value: hwnd.0 as usize as u64,
    }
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

/// Where the prompt was asked for: the cursor at that moment (the dialog keeps its footer
/// there even if the mouse moves on) and the work area of its monitor.
#[derive(Debug, Clone, Copy)]
struct PlacementContext {
    cursor: Option<POINT>,
    work_area: RECT,
}

impl PlacementContext {
    fn cursor_xy(&self) -> Option<(i32, i32)> {
        self.cursor.map(|p| (p.x, p.y))
    }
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

/// The point of a `dialog_w` × `dialog_h` dialog (physical pixels at `dpi`) that goes under
/// the cursor, relative to its top-left corner: the center of the footer's left button. That
/// is OK once Windows Hello has recognized a face, and empty footer space while Cancel stands
/// alone on the right. Measured from the bottom, so it holds whatever height the dialog has.
fn ok_button_center(dialog_w: i32, dialog_h: i32, dpi: u32) -> (i32, i32) {
    let padding = scale_px(FOOTER_PADDING_LOGICAL, dpi);
    let gap = scale_px(FOOTER_BUTTON_GAP_LOGICAL, dpi);
    let button_w = ((dialog_w - 2 * padding - gap) / 2).max(0);
    let button_h = scale_px(FOOTER_BUTTON_HEIGHT_LOGICAL, dpi);
    (padding + button_w / 2, dialog_h - padding - button_h / 2)
}

/// Computes the top-left origin of a dialog of size `(dialog_w, dialog_h)` so that:
/// - `hotspot` (relative to the dialog's top-left, see [`ok_button_center`]) sits under the
///   cursor.
/// - The entire dialog stays clamped within `work_area` (respecting taskbars on any edge).
/// - When no cursor coordinate is available, centers within `work_area`.
fn compute_dialog_origin(
    cursor: Option<(i32, i32)>,
    work: RECT,
    (dialog_w, dialog_h): (i32, i32),
    (hotspot_x, hotspot_y): (i32, i32),
    margin: i32,
) -> (i32, i32) {
    let work_w = work.right - work.left;
    let work_h = work.bottom - work.top;

    let (desired_x, desired_y) = match cursor {
        Some((cx, cy)) => (cx - hotspot_x, cy - hotspot_y),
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

/// Makes this thread per-monitor DPI aware while a prompt runs, so the cursor, the work area
/// and the dialog's rect all come in physical pixels, whatever the host process declares
/// (the app's manifest already does; a bare binary such as `auth_probe` doesn't).
struct PhysicalPixelsGuard {
    previous: DPI_AWARENESS_CONTEXT,
}

impl PhysicalPixelsGuard {
    fn enter() -> Self {
        let previous =
            unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        Self { previous }
    }
}

impl Drop for PhysicalPixelsGuard {
    fn drop(&mut self) {
        if !self.previous.0.is_null() {
            unsafe {
                SetThreadDpiAwarenessContext(self.previous);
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
            let (x, y) = compute_dialog_origin(
                placement.cursor_xy(),
                placement.work_area,
                (est_w, est_h),
                ok_button_center(est_w, est_h, dpi),
                margin,
            );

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

/// Keeps the Windows Hello dialog's footer at the cursor for as long as the dialog is up:
/// Windows resizes it as the prompt goes on (a recognized face adds "select OK to continue"
/// and the OK button), and each time it is put back so that OK lands under the cursor. Stops
/// once the user drags the dialog elsewhere.
struct DialogPositionTracker {
    anchor: HWND,
    placement: PlacementContext,
    dpi: u32,
    started: Instant,
    dialog: Option<TrackedDialog>,
    /// A dialog has shown up during this prompt.
    seen_any: bool,
    stopped: bool,
}

struct TrackedDialog {
    hwnd: HWND,
    first_seen: Instant,
    /// Where its outer window was last put (top-left).
    placed: Option<POINT>,
    /// A mouse button went down since it was last seen where it was put: a move from here on
    /// is the user's drag, not Windows resizing it.
    pressed: bool,
}

impl DialogPositionTracker {
    fn new(anchor: HWND, placement: PlacementContext, dpi: u32, started: Instant) -> Self {
        Self {
            anchor,
            placement,
            dpi,
            started,
            dialog: None,
            seen_any: false,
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

        // Keep to the dialog found earlier while it is up; look again otherwise (it hides
        // between steps and comes back, placed afresh).
        let live = self.dialog.as_ref().is_some_and(|d| unsafe {
            IsWindow(Some(d.hwnd)).as_bool() && IsWindowVisible(d.hwnd).as_bool()
        });
        if !live {
            match unsafe { find_hello_dialog(self.anchor, self.placement.work_area) } {
                Some(hwnd) => {
                    self.seen_any = true;
                    self.dialog = Some(TrackedDialog {
                        hwnd,
                        first_seen: Instant::now(),
                        placed: None,
                        pressed: false,
                    });
                }
                None => {
                    self.dialog = None;
                    if !self.seen_any && self.started.elapsed() >= POSITION_SEARCH_TIMEOUT {
                        self.stop();
                    }
                    return;
                }
            }
        }
        let Some(dialog) = self.dialog.as_mut() else {
            return;
        };
        let hwnd = dialog.hwnd;

        unsafe {
            // Never move the dialog under a click or a drag in progress.
            if dialog.placed.is_some() && mouse_button_down() {
                dialog.pressed = true;
                return;
            }
            let dialog_dpi = match GetDpiForWindow(hwnd) {
                0 => self.dpi,
                d => d,
            };
            let Some((window_rect, frame_rect)) = visible_window_rect(hwnd, dialog_dpi) else {
                return;
            };
            if let Some(placed) = dialog.placed {
                let moved = (window_rect.left - placed.x).abs() > POSITION_TOLERANCE_PX
                    || (window_rect.top - placed.y).abs() > POSITION_TOLERANCE_PX;
                if moved && dialog.pressed {
                    // The user dragged it: leave it where they put it.
                    self.stop();
                    return;
                }
                dialog.pressed = false;
            }

            let visible_w = frame_rect.right - frame_rect.left;
            let visible_h = frame_rect.bottom - frame_rect.top;
            let (vis_x, vis_y) = compute_dialog_origin(
                self.placement.cursor_xy(),
                self.placement.work_area,
                (visible_w, visible_h),
                ok_button_center(visible_w, visible_h, dialog_dpi),
                scale_px(WORK_AREA_MARGIN_LOGICAL, dialog_dpi),
            );
            // Convert desired visible frame origin back to outer Win32 window coordinates.
            let target_x = vis_x + (window_rect.left - frame_rect.left);
            let target_y = vis_y + (window_rect.top - frame_rect.top);
            let needs_move = (window_rect.left - target_x).abs() > POSITION_TOLERANCE_PX
                || (window_rect.top - target_y).abs() > POSITION_TOLERANCE_PX;

            let first = dialog.placed.is_none();
            if first {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_TOPMOST),
                    target_x,
                    target_y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_SHOWWINDOW,
                );
            } else if needs_move {
                // Windows resized it (or put it back somewhere): only the position changes.
                let _ = SetWindowPos(
                    hwnd,
                    None,
                    target_x,
                    target_y,
                    0,
                    0,
                    SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            dialog.placed = Some(if first || needs_move {
                POINT {
                    x: target_x,
                    y: target_y,
                }
            } else {
                POINT {
                    x: window_rect.left,
                    y: window_rect.top,
                }
            });

            if dialog.first_seen.elapsed() < FOREGROUND_SETTLE_WINDOW
                && GetForegroundWindow() != hwnd
            {
                bring_window_to_foreground(hwnd);
            }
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
    work_area: RECT,
    owned: Option<HWND>,
    class_fallback: Option<HWND>,
}

unsafe fn find_hello_dialog(anchor: HWND, work_area: RECT) -> Option<HWND> {
    let mut state = FindDialogState {
        anchor,
        work_area,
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
    // The dialog's host window briefly covers the whole work area before it takes the
    // dialog's size: not the dialog yet.
    if covers(rect, state.work_area) {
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

fn covers(outer: RECT, inner: RECT) -> bool {
    outer.left <= inner.left
        && outer.top <= inner.top
        && outer.right >= inner.right
        && outer.bottom >= inner.bottom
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

    /// Origin for a dialog of `size` at `dpi` with OK under `cursor`.
    fn origin(cursor: Option<(i32, i32)>, work: RECT, size: (i32, i32), dpi: u32) -> (i32, i32) {
        let hotspot = ok_button_center(size.0, size.1, dpi);
        compute_dialog_origin(
            cursor,
            work,
            size,
            hotspot,
            scale_px(WORK_AREA_MARGIN_LOGICAL, dpi),
        )
    }

    #[test]
    fn ok_button_center_is_the_left_footer_button() {
        // 100 %: 24 px padding, two 200 px buttons 8 px apart, 32 px high, 24 px off the
        // bottom (as measured on a Windows 11 face prompt: OK at (124, height − 40)).
        assert_eq!(ok_button_center(456, 402, 96), (124, 402 - 40));
        // 175 %: 42 px padding, 14 px gap, 350 px buttons, 56 px high.
        assert_eq!(ok_button_center(798, 735, 168), (42 + 175, 735 - 42 - 28));
    }

    #[test]
    fn places_ok_button_under_cursor() {
        let work = rect(0, 0, 1920, 1040);
        let (x, y) = origin(Some((960, 600)), work, (456, 400), 96);
        assert_eq!((x, y), (960 - 124, 600 - 360));
    }

    #[test]
    fn ok_button_stays_under_cursor_as_dialog_grows() {
        // A recognized face makes the dialog taller and adds OK on the left of the footer.
        let work = rect(0, 0, 1920, 1040);
        for height in [340, 402, 460] {
            let (x, y) = origin(Some((960, 600)), work, (456, height), 96);
            let (hx, hy) = ok_button_center(456, height, 96);
            assert_eq!((x + hx, y + hy), (960, 600), "height {height}");
        }
    }

    #[test]
    fn clamps_to_work_area_with_left_taskbar_and_top_right_extension_click() {
        // 4K 175% display with an 84px vertical taskbar on the left
        let work = rect(84, 0, 3840, 2160);
        // Cursor near top-right browser extension icon
        let (x, y) = origin(Some((3700, 120)), work, (798, 735), 168);
        assert_eq!(x, 3840 - 14 - 798);
        assert_eq!(y, 14);

        // Cursor near left taskbar edge
        let (lx, ly) = origin(Some((110, 2100)), work, (798, 735), 168);
        assert_eq!(lx, 84 + 14);
        assert_eq!(ly, 2160 - 14 - 735);
    }

    #[test]
    fn supports_negative_secondary_monitor_coordinates() {
        let work = rect(-1920, 0, 0, 1040);
        let (x, y) = origin(Some((-960, 600)), work, (456, 400), 96);
        assert_eq!((x, y), (-960 - 124, 600 - 360));

        // Clamped to left edge of secondary monitor
        let (clamped_x, _) = origin(Some((-1900, 600)), work, (456, 400), 96);
        assert_eq!(clamped_x, -1920 + 8);
    }

    #[test]
    fn falls_back_to_work_area_center_when_cursor_unavailable() {
        let work = rect(84, 0, 3840, 2160);
        let (x, y) = origin(None, work, (800, 700), 168);
        assert_eq!(x, 84 + (3756 - 800) / 2);
        assert_eq!(y, (2160 - 700) / 2);
    }

    #[test]
    fn handles_work_area_smaller_than_dialog_without_panicking() {
        let tiny = rect(0, 0, 300, 200);
        let (x, y) = origin(Some((150, 100)), tiny, (456, 420), 96);
        assert_eq!(x, (300 - 456) / 2);
        assert_eq!(y, (200 - 420) / 2);
    }

    #[test]
    fn full_work_area_host_is_not_the_dialog() {
        let work = rect(84, 0, 3840, 2160);
        assert!(covers(rect(84, 0, 3840, 2160), work));
        assert!(!covers(rect(1420, 401, 2218, 1172), work));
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
            let (exp_x, exp_y) = origin(
                Some((960, 600)),
                placement.work_area,
                (est_w, est_h),
                anchor.dpi,
            );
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
