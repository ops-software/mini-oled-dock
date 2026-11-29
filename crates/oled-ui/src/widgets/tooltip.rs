//! Tooltip and NameChip (K1b.4, KB): the dispatcher's tip state (P2-kit 2.13, K0.1b) and the chip painter (2.6, K0.1c),
//! also D4a's later.
//!
//! The timing is a pure state machine over the hovered node: the pointer must rest TOOLTIP_DELAY on a node that has a
//! description; another tip that hid less than TOOLTIP_WARM ago makes the next one come at once; a press, a key, the wheel
//! or the window's deactivation dismisses the tip and keeps it away until the pointer is on another node. The host
//! (host/tooltip.rs) shows and hides the chip window on the effects.

use crate::cx::{LayoutCx, PaintCx};
use crate::dispatch::Effect;
use crate::geom::{PointP, RectP, SizeP};
use crate::node::{Node, NodeId, Text};
use crate::text::{FontId, LayoutOpts, TextEngine, TextLayout, Trim};
use crate::theme::TypeRole;
use crate::tokens::{TOOLTIP_DELAY, TOOLTIP_WARM};

/// A tip waiting for its delay.
struct Pending {
    node: NodeId,
    rect: RectP,
    text: Text,
    chord: Option<Text>,
    /// It follows the keyboard focus, not the pointer.
    by_focus: bool,
}

/// The tooltip's delay and warm state, held by the Dispatcher.
#[derive(Default)]
pub(crate) struct TipState {
    /// When the pending tip is due, if any.
    pub(crate) due: Option<u64>,
    pending: Option<Pending>,
    /// The node whose tip is on screen.
    shown: Option<NodeId>,
    /// The tip on screen follows the keyboard focus.
    shown_by_focus: bool,
    /// The node a press, key, wheel or deactivation dismissed the tip of: no tip for it until the pointer is elsewhere.
    dismissed: Option<NodeId>,
    /// When a tip last went away because the pointer left or moved to another node.
    last_hidden: Option<u64>,
}

/// A description split into its text and its shortcut.
fn split_tip(desc: Text) -> (Text, Option<Text>) {
    match desc.split_once(CHORD_SEP) {
        Some((t, c)) => (Text::from(t.to_string()), Some(Text::from(c.to_string()))),
        None => (desc, None),
    }
}

impl TipState {
    /// A tip that follows the keyboard focus is pending or on screen.
    fn follows_focus(&self) -> bool {
        self.pending.as_ref().is_some_and(|p| p.by_focus) || (self.shown.is_some() && self.shown_by_focus)
    }

    /// The pointer left the node (or moved to one without a tip): nothing pends, a shown tip hides, and the time is what
    /// the warm rule counts from.
    fn leave(&mut self, now_ms: u64, fx: &mut Vec<Effect>) {
        self.pending = None;
        self.due = None;
        self.dismissed = None;
        self.shown_by_focus = false;
        if self.shown.take().is_some() {
            fx.push(Effect::HideTip);
            self.last_hidden = Some(now_ms);
        }
    }

    fn show(&mut self, p: Pending, fx: &mut Vec<Effect>) {
        self.shown = Some(p.node);
        self.shown_by_focus = p.by_focus;
        self.due = None;
        fx.push(Effect::ShowTip { node: p.node, rect: p.rect, text: p.text, chord: p.chord });
    }
}

/// Inputs that hide or cancel a tip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TipInput {
    Press,
    Key,
    Wheel,
    Deactivate,
}

/// The separator between a tip's text and its chord in a description: "Back · Alt+Left".
const CHORD_SEP: &str = " \u{b7} "; // lint: not UI

/// A press, a key, the wheel or deactivation: the tip goes and stays away for the node it was for. A dismissal is not
/// "a tip hid a moment ago": the next node waits the full delay.
pub(crate) fn on_input(tip: &mut TipState, what: TipInput, fx: &mut Vec<Effect>) {
    let _ = what;
    let was_shown = tip.shown.take();
    tip.shown_by_focus = false;
    if was_shown.is_some() {
        fx.push(Effect::HideTip);
    }
    let node = was_shown.or_else(|| tip.pending.take().map(|p| p.node));
    tip.pending = None;
    tip.due = None;
    tip.last_hidden = None;
    if node.is_some() {
        tip.dismissed = node;
    }
}

/// The pointer is over node (None: over nothing).
pub(crate) fn on_hover(tip: &mut TipState, node: Option<&Node>, now_ms: u64, fx: &mut Vec<Effect>) {
    let Some(n) = node.filter(|n| n.description.as_ref().is_some_and(|d| !d.is_empty())) else {
        // A tip that follows the keyboard focus stays while the pointer is over nothing that has a tip.
        if !tip.follows_focus() {
            tip.leave(now_ms, fx);
        }
        return;
    };
    if tip.shown == Some(n.id) || tip.pending.as_ref().is_some_and(|p| p.node == n.id) || tip.dismissed == Some(n.id) {
        return;
    }
    // Another node than the one the tip is for.
    tip.leave(now_ms, fx);
    let (text, chord) = split_tip(n.description.clone().unwrap_or_default());
    let warm = tip.last_hidden.is_some_and(|t| now_ms.saturating_sub(t) < u64::from(TOOLTIP_WARM));
    let pending = Pending { node: n.id, rect: n.rect, text, chord, by_focus: false };
    if warm {
        tip.show(pending, fx);
    } else {
        tip.due = Some(now_ms + u64::from(TOOLTIP_DELAY));
        tip.pending = Some(pending);
    }
}

/// Keyboard focus moved to node (None: nowhere, or the ring is not showing): a tip that followed the previous focus goes;
/// a node with a description gets its tip after TOOLTIP_DELAY (no warm window: the focus did not travel with a pointer).
pub(crate) fn on_focus(tip: &mut TipState, node: Option<&Node>, now_ms: u64, fx: &mut Vec<Effect>) {
    if tip.follows_focus() {
        tip.leave(now_ms, fx);
    }
    let Some(n) = node.filter(|n| n.description.as_ref().is_some_and(|d| !d.is_empty())) else { return };
    if tip.shown == Some(n.id) {
        return;
    }
    tip.leave(now_ms, fx);
    let (text, chord) = split_tip(n.description.clone().unwrap_or_default());
    tip.dismissed = None;
    tip.due = Some(now_ms + u64::from(TOOLTIP_DELAY));
    tip.pending = Some(Pending { node: n.id, rect: n.rect, text, chord, by_focus: true });
}

/// The tooltip delay: the pending tip shows once its deadline is reached.
pub(crate) fn on_due(tip: &mut TipState, now_ms: u64, fx: &mut Vec<Effect>) {
    if tip.due.is_some_and(|d| d <= now_ms) {
        if let Some(p) = tip.pending.take() {
            tip.show(p, fx);
        }
        tip.due = None;
    }
}

/// The node whose tip is on screen (tests).
#[cfg(test)]
pub(crate) fn shown_node(tip: &TipState) -> Option<NodeId> {
    tip.shown
}

/// The next tooltip deadline.
pub(crate) fn next_due(tip: &TipState) -> Option<u64> {
    tip.due
}

/// The chip's padding: 5 logical px above and below the text, 9 at the sides.
const PAD_Y: i32 = 5;
const PAD_X: i32 = 9;
/// The space between the text and the shortcut after it, logical px.
const CHORD_GAP: i32 = 10;
/// The widest a chip grows before its text wraps, logical px.
const MAX_W: i32 = 360;

/// What a chip is made of, measured in physical px: its size, the text laid out (wrapped at the maximum width) and where the
/// shortcut goes relative to the text's origin.
struct ChipGeom {
    size: SizeP,
    text: std::rc::Rc<TextLayout>,
    chord_at: Option<(i32, i32)>,
    pad: (i32, i32),
}

fn chip_geom(
    eng: &mut dyn TextEngine,
    font: FontId,
    px: &dyn Fn(i32) -> i32,
    text: &str,
    chord: Option<&str>,
) -> ChipGeom {
    let (pad_x, pad_y, gap) = (px(PAD_X), px(PAD_Y), px(CHORD_GAP));
    let inner_max = px(MAX_W) - 2 * pad_x;
    let lh = eng.metrics(font).line_height;
    let chord_w = chord.map_or(0, |c| eng.width(c, font));
    let plain = eng.width(text, font);
    let wrap = plain > inner_max;
    let opts = LayoutOpts { max_width: Some(inner_max), trim: Trim::None, wrap };
    let l = eng.layout(text, font, &opts);
    let last_line_w = l.width;
    let (mut inner_w, mut inner_h) = (l.width, l.height.max(lh));
    let mut chord_at = None;
    if chord.is_some() {
        if !wrap && last_line_w + gap + chord_w <= inner_max {
            chord_at = Some((last_line_w + gap, inner_h - lh));
            inner_w = last_line_w + gap + chord_w;
        } else {
            chord_at = Some((0, inner_h));
            inner_h += lh;
            inner_w = inner_w.max(chord_w.min(inner_max));
        }
    }
    ChipGeom { size: SizeP { w: inner_w + 2 * pad_x, h: inner_h + 2 * pad_y }, text: l, chord_at, pad: (pad_x, pad_y) }
}

/// Paints a chip (tooltip, NameChip) with its top-left at at and an optional shortcut; returns its rect. The window
/// colour with a 1 px tooltip rim at R_S, 5 x 9 padding, Caption text in FG_PRIMARY wrapped at 360 logical px; the
/// shortcut follows 10 logical px after the text in FG_TERTIARY, plain.
pub fn paint_chip(cx: &mut PaintCx, at: PointP, text: &str, chord: Option<&str>) -> RectP {
    let (scale, ts) = (cx.env.scale, cx.env.tokens.text_scale);
    let font = cx.res.text.font(TypeRole::Caption, None, scale, ts);
    let g = chip_geom(&mut *cx.res.text, font, &|v| scale.px(v), text, chord);
    let r = RectP::wh(at.x, at.y, g.size.w, g.size.h);
    let radius = cx.px(cx.tokens().radius.s);
    let c = cx.tokens().color.clone();
    cx.fill(r, radius, c.bg);
    cx.stroke(r, radius, cx.px(1).max(1), c.rim_tooltip);
    let origin = PointP { x: r.l + g.pad.0, y: r.t + g.pad.1 };
    cx.text(&g.text, origin, c.fg_primary);
    if let (Some(chord), Some((dx, dy))) = (chord, g.chord_at) {
        let l = cx.res.text.layout(chord, font, &LayoutOpts { max_width: None, trim: Trim::End, wrap: false });
        cx.text(&l, PointP { x: origin.x + dx, y: origin.y + dy }, c.fg_tertiary);
    }
    r
}

/// The size of that chip.
pub fn chip_size(cx: &mut LayoutCx, text: &str, chord: Option<&str>) -> SizeP {
    let font = cx.font(TypeRole::Caption);
    let scale = cx.env.scale;
    chip_geom(cx.text(), font, &|v| scale.px(v), text, chord).size
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::{Role, WidgetId};

    fn node(slot: u32, desc: &'static str) -> Node {
        Node::new(NodeId::new(WidgetId(1), slot), Role::Button, RectP::wh(10, 10, 28, 28)).description(Text::from(desc))
    }

    fn shown(fx: &[Effect]) -> Vec<NodeId> {
        fx.iter().filter_map(|e| if let Effect::ShowTip { node, .. } = e { Some(*node) } else { None }).collect()
    }

    fn hides(fx: &[Effect]) -> usize {
        fx.iter().filter(|e| matches!(e, Effect::HideTip)).count()
    }

    #[test]
    fn tip_waits_500_then_warm_1000() {
        let (a, b) = (node(1, "Back"), node(2, "Forward"));
        let (mut tip, mut fx) = (TipState::default(), Vec::new());
        on_hover(&mut tip, Some(&a), 100, &mut fx);
        assert!(fx.is_empty());
        assert_eq!(next_due(&tip), Some(600), "TOOLTIP_DELAY after the pointer came");
        on_hover(&mut tip, Some(&a), 400, &mut fx);
        assert_eq!(next_due(&tip), Some(600), "moving inside the node does not restart the wait");
        on_due(&mut tip, 599, &mut fx);
        assert!(fx.is_empty());
        on_due(&mut tip, 600, &mut fx);
        assert_eq!(shown(&fx), [a.id]);
        assert_eq!(next_due(&tip), None);
        // Over the next node 300 ms after leaving the first: at once (warm).
        fx.clear();
        on_hover(&mut tip, None, 1000, &mut fx);
        assert_eq!(hides(&fx), 1);
        fx.clear();
        on_hover(&mut tip, Some(&b), 1300, &mut fx);
        assert_eq!(shown(&fx), [b.id], "a tip hid 300 ms ago: no wait");
        // Straight from one node to the other: hides the first, shows the second at once.
        fx.clear();
        on_hover(&mut tip, Some(&a), 1500, &mut fx);
        assert_eq!((hides(&fx), shown(&fx)), (1, vec![a.id]));
        // Cold again after TOOLTIP_WARM without a tip.
        fx.clear();
        on_hover(&mut tip, None, 1600, &mut fx);
        fx.clear();
        on_hover(&mut tip, Some(&b), 2700, &mut fx);
        assert!(fx.is_empty());
        assert_eq!(next_due(&tip), Some(3200));
    }

    #[test]
    fn a_node_without_a_description_has_no_tip_and_ends_the_one_before() {
        let (a, plain) = (node(1, "Back"), Node::new(NodeId::new(WidgetId(1), 9), Role::Button, RectP::wh(0, 0, 5, 5)));
        let (mut tip, mut fx) = (TipState::default(), Vec::new());
        on_hover(&mut tip, Some(&a), 0, &mut fx);
        on_hover(&mut tip, Some(&plain), 100, &mut fx);
        assert_eq!(next_due(&tip), None, "the pending tip is cancelled");
        on_due(&mut tip, 1000, &mut fx);
        assert!(fx.is_empty());
        let empty = node(3, "");
        on_hover(&mut tip, Some(&empty), 200, &mut fx);
        assert_eq!(next_due(&tip), None);
    }

    #[test]
    fn tip_hides_on_press_and_key() {
        for what in [TipInput::Press, TipInput::Key, TipInput::Wheel, TipInput::Deactivate] {
            let a = node(1, "Back");
            let (mut tip, mut fx) = (TipState::default(), Vec::new());
            on_hover(&mut tip, Some(&a), 0, &mut fx);
            on_due(&mut tip, 500, &mut fx);
            fx.clear();
            on_input(&mut tip, what, &mut fx);
            assert_eq!(hides(&fx), 1, "{what:?} hides the shown tip");
            // The pointer is still on the node: it does not come back.
            fx.clear();
            on_hover(&mut tip, Some(&a), 600, &mut fx);
            on_due(&mut tip, 5000, &mut fx);
            assert!(fx.is_empty() && next_due(&tip).is_none(), "{what:?}: dismissed until the pointer leaves");
            // Leaving and coming back starts again, cold.
            on_hover(&mut tip, None, 700, &mut fx);
            on_hover(&mut tip, Some(&a), 800, &mut fx);
            assert_eq!(next_due(&tip), Some(1300));
        }
        // A press while only pending cancels it and closes no window.
        let a = node(1, "Back");
        let (mut tip, mut fx) = (TipState::default(), Vec::new());
        on_hover(&mut tip, Some(&a), 0, &mut fx);
        on_input(&mut tip, TipInput::Press, &mut fx);
        assert!(fx.is_empty());
        assert_eq!(next_due(&tip), None);
        // A key with nothing to dismiss does nothing, and does not make the next node wait less or more.
        let mut tip = TipState::default();
        on_input(&mut tip, TipInput::Key, &mut fx);
        on_hover(&mut tip, Some(&a), 10, &mut fx);
        assert_eq!(next_due(&tip), Some(510));
    }

    #[test]
    fn a_focus_tip_comes_500_ms_after_the_focus_with_no_warm_window() {
        let (a, b) = (node(1, "Back"), node(2, "Forward"));
        let (mut tip, mut fx) = (TipState::default(), Vec::new());
        on_focus(&mut tip, Some(&a), 100, &mut fx);
        assert!(fx.is_empty());
        assert_eq!(next_due(&tip), Some(600));
        on_due(&mut tip, 599, &mut fx);
        assert!(fx.is_empty());
        on_due(&mut tip, 600, &mut fx);
        assert_eq!(shown(&fx), [a.id]);
        // Focus moves on: the tip goes, the next one waits the full delay even though one hid a moment ago.
        fx.clear();
        on_focus(&mut tip, Some(&b), 700, &mut fx);
        assert_eq!(hides(&fx), 1);
        assert!(shown(&fx).is_empty());
        assert_eq!(next_due(&tip), Some(1200));
        // Focus leaves (or the ring goes): the pending tip is cancelled.
        on_focus(&mut tip, None, 800, &mut fx);
        assert_eq!(next_due(&tip), None);
    }

    #[test]
    fn a_focus_tip_stays_while_the_pointer_is_over_nothing_and_a_key_ends_it() {
        let a = node(1, "Back");
        let plain = Node::new(NodeId::new(WidgetId(1), 9), Role::Button, RectP::wh(0, 0, 5, 5));
        let (mut tip, mut fx) = (TipState::default(), Vec::new());
        on_focus(&mut tip, Some(&a), 0, &mut fx);
        on_hover(&mut tip, Some(&plain), 100, &mut fx);
        on_hover(&mut tip, None, 200, &mut fx);
        assert_eq!(next_due(&tip), Some(500), "the pointer over nothing leaves the focus tip alone");
        on_due(&mut tip, 500, &mut fx);
        assert_eq!(shown(&fx), [a.id]);
        fx.clear();
        on_hover(&mut tip, None, 600, &mut fx);
        assert!(fx.is_empty(), "still shown");
        on_input(&mut tip, TipInput::Key, &mut fx);
        assert_eq!(hides(&fx), 1, "Esc or any key hides it");
        // It does not come back for the same focus.
        on_hover(&mut tip, None, 700, &mut fx);
        on_due(&mut tip, 5000, &mut fx);
        assert_eq!(shown(&fx).len(), 0);
    }

    #[test]
    fn a_hover_over_a_node_with_a_tip_replaces_the_focus_tip() {
        let (a, b) = (node(1, "Back"), node(2, "Forward"));
        let (mut tip, mut fx) = (TipState::default(), Vec::new());
        on_focus(&mut tip, Some(&a), 0, &mut fx);
        on_hover(&mut tip, Some(&b), 100, &mut fx);
        assert_eq!(next_due(&tip), Some(600), "the pointer's tip waits its own delay");
        on_due(&mut tip, 600, &mut fx);
        assert_eq!(shown(&fx), [b.id]);
    }

    #[test]
    fn a_chord_after_the_separator_is_split_off() {
        let a = node(1, "Back \u{b7} Alt+Left");
        let (mut tip, mut fx) = (TipState::default(), Vec::new());
        on_hover(&mut tip, Some(&a), 0, &mut fx);
        on_due(&mut tip, 500, &mut fx);
        match &fx[..] {
            [Effect::ShowTip { text, chord, rect, .. }] => {
                assert_eq!(&**text, "Back");
                assert_eq!(chord.as_deref(), Some("Alt+Left"));
                assert_eq!(*rect, a.rect);
            }
            other => panic!("{other:?}"),
        }
    }
}
