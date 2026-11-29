//! Preview scenes of Cut, Copy and Paste: two rows cut and drawn at half alpha, Paste off with its tooltip while the
//! clipboard holds no files, a copy running in the chip, and the flyout after a paste with its Undo. Made-up names;
//! system caption; the clipboard commands on whatever the build's switch says.

use oled_trust::frame::files::{OpEvt, OpId, OpKind, OpResult, UndoEntry, UndoKind};
use oled_ui::harness::Harness;
use oled_ui::host::Caption;
use oled_ui::model::ListModel;
use oled_ui::{CommandId, SizeL};

use super::fixtures::{self, settle, ROOT};
use super::{Cells, Scene};
use crate::fakes::Fakes;
use crate::format::Fmt;
use crate::keys::Cmd;
use crate::ops_client::{OpsEvent, UndoRecord};
use crate::ops_ui::OpRow;
use crate::window::FilesScreen;

const WINDOW_SIZE: SizeL = SizeL { w: 800, h: 500 };
/// The progress line's tween (DUR_PROGRESS) is over.
const SETTLED_MS: u32 = 300;
/// The folder the paste goes into.
const DOWNLOAD: &str = r"C:\made-up\Download";
const PASTE: OpId = OpId(31);

/// The documents folder, a folder where files may change, with the clipboard commands on.
fn documents(fakes: &Fakes, fmt: Fmt) -> FilesScreen {
    fakes.enumr.queue(&fixtures::wp(ROOT), fixtures::documents());
    let s = fixtures::open(fakes, fmt, ROOT);
    s.shared().paste_live.set(true);
    s.toolbar().force_changes(Some(true));
    s
}

/// Down to the row named `name`.
fn to_row(h: &mut Harness<FilesScreen>, name: &str) {
    h.key("Home");
    for _ in 0..64 {
        let t = &h.screen().tabs().active().table;
        let at = t.focused().and_then(|k| ListModel::row_of(t.model(), k));
        if at.map(|r| ListModel::label(t.model(), r).to_string()).as_deref() == Some(name) {
            return;
        }
        h.key("Down");
    }
}

/// The two reports cut: their rows at half alpha once the focus is back on the first row; Paste is on.
fn cut_rows(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    to_row(h, "report-final-v2.pdf");
    h.key("Shift+Down").key("Ctrl+X").key("Home");
    h.render();
}

/// The clipboard holds no files: Paste is off and its tooltip says why.
fn paste_off(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    h.key("Home");
    h.screen_mut().toolbar_mut().preview_tip(Some(CommandId(Cmd::Paste as u32)));
    h.render();
}

/// A paste of three items into Download, as the window asked for it.
fn asked(fakes: &Fakes, fmt: Fmt) -> FilesScreen {
    let s = documents(fakes, fmt);
    let mut row = OpRow::new(PASTE, OpKind::Copy, 1);
    let download = fixtures::wp(DOWNLOAD);
    row.items = ["notes.txt", "report-final-v3.pdf", "photos-raw.zip"]
        .iter()
        .filter_map(|n| fixtures::wp(ROOT).join(&n.encode_utf16().collect::<Vec<u16>>()).ok())
        .collect();
    (row.count, row.folder) = (3, Some(download));
    s.shared().ops.borrow_mut().insert(row);
    s
}

/// The copy at 62 %: "Copying to Download: 3 items, 62 %".
fn chip(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    fakes.ops.emit(OpsEvent::Evt(OpEvt::Started { op: PASTE, kind: OpKind::Copy, items: 3, bytes: 0 }));
    let progress = OpEvt::Progress { op: PASTE, done: 620, total: 1_000, bps: 0, current: "".into() };
    fakes.ops.emit(OpsEvent::Evt(progress));
    fakes.pump(h, 1);
    h.advance(SETTLED_MS);
    h.render();
}

/// The paste done, its undo on the stack: the flyout open over it with Undo.
fn flyout_done(h: &mut Harness<FilesScreen>, fakes: &Fakes) {
    settle(h, fakes);
    let download = fixtures::wp(DOWNLOAD);
    let entries = ["notes.txt", "report-final-v3.pdf", "photos-raw.zip"]
        .iter()
        .filter_map(|n| {
            let units: Vec<u16> = n.encode_utf16().collect();
            let from = fixtures::wp(ROOT).join(&units).ok()?;
            let to = download.join(&units).ok()?;
            Some(UndoEntry { from, to, size: 1, mtime: 2, dir: false, bin: None })
        })
        .collect();
    let record = UndoRecord { of: PASTE, kind: UndoKind::RecycleCopies, replaced: 0, entries };
    fakes.ops.emit(OpsEvent::Evt(OpEvt::Started { op: PASTE, kind: OpKind::Copy, items: 3, bytes: 0 }));
    fakes.ops.emit(OpsEvent::Undo(record));
    let finished = OpEvt::Finished {
        op: PASTE,
        result: OpResult::Done,
        undo: Some(UndoKind::RecycleCopies),
        replaced: 0,
        items: 3,
        failed: 0,
    };
    fakes.ops.emit(OpsEvent::Evt(finished));
    fakes.pump(h, 1);
    h.key("Ctrl+J");
    h.advance(SETTLED_MS);
    h.render();
}

fn scene(
    name: &'static str,
    cells: Cells,
    build: fn(&Fakes, Fmt) -> FilesScreen,
    script: fn(&mut Harness<FilesScreen>, &Fakes),
) -> Scene {
    Scene { name, size: WINDOW_SIZE, cells, caption: Caption::System, build, script }
}

/// This file's scenes.
pub fn scenes() -> Vec<Scene> {
    vec![
        scene("paste_cut_rows", Cells::Four, documents, cut_rows),
        scene("paste_off_tooltip", Cells::Four, documents, paste_off),
        scene("paste_chip_copying", Cells::Full12, asked, chip),
        scene("paste_flyout_done", Cells::Four, asked, flyout_done),
    ]
}
