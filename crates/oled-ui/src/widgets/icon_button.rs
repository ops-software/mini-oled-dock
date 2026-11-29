//! IconButton (F-K1, P2-kit 2.6): a 28 x 28 glyph button; its tip is the chip text and the accessible name.

use super::button::ButtonOut;
use super::paint::{lerp_ink, paint_plate, PlateState};
use crate::cx::{EventCx, LayoutCx, PaintCx};
use crate::event::{A11yAction, Event, Key, MouseButton};
use crate::geom::{RectP, SizeP};
use crate::glyph::Glyph;
use crate::node::{Actions, Focusable, Node, NodeFlags, NodeId, Role, Text, WidgetId};
use crate::screen::Widget;

/// The side of an icon button: the 1.8.1 control square, or the 32 and 24 logical px sizes of the click language.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IconSize {
    /// The control height (28), corner R_S: what every caller had before the click language.
    #[default]
    Control,
    /// 32 x 32, corner 7.
    Large,
    /// 24 x 24, corner 4.
    Small,
}

/// The ink of a button's glyph at rest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IconInk {
    /// Ink 2: the glyph of a toolbar or a command bar.
    #[default]
    Secondary,
    /// Ink 1: the address row of Folio.
    Primary,
}

/// A state a still frame can show without a pointer or a keyboard (the gallery's pages).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PreviewState {
    Hover,
    Pressed,
    /// The keyboard focus ring.
    Focus,
}

/// The side of the 24 x 24 size, logical px.
const SMALL_SIDE: i32 = 24;

/// A glyph button (28, 32 or 24 square); its tip is the chip text and the accessible name.
pub struct IconButton {
    id: WidgetId,
    glyph: Glyph,
    tip: Text,
    toggled: Option<bool>,
    enabled: bool,
    size: IconSize,
    ink: IconInk,
    /// The tip of the disabled button: why it cannot be used.
    off_tip: Option<Text>,
    look: Option<PreviewState>,
    /// The plate: control_h square, centred in the rect the screen gave.
    plate: RectP,
}

impl IconButton {
    pub fn new(id: WidgetId, glyph: Glyph, tip: Text) -> IconButton {
        IconButton {
            id,
            glyph,
            tip,
            toggled: None,
            enabled: true,
            size: IconSize::Control,
            ink: IconInk::Secondary,
            off_tip: None,
            look: None,
            plate: RectP::EMPTY,
        }
    }

    /// The 32 or 24 logical px size (the default keeps the control height).
    pub fn set_size(&mut self, size: IconSize) {
        self.size = size;
    }

    /// The glyph's ink at rest.
    pub fn set_ink(&mut self, ink: IconInk) {
        self.ink = ink;
    }

    /// The tip a disabled button shows instead of its own: the reason it is off.
    pub fn set_off_tip(&mut self, reason: Option<Text>) {
        self.off_tip = reason;
    }

    /// For galleries: paints the button as hovered, pressed or focused without a pointer or a keyboard.
    pub fn preview(&mut self, look: Option<PreviewState>) {
        self.look = look;
    }

    /// The side in physical px.
    fn side(&self, cx: &LayoutCx) -> i32 {
        match self.size {
            IconSize::Control => cx.px(cx.tokens().size.control_h),
            IconSize::Large => cx.px(cx.tokens().size.click_h),
            IconSize::Small => cx.px(SMALL_SIDE),
        }
    }

    /// Some(on) makes it a toggle button.
    pub fn set_toggled(&mut self, v: Option<bool>) {
        self.toggled = v;
    }

    pub fn set_enabled(&mut self, on: bool) {
        self.enabled = on;
    }

    fn node_id(&self) -> NodeId {
        NodeId::new(self.id, 0)
    }
}

impl Widget for IconButton {
    type Out = ButtonOut;

    fn layout(&mut self, cx: &mut LayoutCx, rect: RectP) {
        let side = self.side(cx);
        let (cx0, cy0) = ((rect.l + rect.r) / 2, (rect.t + rect.b) / 2);
        self.plate = RectP::wh(cx0 - side / 2, cy0 - side / 2, side, side);
        let mut flags = NodeFlags::HOVER_FADE;
        if !self.enabled {
            flags = flags | NodeFlags::DISABLED;
        }
        if self.toggled == Some(true) {
            flags = flags | NodeFlags::CHECKED;
        }
        let focus = if self.enabled { Focusable::Tab } else { Focusable::No };
        let node = Node::new(self.node_id(), Role::Button, self.plate)
            .flags(flags)
            .focus(focus)
            .label(self.tip.clone())
            .description(if self.enabled { self.tip.clone() } else { self.off_tip.clone().unwrap_or(self.tip.clone()) })
            .actions(Actions::CLICK | Actions::FOCUS);
        cx.push(node);
    }

    fn paint(&self, cx: &mut PaintCx) {
        let r = self.plate;
        // A button not laid out (its screen hides it) paints nothing: its glyph would sit on the window's corner.
        if r.is_empty() {
            return;
        }
        let id = self.node_id();
        let radius = cx.px(if self.size == IconSize::Small { cx.tokens().radius.xs } else { cx.tokens().radius.s });
        let icon = cx.px(cx.tokens().size.icon_s);
        let c = &cx.tokens().color;
        let rest_fg = if self.ink == IconInk::Primary { c.fg_primary } else { c.fg_secondary };
        let (hover, control, rim, hot_fg, off_fg) =
            (c.fill_hover, c.fill_control, c.rim_control, c.fg_hot, c.fg_disabled);
        let on = self.toggled == Some(true) && self.enabled;
        let (state, glyph) = if !self.enabled {
            (PlateState::Disabled, off_fg)
        } else if cx.pressed(id) || self.look == Some(PreviewState::Pressed) {
            (PlateState::Pressed, hot_fg)
        } else if self.look == Some(PreviewState::Hover) {
            (PlateState::Hover(1.0), hot_fg)
        } else {
            let t = cx.hover_t(id);
            (PlateState::Hover(t), lerp_ink(rest_fg, hot_fg, t))
        };
        if on {
            // An "on" toggle button keeps its 1.8.1 plate at rest and under the pointer.
            let t = if matches!(state, PlateState::Hover(_)) { cx.hover_t(id) } else { 0.0 };
            let fill = if state == PlateState::Pressed { c.fill_press } else { lerp_ink(control, hover, t) };
            cx.fill(r, radius, fill);
            cx.stroke(r, radius, 1, rim);
        } else {
            paint_plate(cx, r, radius, state);
        }
        let g = RectP::wh(r.l + (r.w() - icon) / 2, r.t + (r.h() - icon) / 2, icon, icon);
        cx.glyph(g, self.glyph, glyph);
        if cx.focused(id) {
            cx.focus_ring(r, radius, false);
        } else if self.look == Some(PreviewState::Focus) {
            let ring = crate::geom::focus_ring(r, radius, cx.env.scale);
            let ink = cx.tokens().color.rim_focus;
            cx.stroke(ring.rect, ring.radius, ring.width, ink);
        }
    }

    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Option<ButtonOut> {
        if cx.target() != Some(self.node_id()) || !self.enabled {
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
        let s = self.side(cx);
        SizeP { w: s, h: s }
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

    fn harness(f: impl FnOnce(&mut IconButton)) -> Harness<Host<IconButton>> {
        let mut b = IconButton::new(WidgetId(1), Glyph::ChevronLeft, Text::from("Back \u{b7} Alt+\u{2190}"));
        f(&mut b);
        Harness::new(Host::new(b, (10, 8, 28, 28)), SizeL { w: 48, h: 44 }, 96, Tokens::oled())
    }

    /// A plate pixel away from the glyph (the top-left corner area), as its blue channel.
    fn plate(h: &mut Harness<Host<IconButton>>) -> u32 {
        let img = h.render();
        img.px[(11 * img.w + 13) as usize] & 0xFF
    }

    #[test]
    fn icon_button_has_tip_as_name() {
        let mut h = harness(|_| {});
        assert_eq!(h.a11y_dump(), "Button \"Back \u{b7} Alt+\u{2190}\" [focusable]\n");
        h.assert_named();
        let n = h.dispatcher().frame.iter().next().cloned().unwrap();
        assert_eq!(n.description.as_deref(), Some("Back \u{b7} Alt+\u{2190}"));
    }

    #[test]
    fn icon_button_states() {
        let mut h = harness(|_| {});
        assert_eq!(plate(&mut h), 0, "no plate at rest");
        h.hover(PointL { x: 24, y: 22 });
        h.advance(200);
        assert_eq!(plate(&mut h), 26, "FILL_HOVER");
        h.input(Input::Down(PointP { x: 24, y: 22 }, MouseButton::Left, 1, Mods::NONE));
        assert_eq!(plate(&mut h), 42, "FILL_PRESS");
        let mut h = harness(|b| b.set_toggled(Some(true)));
        assert_eq!(plate(&mut h), 15, "a toggle that is on: FILL_CONTROL");
        assert!(h.a11y_dump().contains("checked"));
        let mut h = harness(|b| b.set_enabled(false));
        let lit = h.render().px.iter().filter(|p| **p & 0xFF != 0).count();
        assert!(lit > 0 && lit < 60, "the glyph at FG_DISABLED only: {lit}");
        h.key("Tab").key("Enter");
        assert!(h.screen().outs.is_empty());
    }

    #[test]
    fn a_disabled_button_is_hoverable_and_its_tip_gives_the_reason() {
        let mut h = harness(|b| {
            b.set_enabled(false);
            b.set_off_tip(Some(Text::from("Nothing selected")));
        });
        let n = h.dispatcher().frame.iter().next().cloned().unwrap();
        assert_eq!(n.description.as_deref(), Some("Nothing selected"));
        h.hover(PointL { x: 24, y: 22 });
        assert_eq!(h.dispatcher().state.hot, Some(n.id), "a disabled target still receives hover");
        h.advance(200);
        assert_eq!(plate(&mut h), 0, "and shows no plate");
    }

    #[test]
    fn the_large_and_small_sizes_set_the_corner() {
        let mut h = harness(|b| b.set_size(IconSize::Small));
        let n = h.dispatcher().frame.iter().next().cloned().unwrap();
        assert_eq!((n.rect.w(), n.rect.h()), (24, 24));
        let mut h = harness(|b| b.set_size(IconSize::Large));
        let n = h.dispatcher().frame.iter().next().cloned().unwrap();
        assert_eq!((n.rect.w(), n.rect.h()), (32, 32));
        let _ = h.render();
    }

    #[test]
    fn icon_button_clicks() {
        let mut h = harness(|_| {});
        h.click(PointL { x: 24, y: 22 });
        h.key("Tab").key("Enter");
        assert_eq!(h.screen().outs, [ButtonOut::Clicked, ButtonOut::Clicked]);
    }
}
