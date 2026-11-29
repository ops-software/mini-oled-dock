//! The toolbar page (K2b.5): the tasks-like toolbar (page tabs, buttons, status text, search field) with each tab
//! selected, and the files-like one (buttons and a field with a clear button); then the labelled command bar at three
//! widths, showing how it folds into More, and the command band with and without a selection.

use super::{s, Page};
use oled_ui::command::{CommandId, CommandTable};
use oled_ui::cx::MenuItem;
use oled_ui::cx::{EventCx, LayoutCx, PaintCx};
use oled_ui::event::{Event, Reply};
use oled_ui::geom::{RectP, SizeL, SizeP};
use oled_ui::model::FgRole;
use oled_ui::node::WidgetId;
use oled_ui::screen::{Screen, Widget};
use oled_ui::strings::UiLang;
use oled_ui::widgets::{
    BandSelection, BarEntry, BarStyle, ButtonKind, ButtonShow, CommandBar, CommandItem, FieldKind, PageTabs, TextField,
    Toolbar, ToolbarButton,
};
use oled_ui::Glyph;

const SIZE: SizeL = SizeL { w: 1120, h: 500 };
/// The width of the older toolbars, logical px.
const OLD_W: i32 = 640;
/// Where the command bars start, and the widths of the three Folio-like ones.
const BARS_Y: i32 = 176;
const BAR_WIDTHS: [i32; 3] = [1100, 800, 560];
const TOOLBAR_H: i32 = 44;

struct Toolbars {
    bars: Vec<Toolbar>,
    /// The command bars and bands, each with its width in logical px.
    cmd_bars: Vec<(CommandBar, i32)>,
    commands: CommandTable,
}

impl Screen for Toolbars {
    fn layout(&mut self, cx: &mut LayoutCx, avail: SizeP) -> SizeP {
        for (i, b) in self.bars.iter_mut().enumerate() {
            let y = 8 + i as i32 * (TOOLBAR_H + 8);
            b.layout(cx, RectP::wh(0, cx.px(y), cx.px(OLD_W), cx.px(TOOLBAR_H)));
        }
        for (i, (bar, w)) in self.cmd_bars.iter_mut().enumerate() {
            let y = BARS_Y + i as i32 * (TOOLBAR_H + 16);
            bar.layout(cx, RectP::wh(0, cx.px(y), cx.px(*w), cx.px(TOOLBAR_H)));
        }
        avail
    }

    fn paint(&self, cx: &mut PaintCx) {
        for b in &self.bars {
            b.paint(cx);
        }
        for (b, _) in &self.cmd_bars {
            b.paint(cx);
        }
    }

    fn event(&mut self, cx: &mut EventCx, ev: &Event) -> Reply {
        for b in &mut self.bars {
            b.event(cx, ev);
        }
        for (b, _) in &mut self.cmd_bars {
            b.event(cx, ev);
        }
        Reply::None
    }

    fn commands(&self) -> &CommandTable {
        &self.commands
    }
}

fn button(cmd: u32, glyph: Glyph, tip: oled_ui::node::Text, toggled: Option<bool>) -> ToolbarButton {
    ToolbarButton { command: CommandId(cmd), glyph, tip, toggled }
}

const NEW: CommandId = CommandId(1);
const CUT: CommandId = CommandId(2);
const COPY: CommandId = CommandId(3);
const PASTE: CommandId = CommandId(4);
const RENAME: CommandId = CommandId(5);
const DELETE: CommandId = CommandId(6);
const SORT: CommandId = CommandId(7);
const VIEW: CommandId = CommandId(8);
const FILTER: CommandId = CommandId(9);
const DETAILS: CommandId = CommandId(10);
const END_APP: CommandId = CommandId(11);
const END: CommandId = CommandId(12);
const EFFICIENCY: CommandId = CommandId(13);
const PRIORITY: CommandId = CommandId(14);
const OPEN_PATH: CommandId = CommandId(15);
const PROPERTIES: CommandId = CommandId(16);

/// The Folio-like command bar: New, the edit group, the view group, More, space, Details.
fn folio_entries(lang: UiLang) -> Vec<BarEntry> {
    let item = |id, glyph, en, it, kind| CommandItem::new(id, glyph, s(lang, en, it), kind);
    let fold = |it: CommandItem| BarEntry::Item(it.fold(1));
    let sort_menu = vec![
        MenuItem::Header(s(lang, "Sort by", "Ordina per")),
        MenuItem::Custom {
            id: CommandId(70),
            label: s(lang, "Name", "Nome"),
            glyph: None,
            chord: None,
            enabled: true,
            checked: Some(true),
            note: None,
            danger: false,
        },
    ];
    vec![
        BarEntry::Item(item(NEW, Glyph::LinePlus, "New", "Nuovo", ButtonKind::Plate).with_menu(Vec::new())),
        BarEntry::Separator,
        fold(item(CUT, Glyph::CmdCut, "Cut", "Taglia", ButtonKind::Command).shortcut(s(lang, "Ctrl+X", "Ctrl+X"))),
        fold(item(COPY, Glyph::CmdCopy, "Copy", "Copia", ButtonKind::Command).shortcut(s(lang, "Ctrl+C", "Ctrl+C"))),
        fold(item(PASTE, Glyph::CmdPaste, "Paste", "Incolla", ButtonKind::Command).enabled(false).tip(s(
            lang,
            "The clipboard is empty",
            "Gli appunti sono vuoti",
        ))),
        fold(item(RENAME, Glyph::CmdRename, "Rename", "Rinomina", ButtonKind::Command).shortcut(s(lang, "F2", "F2"))),
        fold(
            item(DELETE, Glyph::CmdDelete, "Delete", "Elimina", ButtonKind::Destructive)
                .shortcut(s(lang, "Del", "Canc")),
        ),
        BarEntry::Separator,
        fold(item(SORT, Glyph::CmdSort, "Sort", "Ordina", ButtonKind::Menu).with_menu(sort_menu)),
        fold(item(VIEW, Glyph::CmdView, "View", "Visualizza", ButtonKind::Menu)),
        fold(item(FILTER, Glyph::CmdFilter, "Filter", "Filtra", ButtonKind::Menu)),
        BarEntry::Separator,
        BarEntry::More,
        BarEntry::Spacer,
        BarEntry::Item(item(DETAILS, Glyph::CmdDetailsPane, "Details", "Dettagli", ButtonKind::Toggle).on(true)),
    ]
}

/// The Tasks-like command band: the selection's commands, the last four may fold.
fn band_entries(lang: UiLang) -> Vec<BarEntry> {
    let item = |id, glyph, en, it, kind| CommandItem::new(id, glyph, s(lang, en, it), kind);
    vec![
        BarEntry::Item(item(END_APP, Glyph::CmdCloseWindow, "Close Ember", "Chiudi Ember", ButtonKind::Command)),
        BarEntry::Item(item(END, Glyph::CmdEndTask, "End", "Termina", ButtonKind::Destructive)),
        BarEntry::Item(item(EFFICIENCY, Glyph::CmdEfficiency, "Efficiency", "Efficienza", ButtonKind::Toggle).fold(4)),
        BarEntry::Item(
            item(PRIORITY, Glyph::CmdPriority, "Priority: normal", "Priorita: normale", ButtonKind::Menu).fold(3),
        ),
        BarEntry::Item(item(OPEN_PATH, Glyph::LineFolder, "Open path", "Apri percorso", ButtonKind::Command).fold(2)),
        BarEntry::Item(item(PROPERTIES, Glyph::LineInfo, "Properties", "Proprieta", ButtonKind::Command).fold(1)),
        BarEntry::More,
    ]
}

/// The three Folio-like bars (1100, 800 and 560 px), then the band with and without a selection.
fn command_bars(lang: UiLang) -> Vec<(CommandBar, i32)> {
    let mut out = Vec::new();
    for (n, w) in BAR_WIDTHS.into_iter().enumerate() {
        let mut bar = CommandBar::new(WidgetId(100 + n as u32), BarStyle::Bar, folio_entries(lang));
        bar.set_name(s(lang, "Folder commands", "Comandi della cartella"));
        if n == 0 {
            // The states a still frame cannot make: the keyboard ring on Rename, a menu open under Sort.
            bar.show(Some(RENAME), ButtonShow::Focus);
            bar.show(Some(DELETE), ButtonShow::Hover);
            bar.set_open(Some(SORT));
        }
        if n == 2 {
            bar.set_more_open(true);
        }
        out.push((bar, w));
    }
    for (n, selected) in [true, false].into_iter().enumerate() {
        let mut band = CommandBar::new(WidgetId(110 + n as u32), BarStyle::Band, band_entries(lang));
        band.set_name(s(lang, "Process commands", "Comandi del processo"));
        band.set_empty_text(Some(s(
            lang,
            "Select a process to see its commands",
            "Seleziona un processo per vederne i comandi",
        )));
        if selected {
            band.set_selection(Some(BandSelection {
                glyph: Glyph::Window,
                name: s(lang, "Ember", "Ember"),
                count: Some(s(lang, "3 processes", "3 processi")),
            }));
            band.show(Some(END_APP), ButtonShow::Hover);
        }
        out.push((band, 900));
    }
    out
}

/// The page: three toolbars, one under each state a still frame can show, then the command bars.
pub fn page(lang: UiLang) -> Option<Page> {
    let tabs = |id| {
        PageTabs::new(
            WidgetId(id),
            vec![
                s(lang, "Processes", "Processi"),
                s(lang, "Performance", "Prestazioni"),
                s(lang, "Services", "Servizi"),
            ],
        )
    };
    let mut bars = Vec::new();
    for (n, second) in [false, true].into_iter().enumerate() {
        let base = 10 * (n as u32 + 1);
        let t = tabs(base + 1).with_selected(usize::from(second));
        let mut field = TextField::new(WidgetId(base + 2), FieldKind::Search);
        field.set_placeholder(s(lang, "Search", "Cerca"));
        field.set_label(s(lang, "Search", "Cerca"));
        field.set_width(200);
        let buttons = vec![
            button(900 + base, Glyph::Search, s(lang, "Refresh", "Aggiorna"), None),
            button(901 + base, Glyph::Pin, s(lang, "Pause", "Pausa"), Some(second)),
        ];
        let mut bar = Toolbar::new(WidgetId(base), Some(t), buttons, Some(field));
        bar.set_status(Some(if second {
            (s(lang, "Paused", "In pausa"), FgRole::Attention)
        } else {
            (s(lang, "Every 2 s", "Ogni 2 s"), FgRole::Secondary)
        }));
        bars.push(bar);
    }
    let mut field = TextField::new(WidgetId(32), FieldKind::Path);
    field.set_label(s(lang, "Path", "Percorso"));
    field.set_clear_button(true);
    field.set_width(320);
    field.preview("C:\\Data\\Reports", false, None, None, None);
    let buttons = vec![
        button(930, Glyph::ChevronLeft, s(lang, "Back", "Indietro"), None),
        button(931, Glyph::More, s(lang, "More", "Altro"), None),
    ];
    bars.push(Toolbar::new(WidgetId(30), None, buttons, Some(field)));
    Some(Page {
        name: "toolbar",
        size: SIZE,
        states: 1,
        screen: Box::new(Toolbars { bars, cmd_bars: command_bars(lang), commands: CommandTable::new() }),
    })
}
