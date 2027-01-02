use gpui_kit::App;
#[cfg(not(any(windows, target_os = "macos")))]
use gpui_kit::ClipboardItem;

pub fn write(secret: &str, cx: &mut App) -> bool {
    #[cfg(windows)]
    {
        let _ = cx;
        match win::write(secret) {
            Ok(()) => true,
            Err(e) => {
                eprintln!("keepassz: failed to copy to the clipboard: {e}");
                false
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = cx;
        mac::write(secret)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        cx.write_to_clipboard(ClipboardItem::new_string(secret.to_owned()));
        true
    }
}

pub fn clear_if_holds(secret: &str, cx: &mut App) {
    #[cfg(windows)]
    {
        let _ = cx;
        if let Err(e) = win::clear_if_holds(secret) {
            eprintln!("keepassz: failed to clear the clipboard: {e}");
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = cx;
        mac::clear_if_holds(secret);
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let current = cx.read_from_clipboard().and_then(|item| item.text());
        if current.as_deref() == Some(secret) {
            // Write empty text instead of releasing selection: Mutter/Klipper restore cached secrets on release.
            cx.write_to_clipboard(ClipboardItem::new_string(String::new()));
        }
    }
}

#[cfg(windows)]
mod win {
    use std::{sync::LazyLock, thread, time::Duration};

    use windows::{
        Win32::{
            Foundation::{GlobalFree, HANDLE, HGLOBAL},
            System::{
                DataExchange::{
                    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard,
                    RegisterClipboardFormatW, SetClipboardData,
                },
                Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
            },
        },
        core::{Error, PCWSTR, Result, w},
    };

    const CF_UNICODETEXT: u32 = 13;
    const OPEN_RETRY_ATTEMPTS: usize = 5;
    const OPEN_RETRY_DELAY: Duration = Duration::from_millis(10);

    static EXCLUDE_FROM_MONITOR: LazyLock<u32> =
        LazyLock::new(|| register(w!("ExcludeClipboardContentFromMonitorProcessing")));
    static CAN_INCLUDE_IN_HISTORY: LazyLock<u32> =
        LazyLock::new(|| register(w!("CanIncludeInClipboardHistory")));
    static CAN_UPLOAD_TO_CLOUD: LazyLock<u32> =
        LazyLock::new(|| register(w!("CanUploadToCloudClipboard")));

    fn register(name: PCWSTR) -> u32 {
        unsafe { RegisterClipboardFormatW(name) }
    }

    pub(super) fn marker_formats() -> [u32; 3] {
        [
            *EXCLUDE_FROM_MONITOR,
            *CAN_INCLUDE_IN_HISTORY,
            *CAN_UPLOAD_TO_CLOUD,
        ]
    }

    pub(super) fn to_wide(text: &str) -> Vec<u16> {
        text.replace('\0', " ")
            .replace("\r\n", "\n")
            .replace('\n', "\r\n")
            .encode_utf16()
            .chain(Some(0))
            .collect()
    }

    pub(super) fn write(secret: &str) -> Result<()> {
        let wide = to_wide(secret);
        let _clipboard = Clipboard::open()?;
        unsafe { EmptyClipboard()? };
        set_data(CF_UNICODETEXT, wide_bytes(&wide))?;
        // Markers must be set before CloseClipboard, or Windows Clipboard History captures the text.
        for format in marker_formats() {
            if format != 0 {
                set_data(format, &0u32.to_ne_bytes())?;
            }
        }
        Ok(())
    }

    pub(super) fn clear_if_holds(secret: &str) -> Result<()> {
        let expected = to_wide(secret);
        let _clipboard = Clipboard::open()?;
        if read_text(&expected).is_some_and(|holds| holds) {
            unsafe { EmptyClipboard()? };
        }
        Ok(())
    }

    fn read_text(expected: &[u16]) -> Option<bool> {
        let handle = unsafe { GetClipboardData(CF_UNICODETEXT) }.ok()?;
        let global = HGLOBAL(handle.0);
        let ptr = unsafe { GlobalLock(global) };
        if ptr.is_null() {
            return None;
        }
        let units = unsafe { GlobalSize(global) } / size_of::<u16>();
        let text = unsafe { std::slice::from_raw_parts(ptr.cast::<u16>(), units) };
        let len = text.iter().position(|&c| c == 0).unwrap_or(units);
        let holds = text[..len] == expected[..expected.len() - 1];
        let _ = unsafe { GlobalUnlock(global) };
        Some(holds)
    }

    #[cfg(test)]
    pub(super) fn has_format(format: u32) -> bool {
        use windows::Win32::System::DataExchange::IsClipboardFormatAvailable;
        unsafe { IsClipboardFormatAvailable(format) }.is_ok()
    }

    #[cfg(test)]
    pub(super) fn holds_text(text: &str) -> bool {
        let _clipboard = Clipboard::open().expect("open clipboard");
        read_text(&to_wide(text)).unwrap_or(false)
    }

    fn wide_bytes(wide: &[u16]) -> &[u8] {
        unsafe { std::slice::from_raw_parts(wide.as_ptr().cast::<u8>(), size_of_val(wide)) }
    }

    fn set_data(format: u32, bytes: &[u8]) -> Result<()> {
        unsafe {
            let global = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
            let ptr = GlobalLock(global);
            if ptr.is_null() {
                let err = Error::from_thread();
                let _ = GlobalFree(Some(global));
                return Err(err);
            }
            std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr.cast::<u8>(), bytes.len());
            let _ = GlobalUnlock(global);
            if let Err(e) = SetClipboardData(format, Some(HANDLE(global.0))) {
                let _ = GlobalFree(Some(global));
                return Err(e);
            }
            // Ownership transfers to the system on success.
        }
        Ok(())
    }

    struct Clipboard;

    impl Clipboard {
        // Retry briefly while clipboard monitors finish reacting to a change.
        fn open() -> Result<Self> {
            let mut attempts = 0;
            loop {
                match unsafe { OpenClipboard(None) } {
                    Ok(()) => return Ok(Self),
                    Err(e) if attempts >= OPEN_RETRY_ATTEMPTS => return Err(e),
                    Err(_) => {
                        attempts += 1;
                        thread::sleep(OPEN_RETRY_DELAY);
                    }
                }
            }
        }
    }

    impl Drop for Clipboard {
        fn drop(&mut self) {
            let _ = unsafe { CloseClipboard() };
        }
    }
}

#[cfg(all(test, windows))]
mod tests {
    use super::win;

    #[test]
    #[ignore = "writes the system clipboard"]
    fn secret_carries_markers_and_clears_only_itself() {
        let secret = "keepassz-test\nsecret\0value";
        win::write(secret).expect("write");
        for format in win::marker_formats() {
            assert_ne!(format, 0);
            assert!(win::has_format(format), "marker format {format} missing");
        }
        assert!(win::holds_text(secret));

        win::clear_if_holds("another value").expect("clear other");
        assert!(win::holds_text(secret));

        win::clear_if_holds(secret).expect("clear");
        assert!(!win::holds_text(secret));
        assert!(!win::has_format(win::marker_formats()[0]));
    }

    #[test]
    fn wide_text_uses_crlf_and_replaces_nul() {
        let wide = win::to_wide("a\nb\r\nc\0d");
        assert_eq!(String::from_utf16(&wide).unwrap(), "a\r\nb\r\nc d\0");
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use objc2::runtime::ProtocolObject;
    use objc2_app_kit::{NSPasteboard, NSPasteboardItem, NSPasteboardTypeString};
    use objc2_foundation::{NSArray, NSData, NSString};

    pub(super) const CONCEALED_TYPE: &str = "org.nspasteboard.ConcealedType";
    pub(super) const TRANSIENT_TYPE: &str = "org.nspasteboard.TransientType";

    pub(super) fn write(secret: &str) -> bool {
        let pb = NSPasteboard::generalPasteboard();
        write_to(&pb, secret)
    }

    pub(super) fn clear_if_holds(secret: &str) {
        let pb = NSPasteboard::generalPasteboard();
        clear_if_holds_on(&pb, secret);
    }

    pub(super) fn write_to(pb: &NSPasteboard, secret: &str) -> bool {
        let item = NSPasteboardItem::new();
        let text = NSString::from_str(secret);
        let empty = NSData::new();
        let concealed = NSString::from_str(CONCEALED_TYPE);
        let transient = NSString::from_str(TRANSIENT_TYPE);

        if !item.setString_forType(&text, unsafe { NSPasteboardTypeString }) {
            return false;
        }
        // Concealed/Transient markers exclude the secret from clipboard managers and Universal Clipboard.
        let _ = item.setData_forType(&empty, &concealed);
        let _ = item.setData_forType(&empty, &transient);

        pb.clearContents();
        let objects = NSArray::from_slice(&[ProtocolObject::from_ref(&*item)]);
        pb.writeObjects(&objects)
    }

    pub(super) fn clear_if_holds_on(pb: &NSPasteboard, secret: &str) {
        let current = pb
            .stringForType(unsafe { NSPasteboardTypeString })
            .map(|s| s.to_string());
        if current.as_deref() == Some(secret) {
            pb.clearContents();
        }
    }
}

#[cfg(all(test, target_os = "macos"))]
mod mac_tests {
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
    use objc2_foundation::NSString;

    use super::mac;

    #[test]
    fn secret_carries_nspasteboard_markers_and_clears_only_itself() {
        let pb = NSPasteboard::pasteboardWithUniqueName();
        let secret = "keepassz-macos-secret-✓";
        assert!(mac::write_to(&pb, secret));

        let read_text = || {
            pb.stringForType(unsafe { NSPasteboardTypeString })
                .map(|s| s.to_string())
        };
        let has_type = |t: &str| {
            let ns = NSString::from_str(t);
            pb.types().is_some_and(|types| types.containsObject(&ns))
        };

        assert_eq!(read_text().as_deref(), Some(secret));
        assert!(has_type(mac::CONCEALED_TYPE));
        assert!(has_type(mac::TRANSIENT_TYPE));

        mac::clear_if_holds_on(&pb, "something-else");
        assert_eq!(read_text().as_deref(), Some(secret));

        mac::clear_if_holds_on(&pb, secret);
        assert_eq!(read_text(), None);
        assert!(!has_type(mac::CONCEALED_TYPE));
    }
}
