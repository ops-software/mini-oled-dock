//! VirtualTable::set_names_lead, the file-list details of the A look: the first header label lines up with the names,
//! a selected row's other cells go to Ink 1, and a link badge follows the name instead of sitting on the icon.

use std::borrow::Cow;

use oled_ui::command::CommandTable;
use oled_ui::gfx::image::IconBitmap;
use oled_ui::harness::{Harness, Image};
use oled_ui::model::*;
use oled_ui::node::WidgetId;
use oled_ui::widgets::VirtualTable;
use oled_ui::*;

struct M {
    icon: IconBitmap,
    badge: Option<Badge>,
}

impl ListModel for M {
    fn len(&self) -> usize {
        3
    }
    fn key(&self, row: usize) -> RowKey {
        RowKey(row as u64)
    }
    fn row_of(&self, key: RowKey) -> Option<usize> {
        ((key.0 as usize) < 3).then_some(key.0 as usize)
    }
    fn label(&self, _row: usize) -> Cow<'_, str> {
        Cow::Borrowed("Alpha")
    }
    fn generation(&self) -> u64 {
        1
    }
}

impl TableModel for M {
    fn cell(&self, _row: usize, col: ColId, out: &mut CellOut) {
        if col.0 == 0 {
            out.set_text(CellKind::Text, "Alpha");
            out.icon = Some(IconRef(0));
            out.badge = self.badge;
        } else {
            out.set_text(CellKind::Text, "Folder");
            out.fg = FgRole::Secondary;
        }
    }
    fn icon(&self, _icon: IconRef, _px: i32) -> Option<&IconBitmap> {
        Some(&self.icon)
    }
}

struct Sc {
    t: VirtualTable<M>,
    cmds: CommandTable,
}

impl Screen for Sc {
    fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
        self.t.layout(cx, RectP::wh(0, 0, cx.px(400), cx.px(200)));
        avail
    }
    fn paint(&self, cx: &mut PaintCx) {
        self.t.paint(cx);
    }
    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Reply {
        let _ = self.t.event(cx, ev);
        Reply::None
    }
    fn commands(&self) -> &CommandTable {
        &self.cmds
    }
}

fn column(id: u16, title: &'static str, width: i32, flex: bool) -> Column {
    Column {
        id: ColId(id),
        title: Cow::Borrowed(title),
        width,
        min: 48,
        flex,
        align: Align::Start,
        sort: None,
        first_sort: SortDir::Asc,
        visible: true,
        hideable: true,
        tip: None,
    }
}

/// A table of three rows at 96 dpi, the first column 200 wide, the second (Ink 2 text) after it.
fn make(lead: bool, badge: Option<Badge>) -> Harness<Sc> {
    let icon = IconBitmap { width: 16, height: 16, pixels: vec![0xFF20_6080; 256] };
    let cols = vec![column(0, "Name", 200, false), column(1, "Type", 200, false)];
    let mut t = VirtualTable::new(WidgetId(1), M { icon, badge }, cols, SelectionMode::Multi, TableStyle::FILES_LIST);
    t.set_names_lead(lead);
    Harness::new(Sc { t, cmds: CommandTable::new() }, SizeL { w: 400, h: 200 }, 96, Tokens::oled())
}

/// The brightest red channel inside `r`.
fn brightest(img: &Image, r: RectP) -> u32 {
    let mut m = 0;
    for y in r.t.max(0)..r.b.min(img.h as i32) {
        for x in r.l.max(0)..r.r.min(img.w as i32) {
            m = m.max((img.px[(y as u32 * img.w + x as u32) as usize] >> 16) & 0xFF);
        }
    }
    m
}

#[test]
fn the_first_label_starts_where_the_names_do() {
    for (lead, want) in [(false, 12), (true, 48)] {
        let img = make(lead, None).render();
        let header = img.text_rects.iter().filter(|r| r.b <= 32).map(|r| r.l).min().expect("header labels");
        assert_eq!(header, want, "lead {lead}");
        let names = img.text_rects.iter().filter(|r| r.t >= 32 && r.r <= 200).map(|r| r.l).min().expect("names");
        assert_eq!(names, 48, "the names start at 8 + 12 + 16 + 12");
    }
}

#[test]
fn a_selected_rows_other_cells_are_ink_1() {
    let mut glow = Vec::new();
    for lead in [false, true] {
        let mut h = make(lead, None);
        h.render();
        h.click(PointL { x: 300, y: 48 });
        h.hover(PointL { x: 300, y: 150 });
        h.advance(400);
        let img = h.render();
        let cell = RectP { l: 212, t: 32, r: 400, b: 64 };
        glow.push(brightest(&img, cell));
    }
    assert!(glow[1] > glow[0] + 30, "Ink 1 against Ink 2 on a selected row: {glow:?}");
}

#[test]
fn a_link_badge_follows_the_name() {
    let after_name = |lead: bool, badge: Option<Badge>| {
        let img = make(lead, badge).render();
        let name = *img.text_rects.iter().find(|r| r.t >= 64 && r.t < 96 && r.r <= 200).expect("row 1's name");
        let past = RectP { l: name.r + 1, t: 64, r: 200, b: 96 };
        // The icon is 16 at x 20 and y 72; the classic badge covers its lower-left 8 x 8.
        let corner = RectP { l: 20, t: 80, r: 28, b: 88 };
        (brightest(&img, past), brightest(&img, corner))
    };
    let (past_on, corner_on) = after_name(true, Some(Badge::Link));
    let (past_plain, corner_plain) = after_name(true, None);
    assert!(past_on > 60 && past_plain == 0, "a line glyph after the name: {past_on} against {past_plain}");
    assert_eq!(corner_on, corner_plain, "nothing over the icon");
    let (past_off, corner_off) = after_name(false, Some(Badge::Link));
    assert_eq!(past_off, 0, "without the option the badge stays on the icon");
    assert!(corner_off > corner_plain, "the classic badge over the icon: {corner_off} against {corner_plain}");
}
