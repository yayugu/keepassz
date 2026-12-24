# GUI & GPUI Constraints

## UI Rules

- **Hide KDBX internals**: Keep XML paths, raw field keys, and KDBX jargon out of UI copy while preserving KDBX4 fidelity underneath.
- **Keyboard-first**: Every modal, menu, and picker must work end-to-end with the keyboard (`Enter` / `Escape` / `Up` / `Down`).
- **Button sizing**: Avoid `Button::small()` / `Button::xsmall()` on labeled buttons (cramped padding, mismatches default `Input` height). Use default medium `Button`, or explicit dimensions for icon-only controls (`28×28` / `32×32`).
- **Non-default Lucide icons**: `gpui-kit-assets` bundles only `default-icons.txt`; any other `IconName` renders blank unless added to `ExtraIcons` (`crates/keepassz/src/main.rs`).

## GPUI & `gpui-kit` Pitfalls

### Clipping & Painting
- **`overflow_hidden()` clips to a rectangle, not `corner_radii`**: Children with painted backgrounds touching rounded corners must set matching radii (minus parent border width); use `window_corner_radii(window, cx)` for CSD corners.
- **`focus_ring` inside `overflow_hidden()`**: `gpui-kit` paints a 3px focus ring outside control borders; pad clipping wrappers by at least `4px` or omit `overflow_hidden()`.
- **Fade gradients**: Never fade from `transparent_black()` into a light surface (causes gray fringing); use `with_alpha(surface, 0.0)`.
- **Border paint order**: `div` paints background → children → border, so parent `border_1()` covers overlapping child edges. Reserve `1px` padding and paint overlapping outlines as siblings.
- **No mipmaps in sprite atlas**: Oversized PNGs or raw SVGs in `gpui::img()` alias on downscale; rasterize icons/thumbnails at 1:1 device pixels (`size_px * window.scale_factor()`).

### Interactivity & Overlays
- **`.occlude()` overlays**: Always call `.occlude()` on modal/menu backdrops and popovers so hover states, cursors, and tooltips don't leak through.
- **Scroll inside `overflow_y_scrollbar()`**: `Scrollable` calls `stop_propagation()`; observe scrolls in capture phase via `ui_helpers::scroll_observer`.
- **Row popovers**: Use `Popup` (`ui_helpers::attached_popover` + `popover_opens_above`, since `Popup` clamps without auto-flipping), not root overlays from previous-frame bounds.
- **Focused `Input` keys**: `Input` handles `up`/`down`/`enter`/`escape` before `on_key_down`. Intercept with `.capture_action(...)` on `input::{MoveUp, MoveDown, Enter, Escape}` and call `cx.stop_propagation()` only when handled.
- **`.group_active(...)` needs a hitbox**: Decorative layers mirroring parent active state need `.id(...)` and a hitbox style (e.g. `.cursor_pointer()`).

### Layout & Stack Safety
- **`viewport_size()` vs `window_bounds()`**: Under `Window::set_zoom`, `viewport_size()` is zoomed window-local while `window_bounds()` stays unzoomed screen coordinates.
- **Split large `render()` trees**: Long `.child(...)` chains stack-allocate all temporaries in debug builds and can overflow the Windows 8 MiB main-thread stack.
