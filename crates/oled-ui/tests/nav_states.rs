//! The 1.9.0 navigation entries through the Harness: sidebar entries, drive entries with their capacity bar, the rail
//! (expanded and collapsed), the pin's own hit target, the capacity variant of Progress and the splitter's inks. The old
//! rows (Classic) keep their geometry; the new API is pinned here.

use oled_ui::command::CommandTable;
use oled_ui::cx::{EventCx, LayoutCx, PaintCx};
use oled_ui::event::{Event, Reply};
use oled_ui::geom::{PointL, RectP, SizeL, SizeP};
use oled_ui::harness::{Harness, Image};
use oled_ui::model::FgRole;
use oled_ui::node::{Text, WidgetId};
use oled_ui::screen::{Screen, Widget};
use oled_ui::theme::{HcColors, SysOverlay, ThemeSpec, Tokens};
use oled_ui::widgets::progress::{paint_capacity, ProgressLook, CAPACITY_H};
use oled_ui::widgets::sidebar::{
    DriveLine, NavAction, NavEntry, NavLook, NavOut, DRIVE_H, ENTRIES_STYLE, ENTRY_H, RAIL_COLLAPSED_W, RAIL_H,
    RAIL_STYLE, SECTION_H,
};
use oled_ui::widgets::{Progress, SidebarItem, SidebarList, SidebarOut, SidebarStyle, SplitView};
use oled_ui::Glyph;

const SIZE: SizeL = SizeL { w: 200, h: 320 };

struct Rig {
    list: SidebarList,
    outs: Vec<NavOut>,
    cmds: CommandTable,
}

impl Screen for Rig {
    fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
        self.list.layout(cx, RectP::wh(0, 0, avail.w, avail.h));
        avail
    }

    fn paint(&self, cx: &mut PaintCx) {
        self.list.paint(cx);
    }

    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Reply {
        if let Some(o) = self.list.event_nav(cx, ev) {
            self.outs.push(o);
        }
        Reply::None
    }

    fn commands(&self) -> &CommandTable {
        &self.cmds
    }
}

fn item(key: u64, label: &'static str) -> SidebarItem {
    SidebarItem {
        key,
        label: Text::from(label),
        glyph: Some(Glyph::Folder),
        icon: None,
        depth: 0,
        expandable: false,
        expanded: false,
        section: false,
        trailing: None,
        disabled: false,
        busy: false,
    }
}

fn section(key: u64, label: &'static str) -> SidebarItem {
    SidebarItem { section: true, glyph: None, ..item(key, label) }
}

fn drive(used: f32) -> NavEntry {
    NavEntry { drive: Some(DriveLine { free: Text::from("412 GB"), used }), ..NavEntry::default() }
}

fn harness(dpi: u32, list: SidebarList, tokens: Tokens) -> Harness<Rig> {
    let mut h = Harness::new(Rig { list, outs: Vec::new(), cmds: CommandTable::new() }, SIZE, dpi, tokens);
    h.render();
    h
}

/// Entries: a section, two entries, a drive at 40 %, a drive at 95 %, a drive not ready, a hand-off entry.
fn entries() -> SidebarList {
    SidebarList::new(WidgetId(1), ENTRIES_STYLE)
        .with_look(NavLook::Entries)
        .with_items(vec![
            section(1, "Quick access"),
            item(2, "Documents"),
            item(3, "Projects"),
            item(4, "System (C:)"),
            item(5, "Data (D:)"),
            item(6, "Stick (E:)"),
            item(7, "Network"),
        ])
        .with_entry(3, NavEntry { action: Some((NavAction::Pin, Text::from("Unpin"))), ..NavEntry::default() })
        .with_entry(4, drive(0.4))
        .with_entry(5, drive(0.95))
        .with_entry(6, NavEntry { not_ready: Some(Text::from("Not ready")), ..drive(0.0) })
        .with_entry(
            7,
            NavEntry { action: Some((NavAction::External, Text::from("Opens elsewhere"))), ..NavEntry::default() },
        )
}

fn rail(collapsed: bool) -> SidebarList {
    let mut l = SidebarList::new(WidgetId(2), RAIL_STYLE)
        .with_look(NavLook::Rail { collapsed })
        .with_items(vec![item(1, "Processes"), item(2, "Performance"), item(3, "Details"), item(9, "Settings")])
        .with_entry(2, NavEntry { tip: Some(Text::from("Performance  Ctrl+2")), ..NavEntry::default() })
        .with_entry(9, NavEntry { foot: true, ..NavEntry::default() });
    l.set_current(Some(2));
    l
}

fn rect_of(h: &Harness<Rig>, key: u64) -> RectP {
    h.screen().list.entry_rect(key).unwrap()
}

fn grey(img: &Image, x: i32, y: i32) -> u32 {
    img.px[(y * img.w as i32 + x) as usize] & 0xFF
}

fn rgb(img: &Image, x: i32, y: i32) -> (u32, u32, u32) {
    let p = img.px[(y * img.w as i32 + x) as usize];
    ((p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF)
}

fn centre(r: RectP) -> PointL {
    PointL { x: (r.l + r.r) / 2, y: (r.t + r.b) / 2 }
}

fn hc() -> Tokens {
    let hc = HcColors {
        window: (0, 0, 0),
        window_text: (255, 255, 255),
        highlight: (26, 235, 255),
        highlight_text: (0, 0, 0),
        gray_text: (63, 242, 63),
    };
    Tokens::resolve(&ThemeSpec::oled(), &SysOverlay { high_contrast: Some(hc), ..SysOverlay::none() })
}

#[test]
fn heights_and_insets_follow_the_scale() {
    for dpi in [96u32, 120, 144, 192] {
        let s = oled_ui::geom::Scale { dpi };
        let h = harness(dpi, entries(), Tokens::oled());
        let (sec, doc, c, d) = (rect_of(&h, 1), rect_of(&h, 2), rect_of(&h, 4), rect_of(&h, 5));
        assert_eq!(sec.h(), s.px(SECTION_H), "section at {dpi}");
        assert_eq!(doc.h(), s.px(ENTRY_H), "entry at {dpi}");
        assert_eq!((c.h(), d.h()), (s.px(DRIVE_H), s.px(DRIVE_H)), "drive at {dpi}");
        assert_eq!(doc.l, s.px(8), "inset at {dpi}");
        assert_eq!(doc.r, s.px(SIZE.w) - s.px(8), "inset at {dpi}");
        assert_eq!(doc.t, sec.b, "rows are contiguous at {dpi}");
        let r = harness(dpi, rail(false), Tokens::oled());
        let (a, b) = (rect_of(&r, 1), rect_of(&r, 2));
        assert_eq!((a.h(), b.t - a.b), (s.px(RAIL_H), s.px(2)), "rail at {dpi}");
        let r = harness(dpi, rail(true), Tokens::oled());
        assert_eq!(rect_of(&r, 1).w(), s.px(RAIL_COLLAPSED_W), "collapsed at {dpi}");
    }
}

#[test]
fn the_foot_sits_at_the_bottom() {
    for dpi in [96u32, 144] {
        let h = harness(dpi, rail(false), Tokens::oled());
        let foot = rect_of(&h, 9);
        assert_eq!(foot.b, oled_ui::geom::Scale { dpi }.px(SIZE.h), "foot at {dpi}");
        assert!(foot.t > rect_of(&h, 3).b);
    }
}

#[test]
fn plates_follow_the_state_inks() {
    let mut h = harness(96, entries(), Tokens::oled());
    let (doc, proj) = (rect_of(&h, 2), rect_of(&h, 3));
    let img = h.render();
    // Rest: no plate. A clear spot in the plate, left of the right padding and past any text.
    let spot = |r: RectP| (r.r - 40, (r.t + r.b) / 2);
    let (x, y) = spot(doc);
    assert_eq!(grey(&img, x, y), 0, "rest");
    h.hover(centre(doc));
    h.advance(300);
    let img = h.render();
    assert_eq!(grey(&img, x, y), 26, "hover plate");
    // The rim, a pixel inside the top edge, is brighter than the plate.
    assert!(grey(&img, x, doc.t) > 40, "hover rim {}", grey(&img, x, doc.t));
    // Current: the nav plate, 28.
    let mut l = entries();
    l.set_current(Some(2));
    let mut h = harness(96, l, Tokens::oled());
    let img = h.render();
    assert_eq!(grey(&img, x, y), 28, "current");
    // The window inactive: 22 and a white half bar.
    h.set_active(false);
    let img = h.render();
    assert_eq!(grey(&img, x, y), 22, "inactive");
    let bar = grey(&img, doc.l + 1, doc.t + 16);
    assert!((bar as i32 - 139).abs() <= 1, "inactive bar: white at half over the plate, {bar}");
    let _ = proj;
}

#[test]
fn the_bar_sits_at_8_on_entries_and_10_on_rail_entries() {
    let mut l = entries();
    l.set_current(Some(2));
    let mut h = harness(96, l, Tokens::oled());
    let (r, img) = (rect_of(&h, 2), h.render());
    for (y, want) in [(r.t + 7, 28), (r.t + 8, 255), (r.t + 23, 255), (r.t + 24, 28)] {
        assert_eq!(grey(&img, r.l + 1, y), want, "bar row {}", y - r.t);
    }
    assert_eq!(grey(&img, r.l + 3, r.t + 16), 28, "3 px wide");
    let mut h = harness(96, rail(false), Tokens::oled());
    let (r, img) = (rect_of(&h, 2), h.render());
    for (y, want) in [(r.t + 9, 28), (r.t + 10, 255), (r.t + 25, 255), (r.t + 26, 28)] {
        assert_eq!(grey(&img, r.l + 1, y), want, "rail bar row {}", y - r.t);
    }
    // 200 %: 6 px wide, 32 px tall.
    let mut h = harness(192, rail(false), Tokens::oled());
    let (r, img) = (rect_of(&h, 2), h.render());
    assert_eq!((grey(&img, r.l + 5, r.t + 36), grey(&img, r.l + 6, r.t + 36)), (255, 28));
    assert_eq!((grey(&img, r.l + 3, r.t + 22), grey(&img, r.l + 3, r.t + 18)), (255, 28));
    assert_eq!((grey(&img, r.l + 3, r.t + 49), grey(&img, r.l + 3, r.t + 54)), (255, 28));
}

#[test]
fn the_rail_glyph_takes_the_accent_when_current() {
    let mut spec = ThemeSpec::oled();
    spec.look.seed.accent = Some(oled_ui::theme::Rgb(0x6C, 0xB6, 0xFF));
    let t = Tokens::resolve(&spec, &SysOverlay::none());
    let mut h = harness(96, rail(false), t);
    let (r, img) = (rect_of(&h, 2), h.render());
    // The bar is the accent; some pixel of the 16 px glyph box (12 px in) is too, and the names stay white.
    assert_eq!(rgb(&img, r.l + 1, r.t + 18), (0x6C, 0xB6, 0xFF));
    let glyph_box = img.crop(RectP::wh(r.l + 12, r.t + 10, 16, 16));
    assert!(glyph_box.px.iter().any(|p| (p >> 16) & 0xFF < 0x90 && p & 0xFF > 0xE0), "accent glyph");
    let name = img.crop(RectP::wh(r.l + 40, r.t + 6, 100, 24));
    assert!(
        name.px.iter().all(|p| {
            let (r, b) = ((p >> 16) & 0xFF, p & 0xFF);
            r == b
        }),
        "text stays grey and white"
    );
}

#[test]
fn a_collapsed_rail_shows_names_in_tooltips() {
    let h = harness(96, rail(true), Tokens::oled());
    let l = &h.screen().list;
    assert_eq!(l.tooltip(1).as_deref(), Some("Processes"));
    assert_eq!(l.tooltip(2).as_deref(), Some("Performance  Ctrl+2"), "an own tip wins");
    // The glyph is centred in the 32 px entry and no name is drawn.
    let mut h = harness(96, rail(true), Tokens::oled());
    let (r, img) = (rect_of(&h, 1), h.render());
    let glyph = img.crop(RectP::wh(r.l + 8, r.t + 10, 16, 16));
    assert!(glyph.px.iter().any(|p| p & 0xFF != 0), "centred glyph");
    let beyond = img.crop(RectP::wh(r.r + 2, r.t, 120, r.h()));
    assert!(beyond.px.iter().all(|p| p & 0xFFFFFF == 0), "no name");
    // The expanded rail has no tooltip of its own, except an explicit one.
    let h = harness(96, rail(false), Tokens::oled());
    assert_eq!(h.screen().list.tooltip(1), None);
    assert!(h.screen().list.tooltip(2).is_some());
}

#[test]
fn the_pin_is_its_own_hit_target() {
    let mut h = harness(96, entries(), Tokens::oled());
    let (entry, pin) = (rect_of(&h, 3), h.screen().list.action_rect(3).unwrap());
    assert_eq!((pin.w(), pin.h()), (24, 24));
    assert!(
        entry.contains(oled_ui::geom::PointP { x: pin.l, y: pin.t })
            && entry.contains(oled_ui::geom::PointP { x: pin.r - 1, y: pin.b - 1 })
    );
    assert!(h.screen().list.action_rect(2).is_none(), "an entry without a pin has no target");
    assert!(h.screen().list.action_rect(7).is_none(), "an external arrow is no target of its own");
    assert!(h.a11y_dump().contains("Button \"Unpin\""), "{}", h.a11y_dump());
    h.click(centre(pin));
    assert_eq!(h.screen().outs, [NavOut::Action(3)]);
    h.click(PointL { x: entry.l + 60, y: (entry.t + entry.b) / 2 });
    assert_eq!(h.screen().outs.last(), Some(&NavOut::Entry(SidebarOut::Activated(3))));
    assert_eq!(h.screen().outs.len(), 2, "the pin click did not activate the entry");
    assert_eq!(h.screen().list.tooltip(3), None, "the entry's tooltip is not the pin's");
}

#[test]
fn the_pin_shows_on_hover_and_the_arrow_always() {
    let mut h = harness(96, entries(), Tokens::oled());
    let (proj, net) = (rect_of(&h, 3), rect_of(&h, 7));
    let pin = h.screen().list.action_rect(3).unwrap();
    let glyph_at = |r: RectP, pin: RectP| RectP::wh(pin.l + 4, r.t + 8, 16, 16).inset(0, 0);
    let img = h.render();
    let lit = |img: &Image, r: RectP| img.crop(r).px.iter().any(|p| p & 0xFF != 0);
    assert!(!lit(&img, glyph_at(proj, pin)), "no pin at rest");
    let arrow = RectP::wh(net.r - 10 - 16, net.t + 8, 16, 16);
    assert!(lit(&img, arrow), "the arrow is there at rest");
    h.hover(centre(proj));
    h.advance(300);
    let img = h.render();
    assert!(lit(&img, glyph_at(proj, pin)), "the pin shows under the pointer");
    let ink = |img: &Image| img.crop(glyph_at(proj, pin)).px.iter().map(|p| p & 0xFF).max().unwrap();
    let on_entry = ink(&img);
    h.hover(centre(pin));
    h.advance(300);
    assert!(ink(&h.render()) > on_entry, "brighter under the pointer itself");
    // The entry keeps its plate while the pointer is on the pin.
    let img = h.render();
    assert_eq!(grey(&img, proj.l + 120, (proj.t + proj.b) / 2), 26);
}

#[test]
fn drive_bars_use_the_disk_hue_and_attention_over_90() {
    let mut h = harness(96, entries(), Tokens::oled());
    let (ok, full) = (rect_of(&h, 4), rect_of(&h, 5));
    let img = h.render();
    let t = Tokens::oled();
    let (disk, attn) = (t.color.res_disk.rgb, t.color.accent_attention.rgb);
    // The bar runs from the name's left (40 in) to 10 before the right edge, 4 px high at 33 from the top.
    let (l, r, y) = (ok.l + 40, ok.r - 10, ok.t + 33);
    assert_eq!(rgb(&img, l + 10, y + 2), disk, "40 % fill");
    assert_eq!(rgb(&img, l + 10, y - 1), (0, 0, 0), "above the bar");
    assert_eq!(rgb(&img, l + 10, y + 4), (0, 0, 0), "below the bar");
    let at = l + (r - l) * 40 / 100;
    assert_eq!(grey(&img, at + 6, y + 2), 26, "track");
    assert_eq!(grey(&img, r + 1, y + 2), 0, "ends at the padding");
    let (l, r, y) = (full.l + 40, full.r - 10, full.t + 33);
    assert_eq!(rgb(&img, l + 10, y + 2), attn, "95 % fill");
    assert_eq!(rgb(&img, r - 10, y + 2), attn, "to near the end");
    // The free-space text of the full drive is attention, the other's is grey.
    let text = |r: RectP| img.crop(RectP::wh(r.r - 90, r.t + 8, 80, 20));
    assert!(text(full).px.iter().any(|p| ((p >> 16) & 0xFF) > 200 && (p & 0xFF) < 100), "attention text");
    assert!(text(ok).px.iter().all(|p| (p >> 16) & 0xFF == p & 0xFF), "grey text");
    // The radius is 2: the corner pixel of the track is not full.
    assert!(grey(&img, ok.r - 10 - 1, ok.t + 33) < 26, "rounded end of the track");
}

#[test]
fn a_drive_not_ready_is_dimmed_and_says_so() {
    let mut h = harness(96, entries(), Tokens::oled());
    let (stick, ok) = (rect_of(&h, 6), rect_of(&h, 4));
    let img = h.render();
    let max = |r: RectP| img.crop(r).px.iter().map(|p| p & 0xFF).max().unwrap();
    // Art half opacity is not checked on a glyph; the name is Off (90) and the note Ink 3 (128).
    assert!(max(RectP::wh(stick.l + 40, stick.t + 8, 60, 20)) <= 90 + 2, "name off");
    assert!(max(RectP::wh(ok.l + 40, ok.t + 8, 60, 20)) > 120, "name of a ready drive");
    assert!(max(RectP::wh(stick.r - 70, stick.t + 8, 60, 20)) > 100, "the note shows");
}

#[test]
fn high_contrast_draws_highlight_on_an_outline() {
    let t = hc();
    let (hi, text) = (t.color.accent_ui.rgb, t.color.fg_primary.rgb);
    let mut h = harness(96, entries(), t);
    let (ok, full) = (rect_of(&h, 4), rect_of(&h, 5));
    let img = h.render();
    let (l, y) = (ok.l + 40, ok.t + 33);
    assert_eq!(hi, (26, 235, 255));
    assert_eq!(rgb(&img, l + 10, y + 2), hi, "fill is Highlight");
    assert_eq!(rgb(&img, l + 10, y), text, "outline is WindowText");
    assert_eq!(rgb(&img, l + 10, y + 3), text, "outline, bottom");
    let r = ok.r - 10;
    assert_eq!(rgb(&img, r - 20, y + 2), (0, 0, 0), "empty track is Window");
    assert_eq!(rgb(&img, full.l + 50, full.t + 35), hi, "attention is not a bar colour in high contrast");
}

#[test]
fn the_capacity_progress_is_4_px_and_animates_like_the_line() {
    struct One(Progress, CommandTable);
    impl Screen for One {
        fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
            self.0.layout(cx, RectP::wh(cx.px(10), cx.px(10), cx.px(100), cx.px(30)));
            avail
        }
        fn paint(&self, cx: &mut PaintCx) {
            self.0.paint(cx);
            let r = RectP::wh(cx.px(10), cx.px(30), cx.px(100), cx.px(CAPACITY_H));
            paint_capacity(cx, r, 0.5, oled_ui::theme::Ink::solid(1, 2, 3));
        }
        fn event(&mut self, _: &mut EventCx, _: &Event) -> Reply {
            Reply::None
        }
        fn commands(&self) -> &CommandTable {
            &self.1
        }
    }
    for dpi in [96u32, 144, 192] {
        let p = Progress::new(WidgetId(1)).with_look(ProgressLook::Capacity).with_value(Some(0.25), false);
        let s = oled_ui::geom::Scale { dpi };
        let img = Harness::new(One(p, CommandTable::new()), SIZE, dpi, Tokens::oled()).render();
        let (l, t) = (s.px(10), s.px(10));
        let col = |x: i32| -> Vec<u32> {
            (0..s.px(8)).map(|k| img.px[((t - s.px(2) + k) * img.w as i32 + x) as usize] & 0xFF).collect()
        };
        let lit = |x: i32| col(x).iter().filter(|v| **v != 0).count() as i32;
        assert_eq!(lit(l + s.px(10)), s.px(CAPACITY_H), "4 logical px at {dpi}");
        let t = Tokens::oled();
        assert_eq!(rgb(&img, l + s.px(10), t_mid(s)), t.color.res_disk.rgb);
        assert_eq!(grey(&img, l + s.px(60), t_mid(s)), 26, "track at {dpi}");
        // The explicit-fill bar below: half full.
        assert_eq!(rgb(&img, l + s.px(20), s.px(30) + s.px(2)), (1, 2, 3));
        assert_eq!(grey(&img, l + s.px(80), s.px(30) + s.px(2)), 26);
    }
}

fn t_mid(s: oled_ui::geom::Scale) -> i32 {
    s.px(10) + s.px(2)
}

#[test]
fn the_splitter_line_is_the_separator_at_rest() {
    struct Two(SplitView, CommandTable);
    impl Screen for Two {
        fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
            self.0.layout(cx, RectP::wh(0, 0, avail.w, avail.h));
            avail
        }
        fn paint(&self, cx: &mut PaintCx) {
            self.0.paint(cx);
        }
        fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Reply {
            self.0.event(cx, ev);
            Reply::None
        }
        fn commands(&self) -> &CommandTable {
            &self.1
        }
    }
    let t = Tokens::oled();
    let sep = t.color.separator.a;
    let mut spec = ThemeSpec::oled();
    spec.look.seed.accent = Some(oled_ui::theme::Rgb(0x6C, 0xB6, 0xFF));
    let tinted = Tokens::resolve(&spec, &SysOverlay::none());
    for t in [t, tinted] {
        let mut h = Harness::new(Two(SplitView::new(WidgetId(1), 80, 120, 100), CommandTable::new()), SIZE, 96, t);
        let img = h.render();
        assert_eq!(rgb(&img, 100, 50), (sep, sep, sep), "white at the separator alpha, never the accent");
        h.hover(PointL { x: 100, y: 50 });
        h.advance(300);
        let img = h.render();
        let (r, g, b) = rgb(&img, 100, 50);
        assert!(r == g && g == b && r > sep, "hover lifts the line but keeps it white: {r} {g} {b}");
    }
}

#[test]
fn the_old_api_keeps_its_rows() {
    // Struct literals as the apps build them, no new field; the default look is the old one.
    let mut l = SidebarList::new(WidgetId(1), SidebarStyle { row_h: 36, inset: 8 }).with_items(vec![
        SidebarItem {
            key: 1,
            label: Text::from("Display"),
            glyph: Some(Glyph::Monitor),
            icon: None,
            depth: 0,
            expandable: false,
            expanded: false,
            section: true,
            trailing: Some((Text::from("1"), FgRole::Tertiary)),
            disabled: false,
            busy: false,
        },
        item(2, "Sound"),
    ]);
    l.set_current(Some(2));
    let h = harness(96, l, Tokens::oled());
    assert_eq!((rect_of(&h, 1).h(), rect_of(&h, 2).h()), (36, 36), "a section is a full row in the old look");
    assert_eq!(h.screen().list.action_rect(2), None);
    assert_eq!(h.screen().list.tooltip(2), None);
}
