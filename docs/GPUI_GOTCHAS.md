# GPUI & `gpui-kit` Implementation Gotchas

Practical constraints and patterns learned while building KeePassZ on `gpui-pre` (`gpui`) and `gpui-kit`. Keep this list short and factual — add entries when we hit a real rendering/layout pitfall, and remove entries once upstream fixes them.

## Clipping, Rounding & Focus Rings

- **`overflow_hidden()` clips to a rectangle, not `corner_radii`**:
  - GPUI's `ContentMask` only stores rectangular `Bounds` and ignores rounded corners (Zed upstream does not yet clip rounded overflow; `longbridge/gpui-fast` has it, `gpui-pre` does not).
  - Any child with a painted background that touches a rounded container corner must apply matching corner radii itself (`rounded_tl`/`tr`/`bl`/`br`, minus the parent border width). For CSD window corners, use `gpui_kit::component::window_corner_radii(window, cx)` (see `crates/keepassz/src/detail_row.rs` and `window_chrome.rs`).
  - For scrollable rounded viewports where child rounding shifts during scroll, `gpui_kit::base::RoundedFrameCover` paints corner notches in the outer backdrop color.
- **Give `focus_ring` room inside `.overflow_hidden()`**:
  - `gpui-kit` controls (`Input`, `Button`) paint a 3px focus ring *outside* their border (`FOCUS_RING_WIDTH = px(3.)`).
  - Wrapping a control directly in `.overflow_hidden()` with zero padding slices off the outer ring sides while leaving square colored triangles in the four corner gaps. Add at least `.p(px(4.0))` on the clipping wrapper (see `render_content_top_bar` in `crates/keepassz/src/workspace.rs`) or omit `.overflow_hidden()`.

## Interactivity, Overlays & Hitboxes

- **Always `.occlude()` modal/menu backdrops and popovers**:
  - Without `.occlude()`, GPUI hover states, cursors, and tooltips leak straight through overlays to controls underneath.
- **Scroll events don't bubble out of `overflow_y_scrollbar()`**:
  - gpui-kit's `Scrollable` rebuilds the scroll area around your element, and once it consumes a wheel/touchpad scroll it calls `stop_propagation()`, so `.on_scroll(...)` on the element itself or on any ancestor never fires. Observe scrolls in the capture phase with a hitbox instead (`scroll_observer` in `crates/keepassz/src/ui_helpers.rs`).
- **Attach popovers to their row with gpui-kit's `Popup`, not root overlays positioned from last frame's bounds**:
  - `Popup` reads its trigger's bounds during the same frame's prepaint and renders the content `deferred`, so it follows the row while scrolling, escapes scroll clipping, and may cross into neighbouring panes. It clamps but doesn't flip, so pick the side yourself (`attached_popover` / `popover_opens_above` in `crates/keepassz/src/ui_helpers.rs`).
- **Take a focused `Input`'s keys with `capture_action`, not `on_key_down`**:
  - GPUI dispatches key bindings before `on_key_down` listeners, and gpui-kit's `Input` binds `up`/`down` (swallowed by single-line inputs), `enter`, and `escape` (passed on to the next binding, e.g. the workspace's Cancel Edit), so a parent's `on_key_down` never sees them.
  - To drive a dropdown from an input, wrap it in a div with `.capture_action(...)` for `gpui_kit::component::input::{MoveUp, MoveDown, Enter, Escape}` and `cx.stop_propagation()` only while the dropdown uses the key (`identity_key_capture` in `crates/keepassz/src/workspace/identity_suggest.rs`).
- **`.group_active(...)` requires a hitbox**:
  - GPUI only registers `.group_active` listeners on elements that allocate a hitbox (`should_insert_hitbox`). Decorative layers that mirror a parent's active state need `.id(...)` and a hitbox-creating style such as `.cursor_pointer()` (see `fade_cap` / `opaque_mask` in `crates/keepassz/src/detail_row.rs`).

## Styling, Animation & Painting

- **Avoid stock `Button::small()` / `Button::xsmall()` on labeled buttons**:
  - With `gpui-kit`'s stock button sizing, `.small()` and `.xsmall()` give labeled buttons (especially `.primary()` / `.outline()` CTAs and row actions like `Merge`) cramped horizontal/vertical padding and mismatch default-size `Input` height.
  - Prefer the default (medium) `Button` size for labeled buttons, or explicitly set dimensions/padding for compact icon-only controls (e.g. `.w(px(28.0)).h(px(28.0))`).
- **Recompute theme tokens after mutating `theme.colors`**:
  - In `crates/keepassz/src/theme.rs`, always run both `theme.tokens = ThemeTokens::from(&theme.colors);` and `Theme::sync_base(cx);` after changing `theme.colors`; otherwise `Button::primary()`, inputs, and overlays keep stale defaults.
- **Register non-default Lucide icons in `ExtraIcons`**:
  - `gpui-kit-assets` only bundles a small subset of Lucide icons (`default-icons.txt`). Any `IconName` outside that subset renders blank unless listed in `ExtraIcons` (`gpui_kit::assets::icon_assets!`) in `crates/keepassz/src/main.rs`.
- **Branch explicitly around `.with_animation(...)`**:
  - `div().when(cond, |el| el.with_animation(...))` fails type-checking (`Div` vs `AnimationElement<Div>`). Branch with `if cond { el.with_animation(...).into_any_element() } else { el.into_any_element() }`.
- **Avoid dark fringing in fade gradients**:
  - Interpolating from `transparent_black()` (RGB = 0, alpha = 0) to a light surface produces a muddy gray band. Use the target surface's RGB with `alpha = 0.0` (`with_alpha(surface, 0.0)`, see `left_fade_gradient` in `crates/keepassz/src/detail_row.rs`).
- **A div paints its own border after its children**:
  - `Style::paint` draws background → children → border, so a parent's `border_1()` covers any child that overlaps it (e.g. a child outline meant to recolor part of the parent's edge). Reserve the line with `.p(px(1.0))` and draw the parent outline as an absolute sibling layer instead, then paint the overriding outlines as later siblings (see `render_charset_row` in `crates/keepassz/src/generator.rs`).
- **Seamless vector strokes at HiDPI**:
  - Prefer a single closed `PathBuilder::stroke(...)` painted with `linear_gradient(...)` over multiple adjacent stroked segments (segmented strokes show antialiased seam ticks at HiDPI).

## Coordinates, Zoom & Performance

- **Use `window.viewport_size()` instead of `window.window_bounds()` for UI layout**:
  - Under app-level UI zoom (`Window::set_zoom`), `viewport_size()` reflects zoomed window-local logical coordinates while `window_bounds()` stays in unzoomed screen coordinates. Responsive breakpoints, overlay positioning, and CSD hit-testing must use `viewport_size()`.
- **Keep `render()` off the crypto/IO path**:
  - Run all KDBX open/save (`Vault::open_file` / `save_file`) and sync operations on `cx.background_executor()`, and keep sidebar/item-list snapshots cached so `uniform_list` renders O(visible rows).
- **Split large `render()` trees into helper methods (Windows stack safety)**:
  - In unoptimized debug builds, long fluent `.child(...)` chains containing many `div()`/`Button`/`Input` temporaries allocate a separate stack slot for every temporary simultaneously (a single unsplit `.when(...)` closure in `SettingsView::render` reached ~740 KB). Split multi-card views/sections into separate helper methods, and keep the Windows main-thread stack reserve at 8 MiB in `crates/keepassz/build.rs` (`/STACK:8388608` / `-Wl,--stack,8388608`) to match macOS and Linux.
- **Patched upstream crates in root `Cargo.toml`**:
  - KeePassZ currently patches `cosmic-text` (Linux CJK font fallback + Han unification locale subtag), `gpui-pre` (primary `FontRun` baseline anchoring + `Window::set_zoom`), and `gpui-kit` (zoom-aware CSD resize hit-testing and submenu placement). Re-verify these patches whenever bumping `gpui-kit` / `gpui-pre`.
