//! The mock_files page: the files window as it is meant to look, made only of kit widgets: a tab strip with the art of each
//! folder, the address row (history buttons, the click-look path bar, a search field), the command bar, a sidebar with
//! places and drives, the list over 100,000 synthetic entries with the art of their family, a details pane drawn from the
//! kit's primitives and the status line with the capacity of the open drive. Its keyboard script is the acceptance of the
//! regions, the tabs and the path field.

use std::borrow::Cow;

use super::click_states::{art_rc, Board, Pic, Picture, Shape, Still, Words};
use super::table::select;
use super::{s, Page};
use oled_ui::art::{family_of_ext, Art};
use oled_ui::command::{Chord, Command as Cmd, CommandId, CommandTable};
use oled_ui::cx::{EventCx, LayoutCx, PaintCx};
use oled_ui::event::{Event, Reply};
use oled_ui::geom::{RectP, SizeL, SizeP};
use oled_ui::gfx::image::IconBitmap;
use oled_ui::model::{
    Align, CellKind, CellOut, ColId, Column, FgRole, IconRef, ListModel, RowKey, SelectionMode, SortDir, TableModel,
    TableOut, TableStyle,
};
use oled_ui::node::{NodeId, Text, WidgetId};
use oled_ui::screen::{Screen, Widget};
use oled_ui::strings::UiLang;
use oled_ui::text::Trim;
use oled_ui::theme::TypeRole;
use oled_ui::widgets::command_bar::{BarEntry, BarStyle, CommandBar, CommandItem};
use oled_ui::widgets::icon_button::IconSize;
use oled_ui::widgets::sidebar::{DriveLine, NavAction, NavEntry, NavLook, ENTRIES_STYLE};
use oled_ui::widgets::{
    Button, ButtonKind, ButtonShow, FieldKind, IconButton, PathBar, PathOut, PathSegment, SidebarItem, SidebarList,
    SplitView, StatusLine, TabSpec, TabStrip, TextField, VirtualTable,
};
use oled_ui::Glyph;

const SIZE: SizeL = SizeL { w: 1120, h: 760 };
/// The entries of the listing.
pub const ENTRIES: usize = 100_000;

/// Widget ids of the page.
const STRIP: WidgetId = WidgetId(1);
const BAR: WidgetId = WidgetId(2);
const PATH: WidgetId = WidgetId(4);
const SPLIT: WidgetId = WidgetId(5);
const SIDE: WidgetId = WidgetId(6);
const TABLE: WidgetId = WidgetId(7);
const STATUS: WidgetId = WidgetId(8);
/// The static widgets take ids from here on.
const STATIC_ID: u32 = 100;

/// The page's commands: the Tabs row's chords, the path chords and the regions.
const NEXT_TAB: CommandId = CommandId(1);
const PREV_TAB: CommandId = CommandId(2);
const EDIT_PATH: CommandId = CommandId(3);
const EDIT_PATH_F4: CommandId = CommandId(4);
const NEXT_REGION: CommandId = CommandId(5);
const PREV_REGION: CommandId = CommandId(6);
/// Ctrl+1..Ctrl+9: CommandId(DIGIT + 1)..CommandId(DIGIT + 9).
const DIGIT: u32 = 20;

/// The sidebar's current place: its key, and its node (slot 1 + its index in the items).
const SIDE_CURRENT: u64 = 4;
const SIDE_CURRENT_SLOT: u32 = 5;

/// The layout, logical px: the tab row, the address row, the command bar, the status line, the sidebar and the
/// details pane.
const TABS_H: i32 = 40;
const ADDRESS_H: i32 = 44;
const BAR_H: i32 = 44;
const STATUS_H: i32 = 28;
const DETAILS_W: i32 = 276;

/// The entry that is selected, and the names of the first entries: (English, Italian, kind).
const SELECTED: usize = 12;
const NAMES: [(&str, &str); 15] = [
    ("Drafts", "Bozze"),
    ("Contracts", "Contratti"),
    ("Site photos", "Fotografie cantiere"),
    ("Estimates", "Preventivi"),
    ("Invoices archive 2025.zip", "Archivio fatture 2025.zip"),
    ("Budget 2026.xlsx", "Budget 2026.xlsx"),
    ("Sensor data.csv", "Dati sensori.csv"),
    ("setup-tool-1.4.2.exe", "installa-strumento-1.4.2.exe"),
    ("Notes.txt", "Note.txt"),
    ("Floor plan.png", "Planimetria piano terra.png"),
    ("Client presentation.pptx", "Presentazione cliente.pptx"),
    ("Final report v2.pdf", "Relazione finale v2.pdf"),
    ("Final report v3.docx", "Relazione finale v3.docx"),
    ("Meeting 14 november.m4a", "Riunione 14 novembre.m4a"),
    ("Site walkthrough.mp4", "Sopralluogo cantiere.mp4"),
];
const EXT: [&str; 9] = ["txt", "pdf", "png", "docx", "zip", "xlsx", "mp4", "m4a", "pptx"];

/// A listing without storage: the first entries are the sample of the design, the rest are generated.
struct Listing {
    italian: bool,
    arts: Vec<(Art, IconBitmap)>,
}

fn name_of(i: usize, italian: bool) -> String {
    if i < NAMES.len() {
        return (if italian { NAMES[i].1 } else { NAMES[i].0 }).to_string();
    }
    let ext = EXT[i % EXT.len()];
    if i % 9 == 4 {
        format!("A long descriptive file name that cannot fit its column {i}.{ext}")
    } else {
        format!("{} {i}.{ext}", if italian { "Documento" } else { "Document" })
    }
}

fn is_folder(i: usize) -> bool {
    i < 4
}

/// The art of an entry: a folder, the family of its extension, the program placeholder or the generic page.
fn art_of(i: usize, name: &str) -> Art {
    if is_folder(i) {
        return Art::Folder;
    }
    let ext = name.rsplit('.').next().unwrap_or("");
    if ext.eq_ignore_ascii_case("exe") {
        Art::Program
    } else {
        family_of_ext(ext).map_or(Art::FileGeneric, Art::File)
    }
}

impl Listing {
    fn new(lang: UiLang) -> Listing {
        let mut list = vec![Art::Folder, Art::Program, Art::FileGeneric];
        list.extend(oled_ui::art::Family::ALL.iter().map(|f| Art::File(*f)));
        let arts = list.into_iter().map(|a| (a, (*art_rc(a)).clone())).collect();
        Listing { italian: lang.italian, arts }
    }

    fn art_index(&self, a: Art) -> u32 {
        self.arts.iter().position(|(x, _)| *x == a).unwrap_or(2) as u32
    }
}

impl ListModel for Listing {
    fn len(&self) -> usize {
        ENTRIES
    }

    fn key(&self, row: usize) -> RowKey {
        RowKey(row as u64)
    }

    fn row_of(&self, key: RowKey) -> Option<usize> {
        ((key.0 as usize) < ENTRIES).then_some(key.0 as usize)
    }

    fn label(&self, row: usize) -> Cow<'_, str> {
        Cow::Owned(name_of(row, self.italian))
    }

    fn generation(&self) -> u64 {
        0
    }
}

/// The type column: the family of the entry in words.
fn type_of(i: usize, name: &str, it: bool) -> String {
    if is_folder(i) {
        return (if it { "Cartella" } else { "Folder" }).to_string();
    }
    let ext = name.rsplit('.').next().unwrap_or("").to_ascii_uppercase();
    match (it, ext.as_str()) {
        (true, "ZIP") => "Cartella compressa".to_string(),
        (false, "ZIP") => "Compressed folder".to_string(),
        (true, "TXT") => "Documento di testo".to_string(),
        (false, "TXT") => "Text document".to_string(),
        (true, "EXE") => "Applicazione".to_string(),
        (false, "EXE") => "Application".to_string(),
        (true, e) => format!("File {e}"),
        (false, e) => format!("{e} file"),
    }
}

impl TableModel for Listing {
    fn cell(&self, row: usize, col: ColId, out: &mut CellOut) {
        let name = name_of(row, self.italian);
        match col.0 {
            0 => {
                out.set_text(CellKind::Text, &name);
                out.icon = Some(IconRef(self.art_index(art_of(row, &name))));
                out.trim = Trim::Middle { tail: 10 };
                if !is_folder(row) {
                    if let Some(dot) = name.rfind('.') {
                        out.push_span(dot as u32, name.len() as u32, FgRole::Tertiary);
                    }
                }
                out.badge = match row % 23 {
                    17 => Some(oled_ui::model::Badge::CloudOnline),
                    19 => Some(oled_ui::model::Badge::Link),
                    _ => None,
                };
                out.cut = row % 41 == 33;
            }
            1 => {
                out.set_text(
                    CellKind::Text,
                    &format!("{:02}/11/2026 {:02}:{:02}", 1 + row % 28, row % 24, (row * 7) % 60),
                );
                out.fg = FgRole::Secondary;
            }
            2 => {
                out.set_text(CellKind::Text, &type_of(row, &name, self.italian));
                out.fg = FgRole::Secondary;
            }
            _ => {
                if is_folder(row) {
                    out.set_text(CellKind::Text, "");
                } else {
                    let kb = 12 + (row * 7919) % 90_000;
                    let t = if kb >= 1000 { format!("{:.2} MB", kb as f32 / 1024.0) } else { format!("{kb} KB") };
                    out.set_text(CellKind::Bytes, &if self.italian { t.replace('.', ",") } else { t });
                    out.align = Align::Decimal;
                }
                out.fg = FgRole::Secondary;
            }
        }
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
        min: if flex { 200 } else { 60 },
        flex,
        align,
        sort: None,
        first_sort: SortDir::Asc,
        visible: true,
        hideable: id != 0,
        tip: None,
    };
    let mut c = vec![
        col(0, s(lang, "Name", "Nome"), 240, true, Align::Start),
        col(1, s(lang, "Modified", "Ultima modifica"), 150, false, Align::Start),
        col(2, s(lang, "Type", "Tipo"), 140, false, Align::Start),
        col(3, s(lang, "Size", "Dimensione"), 90, false, Align::Decimal),
    ];
    c[0].sort = Some(SortDir::Asc);
    c
}

fn tab(key: u64, label: Text, art: Art) -> TabSpec {
    TabSpec { key, label, tip: None, icon: Some(art_rc(art)), busy: false, error: false }
}

fn place(key: u64, label: Text, art: Art) -> SidebarItem {
    SidebarItem {
        key,
        label,
        glyph: None,
        icon: Some(art_rc(art)),
        depth: 0,
        expandable: false,
        expanded: false,
        section: false,
        trailing: None,
        disabled: false,
        busy: false,
    }
}

fn section(key: u64, label: Text) -> SidebarItem {
    SidebarItem { section: true, icon: None, ..place(key, label, Art::Folder) }
}

/// The page's screen.
pub struct MockFiles {
    strip: TabStrip,
    bar: CommandBar,
    path: PathBar,
    split: SplitView,
    side: SidebarList,
    table: VirtualTable<Listing>,
    status: StatusLine,
    still: Board,
    commands: CommandTable,
    /// What the screen did with the widgets' outputs, for the keyboard script.
    pub log: Vec<String>,
}

fn px(cx: &LayoutCx, r: (i32, i32, i32, i32)) -> RectP {
    RectP::wh(cx.px(r.0), cx.px(r.1), cx.px(r.2), cx.px(r.3))
}

impl MockFiles {
    pub fn new(lang: UiLang) -> MockFiles {
        let strip = TabStrip::new(STRIP).with_click_look().with_tabs(
            vec![
                tab(1, s(lang, "Projects 2026", "Progetti 2026"), Art::Folder),
                tab(2, s(lang, "Downloads", "Download"), Art::Downloads),
                tab(3, s(lang, "Pictures", "Immagini"), Art::Pictures),
            ],
            1,
        );
        let mut ids = STATIC_ID;
        let mut next = || {
            ids += 1;
            WidgetId(ids)
        };
        let mut still = Board::new();
        // The address row: history buttons, then (typed) the path bar, then the search field.
        let nav = [
            (Glyph::NavBack, "Back to Studio  Alt+Left", "Indietro a Studio  Alt+Sinistra"),
            (Glyph::NavForward, "Forward", "Avanti"),
            (Glyph::NavUp, "Up", "Su"),
            (Glyph::NavRefresh, "Refresh", "Aggiorna"),
        ];
        for (i, (g, en, it)) in nav.into_iter().enumerate() {
            let mut b = IconButton::new(next(), g, s(lang, en, it));
            b.set_size(IconSize::Large);
            b.set_enabled(i != 1);
            still.add(b, (8 + 36 * i as i32, TABS_H + 6, 32, 32));
        }
        let mut search = TextField::new(next(), FieldKind::Search);
        search.set_click_style(true);
        search.set_label(s(lang, "Search", "Cerca"));
        search.set_placeholder(s(lang, "Search in Projects 2026", "Cerca in Progetti 2026"));
        search.set_width(250);
        still.add(search, (SIZE.w - 8 - 250, TABS_H + 6, 250, 32));

        let seg = |key, en: &'static str, it: &'static str| PathSegment { key, label: s(lang, en, it), tip: None };
        let mut path = PathBar::new(PATH).with_click_look().with_path(
            vec![
                seg(1, "Documents", "Documenti"),
                seg(2, "Studio", "Studio"),
                seg(3, "Projects 2026", "Progetti 2026"),
            ],
            "C:\\Users\\Documents\\Studio\\Projects 2026".to_string(),
        );
        path.set_first_art(Some(art_rc(Art::Documents)));

        // The command bar.
        let item = |n: u32, g, l: Text, k| CommandItem::new(CommandId(200 + n), g, l, k);
        let entries = vec![
            BarEntry::Item(item(1, Glyph::LinePlus, s(lang, "New", "Nuovo"), ButtonKind::Plate).with_menu(Vec::new())),
            BarEntry::Separator,
            BarEntry::Item(item(2, Glyph::CmdCut, s(lang, "Cut", "Taglia"), ButtonKind::Command).fold(8)),
            BarEntry::Item(item(3, Glyph::CmdCopy, s(lang, "Copy", "Copia"), ButtonKind::Command).fold(7)),
            BarEntry::Item(
                item(4, Glyph::CmdPaste, s(lang, "Paste", "Incolla"), ButtonKind::Command).fold(6).enabled(false),
            ),
            BarEntry::Item(item(5, Glyph::CmdRename, s(lang, "Rename", "Rinomina"), ButtonKind::Command).fold(5)),
            BarEntry::Item(item(6, Glyph::CmdDelete, s(lang, "Delete", "Elimina"), ButtonKind::Destructive).fold(4)),
            BarEntry::Separator,
            BarEntry::Item(item(7, Glyph::CmdSort, s(lang, "Sort", "Ordina"), ButtonKind::Menu).fold(3)),
            BarEntry::Item(item(8, Glyph::CmdView, s(lang, "View", "Visualizza"), ButtonKind::Menu).fold(2)),
            BarEntry::Item(item(9, Glyph::CmdFilter, s(lang, "Filter", "Filtra"), ButtonKind::Menu).fold(1)),
            BarEntry::More,
            BarEntry::Spacer,
            BarEntry::Item(
                item(10, Glyph::CmdDetailsPane, s(lang, "Details", "Dettagli"), ButtonKind::Toggle).on(true),
            ),
        ];
        let mut bar = CommandBar::new(BAR, BarStyle::Bar, entries);
        bar.set_name(s(lang, "Commands", "Comandi"));
        bar.show(Some(CommandId(205)), ButtonShow::Focus);

        // The sidebar.
        let drive = |free: &'static str, used: f32| NavEntry {
            drive: Some(DriveLine { free: Text::from(free), used }),
            ..NavEntry::default()
        };
        let mut side = SidebarList::new(SIDE, ENTRIES_STYLE).with_look(NavLook::Entries).with_items(vec![
            place(1, s(lang, "Home", "Home"), Art::Home),
            section(100, s(lang, "Quick access", "Accesso rapido")),
            place(2, s(lang, "Desktop", "Desktop"), Art::Desktop),
            place(3, s(lang, "Downloads", "Download"), Art::Downloads),
            place(SIDE_CURRENT, s(lang, "Documents", "Documenti"), Art::Documents),
            place(5, s(lang, "Pictures", "Immagini"), Art::Pictures),
            place(6, s(lang, "Music", "Musica"), Art::Music),
            place(7, s(lang, "Videos", "Video"), Art::Videos),
            place(8, s(lang, "Projects 2026", "Progetti 2026"), Art::Folder),
            section(101, s(lang, "This PC", "Questo PC")),
            place(9, s(lang, "System (C:)", "Sistema (C:)"), Art::DriveSystem),
            place(10, s(lang, "Data (D:)", "Dati (D:)"), Art::DriveFixed),
            place(11, s(lang, "Stick (E:)", "Chiavetta (E:)"), Art::DriveRemovable),
            section(102, s(lang, "Network", "Rete")),
            place(12, s(lang, "Archive (Z:)", "Archivio (Z:)"), Art::DriveNetwork),
            SidebarItem {
                glyph: Some(Glyph::LineGlobe),
                icon: None,
                ..place(13, s(lang, "Network", "Rete"), Art::ThisPc)
            },
            place(14, s(lang, "Recycle Bin", "Cestino"), Art::RecycleBin),
        ]);
        side.set_entry(
            8,
            NavEntry {
                action: Some((NavAction::Pin, s(lang, "Remove from Quick access", "Togli da Accesso rapido"))),
                ..NavEntry::default()
            },
        );
        side.set_entry(9, drive("412 GB", 0.78));
        side.set_entry(10, drive("37 GB", 0.95));
        side.set_entry(11, drive("11.2 GB", 0.3));
        for key in [13, 14] {
            side.set_entry(
                key,
                NavEntry { action: Some((NavAction::External, Text::from(""))), ..NavEntry::default() },
            );
        }
        side.set_current(Some(SIDE_CURRENT));

        let split = SplitView::new(SPLIT, 160, 400, 224);

        // The list.
        let mut table =
            VirtualTable::new(TABLE, Listing::new(lang), columns(lang), SelectionMode::Multi, TableStyle::FILES_LIST)
                .with_selection(select(&[SELECTED as u64]))
                .with_focused(RowKey(SELECTED as u64));
        table.set_label(s(lang, "Files", "File"));

        // The details pane, from kit primitives, at the right of the body.
        let dx = SIZE.w - DETAILS_W;
        let body_t = TABS_H + ADDRESS_H + BAR_H;
        let pane_h = SIZE.h - STATUS_H - body_t;
        still.add(Still::new(Shape::VRule), (dx, body_t, 1, pane_h));
        still.add(Still::new(Shape::Card), (dx + 18, body_t + 16, DETAILS_W - 36, 150));
        still.add(
            Pic::new(Picture::Art(art_rc(Art::File(oled_ui::art::Family::Document)), 255)),
            (dx + 18 + (DETAILS_W - 36 - 64) / 2, body_t + 16 + 43, 64, 64),
        );
        let wide = DETAILS_W - 36;
        still.add(
            Words::new(s(lang, "Final report v3.docx", "Relazione finale v3.docx"), TypeRole::Subtitle, FgRole::Hot),
            (dx + 18, body_t + 16 + 150 + 14, wide, 20),
        );
        still.add(
            Words::new(s(lang, "DOCX document", "Documento DOCX"), TypeRole::Caption, FgRole::Secondary),
            (dx + 18, body_t + 16 + 150 + 38, wide, 16),
        );
        let facts = [
            (("Size", "Dimensione"), ("1.24 MB", "1,24 MB")),
            (("Modified", "Ultima modifica"), ("Today 10:05", "Oggi 10:05")),
            (("Created", "Creato"), ("20/11/2026 09:12", "20/11/2026 09:12")),
            (("Folder", "Cartella"), ("Projects 2026", "Progetti 2026")),
            (("Attributes", "Attributi"), ("None", "Nessuno")),
        ];
        let fy = body_t + 16 + 150 + 38 + 16 + 12;
        still.add(Still::new(Shape::HRule), (dx + 18, fy, wide, 1));
        for (i, (key, value)) in facts.into_iter().enumerate() {
            let y = fy + 10 + 24 * i as i32;
            still.add(Words::new(s(lang, key.0, key.1), TypeRole::Caption, FgRole::Tertiary), (dx + 18, y, 110, 24));
            still.add(
                Words::new(s(lang, value.0, value.1), TypeRole::Caption, FgRole::Primary).right(),
                (dx + 18 + 110, y, wide - 110, 24),
            );
        }
        let by = fy + 10 + 24 * 5 + 16;
        still.add(Button::new(next(), s(lang, "Open", "Apri"), ButtonKind::Primary), (dx + 18, by, 120, 32));
        still.add(
            Button::new(next(), s(lang, "Open with", "Apri con"), ButtonKind::Plate).with_chevron(),
            (dx + 18 + 128, by, 104, 32),
        );

        // The status line: the count and the selection at the left, the drive and its capacity at the right.
        let mut status = StatusLine::new(STATUS).with_click_look();
        status.set_items(vec![
            (s(lang, "100,000 items", "100.000 elementi"), FgRole::Secondary),
            (s(lang, "1 selected, 1.24 MB", "1 selezionato, 1,24 MB"), FgRole::Primary),
        ]);
        let sy = SIZE.h - STATUS_H;
        still.add(Still::new(Shape::HRule), (0, sy, SIZE.w, 1));
        still.add(
            Pic::new(Picture::Art(art_rc(Art::DriveSystem), 255)),
            (SIZE.w - 16 - 218 - 8 - 48 - 8 - 96 - 8 - 16, sy + 6, 16, 16),
        );
        still.add(
            Words::new(s(lang, "System (C:)", "Sistema (C:)"), TypeRole::Caption, FgRole::Secondary),
            (SIZE.w - 16 - 218 - 8 - 48 - 8 - 96, sy + 6, 96, 16),
        );
        still.add(Still::new(Shape::Capacity(0.78)), (SIZE.w - 16 - 218 - 8 - 48, sy + 12, 48, 4));
        still.add(
            Words::new(
                s(lang, "412 GB free of 1.81 TB", "412 GB liberi di 1,81 TB"),
                TypeRole::Caption,
                FgRole::Secondary,
            )
            .right(),
            (SIZE.w - 16 - 218, sy + 6, 218, 16),
        );

        let mut commands = CommandTable::new();
        let mut bind = |id: CommandId, label: &'static str, chord: &str, alt: Option<&str>| {
            let Some(main) = Chord::parse(chord) else { return };
            let mut c = Cmd::new(id, Text::from(label)).chord(main);
            if let Some(a) = alt.and_then(Chord::parse) {
                c = c.alt_chord(a);
            }
            let _ = commands.add(c);
        };
        bind(NEXT_TAB, "Next tab", "Ctrl+Tab", Some("Ctrl+PgDn"));
        bind(PREV_TAB, "Previous tab", "Ctrl+Shift+Tab", Some("Ctrl+PgUp"));
        bind(EDIT_PATH, "Edit path", "Ctrl+L", Some("Alt+D"));
        bind(EDIT_PATH_F4, "Edit path (F4)", "F4", None);
        bind(NEXT_REGION, "Next region", "F6", None);
        bind(PREV_REGION, "Previous region", "Shift+F6", None);
        for d in 1..=9u32 {
            bind(CommandId(DIGIT + d), "Tab by number", &format!("Ctrl+{d}"), None);
        }
        MockFiles { strip, bar, path, split, side, table, status, still, commands, log: Vec::new() }
    }

    /// F6 and Shift+F6: the focus goes from the sidebar to the table and back.
    fn switch_region(&mut self, cx: &mut EventCx) {
        let in_side = cx.focused().is_some_and(|n| n.owner() == SIDE);
        let to = if in_side { NodeId::new(TABLE, 3) } else { NodeId::new(SIDE, SIDE_CURRENT_SLOT) };
        cx.set_focus(to);
    }
}

impl Screen for MockFiles {
    fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
        self.strip.layout(cx, px(cx, (0, 0, SIZE.w, TABS_H)));
        self.still.layout(cx, avail);
        self.path.layout(cx, px(cx, (8 + 36 * 4 + 4, TABS_H + 6, SIZE.w - 8 - 250 - 8 - (8 + 36 * 4 + 4), 32)));
        self.bar.layout(cx, px(cx, (0, TABS_H + ADDRESS_H, SIZE.w, BAR_H)));
        let body_t = TABS_H + ADDRESS_H + BAR_H;
        let body = px(cx, (0, body_t, SIZE.w, SIZE.h - STATUS_H - body_t));
        self.split.layout(cx, body);
        let (first, second) = self.split.panes(body);
        self.side.layout(cx, first);
        self.table.layout(cx, RectP { r: second.r - cx.px(DETAILS_W), ..second });
        self.status.layout(cx, px(cx, (0, SIZE.h - STATUS_H, SIZE.w, STATUS_H)));
        avail
    }

    fn paint(&self, cx: &mut PaintCx) {
        self.strip.paint(cx);
        self.still.paint(cx);
        self.path.paint(cx);
        self.bar.paint(cx);
        self.side.paint(cx);
        self.table.paint(cx);
        self.split.paint(cx);
        self.status.paint(cx);
    }

    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Reply {
        if let Event::Command(id) = ev {
            match *id {
                NEXT_TAB => {
                    let k = self.strip.select_next(cx, false);
                    self.log.push(format!("tab {k:?}"));
                }
                PREV_TAB => {
                    let k = self.strip.select_next(cx, true);
                    self.log.push(format!("tab {k:?}"));
                }
                CommandId(n) if (DIGIT + 1..=DIGIT + 8).contains(&n) => {
                    let k = self.strip.select_index(cx, (n - DIGIT - 1) as usize);
                    self.log.push(format!("tab {k:?}"));
                }
                CommandId(n) if n == DIGIT + 9 => {
                    let k = self.strip.select_index(cx, usize::MAX);
                    self.log.push(format!("tab {k:?}"));
                }
                EDIT_PATH | EDIT_PATH_F4 => self.path.begin_edit(cx),
                NEXT_REGION | PREV_REGION => self.switch_region(cx),
                _ => {}
            }
            self.bar.event(cx, ev);
            return Reply::None;
        }
        if let Some(o) = self.strip.event(cx, ev) {
            self.log.push(format!("{o:?}"));
        }
        self.still.event(cx, ev);
        self.bar.event(cx, ev);
        match self.path.event(cx, ev) {
            Some(PathOut::CompletionRequested(text)) => {
                let items = (1..=3).map(|i| Text::from(format!("{text}{i}"))).collect();
                self.path.set_completions(cx, items);
            }
            Some(o) => self.log.push(format!("{o:?}")),
            None => {}
        }
        if let Some(o) = self.split.event(cx, ev) {
            self.log.push(format!("{o:?}"));
        }
        if let Some(o) = self.side.event(cx, ev) {
            self.log.push(format!("{o:?}"));
        }
        if let Some(o) = self.table.event(cx, ev) {
            if !matches!(o, TableOut::FocusChanged(_)) {
                self.log.push(format!("{o:?}"));
            }
        }
        self.status.event(cx, ev);
        Reply::None
    }

    fn commands(&self) -> &CommandTable {
        &self.commands
    }

    fn caption_hit(&self, p: oled_ui::geom::PointP) -> oled_ui::screen::CaptionHit {
        self.strip.caption_hit(p)
    }
}

pub fn page(lang: UiLang) -> Option<Page> {
    Some(Page { name: "mock_files", size: SIZE, states: 1, screen: Box::new(MockFiles::new(lang)) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use oled_ui::harness::Harness;
    use oled_ui::theme::Tokens;

    fn harness() -> Harness<MockFiles> {
        Harness::new(MockFiles::new(UiLang::EN), SIZE, 96, Tokens::oled())
    }

    fn owner(h: &Harness<MockFiles>) -> Option<WidgetId> {
        h.focused().map(|n| n.owner())
    }

    #[test]
    fn mock_files_keyboard_script() {
        let mut h = harness();
        // The Tabs row: the chords reach select_next and select_index through the page's own binding.
        assert_eq!(h.screen().strip.selected(), 1);
        h.key("Ctrl+Tab");
        assert_eq!(h.screen().strip.selected(), 2);
        h.key("Ctrl+PgDn");
        assert_eq!(h.screen().strip.selected(), 3);
        h.key("Ctrl+Shift+Tab");
        h.key("Ctrl+PgUp");
        assert_eq!(h.screen().strip.selected(), 1);
        h.key("Ctrl+9");
        assert_eq!(h.screen().strip.selected(), 3, "the last tab");
        h.key("Ctrl+7");
        assert_eq!(h.screen().strip.selected(), 3, "no seventh tab: no effect");
        h.key("Ctrl+2");
        assert_eq!(h.screen().strip.selected(), 2);

        // F6 moves between the sidebar and the table.
        h.key("F6");
        assert_eq!(owner(&h), Some(SIDE));
        h.key("F6");
        assert_eq!(owner(&h), Some(TABLE));
        h.key("Shift+F6");
        assert_eq!(owner(&h), Some(SIDE));
        // Down in the sidebar: the focus moves among the places (not onto a section header).
        h.key("Down");
        assert_eq!(h.focused(), Some(NodeId::new(SIDE, SIDE_CURRENT_SLOT + 1)));

        // Tab reaches the splitter; Alt+Shift+Right widens the sidebar by 16 px.
        let mut tabs = 0;
        while owner(&h) != Some(SPLIT) && tabs < 80 {
            h.key("Tab");
            tabs += 1;
        }
        assert_eq!(owner(&h), Some(SPLIT), "the splitter is a Tab stop");
        let width = |h: &mut Harness<MockFiles>| h.screen().split.first();
        assert_eq!(width(&mut h), 224);
        h.key("Alt+Shift+Right");
        assert_eq!(width(&mut h), 240);
        assert!(h.screen().log.iter().any(|l| l.contains("Moved(240)")), "{:?}", h.screen().log);

        // Ctrl+L turns the path into a field with the path selected; typing lists completions; Esc closes the list, then
        // restores the breadcrumb.
        h.key("Ctrl+L");
        assert!(h.screen().path.is_editing());
        assert_eq!(owner(&h), Some(WidgetId(PATH.0 | 0x4000_0000)));
        h.type_text("C:\\Us");
        assert_eq!(h.menus().len(), 1, "completions");
        h.key("Esc");
        assert!(h.menus().is_empty());
        h.key("Esc");
        assert!(!h.screen().path.is_editing());
        assert_eq!(owner(&h), Some(PATH), "the focus is back on the breadcrumb");
        assert!(h.screen().log.iter().any(|l| l.contains("EditCancelled")));
        h.assert_named();
    }

    #[test]
    fn mock_files_has_100k_rows_and_rests() {
        let mut h = harness();
        assert!(h.a11y_dump().contains("of 100000"), "{}", h.a11y_dump());
        h.render();
        h.advance(1000);
        assert!(h.is_idle(), "the page keeps no clock at rest");
    }

    #[test]
    fn the_entries_carry_the_art_of_their_family() {
        assert_eq!(art_of(0, "Drafts"), Art::Folder);
        assert_eq!(art_of(12, "Final report v3.docx"), Art::File(oled_ui::art::Family::Document));
        assert_eq!(art_of(11, "Final report v2.PDF"), Art::File(oled_ui::art::Family::Pdf));
        assert_eq!(art_of(7, "setup.exe"), Art::Program);
        assert_eq!(art_of(30, "Notes.unknownext"), Art::FileGeneric);
        // Every sample name of the design lands on an art; none is bare.
        let l = Listing::new(UiLang::EN);
        for i in 0..NAMES.len() {
            let mut out = CellOut::default();
            l.cell(i, ColId(0), &mut out);
            assert!(out.icon.is_some(), "row {i} has no icon");
        }
    }

    #[test]
    fn the_page_paints_art_in_the_list_and_the_details_pane() {
        let mut h = harness();
        let img = h.render();
        // The details card holds the 64 px document art: coloured pixels (the badge blue) inside it.
        let dx = SIZE.w - DETAILS_W;
        let card = img.crop(RectP::wh(dx + 18, TABS_H + ADDRESS_H + BAR_H + 16, DETAILS_W - 36, 150));
        assert!(card.px.iter().any(|p| (p & 0xFF) > 0xC0 && ((p >> 16) & 0xFF) < 0x80), "no art in the card");
        // The first folder row shows the folder's amber: a pixel with red above blue by a margin.
        let rows = img.crop(RectP::wh(240, TABS_H + ADDRESS_H + BAR_H + 36, 40, 60));
        assert!(rows.px.iter().any(|p| ((p >> 16) & 0xFF) > 0xB0 && (p & 0xFF) < 0x70), "no folder art in the list");
    }
}
