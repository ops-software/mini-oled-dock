//! The band's own icon, the chart's read-out for assistive tools, its chords and its empty slots, and the field's
//! high-contrast inks.

use std::cell::Cell;

use oled_ui::command::CommandTable;
use oled_ui::cx::{EventCx, LayoutCx, PaintCx};
use oled_ui::event::{Event, Reply};
use oled_ui::geom::{PointL, RectP, SizeL, SizeP};
use oled_ui::gfx::image::IconBitmap;
use oled_ui::harness::{Harness, Image};
use oled_ui::node::{Text, WidgetId};
use oled_ui::screen::{Screen, Widget};
use oled_ui::theme::{HcColors, Ink, SysOverlay, ThemeSpec, Tokens};
use oled_ui::widgets::{
    BandSelection, BarEntry, BarStyle, ButtonKind, ChartStyle, CommandBar, CommandItem, FieldKind, LineChart,
    LineScale, LineSeries, TextField,
};
use oled_ui::{CommandId, Glyph};

const BLUE: Ink = Ink::solid(0x4E, 0xA4, 0xE8);

fn hc() -> Tokens {
    let hc = HcColors {
        window: (10, 20, 30),
        window_text: (250, 240, 230),
        highlight: (26, 235, 255),
        highlight_text: (0, 0, 0),
        gray_text: (200, 100, 50),
    };
    Tokens::resolve(&ThemeSpec::oled(), &SysOverlay { high_contrast: Some(hc), ..SysOverlay::none() })
}

// ---- the band's selection icon ----

struct Band {
    bar: CommandBar,
    cmds: CommandTable,
}

impl Screen for Band {
    fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
        self.bar.layout(cx, RectP::wh(0, 0, cx.px(600), cx.px(44)));
        avail
    }

    fn paint(&self, cx: &mut PaintCx) {
        self.bar.paint(cx);
    }

    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Reply {
        self.bar.event(cx, ev);
        Reply::None
    }

    fn commands(&self) -> &CommandTable {
        &self.cmds
    }
}

const MAGENTA: u32 = 0xFFFF_00FF;

fn band(icon: Option<IconBitmap>) -> Harness<Band> {
    let item = CommandItem::new(CommandId(1), Glyph::CmdCopy, Text::from("Copy"), ButtonKind::Command);
    let mut bar = CommandBar::new(WidgetId(7), BarStyle::Band, vec![BarEntry::Item(item)]);
    bar.set_name(Text::from("Commands"));
    bar.set_selection(Some(BandSelection { glyph: Glyph::Window, name: Text::from("Ember"), count: None }));
    bar.set_selection_icon(icon);
    Harness::new(Band { bar, cmds: CommandTable::new() }, SizeL { w: 600, h: 44 }, 96, Tokens::oled())
}

fn count(img: &Image, px: u32) -> usize {
    img.px.iter().filter(|p| **p == px).count()
}

#[test]
fn the_selection_icon_setter_has_this_signature() {
    let _: fn(&mut CommandBar, Option<IconBitmap>) = CommandBar::set_selection_icon;
}

#[test]
fn a_selection_with_an_icon_paints_its_pixels_and_none_paints_the_glyph() {
    let bmp = IconBitmap { width: 16, height: 16, pixels: vec![MAGENTA; 256] };
    let mut with = band(Some(bmp));
    let img = with.render();
    assert_eq!(count(&img, MAGENTA), 256, "the 16 x 16 picture, pixel for pixel");
    let mut without = band(None);
    let plain = without.render();
    assert_eq!(count(&plain, MAGENTA), 0);
    let glyph_px = plain.px.iter().zip(&img.px).filter(|(a, b)| a != b).count();
    assert!(glyph_px >= 256, "the picture replaces the glyph in its slot: {glyph_px}");
}

// ---- the chart ----

struct Chart {
    chart: LineChart,
    handled: Vec<Option<()>>,
    cmds: CommandTable,
}

impl Screen for Chart {
    fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
        self.chart.layout(cx, RectP::wh(cx.px(8), cx.px(8), cx.px(320), cx.px(144)));
        avail
    }

    fn paint(&self, cx: &mut PaintCx) {
        self.chart.paint(cx);
    }

    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Reply {
        let r = self.chart.event(cx, ev);
        if matches!(ev, Event::Key { down: true, .. }) {
            self.handled.push(r);
        }
        Reply::None
    }

    fn commands(&self) -> &CommandTable {
        &self.cmds
    }
}

fn chart(n: usize) -> Harness<Chart> {
    let mut c = LineChart::new(WidgetId(1), Text::from("CPU"), ChartStyle::Main, LineScale::Percent);
    let values: Vec<f32> = (0..n).map(|i| 10.0 + i as f32).collect();
    c.set(&[LineSeries::new(&values, BLUE)]);
    c.set_labels(|m| format!("{m}"), Text::from("a"), Text::from("b"));
    c.set_value_text(Text::from("34 %"));
    c.set_readout(|age, v| (format!("{age} samples ago"), format!("{:.0} %", v[0])));
    Harness::new(
        Chart { chart: c, handled: Vec::new(), cmds: CommandTable::new() },
        SizeL { w: 336, h: 160 },
        96,
        Tokens::oled(),
    )
}

#[test]
fn a_pointer_move_updates_the_value_text_of_the_node() {
    let mut h = chart(60);
    assert!(h.a11y_dump().contains("34 %"));
    let plot = h.screen().chart.plot();
    h.hover(PointL { x: plot.l + 100, y: plot.t + 40 });
    let dump = h.a11y_dump();
    assert!(dump.contains(" %, ") && dump.contains(" samples ago"), "{dump}");
    assert!(!dump.contains("34 %"), "{dump}");
    h.hover(PointL { x: plot.l + 100, y: plot.b + 8 });
    let (age, dump) = (h.screen().chart.readout_age(), h.a11y_dump());
    assert!(dump.contains("34 %"), "the plain value comes back with the pointer gone ({age:?}): {dump}");
}

#[test]
fn chords_with_alt_ctrl_or_win_are_left_to_the_application() {
    let mut h = chart(60);
    h.key("Tab");
    assert_eq!(h.screen().chart.readout_age(), Some(0));
    h.screen_mut().handled.clear();
    h.key("Alt+Left").key("Ctrl+Home");
    assert_eq!(h.screen().chart.readout_age(), Some(0), "neither chord moved the read-out");
    assert_eq!(h.screen().handled, vec![None, None], "and neither was taken");
    h.key("Left");
    assert_eq!(h.screen().chart.readout_age(), Some(1));
    assert_eq!(h.screen().handled.last(), Some(&Some(())));
}

#[test]
fn keys_stay_on_the_filled_slots() {
    let mut h = chart(10);
    h.key("Tab");
    h.key("Home");
    assert_eq!(h.screen().chart.readout_age(), Some(9), "Home is the oldest sample there is");
    h.key("Left");
    assert_eq!(h.screen().chart.readout_age(), Some(9));
    h.key("PageUp");
    assert_eq!(h.screen().chart.readout_age(), Some(9));
    h.key("End");
    h.key("PageUp");
    assert_eq!(h.screen().chart.readout_age(), Some(9), "ten back from the newest stops at the oldest");
    h.key("PageDown");
    assert_eq!(h.screen().chart.readout_age(), Some(0));
    h.key("Right");
    assert_eq!(h.screen().chart.readout_age(), Some(0));
}

// ---- the field under high contrast ----

struct Field {
    w: TextField,
    cmds: CommandTable,
    width: Cell<i32>,
}

impl Screen for Field {
    fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
        self.w.layout(cx, RectP::wh(cx.px(8), cx.px(8), cx.px(self.width.get()), cx.px(32)));
        avail
    }

    fn paint(&self, cx: &mut PaintCx) {
        self.w.paint(cx);
    }

    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Reply {
        self.w.event(cx, ev);
        Reply::None
    }

    fn commands(&self) -> &CommandTable {
        &self.cmds
    }
}

fn field(enabled: bool, keycap: bool) -> Harness<Field> {
    let mut w = TextField::new(WidgetId(3), FieldKind::Search);
    w.set_click_style(true);
    w.set_enabled(enabled);
    w.set_keycap(keycap.then(|| Text::from("Ctrl+F")));
    Harness::new(Field { w, cmds: CommandTable::new(), width: Cell::new(240) }, SizeL { w: 260, h: 48 }, 96, hc())
}

const WINDOW: u32 = 0xFF0A_141E;
const WINDOW_TEXT: u32 = 0xFFFA_F0E6;

/// The longest run of `px` along one row.
fn run(img: &Image, px: u32) -> usize {
    let mut best = 0;
    for row in img.px.chunks(img.w as usize) {
        let mut n = 0;
        for p in row {
            n = if *p == px { n + 1 } else { 0 };
            best = best.max(n);
        }
    }
    best
}

#[test]
fn a_disabled_field_keeps_the_high_contrast_inks_at_full_alpha() {
    let img = field(false, false).render();
    assert!(count(&img, WINDOW) > 4000, "the fill is Window");
    assert!(run(&img, WINDOW_TEXT) >= 150, "the rim is WindowText, its whole width: {}", run(&img, WINDOW_TEXT));
}

#[test]
fn the_keycap_rim_is_window_text_under_high_contrast() {
    let with = field(true, true).render();
    let without = field(true, false).render();
    // The keycap's top and bottom edges are WindowText runs of their own, apart from the field's rim.
    let rows = |img: &Image| {
        img.px.chunks(img.w as usize).filter(|r| r.iter().filter(|p| **p == WINDOW_TEXT).count() >= 24).count()
    };
    assert!(rows(&with) >= rows(&without) + 2, "{} vs {}", rows(&with), rows(&without));
}
