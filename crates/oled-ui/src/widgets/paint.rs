//! Painting helpers shared by the widgets: the coloured ring (K1a.4) and the plate and ring helpers the widgets build on.

use windows::Win32::Foundation::RECT;

use crate::cx::PaintCx;
use crate::geom::{PointP, RectP};
use crate::model::FgRole;
use crate::theme::{Ink, Tokens, TypeRole};
use crate::w3::{argb, rr_cov, Canvas};

/// The text colour of a role.
pub(crate) fn fg_ink(role: FgRole, t: &Tokens) -> Ink {
    let c = &t.color;
    match role {
        FgRole::Primary => c.fg_primary,
        // fg_hot is the text colour on a hot plate (highlight_text under high contrast): on the plain window it
        // would be black on black, so the plain-window text takes the primary there.
        FgRole::Hot if t.high_contrast => c.fg_primary,
        FgRole::Hot => c.fg_hot,
        FgRole::Secondary => c.fg_secondary,
        FgRole::Tertiary => c.fg_tertiary,
        FgRole::Disabled => c.fg_disabled,
        FgRole::Attention => c.accent_attention,
        FgRole::Danger => c.accent_danger,
    }
}

/// `a` towards `b` by `t` (0..=1): colour and alpha, rounded.
pub(crate) fn lerp_ink(a: Ink, b: Ink, t: f32) -> Ink {
    let l = |x: u32, y: u32| (x as f32 + (y as f32 - x as f32) * t).round().clamp(0.0, 255.0) as u32;
    Ink { rgb: (l(a.rgb.0, b.rgb.0), l(a.rgb.1, b.rgb.1), l(a.rgb.2, b.rgb.2)), a: l(a.a, b.a) }
}

/// One line of text centred in `r` both ways, trimmed to its width; returns the width drawn.
pub(crate) fn text_centered(cx: &mut PaintCx, s: &str, role: TypeRole, r: RectP, ink: Ink) -> i32 {
    let (scale, ts) = (cx.env.scale, cx.env.tokens.text_scale);
    let font = cx.res.text.font(role, None, scale, ts);
    let opts = crate::text::LayoutOpts { max_width: Some(r.w().max(0)), trim: crate::text::Trim::End, wrap: false };
    let l = cx.res.text.layout(s, font, &opts);
    let at = PointP { x: r.l + (r.w() - l.width) / 2, y: r.t + (r.h() - l.height) / 2 };
    cx.text(&l, at, ink);
    l.width
}

/// What a plate target is doing (spec precedence: disabled, pressed, hover, selected, rest). A target has no plate at
/// rest or when disabled: the label's ink says the second.
#[derive(Clone, Copy, Debug, PartialEq)]
#[allow(dead_code)] // the widgets adopt the shared painter as they are restyled
pub(crate) enum PlateState {
    /// No plate.
    Rest,
    /// The pointer is over it; the plate and its rim are faded in to `t` (0..=1, see `PaintCx::hover_t`).
    Hover(f32),
    /// The pointer is down: a plate with no rim.
    Pressed,
    /// A selected row, an "on" toggle, the chosen segment.
    Selected,
    /// Selected and under the pointer.
    SelectedHover,
    /// Selected while the window is inactive.
    SelectedInactive,
    /// A menu button while its menu is open: a plate with its rim.
    Open,
    /// Not usable (it still receives hover for its tooltip): no plate.
    Disabled,
}

/// The plate and rim of a target in `state` over `r` (corner `radius`, physical px), from the click tokens: hover is
/// the hover fill with its 1 px rim, pressed the press fill alone, selected the selected fills (no rim), open the open
/// fill with its rim, rest and disabled nothing.
#[allow(dead_code)] // see PlateState
pub(crate) fn paint_plate(cx: &mut PaintCx, r: RectP, radius: i32, state: PlateState) {
    let rim_w = cx.px(1).max(1);
    // Fill, then the rim, in the inks the state names (each Ink is a small Copy value).
    let (fill, rim) = {
        let c = &cx.tokens().color;
        match state {
            PlateState::Rest | PlateState::Disabled => return,
            PlateState::Hover(t) => {
                let t = t.clamp(0.0, 1.0);
                (c.fill_hover.faded(t), Some(c.rim_hover.faded(t)))
            }
            PlateState::Pressed => (c.fill_press, None),
            PlateState::Selected => (c.fill_row_selected, None),
            PlateState::SelectedHover => (c.fill_row_selected_hot, None),
            PlateState::SelectedInactive => (c.fill_row_selected_inactive, None),
            PlateState::Open => (c.fill_open, Some(c.rim_open)),
        }
    };
    cx.fill(r, radius, fill);
    if let Some(rim) = rim {
        cx.stroke(r, radius, rim_w, rim);
    }
}

/// The selection bar of a row, rail entry or sidebar entry: 3 x 16 logical px, radius 2, at the left edge of `plate`
/// and centred on it vertically, in the accent (white at alpha 128 while the window is inactive).
#[allow(dead_code)] // see PlateState
pub(crate) fn paint_select_bar(cx: &mut PaintCx, plate: RectP, window_active: bool) {
    let c = &cx.tokens().color;
    let ink = if window_active { c.nav_bar } else { Ink { rgb: c.fg_primary.rgb, a: 128 } };
    let (w, h) = (cx.px(3), cx.px(16));
    let top = plate.t + (plate.h() - h) / 2;
    cx.fill(RectP::wh(plate.l, top, w, h), cx.px(2), ink);
}

/// A widget on its own in a Screen, for the widget tests: it fills `rect` (logical px) and collects the outputs.
#[cfg(test)]
pub(crate) struct Host<W: crate::screen::Widget> {
    pub(crate) w: W,
    pub(crate) rect: (i32, i32, i32, i32),
    pub(crate) outs: Vec<W::Out>,
    cmds: crate::command::CommandTable,
}

#[cfg(test)]
impl<W: crate::screen::Widget> Host<W> {
    pub(crate) fn new(w: W, rect: (i32, i32, i32, i32)) -> Host<W> {
        Host { w, rect, outs: Vec::new(), cmds: crate::command::CommandTable::new() }
    }
}

#[cfg(test)]
impl<W: crate::screen::Widget> crate::screen::Screen for Host<W> {
    fn layout(&mut self, cx: &mut crate::cx::LayoutCx, avail: crate::geom::SizeP) -> crate::geom::SizeP {
        let (x, y, w, h) = self.rect;
        self.w.layout(cx, RectP::wh(cx.px(x), cx.px(y), cx.px(w), cx.px(h)));
        avail
    }

    fn paint(&self, cx: &mut PaintCx) {
        self.w.paint(cx);
    }

    fn event(&mut self, cx: &mut crate::cx::EventCx, ev: &crate::event::Event) -> crate::event::Reply {
        if let Some(o) = self.w.event(cx, ev) {
            self.outs.push(o);
        }
        crate::event::Reply::None
    }

    fn commands(&self) -> &crate::command::CommandTable {
        &self.cmds
    }
}

impl Canvas<'_> {
    /// An inner ring of `bw` physical px of the rounded rectangle `rc` in any colour. With white ink it is
    /// Canvas::stroke_rr itself (the dock's ring, pixel for pixel); a coloured ring (high contrast) evaluates the same
    /// coverage per pixel.
    pub(crate) fn stroke_rr_ink(&mut self, rc: RECT, radius: i32, bw: i32, ink: Ink) {
        if ink.a == 0 {
            return;
        }
        if ink.rgb == (255, 255, 255) {
            self.stroke_rr(rc, radius, bw, ink.a);
            return;
        }
        for y in rc.top.max(0)..rc.bottom.min(self.h) {
            for x in rc.left.max(0)..rc.right.min(self.w) {
                let outer = rr_cov(x, y, rc.left, rc.top, rc.right, rc.bottom, radius);
                let inner = rr_cov(x, y, rc.left + bw, rc.top + bw, rc.right - bw, rc.bottom - bw, radius - bw);
                let a = (ink.a as f32 * (outer - inner).max(0.0) + 0.5) as u32;
                if a > 0 {
                    self.blend(x, y, argb(a, ink.rgb.0, ink.rgb.1, ink.rgb.2));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cx::{Env, Res};
    use crate::dispatch::Dispatcher;
    use crate::host::Caption;
    use crate::strings::UiLang;
    use crate::text::GdiTextEngine;
    use crate::theme::SysOverlay;

    const W: i32 = 80;
    const H: i32 = 64;

    fn paint(dpi: u32, tokens: &Tokens, f: impl FnOnce(&mut PaintCx)) -> Vec<u32> {
        let mut disp = Dispatcher::new();
        disp.state.window_active = true;
        let mut res = Res::new(Box::new(GdiTextEngine::new().unwrap()));
        let env = Env {
            scale: crate::geom::Scale { dpi },
            tokens,
            lang: UiLang::EN,
            now_ms: 0,
            caption: Caption::System,
            caption_spike: false,
        };
        let mut buf = vec![0u32; (W * H) as usize];
        {
            let canvas = Canvas { buf: &mut buf, w: W, h: H, clip: None };
            let mut cx = PaintCx::new(env, canvas, PointP { x: 0, y: 0 }, RectP::wh(0, 0, W, H), &disp, &mut res, None);
            f(&mut cx);
        }
        buf
    }

    fn alpha(buf: &[u32], x: i32, y: i32) -> u32 {
        buf[(y * W + x) as usize] >> 24
    }

    const PLATE: RectP = RectP { l: 10, t: 10, r: 50, b: 42 };

    fn plate_px(state: PlateState) -> (u32, u32) {
        let buf = paint(96, &Tokens::oled(), |cx| paint_plate(cx, PLATE, 7, state));
        // The middle of the plate, and the middle of its top edge (the rim row).
        (alpha(&buf, 30, 26), alpha(&buf, 30, 10))
    }

    #[test]
    fn rest_and_disabled_paint_nothing() {
        for s in [PlateState::Rest, PlateState::Disabled] {
            let buf = paint(96, &Tokens::oled(), |cx| paint_plate(cx, PLATE, 7, s));
            assert!(buf.iter().all(|p| *p == 0), "{s:?}");
        }
    }

    #[test]
    fn hover_is_a_plate_with_a_rim_and_fades() {
        // Fill 26; the rim (46) lies over the fill: 46 + 26 * (255 - 46) / 255 = 67.
        let (mid, edge) = plate_px(PlateState::Hover(1.0));
        assert_eq!(mid, 26);
        assert!((edge as i32 - 67).abs() <= 1, "{edge}");
        let (mid, edge) = plate_px(PlateState::Hover(0.5));
        assert!((mid as i32 - 13).abs() <= 1 && edge > mid, "{mid} {edge}");
        let buf = paint(96, &Tokens::oled(), |cx| paint_plate(cx, PLATE, 7, PlateState::Hover(0.0)));
        assert!(buf.iter().all(|p| *p == 0));
    }

    #[test]
    fn pressed_and_selected_states_have_no_rim() {
        for (s, a) in [
            (PlateState::Pressed, 42),
            (PlateState::Selected, 34),
            (PlateState::SelectedHover, 44),
            (PlateState::SelectedInactive, 22),
        ] {
            assert_eq!(plate_px(s), (a, a), "{s:?}");
        }
    }

    #[test]
    fn open_is_a_plate_with_a_rim() {
        // Fill 38, rim 58 over it: 58 + 38 * (255 - 58) / 255 = 87.
        let (mid, edge) = plate_px(PlateState::Open);
        assert_eq!(mid, 38);
        assert!((edge as i32 - 87).abs() <= 1, "{edge}");
    }

    #[test]
    fn the_rim_is_wider_at_a_higher_dpi() {
        let buf = paint(192, &Tokens::oled(), |cx| paint_plate(cx, PLATE, 14, PlateState::Hover(1.0)));
        // 2 device px of rim at 200 %: the second row in is rim too, the third is plate only.
        let (a0, a1, a2) = (alpha(&buf, 30, 10), alpha(&buf, 30, 11), alpha(&buf, 30, 12));
        assert!(a0 > 60 && a1 > 60 && a2 == 26, "{a0} {a1} {a2}");
    }

    #[test]
    fn the_selection_bar_is_3_by_16_in_the_accent() {
        let mut spec = crate::theme::ThemeSpec::oled();
        spec.look.seed.accent = Some(crate::theme::Rgb(0x6C, 0xB6, 0xFF));
        let t = Tokens::resolve(&spec, &SysOverlay::none());
        let buf = paint(96, &t, |cx| paint_select_bar(cx, PLATE, true));
        // The bar spans x 10..13 and y 18..34 (centred in 10..42), fully opaque in the accent.
        let px = |x: i32, y: i32| buf[(y * W + x) as usize];
        assert_eq!(px(11, 26), 0xFF00_0000 | (0x6C << 16) | (0xB6 << 8) | 0xFF);
        assert_eq!(alpha(&buf, 11, 18), 255);
        assert_eq!(alpha(&buf, 11, 33), 255);
        assert_eq!(alpha(&buf, 11, 17), 0);
        assert_eq!(alpha(&buf, 11, 34), 0);
        assert_eq!(alpha(&buf, 13, 26), 0);
        assert_eq!(alpha(&buf, 9, 26), 0);
    }

    #[test]
    fn the_inactive_bar_is_white_at_half() {
        let mut spec = crate::theme::ThemeSpec::oled();
        spec.look.seed.accent = Some(crate::theme::Rgb(0x6C, 0xB6, 0xFF));
        let t = Tokens::resolve(&spec, &SysOverlay::none());
        let buf = paint(96, &t, |cx| paint_select_bar(cx, PLATE, false));
        assert_eq!(buf[(26 * W + 11) as usize], 0x8080_8080);
        let big = paint(192, &t, |cx| paint_select_bar(cx, PLATE, true));
        // 6 x 32 device px at 200 %, centred on the plate.
        assert_eq!(alpha(&big, 10, 26), 255);
        assert_eq!(alpha(&big, 15, 26), 255);
        assert_eq!(alpha(&big, 16, 26), 0);
        assert_eq!(alpha(&big, 9, 26), 0);
        assert_eq!(alpha(&big, 12, 9), 0);
        assert_eq!(alpha(&big, 12, 42), 0);
    }
}
