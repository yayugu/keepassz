//! A layout-transparent wrapper that scales how its child is painted (not laid out), for
//! zoom transitions. Built on `Window::with_paint_scale` from the patched `gpui-pre`.

use std::cell::Cell;
use std::rc::Rc;

use gpui_kit::{
    AnyElement, App, Bounds, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement,
    LayoutId, Pixels, Point, Window,
};

/// Where a [`PaintScale`] scales around.
#[derive(Clone, Copy, Debug)]
pub enum ScaleOrigin {
    /// The center of the wrapped element.
    Center,
    /// A point in window coordinates.
    Window(Point<Pixels>),
}

/// Paints `child` scaled by `scale` around `origin`; layout and hit testing are unchanged.
pub struct PaintScale {
    child: AnyElement,
    scale: f32,
    origin: ScaleOrigin,
    /// Receives the child's laid-out bounds every frame (e.g. to zoom a screen around it).
    bounds_sink: Option<Rc<Cell<Option<Bounds<Pixels>>>>>,
}

pub fn paint_scale(child: impl IntoElement, scale: f32, origin: ScaleOrigin) -> PaintScale {
    PaintScale {
        child: child.into_any_element(),
        scale,
        origin,
        bounds_sink: None,
    }
}

impl PaintScale {
    pub fn report_bounds(mut self, sink: Rc<Cell<Option<Bounds<Pixels>>>>) -> Self {
        self.bounds_sink = Some(sink);
        self
    }
}

impl Element for PaintScale {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(sink) = &self.bounds_sink {
            sink.set(Some(bounds));
        }
        self.child.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let origin = match self.origin {
            ScaleOrigin::Center => bounds.center(),
            ScaleOrigin::Window(point) => point,
        };
        window.with_paint_scale(origin, self.scale, |window| self.child.paint(window, cx));
    }
}
