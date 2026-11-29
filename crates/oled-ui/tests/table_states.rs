//! The table in the A look: plates, bar, ring, sections, header, heat, hint and inline action, rendered through the
//! test harness (no window).

use std::borrow::Cow;

use oled_ui::command::{CommandId, CommandTable};
use oled_ui::harness::{Harness, Image};
use oled_ui::model::*;
use oled_ui::node::WidgetId;
use oled_ui::widgets::VirtualTable;
use oled_ui::*;

const ACCENT: u32 = 0x6C_B6_FF;

struct M {
    len: u64,
    sections: Vec<usize>,
    /// The heat step of row r is steps[r % steps.len()] when non-empty.
    steps: Vec<u8>,
    hue: Ink,
    hint: Option<&'static str>,
    action: bool,
    icons: bool,
    cut_row: Option<usize>,
}

impl M {
    fn new(len: u64) -> M {
        M {
            len,
            sections: Vec::new(),
            steps: Vec::new(),
            hue: Ink::white(255),
            hint: None,
            action: false,
            icons: false,
            cut_row: None,
        }
    }
}

impl ListModel for M {
    fn len(&self) -> usize {
        self.len as usize
    }
    fn key(&self, row: usize) -> RowKey {
        RowKey(row as u64)
    }
    fn row_of(&self, key: RowKey) -> Option<usize> {
        ((key.0 as usize) < self.len()).then_some(key.0 as usize)
    }
    fn label(&self, row: usize) -> Cow<'_, str> {
        Cow::Owned(format!("Alpha {row}"))
    }
    fn generation(&self) -> u64 {
        1
    }
}

impl TableModel for M {
    fn cell(&self, row: usize, col: ColId, out: &mut CellOut) {
        if col.0 == 0 {
            out.set_text(CellKind::Text, "Alpha");
            if self.icons && row.is_multiple_of(2) {
                out.icon = Some(IconRef(0));
            }
            if self.action {
                out.action = Some(RowAction { label: Cow::Borrowed("Close"), command: CommandId(7) });
                out.action_glyph = Some(Glyph::LineClose);
            }
            out.cut = self.cut_row == Some(row);
            if self.sections.contains(&row) {
                out.role = TypeRole::BodyStrong;
                out.note = Some((Cow::Borrowed("3"), FgRole::Tertiary));
            }
        } else if !self.steps.is_empty() && !self.sections.contains(&row) {
            out.set_text(CellKind::Percent, "5%");
            out.heat = Some(HeatStep(self.steps[row % self.steps.len()]));
            out.heat_hue = Some(self.hue);
        }
    }
    fn row(&self, row: usize, out: &mut RowOut) {
        out.section = self.sections.contains(&row);
    }
    fn tree(&self, row: usize) -> Option<TreeInfo> {
        self.sections.contains(&row).then_some(TreeInfo { depth: 0, expandable: true, expanded: true })
    }
    fn hover_hint(&self, _row: usize) -> Option<Text> {
        self.hint.map(Cow::Borrowed)
    }
    fn section_rows(&self) -> Option<Cow<'_, [usize]>> {
        (!self.sections.is_empty()).then(|| Cow::Borrowed(&self.sections[..]))
    }
}

struct Sc {
    t: VirtualTable<M>,
    outs: Vec<TableOut>,
    cmds: CommandTable,
}

impl Screen for Sc {
    fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
        self.t.layout(cx, RectP::wh(0, 0, cx.px(400), cx.px(300)));
        avail
    }
    fn paint(&self, cx: &mut PaintCx) {
        self.t.paint(cx);
    }
    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Reply {
        if let Some(o) = self.t.event(cx, ev) {
            self.outs.push(o);
        }
        self.outs.extend(self.t.take_extra());
        Reply::None
    }
    fn commands(&self) -> &CommandTable {
        &self.cmds
    }
}

fn cols(first_w: i32, first_sort: SortDir) -> Vec<Column> {
    let col = |id: u16, title: &'static str, width: i32, flex: bool, align: Align, first_sort: SortDir| Column {
        id: ColId(id),
        title: Cow::Borrowed(title),
        width,
        min: 48,
        flex,
        align,
        sort: None,
        first_sort,
        visible: true,
        hideable: true,
        tip: None,
    };
    vec![
        col(0, "Name", first_w, first_w == 0, Align::Start, first_sort),
        col(1, "CPU", 400 - first_w.max(300), false, Align::End, first_sort),
    ]
}

fn tokens() -> Tokens {
    let mut spec = ThemeSpec::oled();
    spec.look.seed.accent = Some(Rgb(0x6C, 0xB6, 0xFF));
    Tokens::resolve(&spec, &SysOverlay::none())
}

fn make(m: M, style: TableStyle, dpi: u32) -> Harness<Sc> {
    let t = VirtualTable::new(WidgetId(1), m, cols(0, SortDir::Asc), SelectionMode::Multi, style);
    Harness::new(Sc { t, outs: Vec::new(), cmds: CommandTable::new() }, SizeL { w: 400, h: 300 }, dpi, tokens())
}

fn at(x: i32, y: i32) -> PointL {
    PointL { x, y }
}

fn lum(img: &Image, s: i32, x: i32, y: i32) -> u32 {
    img.px[((y * s) as u32 * img.w + (x * s) as u32) as usize] & 0xFF
}

fn rgb(img: &Image, s: i32, x: i32, y: i32) -> u32 {
    img.px[((y * s) as u32 * img.w + (x * s) as u32) as usize] & 0xFF_FFFF
}

fn rest(h: &mut Harness<Sc>) {
    h.hover(at(200, 10));
    h.advance(400);
}

#[test]
fn the_1_8_styles_keep_their_values() {
    let f = TableStyle::FILES;
    assert_eq!((f.row_inset, f.hover_rim, f.header, f.icon_x, f.merge_runs), (4, false, true, 12, true));
    assert_eq!(
        (f.selection, f.row_look, f.header_look),
        (SelectionLook::Plate, TableLook::Classic, TableLook::Classic)
    );
    assert_eq!((f.icon_reserved, f.section_extra), (false, 0));
    let t = TableStyle::TASKS;
    assert_eq!((t.row_inset, t.hover_rim, t.header, t.icon_x, t.merge_runs), (8, true, false, 32, false));
    assert_eq!((t.selection, t.row_look, t.header_look), (SelectionLook::Bar, TableLook::Classic, TableLook::Classic));
    assert_eq!((t.icon_reserved, t.section_extra), (false, 0));
    let l = TableStyle::TASKS_LIST;
    assert_eq!((l.row_look, l.header_look, l.icon_reserved, l.section_extra), (TableLook::A, TableLook::A, true, 8));
    assert_eq!(TableStyle::FILES_LIST.section_extra, 0);
}

#[test]
fn plates_per_state_at_both_dpi() {
    for dpi in [96, 192] {
        let s = (dpi / 96) as i32;
        let mut h = make(M::new(20), TableStyle::FILES_LIST, dpi);
        // Row 0 is y 32..64, its plate x 8..392; the middle of it is blank.
        let (mx, my) = (250, 48);
        rest(&mut h);
        assert_eq!(lum(&h.render(), s, mx, my), 0, "rest, {dpi}");
        h.hover(at(200, 48));
        h.advance(200);
        let img = h.render();
        assert_eq!(lum(&img, s, mx, my), 26, "hover fill, {dpi}");
        assert!(lum(&img, s, mx, 32) > 40, "hover rim, {dpi}");
        // Selected (window active): fill 34 and the accent bar 3 x 16 at the plate's left edge, centred.
        h.click(at(200, 48));
        rest(&mut h);
        let img = h.render();
        assert_eq!(lum(&img, s, mx, my), 34, "selected, {dpi}");
        assert_eq!(rgb(&img, s, 10, 48), ACCENT, "bar, {dpi}");
        assert_eq!(rgb(&img, s, 10, 42), ACCENT, "bar top, {dpi}");
        assert_eq!(rgb(&img, s, 10, 53), ACCENT, "bar bottom, {dpi}");
        assert_ne!(rgb(&img, s, 10, 39), ACCENT, "above the bar, {dpi}");
        assert_ne!(rgb(&img, s, 10, 56), ACCENT, "below the bar, {dpi}");
        assert_ne!(rgb(&img, s, 12, 48), ACCENT, "the bar is 3 wide, {dpi}");
        assert_ne!(rgb(&img, s, 7, 48), ACCENT, "the bar starts at the plate, {dpi}");
        h.hover(at(200, 48));
        h.advance(200);
        assert_eq!(lum(&h.render(), s, mx, my), 44, "selected and hot, {dpi}");
        // The window goes inactive: fill 22 and the bar in white at half.
        rest(&mut h);
        h.set_active(false);
        let img = h.render();
        assert_eq!(lum(&img, s, mx, my), 22, "inactive, {dpi}");
        let bar = rgb(&img, s, 10, 48);
        assert!((bar >> 16) == ((bar >> 8) & 0xFF) && (bar & 0xFF) >= 128 && (bar & 0xFF) < 160, "white bar {bar:06X}");
    }
}

#[test]
fn the_focus_ring_is_inside_the_plate() {
    let mut h = make(M::new(20), TableStyle::FILES_LIST, 96);
    h.key("Tab").key("Tab");
    h.hover(at(200, 10));
    h.advance(300);
    let img = h.render();
    // Row 0 is the focused row (Tab goes to the header cell first, then the table, which focuses the row).
    let ring = (32..40).map(|y| rgb(&img, 1, 200, y)).filter(|c| *c == ACCENT).count();
    assert!(ring >= 2, "a ring in the accent just inside the plate's top edge: {ring}");
    assert_ne!(rgb(&img, 1, 200, 31), ACCENT, "nothing outside the plate");
}

#[test]
fn a_cut_row_is_half_alpha() {
    let mut m = M::new(6);
    m.cut_row = Some(2);
    let mut h = make(m, TableStyle::FILES_LIST, 96);
    rest(&mut h);
    let img = h.render();
    let peak = |row: i32| {
        (0..32)
            .flat_map(|dy| (44..120).map(move |x| (x, 32 + row * 32 + dy)))
            .map(|(x, y)| lum(&img, 1, x, y))
            .max()
            .unwrap()
    };
    assert!(peak(1) > 180, "a normal row's name: {}", peak(1));
    assert!(peak(2) <= 125 && peak(2) > 60, "the cut row's name at half: {}", peak(2));
}

#[test]
fn the_icon_column_is_reserved() {
    let mut m = M::new(6);
    m.icons = true;
    let mut h = make(m, TableStyle::FILES_LIST, 96);
    rest(&mut h);
    let img = h.render();
    let first =
        |row: i32| (44..200).find(|&x| (0..32).any(|dy| lum(&img, 1, x, 32 + row * 32 + dy) > 40)).expect("text");
    // Row 0 has an icon (no bitmap in the model, so nothing is drawn), row 1 has none: the name starts at the same x.
    assert_eq!(first(0), first(1));
    assert!(first(1) >= 44 && first(1) <= 52, "the name is 12 + 16 + 12 after the plate's edge: {}", first(1));
}

#[test]
fn sections_are_40_with_a_32_target() {
    for dpi in [96, 192] {
        let s = (dpi / 96) as i32;
        let mut m = M::new(30);
        m.sections = vec![1, 4];
        let mut h = make(m, TableStyle::TASKS_LIST, dpi);
        rest(&mut h);
        let t = &h.screen().t;
        let r = |row: usize| t.row_rect(row).unwrap();
        assert_eq!((r(0).t, r(0).h()), (32 * s, 32 * s));
        assert_eq!((r(1).t, r(1).h()), ((64 + 8) * s, 32 * s), "the target is the lower 32 of the 40");
        assert_eq!(r(2).t, (64 + 40) * s);
        assert_eq!(r(4).t, (64 + 40 + 64 + 8) * s);
        // A section is never selected: its click folds it.
        h.click(at(200, 88));
        assert!(h.screen().t.selection().is_empty());
        assert!(h.screen().outs.contains(&TableOut::ExpandRequested(RowKey(1), false)), "{:?}", h.screen().outs);
        // The last row ends at the viewport's bottom after a full scroll.
        h.wheel(at(200, 100), -100.0);
        h.advance(1500);
        let t = &h.screen().t;
        assert_eq!(t.row_rect(29).unwrap().b, t.viewport().b, "dpi {dpi}");
    }
}

#[test]
fn a_hovered_section_target_has_a_plate() {
    let mut m = M::new(10);
    m.sections = vec![1];
    let mut h = make(m, TableStyle::TASKS_LIST, 96);
    h.hover(at(200, 88));
    h.advance(200);
    let img = h.render();
    assert_eq!(lum(&img, 1, 250, 88), 26, "the target");
    assert_eq!(lum(&img, 1, 250, 68), 0, "the 8 above it");
}

fn header_hot(sort: SortDir) -> Image {
    let t = VirtualTable::new(WidgetId(1), M::new(5), cols(0, sort), SelectionMode::Multi, TableStyle::FILES_LIST);
    let mut h =
        Harness::new(Sc { t, outs: Vec::new(), cmds: CommandTable::new() }, SizeL { w: 400, h: 300 }, 96, tokens());
    h.hover(at(60, 16));
    h.advance(200);
    h.render()
}

#[test]
fn the_ghost_chevron_points_the_way_the_first_click_sorts() {
    let (up, down) = (header_hot(SortDir::Asc), header_hot(SortDir::Desc));
    let mut diff: Vec<(u32, u32)> = Vec::new();
    for y in 0..32u32 {
        for x in 0..300u32 {
            if up.px[(y * up.w + x) as usize] != down.px[(y * down.w + x) as usize] {
                diff.push((x, y));
            }
        }
    }
    assert!(!diff.is_empty(), "the chevrons differ");
    let (x0, x1) = (diff.iter().map(|p| p.0).min().unwrap(), diff.iter().map(|p| p.0).max().unwrap());
    let (y0, y1) = (diff.iter().map(|p| p.1).min().unwrap(), diff.iter().map(|p| p.1).max().unwrap());
    let (mut sum, mut err) = (0u32, 0u32);
    for y in y0..=y1 {
        for x in x0..=x1 {
            let a = up.px[(y * up.w + x) as usize] & 0xFF;
            let b = down.px[((y0 + y1 - y) * down.w + x) as usize] & 0xFF;
            sum += a;
            err += a.abs_diff(b);
        }
    }
    assert!(sum > 0 && err * 4 < sum, "one is the other turned over: {err} of {sum}");
    assert!(x1 - x0 <= 14 && y1 - y0 <= 14, "a 12 px glyph: {}x{}", x1 - x0 + 1, y1 - y0 + 1);
}

#[test]
fn header_cells_are_one_roving_tab_stop() {
    let mut h = make(M::new(10), TableStyle::FILES_LIST, 96);
    h.key("Tab");
    let first = h.focused().expect("the header takes the first Tab");
    assert!(first.slot() >= 0x4000_0000, "a header cell: {:#x}", first.slot());
    h.key("Right");
    assert_ne!(h.focused(), Some(first), "Right moves to the next cell");
    h.key("Enter");
    assert!(h.screen().outs.iter().any(|o| matches!(o, TableOut::SortRequested(ColId(1), _))), "{:?}", h.screen().outs);
    h.key("Tab");
    assert!(h.focused().is_some_and(|n| n.slot() < 0x4000_0000), "the next Tab leaves the header for the list");
}

#[test]
fn the_header_is_32_high_and_a_sorted_label_is_ink_1() {
    let mut cs = cols(0, SortDir::Asc);
    cs[0].sort = Some(SortDir::Asc);
    let t = VirtualTable::new(WidgetId(1), M::new(5), cs, SelectionMode::Multi, TableStyle::FILES_LIST);
    let mut h =
        Harness::new(Sc { t, outs: Vec::new(), cmds: CommandTable::new() }, SizeL { w: 400, h: 300 }, 96, tokens());
    h.hover(at(200, 200));
    h.advance(100);
    assert_eq!(h.screen().t.row_rect(0).unwrap().t, 32);
    let img = h.render();
    let peak = |x0: i32, x1: i32| {
        (x0..x1).flat_map(|x| (4..28).map(move |y| (x, y))).map(|(x, y)| lum(&img, 1, x, y)).max().unwrap()
    };
    assert!(peak(12, 50) >= 200, "the sorted name in Ink 1: {}", peak(12, 50));
    assert!(peak(350, 390) <= 175 && peak(350, 390) > 120, "an unsorted label in Ink 2: {}", peak(350, 390));
}

fn heat_scene(tokens: Tokens, hue: Ink) -> Image {
    let mut m = M::new(5);
    m.steps = vec![0, 1, 2, 3, 4];
    m.hue = hue;
    let t = VirtualTable::new(WidgetId(1), m, cols(0, SortDir::Asc), SelectionMode::Multi, TableStyle::TASKS_LIST);
    let mut h =
        Harness::new(Sc { t, outs: Vec::new(), cmds: CommandTable::new() }, SizeL { w: 400, h: 300 }, 96, tokens);
    h.hover(at(200, 290));
    h.advance(300);
    h.render()
}

#[test]
fn heat_plates_and_figure_inks() {
    let img = heat_scene(tokens(), Ink::white(255));
    // Rows 0..4 are y 64.. (header 32 and no sections): the cell is x 300..400, the plate inset 2 and 1.
    let y = |row: i32| 32 + row * 32;
    let plate = |row: i32| lum(&img, 1, 320, y(row) + 16);
    assert_eq!((plate(0), plate(1)), (0, 0), "S0 and S1 have no plate");
    assert_eq!((plate(2), plate(3), plate(4)), (26, 43, 66));
    assert_eq!(lum(&img, 1, 301, y(2) + 16), 0, "2 px inside the cell on the left");
    assert_eq!(lum(&img, 1, 399, y(2) + 16), 0, "and on the right");
    assert_eq!(lum(&img, 1, 320, y(2)), 0, "1 px at the top");
    let peak = |row: i32| {
        (340..390)
            .flat_map(|x| (y(row)..y(row) + 32).map(move |yy| (x, yy)))
            .map(|(x, yy)| lum(&img, 1, x, yy))
            .max()
            .unwrap()
    };
    assert!(peak(0) <= 130 && peak(0) > 60, "S0 in Ink 3: {}", peak(0));
    assert!(peak(1) <= 175 && peak(1) > 120, "S1 in Ink 2: {}", peak(1));
    assert!(peak(2) > 190 && peak(3) > 190, "S2 and S3 in Ink 1: {} {}", peak(2), peak(3));
    assert!(peak(4) >= 250, "S4 in white: {}", peak(4));
    // A coloured hue: the plate is that colour.
    let img = heat_scene(tokens(), Ink::solid(0x10, 0xC0, 0x40));
    let c = rgb(&img, 1, 320, y(4) + 16);
    assert!(((c >> 8) & 0xFF) > (c >> 16) && ((c >> 8) & 0xFF) > (c & 0xFF), "the green plate {c:06X}");
}

#[test]
fn heat_under_high_contrast_is_a_bar() {
    let hc = HcColors {
        window: (0, 0, 0),
        window_text: (255, 255, 255),
        highlight: (26, 235, 255),
        highlight_text: (0, 0, 0),
        gray_text: (63, 242, 63),
    };
    let sys = SysOverlay { high_contrast: Some(hc), reduced_motion: false, text_scale: 1.0 };
    let tk = Tokens::resolve(&ThemeSpec::oled(), &sys);
    let img = heat_scene(tk, Ink::white(255));
    let y = 32 + 3 * 32 + 16;
    assert_eq!(rgb(&img, 1, 300, y), 0x1A_EB_FF, "the 2 px Highlight bar at the cell's edge");
    assert_eq!(rgb(&img, 1, 320, y), 0, "no plate");
    assert_eq!(rgb(&img, 1, 300, 32 + 16), 0, "S0 has no bar");
}

#[test]
fn heat_figure_is_readable_on_a_white_high_contrast_window() {
    let hc = HcColors {
        window: (255, 255, 255),
        window_text: (0, 0, 0),
        highlight: (55, 0, 110),
        highlight_text: (255, 255, 255),
        gray_text: (0, 96, 0),
    };
    let sys = SysOverlay { high_contrast: Some(hc), reduced_motion: false, text_scale: 1.0 };
    let tk = Tokens::resolve(&ThemeSpec::oled(), &sys);
    let img = heat_scene(tk, Ink::white(255));
    for row in 2..5 {
        let y0 = 32 + row * 32;
        let darkest =
            (340..390).flat_map(|x| (y0..y0 + 32).map(move |y| (x, y))).map(|(x, y)| lum(&img, 1, x, y)).min().unwrap();
        assert!(darkest < 100, "S{row} figure must not be white on white: {darkest}");
    }
}

#[test]
fn the_hover_hint_waits_and_must_fit() {
    let lit = |img: &Image, x0: i32, x1: i32, row: i32| {
        (x0..x1)
            .flat_map(|x| (0..32).map(move |dy| (x, 32 + row * 32 + dy)))
            .filter(|&(x, y)| lum(img, 1, x, y) > 90)
            .count()
    };
    let mut m = M::new(5);
    m.hint = Some("Double-click to open");
    let mut h = make(m, TableStyle::FILES_LIST, 96);
    h.hover(at(150, 80));
    h.advance(100);
    let img = h.render();
    assert_eq!(lit(&img, 100, 290, 1), 0, "no hint before the delay");
    h.advance(400);
    let img = h.render();
    assert!(lit(&img, 100, 290, 1) > 20, "the hint after 400 ms");
    assert_eq!(lit(&img, 100, 290, 2), 0, "only on the hovered row");
    // The same in a column too narrow for it.
    let mut m = M::new(5);
    m.hint = Some("Double-click to open");
    let t = VirtualTable::new(WidgetId(1), m, cols(120, SortDir::Asc), SelectionMode::Multi, TableStyle::FILES_LIST);
    let mut h =
        Harness::new(Sc { t, outs: Vec::new(), cmds: CommandTable::new() }, SizeL { w: 400, h: 300 }, 96, tokens());
    h.hover(at(60, 80));
    h.advance(600);
    let img = h.render();
    assert_eq!(lit(&img, 100, 120, 1), 0, "no hint where it does not fit");
}

#[test]
fn the_inline_action_follows_the_hover_and_the_keyboard_row() {
    let mut m = M::new(6);
    m.action = true;
    let mut h = make(m, TableStyle::TASKS_LIST, 96);
    // The first column ends at 300 (x 288 less the 12 pad); the action is about 70 wide, so x 222 is its left padding.
    h.hover(at(150, 80));
    h.advance(200);
    let img = h.render();
    let on = lum(&img, 1, 222, 80);
    assert!((55..=70).contains(&on), "hover plate 26 under the inline fill 38: {on}");
    assert_eq!(lum(&img, 1, 222, 112), 0, "not on the other rows");
    // Click the row: it is the keyboard-current row, the pointer leaves and the action stays.
    h.click(at(150, 80));
    h.hover(at(200, 10));
    h.advance(300);
    let img = h.render();
    assert!(lum(&img, 1, 222, 80) >= 55, "the current row shows its action: {}", lum(&img, 1, 222, 80));
    // Tab reaches it, Enter runs it.
    h.key("Tab");
    assert_eq!(h.focused().map(|n| n.slot()), Some(0x2000_0000 + 1), "the action's node");
    h.key("Enter");
    assert!(h.screen().outs.contains(&TableOut::RowAction(RowKey(1), CommandId(7))), "{:?}", h.screen().outs);
}
