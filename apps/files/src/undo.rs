//! Undo and redo: one stack per process in Shared, shared by every window. An entry is pushed
//! when the helper sends the undo record of an operation this process asked for; Ctrl+Z sends it back through the
//! gate (or hands the Recycle Bin to File Explorer); a successful undo goes on the redo stack, and a new operation
//! clears it. Ctrl+Z stops at the folder on screen: File Explorer's undo reaches a change in any folder without a
//! word, ours undoes nothing out of sight and says what the last change is and where, with a button that undoes it
//! there. Ctrl+Y and Ctrl+Shift+Z stop there too, with a button that does the change again there.

use std::collections::VecDeque;

use oled_trust::frame::files::{Location, OpId, OpKind, UndoKind};
use oled_ui::node::Text;
use oled_ui::{EventCx, Reply, UiLang};

use crate::handoff::{self, Target};
use crate::listing::WidePath;
use crate::ops::checks::same_path;
use crate::ops_client::UndoRecord;
use crate::ops_ui::{self, name_of, MutReq};
use crate::status::{self, Notice, NoticeAct};
use crate::toolbar::place_name;
use crate::tr::{k, t, tf};
use crate::window::FilesScreen;

/// At most this many undo entries; the oldest goes first.
pub const UNDO_CAP: usize = 50;

/// One operation that can be undone (or, on the redo stack, done again).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoEntry {
    pub op: OpId,
    /// The operation's kind (Rename, NewFolder, Recycle): the label's verb.
    pub kind: OpKind,
    pub record: UndoRecord,
}

#[derive(Debug, Default)]
pub struct UndoStack {
    undo: VecDeque<UndoEntry>,
    redo: Vec<UndoEntry>,
}

impl UndoStack {
    pub fn new() -> UndoStack {
        UndoStack::default()
    }

    /// "Undo Rename", "Undo New folder", "Undo Delete" for the newest entry.
    pub fn label(&self, lang: UiLang) -> Option<Text> {
        let e = self.undo.back()?;
        Some(tf(k::FILES_MORE_UNDO, lang, &[("op", &verb(e.kind, lang))]))
    }

    /// label(), with the folder named when the newest entry changes a folder other than `at` ("Undo Rename in docs").
    pub fn label_at(&self, lang: UiLang, at: &Location) -> Option<Text> {
        let e = self.undo.back()?;
        match elsewhere(&e.record, at) {
            Some(dir) => {
                let folder = place_name(&Location::Fs(dir), lang);
                Some(tf(k::FILES_MORE_UNDO_IN, lang, &[("op", &verb(e.kind, lang)), ("folder", &folder)]))
            }
            None => self.label(lang),
        }
    }

    /// The newest entry.
    pub fn top(&self) -> Option<&UndoEntry> {
        self.undo.back()
    }

    /// "Redo Rename", "Redo New folder", "Redo Delete" for the newest entry that can be done again.
    pub fn redo_label(&self, lang: UiLang) -> Option<Text> {
        let e = self.redo.last()?;
        Some(tf(k::FILES_MORE_REDO_OP, lang, &[("op", &verb(e.kind, lang))]))
    }

    /// redo_label(), with the folder named when the newest entry would change a folder other than `at` ("Redo Rename in
    /// docs").
    pub fn redo_label_at(&self, lang: UiLang, at: &Location) -> Option<Text> {
        let e = self.redo.last()?;
        match elsewhere(&e.record, at) {
            Some(dir) => {
                let folder = place_name(&Location::Fs(dir), lang);
                Some(tf(k::FILES_MORE_REDO_IN, lang, &[("op", &verb(e.kind, lang)), ("folder", &folder)]))
            }
            None => self.redo_label(lang),
        }
    }

    /// The newest entry that can be done again.
    pub fn redo_top(&self) -> Option<&UndoEntry> {
        self.redo.last()
    }

    /// A new entry; past the cap the oldest goes.
    pub fn push(&mut self, e: UndoEntry) {
        self.undo.retain(|x| x.op != e.op);
        self.undo.push_back(e);
        while self.undo.len() > UNDO_CAP {
            self.undo.pop_front();
        }
    }

    pub fn pop(&mut self) -> Option<UndoEntry> {
        self.undo.pop_back()
    }

    /// The operation the newest entry undoes.
    pub fn top_op(&self) -> Option<OpId> {
        self.undo.back().map(|e| e.op)
    }

    pub fn len(&self) -> usize {
        self.undo.len()
    }

    pub fn is_empty(&self) -> bool {
        self.undo.is_empty()
    }

    pub fn redo_len(&self) -> usize {
        self.redo.len()
    }

    pub fn push_redo(&mut self, e: UndoEntry) {
        self.redo.push(e);
        if self.redo.len() > UNDO_CAP {
            self.redo.remove(0);
        }
    }

    pub fn pop_redo(&mut self) -> Option<UndoEntry> {
        self.redo.pop()
    }

    pub fn clear_redo(&mut self) {
        self.redo.clear();
    }
}

/// The label's verb: Rename, New folder, Delete (the kit's verb).
pub fn verb(kind: OpKind, lang: UiLang) -> Text {
    match kind {
        OpKind::Rename => t(k::FILES_MENU_RENAME, lang),
        OpKind::NewFolder => t(k::FILES_MENU_NEW_FOLDER, lang),
        OpKind::Copy => t(k::FILES_CMD_COPY, lang),
        OpKind::Move => t(k::FILES_CMD_MOVE, lang),
        _ => lang.kit(oled_ui::strings::k::KIT_VERB_DELETE),
    }
}

/// The folders an undo record changes: where its items are now, where a move's go back to and where a restore's come
/// back; none for a record that names no item (the Recycle Bin's hand-off changes nothing). They are also the folders
/// its redo changes: a rename stays in its folder, a new folder is made where it was, a delete takes the restored
/// items where they came back.
pub fn folders(rec: &UndoRecord) -> Vec<WidePath> {
    let mut out: Vec<WidePath> = Vec::new();
    for e in &rec.entries {
        let at = match rec.kind {
            UndoKind::RestoreRecycled => [e.from.parent(), None],
            UndoKind::MoveBack => [e.to.parent(), e.from.parent()],
            _ => [e.to.parent(), None],
        };
        for p in at.into_iter().flatten() {
            if !out.iter().any(|q| same_path(q, &p)) {
                out.push(p);
            }
        }
    }
    out
}

/// The folder to name when undoing `rec` would change none of the folder `at` shows (a page that is no folder shows
/// none); None when the record's change is here, or names no folder.
pub fn elsewhere(rec: &UndoRecord, at: &Location) -> Option<WidePath> {
    let dirs = folders(rec);
    let here = match at {
        Location::Fs(dir) => dirs.iter().any(|d| same_path(d, dir)),
        _ => false,
    };
    if here {
        return None;
    }
    dirs.into_iter().next()
}

/// Ctrl+Z (and the chip's Undo, the More menu's Undo): the newest entry, when it changes the folder on screen. One that
/// changes another folder is not undone: the notice names it and its folder, with [Undo there] (NoticeAct::Undo).
/// Nothing to undo: the notice says so.
pub fn undo(s: &mut FilesScreen, cx: &mut EventCx) -> Reply {
    let lang = cx.lang();
    let away = {
        let stack = s.shared.undo.borrow();
        let Some(e) = stack.top() else {
            drop(stack);
            status::notice(s, cx, Notice::new(t(k::FILES_OPS_NOTHING_TO_UNDO, lang)));
            return Reply::Relayout;
        };
        elsewhere(&e.record, s.tabs.active().nav.location()).map(|dir| (e.op, e.kind, dir))
    };
    if let Some((op, kind, dir)) = away {
        let folder = place_name(&Location::Fs(dir), lang);
        let text = tf(k::FILES_OPS_UNDO_ELSEWHERE, lang, &[("op", &verb(kind, lang)), ("folder", &folder)]);
        let act = (t(k::FILES_OPS_UNDO_THERE, lang), NoticeAct::Undo(op));
        status::notice(s, cx, Notice { action: Some(act), ..Notice::new(text) });
        return Reply::Relayout;
    }
    undo_top(s, cx)
}

/// [Undo there]: the change the notice named, wherever it is, when it is still the newest; anything else does nothing.
pub fn undo_there(s: &mut FilesScreen, cx: &mut EventCx, op: OpId) -> Reply {
    if s.shared.undo.borrow().top_op() != Some(op) {
        return Reply::None;
    }
    undo_top(s, cx)
}

/// The newest entry. OpenRecycleBin hands the bin to File Explorer (the entry is consumed); any other goes to the
/// helper through the gate (a refusal comes back as its own text); a request that could not be made keeps the entry.
fn undo_top(s: &mut FilesScreen, cx: &mut EventCx) -> Reply {
    let entry = s.shared.undo.borrow_mut().pop();
    let Some(e) = entry else { return Reply::None };
    if e.record.kind == UndoKind::OpenRecycleBin {
        return handoff::hand_off(s, cx, Target::RecycleBin, false);
    }
    if ops_ui::request(s, cx, MutReq::Undo(e.record.clone())).is_none() {
        s.shared.undo.borrow_mut().push(e);
    }
    Reply::Redraw
}

/// Ctrl+Y and Ctrl+Shift+Z: the newest undone change again, when it changes the folder on screen. One that changes
/// another folder is not done again: the notice names it and its folder, with [Redo there] (NoticeAct::Redo). Nothing
/// to redo: nothing.
pub fn redo(s: &mut FilesScreen, cx: &mut EventCx) -> Reply {
    let lang = cx.lang();
    let away = {
        let stack = s.shared.undo.borrow();
        let Some(e) = stack.redo_top() else { return Reply::None };
        elsewhere(&e.record, s.tabs.active().nav.location()).map(|dir| (e.op, e.kind, dir))
    };
    if let Some((op, kind, dir)) = away {
        let folder = place_name(&Location::Fs(dir), lang);
        let text = tf(k::FILES_OPS_REDO_ELSEWHERE, lang, &[("op", &verb(kind, lang)), ("folder", &folder)]);
        let act = (t(k::FILES_OPS_REDO_THERE, lang), NoticeAct::Redo(op));
        status::notice(s, cx, Notice { action: Some(act), ..Notice::new(text) });
        return Reply::Relayout;
    }
    redo_top(s, cx)
}

/// [Redo there]: the change the notice named, wherever it is, when it is still the newest undone one; anything else
/// does nothing.
pub fn redo_there(s: &mut FilesScreen, cx: &mut EventCx, op: OpId) -> Reply {
    if s.shared.undo.borrow().redo_top().map(|e| e.op) != Some(op) {
        return Reply::None;
    }
    redo_top(s, cx)
}

/// The forward operation of the newest redo entry. RenameBack: the rename; RecycleNewFolder: the new folder;
/// RestoreRecycled: the Del flow over the restored items, classified like every recycle, so any No opens the bar and
/// nothing goes permanently without its Enter. Copies and moves are not in this beta.
fn redo_top(s: &mut FilesScreen, cx: &mut EventCx) -> Reply {
    let entry = s.shared.undo.borrow_mut().pop_redo();
    let Some(e) = entry else { return Reply::None };
    let first = e.record.entries.first();
    let req = match e.record.kind {
        UndoKind::RenameBack => first.map(|x| MutReq::Rename { item: x.from.clone(), to: name_of(&x.to) }),
        UndoKind::RecycleNewFolder => {
            first.and_then(|x| Some(MutReq::NewFolder { parent: x.to.parent()?, name: name_of(&x.to) }))
        }
        UndoKind::RestoreRecycled => {
            let items = e.record.entries.iter().map(|x| x.from.clone()).collect();
            s.shared.ops.borrow_mut().mark_redo_next();
            return ops_ui::delete_flow(s, cx, items);
        }
        UndoKind::MoveBack | UndoKind::RecycleCopies | UndoKind::OpenRecycleBin => None,
    };
    let Some(r) = req else { return Reply::None };
    s.shared.ops.borrow_mut().mark_redo_next();
    if ops_ui::request(s, cx, r).is_none() {
        s.shared.ops.borrow_mut().take_redo_next();
        s.shared.undo.borrow_mut().push_redo(e);
    }
    Reply::Redraw
}
