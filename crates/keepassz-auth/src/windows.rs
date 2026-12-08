//! Windows Hello through WinRT `IUserConsentVerifierInterop` (face, fingerprint, or PIN), only
//! together with TPM 2.0, and the Windows Hello credential (`KeyCredentialManager`) that keeps a
//! saved master password ([`crate::persist`]).
//!
//! `CredentialUIBroker.exe` opens the Windows Hello dialog centered on the window it is given as
//! owner. Desktop apps that give none (they have no `CoreWindow`) get it in the middle of the
//! screen or at `(0, 0)`, often behind the active window. A prompt can also come from a browser
//! extension while KeePassZ is minimized, in the tray or on another monitor, so each prompt
//! creates a transient, invisible, topmost anchor `HWND` near the mouse cursor and passes it as
//! the owner: `IUserConsentVerifierInterop::RequestVerificationForWindowAsync` for Quick Unlock and
//! passkeys, `KeyCredentialManager.RequestCreateForWindowAsync` /
//! `KeyCredential.RequestSignForWindowAsync` (Windows 11 24H2) for the saved master password.
//!
//! Every prompt is placed by one rule: the cursor on the left button of the dialog's footer. That
//! is OK once Windows Hello has recognized a face ("select OK to continue"), and empty footer
//! space while Cancel stands alone on the right — never Cancel. The dialog opens centered on the
//! anchor and grows downward when a face is recognized; the anchor's size and place are worked
//! out so that OK then lands under the cursor. The dialog itself is left where Windows puts it:
//! moves from another process don't take.

use std::ffi::c_void;
use std::mem::size_of;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Once, OnceLock};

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
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, BringWindowToTop, CreateWindowExW, DefWindowProcW,
    DestroyWindow, DispatchMessageW, GetCursorPos, GetForegroundWindow, GetMessageW,
    GetWindowThreadProcessId, HWND_TOPMOST, IsIconic, IsWindow, IsWindowVisible, LWA_ALPHA, MSG,
    PostMessageW, RegisterClassW, SWP_NOMOVE, SWP_NOSIZE, SWP_SHOWWINDOW, SetForegroundWindow,
    SetLayeredWindowAttributes, SetWindowPos, TranslateMessage, WM_APP, WNDCLASSW, WS_EX_LAYERED,
    WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT, WS_POPUP,
};
use windows::core::{
    Array, GUID, HRESULT, HSTRING, IInspectable, IInspectable_Vtbl, IUnknown, Interface, PCWSTR,
    RuntimeType, s, w,
};
use windows_future::{AsyncOperationCompletedHandler, IAsyncOperation};

use crate::{AuthError, Availability, Method, Purpose, WINDOWS_REQUIREMENT};

const ANCHOR_CLASS_NAME: PCWSTR = w!("KeePassZWindowsHelloAnchor");
/// Name of the Windows Hello credential that wraps the saved master password's key.
const CREDENTIAL_NAME: &str = "KeePassZ Quick Unlock";
const WM_AUTH_COMPLETE: u32 = WM_APP + 1;

/// The anchor's size in 96-DPI logical pixels: the dialog's width, and the height the dialog
/// would have if it were centered on the anchor with OK under the cursor. The dialog opens
/// shorter and grows downward when a face is recognized (unlock prompt: 378 px, then 402 px with
/// OK), which this height absorbs: OK lands within a couple of pixels of the cursor.
const ESTIMATED_DIALOG_WIDTH_LOGICAL: i32 = 456;
const ESTIMATED_DIALOG_HEIGHT_LOGICAL: i32 = 430;
const WORK_AREA_MARGIN_LOGICAL: i32 = 8;

/// The dialog's footer in 96-DPI logical pixels: 24 px padding around 32 px buttons, 8 px
/// apart, two equal halves. It stays at the bottom whatever the dialog shows above it. With two
/// buttons the left one is OK and the right one Cancel; Cancel alone sits in the right half.
const FOOTER_PADDING_LOGICAL: i32 = 24;
const FOOTER_BUTTON_GAP_LOGICAL: i32 = 8;
const FOOTER_BUTTON_HEIGHT_LOGICAL: i32 = 32;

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
        Some(anchor) => authenticate_with_anchor(&anchor, reason),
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
    await_with_anchor(anchor, op)
}

/// Wait for `op` while pumping messages on this thread, with the anchor (the owner of the
/// Windows Hello dialog `op` may open) in the foreground.
fn await_with_anchor<T: RuntimeType + 'static>(
    anchor: &AnchorWindow,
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
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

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
    let anchor = AnchorWindow::create(capture_placement_context());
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
        wait_for(anchor.as_ref(), op)?
    } else {
        let op = KeyCredentialManager::OpenAsync(&name).map_err(failed)?;
        wait_for(anchor.as_ref(), op)?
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
    let result = wait_for(anchor.as_ref(), op)?;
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
    op: IAsyncOperation<T>,
) -> Result<T, AuthError> {
    match anchor {
        Some(anchor) => await_with_anchor(anchor, op),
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

/// Where the prompt was asked for: the cursor at that moment and the work area of its monitor.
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
/// and the anchor all come in physical pixels, whatever the host process declares (the app's
/// manifest already does; a bare binary such as `auth_probe` doesn't).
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
                prev_foreground,
            })
        }
    }
}

impl Drop for AnchorWindow {
    fn drop(&mut self) {
        unsafe {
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
    use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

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
    fn ok_lands_under_cursor_once_the_centered_dialog_grows() {
        // Recorded at 175 % on Windows 11: the unlock prompt opened 661 px tall, centered on
        // the anchor, and grew downward to 703 px with OK when a face was recognized.
        let work = rect(84, 0, 3840, 2160);
        let cursor = (1291, 829);
        let w = scale_px(ESTIMATED_DIALOG_WIDTH_LOGICAL, 168);
        let h = scale_px(ESTIMATED_DIALOG_HEIGHT_LOGICAL, 168);
        let (ax, ay) = origin(Some(cursor), work, (w, h), 168);
        assert_eq!((ax, ay, w, h), (1074, 146, 798, 753));
        let top = ay + (h - 661) / 2;
        let (ok_x, ok_y) = ok_button_center(798, 703, 168);
        let ok = (ax + ok_x, top + ok_y);
        assert!(
            (ok.0 - cursor.0).abs() <= 2 && (ok.1 - cursor.1).abs() <= 8,
            "OK at {ok:?}, cursor at {cursor:?}"
        );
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
            let dpi = match GetDpiForWindow(hwnd) {
                0 => 96,
                d => d,
            };
            let est_w = scale_px(ESTIMATED_DIALOG_WIDTH_LOGICAL, dpi);
            let est_h = scale_px(ESTIMATED_DIALOG_HEIGHT_LOGICAL, dpi);
            let (exp_x, exp_y) = origin(Some((960, 600)), placement.work_area, (est_w, est_h), dpi);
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
