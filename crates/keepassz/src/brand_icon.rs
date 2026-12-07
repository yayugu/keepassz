//! KeePassZ geometric padlock brand mark rendered natively at any DPI via GPUI `canvas`.
//!
//! Two purpose-built variants adapt geometry and visual weight to their UI context instead of
//! blindly scaling a single asset:
//! - [`render_hero_padlock`]: Large lock-screen / onboarding / About mark with realistic mechanical
//!   padlock physics — stiction anticipation, spring-release pop with body recoil, clearly visible
//!   metallic stopper bounces, clean 180° right-leg vertical-axis swing, and physical snap-back on
//!   authentication failure.
//! - [`render_outline_padlock`]: Minimal fine-stroke monochrome padlock for quiet permanent UI
//!   contexts (workspace sidebar header, browser prompt footers).
//!
//! Never wraps the padlock in a rounded-square plate — squircle plates belong strictly to the
//! macOS app bundle icon.

use std::time::Instant;

use gpui_kit::{
    Hsla, IntoElement, ParentElement as _, PathBuilder, Pixels, Point, Styled as _, canvas, div,
    hsla, linear_color_stop, linear_gradient, point, px, rgb,
};

/// Subtle upper tint for large hero rendering.
const BODY_TOP: u32 = 0x3ac1ad;
/// Subtle lower shade for large hero rendering.
const BODY_BOT: u32 = 0x2ba391;
/// Shackle palette on Light surfaces.
const SHACKLE_LIGHT_TOP: u32 = 0x8d9dab;
const SHACKLE_LIGHT_BOT: u32 = 0x7b8b9a;
/// Shackle palette on Dark surfaces.
const SHACKLE_DARK_TOP: u32 = 0xd3dde8;
const SHACKLE_DARK_BOT: u32 = 0xbdc9d6;
/// Keyhole fill on Light surfaces (`#1C3030`).
const KEYHOLE_LIGHT: u32 = 0x1c3030;

/// Base duration (seconds, `time_scale = 1.0`) for the full mechanical padlock opening sequence
/// used on cold app launch (full decrypt). Re-unlocks in the same session scale faster (`0.65x`).
pub const PADLOCK_OPEN_BASE_SECS: f32 = 0.66;

/// When the shackle has popped free of the body (seconds, `time_scale = 1.0`): the moment the
/// padlock reads as open. The post-unlock zoom may start from here, over the rest of the swing.
pub const PADLOCK_POP_SECS: f32 = 0.185;

/// Snapshot of the padlock's mechanical pose at an instant in time (in canonical 128×128 units).
#[derive(Debug, Clone, Copy, Default)]
pub struct PadlockPose {
    /// Vertical lift of the shackle (`0.0` closed .. `~18.5` lifted, with visible metallic bounce).
    pub lift: f32,
    /// Horizontal swing angle around the right leg axis in radians (`0.0` .. `π`, 180° open).
    pub swing_rad: f32,
    /// Subtle vertical recoil displacement of the padlock body (positive = downward compression).
    pub body_recoil: f32,
}

/// Evaluate the physical padlock opening pose at `elapsed` seconds after unlock starts, scaled by
/// `time_scale` (`1.0` for relaxed cold-launch full decrypt, `~0.68` for brisk re-unlocks).
///
/// Mechanical timeline (at `time_scale = 1.0`):
/// 1. `0.000..0.075s`: Stiction / tension — body dips slightly while overcoming static friction.
/// 2. `0.075..0.185s`: Latch breakaway — sharp spring-release pop upward with downward body recoil.
/// 3. `0.185..0.380s`: Upper metallic stopper — clearly visible ~9.5 Hz damped bounce (`2–3` beats).
/// 4. `0.230..0.410s`: Right-leg 180° (`π`) swing — accelerates cleanly to a symmetric open arch.
/// 5. `0.410..0.560s`: End-stopper metallic bounce — overshoots past 180° and settles crisply to `π`.
pub fn eval_open_pose(elapsed: f32, time_scale: f32) -> PadlockPose {
    let scale = time_scale.max(0.25);
    let t = (elapsed / scale).max(0.0);

    // --- Vertical lift + body recoil ---
    const LIFT_REST: f32 = 18.5;
    let (lift, body_recoil) = if t < 0.075 {
        // Phase 1: Stiction / tension
        let u = t / 0.075;
        let lift = 1.6 * u * u;
        let recoil = 2.6 * (u * std::f32::consts::FRAC_PI_2).sin();
        (lift, recoil)
    } else if t < PADLOCK_POP_SECS {
        // Phase 2: Breakaway pop — high initial acceleration from latch release
        let u = (t - 0.075) / (PADLOCK_POP_SECS - 0.075);
        let pop = 1.0 - (1.0 - u).powi(3);
        let lift = 1.6 + (LIFT_REST - 1.6) * pop;
        // Reaction impulse drives the lock body slightly down as the shackle fires up
        let impulse = (u * std::f32::consts::PI).sin() * 2.2;
        let recoil = 2.6 * (1.0 - pop) + impulse;
        (lift, recoil)
    } else {
        // Phase 3: Visible metallic upper-stopper damped bounce (~9.5 Hz)
        let dt = (t - PADLOCK_POP_SECS).min(0.26);
        let decay = (-10.5 * dt).exp();
        let osc = (dt * std::f32::consts::TAU * 9.5).sin();
        let lift = LIFT_REST + osc * decay * 4.4;
        let recoil = -osc * decay * 1.4;
        (lift, recoil)
    };

    // --- Right-leg 180° hinge swing (starts right after the first upper-stopper hit) ---
    const TARGET_SWING: f32 = std::f32::consts::PI; // exact 180° mirror symmetry
    let swing_rad = if t < 0.240 {
        0.0
    } else if t < 0.500 {
        let u = (t - 0.240) / 0.260;
        let curve = if u < 0.28 {
            let k = u / 0.28;
            0.11 * k * k * k
        } else {
            let k = (u - 0.28) / 0.72;
            0.11 + 0.89 * (1.0 - (1.0 - k).powf(2.5))
        };
        TARGET_SWING * curve
    } else {
        // Visible metallic end-stopper bounce around exact 180° (~8.5 Hz)
        let dt = (t - 0.500).min(0.24);
        let decay = (-11.0 * dt).exp();
        let osc = (dt * std::f32::consts::TAU * 8.5).sin();
        TARGET_SWING + osc * decay * 0.34
    };

    PadlockPose {
        lift,
        swing_rad,
        body_recoil,
    }
}

/// Evaluate the physical rejection / snap-back pose when authentication fails.
///
/// Swings any open shackle rapidly back to 0°, slams the shackle down into the body with
/// accelerating impact, and lands with a visible metallic thud recoil on the body.
fn eval_revert_pose(from: PadlockPose, elapsed: f32) -> (PadlockPose, bool) {
    const TOTAL: f32 = 0.28;
    let t = (elapsed / TOTAL).clamp(0.0, 1.0);
    let done = t >= 1.0;

    let swing_u = (t / 0.42).clamp(0.0, 1.0);
    let swing_rad = from.swing_rad * (1.0 - swing_u * swing_u * (3.0 - 2.0 * swing_u));

    let drop_start = if from.swing_rad > 0.25 { 0.22 } else { 0.0 };
    let drop_end = 0.66;
    let lift = if t < drop_start {
        from.lift
    } else if t < drop_end {
        let u = (t - drop_start) / (drop_end - drop_start);
        from.lift * (1.0 - u * u * u)
    } else {
        0.0
    };

    let body_recoil = if t >= drop_end {
        let dt = (t - drop_end) * TOTAL;
        let impact_scale = (from.lift / 18.5).clamp(0.30, 1.0);
        let decay = (-14.0 * dt).exp();
        let osc = (dt * std::f32::consts::TAU * 10.5).sin();
        osc.max(-0.35) * decay * 4.2 * impact_scale
    } else {
        from.body_recoil * (1.0 - (t / drop_end).clamp(0.0, 1.0))
    };

    (
        PadlockPose {
            lift,
            swing_rad,
            body_recoil,
        },
        done,
    )
}

fn fill_circle(cx: f32, cy: f32, r: f32, segs: usize) -> Option<gpui_kit::Path> {
    let mut pb = PathBuilder::fill();
    for i in 0..segs {
        let a = (i as f32 / segs as f32) * std::f32::consts::TAU;
        let p = point(px(cx + r * a.cos()), px(cy + r * a.sin()));
        if i == 0 {
            pb.move_to(p);
        } else {
            pb.line_to(p);
        }
    }
    pb.close();
    pb.build().ok()
}

fn fill_ellipse(cx: f32, cy: f32, rx: f32, ry: f32, segs: usize) -> Option<gpui_kit::Path> {
    let mut pb = PathBuilder::fill();
    for i in 0..segs {
        let a = (i as f32 / segs as f32) * std::f32::consts::TAU;
        let p = point(px(cx + rx * a.cos()), px(cy + ry * a.sin()));
        if i == 0 {
            pb.move_to(p);
        } else {
            pb.line_to(p);
        }
    }
    pb.close();
    pb.build().ok()
}

/// Build a smooth rounded rectangle path (fill or stroke) using cubic Bézier corners.
fn build_rounded_rect(
    mut pb: PathBuilder,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
) -> Option<gpui_kit::Path> {
    let r = r.min(w * 0.5).min(h * 0.5);
    let k = r * 0.552_284_75;
    let x1 = x + w;
    let y1 = y + h;

    pb.move_to(point(px(x + r), px(y)));
    pb.line_to(point(px(x1 - r), px(y)));
    pb.cubic_bezier_to(
        point(px(x1), px(y + r)),
        point(px(x1 - r + k), px(y)),
        point(px(x1), px(y + r - k)),
    );
    pb.line_to(point(px(x1), px(y1 - r)));
    pb.cubic_bezier_to(
        point(px(x1 - r), px(y1)),
        point(px(x1), px(y1 - r + k)),
        point(px(x1 - r + k), px(y1)),
    );
    pb.line_to(point(px(x + r), px(y1)));
    pb.cubic_bezier_to(
        point(px(x), px(y1 - r)),
        point(px(x + r - k), px(y1)),
        point(px(x), px(y1 - r + k)),
    );
    pb.line_to(point(px(x), px(y + r)));
    pb.cubic_bezier_to(
        point(px(x + r), px(y)),
        point(px(x), px(y + r - k)),
        point(px(x + r - k), px(y)),
    );
    pb.close();
    pb.build().ok()
}

/// Project a canonical shackle point `(ux, uy)` as the shackle rotates around the vertical axis of
/// its right leg (`ux = 91.0`) by `swing_rad` (`0` = closed, `π` = exact 180° open mirror).
fn project_shackle_pt(ux: f32, uy: f32, swing_rad: f32) -> (f32, f32) {
    const PIVOT_X: f32 = 91.0;
    let dx = ux - PIVOT_X;
    let cos_a = swing_rad.cos();
    let sin_a = swing_rad.sin();
    let px_u = PIVOT_X + dx * cos_a;
    // Slight perspective drop while swinging across the front; returns cleanly to 0 at 180°.
    let py_u = uy + (-dx / 54.0) * sin_a * 4.5;
    (px_u, py_u)
}

/// Build the U-shaped padlock shackle stroke path in canonical 128×128 coordinates with optional
/// vertical-axis rotation (`swing_rad`) around the right leg.
fn build_shackle_path(
    ox: f32,
    oy: f32,
    s: f32,
    left_bottom_y: f32,
    right_bottom_y: f32,
    stroke_w: f32,
    swing_rad: f32,
) -> Option<gpui_kit::Path> {
    let pt = |ux: f32, uy: f32| -> Point<Pixels> {
        let (rx, ry) = project_shackle_pt(ux, uy, swing_rad);
        point(px(ox + rx * s), px(oy + ry * s))
    };
    let mut pb = PathBuilder::stroke(px(stroke_w * s));
    pb.move_to(pt(37.0, left_bottom_y));
    pb.line_to(pt(37.0, 39.0));
    pb.cubic_bezier_to(pt(64.0, 11.0), pt(37.0, 21.0), pt(49.0, 11.0));
    pb.cubic_bezier_to(pt(91.0, 39.0), pt(79.0, 11.0), pt(91.0, 21.0));
    pb.line_to(pt(91.0, right_bottom_y));
    pb.build().ok()
}

/// Animation / visual state for [`render_hero_padlock`].
#[derive(Clone, Copy)]
pub enum HeroPadlockState {
    /// Static locked padlock (onboarding welcome, About screen).
    Static,
    /// Live lock-screen padlock:
    /// - `opening`: `(started_at, time_scale)` running the full mechanical unlock sequence
    ///   (stiction -> spring pop -> upper metallic bounce -> 180° swing -> end-stopper bounce).
    /// - `revert`: snaps back physically from the exact pose reached on authentication failure.
    LockScreen {
        opening: Option<(Instant, f32)>,
        revert: Option<(PadlockPose, Instant)>,
    },
}

/// Large hero padlock mark (no squircle plate, no decorative ripple circles).
///
/// - `mark_size`: logical pixel size of the padlock itself (e.g. `68.0` on lock screen, `56.0` on
///   onboarding welcome, `44.0` on About).
/// - `with_motion_room`: reserves extra symmetric canvas space around the padlock so the shackle
///   can pop, bounce, and swing a full 180° (+ overshoot) without clipping or shifting center.
pub fn render_hero_padlock(
    mark_size: f32,
    with_motion_room: bool,
    surface_bg: Hsla,
    is_dark: bool,
    state: HeroPadlockState,
) -> impl IntoElement {
    let canvas_w = if with_motion_room {
        mark_size * 2.7
    } else {
        mark_size
    };
    let canvas_h = if with_motion_room {
        mark_size * 1.56
    } else {
        mark_size
    };

    div()
        .flex()
        .items_center()
        .justify_center()
        .w(px(canvas_w))
        .h(px(canvas_h))
        .flex_shrink_0()
        .child(
            canvas(
                |bounds, _, _| bounds,
                move |bounds, _, window, _| {
                    let cx_f = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5;
                    let cy_f = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5;

                    let pose = match state {
                        HeroPadlockState::Static => PadlockPose::default(),
                        HeroPadlockState::LockScreen { opening, revert } => {
                            if let Some((t0, time_scale)) = opening {
                                let elapsed = t0.elapsed().as_secs_f32();
                                let full_dur = (PADLOCK_OPEN_BASE_SECS + 0.08) * time_scale;
                                if elapsed < full_dur {
                                    window.request_animation_frame();
                                }
                                eval_open_pose(elapsed, time_scale)
                            } else if let Some((from_pose, rev_t0)) = revert {
                                let (p, done) =
                                    eval_revert_pose(from_pose, rev_t0.elapsed().as_secs_f32());
                                if !done {
                                    window.request_animation_frame();
                                }
                                p
                            } else {
                                PadlockPose::default()
                            }
                        }
                    };

                    let s = mark_size / 128.0;
                    let ox = cx_f - mark_size * 0.5;
                    let base_oy = cy_f - mark_size * 0.5
                        + if with_motion_room {
                            mark_size * 0.13
                        } else {
                            0.0
                        };
                    let body_oy = base_oy + pose.body_recoil * s;

                    // 1. Shackle with subtle metallic specular glint as it sweeps across the front
                    let glint = pose.swing_rad.sin().max(0.0) * 0.08;
                    let brighten = |hex: u32, delta_l: f32| -> Hsla {
                        let c: Hsla = rgb(hex).into();
                        hsla(c.h, c.s, (c.l + delta_l).clamp(0.0, 0.96), c.a)
                    };
                    let shackle_top_c = if is_dark {
                        brighten(SHACKLE_DARK_TOP, glint)
                    } else {
                        brighten(SHACKLE_LIGHT_TOP, glint)
                    };
                    let shackle_bot_c = if is_dark {
                        brighten(SHACKLE_DARK_BOT, glint * 0.7)
                    } else {
                        brighten(SHACKLE_LIGHT_BOT, glint * 0.7)
                    };

                    let shackle_oy = base_oy - pose.lift * s;
                    let left_end_y = 58.0;
                    let right_end_y = 78.0;
                    if let Some(p) = build_shackle_path(
                        ox,
                        shackle_oy,
                        s,
                        left_end_y,
                        right_end_y,
                        17.0,
                        pose.swing_rad,
                    ) {
                        window.paint_path(
                            p,
                            linear_gradient(
                                180.0,
                                linear_color_stop(shackle_top_c, 0.0),
                                linear_color_stop(shackle_bot_c, 1.0),
                            ),
                        );
                    }
                    // Rounded bottom cap on the free shackle leg once it clears the lock body
                    if pose.lift > 4.0 {
                        let (cap_ux, cap_uy) = project_shackle_pt(37.0, left_end_y, pose.swing_rad);
                        if let Some(cap) =
                            fill_circle(ox + cap_ux * s, shackle_oy + cap_uy * s, 8.5 * s, 18)
                        {
                            window.paint_path(cap, shackle_bot_c);
                        }
                    }

                    // Machined wedge latch notch with soft, icon-matched rounded contours on the
                    // inner side of the free shackle leg. Hidden inside the body when closed,
                    // revealed as the shackle pops up, and mirroring cleanly to the inner side at 180°.
                    if pose.lift > 2.5 {
                        let notch_uy = 52.0;
                        let (leg_ux, leg_uy) = project_shackle_pt(37.0, notch_uy, pose.swing_rad);
                        let cos_a = pose.swing_rad.cos();
                        let vis = cos_a.abs();
                        if vis > 0.12 {
                            let side = cos_a.signum(); // +1 inner-right at 0°, -1 inner-left at 180°
                            let inward = -side;
                            let edge_x = ox + leg_ux * s + side * 8.55 * s;
                            let out_x = edge_x + side * 1.5 * s;
                            let cy = shackle_oy + leg_uy * s;
                            let depth = (5.4 * vis + 0.5) * s;
                            let tip_x = edge_x + inward * depth;

                            let y_top = cy - 6.0 * s;
                            let y_bot = cy + 4.8 * s;
                            let y_tip = cy + 0.3 * s;

                            // Smooth S-fillet into a soft-tipped wedge (zero harsh pinch corners)
                            let mut pb = PathBuilder::fill();
                            pb.move_to(point(px(out_x), px(y_top)));
                            pb.line_to(point(px(edge_x), px(y_top)));
                            // Top flank: tangent to vertical edge -> smoothly curves into wedge tip
                            pb.cubic_bezier_to(
                                point(px(tip_x - inward * 0.7 * s), px(y_tip - 1.1 * s)),
                                point(px(edge_x), px(y_top + 2.4 * s)),
                                point(px(tip_x - inward * 2.2 * s), px(y_tip - 2.3 * s)),
                            );
                            // Soft rounded apex of the wedge
                            pb.cubic_bezier_to(
                                point(px(tip_x - inward * 0.7 * s), px(y_tip + 1.1 * s)),
                                point(px(tip_x + inward * 0.5 * s), px(y_tip - 0.3 * s)),
                                point(px(tip_x + inward * 0.5 * s), px(y_tip + 0.4 * s)),
                            );
                            // Bottom flank: smoothly returns tangent to the vertical shackle edge
                            pb.cubic_bezier_to(
                                point(px(edge_x), px(y_bot)),
                                point(px(tip_x - inward * 2.0 * s), px(y_tip + 2.0 * s)),
                                point(px(edge_x), px(y_bot - 1.9 * s)),
                            );
                            pb.line_to(point(px(out_x), px(y_bot)));
                            pb.close();
                            if let Ok(p) = pb.build() {
                                window.paint_path(p, surface_bg);
                            }
                        }
                    }

                    // 2. Padlock body (moves subtly with mechanical recoil)
                    let body_x = ox + 12.0 * s;
                    let body_y = body_oy + 52.0 * s;
                    let body_w = 104.0 * s;
                    let body_h = 74.0 * s;
                    let body_r = 22.0 * s;
                    if let Some(p) = build_rounded_rect(
                        PathBuilder::fill(),
                        body_x,
                        body_y,
                        body_w,
                        body_h,
                        body_r,
                    ) {
                        window.paint_path(
                            p,
                            linear_gradient(
                                180.0,
                                linear_color_stop(rgb(BODY_TOP), 0.0),
                                linear_color_stop(rgb(BODY_BOT), 1.0),
                            ),
                        );
                    }

                    // Exposed dark shackle socket on the top edge once the left leg pulls free
                    let socket_vis = ((pose.lift - 6.0) / 8.0).clamp(0.0, 1.0);
                    if socket_vis > 0.01
                        && let Some(p) =
                            fill_ellipse(ox + 37.0 * s, body_y + 1.8 * s, 8.6 * s, 2.4 * s, 20)
                    {
                        window.paint_path(
                            p,
                            hsla(
                                0.49,
                                0.35,
                                0.10,
                                socket_vis * if is_dark { 0.42 } else { 0.28 },
                            ),
                        );
                    }

                    // Subtle top-edge inner highlight for large hero crispness
                    if mark_size >= 40.0 {
                        let mut hl = PathBuilder::stroke(px(1.0));
                        hl.move_to(point(px(body_x + body_r * 0.85), px(body_y + 0.75)));
                        hl.line_to(point(
                            px(body_x + body_w - body_r * 0.85),
                            px(body_y + 0.75),
                        ));
                        if let Ok(p) = hl.build() {
                            window.paint_path(
                                p,
                                hsla(0.0, 0.0, 1.0, if is_dark { 0.16 } else { 0.24 }),
                            );
                        }
                    }

                    // 3. Keyhole (exact geometry matching the canonical SVG; cutout in Dark mode)
                    let kh_color: Hsla = if is_dark {
                        surface_bg
                    } else {
                        rgb(KEYHOLE_LIGHT).into()
                    };
                    let kh_cx = ox + 64.0 * s;
                    let kh_head_y = body_oy + 82.0 * s;
                    if let Some(p) = fill_circle(kh_cx, kh_head_y, 12.0 * s, 32) {
                        window.paint_path(p, kh_color);
                    }
                    let stem_w = 13.6 * s;
                    let stem_top = body_oy + 86.0 * s;
                    let stem_bot = body_oy + 102.7 * s;
                    let mut stem = PathBuilder::fill();
                    stem.move_to(point(px(kh_cx - stem_w * 0.5), px(stem_top)));
                    stem.line_to(point(px(kh_cx + stem_w * 0.5), px(stem_top)));
                    stem.line_to(point(px(kh_cx + stem_w * 0.5), px(stem_bot)));
                    stem.line_to(point(px(kh_cx - stem_w * 0.5), px(stem_bot)));
                    stem.close();
                    if let Ok(p) = stem.build() {
                        window.paint_path(p, kh_color);
                    }
                    if let Some(p) = fill_circle(kh_cx, stem_bot, 6.8 * s, 20) {
                        window.paint_path(p, kh_color);
                    }
                },
            )
            .size_full(),
        )
}

/// Minimal fine-outline padlock mark for quiet permanent UI contexts (sidebar header, dialog
/// footers). Matches the crisp stroke weight of Lucide sidebar icons without visual noise.
pub fn render_outline_padlock(size_px: f32, color: Hsla) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .justify_center()
        .w(px(size_px))
        .h(px(size_px))
        .flex_shrink_0()
        .child(
            canvas(
                |bounds, _, _| bounds,
                move |bounds, _, window, _| {
                    let ox = f32::from(bounds.origin.x);
                    let oy = f32::from(bounds.origin.y);
                    let dim = f32::from(bounds.size.width).min(f32::from(bounds.size.height));
                    let s = dim / 128.0;
                    // Fine, consistent ~1.4–1.6px stroke matching adjacent Lucide outline icons
                    let stroke_px = (dim * 0.088).clamp(1.25, 1.75);
                    let stroke_u = stroke_px / s;

                    if let Some(p) = build_shackle_path(ox, oy, s, 54.0, 54.0, stroke_u, 0.0) {
                        window.paint_path(p, color);
                    }

                    if let Some(p) = build_rounded_rect(
                        PathBuilder::stroke(px(stroke_px)),
                        ox + 16.0 * s,
                        oy + 54.0 * s,
                        96.0 * s,
                        64.0 * s,
                        20.0 * s,
                    ) {
                        window.paint_path(p, color);
                    }

                    if let Some(p) = fill_circle(ox + 64.0 * s, oy + 86.0 * s, 8.5 * s, 16) {
                        window.paint_path(p, color);
                    }
                },
            )
            .size_full(),
        )
}
