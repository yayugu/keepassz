//! macOS menu bar icon backend using native AppKit `NSStatusBar` / `NSStatusItem`.
//!
//! - Uses a crisp Retina `36×36` PNG rendered at `18×18pt` logical size.
//! - When `TrayIconStyle::Monochrome` + `TrayIconTheme::System` (the macOS default), marks the
//!   `NSImage` as a template image (`setTemplate(true)`) so macOS natively adapts the icon color
//!   to light/dark menu bars, per-display wallpapers, and inactive screens.
//! - For `Color` or explicit `Light`/`Dark` modes, listens to `AppleInterfaceThemeChangedNotification`
//!   via `NSDistributedNotificationCenter` so `System` stays synced live when macOS switches appearance.

use std::cell::Cell;

use keepassz_core::{TrayIconStyle, TrayIconTheme};
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{AnyThread as _, DefinedClass as _, MainThreadOnly as _, define_class, sel};
use objc2_app_kit::{
    NSImage, NSMenu, NSMenuItem, NSStatusBar, NSStatusItem, NSVariableStatusItemLength,
};
use objc2_foundation::{
    MainThreadMarker, NSData, NSDistributedNotificationCenter, NSNotification, NSObject,
    NSObjectProtocol, NSSize, NSString, NSUserDefaults,
};

use super::TrayEvent;
use super::icon;

/// Logical size of a macOS menu bar icon in points (rasterized at 2× = 36px for Retina).
const MENU_BAR_ICON_PT: f64 = 18.0;
const MENU_BAR_ICON_PX: u32 = 36;

struct TargetIvars {
    tx: async_channel::Sender<TrayEvent>,
    status_item: Retained<NSStatusItem>,
    style: Cell<TrayIconStyle>,
    theme: Cell<TrayIconTheme>,
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = objc2::MainThreadOnly]
    #[ivars = TargetIvars]
    struct KeePassZTrayTarget;

    unsafe impl NSObjectProtocol for KeePassZTrayTarget {}

    impl KeePassZTrayTarget {
        #[unsafe(method(openKeePassZ:))]
        fn open_keepassz(&self, _sender: Option<&AnyObject>) {
            let _ = self.ivars().tx.try_send(TrayEvent::Activate);
        }

        #[unsafe(method(quitKeePassZ:))]
        fn quit_keepassz(&self, _sender: Option<&AnyObject>) {
            let _ = self.ivars().tx.try_send(TrayEvent::Quit);
        }

        #[unsafe(method(systemThemeChanged:))]
        fn system_theme_changed(&self, _notification: Option<&NSNotification>) {
            let ivars = self.ivars();
            apply_icon(
                &ivars.status_item,
                ivars.style.get(),
                ivars.theme.get(),
                self.mtm(),
            );
        }
    }
);

impl KeePassZTrayTarget {
    fn new(
        mtm: MainThreadMarker,
        tx: async_channel::Sender<TrayEvent>,
        status_item: Retained<NSStatusItem>,
        style: TrayIconStyle,
        theme: TrayIconTheme,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(TargetIvars {
            tx,
            status_item,
            style: Cell::new(style),
            theme: Cell::new(theme),
        });
        unsafe { objc2::msg_send![super(this), init] }
    }
}

pub struct PlatformTray {
    status_item: Option<Retained<NSStatusItem>>,
    target: Option<Retained<KeePassZTrayTarget>>,
    _menu: Option<Retained<NSMenu>>,
    open_item: Option<Retained<NSMenuItem>>,
    quit_item: Option<Retained<NSMenuItem>>,
}

impl PlatformTray {
    pub fn start(
        style: TrayIconStyle,
        theme: TrayIconTheme,
        tx: async_channel::Sender<TrayEvent>,
    ) -> Self {
        let Some(mtm) = MainThreadMarker::new() else {
            let _ = tx.try_send(TrayEvent::AvailabilityChanged(false));
            return Self {
                status_item: None,
                target: None,
                _menu: None,
                open_item: None,
                quit_item: None,
            };
        };

        let status_bar = NSStatusBar::systemStatusBar();
        let status_item = status_bar.statusItemWithLength(NSVariableStatusItemLength);
        if let Some(button) = status_item.button(mtm) {
            let tip = NSString::from_str("KeePassZ");
            button.setToolTip(Some(&tip));
        }
        apply_icon(&status_item, style, theme, mtm);

        let target = KeePassZTrayTarget::new(mtm, tx.clone(), status_item.clone(), style, theme);

        let menu = NSMenu::initWithTitle(NSMenu::alloc(mtm), &NSString::from_str("KeePassZ"));
        let open_item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(&crate::i18n::ts("tray.open_keepassz")),
                Some(sel!(openKeePassZ:)),
                &NSString::from_str(""),
            )
        };
        unsafe { open_item.setTarget(Some(&target)) };
        menu.addItem(&open_item);

        menu.addItem(&NSMenuItem::separatorItem(mtm));

        let quit_item = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &NSString::from_str(&crate::i18n::ts("tray.quit_keepassz")),
                Some(sel!(quitKeePassZ:)),
                &NSString::from_str(""),
            )
        };
        unsafe { quit_item.setTarget(Some(&target)) };
        menu.addItem(&quit_item);

        status_item.setMenu(Some(&menu));

        let center = NSDistributedNotificationCenter::defaultCenter();
        let theme_note = NSString::from_str("AppleInterfaceThemeChangedNotification");
        unsafe {
            center.addObserver_selector_name_object(
                &target,
                sel!(systemThemeChanged:),
                Some(&theme_note),
                None,
            );
        }

        let _ = tx.try_send(TrayEvent::AvailabilityChanged(true));

        Self {
            status_item: Some(status_item),
            target: Some(target),
            _menu: Some(menu),
            open_item: Some(open_item),
            quit_item: Some(quit_item),
        }
    }

    pub fn set_icon_appearance(&self, style: TrayIconStyle, theme: TrayIconTheme) {
        let Some(mtm) = MainThreadMarker::new() else {
            return;
        };
        if let Some(target) = &self.target {
            let ivars = target.ivars();
            ivars.style.set(style);
            ivars.theme.set(theme);
        }
        if let Some(item) = &self.status_item {
            apply_icon(item, style, theme, mtm);
        }
    }

    pub fn refresh_labels(&self) {
        if let Some(open_item) = &self.open_item {
            open_item.setTitle(&NSString::from_str(&crate::i18n::ts("tray.open_keepassz")));
        }
        if let Some(quit_item) = &self.quit_item {
            quit_item.setTitle(&NSString::from_str(&crate::i18n::ts("tray.quit_keepassz")));
        }
    }

    pub fn shutdown(&mut self) {
        if let Some(target) = self.target.take() {
            let center = NSDistributedNotificationCenter::defaultCenter();
            unsafe {
                center.removeObserver(&target);
            }
        }
        if let Some(item) = self.status_item.take() {
            item.setMenu(None);
            NSStatusBar::systemStatusBar().removeStatusItem(&item);
        }
        self._menu = None;
    }
}

/// Detect macOS's system-wide dark mode independently of `NSApplication.appearance` (which
/// KeePassZ overrides when the user selects an explicit Light or Dark app theme).
fn is_macos_dark() -> bool {
    let defaults = NSUserDefaults::standardUserDefaults();
    let key = NSString::from_str("AppleInterfaceStyle");
    defaults
        .stringForKey(&key)
        .is_some_and(|style| style.to_string().eq_ignore_ascii_case("dark"))
}

fn apply_icon(
    item: &NSStatusItem,
    style: TrayIconStyle,
    theme: TrayIconTheme,
    mtm: MainThreadMarker,
) {
    let Some(button) = item.button(mtm) else {
        return;
    };
    let use_template = style == TrayIconStyle::Monochrome && theme == TrayIconTheme::System;
    let png = if use_template {
        // Template images use alpha only and let AppKit tint for light/dark menu bars natively.
        icon::render_png(
            TrayIconStyle::Monochrome,
            TrayIconTheme::Light,
            false,
            MENU_BAR_ICON_PX,
        )
    } else {
        icon::render_png(style, theme, is_macos_dark(), MENU_BAR_ICON_PX)
    };
    let Some(png) = png else {
        return;
    };
    let data = NSData::with_bytes(&png);
    let Some(image) = NSImage::initWithData(NSImage::alloc(), &data) else {
        return;
    };
    image.setSize(NSSize::new(MENU_BAR_ICON_PT, MENU_BAR_ICON_PT));
    image.setTemplate(use_template);
    button.setImage(Some(&image));
}
