//! The command bar: what folds into More and when it returns, which commands are off under which build switch
//! and selection, the tooltips that say what each does or why it cannot, the accent item with and without a dock, and
//! the hover hint of a row. Plain tests over the fakes through the kit's Harness: no window, no host.

use std::cell::Cell;
use std::rc::Rc;

use files_engine::fakes::{self, Fakes};
use files_engine::gate;
use files_engine::keys::Cmd;
use files_engine::listing::WidePath;
use files_engine::menu::pick;
use files_engine::toolmenus::{self, btn, DockLink, Why};
use files_engine::window::FilesScreen;
use oled_trust::frame::files::Location;
use oled_ui::harness::Harness;
use oled_ui::model::TableModel;
use oled_ui::{CommandId, MenuItem, SizeL, Tokens, UiLang};

const DIR: &str = r"C:\made-up\bar-folder";

fn wp(s: &str) -> WidePath {
    WidePath::parse(s).unwrap()
}

fn listing() -> files_engine::listing::Batch {
    fakes::listing(&[
        ("invoices", true, 0, fakes::FT_2026_11_21),
        ("notes.txt", false, 1_200, fakes::FT_2026_11_21),
        ("plan.pdf", false, 3_400_000, fakes::FT_2026_11_21),
    ])
}

struct Win {
    _f: Fakes,
    h: Harness<FilesScreen>,
}

impl Win {
    fn fs(&self) -> &FilesScreen {
        self.h.screen()
    }

    fn bar(&self) -> &oled_ui::widgets::CommandBar {
        self.fs().toolbar().bar()
    }

    /// Files may (or may not) change in this folder, whatever the gate says of the made-up path.
    fn changes(&mut self, on: bool) {
        self.fs().toolbar().force_changes(Some(on));
        // The next event finds the bar's states stale and lays it out again.
        self.h.key("Home");
        self.h.render();
    }

    fn select_rows(&mut self, down: usize) {
        self.h.key("Home");
        for _ in 0..down {
            self.h.key("Down");
        }
        self.h.render();
    }

    fn reason(&self, cmd: u32) -> Option<String> {
        let it = self.bar().item(CommandId(cmd)).expect("the command is on the bar");
        (!it.enabled).then(|| it.tip.to_string())
    }

    fn enabled(&self, cmd: u32) -> bool {
        self.bar().item(CommandId(cmd)).expect("the command is on the bar").enabled
    }
}

fn window_at(width: i32) -> Win {
    let f = Fakes::new();
    f.enumr.queue(&wp(DIR), listing());
    let shared = f.shared(UiLang::EN);
    let tab = shared.new_tab();
    let screen = FilesScreen::new(Rc::clone(&shared), 1, Location::Fs(wp(DIR)), None, tab);
    let mut h = Harness::new(screen, SizeL { w: width, h: 600 }, 96, Tokens::oled());
    h.render();
    f.pump(&mut h, 1);
    h.render();
    Win { _f: f, h }
}

fn window() -> Win {
    window_at(1280)
}

/// The bar's commands in the order they leave it: the rightmost first.
const FOLD_ORDER: [u32; 8] = [
    btn::FILTER,
    btn::VIEW,
    btn::SORT,
    Cmd::Recycle as u32,
    Cmd::Rename as u32,
    Cmd::Paste as u32,
    Cmd::Copy as u32,
    Cmd::Cut as u32,
];

#[test]
fn the_build_switches() {
    assert!(std::hint::black_box(gate::PASTE_LIVE), "the clipboard commands copy and move real files");
    assert!(std::hint::black_box(gate::REAL_DATA_MUTATIONS), "real files change");
    assert!(std::hint::black_box(toolmenus::NEW_FOLDER_LIVE), "New folder makes real folders");
}

#[test]
fn the_rows_have_the_spec_heights() {
    let w = window();
    let r = w.fs().rects();
    assert_eq!((r.toolbar.h(), r.cmdbar.h()), (44, 44), "address row and command bar");
    assert_eq!(r.cmdbar.t, r.toolbar.b);
    assert_eq!(files_engine::chrome::TAB_ROW_H, 38);
    assert_eq!(r.body.t, r.cmdbar.b);
}

#[test]
fn nothing_folds_when_it_fits_and_the_fold_order_holds_when_it_does_not() {
    let wide = window_at(1280);
    assert!(wide.bar().folded_ids().is_empty(), "{:?}", wide.bar().folded_ids());
    let mut last = usize::MAX;
    for width in (560..=1280).step_by(40) {
        let w = window_at(width);
        let folded = w.bar().folded_ids();
        let want: Vec<CommandId> = {
            let mut v: Vec<CommandId> = FOLD_ORDER.iter().take(folded.len()).map(|c| CommandId(*c)).collect();
            v.sort_by_key(|c| FOLD_ORDER.iter().position(|o| *o == c.0).map(|p| usize::MAX - p));
            v
        };
        let mut got = folded.clone();
        got.sort_by_key(|c| FOLD_ORDER.iter().position(|o| *o == c.0).map(|p| usize::MAX - p));
        assert_eq!(got, want, "{width}: what folds is the rightmost buttons, in their order");
        assert!(folded.len() <= last, "{width}: a wider bar never folds more ({} after {last})", folded.len());
        last = folded.len();
        let visible = w.bar().visible();
        assert!(visible.contains(&CommandId(btn::NEW)), "{width}: New never folds");
        assert!(w.bar().more_node().is_some(), "{width}: More stays");
        assert!(!folded.contains(&CommandId(btn::NEW)));
    }
    let narrow = window_at(560);
    assert!(!narrow.bar().folded_ids().is_empty(), "the narrowest window folds");
}

#[test]
fn a_folded_button_comes_back_in_the_more_menu_in_bar_order() {
    let mut w = window_at(560);
    let folded = w.bar().folded_ids();
    assert!(!folded.is_empty());
    let items = files_engine::toolbar::more_menu(w.h.screen_mut());
    let ids: Vec<u32> = items
        .iter()
        .filter_map(|i| match i {
            MenuItem::Custom { id, .. } => Some(id.0),
            _ => None,
        })
        .collect();
    let first_own = ids.iter().position(|i| *i == Cmd::Undo as u32).expect("Undo is the first own item");
    let from_bar: Vec<u32> = ids[..first_own].to_vec();
    // The folded commands of the bar come first, in the bar's order (Cut before Delete), menus as submenus.
    let mut expect: Vec<u32> =
        folded.iter().map(|c| c.0).filter(|c| *c != btn::SORT && *c != btn::VIEW && *c != btn::FILTER).collect();
    expect.sort_by_key(|c| FOLD_ORDER.iter().position(|o| o == c).map(|p| usize::MAX - p));
    assert_eq!(from_bar, expect);
}

#[test]
fn commands_follow_the_switches_and_the_selection() {
    let mut w = window();
    // The clipboard commands' switch off, whatever the build says.
    w.fs().shared().paste_live.set(false);
    w.select_rows(2);
    w.changes(false);
    let why = Why::NotInAlpha.text(UiLang::EN).to_string();
    for cmd in [Cmd::Cut, Cmd::Copy, Cmd::Paste, Cmd::Rename, Cmd::Recycle] {
        assert_eq!(w.reason(cmd as u32).as_deref(), Some(why.as_str()), "{cmd:?} while its switch is off");
    }
    assert!(w.enabled(btn::NEW) && w.enabled(btn::SORT) && w.enabled(btn::VIEW), "the menus open");

    w.changes(true);
    // Rename and Delete are on in a folder where files may change; the clipboard commands wait for PASTE_LIVE.
    assert!(w.enabled(Cmd::Rename as u32) && w.enabled(Cmd::Recycle as u32));
    for cmd in [Cmd::Cut, Cmd::Copy, Cmd::Paste] {
        assert_eq!(w.reason(cmd as u32).as_deref(), Some(why.as_str()), "{cmd:?}");
    }
    // With it on: Cut and Copy take the selection, Paste waits for files on the clipboard; outside a folder where
    // files may change, all three say so.
    w.fs().shared().paste_live.set(true);
    w.changes(true);
    assert!(w.enabled(Cmd::Cut as u32) && w.enabled(Cmd::Copy as u32));
    assert_eq!(w.reason(Cmd::Paste as u32).as_deref(), Some("The clipboard is empty"));
    w.changes(false);
    for cmd in [Cmd::Cut, Cmd::Copy, Cmd::Paste] {
        assert_eq!(w.reason(cmd as u32).as_deref(), Some(why.as_str()), "{cmd:?} where files may not change");
    }
    w.fs().shared().paste_live.set(false);
    w.changes(true);

    // Nothing selected: Rename and Delete say so.
    w.h.key("Esc");
    w.h.render();
    w.h.click(oled_ui::PointL { x: 600, y: 560 });
    w.h.render();
    assert_eq!(w.reason(Cmd::Rename as u32).as_deref(), Some("Nothing selected"));
    assert_eq!(w.reason(Cmd::Recycle as u32).as_deref(), Some("Nothing selected"));

    // Two selected: Rename wants one.
    w.h.key("Ctrl+A");
    w.h.render();
    assert_eq!(w.reason(Cmd::Rename as u32).as_deref(), Some("Select one item"));
    assert!(w.enabled(Cmd::Recycle as u32));
}

#[test]
fn enabled_tooltips_name_the_action_and_the_chord() {
    let mut w = window();
    w.fs().shared().paste_live.set(false);
    w.changes(true);
    w.select_rows(2);
    let say = |w: &Win, cmd: u32| w.bar().description_of(CommandId(cmd)).map(|t| t.to_string());
    assert_eq!(say(&w, Cmd::Rename as u32).as_deref(), Some("Rename the selected file \u{b7} F2"));
    assert_eq!(say(&w, Cmd::Recycle as u32).as_deref(), Some("Move to the Recycle Bin, Ctrl+Z undoes \u{b7} Del"));
    // A disabled one says why and shows no chord.
    assert_eq!(say(&w, Cmd::Paste as u32).as_deref(), Some("Not available in this alpha: use File Explorer"),);
    w.fs().shared().paste_live.set(true);
    w.changes(true);
    assert_eq!(say(&w, Cmd::Copy as u32).as_deref(), Some("Copy the selection \u{b7} Ctrl+C"));
    assert_eq!(say(&w, Cmd::Paste as u32).as_deref(), Some("The clipboard is empty"));
}

#[test]
fn the_menus_follow_the_switches() {
    let mut w = window();
    w.changes(false);
    let new = toolmenus::new_items(w.fs());
    assert!(matches!(&new[..], [MenuItem::Custom { enabled: false, note: Some(_), .. }]), "{new:?}");
    let MenuItem::Custom { label, .. } = &new[0] else { panic!("{new:?}") };
    assert_eq!(&**label, "Folder", "the menu's own word, not the undo label");
    // The accent item and About are apart.
    let more = toolmenus::more_items(w.fs());
    let at =
        more.iter().position(|i| matches!(i, MenuItem::Custom { id, .. } if id.0 == pick::ACCENT)).expect("accent");
    assert!(matches!(more[at + 1], MenuItem::Separator), "a separator before About");
    assert!(matches!(more[at + 2], MenuItem::Command(id) if id.0 == Cmd::About as u32));
    w.changes(true);
    let new = toolmenus::new_items(w.fs());
    // With real data on, New folder also waits for its own switch.
    let waits = toolmenus::new_folder_why(None, gate::REAL_DATA_MUTATIONS, toolmenus::NEW_FOLDER_LIVE).is_some();
    assert!(matches!(&new[..], [MenuItem::Custom { enabled, .. }] if *enabled != waits), "{new:?}");
    // Undo and Redo have nothing to take back.
    let more = toolmenus::more_items(w.fs());
    let off = |id: u32| {
        more.iter().find_map(|i| match i {
            MenuItem::Custom { id: x, enabled: false, note, .. } if x.0 == id => Some(note.clone()),
            _ => None,
        })
    };
    assert_eq!(off(Cmd::Undo as u32).flatten().as_deref(), Some("Nothing to undo"));
    assert_eq!(off(Cmd::Redo as u32).flatten().as_deref(), Some("Nothing to redo"));
}

#[test]
fn a_folder_outside_temp_is_judged_without_touching_the_disk() {
    let temps = [wp(r"C:\Users\tester\AppData\Local\Temp"), wp(r"C:\Users\TESTER~1\AppData\Local\Temp")];
    let no = |s: &str| !gate::may_have_root_shape(&[&wp(s)], &temps);
    assert!(no(r"\\host\share\x"));
    assert!(no(r"Z:\data"));
    assert!(no(r"C:\Users\tester\Documents"));
    assert!(no(r"C:\Users\tester\AppData\Local\Temp"));
    assert!(no(r"C:\Users\tester\AppData\Local\Temp\other"));
    assert!(no(r"C:\Users\tester\AppData\Local\Temp\mod-files-live-"));
    assert!(!no(r"C:\Users\tester\AppData\Local\Temp\mod-files-live-1\sub"));
    assert!(!no(r"c:\users\tester~1\appdata\local\temp\MOD-FILES-TEST-9"));
    assert!(!gate::may_have_root_shape(&[], &temps));
    // Nothing is read for a folder outside TEMP: the seams would panic.
    let attrs = |_: &WidePath| -> Option<u32> { panic!("disk read") };
    let long = |_: &WidePath| -> Option<WidePath> { panic!("disk read") };
    let temp = &temps[0];
    for p in [r"\\host\share\x", r"Z:\data", r"C:\Users\tester\Documents"] {
        assert!(!gate::may_mutate_quick_with(&[&wp(p)], &temps, temp, &attrs, &long), "{p}");
    }
    // A folder shaped like a root does go on to the gate's reads.
    let reads = Cell::new(0);
    let long = |p: &WidePath| {
        reads.set(reads.get() + 1);
        Some(p.clone())
    };
    let root = wp(r"C:\Users\tester\AppData\Local\Temp\mod-files-test-1");
    assert!(gate::may_mutate_quick_with(&[&root], &temps, temp, &|_| None, &long));
    assert!(reads.get() > 0);
}

/// A dock that runs or not; it counts the requests it takes.
struct Dock {
    up: bool,
    asked: Rc<Cell<u32>>,
}

impl DockLink for Dock {
    fn running(&self) -> bool {
        self.up
    }

    fn open_appearance(&self) -> bool {
        self.asked.set(self.asked.get() + 1);
        self.up
    }
}

fn accent(w: &Win) -> (bool, Option<String>) {
    toolmenus::more_items(w.fs())
        .into_iter()
        .find_map(|i| match i {
            MenuItem::Custom { id, enabled, note, .. } if id.0 == pick::ACCENT => {
                Some((enabled, note.map(|n| n.to_string())))
            }
            _ => None,
        })
        .expect("the accent item is in More")
}

#[test]
fn the_accent_item_needs_the_dock() {
    let w = window();
    let asked = Rc::new(Cell::new(0));
    *w.fs().shared().dock.borrow_mut() = Rc::new(Dock { up: false, asked: Rc::clone(&asked) });
    assert_eq!(accent(&w), (false, Some("The dock is not running".to_string())));
    *w.fs().shared().dock.borrow_mut() = Rc::new(Dock { up: true, asked: Rc::clone(&asked) });
    assert_eq!(accent(&w), (true, None));
    assert_eq!(asked.get(), 0, "looking at the menu asks nothing of the dock");
}

#[test]
fn f6_visits_the_command_bar() {
    let mut w = window();
    w.h.key("Down");
    w.h.render();
    let bar = files_engine::toolbar::command_node(w.fs(), btn::NEW).expect("New is on the bar");
    let mut seen = Vec::new();
    for _ in 0..4 {
        w.h.key("F6");
        w.h.render();
        seen.push(w.h.focused());
    }
    assert!(seen.contains(&Some(bar)), "the bar is one stop of the cycle: {seen:?}");
}

#[test]
fn a_row_hint_says_double_click() {
    let w = window();
    let m = w.fs().tabs().active().table.model();
    assert_eq!(m.hover_hint(1).as_deref(), Some("Double-click to open"));
    assert_eq!(m.hover_hint(99), None, "no row, no hint");
}

#[test]
fn new_folder_waits_for_its_own_switch_on_top_of_real_data() {
    use toolmenus::new_folder_why as why;
    // Real data off: the test and live roots answer for themselves.
    assert_eq!(why(None, false, false), None);
    assert_eq!(why(Some(Why::NotInAlpha), false, true), Some(Why::NotInAlpha));
    // Real data on: New folder still waits for its own switch.
    assert_eq!(why(None, true, false), Some(Why::NotInAlpha));
    assert_eq!(why(None, true, true), None);
    assert_eq!(why(Some(Why::NoFolder), true, true), Some(Why::NoFolder), "no folder shown says so");
    let built = toolmenus::new_folder_why(None, gate::REAL_DATA_MUTATIONS, toolmenus::NEW_FOLDER_LIVE);
    assert_eq!(built.is_none(), !gate::REAL_DATA_MUTATIONS || toolmenus::NEW_FOLDER_LIVE, "this build");
}

#[test]
fn delete_says_where_it_goes_and_its_keys() {
    let mut w = window();
    w.select_rows(2);
    w.changes(true);
    let it = w.bar().item(CommandId(Cmd::Recycle as u32)).expect("Delete is on the bar");
    assert!(it.enabled);
    assert_eq!(&*it.tip, "Move to the Recycle Bin, Ctrl+Z undoes");
    assert_eq!(it.shortcut.as_deref(), Some("Del"));
    let it = w.bar().item(CommandId(Cmd::Rename as u32)).expect("Rename is on the bar");
    assert_eq!((&*it.tip, it.shortcut.as_deref()), ("Rename the selected file", Some("F2")));
}

#[test]
fn undo_and_redo_name_the_operation() {
    use files_engine::ops_client::UndoRecord;
    use files_engine::undo::{UndoEntry, UndoStack};
    use oled_trust::frame::files::{OpId, OpKind, UndoKind};
    let rec = |kind| UndoRecord { of: OpId(1), kind, replaced: 0, entries: Vec::new() };
    let mut u = UndoStack::new();
    assert_eq!((u.label(UiLang::EN), u.redo_label(UiLang::EN)), (None, None));
    u.push(UndoEntry { op: OpId(1), kind: OpKind::Rename, record: rec(UndoKind::RenameBack) });
    assert_eq!(u.label(UiLang::EN).as_deref(), Some("Undo Rename"));
    u.push_redo(UndoEntry { op: OpId(2), kind: OpKind::NewFolder, record: rec(UndoKind::RecycleNewFolder) });
    assert_eq!(u.redo_label(UiLang::EN).as_deref(), Some("Redo New folder"));
    assert_eq!(u.redo_label(UiLang::IT).as_deref(), Some("Ripeti Nuova cartella"));
    u.push_redo(UndoEntry { op: OpId(3), kind: OpKind::Recycle, record: rec(UndoKind::RestoreRecycled) });
    assert_eq!(u.redo_label(UiLang::IT).as_deref(), Some("Ripeti Elimina"), "the newest one");
}
