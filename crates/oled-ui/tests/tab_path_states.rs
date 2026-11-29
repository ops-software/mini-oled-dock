//! The 1.9.0 tabs, path bar and status line in the click look, through the Harness: geometry per DPI, the inks of each
//! state, when the close cross shows, the art before the first segment, the edit mode as a focused field without an
//! outer ring, the status separators and high contrast. The default looks keep their geometry; the new API is pinned
//! here.

use std::rc::Rc;

use oled_ui::art::{compose, Art};
use oled_ui::command::CommandTable;
use oled_ui::cx::{EventCx, LayoutCx, PaintCx};
use oled_ui::event::{Event, Reply};
use oled_ui::geom::{PointL, RectP, SizeL, SizeP};
use oled_ui::harness::{Harness, Image};
use oled_ui::model::FgRole;
use oled_ui::node::{Text, WidgetId};
use oled_ui::screen::{Screen, Widget};
use oled_ui::theme::{HcColors, Rgb, SysOverlay, ThemeSpec, Tokens};
use oled_ui::widgets::{PathBar, PathSegment, StatusLine, TabSpec, TabStrip};
use oled_ui::Scale;

/// One widget on its own: it fills a rect (logical px).
struct Rig<W: Widget> {
    w: W,
    rect: (i32, i32, i32, i32),
    cmds: CommandTable,
}

impl<W: Widget> Screen for Rig<W> {
    fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
        let (x, y, w, h) = self.rect;
        self.w.layout(cx, RectP::wh(cx.px(x), cx.px(y), cx.px(w), cx.px(h)));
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

const WIDE: SizeL = SizeL { w: 1000, h: 80 };

fn rig<W: Widget>(w: W, dpi: u32, tokens: Tokens) -> Harness<Rig<W>> {
    let mut h = Harness::new(Rig { w, rect: (0, 8, WIDE.w, 48), cmds: CommandTable::new() }, WIDE, dpi, tokens);
    h.render();
    h
}

fn tabs(n: u64) -> Vec<TabSpec> {
    (1..=n)
        .map(|k| TabSpec {
            key: k,
            label: Text::from("Documents"),
            tip: None,
            icon: Some(Rc::new(compose(Art::Folder, 64, None))),
            busy: false,
            error: false,
        })
        .collect()
}

fn strip(n: u64, selected: u64) -> TabStrip {
    TabStrip::new(WidgetId(1)).with_click_look().with_tabs(tabs(n), selected)
}

fn segs(n: usize) -> Vec<PathSegment> {
    (0..n).map(|i| PathSegment { key: i as u64 + 1, label: Text::from(format!("Folder {i}")), tip: None }).collect()
}

fn bar(n: usize) -> PathBar {
    PathBar::new(WidgetId(2)).with_click_look().with_path(segs(n), "C:\\Folder 0".to_string())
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

/// The brightest grey in a region.
fn peak(img: &Image, r: RectP) -> u32 {
    img.crop(r).px.iter().map(|p| p & 0xFF).max().unwrap_or(0)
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

fn accented() -> Tokens {
    let mut spec = ThemeSpec::oled();
    spec.look.seed.accent = Some(Rgb(0x6C, 0xB6, 0xFF));
    Tokens::resolve(&spec, &SysOverlay::none())
}

#[test]
fn tab_geometry_follows_the_scale() {
    for dpi in [96u32, 120, 144, 192] {
        let s = Scale { dpi };
        let h = rig(strip(3, 1), dpi, Tokens::oled());
        let (t, plus) = (h.screen().w.tab_rect(1).unwrap(), h.screen().w.plus_rect());
        assert_eq!((t.w(), t.h()), (s.px(208), s.px(32)), "tab at {dpi}");
        assert_eq!((plus.w(), plus.h()), (s.px(32), s.px(32)), "plus at {dpi}");
        let close = h.screen().w.close_plate(1, s).unwrap();
        assert_eq!((close.w(), close.h()), (s.px(24), s.px(24)), "close at {dpi}");
        assert_eq!(t.r - close.r, s.px(6), "close inset at {dpi}");
        assert_eq!(close.t - t.t, (t.h() - close.h()) / 2, "close centred at {dpi}");
        // Many tabs shrink to the minimum of 96 and scroll.
        let h = rig(strip(30, 1), dpi, Tokens::oled());
        assert_eq!(h.screen().w.tab_rect(2).unwrap().w(), s.px(96), "minimum at {dpi}");
    }
}

#[test]
fn the_default_look_keeps_its_geometry() {
    let plain = TabStrip::new(WidgetId(1)).with_tabs(tabs(3), 1);
    let h = rig(plain, 96, Tokens::oled());
    assert_eq!(h.screen().w.tab_rect(1).unwrap().w(), 220, "TAB_W_MAX");
    let plain = PathBar::new(WidgetId(2)).with_path(segs(3), String::new());
    let h = rig(plain, 96, Tokens::oled());
    assert_eq!(h.screen().w.refresh_rect().w(), 24, "the old Refresh box");
    assert_eq!(h.screen().w.line_rect().h(), 28, "the old line height");
    let mut status = StatusLine::new(WidgetId(3));
    status.set_items(vec![(Text::from("a"), FgRole::Secondary), (Text::from("b"), FgRole::Secondary)]);
    let h = rig(status, 96, Tokens::oled());
    assert!(h.a11y_dump().contains("a \u{b7} b"), "{}", h.a11y_dump());
}

#[test]
fn tab_plates_follow_the_state_inks() {
    let mut h = rig(strip(3, 2), 96, Tokens::oled());
    let (idle, active) = (h.screen().w.tab_rect(1).unwrap(), h.screen().w.tab_rect(2).unwrap());
    let img = h.render();
    // A spot between the padding and the art: clear of text.
    let spot = |r: RectP| (r.l + 4, (r.t + r.b) / 2);
    let (x, y) = spot(idle);
    assert_eq!(grey(&img, x, y), 0, "rest: no plate");
    let (ax, ay) = spot(active);
    assert_eq!(grey(&img, ax, ay), 22, "active plate");
    // The rim lies over the plate: 42 over 22.
    let rim = grey(&img, ax + 20, active.t);
    assert!((rim as i32 - 59).abs() <= 2, "active rim {rim}");
    h.hover(centre(idle));
    h.advance(300);
    let img = h.render();
    assert_eq!(grey(&img, x, y), 26, "hover plate");
    assert_eq!(grey(&img, x + 20, idle.t), 26, "no rim on hover");
}

#[test]
fn tab_name_inks_follow_the_state() {
    let mut h = rig(strip(2, 2), 96, Tokens::oled());
    let (idle, active) = (h.screen().w.tab_rect(1).unwrap(), h.screen().w.tab_rect(2).unwrap());
    let img = h.render();
    let name = |r: RectP| RectP { l: r.l + 12 + 16 + 10, r: r.l + 12 + 16 + 10 + 80, ..r }.inset(0, 6);
    let t = Tokens::oled();
    let (ink1, ink2) = (peak(&img, name(active)), peak(&img, name(idle)));
    assert!(ink1 >= 200 && ink1 > ink2 + 20, "the active name is Ink 1 ({ink1}), the idle one Ink 2 ({ink2})");
    assert!(ink2 <= t.color.fg_secondary.a + 10, "{ink2}");
    h.hover(centre(idle));
    h.advance(300);
    let hot = peak(&h.render(), name(idle));
    assert!(hot <= ink2 + 26 && hot < ink1, "hover leaves the name in Ink 2 (plate behind it): {hot} vs {ink2}");
}

#[test]
fn the_close_cross_shows_on_the_active_tab_and_on_hover() {
    let mut h = rig(strip(3, 2), 96, Tokens::oled());
    let s = Scale { dpi: 96 };
    let cross = |h: &Harness<Rig<TabStrip>>, k: u64| h.screen().w.close_plate(k, s).unwrap().inset(4, 4);
    let img = h.render();
    assert!(peak(&img, cross(&h, 2)) > 100, "the active tab always shows it");
    assert!(peak(&img, cross(&h, 1)) < 30, "an idle tab does not");
    h.hover(centre(h.screen().w.tab_rect(1).unwrap()));
    h.advance(300);
    assert!(peak(&h.render(), cross(&h, 1)) > 100, "a hovered tab does");
    // The pointer on the close plate itself: it gets its own plate of 26 and the cross stays.
    let plate = h.screen().w.close_plate(1, s).unwrap();
    h.hover(centre(plate));
    h.advance(300);
    let img = h.render();
    // The tab's own hover plate (26) with the close plate (26) over it.
    let both = grey(&img, plate.l + 3, plate.t + 3);
    assert!((both as i32 - 49).abs() <= 1, "close plate under the pointer: {both}");
    h.hover(PointL { x: 990, y: 40 });
    h.advance(300);
    assert!(peak(&h.render(), cross(&h, 1)) < 30, "and gone once the pointer left");
}

#[test]
fn busy_and_error_tabs_keep_their_marks() {
    let mut t = tabs(2);
    t[0].error = true;
    let mut h = rig(TabStrip::new(WidgetId(1)).with_click_look().with_tabs(t, 2), 96, Tokens::oled());
    let r = h.screen().w.tab_rect(1).unwrap();
    let art = RectP::wh(r.l + 12, r.t + 8, 16, 16);
    let img = h.render();
    let c = Tokens::oled().color.accent_danger.rgb;
    assert!(
        img.crop(art)
            .px
            .iter()
            .any(|p| ((p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF) == (c.0, c.1, c.2) || ((p >> 16) & 0xFF) > 150),
        "the error glyph takes the art's place"
    );
}

#[test]
fn the_plus_button_is_icon_only() {
    let mut h = rig(strip(2, 1), 96, Tokens::oled());
    let plus = h.screen().w.plus_rect();
    let img = h.render();
    assert_eq!(grey(&img, plus.l + 2, plus.t + 16), 0, "no plate at rest");
    assert!(peak(&img, plus.inset(8, 8)) > 100, "the plus glyph");
    h.hover(centre(plus));
    h.advance(300);
    let img = h.render();
    assert_eq!(grey(&img, plus.l + 3, plus.t + 16), 26, "hover plate");
    assert!(grey(&img, plus.l + 12, plus.t) > 40, "hover rim");
}

#[test]
fn path_geometry_follows_the_scale() {
    for dpi in [96u32, 120, 144, 192] {
        let s = Scale { dpi };
        let h = rig(bar(4), dpi, Tokens::oled());
        let b = &h.screen().w;
        assert_eq!(b.line_rect().h(), s.px(32), "field at {dpi}");
        let (seg, chev, refresh) = (b.segment_rect(1).unwrap(), b.chevron_rect(1).unwrap(), b.refresh_rect());
        assert_eq!(seg.h(), s.px(24), "segment at {dpi}");
        assert_eq!((chev.w(), chev.h()), (s.px(16), s.px(24)), "chevron at {dpi}");
        assert_eq!((refresh.w(), refresh.h()), (s.px(28), s.px(24)), "refresh at {dpi}");
        assert_eq!(seg.r, chev.l, "the chevron follows its segment at {dpi}");
        assert_eq!(b.line_rect().r - refresh.r, s.px(4), "refresh sits at the right end at {dpi}");
        assert_eq!(seg.t - b.line_rect().t, (b.line_rect().h() - seg.h()) / 2, "centred at {dpi}");
    }
}

#[test]
fn the_field_has_its_plate_and_rim() {
    let mut h = rig(bar(3), 96, Tokens::oled());
    let line = h.screen().w.line_rect();
    let img = h.render();
    let (x, y) = (line.l + 300, (line.t + line.b) / 2);
    assert_eq!(grey(&img, x, y), 15, "fill_control");
    let rim = grey(&img, x, line.t) as i32;
    assert!((rim - (38 + 15 * (255 - 38) / 255)).abs() <= 1, "rim_control over the plate: {rim}");
    h.hover(PointL { x, y });
    h.advance(300);
    let img = h.render();
    let rim = grey(&img, x, line.t) as i32;
    assert!((rim - (68 + 15 * (255 - 68) / 255)).abs() <= 1, "rim_field_hot: {rim}");
}

#[test]
fn segments_and_chevrons_take_their_plate_on_hover_the_current_one_does_not() {
    let mut h = rig(bar(3), 96, Tokens::oled());
    let b = &h.screen().w;
    let (first, current, chev) = (b.segment_rect(0).unwrap(), b.segment_rect(2).unwrap(), b.chevron_rect(0).unwrap());
    let y = |r: RectP| (r.t + r.b) / 2;
    let img = h.render();
    assert_eq!(grey(&img, first.l + 1, y(first)), 15, "rest: only the field");
    h.hover(centre(first));
    h.advance(300);
    let img = h.render();
    assert_eq!(grey(&img, first.l + 2, y(first)), 15 + 26 * (255 - 15) / 255, "hover plate over the field");
    assert_eq!(grey(&img, first.l + 6, first.t), 15 + 26 * (255 - 15) / 255, "no rim on the segment");
    h.hover(centre(chev));
    h.advance(300);
    let img = h.render();
    assert_eq!(grey(&img, chev.l + 1, y(chev)), 15 + 26 * (255 - 15) / 255, "chevron plate");
    assert_eq!(grey(&img, first.l + 2, y(first)), 15, "and not the segment's");
    h.hover(centre(current));
    h.advance(300);
    let img = h.render();
    assert_eq!(grey(&img, current.l + 1, y(current)), 15, "the current folder has no plate");
}

#[test]
fn the_current_segment_is_ink_1_the_others_ink_2() {
    let mut h = rig(bar(3), 96, Tokens::oled());
    let b = &h.screen().w;
    let (first, last) = (b.segment_rect(0).unwrap(), b.segment_rect(2).unwrap());
    let img = h.render();
    let (a, b) = (peak(&img, last.inset(6, 4)), peak(&img, first.inset(6, 4)));
    assert!(a >= 200 && a > b + 20, "Ink 1 ({a}) over Ink 2 ({b})");
}

#[test]
fn the_first_segment_takes_the_art_before_its_name() {
    let plain = rig(bar(3), 96, Tokens::oled());
    let mut with = bar(3);
    with.set_first_art(Some(Rc::new(compose(Art::DriveSystem, 64, None))));
    let mut with = rig(with, 96, Tokens::oled());
    let (a, b) = (plain.screen().w.segment_rect(0).unwrap(), with.screen().w.segment_rect(0).unwrap());
    assert_eq!(b.w() - a.w(), 16 + 6, "the art and its gap widen the segment");
    let img = with.render();
    let art = RectP::wh(b.l + 6, b.t + 4, 16, 16);
    assert!(
        img.crop(art).px.iter().any(|p| {
            let (r, g, bl) = ((p >> 16) & 0xFF, (p >> 8) & 0xFF, p & 0xFF);
            r != g || g != bl
        }),
        "colour art, not grey ink"
    );
    let mut plain = plain;
    let img = plain.render();
    assert!(img.crop(art).px.iter().all(|p| (p >> 16) & 0xFF == p & 0xFF), "no colour without art");
}

#[test]
fn edit_mode_is_a_focused_field_without_an_outer_ring() {
    let mut edit = bar(3);
    edit.preview_edit("C:\\Folder 0", None);
    let mut h = rig(edit, 96, accented());
    let line = h.screen().w.line_rect();
    let img = h.render();
    let t = accented();
    assert_eq!(rgb(&img, line.l + 100, line.t), t.color.accent_ui.rgb, "1 px accent rim");
    let (x, y) = (line.r - 40, (line.t + line.b) / 2);
    let fill = rgb(&img, x, y);
    let a = t.color.fill_field_focus.a;
    assert_eq!(fill.2, 0xFF * a / 255, "accent fill {fill:?}");
    for d in 1..=3 {
        assert_eq!(rgb(&img, line.l + 100, line.t - d), (0, 0, 0), "no ring {d} px above");
        assert_eq!(rgb(&img, line.l + 100, line.b - 1 + d), (0, 0, 0), "no ring {d} px below");
    }
    // The line is 32 px whichever mode.
    assert_eq!(line.h(), 32);
}

#[test]
fn edit_mode_starts_from_a_click_on_the_empty_part() {
    let mut h = rig(bar(2), 96, Tokens::oled());
    let line = h.screen().w.line_rect();
    h.click(PointL { x: line.r - 120, y: (line.t + line.b) / 2 });
    assert!(h.screen().w.is_editing());
    assert_eq!(h.screen().w.line_rect().h(), 32);
}

fn status(items: &[&'static str]) -> StatusLine {
    let mut l = StatusLine::new(WidgetId(3)).with_click_look();
    l.set_items(items.iter().map(|s| (Text::from(*s), FgRole::Secondary)).collect());
    l
}

#[test]
fn status_separators_are_rules() {
    let mut h = Harness::new(
        Rig { w: status(&["1,204 items", "3 selected", "412 MB"]), rect: (0, 0, 560, 28), cmds: CommandTable::new() },
        SizeL { w: 560, h: 28 },
        96,
        Tokens::oled(),
    );
    let img = h.render();
    let mid = 14;
    // A rule is a column of 38 over the full 14 px and nothing above or below.
    let rules: Vec<i32> = (0..560)
        .filter(|&x| (7..21).all(|y| grey(&img, x, y) == 38) && grey(&img, x, 5) == 0 && grey(&img, x, 22) == 0)
        .collect();
    assert_eq!(rules.len(), 2, "two separators for three items: {rules:?}");
    assert_eq!(grey(&img, rules[0], mid - 8), 0);
    // The first item starts 16 px in; the text between a rule and its neighbours leaves 12 px each side.
    let first_lit = (0..560).find(|&x| (0..28).any(|y| grey(&img, x, y) > 0)).unwrap();
    assert!((16..=18).contains(&first_lit), "padding 16: {first_lit}");
    for r in &rules {
        assert!((r - 11..*r).all(|x| (0..28).all(|y| grey(&img, x, y) == 0)), "12 px clear before {r}");
        assert!((r + 1..r + 12).all(|x| (0..28).all(|y| grey(&img, x, y) == 0)), "12 px clear after {r}");
    }
}

#[test]
fn status_separators_scale() {
    for dpi in [120u32, 144, 192] {
        let s = Scale { dpi };
        let mut h = Harness::new(
            Rig { w: status(&["one", "two"]), rect: (0, 0, 560, 28), cmds: CommandTable::new() },
            SizeL { w: 560, h: 28 },
            dpi,
            Tokens::oled(),
        );
        let img = h.render();
        let mid = s.px(14);
        let cols = (0..s.px(560)).filter(|&x| grey(&img, x, mid) == 38).count();
        assert_eq!(cols as i32, s.px(1).max(1), "one rule, {} px wide at {dpi}", s.px(1));
        let x = (0..s.px(560)).find(|&x| grey(&img, x, mid) == 38).unwrap();
        let tall = (0..s.px(28)).filter(|&y| grey(&img, x, y) == 38).count();
        assert_eq!(tall as i32, s.px(14), "14 px tall at {dpi}");
    }
}

#[test]
fn high_contrast_keeps_the_click_look_legible() {
    let mut h = rig(strip(3, 2), 96, hc());
    let (idle, active) = (h.screen().w.tab_rect(1).unwrap(), h.screen().w.tab_rect(2).unwrap());
    let img = h.render();
    let t = hc();
    assert_eq!(peak(&img, RectP::wh(active.l + 38, active.t + 6, 80, 20)), 255, "the active name is window text");
    let rim = rgb(&img, active.l + 20, active.t);
    assert_ne!(rim, (0, 0, 0), "the active tab keeps a rim");
    assert!(peak(&img, h.screen().w.close_plate(2, Scale { dpi: 96 }).unwrap().inset(4, 4)) > 100, "close cross");
    h.hover(centre(idle));
    h.advance(300);
    let img = h.render();
    assert!(grey(&img, idle.l + 4, (idle.t + idle.b) / 2) > 0, "the hover plate shows in high contrast");
    let mut edit = bar(3);
    edit.preview_edit("C:\\Folder 0", None);
    let mut h = rig(edit, 96, hc());
    let line = h.screen().w.line_rect();
    let img = h.render();
    assert_eq!(rgb(&img, line.l + 100, line.t), t.color.accent_ui.rgb, "the edit rim is the accent");
}
