# GUI Rules & GPUI Constraints

UI conventions and `gpui-pre` / `gpui-kit` pitfalls to follow when adding or modifying KeePassZ screens.

## UI & Screen Rules

- **Hide KDBX internals**: Keep XML paths, raw field keys, and technical KDBX jargon out of UI copy and dialogs while preserving full KDBX4 fidelity underneath.
- **Keyboard-first**: Every modal, menu, and picker must work end-to-end with the keyboard (`Enter` / `Escape`, `Up` / `Down`).
- **Integrated `52px` top bar**: Every top-level screen header uses `window_chrome::TOP_BAR_HEIGHT` (`52.0`) and includes both `leading_controls_reserve` and `trailing_controls_reserve` so content never collides with macOS traffic lights or Windows / Linux CSD caption buttons. Apply `with_window_drag` only to spacers and non-interactive title blocks (never wrapping `Button` / `Input`).
- **Button sizing**: Avoid stock `Button::small()` / `Button::xsmall()` on labeled buttons — they produce cramped padding and mismatch default `Input` height. Use default (medium) `Button` for labeled buttons, or explicit dimensions for compact icon-only controls (e.g. `28×28` / `32×32`).
- **Register non-default Lucide icons**: `gpui-kit-assets` bundles only a small subset (`default-icons.txt`). Any `IconName` outside it renders blank unless listed in `ExtraIcons` (`crates/keepassz/src/main.rs`).
- **Keep browser prompts rare**: Associated browsers are trusted; do not add per-site confirmation prompts for filling, saving, or routine passkey use.

## GPUI & `gpui-kit` Constraints

### Clipping & Painting

- **`overflow_hidden()` clips to a rectangle, not `corner_radii`**: Any child with a painted background touching a rounded corner must apply matching corner radii itself (minus parent border width). For CSD window corners, use `gpui_kit::component::window_corner_radii(window, cx)`.
- **Leave room for `focus_ring` inside `.overflow_hidden()`**: `gpui-kit` paints a 3px focus ring *outside* control borders. Add at least `.p(px(4.0))` on clipping wrappers around `Input`/`Button` or omit `.overflow_hidden()`.
- **Avoid dark fringing in fade gradients**: Fading from `transparent_black()` into a light surface creates a muddy gray band. Use `with_alpha(surface, 0.0)` (`left_fade_gradient` in `crates/keepassz/src/detail_row.rs`).
- **A `div` paints its own border after its children**: `Style::paint` draws background → children → border, so a parent `border_1()` covers overlapping child edges. Reserve space with `.p(px(1.0))` and paint overlapping outlines as sibling layers (`render_charset_row` in `crates/keepassz/src/generator.rs`).
- **Zoom transitions use paint-only scaling**: `div`s have no transform; wrap the subtree in `paint_scale` (`crates/keepassz/src/paint_scale.rs`, on the patched `Window::with_paint_scale`). It moves only the painted output (layout and hit testing stay put, glyphs are resampled), so keep it to short transitions such as the post-unlock zoom (`unlock_reveal_frame` in `crates/keepassz/src/main.rs`).
- **Sprite atlas has no mipmaps**: Passing oversized PNGs or raw SVGs to `gpui::img()` causes bilinear downscaling aliasing. Rasterize icons and thumbnails at 1:1 device pixels (`size_px * window.scale_factor()`).

### Interactivity & Overlays

- **Always `.occlude()` modal/menu backdrops and popovers**: Without `.occlude()`, hover states, cursors, and tooltips leak through to underlying controls.
- **Scroll events don't bubble out of `overflow_y_scrollbar()`**: `gpui-kit`'s `Scrollable` calls `stop_propagation()`. Observe scrolls in the capture phase with `ui_helpers::scroll_observer`.
- **Attach row popovers with `Popup`, not root overlays from last frame's bounds**: Use `ui_helpers::attached_popover` + `popover_opens_above` (`Popup` clamps but doesn't auto-flip) so popovers follow scrolling and escape scroll clipping.
- **Intercept focused `Input` keys with `capture_action`, not `on_key_down`**: `Input` binds `up`/`down`/`enter`/`escape` before `on_key_down` fires. Wrap with `.capture_action(...)` for `gpui_kit::component::input::{MoveUp, MoveDown, Enter, Escape}` and call `cx.stop_propagation()` only while handled (`identity_key_capture` in `crates/keepassz/src/workspace/identity_suggest.rs`).
- **`.group_active(...)` requires a hitbox**: Decorative layers mirroring a parent's active state need `.id(...)` and a hitbox-creating style like `.cursor_pointer()` (`crates/keepassz/src/detail_row.rs`).

### Layout & Stack Safety

- **Use `window.viewport_size()`, not `window.window_bounds()`**: Under `Window::set_zoom`, `viewport_size()` reflects zoomed window-local coordinates while `window_bounds()` stays in unzoomed screen coordinates.
- **Split large `render()` trees into helper methods**: Long fluent `.child(...)` chains allocate stack slots for every temporary simultaneously in debug builds and can overflow the Windows main-thread stack (kept at 8 MiB in `crates/keepassz/build.rs`).

## Debug Launch Overrides

In debug builds, `KEEPASSZ_DEBUG_PASSWORD`, `KEEPASSZ_DEBUG_VIEW`, `KEEPASSZ_DEBUG_THEME`, `KEEPASSZ_DEBUG_ZOOM`, and `KEEPASSZ_DEBUG_SELECT` open directly into a target screen/state without clicking through unlock (see [`crates/keepassz/src/debug_launch.rs`](../crates/keepassz/src/debug_launch.rs)).
