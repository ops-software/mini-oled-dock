//! Copy, Cut and Paste through the window's own seam and the real operations host, inside TempRoots on this PC: the
//! clipboard is the Harness's FakeClipboard (no test writes the system clipboard) and nothing goes to the Recycle Bin
//! (the undo of a copy recycles its copies, so here its record and plan are checked; the disposable job runs it). A
//! copy and a move between folders, the move's undo, a copy into the items' own folder named by the shell, the
//! conflict policies of the host, and every refusal of the window, which reaches no host.

mod common;
mod ops_util;
mod real_window;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::temp::TempRoot;
use files_engine::fakes;
use files_engine::ops::checks::same_path;
use files_engine::ops::undo::plan;
use files_engine::ops_client::{OpsClient, OpsConfig, OpsEvent};
use oled_trust::frame::files::{Conflicts, ItemRef, Location, OpEvt, OpId, OpKind, OpResult, UndoKind};
use oled_ui::model::{CellOut, ColId, ListModel, TableModel};
use oled_ui::{DropEffect, UiLang};
use ops_util::wp;
use real_window::{window, Run};

/// The files of a folder, by name, sorted.
fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|it| it.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    v.sort();
    v
}

/// Waits for `op` of a client; every event of the wait.
fn finish(c: &OpsClient, op: OpId) -> Vec<OpsEvent> {
    let start = Instant::now();
    let mut all = Vec::new();
    loop {
        let evs = c.drain();
        let done = evs.iter().any(|e| matches!(e, OpsEvent::Evt(OpEvt::Finished { op: o, .. }) if *o == op));
        all.extend(evs);
        if done {
            return all;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "no Finished within 60 s: {all:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn client(root: &TempRoot) -> OpsClient {
    let hooks = common::hooks(root);
    let cfg = OpsConfig { exe: common::files_exe(), data_dir: root.at("data"), owner: 0, test: Some(hooks) };
    OpsClient::new(cfg, Arc::new(|| {}))
}

/// A window over `dir` with the real host fenced to the root, the clipboard commands on (whatever the build's switch).
fn open(root: &TempRoot, dir: &Path, entries: &[(&str, bool)]) -> Run {
    let fence = root.path().display().to_string();
    let mut r = window(root, &wp(dir), entries, &fence, true);
    r.shared.paste_live.set(true);
    r.h.key("Home");
    r.h.render();
    r
}

/// Files placed on the (fake) clipboard the way another program puts them: the list, its effect, a new sequence number.
fn place(r: &mut Run, paths: &[PathBuf], effect: DropEffect) {
    let c = r.h.clipboard();
    (c.files, c.paths, c.effect, c.seq) = (true, paths.to_vec(), effect, c.seq + 1);
}

/// The row named `name` draws as cut.
fn cut_drawn(r: &Run, name: &str) -> bool {
    let m = r.h.screen().tabs().active().table.model();
    let row = (0..ListModel::len(m)).find(|&i| ListModel::label(m, i) == name).expect("the row");
    let mut out = CellOut::default();
    m.cell(row, ColId(0), &mut out);
    out.cut
}

fn bytes(p: PathBuf) -> Vec<u8> {
    std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
}

/// A copy into the items' own folder is never a name clash: the shell names the copy as File Explorer does (the host
/// asks for it with FOF_RENAMEONCOLLISION, so no question can come), the original stays as it was.
#[test]
fn a_copy_into_its_own_folder_is_named_by_the_shell() {
    let root = TempRoot::new("paste_own_folder");
    let a = root.file("src/plan.txt", b"made-up plan");
    let c = client(&root);
    let op = c.copy(&[ItemRef::Path(wp(&a))], &wp(&root.at("src")), Conflicts::AskSystem).unwrap();
    let evs = finish(&c, op);
    c.shutdown();
    let got = names(&root.at("src"));
    assert!(evs.iter().any(|e| matches!(e, OpsEvent::Evt(OpEvt::Finished { result: OpResult::Done, .. }))), "{evs:?}");
    assert_eq!(bytes(a), b"made-up plan", "the original is untouched");
    assert_eq!(got.len(), 2, "the original and one copy: {got:?}");
    let copy = got.iter().find(|n| n.as_str() != "plan.txt").expect("the copy");
    assert!(copy.starts_with("plan - ") && copy.ends_with(".txt"), "named as File Explorer names it: {copy}");
    assert_eq!(bytes(root.at(&format!("src/{copy}"))), b"made-up plan");
    // Its undo would recycle the copy, never the original.
    let rec = evs.iter().find_map(|e| if let OpsEvent::Undo(r) = e { Some(r.clone()) } else { None }).expect("record");
    let p = plan(OpId(99), &rec);
    assert!(p.iter().all(|c| c.kind == OpKind::Recycle), "{p:?}");
    let items: Vec<_> = p.iter().flat_map(|c| c.items.clone()).collect();
    assert_eq!(items.len(), 1);
    assert!(same_path(&items[0], &wp(&root.at(&format!("src/{copy}")))), "{items:?}");
}

/// Ctrl+C and Ctrl+V in the same folder through the window: the shell's copy beside the original.
#[test]
fn copy_and_paste_in_the_same_folder_through_the_window() {
    let root = TempRoot::new("paste_same_window");
    root.file("src/notes.txt", b"made-up notes");
    let src = root.at("src");
    let mut r = open(&root, &src, &[("notes.txt", false)]);
    r.select("notes.txt");
    r.h.key("Ctrl+C");
    assert_eq!(r.h.clipboard().paths, [src.join("notes.txt")]);
    assert_eq!(r.h.clipboard().effect, DropEffect::Copy);
    r.h.key("Ctrl+V");
    r.until("the copy", |r| r.idle() && names(&src).len() == 2);
    let got = names(&src);
    let copy = got.iter().find(|n| n.as_str() != "notes.txt").expect("the copy");
    assert!(copy.starts_with("notes - ") && copy.ends_with(".txt"), "{got:?}");
    assert_eq!(bytes(src.join(copy)), b"made-up notes");
    assert_eq!(bytes(src.join("notes.txt")), b"made-up notes");
    assert!(r.h.clipboard().files, "a copy leaves the clipboard as it was");
    r.shared.services.ops.shutdown();
}

/// Files another program copied, pasted into the open folder: copies with their bytes, the sources kept; the undo
/// entry is the copy's (its undo recycles the copies: planned here, run only in the disposable job).
#[test]
fn paste_copies_between_folders_through_the_real_host() {
    let root = TempRoot::new("paste_copy");
    let notes = root.file("src/notes.txt", b"made-up notes");
    let plan_pdf = root.file("src/plan.pdf", b"made-up plan");
    root.file("src/sub/inner.txt", b"made-up inner");
    let dst = root.dir("Download");
    let mut r = open(&root, &dst, &[]);
    place(&mut r, &[notes.clone(), plan_pdf.clone(), root.at("src/sub")], DropEffect::Copy);
    r.h.key("Ctrl+V");
    let done =
        |r: &Run| r.idle() && root.at("Download/sub/inner.txt").exists() && root.at("Download/plan.pdf").exists();
    r.until("the copy", done);
    assert_eq!(bytes(root.at("Download/notes.txt")), b"made-up notes");
    assert_eq!(bytes(root.at("Download/plan.pdf")), b"made-up plan");
    assert_eq!(bytes(root.at("Download/sub/inner.txt")), b"made-up inner");
    assert!(notes.exists() && plan_pdf.exists() && root.at("src/sub/inner.txt").exists(), "the sources stay");
    r.until("the undo record", |r| r.shared.undo.borrow().len() == 1);
    assert_eq!(r.shared.undo.borrow().label(UiLang::EN).as_deref(), Some("Undo Copy"));
    let e = r.shared.undo.borrow_mut().pop().expect("the entry");
    assert_eq!((e.kind, e.record.kind), (OpKind::Copy, UndoKind::RecycleCopies));
    let p = plan(OpId(99), &e.record);
    let items: Vec<_> = p.iter().flat_map(|c| c.items.clone()).collect();
    assert!(p.iter().all(|c| c.kind == OpKind::Recycle) && items.len() == 3, "{p:?}");
    let in_download = |i: &files_engine::listing::WidePath| i.parent().is_some_and(|d| same_path(&d, &wp(&dst)));
    assert!(items.iter().all(in_download), "only the copies: {items:?}");
    assert!(r.h.clipboard().files, "a copy leaves the clipboard as it was");
    r.shared.services.ops.shutdown();
}

/// Ctrl+X draws the items cut; Ctrl+V in another folder moves them, empties the clipboard and ends the cut; Ctrl+Z
/// moves them back with their bytes.
#[test]
fn cut_and_paste_moves_and_its_undo_moves_back() {
    let root = TempRoot::new("paste_move");
    root.file("src/notes.txt", b"made-up notes");
    root.file("src/plan.txt", b"made-up plan");
    let archive = root.dir("src/Archive");
    let src = root.at("src");
    let mut r = open(&root, &src, &[("Archive", true), ("notes.txt", false), ("plan.txt", false)]);
    r.select("notes.txt");
    r.h.key("Shift+Down").key("Ctrl+X");
    r.h.render();
    assert_eq!(r.h.clipboard().paths, [src.join("notes.txt"), src.join("plan.txt")]);
    assert_eq!(r.h.clipboard().effect, DropEffect::Move);
    assert!(cut_drawn(&r, "notes.txt") && cut_drawn(&r, "plan.txt") && !cut_drawn(&r, "Archive"));
    r.f.enumr.queue(&wp(&archive), fakes::listing(&[]));
    r.select("Archive");
    r.h.key("Enter");
    r.until("the folder", |r| *r.h.screen().tabs().active().nav.location() == Location::Fs(wp(&archive)));
    r.h.key("Ctrl+V");
    let moved = |r: &Run| r.idle() && names(&archive).len() == 2 && !src.join("notes.txt").exists();
    r.until("the move", moved);
    assert_eq!(bytes(archive.join("notes.txt")), b"made-up notes");
    assert_eq!(bytes(archive.join("plan.txt")), b"made-up plan");
    let start = Instant::now();
    while r.h.clipboard().files {
        assert!(start.elapsed() < Duration::from_secs(60), "the clipboard was not emptied");
        r.f.pump(&mut r.h, 1);
        r.h.render();
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(r.shared.clip.borrow().cut().is_none(), "the cut ended");
    r.until("the undo record", |r| r.shared.undo.borrow().len() == 1);
    assert_eq!(r.shared.undo.borrow().label(UiLang::EN).as_deref(), Some("Undo Move"));
    r.h.key("Ctrl+Z");
    r.until("the move back", |r| r.idle() && src.join("notes.txt").exists() && names(&archive).is_empty());
    assert_eq!(bytes(src.join("notes.txt")), b"made-up notes");
    assert_eq!(bytes(src.join("plan.txt")), b"made-up plan");
    assert_eq!(r.shared.undo.borrow().redo_len(), 0, "a move is not done again by Redo");
    r.shared.services.ops.shutdown();
}

/// What the window refuses never reaches a host: a folder into itself or into a folder inside it, the same item twice,
/// a path that is not a file-system path; a cut pasted into its own folder changes nothing.
#[test]
fn every_refusal_reaches_no_host() {
    let root = TempRoot::new("paste_refusals");
    let dst = root.dir("Download");
    let inner = root.dir("Download/inner");
    let notes = root.file("Download/notes.txt", b"made-up notes");
    let other = root.file("src/plan.txt", b"made-up plan");
    let mut r = open(&root, &dst, &[("inner", true), ("notes.txt", false)]);
    let cases: [(Vec<PathBuf>, DropEffect, &str); 5] = [
        (vec![dst.clone()], DropEffect::Copy, "Can't paste Download: the destination is inside it"),
        (vec![root.path().to_path_buf()], DropEffect::Move, "the destination is inside it"),
        (vec![other.clone(), other.clone()], DropEffect::Copy, "Can't paste: plan.txt is on the clipboard twice"),
        (vec![PathBuf::from("plan.txt")], DropEffect::Copy, "These items can't be pasted here: use File Explorer"),
        (vec![notes.clone()], DropEffect::Move, ""),
    ];
    for (paths, effect, says) in cases {
        place(&mut r, &paths, effect);
        r.h.key("Ctrl+V");
        r.h.render();
        let dump = r.h.a11y_dump();
        assert!(says.is_empty() || dump.contains(says), "{paths:?}: {dump}");
        assert!(r.shared.ops.borrow().rows().is_empty(), "{paths:?}: nothing was asked");
    }
    assert_eq!(r.shared.services.ops.host_pid(), None, "no host was ever started");
    assert_eq!(names(&dst), ["inner", "notes.txt"]);
    assert!(names(&inner).is_empty() && other.exists());
}

/// The host's own conflict policies, which no question can come from: Replace all takes the source's bytes, Skip all
/// leaves the destination as it was. (Windows' own dialog, the window's policy, runs only in the disposable job.)
#[test]
fn the_conflict_policies_of_the_host() {
    let root = TempRoot::new("paste_policies");
    let a = root.file("src/notes.txt", b"new notes");
    let dst = root.dir("dst");
    root.file("dst/notes.txt", b"old notes");
    let c = client(&root);
    let op = c.copy(&[ItemRef::Path(wp(&a))], &wp(&dst), Conflicts::SkipAll).unwrap();
    finish(&c, op);
    assert_eq!(bytes(dst.join("notes.txt")), b"old notes", "skipped");
    let op = c.copy(&[ItemRef::Path(wp(&a))], &wp(&dst), Conflicts::ReplaceAll).unwrap();
    let evs = finish(&c, op);
    assert_eq!(bytes(dst.join("notes.txt")), b"new notes", "replaced");
    let replaced = evs.iter().find_map(|e| match e {
        OpsEvent::Evt(OpEvt::Finished { replaced, .. }) => Some(*replaced),
        _ => None,
    });
    assert_eq!(replaced, Some(1), "the undo knows it replaced one");
    assert_eq!(names(&dst), ["notes.txt"]);
    c.shutdown();
}
