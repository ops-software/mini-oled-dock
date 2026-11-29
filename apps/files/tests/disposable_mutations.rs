//! Rename, new folder, delete and their undo and redo through the window's own seam and the real operations host
//! with the production flags, on the throwaway volumes and share of CI's files-disposable job: the two NTFS volumes
//! with their Recycle Bin values (QUOTA, NUKE), the FAT32 volume and the SMB share. A delete to the bin on NTFS is
//! undone from the bin; on FAT32 and on the share Del opens the bar and nothing goes before its Enter. A name clash
//! stays in the field. The facts of every volume are written to disposable/mutations.json, whatever the outcome.
//! Never on a developer's PC: every test starts with common::disposable().

mod common;
mod real_window;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::temp::TempRoot;
use files_engine::bar;
use files_engine::gate;
use files_engine::listing::WidePath;
use files_engine::ops::classify::Recyclability;
use files_engine::ops_client::{OpsClient, OpsConfig, OpsEvent};
use files_engine::ops_ui::FactsFn;
use files_engine::toolmenus;
use oled_trust::frame::files::{Conflicts, ItemRef, OpEvt, OpId};
use real_window::{child, window, Run};
use serde_json::{json, Value};

const VARS: [&str; 4] = ["FILES_DISP_QUOTA", "FILES_DISP_NUKE", "FILES_DISP_FAT", "FILES_DISP_UNC"];

fn exists(p: &WidePath) -> bool {
    Path::new(&p.to_string_lossy()).exists()
}

/// Waits for `op` of the setup client.
fn finish(c: &OpsClient, op: OpId) {
    let start = Instant::now();
    loop {
        let done = c.drain().into_iter().any(
            |e| matches!(e, OpsEvent::Evt(OpEvt::Finished { op: o, .. } | OpEvt::Refused { op: o, .. }) if o == op),
        );
        if done {
            return;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "the setup operation did not end");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A fresh folder on the volume with two files in it, made through a host of its own (the tests never write outside
/// a TempRoot themselves): the folder and its two files.
fn setup(data: &TempRoot, volume: &str) -> (WidePath, WidePath, WidePath) {
    let src = TempRoot::new("disp_mut_src");
    let notes = WidePath::parse(&src.file("notes.txt", b"made-up notes").to_string_lossy()).unwrap();
    let plan = WidePath::parse(&src.file("plan.txt", b"made-up plan").to_string_lossy()).unwrap();
    let mut env = common::hooks(data).env;
    env.retain(|(k, _)| &**k != "FILES_TEST_ROOT" && &**k != "FILES_DATA_DIR");
    env.push(("FILES_TEST_ROOT".into(), format!("{};{volume}", src.path().display()).into()));
    let hooks = files_engine::host::TestHooks { pipe_tag: Some(common::test_tag()), build_tag: None, env };
    let cfg = OpsConfig { exe: common::files_exe(), data_dir: data.at("setup-data"), owner: 0, test: Some(hooks) };
    let c = OpsClient::new(cfg, Arc::new(|| {}));
    let base = WidePath::parse(volume).unwrap();
    let name = format!("mod-files-mut-{}", common::test_tag());
    finish(&c, c.new_folder(&base, &name).unwrap());
    let dir = child(&base, &name);
    finish(&c, c.copy(&[ItemRef::Path(notes), ItemRef::Path(plan)], &dir, Conflicts::AskSystem).unwrap());
    c.shutdown();
    let (n, p) = (child(&dir, "notes.txt"), child(&dir, "plan.txt"));
    assert!(exists(&n) && exists(&p), "the setup files are on {volume}");
    (dir, n, p)
}

fn open(data: &TempRoot, dir: &WidePath, names: &[&str], volume: &str) -> Run {
    let entries: Vec<(&str, bool)> = names.iter().map(|n| (*n, false)).collect();
    window(data, dir, &entries, volume, false)
}

/// Rename, a clash, undo and redo of the rename, then a new folder: the row of facts.
fn renames(data: &TempRoot, dir: &WidePath, notes: &WidePath, volume: &str) -> Value {
    let mut r = open(data, dir, &["notes.txt", "plan.txt"], volume);
    r.select("notes.txt");
    r.h.key("F2").type_text("plan").key("Enter");
    let clash =
        r.h.screen_mut()
            .tabs_mut()
            .active_mut()
            .table
            .rename_field_mut()
            .and_then(|f| f.error().map(|e| e.to_string()));
    let clash_inline = clash.as_deref() == Some("There's already an item named plan.txt");
    r.h.key("Esc");
    r.select("notes.txt");
    r.h.key("F2").type_text("notes-renamed").key("Enter");
    let renamed = child(dir, "notes-renamed.txt");
    r.until("the rename", |r| r.idle() && exists(&renamed) && !exists(notes));
    r.until("the rename's undo record", |r| r.shared.undo.borrow().len() == 1);
    r.h.key("Ctrl+Z");
    r.until("the rename's undo", |r| r.idle() && exists(notes) && !exists(&renamed));
    r.until("the redo entry", |r| r.shared.undo.borrow().redo_len() == 1);
    r.h.key("Ctrl+Y");
    r.until("the rename's redo", |r| r.idle() && exists(&renamed) && !exists(notes));
    let waits = toolmenus::new_folder_why(None, gate::REAL_DATA_MUTATIONS, toolmenus::NEW_FOLDER_LIVE).is_some();
    let made = child(dir, "New folder");
    let new_folder = if waits {
        r.h.key("Ctrl+Shift+N");
        r.h.render();
        assert!(!exists(&made), "New folder waits for its switch");
        "switch off"
    } else {
        r.h.key("Ctrl+Shift+N");
        r.until("the new folder", |r| r.idle() && exists(&made));
        "made"
    };
    r.shared.services.ops.shutdown();
    assert!(clash_inline, "the clash stays in the field: {clash:?}");
    json!({"clash_inline": clash_inline, "renamed": true, "rename_undone": true, "rename_redone": true, "new_folder": new_folder})
}

/// Del on `plan`: the classifier of the system, or Yes when `recycle` (the bin itself is under test, not the policy).
fn deletes(data: &TempRoot, dir: &WidePath, plan: &WidePath, volume: &str, recycle: bool) -> Value {
    let mut r = open(data, dir, &["plan.txt"], volume);
    if recycle {
        let yes: FactsFn =
            Arc::new(|items: &[(WidePath, u64)]| items.iter().map(|(p, _)| (p.clone(), Recyclability::Yes)).collect());
        r.shared.ops.borrow_mut().set_facts(yes);
    }
    r.h.key("Ctrl+A").key("Del");
    r.until("the classification", |r| !bar::bar_of(r.h.screen()).is_pending());
    if bar::bar_of(r.h.screen()).is_open() {
        assert_eq!(bar::bar_of(r.h.screen()).permanent(), std::slice::from_ref(plan));
        r.h.key("Del");
        r.f.pump(&mut r.h, 1);
        std::thread::sleep(Duration::from_millis(500));
        r.f.pump(&mut r.h, 1);
        let kept = exists(plan);
        r.h.key("Enter");
        r.until("the permanent delete", |r| r.idle() && !exists(plan));
        r.shared.services.ops.shutdown();
        assert!(kept, "nothing goes before the bar's Enter");
        return json!({"del": "bar", "kept_until_enter": kept, "deleted_after_enter": true});
    }
    r.until("the recycle", |r| r.idle() && !exists(plan));
    r.until("the recycle's undo record", |r| r.shared.undo.borrow().len() == 1);
    r.h.key("Ctrl+Z");
    r.until("the restore", |r| r.idle() && exists(plan));
    r.until("the redo entry", |r| r.shared.undo.borrow().redo_len() == 1);
    r.h.key("Ctrl+Y");
    r.until("the redo's classification", |r| !bar::bar_of(r.h.screen()).is_pending());
    let redo = if bar::bar_of(r.h.screen()).is_open() {
        r.h.key("Esc");
        "bar"
    } else {
        r.until("the redo's recycle", |r| r.idle() && !exists(plan));
        "recycled"
    };
    r.shared.services.ops.shutdown();
    json!({"del": "recycled", "restored": true, "redo": redo})
}

#[test]
#[ignore = "disposable: CI files-disposable job only"]
fn disposable_mutations_on_the_volumes() {
    common::disposable();
    let data = TempRoot::new("disp_mutations");
    let mut record = serde_json::Map::new();
    let mut failed = Vec::new();
    for var in VARS {
        let volume = std::env::var(var).unwrap_or_else(|_| panic!("{var} is set by files-disposable.ps1 -Setup"));
        let (dir, notes, plan) = setup(&data, &volume);
        if !gate::REAL_DATA_MUTATIONS {
            // The real-data switch is off in this build: the window refuses with the not-available notice and the
            // files stay as they are.
            let mut r = open(&data, &dir, &["notes.txt", "plan.txt"], &volume);
            r.h.key("Ctrl+A").key("Shift+Del").key("Enter");
            r.h.render();
            let notice = r.h.a11y_dump().contains("Not available in this alpha");
            r.shared.services.ops.shutdown();
            record
                .insert(var.into(), json!({"gate": "off", "notice": notice, "kept": exists(&notes) && exists(&plan)}));
            continue;
        }
        let row = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let mut row = renames(&data, &dir, &notes, &volume);
            let recycle = var == "FILES_DISP_QUOTA";
            let del = deletes(&data, &dir, &plan, &volume, recycle);
            if let (Some(a), Value::Object(b)) = (row.as_object_mut(), del) {
                a.extend(b);
            }
            row
        }));
        match row {
            Ok(row) => {
                println!("mutations {var}: {row}");
                record.insert(var.into(), row);
            }
            Err(e) => {
                let why =
                    e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string()));
                record.insert(var.into(), json!({"failed": why}));
                failed.push(var);
            }
        }
    }
    // The record is written whatever the outcome, so a failing volume still leaves the facts of every other one.
    let path = common::temp::artifact("disposable/mutations.json", Value::Object(record).to_string().as_bytes());
    println!("mutations record: {}", path.display());
    assert!(failed.is_empty(), "failed on {failed:?}: see {}", path.display());
}
