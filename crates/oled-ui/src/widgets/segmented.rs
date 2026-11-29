//! Segmented (F-K1, P2-kit 2.6): the dock's choice control (R1: settings_view.rs Control::Choice and seg_widths), with
//! pressed and focus states and one Tab stop with roving arrows (SPEC-platform 5.3.5).

use super::icon_button::PreviewState;
use super::paint::{lerp_ink, paint_plate, text_centered, PlateState};
use crate::cx::{EventCx, LayoutCx, PaintCx};
use crate::event::{A11yAction, Event, Key, MouseButton};
use crate::geom::{PointP, RectP, SizeP};
use crate::glyph::Glyph;
use crate::node::{Actions, Focusable, Node, NodeFlags, NodeId, Role, Text, WidgetId};
use crate::screen::Widget;
use crate::theme::{Ink, TypeRole};

/// What a segmented control tells its screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SegOut {
    Selected(usize),
}

/// The track height, the padding each side of a label and the narrowest segment, logical px (settings_view.rs).
const SEG_H: i32 = 24;
const SEG_PAD: i32 = 9;
const SEG_MIN_W: i32 = 30;

/// A row of exclusive options.
pub struct Segmented {
    id: WidgetId,
    label: Text,
    options: Vec<Text>,
    selected: Option<usize>,
    /// The segments' rects, set by layout.
    segs: Vec<RectP>,
    /// The click-language look (opt-in): a 32 px track of 28 px segments.
    click: bool,
    enabled: bool,
    glyphs: Vec<Glyph>,
    tips: Vec<Text>,
    track: RectP,
    look: Option<(usize, PreviewState)>,
}

/// The click-language geometry, logical px: the segment padding at the sides of a label, the track padding, the gap
/// between segments, the segment height, the glyph and its gap to the label, the underline's inset and thickness.
const CLICK_SEG_PAD: i32 = 10;
const CLICK_TRACK_PAD: i32 = 2;
const CLICK_GAP: i32 = 2;
const CLICK_SEG_H: i32 = 28;
const CLICK_GLYPH: i32 = 16;
const CLICK_GLYPH_GAP: i32 = 6;
const UNDERLINE_INSET: i32 = 8;
const UNDERLINE_H: i32 = 2;

impl Segmented {
    pub fn new(id: WidgetId, label: Text, options: Vec<Text>, selected: Option<usize>) -> Segmented {
        Segmented {
            id,
            label,
            options,
            selected,
            segs: Vec::new(),
            click: false,
            enabled: true,
            glyphs: Vec::new(),
            tips: Vec::new(),
            track: RectP::EMPTY,
            look: None,
        }
    }

    /// For galleries: paints segment `i` as hovered or pressed, or the track as focused, without a pointer or a keyboard.
    pub fn preview(&mut self, look: Option<(usize, PreviewState)>) {
        self.look = look;
    }

    /// The click-language look: track 32 high with padding 2 and gap 2, segments 28 high at corner 4, the chosen one
    /// with a plate, a strong label and an accent underline; one ring around the track.
    pub fn set_click_style(&mut self, on: bool) {
        self.click = on;
    }

    /// A glyph before each label (click style); fewer glyphs than options leave the rest without.
    pub fn set_glyphs(&mut self, glyphs: Vec<Glyph>) {
        self.glyphs = glyphs;
    }

    /// The tip of each segment (the view's name and its shortcut, "Name \u{b7} Ctrl+1"); the node's description.
    pub fn set_tips(&mut self, tips: Vec<Text>) {
        self.tips = tips;
    }

    pub fn set_enabled(&mut self, on: bool) {
        self.enabled = on;
    }

    /// The segment label font of the click style: Caption, 600 so that a chosen label does not change the width.
    fn click_font(cx: &mut LayoutCx) -> crate::text::FontId {
        let (scale, ts) = (cx.scale(), cx.tokens().text_scale);
        cx.text().font(TypeRole::Caption, Some(600), scale, ts)
    }

    fn click_widths(&self, cx: &mut LayoutCx) -> Vec<i32> {
        let font = Self::click_font(cx);
        let pad = cx.px(CLICK_SEG_PAD);
        let glyph = cx.px(CLICK_GLYPH + CLICK_GLYPH_GAP);
        let mut out = Vec::with_capacity(self.options.len());
        for (i, o) in self.options.iter().enumerate() {
            let g = if self.glyphs.get(i).is_some() { glyph } else { 0 };
            out.push(cx.text().width(o, font) + 2 * pad + g);
        }
        out
    }

    fn click_total(&self, cx: &mut LayoutCx) -> i32 {
        let widths = self.click_widths(cx);
        let n = widths.len() as i32;
        widths.iter().sum::<i32>() + (n - 1).max(0) * cx.px(CLICK_GAP) + 2 * cx.px(CLICK_TRACK_PAD)
    }

    /// The width the control takes (the click style's track or the plain one's segments): for a screen that places
    /// something to its left, the control being laid out against its right edge.
    pub fn width(&self, cx: &mut LayoutCx) -> i32 {
        if self.click {
            self.click_total(cx)
        } else {
            self.widths(cx).iter().sum()
        }
    }

    pub fn selected(&self) -> Option<usize> {
        self.selected
    }

    pub fn set_selected(&mut self, i: Option<usize>) {
        self.selected = i.filter(|i| *i < self.options.len());
    }

    /// The group's node (slot 0); the segments are slots 1 and up.
    pub fn node_id(&self) -> NodeId {
        NodeId::new(self.id, 0)
    }

    fn seg_node(&self, i: usize) -> NodeId {
        NodeId::new(self.id, i as u32 + 1)
    }

    /// The segment a node of this widget is.
    fn index_of(&self, n: NodeId) -> Option<usize> {
        (n.owner() == self.id && n.slot() >= 1).then(|| n.slot() as usize - 1).filter(|i| *i < self.options.len())
    }

    /// The segment that is the Tab stop: the selected one, else the first.
    fn stop(&self) -> usize {
        self.selected.unwrap_or(0)
    }

    fn widths(&self, cx: &mut LayoutCx) -> Vec<i32> {
        let font = cx.font(TypeRole::Small);
        let (pad, min) = (cx.px(SEG_PAD), cx.px(SEG_MIN_W));
        let mut out = Vec::with_capacity(self.options.len());
        for o in &self.options {
            out.push((cx.text().width(o, font) + 2 * pad).max(min));
        }
        out
    }

    fn select(&mut self, cx: &mut EventCx, i: usize) -> Option<SegOut> {
        cx.set_focus(self.seg_node(i));
        if self.selected == Some(i) {
            return None;
        }
        self.selected = Some(i);
        cx.relayout();
        Some(SegOut::Selected(i))
    }
}

impl Widget for Segmented {
    type Out = SegOut;

    fn layout(&mut self, cx: &mut LayoutCx, rect: RectP) {
        self.segs.clear();
        let track = if self.click {
            let widths = self.click_widths(cx);
            let total = self.click_total(cx);
            let (h, seg_h) = (cx.px(cx.tokens().size.click_h), cx.px(CLICK_SEG_H));
            let (pad, gap) = (cx.px(CLICK_TRACK_PAD), cx.px(CLICK_GAP));
            let top = (rect.t + rect.b) / 2 - h / 2;
            let mut x = rect.r - total + pad;
            for w in widths {
                self.segs.push(RectP::wh(x, top + (h - seg_h) / 2, w, seg_h));
                x += w + gap;
            }
            RectP { l: rect.r - total, t: top, r: rect.r, b: top + h }
        } else {
            let widths = self.widths(cx);
            let total: i32 = widths.iter().sum();
            let h = cx.px(SEG_H);
            let top = (rect.t + rect.b) / 2 - h / 2;
            let mut x = rect.r - total;
            for w in widths {
                self.segs.push(RectP { l: x, t: top, r: x + w, b: top + h });
                x += w;
            }
            RectP { l: rect.r - total, t: top, r: rect.r, b: top + h }
        };
        self.track = track;
        let mut group = Node::new(self.node_id(), Role::RadioGroup, track).label(self.label.clone());
        if !self.enabled {
            group = group.flags(NodeFlags::DISABLED);
        }
        cx.push(group);
        let stop = self.stop();
        for (i, (seg, text)) in self.segs.iter().zip(&self.options).enumerate() {
            let mut flags = NodeFlags::HOVER_FADE;
            if self.click {
                // The click style's ring is around the track, the group's rect.
                flags = flags | NodeFlags::RING_AROUND_PARENT;
            }
            if self.selected == Some(i) {
                flags = flags | NodeFlags::SELECTED;
            }
            if !self.enabled {
                flags = flags | NodeFlags::DISABLED;
            }
            let focus = if !self.enabled {
                Focusable::No
            } else if i == stop {
                Focusable::Tab
            } else {
                Focusable::Roving
            };
            let mut node = Node::new(self.seg_node(i), Role::Radio, *seg)
                .parent(self.node_id())
                .flags(flags)
                .focus(focus)
                .label(text.clone())
                .actions(Actions::CLICK | Actions::FOCUS);
            if let Some(tip) = self.tips.get(i) {
                node = node.description(tip.clone());
            }
            cx.push(node);
        }
    }

    fn paint(&self, cx: &mut PaintCx) {
        if self.click {
            return self.paint_click(cx);
        }
        let (Some(first), Some(last)) = (self.segs.first(), self.segs.last()) else { return };
        let c = cx.tokens().color.clone();
        let track = RectP { l: first.l, r: last.r, ..*first };
        let radius = track.h() / 2;
        cx.fill(track, radius, c.seg_track);
        cx.stroke(track, radius, cx.px(1).max(1), c.seg_rim);
        for (i, (seg, text)) in self.segs.iter().zip(&self.options).enumerate() {
            let id = self.seg_node(i);
            if self.selected == Some(i) {
                cx.fill(*seg, radius, c.fill_selected);
                text_centered(cx, text, TypeRole::Small, *seg, c.fg_on_selected);
            } else {
                let t = cx.hover_t(id);
                let clear = Ink { a: 0, ..c.seg_hot };
                let fill = if cx.pressed(id) { c.fill_press } else { lerp_ink(clear, c.seg_hot, t) };
                cx.fill(*seg, radius, fill);
                let ink = Ink { a: (c.fg_secondary.a + (25.0 * t).round() as u32).min(255), ..c.fg_secondary };
                text_centered(cx, text, TypeRole::Small, *seg, ink);
            }
            if cx.focused(id) {
                cx.focus_ring(*seg, radius, false);
            }
        }
    }

    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Option<SegOut> {
        let i = self.index_of(cx.target()?)?;
        if !self.enabled {
            return None;
        }
        match ev {
            Event::Click { button: MouseButton::Left, .. } | Event::A11y(_, A11yAction::Click) => self.select(cx, i),
            Event::Key { key: Key::ENTER, down: true, .. } => {
                cx.consume();
                self.select(cx, i)
            }
            Event::Key { key: Key::SPACE, down, .. } => {
                cx.consume();
                if *down {
                    None
                } else {
                    self.select(cx, i)
                }
            }
            Event::Key { key, down: true, .. } => {
                let last = self.options.len().checked_sub(1)?;
                let to = match *key {
                    Key::LEFT => i.saturating_sub(1),
                    Key::RIGHT => (i + 1).min(last),
                    Key::HOME => 0,
                    Key::END => last,
                    _ => return None,
                };
                cx.consume();
                self.select(cx, to)
            }
            _ => None,
        }
    }

    fn preferred(&mut self, cx: &mut LayoutCx) -> SizeP {
        if self.click {
            return SizeP { w: self.click_total(cx), h: cx.px(cx.tokens().size.click_h) };
        }
        let widths = self.widths(cx);
        SizeP { w: widths.iter().sum(), h: cx.px(SEG_H) }
    }
}

impl Segmented {
    /// The click-language drawing: the track plate and rim, a plate per segment under the pointer or chosen, the label
    /// in Ink 2 (Ink 1 strong when chosen) and the accent underline of the chosen one; the ring is around the track.
    fn paint_click(&self, cx: &mut PaintCx) {
        let c = cx.tokens().color.clone();
        let radius = cx.px(cx.tokens().radius.s);
        let seg_radius = cx.px(cx.tokens().radius.xs);
        let track = self.track;
        let (fill, rim) =
            if self.enabled { (c.fill_control, c.rim_control) } else { (c.fill_control_off, c.rim_control) };
        cx.fill(track, radius, fill);
        cx.stroke(track, radius, cx.px(1).max(1), rim);
        let (scale, ts) = (cx.env.scale, cx.env.tokens.text_scale);
        let font = cx.res.text.font(TypeRole::Caption, Some(600), scale, ts);
        let normal = cx.res.text.font(TypeRole::Caption, None, scale, ts);
        let mut ring = false;
        for (i, (seg, text)) in self.segs.iter().zip(&self.options).enumerate() {
            let id = self.seg_node(i);
            let chosen = self.selected == Some(i);
            let looks = self.look.filter(|(j, _)| *j == i).map(|(_, s)| s);
            let t = if !self.enabled {
                0.0
            } else if looks == Some(PreviewState::Hover) {
                1.0
            } else {
                cx.hover_t(id)
            };
            let state = if !self.enabled {
                PlateState::Disabled
            } else if cx.pressed(id) || looks == Some(PreviewState::Pressed) {
                PlateState::Pressed
            } else if chosen && t > 0.0 {
                PlateState::SelectedHover
            } else if chosen {
                PlateState::Selected
            } else {
                PlateState::Hover(t)
            };
            // Hover on a segment is the plate alone: the rim belongs to the track.
            match state {
                PlateState::Hover(t) => cx.fill(*seg, seg_radius, c.fill_hover.faded(t)),
                other => paint_plate(cx, *seg, seg_radius, other),
            }
            let ink = if !self.enabled {
                c.fg_disabled
            } else if chosen {
                c.fg_primary
            } else {
                lerp_ink(c.fg_secondary, c.fg_hot, t)
            };
            let g = self.glyphs.get(i).copied();
            let glyph_w = if g.is_some() { cx.px(CLICK_GLYPH + CLICK_GLYPH_GAP) } else { 0 };
            let l = cx.res.text.layout(
                text,
                if chosen { font } else { normal },
                &crate::text::LayoutOpts { max_width: None, trim: crate::text::Trim::None, wrap: false },
            );
            let inner = glyph_w + l.width;
            let x0 = seg.l + (seg.w() - inner) / 2;
            if let Some(g) = g {
                let side = cx.px(CLICK_GLYPH);
                cx.glyph(RectP::wh(x0, seg.t + (seg.h() - side) / 2, side, side), g, ink);
            }
            cx.text(&l, PointP { x: x0 + glyph_w, y: seg.t + (seg.h() - l.height) / 2 }, ink);
            if chosen && self.enabled {
                let (inset, th) = (cx.px(UNDERLINE_INSET), cx.px(UNDERLINE_H).max(1));
                cx.fill(RectP { l: seg.l + inset, t: seg.b - th, r: seg.r - inset, b: seg.b }, 0, c.accent_ui);
            }
            ring |= cx.focused(id);
        }
        if ring {
            cx.focus_ring(track, radius, false);
        } else if matches!(self.look, Some((_, PreviewState::Focus))) {
            let ring = crate::geom::focus_ring(track, radius, cx.env.scale);
            let ink = cx.tokens().color.rim_focus;
            cx.stroke(ring.rect, ring.radius, ring.width, ink);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geom::{PointL, PointP, SizeL};
    use crate::gfx::scale::Scale;
    use crate::harness::Harness;
    use crate::text::{LayoutOpts, TextEngine};
    use crate::theme::Tokens;
    use crate::w3::Canvas;
    use crate::widgets::paint::Host;
    use crate::widgets::toggle::r1;
    use windows::Win32::Foundation::RECT;

    const SIZE: SizeL = SizeL { w: 200, h: 40 };
    const AT: (i32, i32, i32, i32) = (10, 8, 180, 24);
    const OPTS: [&str; 3] = ["Off", "Auto", "Always on"];

    fn harness(dpi: u32, sel: Option<usize>) -> Harness<Host<Segmented>> {
        let s = Segmented::new(WidgetId(1), Text::from("Mode"), OPTS.iter().map(|o| Text::from(*o)).collect(), sel);
        Harness::new(Host::new(s, AT), SIZE, dpi, Tokens::oled())
    }

    /// The dock's Choice drawing (settings_view.rs paint_row and seg_widths), Canvas and the text engine for Surface.
    fn dock_choice(dpi: u32, selected: Option<usize>, hot: Option<usize>) -> Vec<u32> {
        let size = Scale { dpi }.size(SIZE);
        let mut eng = crate::text::engine::GdiTextEngine::new().unwrap();
        r1::buffer(size.w, size.h, dpi, |cv: &mut Canvas, m| {
            let font = eng.font(TypeRole::Small, None, m, 1.0);
            let widths: Vec<i32> = OPTS.iter().map(|o| (eng.width(o, font) + 2 * m.px(9)).max(m.px(30))).collect();
            let (x0, y0, w, h) = AT;
            let right = m.px(x0 + w);
            let (top, sh) = ((m.px(y0) + m.px(y0 + h)) / 2 - m.px(24) / 2, m.px(24));
            let mut x = right - widths.iter().sum::<i32>();
            let parts: Vec<RECT> = widths
                .iter()
                .map(|w| {
                    let r = RECT { left: x, top, right: x + w, bottom: top + sh };
                    x += w;
                    r
                })
                .collect();
            let (first, last) = (parts.first().unwrap(), parts.last().unwrap());
            let track = RECT { left: first.left, right: last.right, ..*first };
            let r = (track.bottom - track.top) / 2;
            cv.fill_rr(track, r, (255, 255, 255), 14);
            cv.stroke_rr(track, r, m.px(1).max(1), 40);
            for (j, (opt, seg)) in OPTS.iter().zip(&parts).enumerate() {
                let seg = *seg;
                let l =
                    eng.layout(opt, font, &LayoutOpts { max_width: None, trim: crate::text::Trim::End, wrap: false });
                let tx = seg.left + (seg.right - seg.left - l.width) / 2;
                let ty = seg.top + ((seg.bottom - seg.top) - l.height) / 2;
                if selected == Some(j) {
                    cv.fill_rr(seg, r, (255, 255, 255), 235);
                    eng.draw(cv, &l, PointP { x: tx, y: ty }, Ink::solid(0, 0, 0));
                } else {
                    let is_hot = hot == Some(j);
                    if is_hot {
                        cv.fill_rr(seg, r, (255, 255, 255), 26);
                    }
                    let a = if is_hot { 195 } else { 170 };
                    eng.draw(cv, &l, PointP { x: tx, y: ty }, Ink::white(a));
                }
            }
        })
    }

    #[test]
    fn segmented_matches_dock_reference() {
        for dpi in [96, 144] {
            // Rest with one selected, and with the third segment hot.
            let mut h = harness(dpi, Some(1));
            let img = h.render();
            assert_eq!(r1::first_diff(&img.px, &dock_choice(dpi, Some(1), None), img.w as i32), None, "rest at {dpi}");
            let mut h = harness(dpi, Some(1));
            h.hover(PointL { x: 170, y: 20 });
            h.advance(300);
            let img = h.render();
            assert_eq!(
                r1::first_diff(&img.px, &dock_choice(dpi, Some(1), Some(2)), img.w as i32),
                None,
                "hot at {dpi}"
            );
        }
    }

    #[test]
    fn segmented_roving() {
        let mut h = harness(96, Some(1));
        h.key("Tab");
        assert_eq!(h.focused(), Some(NodeId::new(WidgetId(1), 2)), "Tab lands on the selected segment");
        h.key("Right");
        assert_eq!(h.screen().outs, [SegOut::Selected(2)]);
        assert_eq!(h.focused(), Some(NodeId::new(WidgetId(1), 3)));
        h.key("Right");
        assert_eq!(h.screen().outs.len(), 1, "the end stops");
        h.key("Home");
        assert_eq!(h.screen().outs.last(), Some(&SegOut::Selected(0)));
        h.key("Left");
        assert_eq!(h.screen().outs.len(), 2);
        // One Tab stop: Tab returns to the selected segment, never to the others.
        h.key("Tab");
        assert_eq!(h.focused(), Some(NodeId::new(WidgetId(1), 1)));
        h.click(PointL { x: 100, y: 20 });
        assert!(h.screen().outs.len() >= 2);
        assert_eq!(h.a11y_dump().lines().next(), Some("RadioGroup \"Mode\""));
    }

    #[test]
    fn the_ring_around_the_track_comes_and_goes_whole() {
        for dpi in [96, 120] {
            let mut s =
                Segmented::new(WidgetId(1), Text::from("Mode"), OPTS.iter().map(|o| Text::from(*o)).collect(), Some(0));
            s.set_click_style(true);
            let mut h = Harness::new(Host::new(s, AT), SIZE, dpi, Tokens::oled());
            h.present();
            h.key("Tab");
            assert_eq!(h.stale(), None, "{dpi} dpi: Tab draws the whole ring");
            h.key("Right");
            assert_eq!(h.stale(), None, "{dpi} dpi: an arrow moves the choice, the ring stays");
            h.click(PointL { x: 2, y: 2 });
            assert_eq!(h.focused(), Some(NodeId::new(WidgetId(1), 2)), "a press beside it keeps the focus");
            assert_eq!(h.stale(), None, "{dpi} dpi: and takes the whole ring away");
            h.key("Tab");
            assert_eq!(h.stale(), None, "{dpi} dpi: Tab shows it again");
            h.set_active(false);
            assert_eq!(h.stale(), None, "{dpi} dpi: an inactive window shows no ring");
            h.set_active(true);
            assert_eq!(h.stale(), None, "{dpi} dpi: an active one shows it again");
        }
    }

    #[test]
    fn nothing_selected_tabs_to_the_first() {
        let mut h = harness(96, None);
        h.key("Tab");
        assert_eq!(h.focused(), Some(NodeId::new(WidgetId(1), 1)));
        h.key("Enter");
        assert_eq!(h.screen().outs, [SegOut::Selected(0)]);
    }
}
