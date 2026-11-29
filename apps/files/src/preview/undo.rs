//! Preview scenes of undo: Ctrl+Z on a paste that replaced an older file (the helper refuses it and the notice says
//! why, whole), Ctrl+Z when the last change is in a folder that is not on screen (the notice names it and offers to
//! undo it there), Ctrl+Y when the last undone change is in such a folder (likewise, Redo there) and the More menu
//! naming those folders. Made-up names; system caption; the window at its default size.

use oled_trust::frame::files::{OpEvt, OpId, OpKind, OpResult, Refusal, UndoEntry, UndoKind};
use oled_ui::harness::Harness;
use oled_ui::host::Caption;
use oled_ui::SizeL;

use super::fixtures::{self, settle, ROOT};
use super::{Cells, Scene};
use crate::fakes::Fakes;
use crate::format::Fmt;
use crate::ops_client::{OpsEvent, UndoRecord};
use crate::ops_ui::OpRow;
use crate::window::FilesScreen;

/// The window's default size (spec 6.5.1).
const WINDOW_SIZE: SizeL = SizeL { w: 1100, h: 720 };
/// A narrow window: the notice, the chip and the drive block cannot all stand in the status line.
const NARROW_SIZE: SizeL = SizeL { w: 640, h: 480 };
/// Longer than a finished operation's hold in the chip.
const AFTER_HOLD_MS: u32 = 7_000;
/// A rename this window did in another folder, earlier.
const RENAME: OpId = OpId(29);
/// The undo, done there, of a later rename in that folder.
const UNDONE: OpId = OpId(30);
/// The progress line's tween (DUR_PROGRESS) is over.
const SETTLED_MS: u32 = 300;
/// The folder the paste came from.
const FROM: &str = r"C:\made-up\Download";
const PASTE: OpId = OpId(31);

fn wp_in(dir: &str, name: &str) -> Option<crate::listing::WidePath> {
    fixtures::wp(dir).join(&name.encode_utf16().collect::<Vec<u16>>()).ok()
}

/// The documents folder, a folder where files may change.
fn documents(fakes: &Fakes, fmt: Fmt) -> FilesScreen {
    fakes.enumr.queue(&fixtures::wp(ROOT), fixtures::documents());
    let s = fixtures::open(fakes, fmt, ROOT);
    s.shared().paste_live.set(true);
    s.toolbar().force_changes(Some(true));
    s
}

/// The documents folder, with a paste of notes.txt into it asked by this window.
fn pasted(fakes: &Fakes, fmt: Fmt) -> FilesScreen {
    let s = documents(fakes, fmt);
    let mut row = OpRow::new(PASTE, OpKind::Copy, 1);
    row.items = wp_in(FROM, "notes.txt").into_iter().collect();
    (row.count, row.folder) = (1, Some(fixtures::wp(ROOT)));
    s.shared().ops.borrow_mut().insert(row);
    s
}

/// The paste is done, its undo record on the stack with `replaced` older files it took the place of.
fn paste_done(h: &mut Harness<FilesScreen>, fakes: &Fakes, replaced: u32) {
    let entries = ["notes.txt"]
        .iter()
        .filter_map(|n| {
            Some(UndoEntry { from: wp_in(FROM, n)?, to: wp_in(ROOT, n)?, size: 1, mtime: 2, dir: false, bin: None })
        })
        .collect();
    let record = UndoRecord { of: PASTE, kind: UndoKind::RecycleCopies, replaced, entries };
    fakes.ops.emit(OpsEvent::Evt(OpEvt::Started { op: PASTE, kind: OpKind::Copy, items: 1, bytes: 0 }));
    fakes.ops.emit(OpsEvent::Undo(record));
    let undo = Some(UndoKind::RecycleCopies);
    let finished = OpEvt::Finished { op: PASTE, result: OpResult::Done, undo, replaced, items: 1, failed: 0 };
    fakes.ops.emit(OpsEvent::Evt(finished));
    fakes.pump(h, 1);
    h.render();
}

/// Ctrl+Z on a paste that replaced an older file: the helper refuses it, and the notice says why in full.
fn replaced(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    paste_done(h, fakes, 1);
    h.key("Ctrl+Z");
    let undo = h.screen().shared().ops.borrow().rows().iter().find(|r| r.kind == OpKind::Undo).map(|r| r.op);
    if let Some(op) = undo {
        fakes.ops.emit(OpsEvent::Evt(OpEvt::Refused { op, why: Refusal::Replaced, detail: "1".into() }));
    }
    fakes.pump(h, 1);
    h.advance(SETTLED_MS);
    h.render();
}

/// The documents folder, with a rename of a file in Download asked by this window earlier.
fn renamed_elsewhere(fakes: &Fakes, fmt: Fmt) -> FilesScreen {
    let s = documents(fakes, fmt);
    let mut row = OpRow::new(RENAME, OpKind::Rename, 1);
    row.items = wp_in(FROM, "draft.txt").into_iter().collect();
    (row.count, row.folder, row.name) = (1, Some(fixtures::wp(FROM)), Some("plan.txt".into()));
    s.shared().ops.borrow_mut().insert(row);
    s
}

/// The record of a rename of `from` to `to` in Download, as op `of`.
fn rename_in_download(of: OpId, from: &str, to: &str) -> Option<UndoRecord> {
    let (from, to) = (wp_in(FROM, from)?, wp_in(FROM, to)?);
    let entries = vec![UndoEntry { from, to, size: 1, mtime: 2, dir: false, bin: None }];
    Some(UndoRecord { of, kind: UndoKind::RenameBack, replaced: 0, entries })
}

/// Ctrl+Z in documents while the last change is a rename in Download: nothing is undone out of sight; the notice names
/// the change and its folder, with Undo there.
fn elsewhere(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    let Some(record) = rename_in_download(RENAME, "draft.txt", "plan.txt") else { return };
    fakes.ops.emit(OpsEvent::Evt(OpEvt::Started { op: RENAME, kind: OpKind::Rename, items: 1, bytes: 0 }));
    fakes.ops.emit(OpsEvent::Undo(record));
    let undo = Some(UndoKind::RenameBack);
    let finished = OpEvt::Finished { op: RENAME, result: OpResult::Done, undo, replaced: 0, items: 1, failed: 0 };
    fakes.ops.emit(OpsEvent::Evt(finished));
    fakes.pump(h, 1);
    h.render();
    h.advance(AFTER_HOLD_MS);
    h.render();
    h.key("Ctrl+Z");
    h.advance(SETTLED_MS);
    h.render();
}

/// Ctrl+Y in documents while the last undone change is a rename in Download: nothing is done again out of sight; the
/// notice names the change and its folder, with Redo there.
fn redo_elsewhere(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    let Some(record) = rename_in_download(RENAME, "draft.txt", "plan.txt") else { return };
    let undone = crate::undo::UndoEntry { op: UNDONE, kind: OpKind::Rename, record };
    h.screen().shared().undo.borrow_mut().push_redo(undone);
    h.key("Ctrl+Y");
    h.advance(SETTLED_MS);
    h.render();
}

/// The More menu in documents while the last change and the last undone one are renames in Download: Undo and Redo
/// each name the folder.
fn more_elsewhere(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    let last = rename_in_download(RENAME, "notes.txt", "notes-old.txt");
    let undone = rename_in_download(UNDONE, "draft.txt", "plan.txt");
    let (Some(last), Some(undone)) = (last, undone) else { return };
    let last = crate::undo::UndoEntry { op: RENAME, kind: OpKind::Rename, record: last };
    let undone = crate::undo::UndoEntry { op: UNDONE, kind: OpKind::Rename, record: undone };
    let shared = h.screen().shared();
    shared.undo.borrow_mut().push(last);
    shared.undo.borrow_mut().push_redo(undone);
    super::command_bar::open_more(h);
}

fn scene(
    name: &'static str,
    size: SizeL,
    cells: Cells,
    build: fn(&Fakes, Fmt) -> FilesScreen,
    script: fn(&mut Harness<FilesScreen>, &Fakes),
) -> Scene {
    Scene { name, size, cells, caption: Caption::System, build, script }
}

/// This file's scenes.
pub fn scenes() -> Vec<Scene> {
    vec![
        scene("undo_replaced_notice", WINDOW_SIZE, Cells::Full12, pasted, replaced),
        scene("undo_replaced_notice_narrow", NARROW_SIZE, Cells::Four, pasted, replaced),
        scene("undo_elsewhere_notice", WINDOW_SIZE, Cells::Full12, renamed_elsewhere, elsewhere),
        scene("redo_elsewhere_notice", WINDOW_SIZE, Cells::Full12, documents, redo_elsewhere),
        scene("undo_redo_elsewhere_more_menu", WINDOW_SIZE, Cells::Four, documents, more_elsewhere),
    ]
}
