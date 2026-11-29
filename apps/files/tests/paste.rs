//! Cut, Copy and Paste of files in the window, over the fakes through the kit's Harness: the clipboard is the
//! Harness's FakeClipboard (no test writes the system clipboard), the operations host is the recorder, and the folder
//! is a test root under the temp folder. What goes on the clipboard and how, what Paste asks for and what it refuses,
//! when Paste is off and why, the cut drawn at half alpha and when it ends, the chip and the flyout of a paste, the
//! system menu's clipboard verbs, and the build switch that keeps all of it off.

mod common;

use std::path::PathBuf;
use std::rc::Rc;

use common::temp::TempRoot;
use files_engine::fakes::{self, Fakes, OpsCall};
use files_engine::format::Fmt;
use files_engine::keys::Cmd;
use files_engine::listing::WidePath;
use files_engine::menu::{map_verb_with, Mapped};
use files_engine::msg::{Fwd, Msg};
use files_engine::ops_client::{OpsEvent, UndoRecord};
use files_engine::ops_ui;
use files_engine::services::ReqOwner;
use files_engine::shell_client::ShellReply;
use files_engine::window::FilesScreen;
use oled_trust::frame::files::{
    CanonVerb, ItemRef, Location, MenuOutcome, OpEvt, OpId, OpKind, OpResult, ReqId, ShellEvt, UndoEntry, UndoKind,
};
use oled_ui::harness::Harness;
use oled_ui::model::{CellOut, ColId, ListModel, TableModel};
use oled_ui::{Clipboard, CommandId, DropEffect, SizeL, Tokens, UiLang};

fn wp(s: &str) -> WidePath {
    WidePath::parse(s).expect("a test path parses")
}

struct Win {
    f: Fakes,
    h: Harness<FilesScreen>,
    root: TempRoot,
}

/// A window over the test root's Download folder: a folder and two files; the clipboard commands on.
fn win() -> Win {
    let root = TempRoot::new("paste_ui");
    root.dir("Download/invoices");
    root.file("Download/notes.txt", b"x");
    root.file("Download/plan.pdf", b"x");
    let dir = wp(&root.at("Download").to_string_lossy());
    let f = Fakes::new();
    f.enumr.queue(
        &dir,
        fakes::listing(&[
            ("invoices", true, 0, fakes::FT_2026_11_21),
            ("notes.txt", false, 1_200, fakes::FT_2026_11_21),
            ("plan.pdf", false, 3_400_000, fakes::FT_2026_11_21),
        ]),
    );
    let shared = f.shared(UiLang::EN);
    *shared.fmt.borrow_mut() = Rc::new(Fmt::fixed_en());
    shared.paste_live.set(true);
    assert_eq!(shared.new_win(), 1);
    let tab = shared.new_tab();
    let screen = FilesScreen::new(Rc::clone(&shared), 1, Location::Fs(dir), None, tab);
    let mut h = Harness::new(screen, SizeL { w: 1100, h: 600 }, 96, Tokens::oled());
    h.render();
    f.pump(&mut h, 1);
    h.render();
    Win { f, h, root }
}

impl Win {
    fn fs(&self) -> &FilesScreen {
        self.h.screen()
    }

    fn dir(&self) -> WidePath {
        wp(&self.root.at("Download").to_string_lossy())
    }

    fn item(&self, name: &str) -> WidePath {
        wp(&self.root.at(&format!("Download/{name}")).to_string_lossy())
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.at(&format!("Download/{name}"))
    }

    fn key(&mut self, chord: &str) -> &mut Self {
        self.h.key(chord);
        self.h.render();
        self
    }

    fn pump(&mut self) {
        self.f.pump(&mut self.h, 1);
        self.h.render();
    }

    /// The rows from `from` to `to` (list order: invoices, notes.txt, plan.pdf) selected.
    fn select(&mut self, from: usize, to: usize) {
        self.key("Home");
        for _ in 0..from {
            self.key("Down");
        }
        for _ in from..to {
            self.key("Shift+Down");
        }
    }

    /// Files placed on the clipboard as another program puts them; an input (F8: bound to nothing) lets the window look.
    fn place(&mut self, paths: &[PathBuf], effect: DropEffect) {
        let c = self.h.clipboard();
        (c.files, c.paths, c.effect, c.seq) = (true, paths.to_vec(), effect, c.seq + 1);
        self.key("F8");
    }

    fn cut_drawn(&self, name: &str) -> bool {
        let m = self.fs().tabs().active().table.model();
        let row = (0..ListModel::len(m)).find(|&i| ListModel::label(m, i) == name).expect("the row");
        let mut out = CellOut::default();
        m.cell(row, ColId(0), &mut out);
        out.cut
    }

    fn paste_state(&self) -> (bool, String) {
        let it = self.fs().toolbar().bar().item(CommandId(Cmd::Paste as u32)).expect("Paste is on the bar");
        (it.enabled, it.tip.to_string())
    }

    fn chip(&self) -> Option<String> {
        ops_ui::flyout_of(self.fs()).chip().map(|(_, t)| t)
    }

    fn says(&self, text: &str) -> bool {
        self.h.a11y_dump().contains(text)
    }

    /// The system menu's answer, as the shell host sends it.
    fn intercepted(&mut self, verb: CanonVerb, items: Vec<WidePath>) {
        let e = ShellEvt::MenuDone {
            req: ReqId(1),
            outcome: MenuOutcome::Intercepted(verb),
            items: items.into_iter().map(ItemRef::Path).collect(),
        };
        self.h.send(Box::new(Msg::Fwd(Fwd::Shell { owner: ReqOwner::Menu { win: 1 }, reply: ShellReply::Evt(e) })));
        self.h.render();
    }
}

fn refs(items: &[WidePath]) -> Vec<ItemRef> {
    items.iter().cloned().map(ItemRef::Path).collect()
}

#[test]
fn copy_and_cut_put_the_selection_on_the_clipboard_as_files() {
    let mut w = win();
    w.select(1, 2);
    w.key("Ctrl+C");
    let c = w.h.clipboard().clone();
    assert!(c.files && c.text.is_none());
    assert_eq!(c.paths, [w.path("notes.txt"), w.path("plan.pdf")]);
    assert_eq!(c.effect, DropEffect::Copy);
    assert!(!w.cut_drawn("notes.txt"), "a copy draws nothing");
    assert!(w.f.ops.calls().is_empty(), "the clipboard only: nothing is asked of the host");
    w.key("Ctrl+X");
    assert_eq!(w.h.clipboard().effect, DropEffect::Move);
    assert!(w.cut_drawn("notes.txt") && w.cut_drawn("plan.pdf") && !w.cut_drawn("invoices"));
    // A copy after it replaces the cut: nothing is drawn cut any more.
    w.key("Ctrl+C");
    assert!(!w.cut_drawn("notes.txt"));
    // Nothing selected: Copy writes nothing.
    let seq = w.h.clipboard().seq;
    w.key("Esc").key("Ctrl+Shift+A").key("Ctrl+C");
    assert_eq!(w.h.clipboard().seq, seq, "nothing selected, nothing written");
}

#[test]
fn paste_copies_or_moves_into_the_open_folder() {
    let mut w = win();
    let a = w.root.file("src/a.txt", b"x");
    let b = w.root.dir("src/sub");
    let src = |p: &PathBuf| wp(&p.to_string_lossy());
    w.place(&[a.clone(), b.clone()], DropEffect::Copy);
    w.key("Ctrl+V");
    assert_eq!(w.f.ops.calls(), [OpsCall::Copy(refs(&[src(&a), src(&b)]), w.dir())]);
    w.place(std::slice::from_ref(&a), DropEffect::Move);
    w.key("Ctrl+V");
    assert_eq!(w.f.ops.calls()[1], OpsCall::Move(refs(&[src(&a)]), w.dir()));
    // The same move asked again while it runs is dropped.
    w.key("Ctrl+V");
    assert_eq!(w.f.ops.calls().len(), 2);
    // A copy of items from here and from elsewhere: two copies, the shell names the first's.
    w.place(&[w.path("notes.txt"), a.clone()], DropEffect::Copy);
    w.key("Ctrl+V");
    let calls = w.f.ops.calls();
    assert_eq!(calls[2], OpsCall::Copy(refs(&[src(&a)]), w.dir()), "the clash of elsewhere asks");
    assert_eq!(calls[3], OpsCall::Copy(refs(&[w.item("notes.txt")]), w.dir()), "a copy beside the original");
}

#[test]
fn copy_on_home_does_nothing_and_says_nothing() {
    let mut w = win();
    w.key("Alt+Home");
    w.pump();
    assert_eq!(*w.fs().tabs().active().nav.location(), Location::Home);
    let seq = w.h.clipboard().seq;
    w.key("Ctrl+C").key("Ctrl+X").key("Ctrl+V");
    assert_eq!(w.h.clipboard().seq, seq, "nothing written");
    assert!(!w.says("Not available in this alpha"), "{}", w.h.a11y_dump());
    assert!(w.f.ops.calls().is_empty());
}

#[test]
fn paste_is_off_until_the_clipboard_holds_files_and_says_why() {
    let mut w = win();
    assert_eq!(w.paste_state(), (false, "The clipboard is empty".into()));
    w.key("Ctrl+V");
    assert!(w.f.ops.calls().is_empty());
    let a = w.root.file("src/a.txt", b"x");
    w.place(&[a], DropEffect::Copy);
    assert_eq!(w.paste_state(), (true, "Paste into the open folder".into()));
    // Another program empties the clipboard: the next input finds it so.
    w.h.clipboard().set_text("made-up text");
    w.key("F8");
    assert!(!w.paste_state().0);
    // The window coming to the front looks too.
    let a = w.root.file("src/b.txt", b"x");
    let c = w.h.clipboard();
    (c.files, c.paths, c.seq) = (true, vec![a], c.seq + 1);
    w.h.set_active(false).set_active(true);
    w.h.render();
    assert!(w.paste_state().0);
}

#[test]
fn refusals_say_why_and_ask_for_nothing() {
    let mut w = win();
    let parent = w.root.path().to_path_buf();
    let other = w.root.file("src/a.txt", b"x");
    let dir = w.path("");
    // An item of the Recycle Bin as the bin puts it on the clipboard: under the bin's own name.
    let bin = PathBuf::from(r"C:\$Recycle.Bin\S-1-5-21-1000-2000-3000-1001\$RAB12CD.docx");
    let cases: [(Vec<PathBuf>, DropEffect, &str); 7] = [
        (vec![dir], DropEffect::Copy, "Can't paste Download: the destination is inside it"),
        (vec![bin.clone()], DropEffect::Move, "These items can't be pasted here"),
        (vec![parent], DropEffect::Move, "the destination is inside it"),
        (vec![bin], DropEffect::Copy, "These items can't be pasted here"),
        (vec![other.clone(), other], DropEffect::Copy, "Can't paste: a.txt is on the clipboard twice"),
        (vec![PathBuf::from(r"\\.\PhysicalDrive0")], DropEffect::Copy, "These items can't be pasted here"),
        (vec![w.path("notes.txt")], DropEffect::Move, ""),
    ];
    for (paths, effect, says) in cases {
        w.place(&paths, effect);
        w.key("Ctrl+V");
        assert!(says.is_empty() || w.says(says), "{paths:?}: {}", w.h.a11y_dump());
    }
    assert!(w.f.ops.calls().is_empty(), "{:?}", w.f.ops.calls());
}

#[test]
fn a_cut_ends_on_esc_on_a_new_clipboard_and_once_pasted() {
    let mut w = win();
    // Esc: the rows draw as before and the clipboard, which still holds the cut, is emptied.
    w.select(1, 1);
    w.key("Ctrl+X");
    assert!(w.cut_drawn("notes.txt"));
    w.key("Esc");
    assert!(!w.cut_drawn("notes.txt"));
    assert!(!w.h.clipboard().files, "a cancelled cut leaves nothing to move");
    // Another program writes the clipboard: the next input ends the cut, and the clipboard keeps what it wrote.
    w.select(1, 1);
    w.key("Ctrl+X");
    w.h.clipboard().set_text("made-up text");
    w.key("F8");
    assert!(!w.cut_drawn("notes.txt"));
    assert_eq!(w.h.clipboard().text.as_deref(), Some("made-up text"));
    // Pasted elsewhere (the open folder of another tab, here the same window seen again): once the move is done the
    // clipboard is emptied and the cut ends.
    w.select(2, 2);
    w.key("Ctrl+X");
    let elsewhere = w.root.dir("elsewhere");
    let seq = w.h.clipboard().seq;
    w.intercepted(CanonVerb::Paste, vec![w.dir()]);
    assert!(w.f.ops.calls().is_empty(), "a cut pasted into its own folder changes nothing");
    let _ = elsewhere;
    w.intercepted(CanonVerb::Paste, vec![w.item("invoices")]);
    assert_eq!(w.f.ops.calls(), [OpsCall::Move(refs(&[w.item("plan.pdf")]), w.item("invoices"))]);
    assert!(w.cut_drawn("plan.pdf"), "still cut while it moves");
    w.f.ops.emit(OpsEvent::Evt(OpEvt::Finished {
        op: OpId(1),
        result: OpResult::Done,
        undo: None,
        replaced: 0,
        items: 1,
        failed: 0,
    }));
    w.pump();
    assert!(!w.h.clipboard().files && w.h.clipboard().seq != seq, "emptied as File Explorer does");
    assert!(!w.cut_drawn("plan.pdf"));
}

#[test]
fn a_finished_move_leaves_a_clipboard_that_changed_since() {
    let mut w = win();
    let a = w.root.file("src/a.txt", b"x");
    w.place(&[a], DropEffect::Move);
    w.key("Ctrl+V");
    assert_eq!(w.f.ops.calls().len(), 1);
    // Meanwhile something else is copied: it stays.
    w.h.clipboard().set_text("made-up text");
    w.f.ops.emit(OpsEvent::Evt(OpEvt::Finished {
        op: OpId(1),
        result: OpResult::Done,
        undo: None,
        replaced: 0,
        items: 1,
        failed: 0,
    }));
    w.pump();
    assert_eq!(w.h.clipboard().text.as_deref(), Some("made-up text"));
}

#[test]
fn the_chip_and_the_flyout_name_a_paste_and_ctrl_z_undoes_it() {
    let mut w = win();
    let srcs: Vec<PathBuf> =
        ["a.txt", "b.txt", "c.txt"].iter().map(|n| w.root.file(&format!("src/{n}"), b"x")).collect();
    w.place(&srcs, DropEffect::Copy);
    w.key("Ctrl+V");
    w.f.ops.emit(OpsEvent::Evt(OpEvt::Started { op: OpId(1), kind: OpKind::Copy, items: 3, bytes: 300 }));
    w.f.ops.emit(OpsEvent::Evt(OpEvt::Progress { op: OpId(1), done: 62, total: 100, bps: 0, current: "".into() }));
    w.pump();
    assert_eq!(w.chip().as_deref(), Some("Copying to Download: 3 items, 62 %"));
    let entries = srcs
        .iter()
        .map(|p| {
            let from = wp(&p.to_string_lossy());
            let to = w.item(&from.file_name().map(String::from_utf16_lossy).unwrap_or_default());
            UndoEntry { from, to, size: 1, mtime: 2, dir: false, bin: None }
        })
        .collect();
    w.f.ops.emit(OpsEvent::Undo(UndoRecord { of: OpId(1), kind: UndoKind::RecycleCopies, replaced: 0, entries }));
    w.f.ops.emit(OpsEvent::Evt(OpEvt::Finished {
        op: OpId(1),
        result: OpResult::Done,
        undo: Some(UndoKind::RecycleCopies),
        replaced: 0,
        items: 3,
        failed: 0,
    }));
    w.pump();
    assert_eq!(w.chip().as_deref(), Some("Copied 3 items to Download \u{b7} Undo"));
    assert_eq!(w.fs().shared().undo.borrow().label(UiLang::EN).as_deref(), Some("Undo Copy"));
    w.key("Ctrl+Z");
    assert_eq!(w.f.ops.calls()[1], OpsCall::Undo(OpId(1)));
    assert!(w.h.clipboard().files, "a copy's paste keeps the clipboard");
}

#[test]
fn a_move_reads_moving_and_undo_move() {
    let mut w = win();
    let a = w.root.file("src/a.txt", b"x");
    w.place(std::slice::from_ref(&a), DropEffect::Move);
    w.key("Ctrl+V");
    w.f.ops.emit(OpsEvent::Evt(OpEvt::Started { op: OpId(1), kind: OpKind::Move, items: 1, bytes: 1 }));
    w.pump();
    assert_eq!(w.chip().as_deref(), Some("Moving to Download: 1 item, 0 %"));
    let e = UndoEntry { from: wp(&a.to_string_lossy()), to: w.item("a.txt"), size: 1, mtime: 2, dir: false, bin: None };
    w.f.ops.emit(OpsEvent::Undo(UndoRecord { of: OpId(1), kind: UndoKind::MoveBack, replaced: 0, entries: vec![e] }));
    w.pump();
    assert_eq!(w.fs().shared().undo.borrow().label(UiLang::IT).as_deref(), Some("Annulla Sposta"));
}

#[test]
fn the_system_menus_clipboard_verbs() {
    let dir = wp(r"C:\made-up\Download");
    let a = wp(r"C:\made-up\Download\a.txt");
    let sub = wp(r"C:\made-up\Download\invoices");
    for live in [false, true] {
        assert_eq!(map_verb_with(CanonVerb::PasteLink, vec![a.clone()], &dir, live), Mapped::NotInBeta);
    }
    for v in [CanonVerb::Cut, CanonVerb::Copy, CanonVerb::Paste] {
        assert_eq!(map_verb_with(v, vec![a.clone()], &dir, false), Mapped::NotInBeta, "{v:?} while off");
    }
    assert_eq!(map_verb_with(CanonVerb::Cut, vec![a.clone()], &dir, true), Mapped::Clip(true, vec![a.clone()]));
    assert_eq!(map_verb_with(CanonVerb::Copy, vec![a.clone()], &dir, true), Mapped::Clip(false, vec![a.clone()]));
    assert_eq!(map_verb_with(CanonVerb::Paste, vec![sub.clone()], &dir, true), Mapped::Paste(sub));
    assert_eq!(map_verb_with(CanonVerb::Paste, vec![], &dir, true), Mapped::Paste(dir.clone()));
    assert_eq!(map_verb_with(CanonVerb::Paste, vec![a.clone(), a], &dir, true), Mapped::Nothing);

    // Through the reply route: Copy of the menu's items, Paste into a folder row, never into a file.
    let mut w = win();
    w.intercepted(CanonVerb::Copy, vec![w.item("notes.txt")]);
    let notes = w.path("notes.txt");
    assert_eq!(w.h.clipboard().paths, [notes]);
    let a = w.root.file("src/a.txt", b"x");
    w.place(std::slice::from_ref(&a), DropEffect::Copy);
    w.intercepted(CanonVerb::Paste, vec![w.item("notes.txt")]);
    assert!(w.f.ops.calls().is_empty(), "a file is no place to paste into");
    w.intercepted(CanonVerb::Paste, vec![w.item("invoices")]);
    assert_eq!(w.f.ops.calls(), [OpsCall::Copy(refs(&[wp(&a.to_string_lossy())]), w.item("invoices"))]);
}

#[test]
fn the_switch_off_keeps_the_clipboard_and_the_files_as_they_are() {
    let mut w = win();
    w.fs().shared().paste_live.set(false);
    let a = w.root.file("src/a.txt", b"x");
    w.place(&[a], DropEffect::Copy);
    let before = w.h.clipboard().clone();
    w.select(1, 2);
    for k in ["Ctrl+X", "Ctrl+C", "Ctrl+V"] {
        w.key(k);
        assert!(w.says("Not available in this alpha: use File Explorer"), "{k}: {}", w.h.a11y_dump());
    }
    w.intercepted(CanonVerb::Paste, vec![w.dir()]);
    let after = w.h.clipboard().clone();
    assert_eq!((after.paths, after.effect, after.seq), (before.paths, before.effect, before.seq), "nothing written");
    assert!(w.f.ops.calls().is_empty());
    for cmd in [Cmd::Cut, Cmd::Copy, Cmd::Paste] {
        let it = w.fs().toolbar().bar().item(CommandId(cmd as u32)).expect("on the bar");
        assert!(!it.enabled && it.tip == "Not available in this alpha: use File Explorer", "{cmd:?}");
    }
}

/// The ids of a menu's rows, separators left out.
fn menu_ids(items: &[oled_ui::MenuItem]) -> Vec<u32> {
    items
        .iter()
        .filter_map(|i| match i {
            oled_ui::MenuItem::Command(id) | oled_ui::MenuItem::Custom { id, .. } => Some(id.0),
            _ => None,
        })
        .collect()
}

/// Whether the row of that id is enabled, and the note it carries.
fn menu_state(items: &[oled_ui::MenuItem], id: u32) -> Option<(bool, Option<String>)> {
    items.iter().find_map(|i| match i {
        oled_ui::MenuItem::Custom { id: x, enabled, note, .. } if x.0 == id => {
            Some((*enabled, note.as_ref().map(|n| n.to_string())))
        }
        _ => None,
    })
}

#[test]
fn the_row_menu_starts_with_cut_copy_and_paste_as_the_bar_allows_them() {
    let mut w = win();
    let (cut, copy, paste) = (Cmd::Cut as u32, Cmd::Copy as u32, Cmd::Paste as u32);
    // A file, the clipboard empty: Cut and Copy on, Paste off with the bar's reason.
    w.select(1, 1);
    w.key("Apps");
    let items = w.h.menus()[0].items.clone();
    assert_eq!(menu_ids(&items)[..3], [cut, copy, paste], "{items:?}");
    assert!(matches!(items.get(3), Some(oled_ui::MenuItem::Separator)), "a separator under them: {items:?}");
    assert_eq!(menu_state(&items, cut), Some((true, None)));
    assert_eq!(menu_state(&items, copy), Some((true, None)));
    let (on, tip) = w.paste_state();
    assert!(!on);
    assert_eq!(menu_state(&items, paste), Some((false, Some(tip))), "Paste says why, as the bar does");
    // Copy from the menu puts the file on the clipboard, as Ctrl+C does.
    w.key("Down").key("Down").key("Enter");
    assert!(w.h.menus().is_empty(), "the pick closes the menu");
    let notes = w.path("notes.txt");
    assert_eq!(w.h.clipboard().paths, [notes]);
    assert_eq!(w.h.clipboard().effect, DropEffect::Copy);
    // Files on the clipboard: Paste is on; on a file row it pastes into the open folder.
    let a = w.root.file("src/a.txt", b"x");
    w.place(std::slice::from_ref(&a), DropEffect::Copy);
    w.select(1, 1);
    w.key("Apps");
    let items = w.h.menus()[0].items.clone();
    assert_eq!(menu_state(&items, paste).map(|s| s.0), Some(true), "{items:?}");
    w.key("Down").key("Down").key("Down").key("Enter");
    let src = wp(&a.to_string_lossy());
    assert_eq!(w.f.ops.calls().last(), Some(&OpsCall::Copy(refs(std::slice::from_ref(&src)), w.dir())));
    // On a folder row, Paste goes into that folder, as File Explorer's does.
    w.select(0, 0);
    w.key("Apps");
    let items = w.h.menus()[0].items.clone();
    let into = menu_ids(&items)[2];
    assert_eq!(menu_state(&items, into).map(|s| s.0), Some(true), "{items:?}");
    w.key("Down").key("Down").key("Down").key("Enter");
    assert_eq!(w.f.ops.calls().last(), Some(&OpsCall::Copy(refs(&[src]), w.item("invoices"))));
}
