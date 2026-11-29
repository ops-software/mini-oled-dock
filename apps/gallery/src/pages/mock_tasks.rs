//! The mock_tasks page: the Processes page of the task manager as it is meant to look, made only of kit widgets: the page
//! rail, the page head with its search, segmented view and run button, the resource strip (a verdict and four cells with
//! their sparklines), the command band, a table with art, heat and legends over invented processes, and the status line.
//! One message per simulated second refreshes the figures, like the app's sampling does.

use std::borrow::Cow;

use super::click_states::{art_rc, Board, Pic, Picture, Shape, Still, Words};
use super::table::select;
use super::{s, Page};
use oled_ui::art::Art;
use oled_ui::command::{CommandId, CommandTable};
use oled_ui::cx::{EventCx, LayoutCx, PaintCx};
use oled_ui::event::{Event, Reply};
use oled_ui::geom::{RectP, SizeL, SizeP};
use oled_ui::gfx::image::IconBitmap;
use oled_ui::host::AppMsg;
use oled_ui::model::{
    Align, CellKind, CellOut, ColId, Column, FgRole, HeatStep, IconRef, ListModel, RowKey, RowOut, SelectionMode,
    SortDir, TableModel, TableStyle, TreeInfo,
};
use oled_ui::node::{Text, WidgetId};
use oled_ui::screen::{Screen, Widget};
use oled_ui::strings::UiLang;
use oled_ui::text::Trim;
use oled_ui::theme::{Ink, TypeRole};
use oled_ui::tokens::{RES_CPU, RES_DISK, RES_MEM, RES_NET};
use oled_ui::widgets::command_bar::{BandSelection, BarEntry, BarStyle, CommandBar, CommandItem};
use oled_ui::widgets::line_chart::{ChartStyle, LineChart, LineScale, LineSeries};
use oled_ui::widgets::sidebar::{NavEntry, NavLook, RAIL_STYLE};
use oled_ui::widgets::{
    Button, ButtonKind, FieldKind, IconButton, Segmented, SidebarItem, SidebarList, StatusLine, TextField, TextLink,
    VirtualTable,
};
use oled_ui::Glyph;

/// The refresh message: one per simulated second.
pub struct Tick;

const SIZE: SizeL = SizeL { w: 1120, h: 720 };
/// The rail's width, the table's top (head 52, strip 76, band 52) and the status line's height, logical px.
const RAIL_W: i32 = 184;
const TABLE_TOP: i32 = 180;
const STATUS_H: i32 = 28;

/// One row of the process list.
#[derive(Clone)]
struct Proc {
    key: u64,
    name: (&'static str, &'static str),
    role: Option<(&'static str, &'static str)>,
    art: Art,
    depth: u16,
    expandable: bool,
    expanded: bool,
    section: bool,
    members: u32,
    cpu: f32,
    mem: f32,
    io: f32,
    state: State,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Normal,
    NotResponding,
    Efficiency,
}

fn section(key: u64, name: (&'static str, &'static str), count: u32, cpu: f32, mem: f32, io: f32) -> Proc {
    Proc {
        key,
        name,
        role: None,
        art: Art::Folder,
        depth: 0,
        expandable: true,
        expanded: true,
        section: true,
        members: count,
        cpu,
        mem,
        io,
        state: State::Normal,
    }
}

fn app(key: u64, name: &'static str, art: Art, members: u32, cpu: f32, mem: f32, io: f32) -> Proc {
    Proc {
        key,
        name: (name, name),
        role: None,
        art,
        depth: 0,
        expandable: members > 0,
        expanded: false,
        section: false,
        members,
        cpu,
        mem,
        io,
        state: State::Normal,
    }
}

fn member(key: u64, name: &'static str, role: (&'static str, &'static str), cpu: f32, mem: f32, io: f32) -> Proc {
    Proc { role: Some(role), depth: 1, ..app(key, name, Art::Program, 0, cpu, mem, io) }
}

/// The invented processes: three sections, groups with members, one not responding and one in efficiency mode.
fn processes() -> Vec<Proc> {
    let mut ember = app(1, "Ember", Art::Program, 3, 12.4, 1884.0, 0.4);
    ember.expanded = true;
    let mut quill = app(5, "Quill", Art::Program, 0, 0.0, 214.0, 0.0);
    quill.state = State::NotResponding;
    let mut updater = app(21, "Lantern Updater", Art::Program, 0, 0.1, 22.8, 0.0);
    updater.state = State::Efficiency;
    vec![
        section(100, ("Apps", "App"), 7, 35.1, 4930.0, 1.2),
        ember,
        member(2, "Ember", ("main window", "finestra principale"), 4.1, 612.0, 0.1),
        member(3, "Ember", ("GPU process", "processo GPU"), 5.2, 344.0, 0.0),
        member(4, "Ember", ("web pages", "pagine web"), 3.1, 884.0, 0.3),
        app(6, "Prism", Art::Program, 2, 18.2, 2150.0, 0.8),
        app(7, "Orbit", Art::Program, 3, 2.9, 486.0, 0.0),
        quill,
        app(8, "Harbor", Art::Program, 2, 1.1, 168.0, 0.0),
        app(9, "Ledger", Art::Program, 0, 0.2, 74.3, 0.0),
        app(10, "Notes", Art::Program, 0, 0.3, 38.2, 0.0),
        section(101, ("In background", "In background"), 38, 3.7, 1240.0, 5.1),
        app(20, "Scanner Service Executable", Art::ProcService, 0, 2.1, 268.0, 0.7),
        app(22, "Syncer", Art::Program, 3, 0.6, 212.0, 4.2),
        app(23, "Cobalt Agent", Art::Program, 2, 0.4, 96.4, 0.2),
        updater,
        section(102, ("Part of Windows", "Parte di Windows"), 24, 8.4, 1650.0, 0.6),
        app(30, "Window Manager", Art::ProcWindows, 0, 1.8, 120.0, 0.0),
        app(31, "Service Host", Art::ProcService, 12, 0.9, 310.0, 0.1),
        app(32, "Display Driver", Art::ProcHardware, 0, 2.2, 410.0, 0.0),
        app(33, "Search Indexer", Art::ProcWindows, 0, 0.1, 52.0, 0.2),
    ]
}

/// The heat step of a value against four thresholds: S0 below the first, S4 at the last.
fn heat(v: f32, t: [f32; 4]) -> u8 {
    t.iter().filter(|x| v >= **x).count() as u8
}

const CPU_STEPS: [f32; 4] = [1.0, 5.0, 15.0, 30.0];
const MEM_STEPS: [f32; 4] = [200.0, 512.0, 1024.0, 2048.0];
const IO_STEPS: [f32; 4] = [0.5, 1.0, 5.0, 20.0];

fn hue(c: (u32, u32, u32)) -> Ink {
    Ink::solid(c.0, c.1, c.2)
}

/// A figure with the given number of decimals, comma in Italian.
fn dec(v: f32, d: usize, italian: bool) -> String {
    let t = format!("{v:.d$}");
    if italian {
        t.replace('.', ",")
    } else {
        t
    }
}

/// The list's model: the processes, the art of each and the language of the figures.
struct Procs {
    rows: Vec<Proc>,
    arts: Vec<(Art, IconBitmap)>,
    italian: bool,
    generation: u64,
}

impl Procs {
    fn new(lang: UiLang) -> Procs {
        let arts = [Art::Folder, Art::Program, Art::ProcWindows, Art::ProcService, Art::ProcHardware]
            .into_iter()
            .map(|a| (a, (*art_rc(a)).clone()))
            .collect();
        Procs { rows: processes(), arts, italian: lang.italian, generation: 0 }
    }

    fn art_index(&self, a: Art) -> u32 {
        self.arts.iter().position(|(x, _)| *x == a).unwrap_or(1) as u32
    }
}

impl ListModel for Procs {
    fn len(&self) -> usize {
        self.rows.len()
    }

    fn key(&self, row: usize) -> RowKey {
        RowKey(self.rows[row].key)
    }

    fn row_of(&self, key: RowKey) -> Option<usize> {
        self.rows.iter().position(|r| r.key == key.0)
    }

    fn label(&self, row: usize) -> Cow<'_, str> {
        let r = &self.rows[row];
        Cow::Borrowed(if self.italian { r.name.1 } else { r.name.0 })
    }

    fn generation(&self) -> u64 {
        self.generation
    }
}

impl TableModel for Procs {
    fn cell(&self, row: usize, col: ColId, out: &mut CellOut) {
        let r = &self.rows[row];
        let it = self.italian;
        match col.0 {
            0 => {
                let name = if it { r.name.1 } else { r.name.0 };
                let mut text = name.to_string();
                if r.section {
                    text = format!("{name}  {}", r.members);
                    out.set_text(CellKind::Text, &text);
                    out.push_span(name.len() as u32 + 2, text.len() as u32, FgRole::Tertiary);
                } else if r.members > 0 {
                    text.push_str(&format!(" ({})", r.members));
                    out.set_text(CellKind::Text, &text);
                    out.push_span(name.len() as u32 + 1, text.len() as u32, FgRole::Tertiary);
                } else if let Some(role) = r.role {
                    text.push_str(&format!("  {}", if it { role.1 } else { role.0 }));
                    out.set_text(CellKind::Text, &text);
                    out.push_span(name.len() as u32 + 2, text.len() as u32, FgRole::Tertiary);
                } else {
                    out.set_text(CellKind::Text, &text);
                }
                out.trim = Trim::End;
                if !r.section {
                    out.icon = Some(IconRef(self.art_index(r.art)));
                }
            }
            1 => match r.state {
                State::NotResponding => {
                    out.set_text(CellKind::Text, if it { "Non risponde" } else { "Not responding" });
                    out.fg = FgRole::Attention;
                    out.lead_dot = Some(FgRole::Attention);
                }
                State::Efficiency => {
                    out.set_text(CellKind::Text, if it { "Efficienza" } else { "Efficiency" });
                    out.fg = FgRole::Tertiary;
                }
                State::Normal => {
                    out.set_text(CellKind::Text, "");
                }
            },
            2 => {
                out.set_text(CellKind::Percent, &format!("{} %", dec(r.cpu, 1, it)));
                out.align = Align::Decimal;
                out.fg = if r.section { FgRole::Tertiary } else { FgRole::Secondary };
                if !r.section {
                    out.heat = Some(HeatStep(heat(r.cpu, CPU_STEPS)));
                    out.heat_hue = Some(hue(RES_CPU));
                }
            }
            3 => {
                let text = if r.mem >= 1024.0 {
                    format!("{} GB", dec(r.mem / 1024.0, 2, it))
                } else {
                    format!("{} MB", dec(r.mem, if r.mem < 100.0 { 1 } else { 0 }, it))
                };
                out.set_text(CellKind::Bytes, &text);
                out.align = Align::Decimal;
                out.fg = if r.section { FgRole::Tertiary } else { FgRole::Secondary };
                if !r.section {
                    out.heat = Some(HeatStep(heat(r.mem, MEM_STEPS)));
                    out.heat_hue = Some(hue(RES_MEM));
                }
            }
            _ => {
                out.set_text(CellKind::Bytes, &format!("{} MB/s", dec(r.io, if r.io == 0.0 { 0 } else { 1 }, it)));
                out.align = Align::Decimal;
                out.fg = if r.section { FgRole::Tertiary } else { FgRole::Secondary };
                if !r.section {
                    out.heat = Some(HeatStep(heat(r.io, IO_STEPS)));
                    out.heat_hue = Some(hue(RES_DISK));
                }
            }
        }
    }

    fn row(&self, row: usize, out: &mut RowOut) {
        *out = RowOut { section: self.rows[row].section, ..RowOut::default() };
    }

    fn tree(&self, row: usize) -> Option<TreeInfo> {
        let r = &self.rows[row];
        (r.depth > 0 || r.expandable).then_some(TreeInfo {
            depth: r.depth,
            expandable: r.expandable,
            expanded: r.expanded,
        })
    }

    fn icon(&self, icon: IconRef, _px: i32) -> Option<&IconBitmap> {
        self.arts.get(icon.0 as usize).map(|(_, b)| b)
    }
}

fn columns(lang: UiLang) -> Vec<Column> {
    let col = |id: u16, title: Text, width: i32, flex: bool, align: Align| Column {
        id: ColId(id),
        title,
        width,
        min: if flex { 240 } else { 60 },
        flex,
        align,
        sort: None,
        first_sort: SortDir::Desc,
        visible: true,
        hideable: id != 0,
        tip: None,
    };
    let mut c = vec![
        col(0, s(lang, "Name", "Nome"), 240, true, Align::Start),
        col(1, s(lang, "Status", "Stato"), 144, false, Align::Start),
        col(2, s(lang, "CPU", "CPU"), 92, false, Align::Decimal),
        col(3, s(lang, "Memory", "Memoria"), 116, false, Align::Decimal),
        col(4, s(lang, "I/O", "I/O"), 100, false, Align::Decimal),
    ];
    c[2].sort = Some(SortDir::Desc);
    c
}

/// A strip cell: its sparkline and the numbers of its history.
struct Spark {
    chart: LineChart,
    hist: Vec<f32>,
    hue: Ink,
    rect: (i32, i32, i32, i32),
    seed: u32,
}

fn sample(seed: u32, i: u32) -> f32 {
    let x = (i.wrapping_add(seed.wrapping_mul(7919))).wrapping_mul(2_654_435_761).rotate_left(13).wrapping_mul(40_503);
    ((x >> 8) % 100) as f32
}

fn history(seed: u32, base: f32, amp: f32, upto: u32) -> Vec<f32> {
    (upto.saturating_sub(59)..=upto)
        .map(|i| (base + amp * ((i + 9 * seed) as f32 / 7.0).sin() + sample(seed, i) / 25.0).clamp(0.0, 100.0))
        .collect()
}

/// The page's screen.
struct MockTasks {
    board: Board,
    rail: SidebarList,
    band: CommandBar,
    table: VirtualTable<Procs>,
    sparks: Vec<Spark>,
    status: StatusLine,
    pause: Button,
    tick: u32,
    commands: CommandTable,
}

const RAIL_ID: WidgetId = WidgetId(1);
const BAND_ID: WidgetId = WidgetId(2);
const TABLE_ID: WidgetId = WidgetId(3);
const STATUS_ID: WidgetId = WidgetId(4);
const PAUSE_ID: WidgetId = WidgetId(5);
const SPARK_ID: u32 = 10;
const BOARD_ID: u32 = 100;
/// The pane's width.
const PANE_W: i32 = SIZE.w - RAIL_W;

fn entry(key: u64, label: Text, glyph: Glyph) -> SidebarItem {
    SidebarItem {
        key,
        label,
        glyph: Some(glyph),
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

impl MockTasks {
    fn new(lang: UiLang) -> MockTasks {
        let mut ids = BOARD_ID;
        let mut next = || {
            ids += 1;
            WidgetId(ids)
        };
        let mut b = Board::new();
        // The rail: collapse button, the pages and the settings entry at the foot.
        let mut collapse = IconButton::new(
            next(),
            Glyph::RailCollapse,
            s(lang, "Collapse to icons  Ctrl+B", "Riduci a icone  Ctrl+B"),
        );
        collapse.set_size(oled_ui::widgets::icon_button::IconSize::Large);
        b.add(collapse, (8, 8, 32, 32));
        let mut rail =
            SidebarList::new(RAIL_ID, RAIL_STYLE).with_look(NavLook::Rail { collapsed: false }).with_items(vec![
                entry(1, s(lang, "Processes", "Processi"), Glyph::PageProcesses),
                entry(2, s(lang, "Performance", "Prestazioni"), Glyph::PagePerformance),
                entry(3, s(lang, "Details", "Dettagli"), Glyph::PageDetails),
                entry(9, s(lang, "Settings", "Impostazioni"), Glyph::PageSettings),
            ]);
        rail.set_entry(
            2,
            NavEntry { tip: Some(s(lang, "Performance  Ctrl+2", "Prestazioni  Ctrl+2")), ..NavEntry::default() },
        );
        rail.set_entry(9, NavEntry { foot: true, ..NavEntry::default() });
        rail.set_current(Some(1));
        b.add(Still::new(Shape::VRule), (RAIL_W, 0, 1, SIZE.h));

        // The page head.
        let x0 = RAIL_W + 20;
        let right = RAIL_W + PANE_W - 16;
        b.add(Words::new(s(lang, "Processes", "Processi"), TypeRole::Title, FgRole::Hot), (x0, 12, 130, 28));
        b.add(
            Words::new(
                s(lang, "7 apps \u{b7} 142 processes", "7 app \u{b7} 142 processi"),
                TypeRole::Caption,
                FgRole::Tertiary,
            ),
            (x0 + 126, 18, 170, 16),
        );
        let mut search = TextField::new(next(), FieldKind::Search);
        search.set_click_style(true);
        search.set_label(s(lang, "Search", "Cerca"));
        search.set_placeholder(s(lang, "Search by name, publisher or PID", "Cerca per nome, editore o PID"));
        search.set_keycap(Some(Text::from("Ctrl+F")));
        search.set_width(260);
        b.add(search, (right - 168 - 10 - 196 - 10 - 260, 10, 260, 32));
        let mut view = Segmented::new(
            next(),
            s(lang, "View", "Vista"),
            vec![s(lang, "Groups", "Gruppi"), s(lang, "Tree", "Albero"), s(lang, "List", "Elenco")],
            Some(0),
        );
        view.set_click_style(true);
        b.add(view, (right - 168 - 10 - 196, 10, 196, 32));
        let run = Button::new(next(), s(lang, "Run new task", "Esegui nuova attività"), ButtonKind::Plate)
            .with_glyph(Glyph::CmdRun);
        b.add(run, (right - 168, 10, 168, 32));
        b.add(Still::new(Shape::HRule), (RAIL_W + 1, 52, PANE_W - 1, 1));

        // The resource strip: the verdict and four cells.
        let strip_y = 52;
        b.add(Still::new(Shape::Dot), (x0, strip_y + 14, 7, 7));
        b.add(
            Words::new(s(lang, "Quill is not responding", "Quill non risponde"), TypeRole::BodyStrong, FgRole::Hot),
            (x0 + 15, strip_y + 9, 220, 18),
        );
        b.add(
            Words::new(
                s(lang, "For 42 seconds. The rest is normal.", "Da 42 secondi. Il resto è nella norma."),
                TypeRole::Caption,
                FgRole::Secondary,
            ),
            (x0 + 15, strip_y + 29, 215, 16),
        );
        b.add(TextLink::new(next(), s(lang, "Show the row", "Mostra la riga")), (x0 + 15, strip_y + 47, 120, 18));
        let cell_x = x0 + 236;
        let cell_w = (right - cell_x) / 4;
        type CellSpec = (
            Glyph,
            (u32, u32, u32),
            (&'static str, &'static str),
            (&'static str, &'static str),
            (&'static str, &'static str),
            f32,
            f32,
        );
        let cells: [CellSpec; 4] = [
            (Glyph::ResCpu, RES_CPU, ("CPU", "CPU"), ("3.42 GHz", "3,42 GHz"), ("34", "34"), 34.0, 22.0),
            (Glyph::ResMemory, RES_MEM, ("Memory", "Memoria"), ("18.6 GB", "18,6 GB"), ("58", "58"), 58.0, 4.0),
            (Glyph::ResDisk, RES_DISK, ("Disk", "Disco"), ("48 MB/s", "48 MB/s"), ("12", "12"), 12.0, 10.0),
            (
                Glyph::ResWifi,
                RES_NET,
                ("Network", "Rete"),
                ("\u{2191} 1.1 Mbit/s", "\u{2191} 1,1 Mbit/s"),
                ("\u{2193} 12.4", "\u{2193} 12,4"),
                30.0,
                28.0,
            ),
        ];
        let mut sparks = Vec::new();
        for (i, (glyph, rgb, label, detail, figure, base, amp)) in cells.into_iter().enumerate() {
            let x = cell_x + cell_w * i as i32;
            let tint = hue(rgb);
            b.add(Still::new(Shape::VRule), (x, strip_y + 6, 1, 60));
            b.add(Pic::new(Picture::Glyph(glyph, Some(tint))), (x + 14, strip_y + 8, 12, 12));
            b.add(
                Words::new(s(lang, label.0, label.1), TypeRole::Caption, FgRole::Secondary),
                (x + 32, strip_y + 6, 60, 16),
            );
            b.add(
                Words::new(s(lang, detail.0, detail.1), TypeRole::Caption, FgRole::Tertiary).right(),
                (x + 70, strip_y + 6, cell_w - 70 - 12, 16),
            );
            let figure = s(lang, figure.0, figure.1);
            let fig_w = 11 * figure.chars().count() as i32 + 2;
            b.add(Words::new(figure, TypeRole::Figure, FgRole::Hot), (x + 14, strip_y + 30, fig_w, 24));
            let unit = if i == 3 { "Mbit/s" } else { "%" };
            b.add(
                Words::new(Text::from(unit), TypeRole::Caption, FgRole::Secondary),
                (x + 17 + fig_w, strip_y + 36, 50, 16),
            );
            let hist = history(i as u32, base, amp, 59);
            let mut chart = LineChart::new(
                WidgetId(SPARK_ID + i as u32),
                s(lang, label.0, label.1),
                ChartStyle::Spark,
                LineScale::Percent,
            );
            chart.set(&[LineSeries::new(&hist, tint).with_area()]);
            let w = (cell_w - 14 - 12 - 80).clamp(60, 120);
            sparks.push(Spark {
                chart,
                hist,
                hue: tint,
                rect: (x + cell_w - 12 - w, strip_y + 38, w, 28),
                seed: i as u32,
            });
        }
        b.add(Still::new(Shape::HRule), (RAIL_W + 1, strip_y + 76 - 1, PANE_W - 1, 1));

        // The command band.
        let item = |n, g, l: Text, k| CommandItem::new(CommandId(n), g, l, k);
        let entries = vec![
            BarEntry::Item(item(1, Glyph::CmdCloseWindow, s(lang, "Close Ember", "Chiudi Ember"), ButtonKind::Command)),
            BarEntry::Item(item(2, Glyph::CmdEndTask, s(lang, "End task", "Termina"), ButtonKind::Destructive)),
            BarEntry::Item(item(3, Glyph::CmdEfficiency, s(lang, "Efficiency", "Efficienza"), ButtonKind::Toggle)),
            BarEntry::Item(
                item(4, Glyph::CmdPriority, s(lang, "Priority: normal", "Priorità: normale"), ButtonKind::Menu).fold(3),
            ),
            BarEntry::Item(
                item(5, Glyph::LineFolder, s(lang, "Open location", "Apri percorso"), ButtonKind::Command).fold(2),
            ),
            BarEntry::Item(item(6, Glyph::LineInfo, s(lang, "Properties", "Proprietà"), ButtonKind::Command).fold(1)),
            BarEntry::More,
        ];
        let mut band = CommandBar::new(BAND_ID, BarStyle::Band, entries);
        band.set_name(s(lang, "Commands", "Comandi"));
        band.set_selection(Some(BandSelection {
            glyph: Glyph::Window,
            name: Text::from("Ember"),
            count: Some(s(lang, "3 processes", "3 processi")),
        }));

        // The table.
        let mut table =
            VirtualTable::new(TABLE_ID, Procs::new(lang), columns(lang), SelectionMode::Multi, TableStyle::TASKS_LIST)
                .with_selection(select(&[1]))
                .with_focused(RowKey(1));
        table.set_label(s(lang, "Processes", "Processi"));
        table.set_legends(vec![(ColId(2), hue(RES_CPU)), (ColId(3), hue(RES_MEM)), (ColId(4), hue(RES_DISK))]);

        // The status line.
        b.add(Still::new(Shape::HRule), (RAIL_W + 1, SIZE.h - STATUS_H, PANE_W - 1, 1));
        let mut status = StatusLine::new(STATUS_ID).with_click_look();
        status.set_items(vec![(
            s(lang, "142 processes \u{b7} 2,318 threads", "142 processi \u{b7} 2.318 thread"),
            FgRole::Secondary,
        )]);
        b.add(
            Words::new(s(lang, "Updating every 1 s", "Aggiornamento ogni 1 s"), TypeRole::Caption, FgRole::Secondary)
                .right(),
            (right - 90 - 150, SIZE.h - STATUS_H + 6, 140, 16),
        );
        let pause = Button::new(PAUSE_ID, s(lang, "Pause", "Pausa"), ButtonKind::Command).with_glyph(Glyph::CmdPause);
        MockTasks { board: b, rail, band, table, sparks, status, pause, tick: 0, commands: CommandTable::new() }
    }
}

impl Screen for MockTasks {
    fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
        self.board.layout(cx, avail);
        let px = |cx: &LayoutCx, r: (i32, i32, i32, i32)| RectP::wh(cx.px(r.0), cx.px(r.1), cx.px(r.2), cx.px(r.3));
        let r = px(cx, (0, 48, RAIL_W, SIZE.h - 48 - 8));
        self.rail.layout(cx, r);
        for sp in &mut self.sparks {
            let r = px(cx, sp.rect);
            sp.chart.layout(cx, r);
        }
        let r = px(cx, (RAIL_W + 20, 52 + 76, PANE_W - 36, 44));
        self.band.layout(cx, r);
        let r = px(cx, (RAIL_W + 1, TABLE_TOP, PANE_W - 1, SIZE.h - TABLE_TOP - STATUS_H));
        self.table.layout(cx, r);
        let r = px(cx, (RAIL_W + 1, SIZE.h - STATUS_H, PANE_W - 1, STATUS_H));
        self.status.layout(cx, r);
        let r = px(cx, (RAIL_W + PANE_W - 16 - 90, SIZE.h - STATUS_H + 2, 90, 24));
        self.pause.layout(cx, r);
        avail
    }

    fn paint(&self, cx: &mut PaintCx) {
        self.board.paint(cx);
        self.rail.paint(cx);
        for sp in &self.sparks {
            sp.chart.paint(cx);
        }
        self.band.paint(cx);
        self.table.paint(cx);
        self.status.paint(cx);
        self.pause.paint(cx);
    }

    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Reply {
        self.board.event(cx, ev);
        self.rail.event(cx, ev);
        for sp in &mut self.sparks {
            sp.chart.event(cx, ev);
        }
        self.band.event(cx, ev);
        self.table.event(cx, ev);
        self.status.event(cx, ev);
        self.pause.event(cx, ev);
        Reply::None
    }

    fn data(&mut self, cx: &mut EventCx, msg: AppMsg) -> Reply {
        if msg.downcast_ref::<Tick>().is_none() {
            return Reply::None;
        }
        self.tick += 1;
        let tick = self.tick;
        let m = self.table.model_mut();
        m.generation += 1;
        for r in m.rows.iter_mut().filter(|r| !r.section) {
            let step = ((r.key + u64::from(tick)) * 2654435761 % 7) as f32 - 3.0;
            r.cpu = (r.cpu + step * 0.25).clamp(0.0, 99.0);
        }
        self.table.model_changed(cx, true);
        for sp in &mut self.sparks {
            let next = (sample(sp.seed, 60 + tick) * 0.6).clamp(0.0, 100.0);
            sp.hist.remove(0);
            sp.hist.push(next);
            let hue = sp.hue;
            sp.chart.update(cx, &[LineSeries::new(&sp.hist, hue).with_area()]);
        }
        Reply::None
    }

    fn commands(&self) -> &CommandTable {
        &self.commands
    }
}

pub fn page(lang: UiLang) -> Option<Page> {
    Some(Page { name: "mock_tasks", size: SIZE, states: 1, screen: Box::new(MockTasks::new(lang)) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use oled_ui::harness::Harness;
    use oled_ui::strings::Lang;
    use oled_ui::theme::Tokens;

    #[test]
    fn mock_tasks_is_idle_between_ticks() {
        let p = page(UiLang::EN).unwrap();
        let mut h = Harness::new(p.screen, p.size, 96, Tokens::oled());
        let first = h.render();
        assert!(h.is_idle(), "nothing runs after the first frame");
        h.advance(900);
        assert!(h.is_idle(), "no timer and no animation between two ticks");
        let calm = h.render();
        assert_eq!(first.px, calm.px, "an idle second paints the same pixels");
        h.send(Box::new(Tick));
        let moved = h.render();
        assert_ne!(first.px, moved.px, "a tick refreshes the figures");
        h.advance(900);
        assert!(h.is_idle());
        assert!(h.a11y_dump().contains("of 21"), "{}", h.a11y_dump());
    }

    #[test]
    fn the_page_is_the_processes_screen_in_both_languages() {
        for (lang, l, title) in [(UiLang::EN, Lang::En, "Processes"), (UiLang::IT, Lang::It, "Processi")] {
            let p = page(lang).unwrap();
            let h = Harness::new(p.screen, p.size, 96, Tokens::oled()).lang(l);
            h.assert_named();
            let dump = h.a11y_dump();
            assert!(dump.contains(title), "{dump}");
        }
    }

    #[test]
    fn the_rows_carry_art_and_heat() {
        let p = page(UiLang::EN).unwrap();
        let mut h = Harness::new(p.screen, p.size, 96, Tokens::oled());
        let img = h.render();
        // A heat plate in the CPU hue sits in the Ember row: some pixel of the list is distinctly blue.
        let list = img.crop(RectP::wh(RAIL_W + 400, TABLE_TOP + 32, 520, 200));
        assert!(list.px.iter().any(|p| (p & 0xFF) > 0x30 && (p & 0xFF) > ((p >> 16) & 0xFF) + 10), "no hot cell");
        // The art tile of the first app row is not blank.
        let art = img.crop(RectP::wh(RAIL_W + 40, TABLE_TOP + 32 + 40, 24, 24));
        assert!(art.px.iter().any(|p| p & 0x00FF_FFFF != 0));
    }

    #[test]
    fn heat_follows_the_absolute_steps() {
        assert_eq!(heat(0.4, CPU_STEPS), 0);
        assert_eq!(heat(1.0, CPU_STEPS), 1);
        assert_eq!(heat(12.4, CPU_STEPS), 2);
        assert_eq!(heat(18.2, CPU_STEPS), 3);
        assert_eq!(heat(40.0, CPU_STEPS), 4);
        assert_eq!(heat(2048.0, MEM_STEPS), 4);
        assert_eq!(heat(0.4, IO_STEPS), 0);
    }
}
