//! Button (F-K1, P2-kit 2.6): the text buttons of the suite. Secondary (the old plate, now the same look as Plate),
//! Primary (white plate, black label), Dialog (the secondary button of a dialog), Plate (a plate that carries a rim at
//! rest), Command (glyph and label, no plate until the pointer comes), Menu (a command with a chevron), Destructive (a
//! command that turns danger under the pointer) and Toggle (a command with an on state). Every kind: a disabled one
//! still receives the pointer so its tooltip can say why, and the ring shows on keyboard focus.

use super::paint::lerp_ink;
use crate::cx::{EventCx, LayoutCx, PaintCx};
use crate::event::{A11yAction, Event, Key, MouseButton};
use crate::geom::{self, RectP, SizeP};
use crate::glyph::Glyph;
use crate::model::Align;
use crate::node::{Actions, Focusable, Node, NodeFlags, NodeId, Role, Text, WidgetId};
use crate::screen::Widget;
use crate::text::Trim;
use crate::theme::{ColorTokens, Ink, TypeRole};

/// What a button looks like. Matched exhaustively only inside the kit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    /// The earlier secondary button: painted as Plate.
    Secondary,
    Primary,
    /// The secondary button of a dialog.
    Dialog,
    /// A plate button (control fill and rim at rest): "New", "Run new task".
    Plate,
    /// Glyph and label, no plate at rest.
    Command,
    /// A command with a chevron after the label.
    Menu,
    /// A command whose hover and press are danger.
    Destructive,
    /// A command with an on state: plate, underline and accent glyph.
    Toggle,
}

impl ButtonKind {
    /// A control with a plate and a rim at rest (and the rim greys out when it is disabled).
    fn is_plate(self) -> bool {
        matches!(self, ButtonKind::Secondary | ButtonKind::Plate)
    }

    /// Horizontal padding, logical px.
    fn pad(self) -> i32 {
        match self {
            ButtonKind::Primary | ButtonKind::Dialog => 16,
            ButtonKind::Secondary | ButtonKind::Plate => 12,
            _ => 10,
        }
    }

    /// Narrowest width, logical px (0: the content decides).
    fn min_w(self) -> i32 {
        match self {
            ButtonKind::Primary | ButtonKind::Dialog => 88,
            _ => 0,
        }
    }

    fn type_role(self) -> TypeRole {
        if self == ButtonKind::Primary {
            TypeRole::BodyStrong
        } else {
            TypeRole::Body
        }
    }
}

/// What a button (or an IconButton) tells its screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonOut {
    Clicked,
}

/// A state forced for a still picture (the gallery): the pointer and the keyboard are not there to make it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ButtonShow {
    #[default]
    Live,
    Hover,
    Pressed,
    /// The menu of a menu button is open.
    Open,
    /// The keyboard focus ring.
    Focus,
}

/// Gap between a glyph and the label, and between the label and the chevron; the chevron's size (logical px).
const GLYPH_GAP: i32 = 8;
const CHEVRON_GAP: i32 = 4;
const CHEVRON: i32 = 12;
/// The on-state underline: inset from both ends, thickness (logical px).
const UNDERLINE_INSET: i32 = 10;
const UNDERLINE_H: i32 = 2;

/// The measured parts of a button, physical px.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Metrics {
    pub label_w: i32,
    pub content_w: i32,
    pub total_w: i32,
}

/// The size of a button of `kind` with `glyph` and `chevron` around `label`.
pub(crate) fn measure(cx: &mut LayoutCx, kind: ButtonKind, glyph: bool, chevron: bool, label: &str) -> Metrics {
    let font = cx.font(kind.type_role());
    let label_w = cx.text().width(label, font);
    let mut content_w = label_w;
    if glyph {
        content_w += cx.px(cx.tokens().size.icon_s) + cx.px(GLYPH_GAP);
    }
    if chevron {
        content_w += cx.px(CHEVRON_GAP) + cx.px(CHEVRON);
    }
    let total_w = (content_w + 2 * cx.px(kind.pad())).max(cx.px(kind.min_w()));
    Metrics { label_w, content_w, total_w }
}

/// The height of a button of `kind`, physical px.
pub(crate) fn height(cx: &LayoutCx, kind: ButtonKind) -> i32 {
    let size = &cx.tokens().size;
    cx.px(if kind == ButtonKind::Secondary { size.control_h } else { size.click_h })
}

/// What one button shows.
pub(crate) struct Face<'a> {
    pub kind: ButtonKind,
    pub label: &'a str,
    pub glyph: Option<Glyph>,
    pub chevron: bool,
    pub enabled: bool,
    pub on: bool,
    pub open: bool,
    /// The label in the danger colour (a button that is not Destructive but says something that cannot be undone).
    pub danger: bool,
    pub busy: bool,
    pub show: ButtonShow,
    /// The button sits on a panel that is a Highlight plate under high contrast: its text is HighlightText at rest too.
    pub on_band: bool,
    pub metrics: Metrics,
}

/// The colours of one button in one state.
struct Look {
    fill: Option<Ink>,
    rim: Option<Ink>,
    glyph: Ink,
    label: Ink,
    chevron: Ink,
}

/// The colours of `f`: precedence disabled, pressed, hover, on or open, rest. `t` is the hover fade, 0..=1.
fn look(f: &Face, c: &ColorTokens, hc: bool, t: f32, pressed: bool, open: bool) -> Look {
    // The ink a label and a glyph take on a plate; on the plain window the plate is clear and the text stays Ink 1.
    let on_plate = if hc { c.fg_hot } else { c.fg_primary };
    let tertiary_hot = if hc { c.fg_hot } else { c.fg_tertiary };
    // Under high contrast the plates are Highlight, so the text turns to HighlightText with the plate.
    let hc_t = |heat: f32| if hc { heat } else { 0.0 };
    let one = |ink: Ink| Look { fill: None, rim: None, glyph: ink, label: ink, chevron: ink };
    let live = f.enabled && !f.busy;
    let mut l = if !f.enabled {
        let rim_off = if hc { c.fg_disabled } else { c.rim_control.with_a(26) };
        let (fill, rim) = match f.kind {
            k if k.is_plate() || k == ButtonKind::Dialog => (Some(c.fill_control_off), Some(rim_off)),
            ButtonKind::Primary if hc => (Some(c.fill_control_off), Some(rim_off)),
            ButtonKind::Primary => (Some(c.fill_selected.with_a(31)), None),
            _ => (None, None),
        };
        Look { fill, rim, ..one(c.fg_disabled) }
    } else if f.busy {
        let (fill, rim) = match f.kind {
            ButtonKind::Primary => (Some(c.fill_selected), None),
            ButtonKind::Dialog => (Some(c.fill_dialog), Some(c.rim_dialog)),
            k if k.is_plate() => (Some(c.fill_control), Some(c.rim_control)),
            _ => (None, None),
        };
        let ink = if f.kind == ButtonKind::Primary { Ink { a: 170, ..c.fg_on_selected } } else { c.fg_secondary };
        Look { fill, rim, ..one(ink) }
    } else {
        match f.kind {
            ButtonKind::Primary => {
                let fill =
                    if pressed { c.fill_selected_press } else { lerp_ink(c.fill_selected, c.fill_selected_hot, t) };
                Look { fill: Some(fill), ..one(c.fg_on_selected) }
            }
            ButtonKind::Dialog => {
                let (fill, rim) = if pressed {
                    (c.fill_dialog_press, None)
                } else {
                    (lerp_ink(c.fill_dialog, c.fill_dialog_hot, t), Some(lerp_ink(c.rim_dialog, c.rim_dialog_hot, t)))
                };
                let heat = if pressed { 1.0 } else { t };
                let ink = lerp_ink(c.fg_primary, on_plate, hc_t(heat));
                Look { fill: Some(fill), rim, chevron: lerp_ink(c.fg_tertiary, tertiary_hot, hc_t(heat)), ..one(ink) }
            }
            k if k.is_plate() => {
                let (fill, rim) = if pressed {
                    (c.fill_press, None)
                } else if open {
                    (c.fill_open, Some(c.rim_open))
                } else {
                    (lerp_ink(c.fill_control, c.fill_control_hot, t), Some(lerp_ink(c.rim_control, c.rim_hover, t)))
                };
                let heat = if pressed || open { 1.0 } else { t };
                let ink = lerp_ink(c.fg_primary, on_plate, hc_t(heat));
                Look { fill: Some(fill), rim, chevron: lerp_ink(c.fg_tertiary, tertiary_hot, hc_t(heat)), ..one(ink) }
            }
            k => {
                // The command family: no plate at rest.
                let destructive = k == ButtonKind::Destructive;
                let on = k == ButtonKind::Toggle && f.on;
                let (fill, rim) = if pressed {
                    (if destructive { c.danger_press_fill } else { c.fill_press }, None)
                } else if open {
                    (c.fill_open, Some(c.rim_open))
                } else if on {
                    (lerp_ink(c.fill_row_selected, c.fill_row_selected_hot, t), None)
                } else if destructive {
                    (c.danger_hover_fill.faded(t), Some(c.danger_hover_rim.faded(t)))
                } else {
                    (c.fill_hover.faded(t), Some(c.rim_hover.faded(t)))
                };
                let heat = if pressed || open { 1.0 } else { t };
                // Danger turns the glyph and the label; under high contrast it loses its colour and the label keeps the meaning.
                let on_hc_band = hc && f.on_band;
                let (g_rest, l_rest) = if on_hc_band { (c.fg_hot, c.fg_hot) } else { (c.fg_secondary, c.fg_primary) };
                let (glyph, label) = if destructive && !hc {
                    (lerp_ink(c.fg_secondary, c.accent_danger, heat), lerp_ink(c.fg_primary, c.accent_danger, heat))
                } else {
                    (lerp_ink(g_rest, on_plate, heat), lerp_ink(l_rest, on_plate, hc_t(heat)))
                };
                let (glyph, label) = if on {
                    (if hc { c.fg_hot } else { c.accent_ui }, if hc { c.fg_hot } else { label })
                } else {
                    (if open { on_plate } else { glyph }, label)
                };
                Look {
                    fill: Some(fill),
                    rim,
                    glyph,
                    label,
                    chevron: lerp_ink(if on_hc_band { c.fg_hot } else { c.fg_tertiary }, tertiary_hot, hc_t(heat)),
                }
            }
        }
    };
    if f.danger && live && !hc {
        l.label = c.accent_danger;
        l.glyph = c.accent_danger;
    }
    l
}

/// Paints the button `id` in `r`: plate, rim, glyph, label, chevron, underline and ring.
pub(crate) fn paint_face(cx: &mut PaintCx, id: NodeId, r: RectP, f: &Face) {
    let radius = cx.px(cx.tokens().radius.s);
    let rim_w = cx.px(1).max(1);
    let hc = cx.tokens().high_contrast;
    let c = cx.tokens().color.clone();
    let t = if f.show == ButtonShow::Hover { 1.0 } else { cx.hover_t(id) };
    let pressed = f.enabled && (f.show == ButtonShow::Pressed || cx.pressed(id));
    let open = f.open || f.show == ButtonShow::Open;
    let live = f.enabled && !f.busy;
    let Look { fill, rim, glyph, label, chevron } = look(f, &c, hc, t, pressed, open);
    // Plate and rim.
    if let Some(p) = fill {
        cx.fill(r, radius, p);
    }
    if let Some(m) = rim {
        cx.stroke(r, radius, rim_w, m);
    }
    if f.busy {
        let line = cx.px(2);
        let busy_line = if f.kind == ButtonKind::Primary { c.fg_on_selected } else { c.fg_primary };
        cx.fill(RectP { l: r.l + radius, t: r.b - line, r: r.r - radius, b: r.b }, 0, busy_line);
    }
    // The on-state underline.
    if f.kind == ButtonKind::Toggle && f.on && live && !pressed {
        let ink = if hc { c.fg_hot } else { c.accent_ui };
        let (inset, h) = (cx.px(UNDERLINE_INSET), cx.px(UNDERLINE_H));
        cx.fill(RectP { l: r.l + inset, t: r.b - h, r: r.r - inset, b: r.b }, cx.px(1), ink);
    }
    // Content, centred as a group.
    let m = f.metrics;
    let icon = cx.px(cx.tokens().size.icon_s);
    let mut x = r.l + (r.w() - m.content_w) / 2;
    if let Some(g) = f.glyph {
        let gr = RectP::wh(x, r.t + (r.h() - icon) / 2, icon, icon);
        cx.glyph(gr, g, glyph);
        x += icon + cx.px(GLYPH_GAP);
    }
    let room = (r.r - cx.px(f.kind.pad()) - x - if f.chevron { cx.px(CHEVRON_GAP) + cx.px(CHEVRON) } else { 0 }).max(0);
    let label_r = RectP { l: x, t: r.t, r: x + m.label_w.min(room), b: r.b };
    cx.text_in(f.label, f.kind.type_role(), label_r, Align::Start, Trim::End, label);
    if f.chevron {
        let side = cx.px(CHEVRON);
        let cx0 = (label_r.r).max(x) + cx.px(CHEVRON_GAP);
        let g = if open { Glyph::LineChevronUp } else { Glyph::LineChevronDown };
        cx.glyph(RectP::wh(cx0, r.t + (r.h() - side) / 2, side, side), g, chevron);
    }
    if f.show == ButtonShow::Focus {
        let ring = geom::focus_ring(r, radius, cx.scale());
        let ink = cx.tokens().color.rim_focus;
        cx.stroke(ring.rect, ring.radius, ring.width, ink);
    } else if cx.focused(id) {
        cx.focus_ring(r, radius, false);
    }
}

/// A text button.
pub struct Button {
    id: WidgetId,
    label: Text,
    kind: ButtonKind,
    glyph: Option<Glyph>,
    tip: Option<Text>,
    enabled: bool,
    busy: bool,
    danger: bool,
    on: bool,
    open: bool,
    chevron: bool,
    show: ButtonShow,
    metrics: Metrics,
    rect: RectP,
}

impl Button {
    pub fn new(id: WidgetId, label: Text, kind: ButtonKind) -> Button {
        Button {
            id,
            label,
            kind,
            glyph: None,
            tip: None,
            enabled: true,
            busy: false,
            danger: false,
            on: false,
            open: false,
            chevron: kind == ButtonKind::Menu,
            show: ButtonShow::Live,
            metrics: Metrics::default(),
            rect: RectP::EMPTY,
        }
    }

    /// A glyph before the label (the command kinds and Plate).
    pub fn with_glyph(mut self, g: Glyph) -> Button {
        self.glyph = Some(g);
        self
    }

    /// A chevron after the label: a Menu button has one already; a Plate button that opens a menu takes one here.
    pub fn with_chevron(mut self) -> Button {
        self.chevron = true;
        self
    }

    /// The tooltip and accessible description: what the button does, or why it is disabled.
    pub fn set_tip(&mut self, t: Option<Text>) {
        self.tip = t;
    }

    pub fn set_label(&mut self, t: Text) {
        self.label = t;
    }

    pub fn set_enabled(&mut self, on: bool) {
        self.enabled = on;
    }

    /// The label in ACCENT_DANGER while the button is live; plate and rims are unchanged.
    pub fn set_danger(&mut self, on: bool) {
        self.danger = on;
    }

    /// The label in FG_SECONDARY with a progress line, inert.
    pub fn set_busy(&mut self, on: bool) {
        self.busy = on;
    }

    /// The state of a Toggle button.
    pub fn set_on(&mut self, on: bool) {
        self.on = on;
    }

    /// The menu of a menu button is open: the open plate and the chevron pointing up.
    pub fn set_open(&mut self, on: bool) {
        self.open = on;
    }

    /// Forces a state for a still picture.
    pub fn show(&mut self, s: ButtonShow) {
        self.show = s;
    }

    /// The rect of the last layout.
    pub fn rect(&self) -> RectP {
        self.rect
    }

    /// The button's node (slot 0 of its id).
    pub fn node_id(&self) -> NodeId {
        NodeId::new(self.id, 0)
    }

    /// True while it answers the pointer and the keys.
    fn live(&self) -> bool {
        self.enabled && !self.busy
    }

    fn measure(&self, cx: &mut LayoutCx) -> Metrics {
        measure(cx, self.kind, self.glyph.is_some(), self.chevron, &self.label)
    }
}

impl Widget for Button {
    type Out = ButtonOut;

    fn layout(&mut self, cx: &mut LayoutCx, rect: RectP) {
        self.rect = rect;
        self.metrics = self.measure(cx);
        let mut flags = NodeFlags::HOVER_FADE;
        if !self.enabled {
            flags = flags | NodeFlags::DISABLED;
        }
        if self.busy {
            flags = flags | NodeFlags::BUSY;
        }
        if self.kind == ButtonKind::Toggle && self.on {
            flags = flags | NodeFlags::CHECKED;
        }
        if self.chevron {
            flags = flags | NodeFlags::EXPANDABLE;
            if self.open {
                flags = flags | NodeFlags::EXPANDED;
            }
        }
        let focus = if self.enabled { Focusable::Tab } else { Focusable::No };
        let mut node = Node::new(self.node_id(), Role::Button, rect)
            .flags(flags)
            .focus(focus)
            .label(self.label.clone())
            .actions(Actions::CLICK | Actions::FOCUS);
        if let Some(t) = &self.tip {
            node = node.description(t.clone());
        }
        cx.push(node);
    }

    fn paint(&self, cx: &mut PaintCx) {
        // A button not laid out (its screen hides it) paints nothing.
        if self.rect.is_empty() {
            return;
        }
        let face = Face {
            kind: self.kind,
            label: &self.label,
            glyph: self.glyph,
            chevron: self.chevron,
            enabled: self.enabled,
            on: self.on,
            open: self.open,
            danger: self.danger,
            busy: self.busy,
            show: self.show,
            on_band: false,
            metrics: self.metrics,
        };
        paint_face(cx, self.node_id(), self.rect, &face);
    }

    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Option<ButtonOut> {
        if cx.target() != Some(self.node_id()) || !self.live() {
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
        let m = self.measure(cx);
        SizeP { w: m.total_w, h: height(cx, self.kind) }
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

    const SIZE: SizeL = SizeL { w: 120, h: 44 };

    fn harness(kind: ButtonKind, f: impl FnOnce(&mut Button)) -> Harness<Host<Button>> {
        let mut b = Button::new(WidgetId(1), Text::from("OK"), kind);
        f(&mut b);
        Harness::new(Host::new(b, (10, 8, 100, 28)), SIZE, 96, Tokens::oled())
    }

    /// A pixel of the plate left of the label (no text there), as its blue channel over the black window.
    fn plate(h: &mut Harness<Host<Button>>) -> u32 {
        let img = h.render();
        img.px[(22 * img.w + 18) as usize] & 0xFF
    }

    fn centre() -> PointL {
        PointL { x: 60, y: 22 }
    }

    #[test]
    fn button_states() {
        // Secondary: 16 at rest, 28 hot, 36 pressed, 10 disabled; the label is FG_HOT when hot.
        let mut h = harness(ButtonKind::Secondary, |_| {});
        assert_eq!(plate(&mut h), 15);
        h.hover(centre());
        h.advance(200);
        assert!(h.is_idle(), "the fade ended");
        assert_eq!(plate(&mut h), 28);
        h.input(Input::Down(PointP { x: 60, y: 22 }, MouseButton::Left, 1, Mods::NONE));
        assert_eq!(plate(&mut h), 42, "pressed");
        let mut h = harness(ButtonKind::Secondary, |b| b.set_enabled(false));
        assert_eq!(plate(&mut h), 10);
        // Primary: 235 at rest, 255 hot, 200 pressed.
        let mut h = harness(ButtonKind::Primary, |_| {});
        assert_eq!(plate(&mut h), 235);
        h.hover(centre());
        h.advance(200);
        assert_eq!(plate(&mut h), 255);
        h.input(Input::Down(PointP { x: 60, y: 22 }, MouseButton::Left, 1, Mods::NONE));
        assert_eq!(plate(&mut h), 200);
    }

    #[test]
    fn hover_fades_in_between() {
        let mut h = harness(ButtonKind::Secondary, |_| {});
        h.hover(centre());
        h.advance(45);
        let mid = plate(&mut h);
        assert!(mid > 16 && mid < 28, "{mid}");
    }

    #[test]
    fn focus_ring_by_tab_and_busy_line() {
        let mut h = harness(ButtonKind::Secondary, |_| {});
        let before = h.render().px.iter().filter(|p| **p & 0xFF != 0).count();
        h.key("Tab");
        let after = h.render().px.iter().filter(|p| **p & 0xFF != 0).count();
        assert!(after > before + 100, "the ring was drawn ({before} -> {after})");
        let mut h = harness(ButtonKind::Secondary, |b| b.set_busy(true));
        let img = h.render();
        // The bottom line inside the plate: FG_PRIMARY (230) over the fill, 2 px tall.
        assert!(img.px[(8 + 28 - 1) * 120 + 60] & 0xFF >= 230);
        assert!(img.px[(8 + 28 - 2) * 120 + 60] & 0xFF >= 230);
    }

    #[test]
    fn button_activates_by_keys() {
        let mut h = harness(ButtonKind::Secondary, |_| {});
        h.key("Tab");
        h.key("Enter");
        assert_eq!(h.screen().outs.len(), 1);
        h.input(Input::Key(Key::SPACE, true, false, Mods::NONE));
        assert_eq!(h.screen().outs.len(), 1, "Space acts on release");
        h.input(Input::Key(Key::SPACE, false, false, Mods::NONE));
        assert_eq!(h.screen().outs.len(), 2);
        h.click(centre());
        assert_eq!(h.screen().outs.len(), 3);
        assert!(h.screen().outs.iter().all(|o| *o == ButtonOut::Clicked));
    }

    #[test]
    fn disabled_and_busy_buttons_are_inert() {
        for f in [|b: &mut Button| b.set_enabled(false), |b: &mut Button| b.set_busy(true)] {
            let mut h = harness(ButtonKind::Primary, f);
            h.key("Tab").key("Enter");
            h.click(centre());
            assert!(h.screen().outs.is_empty());
        }
        let h = harness(ButtonKind::Primary, |b| b.set_enabled(false));
        assert!(h.a11y_dump().contains("[disabled]"));
    }

    #[test]
    fn the_node_names_the_button() {
        let h = harness(ButtonKind::Secondary, |_| {});
        assert_eq!(h.a11y_dump(), "Button \"OK\" [focusable]\n");
        h.assert_named();
    }

    /// The kinds of the 1.9 look, one harness each: a 140 x 32 button at (10, 6) in a 160 x 44 window.
    fn kind_harness(kind: ButtonKind, f: impl FnOnce(&mut Button)) -> Harness<Host<Button>> {
        kind_harness_in(kind, Tokens::oled(), f)
    }

    fn kind_harness_in(kind: ButtonKind, tokens: Tokens, f: impl FnOnce(&mut Button)) -> Harness<Host<Button>> {
        let mut b = Button::new(WidgetId(1), Text::from("Copy"), kind).with_glyph(Glyph::Copy);
        f(&mut b);
        Harness::new(Host::new(b, (10, 6, 140, 32)), SizeL { w: 160, h: 44 }, 96, tokens)
    }

    /// The plate beside the content: the blue channel of a pixel near the plate's top left, inside the corner radius.
    fn corner(h: &mut Harness<Host<Button>>) -> u32 {
        let img = h.render();
        img.px[(12 * img.w + 15) as usize] & 0xFF
    }

    fn red(h: &mut Harness<Host<Button>>, x: usize, y: usize) -> (u32, u32) {
        let img = h.render();
        let p = img.px[y * img.w as usize + x];
        ((p >> 16) & 0xFF, p & 0xFF)
    }

    fn hover_all(h: &mut Harness<Host<Button>>) {
        h.hover(PointL { x: 80, y: 22 });
        h.advance(200);
    }

    fn press(h: &mut Harness<Host<Button>>) {
        h.input(Input::Down(PointP { x: 80, y: 22 }, MouseButton::Left, 1, Mods::NONE));
    }

    #[test]
    fn primary_disabled_is_a_faint_white_plate() {
        let mut h = kind_harness(ButtonKind::Primary, |b| b.set_enabled(false));
        assert_eq!(corner(&mut h), 31);
        let mut h = kind_harness(ButtonKind::Primary, |_| {});
        assert_eq!(corner(&mut h), 235);
        hover_all(&mut h);
        assert_eq!(corner(&mut h), 255);
    }

    #[test]
    fn dialog_button_states() {
        let mut h = kind_harness(ButtonKind::Dialog, |_| {});
        assert_eq!(corner(&mut h), 22);
        hover_all(&mut h);
        assert_eq!(corner(&mut h), 34);
        press(&mut h);
        assert_eq!(corner(&mut h), 44);
        let mut h = kind_harness(ButtonKind::Dialog, |b| b.set_enabled(false));
        assert_eq!(corner(&mut h), 10);
    }

    #[test]
    fn plate_button_states() {
        let mut h = kind_harness(ButtonKind::Plate, |_| {});
        assert_eq!(corner(&mut h), 15);
        hover_all(&mut h);
        assert_eq!(corner(&mut h), 28);
        press(&mut h);
        assert_eq!(corner(&mut h), 42);
        let mut h = kind_harness(ButtonKind::Plate, |b| b.set_enabled(false));
        assert_eq!(corner(&mut h), 10);
        let mut h = kind_harness(ButtonKind::Plate, |b| b.show(ButtonShow::Open));
        assert_eq!(corner(&mut h), 38);
    }

    #[test]
    fn command_button_has_no_plate_until_the_pointer_comes() {
        let mut h = kind_harness(ButtonKind::Command, |_| {});
        assert_eq!(corner(&mut h), 0);
        hover_all(&mut h);
        assert_eq!(corner(&mut h), 26);
        press(&mut h);
        assert_eq!(corner(&mut h), 42);
        let mut h = kind_harness(ButtonKind::Command, |b| b.set_enabled(false));
        hover_all(&mut h);
        assert_eq!(corner(&mut h), 0, "a disabled command shows no plate, even under the pointer");
    }

    #[test]
    fn a_disabled_button_still_carries_its_reason() {
        let mut h = kind_harness(ButtonKind::Command, |b| {
            b.set_enabled(false);
            b.set_tip(Some(Text::from("Nothing selected")));
        });
        let n = h.dispatcher().frame.iter().next().cloned().unwrap();
        assert_eq!(n.description.as_deref(), Some("Nothing selected"));
        assert!(h.a11y_dump().contains("disabled"));
    }

    #[test]
    fn destructive_turns_danger_under_the_pointer_and_the_ring_stays_accent() {
        let mut h = kind_harness(ButtonKind::Destructive, |_| {});
        let (r, b) = red(&mut h, 15, 12);
        assert_eq!((r, b), (0, 0));
        hover_all(&mut h);
        let (r, b) = red(&mut h, 15, 12);
        assert!(r > 0 && r > b + 10, "the danger plate is red: {r} {b}");
        press(&mut h);
        let (r2, _) = red(&mut h, 15, 12);
        assert!(r2 > r, "pressed is the stronger danger plate: {r2} > {r}");
        let mut h = kind_harness(ButtonKind::Destructive, |b| b.show(ButtonShow::Focus));
        // The ring is 4 px outside the plate (gap 2 + width 2): a pixel on it is white, never red.
        let (r, b) = red(&mut h, 10 - 3, 22);
        assert_eq!(r, b, "an accent (white) ring: {r} {b}");
        assert!(r > 200);
    }

    #[test]
    fn toggle_on_has_the_plate_the_underline_and_the_accent_glyph() {
        let mut spec = crate::theme::ThemeSpec::oled();
        spec.look.seed.accent = Some(crate::theme::Rgb(0x6C, 0xB6, 0xFF));
        let tokens = Tokens::resolve(&spec, &crate::theme::SysOverlay::none());
        let mut h = kind_harness_in(ButtonKind::Toggle, tokens, |b| b.set_on(true));
        assert_eq!(corner(&mut h), 34);
        // The underline: 2 px on the bottom edge, inset 10 from both ends, in the accent.
        let (_, blue) = red(&mut h, 80, 6 + 32 - 1);
        assert_eq!(blue, 0xFF);
        let (red_at_edge, _) = red(&mut h, 10 + 4, 6 + 32 - 1);
        assert!(red_at_edge < 60, "the underline stops short of the corners: {red_at_edge}");
        assert!(h.a11y_dump().contains("checked"));
        let mut off = kind_harness(ButtonKind::Toggle, |_| {});
        assert_eq!(corner(&mut off), 0);
        assert!(!off.a11y_dump().contains("checked"));
    }

    #[test]
    fn menu_button_opens_with_a_plate_and_a_chevron_up() {
        let mut rest = kind_harness(ButtonKind::Menu, |_| {});
        let down = rest.render();
        let mut open = kind_harness(ButtonKind::Menu, |b| b.set_open(true));
        let up = open.render();
        assert_eq!(up.px[(12 * up.w + 15) as usize] & 0xFF, 38, "the open plate");
        assert!(
            rest.a11y_dump().contains("expandable") || rest.a11y_dump().contains("collapsed"),
            "{}",
            rest.a11y_dump()
        );
        assert!(open.a11y_dump().contains("expanded"), "{}", open.a11y_dump());
        assert_ne!(down.px, up.px);
    }

    /// The preferred width of a button, from a layout pass.
    fn preferred_w(kind: ButtonKind, label: &'static str, chevron: bool) -> i32 {
        struct Probe(Button, std::rc::Rc<std::cell::Cell<i32>>, crate::command::CommandTable);
        impl crate::screen::Screen for Probe {
            fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
                self.1.set(self.0.preferred(cx).w);
                avail
            }
            fn paint(&self, _: &mut PaintCx) {}
            fn event(&mut self, _: &mut EventCx, _: &Event) -> crate::event::Reply {
                crate::event::Reply::None
            }
            fn commands(&self) -> &crate::command::CommandTable {
                &self.2
            }
        }
        let mut b = Button::new(WidgetId(1), Text::from(label), kind).with_glyph(Glyph::Copy);
        if chevron {
            b = b.with_chevron();
        }
        let out = std::rc::Rc::new(std::cell::Cell::new(0));
        let probe = Probe(b, out.clone(), crate::command::CommandTable::new());
        let mut h = Harness::new(probe, SizeL { w: 10, h: 10 }, 96, Tokens::oled());
        h.render();
        out.get()
    }

    #[test]
    fn widths_follow_the_kind() {
        // Primary and Dialog: at least 88 wide, padding 16 each side.
        assert_eq!(preferred_w(ButtonKind::Primary, "OK", false), 88);
        assert_eq!(preferred_w(ButtonKind::Dialog, "OK", false), 88);
        // A command is padding 10 + glyph 16 + gap 8 + label + padding 10; a menu adds 4 + 12.
        let cmd = preferred_w(ButtonKind::Command, "Copy", false);
        let menu = preferred_w(ButtonKind::Menu, "Copy", false);
        assert_eq!(menu - cmd, 16);
        let label = cmd - 20 - 16 - 8;
        assert!(label > 10 && label < 60, "{label}");
        assert_eq!(preferred_w(ButtonKind::Plate, "Copy", false) - cmd, 4, "plate padding is 12");
    }
}
