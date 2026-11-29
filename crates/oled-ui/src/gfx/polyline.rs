//! The anti-aliased polyline (PaintCx::polyline): straight segments of a float width drawn by coverage, round joins and
//! caps, an optional dash, clipped like every other drawing call. The coverage of the whole stroke is the largest
//! coverage any of its pieces gives a pixel, and the stroke is blended once, so a join is never darker than the rest.

use super::canvas::Canvas;
use super::pixel::{argb, div255, seg_cov};
use crate::cx::PaintCx;
use crate::theme::Ink;

/// One straight piece of a stroke and how each of its ends closes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Piece {
    pub a: (f32, f32),
    pub b: (f32, f32),
    pub round_a: bool,
    pub round_b: bool,
}

/// The pieces of `points`. A point that is not finite ends the run before it (a gap); each run is one stroke with round
/// joins and caps. With a dash (dash, gap: the same unit as the points) every run restarts its pattern at its first
/// point; a dash keeps round joins inside it and closes flat where the pattern says it stops.
pub(crate) fn pieces(points: &[(f32, f32)], dash: Option<(f32, f32)>) -> Vec<Piece> {
    let mut out = Vec::new();
    for run in points.split(|p| !(p.0.is_finite() && p.1.is_finite())) {
        match (run, dash) {
            ([], _) => {}
            ([p], None) => out.push(Piece { a: *p, b: *p, round_a: true, round_b: true }),
            ([_], Some(_)) => {}
            (run, None) => {
                for w in run.windows(2) {
                    out.push(Piece { a: w[0], b: w[1], round_a: true, round_b: true });
                }
            }
            (run, Some((on, off))) => dashes(run, on, off, &mut out),
        }
    }
    out
}

/// The dashes of one run.
fn dashes(run: &[(f32, f32)], on: f32, off: f32, out: &mut Vec<Piece>) {
    if on <= 0.0 {
        return;
    }
    if off <= 0.0 {
        for w in run.windows(2) {
            out.push(Piece { a: w[0], b: w[1], round_a: true, round_b: true });
        }
        return;
    }
    let period = on + off;
    let (mut s, mut open) = (0.0f32, false);
    for (i, w) in run.windows(2).enumerate() {
        let (a, b) = (w[0], w[1]);
        let len = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        if len <= 0.0 {
            continue;
        }
        let at = |t: f32| (a.0 + (b.0 - a.0) * t / len, a.1 + (b.1 - a.1) * t / len);
        let last = i + 2 == run.len();
        let mut t = 0.0f32;
        while t < len - 1e-4 {
            let phase = (s + t) % period;
            if phase < on {
                let left = on - phase;
                let take = left.min(len - t);
                let ends_here = t + take >= len - 1e-4;
                let goes_on = left > take + 1e-4 && !last;
                out.push(Piece { a: at(t), b: at(t + take), round_a: t == 0.0 && open, round_b: ends_here && goes_on });
                open = ends_here && goes_on;
                t += take;
            } else {
                open = false;
                t += (period - phase).min(len - t);
            }
        }
        s += len;
    }
}

impl Canvas<'_> {
    /// The stroke of `points` (canvas px) `width` px wide in `ink`, premultiplied source-over, inside the buffer and the
    /// clip. `dash` is (dash, gap) in canvas px along the line.
    pub(crate) fn polyline(&mut self, points: &[(f32, f32)], width: f32, ink: Ink, dash: Option<(f32, f32)>) {
        if ink.a == 0 || width.is_nan() || width <= 0.0 {
            return;
        }
        let pcs = pieces(points, dash);
        if pcs.is_empty() {
            return;
        }
        let hw = width / 2.0;
        let (mut cl, mut ct, mut cr, mut cb) = (0, 0, self.w, self.h);
        if let Some(c) = self.clip {
            (cl, ct, cr, cb) = (cl.max(c.left), ct.max(c.top), cr.min(c.right), cb.min(c.bottom));
        }
        let reach = hw + 1.0;
        let bounds = |p: &Piece| {
            (
                ((p.a.0.min(p.b.0) - reach).floor() as i32).max(cl),
                ((p.a.1.min(p.b.1) - reach).floor() as i32).max(ct),
                ((p.a.0.max(p.b.0) + reach).ceil() as i32).min(cr),
                ((p.a.1.max(p.b.1) + reach).ceil() as i32).min(cb),
            )
        };
        let (mut x0, mut y0, mut x1, mut y1) = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
        for p in &pcs {
            let (l, t, r, b) = bounds(p);
            if l < r && t < b {
                (x0, y0, x1, y1) = (x0.min(l), y0.min(t), x1.max(r), y1.max(b));
            }
        }
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let bw = (x1 - x0) as usize;
        let mut cov = vec![0u8; bw * (y1 - y0) as usize];
        // The columns each row can have coverage in: the final pass reads only those.
        let mut reach_x = vec![(i32::MAX, i32::MIN); (y1 - y0) as usize];
        for p in &pcs {
            let (l, t, r, b) = bounds(p);
            if l >= r || t >= b {
                continue;
            }
            for y in t..b {
                let row = (y - y0) as usize * bw;
                let span = &mut reach_x[(y - y0) as usize];
                *span = (span.0.min(l), span.1.max(r));
                for x in l..r {
                    let c = (seg_cov(x, y, p.a, p.b, hw, p.round_a, p.round_b) * 255.0 + 0.5) as u8;
                    let cell = &mut cov[row + (x - x0) as usize];
                    if c > *cell {
                        *cell = c;
                    }
                }
            }
        }
        for y in y0..y1 {
            let row = (y - y0) as usize * bw;
            let (from, to) = reach_x[(y - y0) as usize];
            for x in from..to {
                let c = u32::from(cov[row + (x - x0) as usize]);
                if c > 0 {
                    let a = div255(ink.a * c);
                    if a > 0 {
                        self.blend(x, y, argb(a, ink.rgb.0, ink.rgb.1, ink.rgb.2));
                    }
                }
            }
        }
    }
}

impl PaintCx<'_> {
    /// A stroke through `points` (window coordinates, physical px as floats), `width_logical` wide (converted to device
    /// px as a float), anti-aliased, with round joins and caps, clipped to the current clip. A point that is not finite
    /// is a gap. `dash` is (dash, gap) in logical px along the line.
    pub fn polyline(&mut self, points: &[(f32, f32)], width_logical: f32, ink: Ink, dash: Option<(f32, f32)>) {
        if ink.a == 0 || points.is_empty() {
            return;
        }
        let k = self.scale().scale();
        self.sync_clip();
        let (ox, oy) = (self.origin.x as f32, self.origin.y as f32);
        let local: Vec<(f32, f32)> = points.iter().map(|p| (p.0 - ox, p.1 - oy)).collect();
        self.canvas.polyline(&local, width_logical * k, ink, dash.map(|(d, g)| (d * k, g * k)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::RECT;

    const W: i32 = 80;
    const H: i32 = 40;

    fn draw(points: &[(f32, f32)], width: f32, ink: Ink, dash: Option<(f32, f32)>, clip: Option<RECT>) -> Vec<u32> {
        let mut buf = vec![0u32; (W * H) as usize];
        Canvas { buf: &mut buf, w: W, h: H, clip }.polyline(points, width, ink, dash);
        buf
    }

    fn alpha(buf: &[u32], x: i32, y: i32) -> u32 {
        buf[(y * W + x) as usize] >> 24
    }

    #[test]
    fn a_horizontal_line_adds_up_to_its_width_in_every_column() {
        for y in [20.0f32, 20.25, 20.5, 20.9] {
            let buf = draw(&[(10.0, y), (60.0, y)], 1.5, Ink::white(255), None, None);
            for x in 14..56 {
                let sum: u32 = (0..H).map(|row| alpha(&buf, x, row)).sum();
                let w = sum as f32 / 255.0;
                assert!((w - 1.5).abs() <= 0.1, "y {y} column {x}: {w}");
            }
        }
    }

    #[test]
    fn the_float_width_is_kept_for_thin_and_wide_lines() {
        for width in [0.75f32, 1.0, 1.25, 2.0, 3.0] {
            let buf = draw(&[(10.0, 20.3), (60.0, 20.3)], width, Ink::white(255), None, None);
            let sum: u32 = (0..H).map(|row| alpha(&buf, 30, row)).sum();
            assert!((sum as f32 / 255.0 - width).abs() <= 0.1, "{width}: {}", sum as f32 / 255.0);
        }
    }

    /// The reference of a stroke: the largest coverage of any segment, blended once.
    fn reference(points: &[(f32, f32)], width: f32, a: u32) -> Vec<u32> {
        let mut out = vec![0u32; (W * H) as usize];
        for y in 0..H {
            for x in 0..W {
                let c = points
                    .windows(2)
                    .map(|w| (seg_cov(x, y, w[0], w[1], width / 2.0, true, true) * 255.0 + 0.5) as u32)
                    .max()
                    .unwrap_or(0);
                let a = div255(a * c);
                out[(y * W + x) as usize] = argb(a, 255, 255, 255);
            }
        }
        out
    }

    #[test]
    fn a_zig_zag_has_no_gap_and_no_double_blend_at_its_joins() {
        let zig = [(5.0, 6.0), (15.0, 30.0), (25.0, 6.0), (35.0, 30.0), (45.0, 6.0), (55.0, 30.0)];
        for (width, a) in [(2.0f32, 255u32), (3.0, 128), (1.5, 90)] {
            let buf = draw(&zig, width, Ink::white(a), None, None);
            assert_eq!(buf, reference(&zig, width, a), "width {width} alpha {a}");
            // Pixels well inside the stroke are full everywhere, the joints included.
            for y in 0..H {
                for x in 0..W {
                    let d = zig
                        .windows(2)
                        .map(|w| {
                            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                            let (dx, dy) = (w[1].0 - w[0].0, w[1].1 - w[0].1);
                            let t = (((px - w[0].0) * dx + (py - w[0].1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
                            ((px - w[0].0 - t * dx).powi(2) + (py - w[0].1 - t * dy).powi(2)).sqrt()
                        })
                        .fold(f32::MAX, f32::min);
                    if d <= width / 2.0 - 0.5 {
                        assert_eq!(alpha(&buf, x, y), argb(a, 255, 255, 255) >> 24, "gap at {x},{y} (distance {d})");
                    }
                    assert!(alpha(&buf, x, y) <= a, "double blend at {x},{y}");
                }
            }
        }
    }

    #[test]
    fn caps_are_round_and_reach_half_a_width_past_the_end() {
        let buf = draw(&[(20.0, 20.0), (50.0, 20.0)], 6.0, Ink::white(255), None, None);
        assert!(alpha(&buf, 52, 19) >= 235, "inside the cap");
        assert_eq!(alpha(&buf, 53, 19), 0, "past the cap, 3.5 px from the end");
        assert!(alpha(&buf, 52, 17) < 200, "the cap is round, its corner is not full");
        assert_eq!(alpha(&buf, 52, 16), 0);
        assert!(alpha(&buf, 17, 20) >= 235 && alpha(&buf, 16, 20) == 0);
    }

    #[test]
    fn a_dash_repeats_every_dash_plus_gap() {
        let buf = draw(&[(0.0, 10.5), (70.0, 10.5)], 1.0, Ink::white(255), Some((4.0, 3.0)), None);
        for x in 0..70 {
            let on = x % 7 < 4;
            let a = alpha(&buf, x, 10);
            assert_eq!(a == 255, on, "column {x}: {a}");
            assert!(on || a == 0, "column {x}");
        }
    }

    #[test]
    fn a_dash_round_a_corner_keeps_its_length() {
        // Two legs of 5 px: the first dash (4) ends before the corner, the second (starting at 7) is on the second leg.
        let p = pieces(&[(0.0, 0.0), (5.0, 0.0), (5.0, 10.0)], Some((4.0, 3.0)));
        let len: f32 = p.iter().map(|p| ((p.b.0 - p.a.0).powi(2) + (p.b.1 - p.a.1).powi(2)).sqrt()).sum();
        assert!((len - (4.0 + 4.0 + 1.0)).abs() < 1e-3, "{len}");
        // The dash that crosses the corner is two pieces joined round.
        let q = pieces(&[(0.0, 0.0), (9.0, 0.0), (9.0, 10.0)], Some((4.0, 3.0)));
        let joined: Vec<&Piece> = q.iter().filter(|p| p.round_b).collect();
        assert_eq!(joined.len(), 1);
        assert!(q.iter().any(|p| p.round_a));
    }

    #[test]
    fn the_clip_holds_and_changes_nothing_inside() {
        let pts = [(5.0, 5.0), (40.0, 30.0), (75.0, 8.0)];
        let clip = RECT { left: 20, top: 10, right: 60, bottom: 28 };
        let whole = draw(&pts, 2.5, Ink::white(200), None, None);
        let cut = draw(&pts, 2.5, Ink::white(200), None, Some(clip));
        for y in 0..H {
            for x in 0..W {
                let inside = x >= clip.left && x < clip.right && y >= clip.top && y < clip.bottom;
                let i = (y * W + x) as usize;
                assert_eq!(cut[i], if inside { whole[i] } else { 0 }, "{x},{y}");
            }
        }
    }

    #[test]
    fn a_line_that_leaves_the_buffer_does_not_panic() {
        let _ = draw(&[(-30.0, -5.0), (200.0, 90.0)], 4.0, Ink::white(255), Some((4.0, 3.0)), None);
        let _ = draw(&[(f32::MAX / 4.0, 0.0), (0.0, 1.0)], 4.0, Ink::white(255), None, None);
    }

    #[test]
    fn a_point_that_is_not_finite_is_a_gap() {
        let buf = draw(
            &[(5.0, 20.5), (30.0, 20.5), (f32::NAN, f32::NAN), (50.0, 20.5), (75.0, 20.5)],
            1.0,
            Ink::white(255),
            None,
            None,
        );
        assert_eq!(alpha(&buf, 10, 20), 255);
        assert_eq!(alpha(&buf, 40, 20), 0, "nothing bridges the gap");
        assert_eq!(alpha(&buf, 60, 20), 255);
    }

    #[test]
    fn a_lone_point_is_a_dot() {
        let buf = draw(&[(20.5, 20.5)], 4.0, Ink::white(255), None, None);
        assert_eq!(alpha(&buf, 20, 20), 255);
        assert_eq!(alpha(&buf, 24, 20), 0);
    }

    #[test]
    fn the_ink_is_premultiplied_source_over() {
        let mut buf = vec![argb(255, 10, 20, 30); (W * H) as usize];
        Canvas { buf: &mut buf, w: W, h: H, clip: None }.polyline(
            &[(5.0, 20.5), (70.0, 20.5)],
            1.0,
            Ink { rgb: (200, 100, 50), a: 128 },
            None,
        );
        let want = super::super::pixel::over(argb(255, 10, 20, 30), argb(128, 200, 100, 50));
        assert_eq!(buf[(20 * W + 30) as usize], want);
        assert_eq!(buf[(10 * W + 30) as usize], argb(255, 10, 20, 30));
    }
}
