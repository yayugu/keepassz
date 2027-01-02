use std::ptr::NonNull;

use gpui_kit::{Bounds, Pixels, Window};
use keepassz_auth::{AuthError, MacAuthContext};
use objc2::msg_send;
use objc2::rc::Retained;
use objc2::runtime::{AnyClass, AnyObject};
use objc2_app_kit::{NSControlSize, NSView};
use objc2_foundation::{NSPoint, NSRect, NSSize};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

pub const EMBEDDED_VIEW_PT: f32 = 64.0;
const FRAME_EPSILON_PT: f64 = 0.25;

#[link(name = "LocalAuthenticationEmbeddedUI", kind = "framework")]
unsafe extern "C" {}

pub struct EmbeddedTouchId {
    view: Retained<NSView>,
    context: Option<MacAuthContext>,
}

impl EmbeddedTouchId {
    pub fn attach(
        window: &Window,
        slot_bounds: Bounds<Pixels>,
        for_se_decrypt: bool,
        reason: &str,
    ) -> Option<(Self, async_channel::Receiver<Result<(), AuthError>>)> {
        let parent_ptr = parent_ns_view(window)?;
        let cls = AnyClass::get(c"LAAuthenticationView")?;
        let ctx = MacAuthContext::new();
        if !ctx.can_evaluate_embedded() {
            return None;
        }

        // SAFETY: Main thread (GPUI `Window` is main-thread only). `alloc` + `initWithContext:controlSize:`
        // returns an owned (+1) `LAAuthenticationView` (subclass of `NSView`) or `nil`.
        let view = unsafe {
            let alloc: *mut AnyObject = msg_send![cls, alloc];
            if alloc.is_null() {
                return None;
            }
            let ctx_obj: *const AnyObject = ctx.as_raw_ptr().cast::<AnyObject>();
            let control_size: NSControlSize = NSControlSize::Regular;
            let raw_view: *mut NSView =
                msg_send![alloc, initWithContext: ctx_obj, controlSize: control_size];
            Retained::from_raw(raw_view)?
        };

        // SAFETY: `parent_ptr` comes from `HasWindowHandle` for the live GPUI `Window`.
        unsafe {
            let parent = parent_ptr.as_ref();
            let rect = compute_view_frame(parent, &view, slot_bounds, window.zoom());
            view.setFrame(rect);
            parent.addSubview(&view);
        }

        let rx = ctx.evaluate_embedded(for_se_decrypt, reason);
        Some((
            Self {
                view,
                context: Some(ctx),
            },
            rx,
        ))
    }

    pub fn ns_view(&self) -> Retained<NSView> {
        self.view.clone()
    }

    // Detach without invalidating LAContext so Secure Enclave decryption can reuse the auth.
    pub fn take_authenticated_context(&mut self) -> Option<MacAuthContext> {
        self.view.removeFromSuperview();
        self.context.take()
    }

    pub fn stop(&mut self) {
        self.view.removeFromSuperview();
        if let Some(ctx) = self.context.take() {
            ctx.invalidate();
        }
    }
}

impl Drop for EmbeddedTouchId {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn update_view_frame(view: &NSView, window: &Window, slot_bounds: Bounds<Pixels>) {
    let Some(parent_ptr) = parent_ns_view(window) else {
        return;
    };
    // SAFETY: `parent_ptr` is the live window's content view on the main thread.
    let next = unsafe { compute_view_frame(parent_ptr.as_ref(), view, slot_bounds, window.zoom()) };
    if frames_differ(view.frame(), next) {
        view.setFrame(next);
    }
}

fn frames_differ(a: NSRect, b: NSRect) -> bool {
    (a.origin.x - b.origin.x).abs() > FRAME_EPSILON_PT
        || (a.origin.y - b.origin.y).abs() > FRAME_EPSILON_PT
        || (a.size.width - b.size.width).abs() > FRAME_EPSILON_PT
        || (a.size.height - b.size.height).abs() > FRAME_EPSILON_PT
}

fn parent_ns_view(window: &Window) -> Option<NonNull<NSView>> {
    let handle = HasWindowHandle::window_handle(window).ok()?;
    match handle.as_raw() {
        RawWindowHandle::AppKit(appkit) => Some(appkit.ns_view.cast::<NSView>()),
        _ => None,
    }
}

fn compute_view_frame(
    parent: &NSView,
    view: &NSView,
    slot_bounds: Bounds<Pixels>,
    zoom: f32,
) -> NSRect {
    let fitting = view.fittingSize();
    let vw = if fitting.width > 1.0 {
        fitting.width
    } else {
        f64::from(EMBEDDED_VIEW_PT)
    };
    let vh = if fitting.height > 1.0 {
        fitting.height
    } else {
        f64::from(EMBEDDED_VIEW_PT)
    };

    let z = f64::from(zoom.max(0.25));
    let slot_x = f64::from(f32::from(slot_bounds.origin.x)) * z;
    let slot_y_top = f64::from(f32::from(slot_bounds.origin.y)) * z;
    let slot_w = f64::from(f32::from(slot_bounds.size.width)) * z;
    let slot_h = f64::from(f32::from(slot_bounds.size.height)) * z;

    let x = slot_x + (slot_w - vw) / 2.0;
    let y_top = slot_y_top + (slot_h - vh) / 2.0;
    let y = if parent.isFlipped() {
        y_top
    } else {
        parent.bounds().size.height - (y_top + vh)
    };

    NSRect::new(NSPoint::new(x.round(), y.round()), NSSize::new(vw, vh))
}
