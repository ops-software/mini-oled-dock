//! TextLink: a short caption-size link ("Show the row"): white text with a thin underline that turns solid under the
//! pointer, where the cursor becomes a hand; pressed it takes the secondary ink; the keyboard ring surrounds it.

use super::button::ButtonOut;
use super::paint::lerp_ink;
use crate::cx::{EventCx, LayoutCx, PaintCx};
use crate::event::{A11yAction, Event, Key, MouseButton};
use crate::geom::{RectP, SizeP};
use crate::node::{Actions, Cursor, Focusable, Node, NodeFlags, NodeId, Role, Text, WidgetId};
use crate::screen::Widget;
use crate::text::{LayoutOpts, Trim};
use crate::theme::{Ink, TypeRole};

/// The underline's alpha at rest and its thickness (logical px); it sits at the bottom of the line box, about 2 px under
/// the baseline.
const UNDERLINE_ALPHA: u32 = 102;
const UNDERLINE_H: i32 = 1;

/// A text link.
pub struct TextLink {
    id: WidgetId,
    label: Text,
    tip: Option<Text>,
    /// The state forced for a still picture.
    show: super::button::ButtonShow,
    rect: RectP,
    /// The text's width in the last layout.
    text_w: i32,
}

impl TextLink {
    pub fn new(id: WidgetId, label: Text) -> TextLink {
        TextLink { id, label, tip: None, show: super::button::ButtonShow::Live, rect: RectP::EMPTY, text_w: 0 }
    }

    pub fn set_label(&mut self, t: Text) {
        self.label = t;
    }

    /// The tooltip and accessible description.
    pub fn set_tip(&mut self, t: Option<Text>) {
        self.tip = t;
    }

    /// Forces a state for a still picture (hover, pressed or the focus ring).
    pub fn show(&mut self, s: super::button::ButtonShow) {
        self.show = s;
    }

    pub fn node_id(&self) -> NodeId {
        NodeId::new(self.id, 0)
    }
}

impl Widget for TextLink {
    type Out = ButtonOut;

    fn layout(&mut self, cx: &mut LayoutCx, rect: RectP) {
        let font = cx.font(TypeRole::Caption);
        self.text_w = cx.text().width(&self.label, font);
        let w = self.text_w.min(rect.w());
        self.rect = RectP { l: rect.l, t: rect.t, r: rect.l + w, b: rect.b };
        let mut node = Node::new(self.node_id(), Role::Link, self.rect)
            .flags(NodeFlags::HOVER_FADE)
            .focus(Focusable::Tab)
            .label(self.label.clone())
            .actions(Actions::CLICK | Actions::FOCUS)
            .cursor(Cursor::Hand);
        if let Some(t) = &self.tip {
            node = node.description(t.clone());
        }
        cx.push(node);
    }

    fn paint(&self, cx: &mut PaintCx) {
        let id = self.node_id();
        let c = cx.tokens().color.clone();
        let hc = cx.tokens().high_contrast;
        let t = if self.show == super::button::ButtonShow::Hover { 1.0 } else { cx.hover_t(id) };
        let pressed = self.show == super::button::ButtonShow::Pressed || cx.pressed(id);
        let base = if hc { c.fg_primary } else { c.fg_hot };
        let ink = if pressed { c.fg_secondary } else { base };
        let line = if pressed { ink } else { lerp_ink(Ink { a: UNDERLINE_ALPHA, ..base }, Ink { a: 255, ..base }, t) };
        let (scale, ts) = (cx.env.scale, cx.env.tokens.text_scale);
        let font = cx.res.text.font(TypeRole::Caption, None, scale, ts);
        let opts = LayoutOpts { max_width: Some(self.rect.w().max(0)), trim: Trim::End, wrap: false };
        let l = cx.res.text.layout(&self.label, font, &opts);
        let at = crate::geom::PointP { x: self.rect.l, y: self.rect.t + (self.rect.h() - l.height) / 2 };
        cx.text(&l, at, ink);
        let h = cx.px(UNDERLINE_H).max(1);
        let y = at.y + l.height - h;
        cx.fill(RectP { l: self.rect.l, t: y, r: self.rect.l + l.width, b: y + h }, 0, line);
        let radius = cx.px(cx.tokens().radius.xs);
        if self.show == super::button::ButtonShow::Focus {
            let ring = crate::geom::focus_ring(self.rect, radius, cx.scale());
            cx.stroke(ring.rect, ring.radius, ring.width, c.rim_focus);
        } else if cx.focused(id) {
            cx.focus_ring(self.rect, radius, false);
        }
    }

    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Option<ButtonOut> {
        if cx.target() != Some(self.node_id()) {
            return None;
        }
        match ev {
            Event::Click { button: MouseButton::Left, .. } => Some(ButtonOut::Clicked),
            Event::Key { key: Key::ENTER, down: true, .. } => {
                cx.consume();
                Some(ButtonOut::Clicked)
            }
            Event::Key { key: Key::SPACE, down, .. } => {
                cx.consume();
                (!*down).then_some(ButtonOut::Clicked)
            }
            Event::A11y(_, A11yAction::Click) => Some(ButtonOut::Clicked),
            _ => None,
        }
    }

    fn preferred(&mut self, cx: &mut LayoutCx) -> SizeP {
        let font = cx.font(TypeRole::Caption);
        let w = cx.text().width(&self.label, font);
        SizeP { w, h: cx.px(TypeRole::Caption.spec().line) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dispatch::Input;
    use crate::event::Mods;
    use crate::geom::{PointL, PointP, SizeL};
    use crate::harness::Harness;
    use crate::theme::Tokens;
    use crate::widgets::paint::Host;

    fn harness(f: impl FnOnce(&mut TextLink)) -> Harness<Host<TextLink>> {
        let mut l = TextLink::new(WidgetId(1), Text::from("Show the row"));
        f(&mut l);
        Harness::new(Host::new(l, (10, 8, 100, 20)), SizeL { w: 130, h: 40 }, 96, Tokens::oled())
    }

    /// The brightest blue channel in a column-wide band of rows y0..y1 over the link's width: the underline or the text.
    fn row_max(h: &mut Harness<Host<TextLink>>, y: usize) -> u32 {
        let img = h.render();
        (10..60).map(|x| img.px[y * img.w as usize + x] & 0xFF).max().unwrap()
    }

    /// The row of the underline: the one row below the text that carries a uniform line.
    fn underline_row(h: &mut Harness<Host<TextLink>>) -> usize {
        let img = h.render();
        (8..28).rev().find(|y| (12..50).all(|x| img.px[*y * img.w as usize + x] & 0xFF > 60)).expect("an underline row")
    }

    #[test]
    fn the_underline_is_faint_at_rest_solid_under_the_pointer_and_the_cursor_is_a_hand() {
        let mut h = harness(|_| {});
        let y = underline_row(&mut h);
        assert_eq!(row_max(&mut h, y), 102, "1 px at alpha 102");
        assert!(h.a11y_dump().contains("Link \"Show the row\""), "{}", h.a11y_dump());
        h.hover(PointL { x: 30, y: 18 });
        h.advance(200);
        assert_eq!(row_max(&mut h, y), 255);
        let n = h.dispatcher().frame.iter().next().cloned().unwrap();
        assert_eq!(n.cursor, Cursor::Hand);
    }

    #[test]
    fn pressed_takes_the_secondary_ink_and_a_click_or_enter_follows() {
        let mut h = harness(|_| {});
        let y = underline_row(&mut h);
        h.input(Input::Down(PointP { x: 30, y: 18 }, MouseButton::Left, 1, Mods::NONE));
        assert_eq!(row_max(&mut h, y), 170, "Ink 2");
        let mut h = harness(|_| {});
        h.click(PointL { x: 30, y: 18 });
        h.key("Tab").key("Enter");
        assert_eq!(h.screen().outs, [ButtonOut::Clicked, ButtonOut::Clicked]);
    }

    #[test]
    fn the_ring_shows_on_keyboard_focus() {
        let mut h = harness(|_| {});
        let before = h.render().px.iter().filter(|p| **p & 0xFF != 0).count();
        h.key("Tab");
        let after = h.render().px.iter().filter(|p| **p & 0xFF != 0).count();
        assert!(after > before + 60, "{before} -> {after}");
    }
}
