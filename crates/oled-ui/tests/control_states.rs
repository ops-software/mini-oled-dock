//! The 1.9.0 control states through the Harness: icon button sizes and fades, the segmented control, the text field,
//! the toggle and checkbox accent, the tooltip chip. Geometry is the documented one (logical px at 96 dpi).

use oled_ui::command::CommandTable;
use oled_ui::cx::{EventCx, LayoutCx, PaintCx};
use oled_ui::event::{Event, Reply};
use oled_ui::geom::{PointL, PointP, RectP, SizeL, SizeP};
use oled_ui::glyph::Glyph;
use oled_ui::harness::{Harness, Image};
use oled_ui::node::{Text, WidgetId};
use oled_ui::screen::{Screen, Widget};
use oled_ui::theme::{HcColors, SysOverlay, ThemeSpec, Tokens};
use oled_ui::widgets::icon_button::{IconInk, IconSize};
use oled_ui::widgets::{
    chip_size, paint_chip, CheckOut, Checkbox, FieldKind, IconButton, SegOut, Segmented, TextField, Toggle,
};
use oled_ui::Scale;

/// One widget on its own: it fills a rect (logical px) and collects its outputs.
struct Rig<W: Widget> {
    w: W,
    rect: (i32, i32, i32, i32),
    outs: Vec<W::Out>,
    pref: SizeP,
    cmds: CommandTable,
}

impl<W: Widget> Rig<W> {
    fn new(w: W, rect: (i32, i32, i32, i32)) -> Rig<W> {
        Rig { w, rect, outs: Vec::new(), pref: SizeP { w: 0, h: 0 }, cmds: CommandTable::new() }
    }
}

impl<W: Widget> Screen for Rig<W> {
    fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
        self.pref = self.w.preferred(cx);
        let (x, y, w, h) = self.rect;
        self.w.layout(cx, RectP::wh(cx.px(x), cx.px(y), cx.px(w), cx.px(h)));
        avail
    }

    fn paint(&self, cx: &mut PaintCx) {
        self.w.paint(cx);
    }

    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Reply {
        if let Some(o) = self.w.event(cx, ev) {
            self.outs.push(o);
        }
        Reply::None
    }

    fn commands(&self) -> &CommandTable {
        &self.cmds
    }
}

const ACCENT: (u8, u8, u8) = (0x6C, 0xB6, 0xFF);
const ACCENT_PX: u32 = 0xFF00_0000 | (0x6C << 16) | (0xB6 << 8) | 0xFF;

fn tokens(accent: bool) -> Tokens {
    let mut spec = ThemeSpec::oled();
    if accent {
        spec.look.seed.accent = Some(oled_ui::theme::Rgb(ACCENT.0, ACCENT.1, ACCENT.2));
    }
    Tokens::resolve(&spec, &SysOverlay::none())
}

fn px(img: &Image, x: i32, y: i32) -> u32 {
    img.px[(y as u32 * img.w + x as u32) as usize]
}

fn blue(img: &Image, x: i32, y: i32) -> u32 {
    px(img, x, y) & 0xFF
}

fn at(x: i32, y: i32) -> PointL {
    PointL { x, y }
}

fn icon(size: IconSize, ink: IconInk, dpi: u32, t: Tokens) -> Harness<Rig<IconButton>> {
    let mut b = IconButton::new(WidgetId(1), Glyph::ChevronLeft, Text::from("Back \u{b7} Alt+\u{2190}"));
    b.set_size(size);
    b.set_ink(ink);
    Harness::new(Rig::new(b, (10, 8, 32, 32)), SizeL { w: 64, h: 48 }, dpi, t)
}

#[test]
fn icon_button_sizes_follow_the_dpi_and_old_callers_keep_28() {
    for dpi in [96, 120, 144, 192] {
        let s = Scale { dpi };
        let want = |size| icon(size, IconInk::Secondary, dpi, Tokens::oled()).screen().pref;
        assert_eq!(want(IconSize::Control), SizeP { w: s.px(28), h: s.px(28) }, "dpi {dpi}");
        assert_eq!(want(IconSize::Large), SizeP { w: s.px(32), h: s.px(32) }, "dpi {dpi}");
        assert_eq!(want(IconSize::Small), SizeP { w: s.px(24), h: s.px(24) }, "dpi {dpi}");
    }
    let old = IconButton::new(WidgetId(1), Glyph::ChevronLeft, Text::from("Back"));
    let mut h = Harness::new(Rig::new(old, (10, 8, 32, 32)), SizeL { w: 64, h: 48 }, 96, Tokens::oled());
    assert_eq!(h.screen().pref, SizeP { w: 28, h: 28 });
    let _ = h.render();
}

#[test]
fn icon_button_hover_fades_in_over_90_and_out_over_83() {
    let mut h = icon(IconSize::Large, IconInk::Secondary, 96, Tokens::oled());
    // The plate spans x 10..42, y 8..40; (14, 14) is inside it away from the glyph and the corner.
    assert_eq!(blue(&h.render(), 14, 14), 0, "no plate at rest");
    h.hover(at(26, 24));
    h.advance(45);
    let mid = blue(&h.render(), 14, 14);
    assert!(mid > 0 && mid < 26, "half way in: {mid}");
    h.advance(200);
    let img = h.render();
    assert_eq!(blue(&img, 14, 14), 26, "the hover plate is alpha 26");
    let rim = blue(&img, 26, 8);
    assert!((rim as i32 - 67).abs() <= 2, "the rim, alpha 46 over the plate: {rim}");
    h.hover(at(60, 44));
    h.advance(30);
    let out = blue(&h.render(), 14, 14);
    assert!(out > 0 && out < 26, "still fading out at 30 ms: {out}");
    h.advance(100);
    assert_eq!(blue(&h.render(), 14, 14), 0, "gone after DUR_EXIT");
}

#[test]
fn icon_button_hover_is_instant_under_reduced_motion() {
    let spec = ThemeSpec::oled();
    let sys = SysOverlay { reduced_motion: true, ..SysOverlay::none() };
    let mut h = icon(IconSize::Large, IconInk::Secondary, 96, Tokens::resolve(&spec, &sys));
    h.hover(at(26, 24));
    assert_eq!(blue(&h.render(), 14, 14), 26, "no fade");
    h.hover(at(60, 44));
    assert_eq!(blue(&h.render(), 14, 14), 0, "no fade out");
}

#[test]
fn icon_button_ink_one_is_brighter_than_ink_two() {
    let max = |ink| {
        let mut h = icon(IconSize::Large, ink, 96, Tokens::oled());
        let img = h.render();
        (0..img.px.len()).map(|i| img.px[i] & 0xFF).max().unwrap()
    };
    let (one, two) = (max(IconInk::Primary), max(IconInk::Secondary));
    assert!(one > two, "Ink 1 {one} against Ink 2 {two}");
}

fn seg(click: bool, t: Tokens, sel: Option<usize>) -> Harness<Rig<Segmented>> {
    let opts = ["Gruppi", "Albero", "Elenco"].iter().map(|o| Text::from(*o)).collect();
    let mut s = Segmented::new(WidgetId(1), Text::from("View"), opts, sel);
    s.set_click_style(click);
    Harness::new(Rig::new(s, (10, 8, 200, 32)), SizeL { w: 224, h: 48 }, 96, t)
}

fn count(img: &Image, ink: u32) -> usize {
    img.px.iter().filter(|p| **p == ink).count()
}

#[test]
fn segmented_click_style_is_a_32_track_with_an_accent_underline() {
    let mut h = seg(true, tokens(true), Some(1));
    assert_eq!(h.screen().pref.h, 32);
    let img = h.render();
    // The underline: 2 px high, the chosen segment's width less 8 on each side.
    let n = count(&img, ACCENT_PX);
    assert!((2 * 20..=2 * 90).contains(&n), "an underline of accent pixels: {n}");
    // Only the chosen segment has one: under the default style there is none.
    let mut old = seg(false, tokens(true), Some(1));
    assert_eq!(old.screen().pref.h, 24, "the old track is 24 high");
    assert_eq!(count(&old.render(), ACCENT_PX), 0);
}

#[test]
fn segmented_hover_is_a_plate_and_the_ring_is_around_the_track() {
    let mut h = seg(true, tokens(true), Some(1));
    let w = h.screen().pref.w;
    let (l, probe_y) = (210 - w, 8 + 8);
    let rest = blue(&h.render(), l + 8, probe_y);
    h.hover(at(l + 20, 24));
    h.advance(200);
    let hot = blue(&h.render(), l + 8, probe_y);
    assert!(hot >= rest + 20, "the hovered segment has a plate: {rest} -> {hot}");
    // No ring until the keyboard is used; then one accent ring 2 px wide, 2 px outside the track (y 8).
    h.hover(at(2, 2));
    h.advance(200);
    assert_eq!(px(&h.render(), 100, 5), 0xFF00_0000, "no ring after the pointer");
    h.key("Tab");
    let img = h.render();
    assert_eq!(px(&img, 100, 5), ACCENT_PX, "the ring around the track");
    assert_eq!(px(&img, 100, 4), ACCENT_PX, "two px wide");
}

#[test]
fn segmented_arrows_move_the_choice() {
    let mut h = seg(true, tokens(false), Some(1));
    h.key("Tab").key("Right").key("Left").key("Left").key("Left");
    assert_eq!(h.screen().outs, [SegOut::Selected(2), SegOut::Selected(1), SegOut::Selected(0)]);
}

#[test]
fn segmented_underline_is_the_highlight_under_high_contrast() {
    let hc = HcColors {
        window: (0, 0, 0),
        window_text: (255, 255, 255),
        highlight: (0x1A, 0xEB, 0xFF),
        highlight_text: (0, 0, 0),
        gray_text: (0x3F, 0xF2, 0x3F),
    };
    let t = Tokens::resolve(&ThemeSpec::oled(), &SysOverlay { high_contrast: Some(hc), ..SysOverlay::none() });
    let mut h = seg(true, t, Some(1));
    let want = 0xFF00_0000 | (0x1A << 16) | (0xEB << 8) | 0xFF;
    assert!(count(&h.render(), want) >= 2 * 20, "the underline takes the highlight");
}

fn field(f: impl FnOnce(&mut TextField), t: Tokens) -> Harness<Rig<TextField>> {
    let mut tf = TextField::new(WidgetId(1), FieldKind::Search);
    tf.set_click_style(true);
    tf.set_placeholder(Text::from("Search"));
    tf.set_keycap(Some(Text::from("Ctrl+F")));
    tf.set_clear_button(true);
    f(&mut tf);
    Harness::new(Rig::new(tf, (8, 8, 220, 32)), SizeL { w: 240, h: 56 }, 96, t)
}

/// The field's right end (x 170..224, y 10..38).
fn region(img: &Image) -> Vec<u32> {
    let mut v = Vec::new();
    for y in 10..38 {
        for x in 170..224 {
            v.push(px(img, x, y));
        }
    }
    v
}

/// Its pixels brighter than the plate: the keycap's rim and label, or the cross.
fn right_end(img: &Image) -> usize {
    region(img).iter().filter(|p| **p & 0xFF > 30).count()
}

#[test]
fn text_field_click_style_geometry_and_rest() {
    let mut h = field(|_| {}, tokens(true));
    assert_eq!(h.screen().pref.h, 32);
    let img = h.render();
    assert_eq!(blue(&img, 150, 14), 15, "fill_control");
    assert!(right_end(&img) > 20, "the keycap is drawn at the right end");
    let plain = Harness::new(
        Rig::new(TextField::new(WidgetId(1), FieldKind::Plain), (8, 8, 220, 32)),
        SizeL { w: 240, h: 56 },
        96,
        Tokens::oled(),
    );
    assert_eq!(plain.screen().pref.h, 28, "the old field keeps its height");
}

#[test]
fn text_field_hover_rim_and_focus_without_an_outer_ring() {
    let mut h = field(|_| {}, tokens(true));
    let rest = blue(&h.render(), 100, 8);
    h.hover(at(100, 24));
    h.advance(100);
    let hot = blue(&h.render(), 100, 8);
    assert!(hot >= rest + 15, "rim_field_hot: {rest} -> {hot}");
    h.hover(at(2, 2));
    h.key("Tab");
    let img = h.render();
    assert_eq!(px(&img, 100, 8), ACCENT_PX, "a 1 px accent rim");
    assert_eq!(blue(&img, 150, 14), 16, "fill_field_focus: the accent at alpha 16");
    for y in 4..8 {
        assert_eq!(px(&img, 100, y), 0xFF00_0000, "no outer ring at row {y}");
    }
}

#[test]
fn text_field_clear_cross_replaces_the_keycap_while_it_holds_text() {
    let mut h = field(|_| {}, tokens(false));
    let before = region(&h.render());
    h.key("Tab").type_text("ab");
    assert_eq!(h.screen().w.text(), "ab");
    let dump = h.a11y_dump();
    assert_eq!(dump.matches("Button").count(), 1, "the clear button: {dump}");
    let after = region(&h.render());
    assert_ne!(before, after, "the keycap is gone and the cross is there");
    h.type_text("").key("Ctrl+A").key("Back");
    assert_eq!(h.screen().w.text(), "");
    assert!(!h.a11y_dump().contains("Button"), "the keycap is back");
}

#[test]
fn text_field_disabled_is_off() {
    let mut h = field(|f| f.set_enabled(false), tokens(false));
    let img = h.render();
    assert_eq!(blue(&img, 150, 14), 7, "fill alpha 7");
    let rim = blue(&img, 100, 8);
    assert!((rim as i32 - 32).abs() <= 2, "rim alpha 26 over the fill: {rim}");
    assert!(right_end(&img) == 0, "no keycap on a disabled field");
}

#[test]
fn toggle_on_and_checkbox_checked_take_the_accent() {
    let mut on = Toggle::new(WidgetId(1), Text::from(""), true);
    on.set_enabled(true);
    let mut h = Harness::new(Rig::new(on, (10, 8, 100, 24)), SizeL { w: 120, h: 40 }, 96, tokens(true));
    let img = h.render();
    // The track spans x 78..110, the knob 95..107: x 82 is track only, (101, 20) the knob's middle.
    assert_eq!(px(&img, 82, 20), ACCENT_PX, "accent track");
    assert_eq!(px(&img, 101, 20), 0xFF00_0000, "black knob");
    let mut c = Checkbox::new(WidgetId(1), Text::from(""), true);
    c.set_enabled(true);
    let mut h = Harness::new(Rig::new(c, (10, 8, 100, 24)), SizeL { w: 120, h: 40 }, 96, tokens(true));
    assert_eq!(px(&h.render(), 12, 20), ACCENT_PX, "accent fill");
    let off = Checkbox::new(WidgetId(1), Text::from(""), false);
    let mut h = Harness::new(Rig::new(off, (10, 8, 100, 24)), SizeL { w: 120, h: 40 }, 96, tokens(true));
    assert_eq!(blue(&h.render(), 14, 14), 15, "off is unchanged");
    let _ = CheckOut::Changed(true);
}

/// A chip measured and painted at the origin.
struct Chip {
    text: String,
    chord: Option<String>,
    size: SizeP,
    cmds: CommandTable,
}

impl Screen for Chip {
    fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
        self.size = chip_size(cx, &self.text, self.chord.as_deref());
        avail
    }

    fn paint(&self, cx: &mut PaintCx) {
        paint_chip(cx, PointP { x: 0, y: 0 }, &self.text, self.chord.as_deref());
    }

    fn event(&mut self, _cx: &mut EventCx, _ev: &Event) -> Reply {
        Reply::None
    }

    fn commands(&self) -> &CommandTable {
        &self.cmds
    }
}

fn chip(text: &str, chord: Option<&str>, dpi: u32) -> Harness<Chip> {
    let c = Chip {
        text: text.to_string(),
        chord: chord.map(str::to_string),
        size: SizeP { w: 0, h: 0 },
        cmds: CommandTable::new(),
    };
    Harness::new(c, SizeL { w: 400, h: 200 }, dpi, Tokens::oled())
}

#[test]
fn the_chip_is_5_by_9_padded_with_the_shortcut_10_after_the_text() {
    for dpi in [96, 144] {
        let s = Scale { dpi };
        let bare = chip("Copy", None, dpi).screen().size;
        let chord = chip("Ctrl+C", None, dpi).screen().size;
        let both = chip("Copy", Some("Ctrl+C"), dpi).screen().size;
        let (text_w, chord_w) = (bare.w - 2 * s.px(9), chord.w - 2 * s.px(9));
        assert_eq!(both.w, bare.w + s.px(10) + chord_w, "dpi {dpi}");
        assert_eq!(both.h, bare.h, "one line");
        assert!(text_w > 0 && bare.h > 2 * s.px(5));
    }
}

#[test]
fn a_long_tip_wraps_at_360() {
    let long = "Closes the windows of this group and everything that was started from them ".repeat(4);
    for dpi in [96, 144] {
        let s = Scale { dpi };
        let one = chip("Copy", None, dpi).screen().size;
        let big = chip(&long, None, dpi).screen().size;
        assert!(big.w <= s.px(360), "max width at {dpi}: {}", big.w);
        assert!(big.h >= 2 * one.h - 2 * s.px(5), "wrapped to lines: {} against {}", big.h, one.h);
    }
}

#[test]
fn the_chip_is_the_window_colour_with_the_tooltip_rim() {
    let mut h = chip("Copy", Some("Ctrl+C"), 96);
    let img = h.render();
    let w = h.screen().size.w;
    assert_eq!(blue(&img, w / 2, 0), 58, "rim_tooltip: white at alpha 58");
    assert_eq!(blue(&img, w / 2, 5), 0, "the window colour inside");
}
