use std::sync::{Arc, OnceLock};
use std::time::Instant;

use gpui_kit::{
    Bounds, Hsla, IntoElement, ParentElement as _, PathBuilder, Pixels, Point, RenderImage,
    Styled as _, Window, canvas, div, hsla, linear_color_stop, linear_gradient, point, px, rgb,
    size,
};

const CANONICAL_SIZE: f32 = 128.0;
const SVG_RASTER_SIZE: u32 = 256;
const LEFT_LEG_X: f32 = 32.5;
const HINGE_LEG_X: f32 = 95.5;
const LEG_RADIUS: f32 = 9.5;
const BODY_TOP_Y: f32 = 48.5;
const FREE_END_Y: f32 = 50.0;
const MOTION_CANVAS_WIDTH_RATIO: f32 = 2.7;
const MOTION_CANVAS_HEIGHT_RATIO: f32 = 1.56;
const MOTION_VERTICAL_OFFSET_RATIO: f32 = 0.13;
const CONTINUOUS_CORNER_HANDLE_RATIO: f32 = 0.625;

const STICTION_END_SECS: f32 = 0.075;
const SHACKLE_LIFT_REST: f32 = 18.5;
const SWING_START_SECS: f32 = 0.240;
const SWING_END_SECS: f32 = 0.500;
const SHACKLE_OPEN_ANGLE: f32 = std::f32::consts::PI;

struct HeroArtwork {
    closed: Arc<RenderImage>,
    body: Arc<RenderImage>,
}

fn hero_artwork(dark: bool) -> &'static HeroArtwork {
    static LIGHT: OnceLock<HeroArtwork> = OnceLock::new();
    static DARK: OnceLock<HeroArtwork> = OnceLock::new();
    let cache = if dark { &DARK } else { &LIGHT };
    cache.get_or_init(|| {
        let svg: &[u8] = if dark {
            include_bytes!("../../../data/icons/src/keepassz-dark.svg")
        } else {
            include_bytes!("../../../data/icons/src/keepassz-light.svg")
        };
        let tree = resvg::usvg::Tree::from_data(svg, &Default::default()).expect("padlock SVG");
        let mut pixmap = tiny_skia::Pixmap::new(SVG_RASTER_SIZE, SVG_RASTER_SIZE).unwrap();
        resvg::render(
            &tree,
            tiny_skia::Transform::identity(),
            &mut pixmap.as_mut(),
        );
        let closed = render_image(&pixmap);
        pixmap.fill(tiny_skia::Color::TRANSPARENT);
        let body = tree.node_by_id("body").expect("padlock body layer");
        // render_node normalizes its bounding box to (0, 0); undo that translation.
        let bbox = body.abs_layer_bounding_box().unwrap();
        let offset = tiny_skia::Transform::from_translate(bbox.x(), bbox.y());
        resvg::render_node(body, offset, &mut pixmap.as_mut()).expect("padlock body bounds");
        HeroArtwork {
            closed,
            body: render_image(&pixmap),
        }
    })
}

fn render_image(pixmap: &tiny_skia::Pixmap) -> Arc<RenderImage> {
    // tiny-skia stores premultiplied RGBA; GPUI takes straight BGRA.
    let pixels = image::RgbaImage::from_fn(pixmap.width(), pixmap.height(), |x, y| {
        let c = pixmap.pixel(x, y).unwrap().demultiply();
        image::Rgba([c.blue(), c.green(), c.red(), c.alpha()])
    });
    Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]))
}

pub const PADLOCK_OPEN_BASE_SECS: f32 = 0.66;

pub const PADLOCK_POP_SECS: f32 = 0.185;

#[derive(Debug, Clone, Copy, Default)]
pub struct PadlockPose {
    pub lift: f32,
    pub swing_rad: f32,
    pub body_recoil: f32,
}

fn eval_shackle_lift_and_recoil(t: f32) -> (f32, f32) {
    if t < STICTION_END_SECS {
        let u = t / STICTION_END_SECS;
        let lift = 1.6 * u * u;
        let recoil = 2.6 * (u * std::f32::consts::FRAC_PI_2).sin();
        (lift, recoil)
    } else if t < PADLOCK_POP_SECS {
        let u = (t - STICTION_END_SECS) / (PADLOCK_POP_SECS - STICTION_END_SECS);
        let pop = 1.0 - (1.0 - u).powi(3);
        let lift = 1.6 + (SHACKLE_LIFT_REST - 1.6) * pop;
        let reaction_impulse = (u * std::f32::consts::PI).sin() * 2.2;
        let recoil = 2.6 * (1.0 - pop) + reaction_impulse;
        (lift, recoil)
    } else {
        let dt = (t - PADLOCK_POP_SECS).min(0.26);
        let decay = (-10.5 * dt).exp();
        let osc = (dt * std::f32::consts::TAU * 9.5).sin();
        let lift = SHACKLE_LIFT_REST + osc * decay * 4.4;
        let recoil = -osc * decay * 1.4;
        (lift, recoil)
    }
}

fn eval_shackle_swing_rad(t: f32) -> f32 {
    if t < SWING_START_SECS {
        0.0
    } else if t < SWING_END_SECS {
        let u = (t - SWING_START_SECS) / (SWING_END_SECS - SWING_START_SECS);
        let curve = if u < 0.28 {
            let k = u / 0.28;
            0.11 * k * k * k
        } else {
            let k = (u - 0.28) / 0.72;
            0.11 + 0.89 * (1.0 - (1.0 - k).powf(2.5))
        };
        SHACKLE_OPEN_ANGLE * curve
    } else {
        let dt = (t - SWING_END_SECS).min(0.24);
        let decay = (-11.0 * dt).exp();
        let osc = (dt * std::f32::consts::TAU * 8.5).sin();
        SHACKLE_OPEN_ANGLE + osc * decay * 0.34
    }
}

pub fn eval_open_pose(elapsed: f32, time_scale: f32) -> PadlockPose {
    let scale = time_scale.max(0.25);
    let t = (elapsed / scale).max(0.0);
    let (lift, body_recoil) = eval_shackle_lift_and_recoil(t);
    let swing_rad = eval_shackle_swing_rad(t);

    PadlockPose {
        lift,
        swing_rad,
        body_recoil,
    }
}

fn eval_revert_pose(from: PadlockPose, elapsed: f32) -> (PadlockPose, bool) {
    const REVERT_DURATION_SECS: f32 = 0.28;
    let t = (elapsed / REVERT_DURATION_SECS).clamp(0.0, 1.0);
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
        let dt = (t - drop_end) * REVERT_DURATION_SECS;
        let impact_scale = (from.lift / SHACKLE_LIFT_REST).clamp(0.30, 1.0);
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

fn build_rounded_rect(
    mut pb: PathBuilder,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
) -> Option<gpui_kit::Path> {
    let r = r.min(w * 0.5).min(h * 0.5);
    let k = r * CONTINUOUS_CORNER_HANDLE_RATIO;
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

fn project_shackle_pt(ux: f32, uy: f32, swing_rad: f32) -> (f32, f32) {
    let dx = ux - HINGE_LEG_X;
    let cos_a = swing_rad.cos();
    let sin_a = swing_rad.sin();
    let px_u = HINGE_LEG_X + dx * cos_a;
    let perspective_drop = (-dx / (HINGE_LEG_X - LEFT_LEG_X)) * sin_a * 4.5;
    (px_u, uy + perspective_drop)
}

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
    pb.move_to(pt(LEFT_LEG_X, left_bottom_y));
    pb.line_to(pt(LEFT_LEG_X, 40.5));
    pb.cubic_bezier_to(pt(64.0, 12.0), pt(LEFT_LEG_X, 24.255), pt(46.045, 12.0));
    pb.cubic_bezier_to(
        pt(HINGE_LEG_X, 40.5),
        pt(81.955, 12.0),
        pt(HINGE_LEG_X, 24.255),
    );
    pb.line_to(pt(HINGE_LEG_X, right_bottom_y));
    pb.build().ok()
}

#[derive(Clone, Copy)]
pub enum HeroPadlockState {
    Static,
    LockScreen {
        opening: Option<(Instant, f32)>,
        revert: Option<(PadlockPose, Instant)>,
    },
}

fn resolve_hero_pose(state: HeroPadlockState, window: &Window) -> PadlockPose {
    match state {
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
                let (pose, done) = eval_revert_pose(from_pose, rev_t0.elapsed().as_secs_f32());
                if !done {
                    window.request_animation_frame();
                }
                pose
            } else {
                PadlockPose::default()
            }
        }
    }
}

fn paint_latch_notch(
    ox: f32,
    shackle_oy: f32,
    s: f32,
    swing_rad: f32,
    travel: f32,
    surface_bg: Hsla,
    window: &mut Window,
) {
    let release = ((travel - 5.0) / 6.0).clamp(0.0, 1.0);
    if release <= 0.0 {
        return;
    }
    let notch_uy = FREE_END_Y - 5.0;
    let (leg_ux, leg_uy) = project_shackle_pt(LEFT_LEG_X, notch_uy, swing_rad);
    let cos_a = swing_rad.cos();
    let visibility = cos_a.abs() * release;
    if visibility <= 0.12 {
        return;
    }

    let side = cos_a.signum();
    let inward = -side;
    let edge_x = ox + leg_ux * s + side * (LEG_RADIUS + 0.05) * s;
    let out_x = edge_x + side * 1.5 * s;
    let cy = shackle_oy + leg_uy * s;
    let depth = (5.4 * visibility + 0.5) * s;
    let tip_x = edge_x + inward * depth;

    let y_top = cy - 6.0 * s;
    let y_bot = cy + 4.8 * s;
    let y_tip = cy + 0.3 * s;

    let mut pb = PathBuilder::fill();
    pb.move_to(point(px(out_x), px(y_top)));
    pb.line_to(point(px(edge_x), px(y_top)));
    pb.cubic_bezier_to(
        point(px(tip_x - inward * 0.7 * s), px(y_tip - 1.1 * s)),
        point(px(edge_x), px(y_top + 2.4 * s)),
        point(px(tip_x - inward * 2.2 * s), px(y_tip - 2.3 * s)),
    );
    pb.cubic_bezier_to(
        point(px(tip_x - inward * 0.7 * s), px(y_tip + 1.1 * s)),
        point(px(tip_x + inward * 0.5 * s), px(y_tip - 0.3 * s)),
        point(px(tip_x + inward * 0.5 * s), px(y_tip + 0.4 * s)),
    );
    pb.cubic_bezier_to(
        point(px(edge_x), px(y_bot)),
        point(px(tip_x - inward * 2.0 * s), px(y_tip + 2.0 * s)),
        point(px(edge_x), px(y_bot - 1.9 * s)),
    );
    pb.line_to(point(px(out_x), px(y_bot)));
    pb.close();
    if let Ok(path) = pb.build() {
        window.paint_path(path, surface_bg);
    }
}

fn paint_exposed_socket(
    ox: f32,
    body_y: f32,
    s: f32,
    travel: f32,
    is_dark: bool,
    window: &mut Window,
) {
    let socket_vis = ((travel - 8.0) / 7.0).clamp(0.0, 1.0);
    if socket_vis > 0.01
        && let Some(path) = fill_ellipse(
            ox + LEFT_LEG_X * s,
            body_y + 1.8 * s,
            LEG_RADIUS * s,
            2.4 * s,
            20,
        )
    {
        window.paint_path(
            path,
            hsla(
                0.49,
                0.35,
                0.10,
                socket_vis * if is_dark { 0.42 } else { 0.28 },
            ),
        );
    }
}

fn paint_moving_shackle(
    ox: f32,
    base_oy: f32,
    s: f32,
    pose: PadlockPose,
    is_dark: bool,
    surface_bg: Hsla,
    window: &mut Window,
) {
    let (shackle_top_c, shackle_bot_c) = if is_dark {
        (rgb(0xb5c6d2), rgb(0x8fa6b5))
    } else {
        (rgb(0x91a3b1), rgb(0x788e9d))
    };
    let shackle_oy = base_oy - pose.lift * s;
    let travel = pose.lift + pose.body_recoil;
    let right_end_y = BODY_TOP_Y + 5.0 + travel;
    if let Some(path) = build_shackle_path(
        ox,
        shackle_oy,
        s,
        FREE_END_Y,
        right_end_y,
        LEG_RADIUS * 2.0,
        pose.swing_rad,
    ) {
        window.paint_path(
            path,
            linear_gradient(
                180.0,
                linear_color_stop(shackle_top_c, 0.0),
                linear_color_stop(shackle_bot_c, 0.72),
            ),
        );
    }

    // Paint the rounded end behind the body so anticipation dip doesn't expose a flat stroke cap.
    let (cap_ux, cap_uy) = project_shackle_pt(LEFT_LEG_X, FREE_END_Y, pose.swing_rad);
    if let Some(cap) = fill_circle(ox + cap_ux * s, shackle_oy + cap_uy * s, LEG_RADIUS * s, 24) {
        window.paint_path(cap, shackle_bot_c);
    }

    paint_latch_notch(
        ox,
        shackle_oy,
        s,
        pose.swing_rad,
        travel,
        surface_bg,
        window,
    );
}

pub fn render_hero_padlock(
    mark_size: f32,
    with_motion_room: bool,
    surface_bg: Hsla,
    is_dark: bool,
    state: HeroPadlockState,
) -> impl IntoElement {
    let canvas_w = if with_motion_room {
        mark_size * MOTION_CANVAS_WIDTH_RATIO
    } else {
        mark_size
    };
    let canvas_h = if with_motion_room {
        mark_size * MOTION_CANVAS_HEIGHT_RATIO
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
                    let pose = resolve_hero_pose(state, window);

                    let s = mark_size / CANONICAL_SIZE;
                    let ox = cx_f - mark_size * 0.5;
                    let base_oy = cy_f - mark_size * 0.5
                        + if with_motion_room {
                            mark_size * MOTION_VERTICAL_OFFSET_RATIO
                        } else {
                            0.0
                        };
                    let body_oy = base_oy + pose.body_recoil * s;

                    let artwork = hero_artwork(is_dark);
                    let image_bounds = Bounds::new(
                        point(px(ox), px(body_oy)),
                        size(px(mark_size), px(mark_size)),
                    );
                    let is_at_rest =
                        pose.lift == 0.0 && pose.swing_rad == 0.0 && pose.body_recoil == 0.0;
                    if is_at_rest {
                        let _ = window.paint_image(
                            image_bounds,
                            image_bounds,
                            Default::default(),
                            artwork.closed.clone(),
                            0,
                            false,
                        );
                        return;
                    }

                    paint_moving_shackle(ox, base_oy, s, pose, is_dark, surface_bg, window);
                    let _ = window.paint_image(
                        image_bounds,
                        image_bounds,
                        Default::default(),
                        artwork.body.clone(),
                        0,
                        false,
                    );
                    let travel = pose.lift + pose.body_recoil;
                    paint_exposed_socket(ox, body_oy + BODY_TOP_Y * s, s, travel, is_dark, window);
                },
            )
            .size_full(),
        )
}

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
                    let s = dim / CANONICAL_SIZE;
                    let stroke_px = (dim * 0.088).clamp(1.25, 1.75);
                    let stroke_u = stroke_px / s;

                    if let Some(p) =
                        build_shackle_path(ox, oy, s, FREE_END_Y, FREE_END_Y, stroke_u, 0.0)
                    {
                        window.paint_path(p, color);
                    }

                    if let Some(p) = build_rounded_rect(
                        PathBuilder::stroke(px(stroke_px)),
                        ox + 11.0 * s,
                        oy + FREE_END_Y * s,
                        106.0 * s,
                        68.0 * s,
                        22.0 * s,
                    ) {
                        window.paint_path(p, color);
                    }

                    if let Some(p) = fill_circle(ox + 64.0 * s, oy + 84.0 * s, 8.5 * s, 16) {
                        window.paint_path(p, color);
                    }
                },
            )
            .size_full(),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn moving_body_matches_the_closed_svg_in_both_themes() {
        for dark in [false, true] {
            let artwork = hero_artwork(dark);
            let closed = artwork.closed.as_bytes(0).unwrap();
            let body = artwork.body.as_bytes(0).unwrap();
            let below_sockets_offset = 130 * 256 * 4;
            assert!(closed[below_sockets_offset..] == body[below_sockets_offset..]);
            let alpha = |pixels: &[u8], x: usize, y: usize| pixels[(256 * y + x) * 4 + 3];
            assert_eq!(alpha(closed, 128, 20), 255);
            assert_eq!(alpha(body, 128, 20), 0);
            assert_eq!(alpha(body, 128, 159), 255);
        }
    }

    #[test]
    fn free_end_clears_the_body_before_swinging_and_hinge_stays_fixed() {
        for ms in 0..=740 {
            let pose = eval_open_pose(ms as f32 / 1000.0, 1.0);
            let (x, y) = project_shackle_pt(LEFT_LEG_X, FREE_END_Y, pose.swing_rad);
            let bottom = y + LEG_RADIUS - pose.lift;
            let top = BODY_TOP_Y + pose.body_recoil;
            if ms <= 75 {
                assert!(bottom > top);
            } else if pose.swing_rad > 0.0 {
                assert!(bottom < top);
            }
            assert_eq!(
                project_shackle_pt(HINGE_LEG_X, FREE_END_Y, pose.swing_rad),
                (HINGE_LEG_X, FREE_END_Y)
            );
            assert!(x + LEG_RADIUS < 64.0 + CANONICAL_SIZE * MOTION_CANVAS_WIDTH_RATIO / 2.0);
        }
    }
}
