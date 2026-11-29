//! The table page (K2a.5): a files-style table (plates, header) over a tasks-style one (bars, no header) on the shared
//! demo model, and the pieces the table100k and mock_tasks pages are made of.

use std::borrow::Cow;

use super::{s, FocusRow, Page};
use oled_ui::command::CommandId;
use oled_ui::command::CommandTable;
use oled_ui::cx::{EventCx, LayoutCx, PaintCx};
use oled_ui::event::{Event, Reply};
use oled_ui::geom::{RectP, SizeL, SizeP};
use oled_ui::gfx::image::IconBitmap;
use oled_ui::glyph::Glyph;
use oled_ui::host::AppMsg;
use oled_ui::model::{
    Align, Badge, CellKind, CellOut, ColId, Column, FgRole, HeatStep, IconRef, ListModel, RowAction, RowKey, RowMotion,
    RowOut, ScrollTo, Selection, SelectionMode, SortDir, TableModel, TableOut, TableStyle, TreeInfo,
};
use oled_ui::node::WidgetId;
use oled_ui::screen::{Screen, Widget};
use oled_ui::strings::UiLang;
use oled_ui::text::Trim;
use oled_ui::theme::Ink;
use oled_ui::tokens::{RES_CPU, RES_MEM};
use oled_ui::widgets::VirtualTable;

/// One row of the demo model: every look a row can have.
#[derive(Clone, Debug, Default)]
pub struct Row {
    pub key: u64,
    pub name: String,
    pub size: u64,
    pub cpu: f32,
    pub depth: u16,
    pub expandable: bool,
    pub expanded: bool,
    pub section: bool,
    pub ghost: bool,
    pub cut: bool,
    pub fresh: bool,
    pub error: bool,
    pub heat: u8,
    pub badge: Option<Badge>,
    pub note: Option<&'static str>,
    pub action: bool,
    pub icon: Option<u32>,
    /// Hidden item: icon and name at half alpha.
    pub hidden: bool,
    /// The heat step (0..=4) of the size column, in the hue mode.
    pub heat2: u8,
    /// A section's totals for the size and CPU columns.
    pub total: Option<(&'static str, &'static str)>,
}

/// The demo model: stored rows, or `synthetic` generated ones (no storage: a hundred thousand rows cost nothing).
pub struct Demo {
    pub rows: Vec<Row>,
    pub synthetic: usize,
    pub generation: u64,
    /// Stem / extension spans in the name (the files look).
    pub ext_spans: bool,
    pub action_label: &'static str,
    /// One row painted in motion (a slide and a fade), by row index.
    pub motion: Option<(usize, RowMotion)>,
    /// The hover hint of every row.
    pub hint: Option<&'static str>,
    /// The hues of the size and CPU columns: their heat is drawn in the hue mode (steps 0 to 4).
    pub hues: Option<(Ink, Ink)>,
    /// The glyph of the inline action.
    pub action_glyph: Option<Glyph>,
    icons: Vec<IconBitmap>,
}

/// The sample hues of the resource columns.
pub fn sample_hues() -> (Ink, Ink) {
    (Ink::solid(RES_MEM.0, RES_MEM.1, RES_MEM.2), Ink::solid(RES_CPU.0, RES_CPU.1, RES_CPU.2))
}

impl Demo {
    pub fn new(rows: Vec<Row>) -> Demo {
        Demo {
            rows,
            synthetic: 0,
            generation: 0,
            ext_spans: false,
            action_label: "Close",
            motion: None,
            hint: None,
            hues: None,
            action_glyph: None,
            icons: icons(),
        }
    }

    pub fn synthetic(n: usize) -> Demo {
        Demo { synthetic: n, ..Demo::new(Vec::new()) }
    }

    fn synth(i: usize) -> Row {
        Row {
            key: i as u64,
            name: format!("item {i}.txt"),
            size: (i as u64 % 977) * 4096 + i as u64 % 13,
            cpu: (i % 400) as f32 / 4.0,
            icon: Some(0),
            ..Row::default()
        }
    }

    fn row(&self, i: usize) -> Cow<'_, Row> {
        if self.synthetic > 0 {
            Cow::Owned(Demo::synth(i))
        } else {
            Cow::Borrowed(&self.rows[i])
        }
    }
}

/// Three 16 px icons: plain rounded squares in three greys, enough to show where an icon sits.
fn icons() -> Vec<IconBitmap> {
    [200u32, 150, 110]
        .into_iter()
        .map(|g| {
            let mut b = IconBitmap::new(16, 16);
            for y in 0..16u32 {
                for x in 0..16u32 {
                    let corner = !(2..=13).contains(&x) && !(2..=13).contains(&y);
                    if !corner && (2..14).contains(&x) && (1..15).contains(&y) {
                        b.pixels[(y * 16 + x) as usize] = 0xFF00_0000 | (g << 16) | (g << 8) | g;
                    }
                }
            }
            b
        })
        .collect()
}

/// "612 MB", "1.2 GB", "340 KB".
fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let (mut v, mut u) = (bytes as f64, 0);
    while v >= 1000.0 && u + 1 < UNITS.len() {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 || v >= 100.0 {
        format!("{} {}", v.round() as u64, UNITS[u])
    } else {
        format!("{:.1} {}", v, UNITS[u])
    }
}

impl ListModel for Demo {
    fn len(&self) -> usize {
        if self.synthetic > 0 {
            self.synthetic
        } else {
            self.rows.len()
        }
    }

    fn key(&self, row: usize) -> RowKey {
        RowKey(if self.synthetic > 0 { row as u64 } else { self.rows[row].key })
    }

    fn row_of(&self, key: RowKey) -> Option<usize> {
        if self.synthetic > 0 {
            return ((key.0 as usize) < self.synthetic).then_some(key.0 as usize);
        }
        self.rows.iter().position(|r| r.key == key.0)
    }

    fn label(&self, row: usize) -> Cow<'_, str> {
        match self.row(row) {
            Cow::Borrowed(r) => Cow::Borrowed(r.name.as_str()),
            Cow::Owned(r) => Cow::Owned(r.name),
        }
    }

    fn generation(&self) -> u64 {
        self.generation
    }
}

impl TableModel for Demo {
    fn hover_hint(&self, _row: usize) -> Option<oled_ui::node::Text> {
        self.hint.map(Cow::Borrowed)
    }

    fn motion(&self, row: usize) -> RowMotion {
        self.motion.filter(|(r, _)| *r == row).map_or(RowMotion::NONE, |(_, m)| m)
    }

    fn cell(&self, row: usize, col: ColId, out: &mut CellOut) {
        let r = self.row(row);
        if r.section && col.0 != 0 {
            match (r.total, col.0) {
                (Some((size, _)), 1) => out.set_text(CellKind::Bytes, size),
                (Some((_, cpu)), 2) => out.set_text(CellKind::Percent, cpu),
                _ => out.set_text(CellKind::Text, ""),
            };
            if r.total.is_some() {
                out.align = Align::Decimal;
            }
            return;
        }
        match col.0 {
            0 => {
                out.set_text(CellKind::Text, &r.name);
                out.icon = r.icon.map(IconRef);
                out.badge = r.badge;
                out.cut = r.cut;
                out.dim_icon = r.hidden;
                out.trim = Trim::Middle { tail: 10 };
                if self.ext_spans {
                    if let Some(dot) = r.name.rfind('.') {
                        out.push_span(dot as u32, r.name.len() as u32, FgRole::Secondary);
                    }
                }
                if let Some(n) = r.note {
                    out.note = Some((Cow::Borrowed(n), FgRole::Tertiary));
                }
                if r.action {
                    out.action = Some(RowAction {
                        label: Cow::Borrowed(self.action_label),
                        command: CommandId(100 + (r.key % 1000) as u32),
                    });
                    out.action_glyph = self.action_glyph;
                }
            }
            1 => {
                out.set_text(CellKind::Bytes, &size_text(r.size));
                out.align = Align::Decimal;
                if let Some((hue, _)) = self.hues {
                    out.heat = Some(HeatStep(r.heat2));
                    out.heat_hue = Some(hue);
                }
            }
            2 => {
                out.set_text(CellKind::Percent, &format!("{:.1}%", r.cpu));
                out.align = Align::Decimal;
                match self.hues {
                    Some((_, hue)) => {
                        out.heat = Some(HeatStep(r.heat));
                        out.heat_hue = Some(hue);
                    }
                    None => out.heat = (r.heat > 0).then_some(HeatStep(r.heat)),
                }
                out.fg = FgRole::Secondary;
            }
            _ => {
                out.set_text(CellKind::Text, if r.error { "Failed" } else { "Ready" });
                out.fg = if r.error { FgRole::Danger } else { FgRole::Secondary };
            }
        }
    }

    fn row(&self, row: usize, out: &mut RowOut) {
        let r = self.row(row);
        *out = RowOut { section: r.section, ghost: r.ghost, error: r.error, fresh: r.fresh, ..RowOut::default() };
    }

    fn tree(&self, row: usize) -> Option<TreeInfo> {
        let r = self.row(row);
        (r.depth > 0 || r.expandable).then_some(TreeInfo {
            depth: r.depth,
            expandable: r.expandable,
            expanded: r.expanded,
        })
    }

    fn icon(&self, icon: IconRef, _px: i32) -> Option<&IconBitmap> {
        self.icons.get(icon.0 as usize)
    }
}

/// The demo's columns: name (flex), size, CPU and status.
pub fn columns(lang: UiLang) -> Vec<Column> {
    let col = |id: u16, title, width, flex, align, hideable| Column {
        id: ColId(id),
        title,
        width,
        min: 48,
        flex,
        align,
        sort: None,
        first_sort: SortDir::Asc,
        visible: true,
        hideable,
        tip: None,
    };
    let mut c = vec![
        col(0, s(lang, "Name", "Nome"), 240, true, Align::Start, false),
        col(1, s(lang, "Size", "Dimensione"), 110, false, Align::Decimal, true),
        col(2, s(lang, "CPU", "CPU"), 90, false, Align::Decimal, true),
        col(3, s(lang, "Status", "Stato"), 110, false, Align::Start, true),
    ];
    c[1].sort = Some(SortDir::Asc);
    c
}

/// A rect in logical px: left, top, width, height.
pub type LogicalRect = (i32, i32, i32, i32);

/// A screen of tables at fixed rects (logical px) over the demo model; the shared body of the table pages.
pub struct Tables {
    pub tables: Vec<(RectP, VirtualTable<Demo>)>,
    pub outs: Vec<TableOut>,
    pub cmds: CommandTable,
}

impl Tables {
    /// `rects` are logical (l, t, w, h).
    pub fn new(tables: Vec<(LogicalRect, VirtualTable<Demo>)>) -> Tables {
        let tables =
            tables.into_iter().map(|((l, t, w, h), table)| (RectP { l, t, r: l + w, b: t + h }, table)).collect();
        Tables { tables, outs: Vec::new(), cmds: CommandTable::new() }
    }
}

impl Screen for Tables {
    fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
        for (r, t) in &mut self.tables {
            t.layout(cx, RectP { l: cx.px(r.l), t: cx.px(r.t), r: cx.px(r.r), b: cx.px(r.b) });
        }
        avail
    }

    fn paint(&self, cx: &mut PaintCx) {
        for (_, t) in &self.tables {
            t.paint(cx);
        }
    }

    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Reply {
        for (_, t) in &mut self.tables {
            if let Some(o) = t.event(cx, ev) {
                self.outs.push(o);
            }
            self.outs.extend(t.take_extra());
        }
        Reply::None
    }

    fn data(&mut self, cx: &mut EventCx, msg: AppMsg) -> Reply {
        if let Some(FocusRow(n)) = msg.downcast_ref::<FocusRow>() {
            for (_, t) in &mut self.tables {
                if *n < t.model().len() {
                    let k = t.model().key(*n);
                    t.set_focused(cx, k, ScrollTo::Center);
                }
            }
        }
        Reply::None
    }

    fn commands(&self) -> &CommandTable {
        &self.cmds
    }
}

fn named(n: u64, name: &str) -> Row {
    Row {
        key: n,
        name: name.to_string(),
        size: 1024 * 1024 * (n * 37 % 900 + 3),
        cpu: (n * 7 % 90) as f32 / 3.0,
        icon: Some((n % 3) as u32),
        ..Row::default()
    }
}

/// The files-style rows: runs of selection, every badge, cut, fresh, ghost, a folder with children.
pub fn files_rows() -> Vec<Row> {
    let mut rows: Vec<Row> = [
        "Annual report.docx",
        "Budget 2026.xlsx",
        "holiday-photos-from-the-long-summer-trip-to-the-coast-2025.zip",
        "notes.txt",
        "Projects",
        "main.rs",
        "lib.rs",
        "Cargo.toml",
        "readme.md",
        "backup.tar.gz",
    ]
    .iter()
    .enumerate()
    .map(|(i, n)| named(i as u64, n))
    .collect();
    rows[0].badge = Some(Badge::CloudOnline);
    rows[1].badge = Some(Badge::CloudLocal);
    rows[2].badge = Some(Badge::CloudPinned);
    rows[3].badge = Some(Badge::Link);
    rows[4].icon = Some(1);
    for r in &mut rows[5..8] {
        r.depth = 1;
    }
    rows[6].cut = true;
    rows[7].fresh = true;
    rows[8].ghost = true;
    rows[9].badge = Some(Badge::Lock);
    rows[9].note = Some("Locked");
    rows
}

/// The tasks-style rows: sections, tree rows, heat 1-4, notes, an error and the hover action.
pub fn tasks_rows() -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    rows.push(Row { key: 1000, name: "Apps".into(), section: true, ..Row::default() });
    for (i, n) in ["browser", "editor", "terminal", "mixer", "player", "chat"].iter().enumerate() {
        let mut r = named(i as u64, n);
        r.heat = (i % 5) as u8;
        r.action = true;
        rows.push(r);
    }
    rows[1].expandable = true;
    rows[1].expanded = true;
    for i in 0..2 {
        let mut c = named(20 + i, "renderer");
        c.depth = 1;
        c.heat = 2;
        rows.push(c);
    }
    rows[4].note = Some("Not responding");
    rows[4].error = true;
    rows.push(Row { key: 1001, name: "Background".into(), section: true, ..Row::default() });
    for (i, n) in ["indexer", "updater", "sync", "audio-host"].iter().enumerate() {
        let mut r = named(40 + i as u64, n);
        r.heat = if i == 0 { 4 } else { 0 };
        r.badge = (i == 1).then_some(Badge::Shield);
        rows.push(r);
    }
    rows
}

/// A selection of the keys.
pub fn select(keys: &[u64]) -> Selection {
    let mut s = Selection::None;
    for (i, k) in keys.iter().enumerate() {
        if i == 0 {
            s.click(RowKey(*k));
        } else {
            s.toggle(RowKey(*k));
        }
    }
    s
}

/// The files list in the A look: runs of selection, a cut and a hidden row, a row with no icon among the others (the
/// icon column stays), a folder with children, every badge.
pub fn list_files_rows() -> Vec<Row> {
    let mut rows = files_rows();
    rows[5].icon = None;
    rows[6].cut = false;
    rows[7].fresh = false;
    rows[3].hidden = true;
    rows[6].hidden = false;
    rows[6].cut = true;
    rows
}

/// The tasks list in the A look: three sections with counts and totals, tree rows, heat 0 to 4 in two hues.
pub fn list_tasks_rows() -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    let section = |key: u64, name: &str, count: &'static str, total: (&'static str, &'static str)| Row {
        key,
        name: name.into(),
        section: true,
        expandable: true,
        expanded: true,
        note: Some(count),
        total: Some(total),
        ..Row::default()
    };
    rows.push(section(1000, "Apps", "6", ("2.6 GB", "31%")));
    for (i, n) in ["browser", "editor", "terminal", "mixer", "player", "chat"].iter().enumerate() {
        let mut r = named(i as u64, n);
        r.heat = i as u8 % 5;
        r.heat2 = (4 - i as u8 % 5) % 5;
        r.action = true;
        rows.push(r);
    }
    rows[1].expandable = true;
    rows[1].expanded = true;
    for i in 0..2 {
        let mut c = named(20 + i, "renderer");
        c.depth = 1;
        c.heat = 2;
        c.heat2 = 3;
        rows.push(c);
    }
    rows[4].note = Some("Not responding");
    rows[4].error = true;
    rows.push(section(1001, "Background", "4", ("612 MB", "2%")));
    for (i, n) in ["indexer", "updater", "sync", "audio-host"].iter().enumerate() {
        let mut r = named(40 + i as u64, n);
        r.heat = if i == 0 { 4 } else { i as u8 % 2 };
        r.heat2 = i as u8;
        rows.push(r);
    }
    rows.push(section(1002, "Windows", "2", ("120 MB", "0%")));
    rows.push(named(60, "session-host"));
    rows
}

const SIZE: SizeL = SizeL { w: 720, h: 540 };

pub fn page(lang: UiLang) -> Option<Page> {
    let mut files = Demo::new(list_files_rows());
    files.ext_spans = true;
    files.hint = Some("Double-click to open");
    let mut top = VirtualTable::new(WidgetId(1), files, columns(lang), SelectionMode::Multi, TableStyle::FILES_LIST)
        .with_selection(select(&[1, 2, 3, 6, 7]))
        .with_focused(RowKey(2));
    top.set_label(s(lang, "Files", "File"));
    let mut cols = columns(lang);
    cols.truncate(3);
    cols[1].align = Align::End;
    cols[2].align = Align::End;
    let mut tasks = Demo::new(list_tasks_rows());
    tasks.hues = Some(sample_hues());
    tasks.action_glyph = Some(Glyph::LineClose);
    let mut bottom = VirtualTable::new(WidgetId(2), tasks, cols, SelectionMode::Multi, TableStyle::TASKS_LIST)
        .with_selection(select(&[2, 20]))
        .with_focused(RowKey(2));
    let (mem, cpu) = sample_hues();
    bottom.set_legends(vec![(ColId(1), mem), (ColId(2), cpu)]);
    bottom.set_label(s(lang, "Tasks", "Attivita"));
    let screen = Tables::new(vec![((16, 16, 688, 292), top), ((16, 324, 688, 200), bottom)]);
    Some(Page { name: "table", size: SIZE, states: 1, screen: Box::new(screen) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use oled_ui::geom::PointL;
    use oled_ui::harness::Harness;
    use oled_ui::theme::Tokens;

    fn scene(dpi: u32, f: impl FnOnce(&mut Harness<Box<dyn Screen>>)) -> oled_ui::harness::Image {
        let p = page(UiLang::EN).unwrap();
        let mut h = Harness::new(p.screen, p.size, dpi, Tokens::oled());
        f(&mut h);
        h.render()
    }

    fn lit(img: &oled_ui::harness::Image, x0: u32, x1: u32, y0: u32, y1: u32) -> usize {
        (y0..y1)
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .filter(|&(x, y)| img.px[(y * img.w + x) as usize] & 0xFF > 90)
            .count()
    }

    /// The states a still page cannot show, one scene each; written as PNG files when TABLE_SCENES_DIR names a folder.
    #[test]
    fn the_interactive_states_have_scenes() {
        let at = |x, y| PointL { x, y };
        // The hover hint of the files list: row 1 is y 80..112.
        let rest = scene(96, |h| {
            h.hover(at(300, 96));
            h.advance(100);
        });
        let hint = scene(96, |h| {
            h.hover(at(300, 96));
            h.advance(600);
        });
        assert!(lit(&hint, 230, 420, 84, 110) > lit(&rest, 230, 420, 84, 110) + 20, "the hint shows after the delay");
        // The inline action of the tasks list on a hovered row, and on the keyboard-current one.
        let hot = scene(96, |h| {
            h.hover(at(300, 444));
            h.advance(300);
        });
        let kbd = scene(96, |h| {
            h.key("Tab").key("Tab").key("Tab").key("Tab");
            h.key("Down");
            h.hover(at(700, 20));
            h.advance(300);
        });
        let act = scene(96, |h| {
            h.key("Tab").key("Tab").key("Tab").key("Tab");
            h.key("Down").key("Tab");
            h.hover(at(700, 20));
            h.advance(300);
        });
        let header = scene(96, |h| {
            h.hover(at(450, 340));
            h.advance(200);
        });
        let section = scene(96, |h| {
            h.hover(at(120, 380));
            h.advance(200);
        });
        let hi = scene(192, |h| {
            h.hover(at(300, 444));
            h.advance(300);
        });
        if let Ok(dir) = std::env::var("TABLE_SCENES_DIR") {
            for (name, img) in [
                ("hint", &hint),
                ("action-hover", &hot),
                ("action-keyboard", &kbd),
                ("action-focused", &act),
                ("header-hover", &header),
                ("section-hover", &section),
                ("action-hover-192", &hi),
            ] {
                img.write_png(&std::path::Path::new(&dir).join(format!("{name}.png"))).unwrap();
            }
        }
        assert_ne!(hot.px, kbd.px);
        assert_ne!(kbd.px, act.px);
        assert_ne!(header.px, section.px);
    }
}
