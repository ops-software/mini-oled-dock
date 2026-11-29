//! Rename, new folder and a permanent delete through the window's own seam and the real operations host, inside a
//! TempRoot on this PC (never the Recycle Bin): F2 and its undo, Ctrl+Shift+N, Shift+Del with the bar's fresh Enter.
//! The undo of a new folder recycles it, so it runs only in the disposable job; here its record is checked.

mod common;
mod real_window;

use common::temp::TempRoot;
use files_engine::bar;
use files_engine::gate;
use files_engine::listing::WidePath;
use files_engine::ops::undo::plan;
use files_engine::toolmenus;
use oled_trust::frame::files::{OpId, OpKind, UndoKind};
use real_window::{child, window};

fn wp(root: &TempRoot) -> WidePath {
    WidePath::parse(&root.path().to_string_lossy()).unwrap()
}

#[test]
fn rename_through_the_real_host_and_its_undo() {
    let root = TempRoot::new("mut_rename");
    let file = root.file("report-final-v2.pdf", b"made-up bytes");
    let dir = wp(&root);
    let fence = root.path().display().to_string();
    let mut r = window(&root, &dir, &[("report-final-v2.pdf", false)], &fence, true);
    r.h.key("Ctrl+A").key("F2");
    assert!(r.h.screen().tabs().active().table.is_renaming(), "F2 opens the field");
    r.h.type_text("report-final-v3").key("Enter");
    let renamed = root.at("report-final-v3.pdf");
    r.until("the rename", |r| r.idle() && renamed.exists() && !file.exists());
    r.until("the undo record", |r| r.shared.undo.borrow().len() == 1);
    assert_eq!(r.shared.undo.borrow().label(oled_ui::UiLang::EN).as_deref(), Some("Undo Rename"));
    r.h.key("Ctrl+Z");
    r.until("the undo", |r| r.idle() && file.exists() && !renamed.exists());
    assert_eq!(std::fs::read(&file).unwrap(), b"made-up bytes", "the same file, by its old name");
    r.until("the redo entry", |r| r.shared.undo.borrow().redo_len() == 1);
    assert_eq!(r.shared.undo.borrow().redo_label(oled_ui::UiLang::EN).as_deref(), Some("Redo Rename"));
    // Redo renames it again.
    r.h.key("Ctrl+Y");
    r.until("the redo", |r| r.idle() && renamed.exists() && !file.exists());
    r.shared.services.ops.shutdown();
}

#[test]
fn a_name_clash_stays_in_the_field() {
    let root = TempRoot::new("mut_clash");
    root.file("notes.txt", b"one");
    root.file("plan.txt", b"two");
    let dir = wp(&root);
    let fence = root.path().display().to_string();
    let mut r = window(&root, &dir, &[("notes.txt", false), ("plan.txt", false)], &fence, true);
    r.select("notes.txt");
    r.h.key("F2").type_text("plan").key("Enter");
    let t = r.h.screen_mut().tabs_mut().active_mut();
    let f = t.table.rename_field_mut().expect("the field stays open");
    assert_eq!(f.error().map(|e| e.to_string()).as_deref(), Some("There's already an item named plan.txt"));
    assert!(r.shared.ops.borrow().rows().is_empty(), "nothing went to the host");
    assert_eq!(std::fs::read(root.at("plan.txt")).unwrap(), b"two");
}

#[test]
fn new_folder_through_the_real_host_and_its_undo_record() {
    let root = TempRoot::new("mut_new_folder");
    let dir = wp(&root);
    let fence = root.path().display().to_string();
    let mut r = window(&root, &dir, &[], &fence, true);
    let waits = toolmenus::new_folder_why(None, gate::REAL_DATA_MUTATIONS, toolmenus::NEW_FOLDER_LIVE).is_some();
    r.h.key("Ctrl+Shift+N");
    let made = root.at("New folder");
    if waits {
        // Real data on with New folder's own switch off: the notice, nothing made.
        r.h.render();
        assert!(r.h.a11y_dump().contains("Not available in this alpha"), "{}", r.h.a11y_dump());
        assert!(!made.exists());
        return;
    }
    r.until("the new folder", |r| r.idle() && made.is_dir());
    r.until("the undo record", |r| r.shared.undo.borrow().len() == 1);
    let e = r.shared.undo.borrow_mut().pop().expect("the entry");
    assert_eq!((e.kind, e.record.kind), (OpKind::NewFolder, UndoKind::RecycleNewFolder));
    assert_eq!(e.record.entries.len(), 1);
    assert!(files_engine::ops::checks::same_path(&e.record.entries[0].to, &child(&dir, "New folder")));
    // Its undo would recycle the empty folder: planned here, run only on the disposable volumes.
    let p = plan(OpId(99), &e.record);
    assert_eq!(p.len(), 1);
    assert_eq!((p[0].kind, p[0].items.len()), (OpKind::Recycle, 1));
    r.shared.services.ops.shutdown();
}

#[test]
fn a_permanent_delete_through_the_bar_and_a_fresh_enter() {
    let root = TempRoot::new("mut_delete");
    let file = root.file("old-draft.txt", b"made-up bytes");
    let dir = wp(&root);
    let fence = root.path().display().to_string();
    let mut r = window(&root, &dir, &[("old-draft.txt", false)], &fence, true);
    r.h.key("Ctrl+A").key("Shift+Del");
    assert!(bar::bar_of(r.h.screen()).is_asked(), "the bar asks");
    r.h.key("Del").key("Shift+Del");
    r.f.pump(&mut r.h, 1);
    assert!(file.exists() && r.shared.ops.borrow().rows().is_empty(), "nothing before the Enter");
    r.h.key("Enter");
    r.until("the delete", |r| r.idle() && !file.exists());
    assert!(r.shared.undo.borrow().is_empty(), "a permanent delete has no undo");
    r.shared.services.ops.shutdown();
}
