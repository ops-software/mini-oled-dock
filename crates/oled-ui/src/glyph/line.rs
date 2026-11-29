//! Line glyphs on the 16 x 16 grid, drawn as strokes of 1.25 units with round caps and joins.
//!
//! A glyph is a short list of primitives (segments, arcs, outlines, dots); a point is inked when it lies within half a stroke
//! of one of them, or inside a filled one. Later primitives paint over earlier ones, and a `Gap` clears what came before it,
//! so a badge can cut a clean notch out of the shape it sits on. Nothing here touches the shared shape module the dock uses.

/// Half the stroke, in grid units.
const HALF: f32 = 0.625;

/// One primitive of a line glyph, in grid units.
#[derive(Clone, Copy, Debug)]
pub(crate) enum P {
    /// A segment from (x0, y0) to (x1, y1).
    Seg(f32, f32, f32, f32),
    /// An arc of the circle (cx, cy, r) from angle a0 to a1 degrees, a0 < a1, turning clockwise on screen.
    Arc(f32, f32, f32, f32, f32),
    /// A circle outline (cx, cy, r).
    Ring(f32, f32, f32),
    /// A rounded rectangle outline (x, y, w, h, corner radius).
    Frame(f32, f32, f32, f32, f32),
    /// A capsule outline around the segment (x0, y0, x1, y1) at distance r.
    Pill(f32, f32, f32, f32, f32),
    /// A filled disc (cx, cy, r).
    Dot(f32, f32, f32),
    /// The left half of a filled disc (cx, cy, r).
    HalfDot(f32, f32, f32),
    /// Clears everything painted so far within r of the segment (x0, y0, x1, y1).
    Gap(f32, f32, f32, f32, f32),
}

/// Distance from (u, v) to the segment (ax, ay)-(bx, by).
pub(crate) fn dist_segment(u: f32, v: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let (vx, vy) = (bx - ax, by - ay);
    let (wx, wy) = (u - ax, v - ay);
    let len2 = vx * vx + vy * vy;
    let t = if len2 > 0.0 { ((wx * vx + wy * vy) / len2).clamp(0.0, 1.0) } else { 0.0 };
    let (dx, dy) = (wx - t * vx, wy - t * vy);
    (dx * dx + dy * dy).sqrt()
}

/// Distance from (u, v) to the arc of the circle (cx, cy, r) between a0 and a1 degrees (a0 < a1, clockwise on screen).
pub(crate) fn dist_arc(u: f32, v: f32, cx: f32, cy: f32, r: f32, a0: f32, a1: f32) -> f32 {
    let (dx, dy) = (u - cx, v - cy);
    let angle = dy.atan2(dx).to_degrees();
    if (angle - a0).rem_euclid(360.0) <= a1 - a0 {
        return ((dx * dx + dy * dy).sqrt() - r).abs();
    }
    let end = |a: f32| {
        let a = a.to_radians();
        let (ex, ey) = (cx + r * a.cos() - u, cy + r * a.sin() - v);
        (ex * ex + ey * ey).sqrt()
    };
    end(a0).min(end(a1))
}

/// Distance from (u, v) to the outline of the rounded rectangle (x, y, w, h) with corner radius r.
pub(crate) fn dist_frame(u: f32, v: f32, x: f32, y: f32, w: f32, h: f32, r: f32) -> f32 {
    let (hx, hy) = (w / 2.0 - r, h / 2.0 - r);
    let (qx, qy) = ((u - x - w / 2.0).abs() - hx, (v - y - h / 2.0).abs() - hy);
    let outside = (qx.max(0.0) * qx.max(0.0) + qy.max(0.0) * qy.max(0.0)).sqrt();
    (outside + qx.max(qy).min(0.0) - r).abs()
}

/// Distance from (u, v) to the centre (cx, cy).
pub(crate) fn dist_point(u: f32, v: f32, cx: f32, cy: f32) -> f32 {
    ((u - cx) * (u - cx) + (v - cy) * (v - cy)).sqrt()
}

/// Whether the primitive `p` inks (u, v).
fn hit(p: &P, u: f32, v: f32) -> bool {
    match *p {
        P::Seg(ax, ay, bx, by) => dist_segment(u, v, ax, ay, bx, by) <= HALF,
        P::Arc(cx, cy, r, a0, a1) => dist_arc(u, v, cx, cy, r, a0, a1) <= HALF,
        P::Ring(cx, cy, r) => (dist_point(u, v, cx, cy) - r).abs() <= HALF,
        P::Frame(x, y, w, h, r) => dist_frame(u, v, x, y, w, h, r) <= HALF,
        P::Pill(ax, ay, bx, by, r) => (dist_segment(u, v, ax, ay, bx, by) - r).abs() <= HALF,
        P::Dot(cx, cy, r) => dist_point(u, v, cx, cy) <= r,
        P::HalfDot(cx, cy, r) => u <= cx && dist_point(u, v, cx, cy) <= r,
        P::Gap(..) => false,
    }
}

/// Whether the glyph made of `prims` inks (u, v).
pub(crate) fn ink(prims: &[P], u: f32, v: f32) -> bool {
    let mut on = false;
    for p in prims {
        match *p {
            P::Gap(ax, ay, bx, by, r) => {
                if on && dist_segment(u, v, ax, ay, bx, by) <= r {
                    on = false;
                }
            }
            _ => on = on || hit(p, u, v),
        }
    }
    on
}

/// Redo: undo, mirrored.
pub(super) fn cmd_redo(u: f32, v: f32) -> bool {
    cmd_undo(16.0 - u, v)
}

/// Back: a chevron pointing left.
const NAV_BACK: &[P] = &[P::Seg(10.0, 3.5, 5.5, 8.0), P::Seg(5.5, 8.0, 10.0, 12.5)];
pub(super) fn nav_back(u: f32, v: f32) -> bool {
    ink(NAV_BACK, u, v)
}

/// Forward: a chevron pointing right.
const NAV_FORWARD: &[P] = &[P::Seg(6.0, 3.5, 10.5, 8.0), P::Seg(10.5, 8.0, 6.0, 12.5)];
pub(super) fn nav_forward(u: f32, v: f32) -> bool {
    ink(NAV_FORWARD, u, v)
}

/// Up one level: an arrow pointing up.
const NAV_UP: &[P] = &[P::Seg(8.0, 13.0, 8.0, 3.5), P::Seg(3.5, 8.0, 8.0, 3.5), P::Seg(8.0, 3.5, 12.5, 8.0)];
pub(super) fn nav_up(u: f32, v: f32) -> bool {
    ink(NAV_UP, u, v)
}

/// Refresh: an open circle with an arrow head.
const NAV_REFRESH: &[P] =
    &[P::Arc(8.0, 8.001, 5.0, -0.012, 314.91), P::Seg(13.0, 2.5, 13.0, 5.5), P::Seg(13.0, 5.5, 10.0, 5.5)];
pub(super) fn nav_refresh(u: f32, v: f32) -> bool {
    ink(NAV_REFRESH, u, v)
}

/// Search: a lens with a handle.
const NAV_SEARCH: &[P] = &[P::Ring(7.0, 7.0, 4.25), P::Seg(10.25, 10.25, 13.5, 13.5)];
pub(super) fn nav_search(u: f32, v: f32) -> bool {
    ink(NAV_SEARCH, u, v)
}

/// A small chevron pointing right (path separator, collapsed expander).
const LINE_CHEVRON_RIGHT: &[P] = &[P::Seg(6.5, 4.5, 10.0, 8.0), P::Seg(10.0, 8.0, 6.5, 11.5)];
pub(super) fn line_chevron_right(u: f32, v: f32) -> bool {
    ink(LINE_CHEVRON_RIGHT, u, v)
}

/// A small chevron pointing down (drop-down, open expander).
const LINE_CHEVRON_DOWN: &[P] = &[P::Seg(4.5, 6.5, 8.0, 10.0), P::Seg(8.0, 10.0, 11.5, 6.5)];
pub(super) fn line_chevron_down(u: f32, v: f32) -> bool {
    ink(LINE_CHEVRON_DOWN, u, v)
}

/// A small chevron pointing up (open menu, ascending sort).
const LINE_CHEVRON_UP: &[P] = &[P::Seg(4.5, 9.5, 8.0, 6.0), P::Seg(8.0, 6.0, 11.5, 9.5)];
pub(super) fn line_chevron_up(u: f32, v: f32) -> bool {
    ink(LINE_CHEVRON_UP, u, v)
}

/// A cross (close a tab, clear a field).
const LINE_CLOSE: &[P] = &[P::Seg(4.0, 4.0, 12.0, 12.0), P::Seg(12.0, 4.0, 4.0, 12.0)];
pub(super) fn line_close(u: f32, v: f32) -> bool {
    ink(LINE_CLOSE, u, v)
}

/// A plus (new, new tab).
const LINE_PLUS: &[P] = &[P::Seg(8.0, 3.0, 8.0, 13.0), P::Seg(3.0, 8.0, 13.0, 8.0)];
pub(super) fn line_plus(u: f32, v: f32) -> bool {
    ink(LINE_PLUS, u, v)
}

/// Cut: scissors.
const CMD_CUT: &[P] =
    &[P::Ring(4.5, 11.5, 2.0), P::Ring(11.5, 11.5, 2.0), P::Seg(6.0, 10.0, 11.5, 2.5), P::Seg(10.0, 10.0, 4.5, 2.5)];
pub(super) fn cmd_cut(u: f32, v: f32) -> bool {
    ink(CMD_CUT, u, v)
}

/// Copy: two overlapping pages.
const CMD_COPY: &[P] = &[
    P::Frame(5.5, 5.375, 8.0, 8.5, 1.5),
    P::Seg(3.0, 10.375, 3.0, 3.875),
    P::Arc(4.5, 3.875, 1.5, 180.0, 270.0),
    P::Seg(4.5, 2.375, 10.0, 2.375),
];
pub(super) fn cmd_copy(u: f32, v: f32) -> bool {
    ink(CMD_COPY, u, v)
}

/// Paste: a board with a clip.
const CMD_PASTE: &[P] = &[P::Frame(3.225, 3.319, 9.55, 10.505, 1.432), P::Frame(5.851, 2.125, 4.297, 2.626, 0.955)];
pub(super) fn cmd_paste(u: f32, v: f32) -> bool {
    ink(CMD_PASTE, u, v)
}

/// Rename: a pencil.
const CMD_RENAME: &[P] = &[
    P::Seg(2.5, 13.5, 5.5, 13.5),
    P::Seg(5.5, 13.5, 12.75, 6.25),
    P::Arc(11.77, 5.25, 1.4, -45.585, 45.585),
    P::Seg(12.75, 4.25, 11.75, 3.25),
    P::Arc(10.75, 4.23, 1.4, -135.585, -44.415),
    P::Seg(9.75, 3.25, 2.5, 10.5),
    P::Seg(2.5, 10.5, 2.5, 13.5),
    P::Seg(8.75, 4.25, 11.75, 7.25),
];
pub(super) fn cmd_rename(u: f32, v: f32) -> bool {
    ink(CMD_RENAME, u, v)
}

/// Delete: a bin.
const CMD_DELETE: &[P] = &[
    P::Seg(2.528, 4.422, 13.473, 4.422),
    P::Seg(6.259, 4.422, 6.259, 2.93),
    P::Arc(7.005, 2.93, 0.746, 180.0, 270.0),
    P::Seg(7.005, 2.184, 8.995, 2.184),
    P::Arc(8.995, 2.93, 0.746, -90.0, 0.0),
    P::Seg(9.741, 2.93, 9.741, 4.422),
    P::Seg(4.02, 4.422, 4.717, 12.979),
    P::Arc(5.707, 12.88, 0.995, 89.713, 174.262),
    P::Seg(5.712, 13.875, 10.289, 13.875),
    P::Arc(10.293, 12.88, 0.995, 5.738, 90.287),
    P::Seg(11.284, 12.979, 11.98, 4.422),
];
pub(super) fn cmd_delete(u: f32, v: f32) -> bool {
    ink(CMD_DELETE, u, v)
}

/// Sort: two opposite arrows.
const CMD_SORT: &[P] = &[
    P::Seg(5.0, 3.0, 5.0, 13.0),
    P::Seg(2.75, 10.75, 5.0, 13.0),
    P::Seg(5.0, 13.0, 7.25, 10.75),
    P::Seg(11.0, 13.0, 11.0, 3.0),
    P::Seg(8.75, 5.25, 11.0, 3.0),
    P::Seg(11.0, 3.0, 13.25, 5.25),
];
pub(super) fn cmd_sort(u: f32, v: f32) -> bool {
    ink(CMD_SORT, u, v)
}

/// View: a cell and a line, twice.
const CMD_VIEW: &[P] = &[
    P::Frame(2.5, 3.0, 3.5, 3.5, 0.75),
    P::Frame(2.5, 9.5, 3.5, 3.5, 0.75),
    P::Seg(8.5, 4.75, 13.5, 4.75),
    P::Seg(8.5, 11.25, 13.5, 11.25),
];
pub(super) fn cmd_view(u: f32, v: f32) -> bool {
    ink(CMD_VIEW, u, v)
}

/// Filter: a funnel.
const CMD_FILTER: &[P] = &[
    P::Seg(2.5, 3.5, 13.5, 3.5),
    P::Seg(13.5, 3.5, 9.25, 8.5),
    P::Seg(9.25, 8.5, 9.25, 12.5),
    P::Seg(9.25, 12.5, 6.75, 13.75),
    P::Seg(6.75, 13.75, 6.75, 8.5),
    P::Seg(6.75, 8.5, 2.5, 3.5),
];
pub(super) fn cmd_filter(u: f32, v: f32) -> bool {
    ink(CMD_FILTER, u, v)
}

/// More: three dots.
const LINE_MORE: &[P] = &[P::Dot(3.5, 8.0, 1.1), P::Dot(8.0, 8.0, 1.1), P::Dot(12.5, 8.0, 1.1)];
pub(super) fn line_more(u: f32, v: f32) -> bool {
    ink(LINE_MORE, u, v)
}

/// Information: a circle with an i.
const LINE_INFO: &[P] = &[P::Ring(8.0, 8.0, 5.75), P::Seg(8.0, 7.25, 8.0, 11.25), P::Dot(8.0, 5.0, 0.6)];
pub(super) fn line_info(u: f32, v: f32) -> bool {
    ink(LINE_INFO, u, v)
}

/// Open elsewhere: an arrow leaving a corner.
const LINE_EXTERNAL: &[P] = &[P::Seg(6.0, 3.5, 12.5, 3.5), P::Seg(12.5, 3.5, 12.5, 10.0), P::Seg(12.5, 3.5, 4.0, 12.0)];
pub(super) fn line_external(u: f32, v: f32) -> bool {
    ink(LINE_EXTERNAL, u, v)
}

/// Pin: a push pin.
const LINE_PIN: &[P] = &[
    P::Seg(6.0, 2.5, 10.0, 2.5),
    P::Seg(6.75, 2.5, 6.75, 6.5),
    P::Seg(6.75, 6.5, 4.5, 9.0),
    P::Seg(4.5, 9.0, 11.5, 9.0),
    P::Seg(11.5, 9.0, 9.25, 6.5),
    P::Seg(9.25, 6.5, 9.25, 2.5),
    P::Seg(8.0, 9.0, 8.0, 13.5),
];
pub(super) fn line_pin(u: f32, v: f32) -> bool {
    ink(LINE_PIN, u, v)
}

/// The network: a globe.
const LINE_GLOBE: &[P] = &[
    P::Ring(8.0, 8.0, 5.75),
    P::Seg(2.25, 8.0, 13.75, 8.0),
    P::Seg(8.0, 2.25, 7.278, 3.384),
    P::Seg(7.278, 3.384, 6.763, 4.778),
    P::Seg(6.763, 4.778, 6.453, 6.346),
    P::Seg(6.453, 6.346, 6.35, 8.0),
    P::Seg(6.35, 8.0, 6.453, 9.654),
    P::Seg(6.453, 9.654, 6.762, 11.222),
    P::Seg(6.762, 11.222, 7.278, 12.616),
    P::Seg(7.278, 12.616, 8.0, 13.75),
    P::Seg(8.0, 2.25, 8.722, 3.384),
    P::Seg(8.722, 3.384, 9.237, 4.778),
    P::Seg(9.237, 4.778, 9.547, 6.346),
    P::Seg(9.547, 6.346, 9.65, 8.0),
    P::Seg(9.65, 8.0, 9.547, 9.654),
    P::Seg(9.547, 9.654, 9.238, 11.222),
    P::Seg(9.238, 11.222, 8.722, 12.616),
    P::Seg(8.722, 12.616, 8.0, 13.75),
];
pub(super) fn line_globe(u: f32, v: f32) -> bool {
    ink(LINE_GLOBE, u, v)
}

/// Cloud badge: a cloud outline.
const LINE_CLOUD: &[P] = &[
    P::Seg(5.109, 12.311, 11.317, 12.311),
    P::Arc(11.345, 9.828, 2.483, -82.919, 90.649),
    P::Arc(8.232, 7.721, 3.438, -157.229, -5.953),
    P::Arc(5.086, 9.35, 2.961, -270.462, -90.462),
    P::Seg(5.109, 12.311, 5.109, 12.311),
];
pub(super) fn line_cloud(u: f32, v: f32) -> bool {
    ink(LINE_CLOUD, u, v)
}

/// A folder outline.
const LINE_FOLDER: &[P] = &[
    P::Arc(2.881, 4.353, 0.731, 180.0, 270.0),
    P::Seg(2.881, 3.622, 6.196, 3.622),
    P::Seg(6.196, 3.622, 7.659, 5.084),
    P::Seg(7.659, 5.084, 13.119, 5.084),
    P::Arc(13.119, 5.816, 0.731, -90.0, 0.0),
    P::Seg(13.85, 5.816, 13.85, 12.397),
    P::Arc(13.119, 12.397, 0.731, 0.0, 90.0),
    P::Seg(13.119, 13.128, 2.881, 13.128),
    P::Arc(2.881, 12.397, 0.731, 90.0, 180.0),
    P::Seg(2.15, 12.397, 2.15, 4.353),
];
pub(super) fn line_folder(u: f32, v: f32) -> bool {
    ink(LINE_FOLDER, u, v)
}

/// The processes page: a list with bullets.
const PAGE_PROCESSES: &[P] = &[
    P::Seg(2.5, 4.0, 4.0, 4.0),
    P::Seg(2.5, 8.0, 4.0, 8.0),
    P::Seg(2.5, 12.0, 4.0, 12.0),
    P::Seg(6.5, 4.0, 13.5, 4.0),
    P::Seg(6.5, 8.0, 11.5, 8.0),
    P::Seg(6.5, 12.0, 12.5, 12.0),
];
pub(super) fn page_processes(u: f32, v: f32) -> bool {
    ink(PAGE_PROCESSES, u, v)
}

/// The performance page: a pulse line.
const PAGE_PERFORMANCE: &[P] = &[
    P::Seg(2.15, 8.95, 4.85, 8.95),
    P::Seg(4.85, 8.95, 6.425, 4.9),
    P::Seg(6.425, 4.9, 9.125, 12.1),
    P::Seg(9.125, 12.1, 10.7, 8.95),
    P::Seg(10.7, 8.95, 13.85, 8.95),
];
pub(super) fn page_performance(u: f32, v: f32) -> bool {
    ink(PAGE_PERFORMANCE, u, v)
}

/// The details page: a table frame.
const PAGE_DETAILS: &[P] =
    &[P::Frame(2.5, 2.5, 11.0, 11.0, 1.5), P::Seg(2.5, 6.25, 13.5, 6.25), P::Seg(6.25, 6.25, 6.25, 13.5)];
pub(super) fn page_details(u: f32, v: f32) -> bool {
    ink(PAGE_DETAILS, u, v)
}

/// The settings page: two sliders.
const PAGE_SETTINGS: &[P] = &[
    P::Seg(2.5, 4.5, 7.5, 4.5),
    P::Seg(11.5, 4.5, 13.5, 4.5),
    P::Seg(2.5, 11.5, 4.0, 11.5),
    P::Seg(7.5, 11.5, 13.5, 11.5),
    P::Ring(9.5, 4.5, 1.75),
    P::Ring(5.75, 11.5, 1.75),
];
pub(super) fn page_settings(u: f32, v: f32) -> bool {
    ink(PAGE_SETTINGS, u, v)
}

/// The startup page: an arrow rising to a bar.
const PAGE_STARTUP: &[P] = &[
    P::Seg(3.0, 2.75, 13.0, 2.75),
    P::Seg(8.0, 13.5, 8.0, 5.5),
    P::Seg(4.75, 8.75, 8.0, 5.5),
    P::Seg(8.0, 5.5, 11.25, 8.75),
];
pub(super) fn page_startup(u: f32, v: f32) -> bool {
    ink(PAGE_STARTUP, u, v)
}

/// The services page: stacked layers.
const PAGE_SERVICES: &[P] = &[
    P::Seg(8.0, 2.5, 13.5, 5.0),
    P::Seg(13.5, 5.0, 8.0, 7.5),
    P::Seg(8.0, 7.5, 2.5, 5.0),
    P::Seg(2.5, 5.0, 8.0, 2.5),
    P::Seg(2.5, 8.0, 8.0, 10.5),
    P::Seg(8.0, 10.5, 13.5, 8.0),
    P::Seg(2.5, 11.0, 8.0, 13.5),
    P::Seg(8.0, 13.5, 13.5, 11.0),
];
pub(super) fn page_services(u: f32, v: f32) -> bool {
    ink(PAGE_SERVICES, u, v)
}

/// Run a new task: a frame with a plus.
const CMD_RUN: &[P] = &[P::Frame(2.5, 2.5, 11.0, 11.0, 2.0), P::Seg(8.0, 5.5, 8.0, 10.5), P::Seg(5.5, 8.0, 10.5, 8.0)];
pub(super) fn cmd_run(u: f32, v: f32) -> bool {
    ink(CMD_RUN, u, v)
}

/// Close a window: a window with a cross.
const CMD_CLOSE_WINDOW: &[P] = &[
    P::Frame(2.15, 2.638, 11.7, 10.725, 1.463),
    P::Seg(2.15, 5.563, 13.85, 5.563),
    P::Seg(6.538, 8.0, 9.463, 10.925),
    P::Seg(9.463, 8.0, 6.538, 10.925),
];
pub(super) fn cmd_close_window(u: f32, v: f32) -> bool {
    ink(CMD_CLOSE_WINDOW, u, v)
}

/// End a task: a circle with a cross.
const CMD_END_TASK: &[P] = &[P::Ring(8.0, 8.0, 5.5), P::Seg(6.0, 6.0, 10.0, 10.0), P::Seg(10.0, 6.0, 6.0, 10.0)];
pub(super) fn cmd_end_task(u: f32, v: f32) -> bool {
    ink(CMD_END_TASK, u, v)
}

/// Efficiency mode: a leaf.
const CMD_EFFICIENCY: &[P] = &[
    P::Seg(3.0, 13.0, 3.164, 11.011),
    P::Seg(3.164, 11.011, 3.656, 9.18),
    P::Seg(3.656, 9.18, 4.477, 7.524),
    P::Seg(4.477, 7.524, 5.625, 6.063),
    P::Seg(5.625, 6.063, 7.102, 4.812),
    P::Seg(7.102, 4.812, 8.906, 3.789),
    P::Seg(8.906, 3.789, 11.039, 3.013),
    P::Seg(11.039, 3.013, 13.5, 2.5),
    P::Seg(13.5, 2.5, 13.172, 4.817),
    P::Seg(13.172, 4.817, 12.563, 6.883),
    P::Seg(12.563, 6.883, 11.672, 8.679),
    P::Seg(11.672, 8.679, 10.5, 10.188),
    P::Seg(10.5, 10.188, 9.047, 11.392),
    P::Seg(9.047, 11.392, 7.313, 12.273),
    P::Seg(7.313, 12.273, 5.297, 12.815),
    P::Seg(5.297, 12.815, 3.0, 13.0),
    P::Seg(3.0, 13.0, 3.0, 13.0),
    P::Seg(3.0, 13.0, 8.5, 7.5),
];
pub(super) fn cmd_efficiency(u: f32, v: f32) -> bool {
    ink(CMD_EFFICIENCY, u, v)
}

/// Priority: three rising bars.
const CMD_PRIORITY: &[P] = &[P::Seg(3.5, 13.0, 3.5, 10.0), P::Seg(8.0, 13.0, 8.0, 7.0), P::Seg(12.5, 13.0, 12.5, 3.5)];
pub(super) fn cmd_priority(u: f32, v: f32) -> bool {
    ink(CMD_PRIORITY, u, v)
}

/// Pause: two bars.
const CMD_PAUSE: &[P] = &[P::Seg(5.75, 3.5, 5.75, 12.5), P::Seg(10.25, 3.5, 10.25, 12.5)];
pub(super) fn cmd_pause(u: f32, v: f32) -> bool {
    ink(CMD_PAUSE, u, v)
}

/// Resume: a play triangle, outlined.
const CMD_RESUME: &[P] = &[P::Seg(5.5, 3.5, 12.0, 8.0), P::Seg(12.0, 8.0, 5.5, 12.5), P::Seg(5.5, 12.5, 5.5, 3.5)];
pub(super) fn cmd_resume(u: f32, v: f32) -> bool {
    ink(CMD_RESUME, u, v)
}

/// The details pane: a frame with a vertical divider.
const CMD_DETAILS_PANE: &[P] = &[P::Frame(2.5, 2.5, 11.0, 11.0, 1.5), P::Seg(9.5, 2.5, 9.5, 13.5)];
pub(super) fn cmd_details_pane(u: f32, v: f32) -> bool {
    ink(CMD_DETAILS_PANE, u, v)
}

/// New folder: a folder with a plus at its lower right.
const CMD_NEW_FOLDER: &[P] = &[
    P::Arc(2.881, 4.353, 0.731, 180.0, 270.0),
    P::Seg(2.881, 3.622, 6.196, 3.622),
    P::Seg(6.196, 3.622, 7.659, 5.084),
    P::Seg(7.659, 5.084, 13.119, 5.084),
    P::Arc(13.119, 5.816, 0.731, -90.0, 0.0),
    P::Seg(13.85, 5.816, 13.85, 12.397),
    P::Arc(13.119, 12.397, 0.731, 0.0, 90.0),
    P::Seg(13.119, 13.128, 2.881, 13.128),
    P::Arc(2.881, 12.397, 0.731, 90.0, 180.0),
    P::Seg(2.15, 12.397, 2.15, 4.353),
    P::Gap(11.413, 11.422, 11.413, 11.422, 2.535),
    P::Seg(11.413, 9.959, 11.413, 12.884),
    P::Seg(9.95, 11.422, 12.875, 11.422),
];
pub(super) fn cmd_new_folder(u: f32, v: f32) -> bool {
    ink(CMD_NEW_FOLDER, u, v)
}

/// Undo: an arrow turning left.
const CMD_UNDO: &[P] = &[
    P::Seg(5.5, 3.5, 3.0, 6.25),
    P::Seg(3.0, 6.25, 5.5, 9.0),
    P::Seg(3.0, 6.25, 9.0, 6.25),
    P::Arc(9.0, 9.75, 3.5, -90.0, 90.0),
    P::Seg(9.0, 13.25, 6.5, 13.25),
];
pub(super) fn cmd_undo(u: f32, v: f32) -> bool {
    ink(CMD_UNDO, u, v)
}

/// The accent colour: a circle, its left half filled.
const CMD_ACCENT: &[P] = &[P::Ring(8.0, 8.0, 5.75), P::HalfDot(8.0, 8.0, 5.75)];
pub(super) fn cmd_accent(u: f32, v: f32) -> bool {
    ink(CMD_ACCENT, u, v)
}

/// Link badge: two chain links.
const LINE_LINK_BADGE: &[P] = &[P::Pill(4.6, 11.4, 6.4, 9.6, 1.7), P::Pill(9.6, 6.4, 11.4, 4.6, 1.7)];
pub(super) fn line_link_badge(u: f32, v: f32) -> bool {
    ink(LINE_LINK_BADGE, u, v)
}

/// Locked: a padlock.
const LINE_LOCK: &[P] = &[
    P::Frame(3.5, 7.25, 9.0, 6.25, 1.5),
    P::Seg(5.5, 7.25, 5.5, 5.5),
    P::Arc(8.0, 5.5, 2.5, 180.0, 360.0),
    P::Seg(10.5, 5.5, 10.5, 7.25),
    P::Dot(8.0, 10.25, 0.9),
];
pub(super) fn line_lock(u: f32, v: f32) -> bool {
    ink(LINE_LOCK, u, v)
}

/// Offline: a cloud struck through.
const LINE_CLOUD_OFF: &[P] = &[
    P::Seg(5.109, 12.298, 11.317, 12.298),
    P::Arc(11.345, 9.815, 2.483, -82.919, 90.649),
    P::Arc(8.232, 7.707, 3.438, -157.229, -5.953),
    P::Arc(5.086, 9.337, 2.961, -270.462, -90.462),
    P::Seg(5.109, 12.298, 5.109, 12.298),
    P::Gap(3.916, 3.703, 12.511, 12.298, 1.528),
    P::Seg(3.916, 3.703, 12.511, 12.298),
];
pub(super) fn line_cloud_off(u: f32, v: f32) -> bool {
    ink(LINE_CLOUD_OFF, u, v)
}

/// Collapse the rail: three lines.
const RAIL_COLLAPSE: &[P] = &[P::Seg(2.5, 4.5, 13.5, 4.5), P::Seg(2.5, 8.0, 13.5, 8.0), P::Seg(2.5, 11.5, 13.5, 11.5)];
pub(super) fn rail_collapse(u: f32, v: f32) -> bool {
    ink(RAIL_COLLAPSE, u, v)
}

/// Processor: a chip with two pins per side.
const RES_CPU: &[P] = &[
    P::Frame(4.0, 4.0, 8.0, 8.0, 1.5),
    P::Seg(6.5, 4.0, 6.5, 2.25),
    P::Seg(9.5, 4.0, 9.5, 2.25),
    P::Seg(6.5, 12.0, 6.5, 13.75),
    P::Seg(9.5, 12.0, 9.5, 13.75),
    P::Seg(4.0, 6.5, 2.25, 6.5),
    P::Seg(4.0, 9.5, 2.25, 9.5),
    P::Seg(12.0, 6.5, 13.75, 6.5),
    P::Seg(12.0, 9.5, 13.75, 9.5),
];
pub(super) fn res_cpu(u: f32, v: f32) -> bool {
    ink(RES_CPU, u, v)
}

/// Memory: a module with three notches.
const RES_MEMORY: &[P] = &[
    P::Frame(2.5, 4.5, 11.0, 6.0, 1.5),
    P::Seg(5.0, 10.5, 5.0, 12.5),
    P::Seg(8.0, 10.5, 8.0, 12.5),
    P::Seg(11.0, 10.5, 11.0, 12.5),
];
pub(super) fn res_memory(u: f32, v: f32) -> bool {
    ink(RES_MEMORY, u, v)
}

/// Disk: a drive body with a lower band and a dot.
const RES_DISK: &[P] =
    &[P::Frame(2.15, 3.856, 11.7, 8.288, 1.706), P::Seg(2.15, 9.365, 13.85, 9.365), P::Dot(11.413, 10.779, 0.78)];
pub(super) fn res_disk(u: f32, v: f32) -> bool {
    ink(RES_DISK, u, v)
}

/// Wi-Fi: three arcs and a dot.
const RES_WIFI: &[P] = &[
    P::Arc(8.0, 12.5, 3.0, -130.0, -50.0),
    P::Arc(8.0, 12.5, 5.75, -130.0, -50.0),
    P::Arc(8.0, 12.5, 8.5, -130.0, -50.0),
    P::Dot(8.0, 12.5, 1.1),
];
pub(super) fn res_wifi(u: f32, v: f32) -> bool {
    ink(RES_WIFI, u, v)
}

/// Ethernet: a plug outline with a cable.
const RES_ETHERNET: &[P] = &[
    P::Frame(3.0, 3.0, 10.0, 6.5, 1.5),
    P::Seg(6.0, 3.0, 6.0, 5.5),
    P::Seg(8.0, 3.0, 8.0, 5.5),
    P::Seg(10.0, 3.0, 10.0, 5.5),
    P::Seg(8.0, 9.5, 8.0, 13.5),
];
pub(super) fn res_ethernet(u: f32, v: f32) -> bool {
    ink(RES_ETHERNET, u, v)
}

/// Held order: a list with a fixed bracket.
const HELD_ORDER: &[P] = &[
    P::Seg(2.5, 4.5, 8.5, 4.5),
    P::Seg(2.5, 8.0, 8.5, 8.0),
    P::Seg(2.5, 11.5, 8.5, 11.5),
    P::Seg(11.5, 3.5, 11.5, 12.5),
    P::Seg(10.0, 3.5, 13.0, 3.5),
    P::Seg(10.0, 12.5, 13.0, 12.5),
];
pub(super) fn held_order(u: f32, v: f32) -> bool {
    ink(HELD_ORDER, u, v)
}

/// Every shape of this module with its name, for the tests.
#[cfg(test)]
type Shape = fn(f32, f32) -> bool;

#[cfg(test)]
pub(super) const SHAPES: &[(&str, Shape)] = &[
    ("nav_back", nav_back),
    ("nav_forward", nav_forward),
    ("nav_up", nav_up),
    ("nav_refresh", nav_refresh),
    ("nav_search", nav_search),
    ("line_chevron_right", line_chevron_right),
    ("line_chevron_down", line_chevron_down),
    ("line_chevron_up", line_chevron_up),
    ("line_close", line_close),
    ("line_plus", line_plus),
    ("cmd_cut", cmd_cut),
    ("cmd_copy", cmd_copy),
    ("cmd_paste", cmd_paste),
    ("cmd_rename", cmd_rename),
    ("cmd_delete", cmd_delete),
    ("cmd_sort", cmd_sort),
    ("cmd_view", cmd_view),
    ("cmd_filter", cmd_filter),
    ("line_more", line_more),
    ("line_info", line_info),
    ("line_external", line_external),
    ("line_pin", line_pin),
    ("line_globe", line_globe),
    ("line_cloud", line_cloud),
    ("line_folder", line_folder),
    ("page_processes", page_processes),
    ("page_performance", page_performance),
    ("page_details", page_details),
    ("page_settings", page_settings),
    ("page_startup", page_startup),
    ("page_services", page_services),
    ("cmd_run", cmd_run),
    ("cmd_close_window", cmd_close_window),
    ("cmd_end_task", cmd_end_task),
    ("cmd_efficiency", cmd_efficiency),
    ("cmd_priority", cmd_priority),
    ("cmd_pause", cmd_pause),
    ("cmd_resume", cmd_resume),
    ("cmd_details_pane", cmd_details_pane),
    ("cmd_new_folder", cmd_new_folder),
    ("cmd_undo", cmd_undo),
    ("cmd_accent", cmd_accent),
    ("line_link_badge", line_link_badge),
    ("line_lock", line_lock),
    ("line_cloud_off", line_cloud_off),
    ("rail_collapse", rail_collapse),
    ("res_cpu", res_cpu),
    ("res_memory", res_memory),
    ("res_disk", res_disk),
    ("res_wifi", res_wifi),
    ("res_ethernet", res_ethernet),
    ("held_order", held_order),
    ("cmd_redo", cmd_redo),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_distance_is_to_the_nearest_point() {
        assert!((dist_segment(5.0, 3.0, 0.0, 0.0, 10.0, 0.0) - 3.0).abs() < 1e-5);
        assert!((dist_segment(-3.0, 4.0, 0.0, 0.0, 10.0, 0.0) - 5.0).abs() < 1e-5);
        assert!((dist_segment(1.0, 1.0, 2.0, 2.0, 2.0, 2.0) - 2f32.sqrt()).abs() < 1e-5);
    }

    #[test]
    fn arc_distance_follows_the_arc_then_its_ends() {
        // The top half of a circle of radius 4 at (8, 8): angles 180..360 turn clockwise from the left over the top.
        assert!(dist_arc(8.0, 4.0, 8.0, 8.0, 4.0, 180.0, 360.0) < 1e-4);
        assert!((dist_arc(8.0, 2.0, 8.0, 8.0, 4.0, 180.0, 360.0) - 2.0).abs() < 1e-4);
        // Below the centre the nearest point is an end.
        assert!((dist_arc(8.0, 12.0, 8.0, 8.0, 4.0, 180.0, 360.0) - (16.0f32 + 16.0).sqrt()).abs() < 1e-3);
    }

    #[test]
    fn frame_distance_is_to_the_outline() {
        assert!(dist_frame(2.0, 8.0, 2.0, 2.0, 12.0, 12.0, 1.5) < 1e-5);
        assert!((dist_frame(8.0, 8.0, 2.0, 2.0, 12.0, 12.0, 1.5) - 6.0).abs() < 1e-5);
        assert!((dist_frame(0.0, 8.0, 2.0, 2.0, 12.0, 12.0, 1.5) - 2.0).abs() < 1e-5);
        // The rounded corner is cut: the corner point itself is off the outline.
        assert!(dist_frame(2.0, 2.0, 2.0, 2.0, 12.0, 12.0, 1.5) > 0.4);
    }

    #[test]
    fn a_gap_clears_only_what_came_before() {
        let prims = [P::Seg(2.0, 8.0, 14.0, 8.0), P::Gap(8.0, 8.0, 8.0, 8.0, 2.0), P::Dot(8.0, 8.0, 1.0)];
        assert!(ink(&prims, 3.0, 8.0));
        assert!(!ink(&prims, 8.0, 9.5));
        assert!(ink(&prims, 8.0, 8.4));
    }

    #[test]
    fn half_dot_fills_only_the_left_half() {
        let prims = [P::HalfDot(8.0, 8.0, 4.0)];
        assert!(ink(&prims, 6.0, 8.0));
        assert!(!ink(&prims, 10.0, 8.0));
    }

    #[test]
    fn no_shape_inks_outside_the_artwork_area() {
        let mut bad = Vec::new();
        for (name, shape) in SHAPES {
            for iy in 0..320 {
                for ix in 0..320 {
                    let (u, v) = (ix as f32 * 0.05 + 0.025, iy as f32 * 0.05 + 0.025);
                    if shape(u, v) && !((1.499..=14.501).contains(&u) && (1.499..=14.501).contains(&v)) {
                        bad.push(format!("{name} at {u:.3},{v:.3}"));
                        break;
                    }
                }
            }
        }
        assert!(bad.is_empty(), "{bad:?}");
    }

    #[test]
    fn redo_mirrors_undo() {
        for iy in 0..32 {
            for ix in 0..32 {
                let (u, v) = (ix as f32 * 0.5 + 0.25, iy as f32 * 0.5 + 0.25);
                assert_eq!(cmd_redo(u, v), cmd_undo(16.0 - u, v));
            }
        }
    }
}
