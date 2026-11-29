//! Undo (OP4): the check against the disk and the inverse operations, through the runner inside a TempRoot (plain).

mod common;
mod ops_util;

use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::sync::{Arc, Mutex};

use common::temp::{fence, fnv1a64, TempRoot};
use files_engine::ops::binrec::{bin_record, forget_record, Forgot};
use files_engine::ops::consts::CHUNK_ITEMS;
use files_engine::ops::journal::{journal_rel, parse, PathRepr, Pre, St};
use files_engine::ops::runner::{run, JournalCtx, RunEnd, Work};
use files_engine::ops::sink::{attrs, landing, short_form, Landing};
use files_engine::ops::undo::{check, plan, OsFs};
use files_engine::ops_client::UndoRecord;
use oled_trust::frame::files::{
    ChangeKind, Conflicts, OpEvt, OpId, OpKind, OpResult, Refusal, UndoEntry, UndoKind, WidePath,
};
use ops_util::*;
use windows::core::HRESULT;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{ReOpenFile, FILE_FLAGS_AND_ATTRIBUTES, FILE_GENERIC_READ, FILE_SHARE_READ};

#[test]
fn check_refuses_replaced() {
    let e = UndoEntry {
        from: wp(std::path::Path::new("C:\\a\\x")),
        to: wp(std::path::Path::new("C:\\b\\x")),
        size: 1,
        mtime: 1,
        dir: false,
        bin: None,
    };
    let rec = UndoRecord { of: OpId(1), kind: UndoKind::RecycleCopies, replaced: 2, entries: vec![e] };
    assert_eq!(check(&rec, &OsFs), Err((Refusal::Replaced, "2".into())), "n items replaced older files");
}

#[test]
fn check_refuses_changed() {
    let root = TempRoot::new("undo_changed");
    let items = vec![wp(&root.file("src/a.txt", b"a")), wp(&root.file("src/b.txt", b"b"))];
    let (_, evs) = run_in(20, job(OpKind::Copy, items, Some(wp(&root.dir("dst"))), Conflicts::AskSystem), &[&root]);
    let rec = record(20, &evs);
    assert_eq!(rec.kind, UndoKind::RecycleCopies);
    assert_eq!(rec.entries.len(), 2);
    assert_eq!(check(&rec, &OsFs), Ok(UndoKind::RecycleCopies), "unchanged copies can be undone");
    root.touch("dst/b.txt", 130_000_000_000_000_000);
    assert_eq!(check(&rec, &OsFs), Err((Refusal::Changed, "b.txt".into())));
    root.remove("dst/b.txt");
    assert_eq!(check(&rec, &OsFs), Err((Refusal::Changed, "b.txt".into())), "a missing copy");
}

#[test]
fn check_refuses_nonempty_folder() {
    let root = TempRoot::new("undo_nonempty");
    let w = Work::Staged(files_engine::ops::runner::OpJob {
        kind: OpKind::NewFolder,
        dest: Some(wp(root.path())),
        name: Some("New folder".into()),
        conflicts: Conflicts::AskSystem,
        staged: files_engine::ops::journal::StagedItems::from_vec(Vec::new()),
    });
    let (_, evs) = run_in(21, w, &[&root]);
    let rec = record(21, &evs);
    assert_eq!(rec.kind, UndoKind::RecycleNewFolder);
    assert_eq!(check(&rec, &OsFs), Ok(UndoKind::RecycleNewFolder));
    root.file("New folder/inside.txt", b"user data");
    assert_eq!(check(&rec, &OsFs), Err((Refusal::NotEmpty, "New folder".into())));
}

#[test]
fn undo_rename_back() {
    let root = TempRoot::new("undo_rename");
    let a = wp(&root.file("a.txt", b"a"));
    let (_, evs) = run_in(22, rename_job(a, "b.txt"), &[&root]);
    let rec = record(22, &evs);
    assert_eq!(rec.kind, UndoKind::RenameBack);
    assert_eq!(check(&rec, &OsFs), Ok(UndoKind::RenameBack));
    let p = plan(OpId(23), &rec);
    assert!(p.iter().all(|c| c.kind == OpKind::Rename));
    let (end, evs) = run_plan(23, p, &[&root]);
    assert_eq!(end.result, OpResult::Done, "{evs:?}");
    assert!(root.at("a.txt").exists() && !root.at("b.txt").exists());
    assert_eq!(root.hash("a.txt"), common::temp::fnv1a64(b"a"));
    assert_eq!(changed(&evs, ChangeKind::Renamed), 1);
    assert_eq!(finished_undo(&evs), None, "an undo is not undone");
}

#[test]
fn undo_move_back() {
    let root = TempRoot::new("undo_move");
    root.file("src/sub/b.txt", b"b");
    let items = vec![wp(&root.file("src/a.txt", b"a")), wp(&root.at("src/sub"))];
    let before = root.hash_tree("src");
    let (_, evs) = run_in(24, job(OpKind::Move, items, Some(wp(&root.dir("dst"))), Conflicts::AskSystem), &[&root]);
    assert_eq!(result(&evs), OpResult::Done, "{evs:?}");
    assert!(!root.at("src/a.txt").exists());
    let rec = record(24, &evs);
    assert_eq!(rec.kind, UndoKind::MoveBack);
    assert_eq!(check(&rec, &OsFs), Ok(UndoKind::MoveBack));
    let p = plan(OpId(25), &rec);
    assert!(
        p.iter().all(|c| c.kind == OpKind::Move && c.conflicts == Conflicts::AskSystem),
        "nothing is overwritten silently"
    );
    let (end, evs) = run_plan(25, p, &[&root]);
    assert_eq!(end.result, OpResult::Done, "{evs:?}");
    assert_eq!(root.hash_tree("src"), before, "every item is back with its bytes");
    assert_eq!(changed(&evs, ChangeKind::Moved), 2);
}

#[test]
fn plan_never_deletes_permanently() {
    let path = |s: &str| WidePath::parse(s).unwrap();
    let total = 2 * CHUNK_ITEMS + 22;
    let entries: Vec<UndoEntry> = (0..total)
        .map(|i| UndoEntry {
            from: path(&format!("C:\\src{}\\f{i}", i % 3)),
            to: path(&format!("C:\\dst\\f{i}")),
            size: 1,
            mtime: 2,
            dir: false,
            bin: Some(path(&format!("C:\\$Recycle.Bin\\S-1-5-21-1\\$R{i}"))),
        })
        .collect();
    for kind in [
        UndoKind::RenameBack,
        UndoKind::MoveBack,
        UndoKind::RecycleCopies,
        UndoKind::RecycleNewFolder,
        UndoKind::RestoreRecycled,
        UndoKind::OpenRecycleBin,
    ] {
        let rec = UndoRecord { of: OpId(1), kind, replaced: 0, entries: entries.clone() };
        let p = plan(OpId(2), &rec);
        assert!(p.iter().all(|c| c.kind != OpKind::DeletePermanent), "{kind:?}");
        assert!(p.iter().all(|c| c.items.len() <= CHUNK_ITEMS && c.op == OpId(2)), "{kind:?}: chunks of CHUNK_ITEMS");
        let n: usize = p.iter().map(|c| c.items.len()).sum();
        assert_eq!(n, if kind == UndoKind::OpenRecycleBin { 0 } else { total }, "{kind:?}");
        match kind {
            UndoKind::RecycleCopies | UndoKind::RecycleNewFolder => {
                assert!(p.iter().all(|c| c.kind == OpKind::Recycle))
            }
            UndoKind::MoveBack | UndoKind::RestoreRecycled => {
                assert!(p.iter().all(|c| c.kind == OpKind::Move && c.names.len() == c.items.len()));
                assert_eq!(
                    p.iter().filter_map(|c| c.dest.clone()).collect::<std::collections::HashSet<_>>().len(),
                    3,
                    "one destination per parent"
                );
            }
            UndoKind::RenameBack => assert!(p.iter().all(|c| c.kind == OpKind::Rename)),
            UndoKind::OpenRecycleBin => {}
        }
    }
    // A restore reads the bin first: an item that is no longer there refuses it.
    let root = TempRoot::new("undo_plan_gone");
    let gone = UndoEntry { bin: Some(wp(&root.at("$R0"))), ..entries[0].clone() };
    let rec = UndoRecord { of: OpId(1), kind: UndoKind::RestoreRecycled, replaced: 0, entries: vec![gone] };
    assert_eq!(check(&rec, &OsFs), Err((Refusal::Changed, "f0".into())), "RESTORE_FROM_BIN is true");
}

// ---- a restore and the bin's $I records (a fake bin folder inside the TempRoot, never the real Recycle Bin) ------

/// The user folder of a made-up account in every fake bin.
const SID: &str = "S-1-5-21-1000-2000-3000-1001";

/// An $I record as Windows 10 and later write it (version 2): the size, the deletion time, then the count of units of
/// the original path (its NUL included) and the units.
fn record_v2(original: &Path, size: u64) -> Vec<u8> {
    let units: Vec<u16> = original.as_os_str().encode_wide().chain([0]).collect();
    let mut b = Vec::new();
    b.extend(2u64.to_le_bytes());
    b.extend(size.to_le_bytes());
    b.extend(134_080_000_000_000_000i64.to_le_bytes());
    b.extend((units.len() as u32).to_le_bytes());
    units.iter().for_each(|u| b.extend(u.to_le_bytes()));
    b
}

/// An item recycled from `original` into the fake bin of the volume folder `vol`: $R<id> holds `bytes`, $I<id> names
/// `original`. Their paths relative to the root.
fn binned(root: &TempRoot, vol: &str, id: &str, original: &str, bytes: &[u8]) -> (String, String) {
    let dir = format!("{vol}/$Recycle.Bin/{SID}");
    let (r, i) = (format!("{dir}/$R{id}"), format!("{dir}/$I{id}"));
    root.file(&r, bytes);
    root.file(&i, &record_v2(&root.at(original), bytes.len() as u64));
    (r, i)
}

/// The undo record of the recycle of binned items (each its $R and its original path), checked as the host checks it.
fn restore_record(root: &TempRoot, op: u32, items: &[(&str, &str)]) -> UndoRecord {
    let entries = items
        .iter()
        .map(|(bin, original)| {
            let bin = wp(&root.at(bin));
            let (size, mtime, dir) = attrs(&bin).expect("the binned item exists");
            UndoEntry { from: wp(&root.at(original)), to: bin.clone(), size, mtime, dir, bin: Some(bin) }
        })
        .collect();
    let rec = UndoRecord { of: OpId(op), kind: UndoKind::RestoreRecycled, replaced: 0, entries };
    assert_eq!(check(&rec, &OsFs), Ok(UndoKind::RestoreRecycled), "the host checks before it plans");
    rec
}

/// Restores binned items (each its $R and its original path) as the undo of their recycle does, through the runner.
fn restore(root: &TempRoot, op: u32, items: &[(&str, &str)]) -> (RunEnd, Vec<OpEvt>) {
    run_plan(op + 1, plan(OpId(op + 1), &restore_record(root, op, items)), &[root])
}

/// The file `rel` exists and its bytes hash to `h`.
fn holds(root: &TempRoot, rel: &str, h: u64) -> bool {
    root.at(rel).is_file() && root.hash(rel) == h
}

#[test]
fn restore_removes_its_own_record_only() {
    // Two items recycled from the same path: each $R pairs with the $I of its own id, so the restore of one leaves the
    // other's record alone although both name the same original.
    let root = TempRoot::new("undo_bin_own");
    root.dir("vol/docs");
    let (ra, ia) = binned(&root, "vol", "AB12CD.txt", "vol/docs/a.txt", b"first");
    let (rb, ib) = binned(&root, "vol", "EF34GH.txt", "vol/docs/a.txt", b"second");
    let other = (root.hash(&rb), root.hash(&ib));
    let (end, evs) = restore(&root, 40, &[(&ra, "vol/docs/a.txt")]);
    assert_eq!((end.result, end.items, end.failed), (OpResult::Done, 1, 0), "{evs:?}");
    assert_eq!(root.hash("vol/docs/a.txt"), fnv1a64(b"first"));
    assert!(!root.at(&ra).exists() && !root.at(&ia).exists(), "the item and its record left the bin");
    assert_eq!((root.hash(&rb), root.hash(&ib)), other, "the other item and its record are untouched");
}

#[test]
fn restore_keeps_records_that_are_not_its_own() {
    // A record of the paired name that names another path, and one that is no record at all, stay as they are.
    let root = TempRoot::new("undo_bin_other");
    root.dir("vol/docs");
    let (rc, ic) = binned(&root, "vol", "CC0001.txt", "vol/elsewhere/c.txt", b"c");
    let (re, ie) = binned(&root, "vol", "EE0002.txt", "vol/docs/e.txt", b"e");
    root.write(&ie, b"not a record of any version");
    let before = (root.hash(&ic), root.hash(&ie));
    let (end, evs) = restore(&root, 42, &[(&rc, "vol/docs/c.txt"), (&re, "vol/docs/e.txt")]);
    assert_eq!((end.result, end.items, end.failed), (OpResult::Done, 2, 0), "{evs:?}");
    assert!(root.at("vol/docs/c.txt").exists() && root.at("vol/docs/e.txt").exists());
    assert_eq!((root.hash(&ic), root.hash(&ie)), before);
    // An item still in the bin keeps its record, even one that names where it is asked about.
    let (rf, i_f) = binned(&root, "vol", "FF0003.txt", "vol/docs/f.txt", b"f");
    let kept = root.hash(&i_f);
    let bin = wp(&root.at(&rf));
    let rec = bin_record(&bin).expect("an $R item of a bin folder");
    let restored = [wp(&root.at("vol/docs/f.txt"))];
    assert_eq!(forget_record(&bin, &rec, &restored, &|_: &WidePath| panic!("not proven")), Forgot::Kept);
    assert_eq!(root.hash(&i_f), kept);
}

#[test]
fn restore_keeps_a_record_that_is_a_folder_or_a_link() {
    // The record is opened as itself, whatever it is, and the guard reads its handle's attributes: a folder, a junction
    // and a file symbolic link stay. Opened through, the link would reach a record that names the restored path.
    let root = TempRoot::new("undo_bin_links");
    root.dir("vol/docs");
    root.file("vol/target/keep.txt", b"keep");
    let (rg, ig) = binned(&root, "vol", "GG0004.txt", "vol/docs/g.txt", b"g");
    let (rh, ih) = binned(&root, "vol", "HH0005.txt", "vol/docs/h.txt", b"h");
    let (rl, il) = binned(&root, "vol", "LL0008.txt", "vol/docs/l.txt", b"l");
    root.remove(&ig);
    root.file(&format!("{ig}/inside.txt"), b"inside");
    root.remove(&ih);
    root.junction(&ih, &root.at("vol/target"));
    let real = root.file("vol/records/l.rec", &record_v2(&root.at("vol/docs/l.txt"), 1));
    root.remove(&il);
    let linked = root.file_symlink(&il, &real);
    let mut items = vec![(rg.as_str(), "vol/docs/g.txt"), (rh.as_str(), "vol/docs/h.txt")];
    if linked {
        items.push((rl.as_str(), "vol/docs/l.txt"));
    } else {
        eprintln!("skip: the file symbolic link case (this user may not create one)");
    }
    let (target, record) = (root.hash_tree("vol/target"), root.hash("vol/records/l.rec"));
    let (end, evs) = restore(&root, 44, &items);
    assert_eq!((end.result, end.items, end.failed), (OpResult::Done, items.len() as u32, 0), "{evs:?}");
    assert_eq!(root.hash(&format!("{ig}/inside.txt")), fnv1a64(b"inside"), "a folder $I stays");
    assert!(root.at(&ih).exists(), "a junction $I stays");
    assert_eq!(root.hash_tree("vol/target"), target, "and its target is untouched");
    if linked {
        assert_eq!(root.hash("vol/docs/l.txt"), fnv1a64(b"l"), "the item is back");
        let link = std::fs::symlink_metadata(root.at(&il));
        assert!(link.is_ok_and(|m| m.file_type().is_symlink()), "a file link $I is never removed");
        assert_eq!(root.hash("vol/records/l.rec"), record, "nor the record it points to");
    }
}

#[test]
fn restore_from_the_bin_of_another_volume() {
    // Every volume has its own bin: the restore takes the record beside its item, never the one of the same id in
    // another volume's bin, even when that one names the same path.
    let root = TempRoot::new("undo_bin_volumes");
    root.dir("d/docs");
    let (rc, ic) = binned(&root, "c", "JJ0006.txt", "d/docs/j.txt", b"c");
    let (rd, id) = binned(&root, "d", "JJ0006.txt", "d/docs/j.txt", b"d");
    let other = (root.hash(&rc), root.hash(&ic));
    let (end, evs) = restore(&root, 46, &[(&rd, "d/docs/j.txt")]);
    assert_eq!((end.result, end.items, end.failed), (OpResult::Done, 1, 0), "{evs:?}");
    assert_eq!(root.hash("d/docs/j.txt"), fnv1a64(b"d"));
    assert!(!root.at(&id).exists(), "its own record is gone");
    assert_eq!((root.hash(&rc), root.hash(&ic)), other, "the other volume's bin is untouched");
}

#[test]
fn restore_succeeds_when_its_record_cannot_be_removed() {
    let root = TempRoot::new("undo_bin_stuck");
    root.dir("vol/docs");
    let (rk, ik) = binned(&root, "vol", "KK0007.txt", "vol/docs/k.txt", b"k");
    // Another program has the record open and does not share its deletion.
    let opened = std::fs::File::open(root.at(&ik)).unwrap();
    // SAFETY: the live handle just opened; the new one is closed below.
    let held = unsafe {
        ReOpenFile(HANDLE(opened.as_raw_handle()), FILE_GENERIC_READ.0, FILE_SHARE_READ, FILE_FLAGS_AND_ATTRIBUTES(0))
    }
    .unwrap();
    let (end, evs) = restore(&root, 48, &[(&rk, "vol/docs/k.txt")]);
    // SAFETY: the handle ReOpenFile returned, closed once.
    unsafe { CloseHandle(held) }.unwrap();
    assert_eq!((end.result, end.items, end.failed), (OpResult::Done, 1, 1), "{evs:?}");
    assert_eq!(root.hash("vol/docs/k.txt"), fnv1a64(b"k"), "the item is back");
    assert_eq!(changed(&evs, ChangeKind::Moved), 1);
    let failed: Vec<(WidePath, i32)> = evs
        .iter()
        .filter_map(|e| match e {
            OpEvt::ItemFailed { item, hr, .. } => Some((item.clone(), *hr)),
            _ => None,
        })
        .collect();
    assert_eq!(failed.len(), 1, "{evs:?}");
    assert_eq!(failed[0].0, wp(&root.at(&ik)), "the record that stays is reported");
    assert!(failed[0].1 < 0, "with a failure HRESULT: {:#x}", failed[0].1);
    assert!(root.at(&ik).exists());
}

#[test]
fn restore_removes_the_record_it_checked_even_when_the_name_is_swapped() {
    // Between the proof and the removal another program renames the item's record away and moves another item's
    // record (same original path) into its name. The removal must still take the record that was checked: the other
    // item keeps its own, whatever the name holds by then. A record that is not the item's own never reaches it.
    let root = TempRoot::new("undo_bin_swap");
    root.dir("vol/docs");
    let (ra, ia) = binned(&root, "vol", "AA0009.txt", "vol/docs/a.txt", b"a");
    let (rb, ib) = binned(&root, "vol", "BB0010.txt", "vol/docs/a.txt", b"b");
    let (rc, ic) = binned(&root, "vol", "CC0011.txt", "vol/elsewhere/c.txt", b"c");
    let aside = "vol/aside.bin";
    let (own, other, not_own) = (root.hash(&ia), root.hash(&ib), root.hash(&ic));
    let (path, from_a, from_b) = (root.path().to_path_buf(), ia.clone(), ib.clone());
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (mut c, rx) = ctx(&[&root]);
    let saw = seen.clone();
    c.hook_record = Some(Arc::new(move |r: &WidePath| {
        saw.lock().unwrap().push(r.clone());
        if fence::try_rename(&path, &from_a, aside).is_ok() {
            let _ = fence::try_rename(&path, &from_b, &from_a);
        }
    }));
    let rec = restore_record(&root, 50, &[(&ra, "vol/docs/a.txt"), (&rc, "vol/docs/c.txt")]);
    let end = run(OpId(51), Work::Planned(OpKind::Undo, plan(OpId(51), &rec)), &c);
    let evs: Vec<OpEvt> = rx.try_iter().collect();
    assert_eq!((end.result, end.items, end.failed), (OpResult::Done, 2, 0), "{evs:?}");
    assert_eq!(root.hash("vol/docs/a.txt"), fnv1a64(b"a"));
    assert_eq!(*seen.lock().unwrap(), [wp(&root.at(&ia))], "only the proven record reaches the removal");
    assert!(holds(&root, &ib, other) || holds(&root, &ia, other), "the other item's record is never removed");
    assert!(!holds(&root, &ia, own) && !holds(&root, aside, own), "the record that was checked is gone");
    assert!(root.at(&rb).exists() && holds(&root, &ic, not_own), "the other item and the foreign record stay");
}

// ---- disposable (CI files-disposable job only: these recycle) ------------------------------------------------------

#[test]
#[ignore = "disposable: CI files-disposable job only"]
fn disposable_undo_copy_recycles_copies() {
    common::disposable();
    let root = TempRoot::new("undo_disp_copy");
    let items = vec![wp(&root.file("src/a.txt", b"a")), wp(&root.file("src/b.txt", b"b"))];
    let before = root.hash_tree("src");
    let (_, evs) = run_in(30, job(OpKind::Copy, items, Some(wp(&root.dir("dst"))), Conflicts::AskSystem), &[&root]);
    let rec = record(30, &evs);
    assert_eq!(check(&rec, &OsFs), Ok(UndoKind::RecycleCopies));
    let (end, evs) = run_plan(31, plan(OpId(31), &rec), &[&root]);
    assert_eq!(end.result, OpResult::Done, "{evs:?}");
    assert_eq!(changed(&evs, ChangeKind::Recycled), 2, "the copies went to the bin: {evs:?}");
    assert!(!root.at("dst/a.txt").exists() && !root.at("dst/b.txt").exists());
    assert_eq!(root.hash_tree("src"), before, "the sources are untouched");
}

#[test]
#[ignore = "disposable: CI files-disposable job only"]
fn disposable_undo_new_folder() {
    common::disposable();
    let root = TempRoot::new("undo_disp_folder");
    let w = Work::Staged(files_engine::ops::runner::OpJob {
        kind: OpKind::NewFolder,
        dest: Some(wp(root.path())),
        name: Some("New folder".into()),
        conflicts: Conflicts::AskSystem,
        staged: files_engine::ops::journal::StagedItems::from_vec(Vec::new()),
    });
    let (_, evs) = run_in(32, w, &[&root]);
    let rec = record(32, &evs);
    let (end, evs) = run_plan(33, plan(OpId(33), &rec), &[&root]);
    assert_eq!(end.result, OpResult::Done, "{evs:?}");
    assert_eq!(changed(&evs, ChangeKind::Recycled), 1);
    assert!(!root.at("New folder").exists());
}

#[test]
#[ignore = "disposable: CI files-disposable job only"]
fn disposable_undo_recycle_restores() {
    common::disposable();
    let root = TempRoot::new("undo_disp_recycle");
    let a = wp(&root.file("a.txt", b"a"));
    let (_, evs) = run_in(34, job(OpKind::Recycle, vec![a], None, Conflicts::AskSystem), &[&root]);
    assert_eq!(result(&evs), OpResult::Done, "{evs:?}");
    let entries = undo_entries(&evs);
    let rec = UndoRecord { of: OpId(34), kind: UndoKind::RestoreRecycled, replaced: 0, entries };
    if files_engine::ops::consts::RESTORE_FROM_BIN {
        assert_eq!(check(&rec, &OsFs), Ok(UndoKind::RestoreRecycled));
        let bin = rec.entries[0].bin.clone().expect("the item went to the bin");
        let record = files_engine::ops::binrec::bin_record(&bin).expect("an $R item of a bin folder");
        let record = std::path::PathBuf::from(record.to_string_lossy());
        assert!(record.exists(), "the bin holds the item's $I record");
        // The fence also admits the one bin folder the item went to, so the restore can take it from there.
        let (mut c, rx) = ctx(&[&root]);
        c.roots.get_or_insert_with(Vec::new).extend(bin.parent());
        let end = files_engine::ops::runner::run(OpId(35), Work::Planned(OpKind::Undo, plan(OpId(35), &rec)), &c);
        let evs: Vec<OpEvt> = rx.try_iter().collect();
        assert_eq!((end.result, end.failed), (OpResult::Done, 0), "{evs:?}");
        assert_eq!(root.hash("a.txt"), common::temp::fnv1a64(b"a"));
        assert!(!record.exists(), "the $I record left the bin with its item: {evs:?}");
    } else {
        assert_eq!(finished_undo(&evs), Some(UndoKind::OpenRecycleBin));
        assert_eq!(check(&rec, &OsFs), Ok(UndoKind::OpenRecycleBin), "FS-3 g not green: the bin opens");
    }
}

// ---- what Windows did with a clash ------------------------------------------------------------------------------

/// A runner context fenced to `root` that answers every clash "keep both", as a person does in Windows' dialog.
fn keep_both_ctx(root: &TempRoot) -> (files_engine::ops::runner::RunCtx, std::sync::mpsc::Receiver<OpEvt>) {
    let (mut c, rx) = ctx(&[root]);
    c.keep_both = true;
    (c, rx)
}

#[test]
fn a_copy_kept_beside_an_older_file_replaced_nothing_and_its_undo_takes_the_copy_alone() {
    let root = TempRoot::new("undo_keep_both_copy");
    let src = wp(&root.file("A/Note.txt", b"newer"));
    root.file("B/Note.txt", b"older");
    let older = wp(&root.at("B/Note.txt"));
    let (c, rx) = keep_both_ctx(&root);
    let end = run(OpId(40), job(OpKind::Copy, vec![src.clone()], Some(wp(&root.at("B"))), Conflicts::AskSystem), &c);
    let evs: Vec<OpEvt> = rx.try_iter().collect();
    assert_eq!(end.result, OpResult::Done, "{evs:?}");
    assert_eq!(root.hash("B/Note.txt"), fnv1a64(b"older"), "the older file is kept");
    let rec = record(40, &evs);
    assert_eq!(rec.replaced, 0, "keep both replaced nothing: {evs:?}");
    assert_eq!(end.replaced, 0);
    let [e] = rec.entries.as_slice() else { panic!("one entry: {:?}", rec.entries) };
    assert!(e.to != older && e.to.parent() == older.parent(), "the entry names the new copy: {:?}", e.to);
    assert_eq!(attrs(&e.to).map(|a| a.0), Some(5), "the copy holds the newer bytes");
    assert_eq!(check(&rec, &OsFs), Ok(UndoKind::RecycleCopies), "the copy can be undone");
    // Its undo goes for the copy alone (planned only: a recycle would reach the volume's real Recycle Bin).
    let p = plan(OpId(41), &rec);
    assert_eq!(p.len(), 1);
    assert_eq!((p[0].kind, p[0].items.clone()), (OpKind::Recycle, vec![e.to.clone()]), "never the older file");
}

#[test]
fn a_move_kept_beside_an_older_file_goes_back_and_leaves_the_older_one() {
    let root = TempRoot::new("undo_keep_both_move");
    let src = wp(&root.file("A/Note.txt", b"newer"));
    root.file("B/Note.txt", b"older");
    let (c, rx) = keep_both_ctx(&root);
    let end = run(OpId(42), job(OpKind::Move, vec![src.clone()], Some(wp(&root.at("B"))), Conflicts::AskSystem), &c);
    let evs: Vec<OpEvt> = rx.try_iter().collect();
    assert_eq!(end.result, OpResult::Done, "{evs:?}");
    assert!(!root.at("A/Note.txt").exists(), "moved");
    let rec = record(42, &evs);
    assert_eq!(rec.replaced, 0, "{evs:?}");
    assert_eq!(check(&rec, &OsFs), Ok(UndoKind::MoveBack));
    let (end, evs) = run_plan(43, plan(OpId(43), &rec), &[&root]);
    assert_eq!(end.result, OpResult::Done, "{evs:?}");
    assert_eq!(root.hash("A/Note.txt"), fnv1a64(b"newer"), "the moved file is back");
    assert_eq!(root.hash("B/Note.txt"), fnv1a64(b"older"), "the older file stays where it was");
    assert_eq!(root.hash_tree("B").len(), 1, "nothing else is left in B: {:?}", root.hash_tree("B"));
}

#[test]
fn a_paste_that_replaced_an_older_file_still_refuses_its_undo() {
    let root = TempRoot::new("undo_replaced_for_real");
    let src = wp(&root.file("A/Note.txt", b"newer"));
    root.file("B/Note.txt", b"older");
    root.file("A/Fresh.txt", b"fresh");
    let items = vec![src, wp(&root.at("A/Fresh.txt"))];
    let (end, evs) = run_in(44, job(OpKind::Copy, items, Some(wp(&root.at("B"))), Conflicts::ReplaceAll), &[&root]);
    assert_eq!(end.result, OpResult::Done, "{evs:?}");
    assert_eq!(root.hash("B/Note.txt"), fnv1a64(b"newer"), "replaced");
    let rec = record(44, &evs);
    assert_eq!(rec.replaced, 1, "one file replaced an older one, the other was new");
    assert_eq!(check(&rec, &OsFs), Err((Refusal::Replaced, "1".into())));
}

/// A folder copied or moved onto a folder of its name merges into it: the older items that folder held are not the
/// paste's, so the paste counts as replacing and its undo is refused (it never recycles or moves back the merged
/// folder).
#[test]
fn a_folder_merged_into_one_of_its_name_counts_as_replaced_and_refuses_its_undo() {
    for (op, kind) in [(50, OpKind::Copy), (52, OpKind::Move)] {
        let root = TempRoot::new(&format!("undo_merge_{op}"));
        root.file("A/X/same.txt", b"newer");
        root.file("A/X/new.txt", b"new");
        root.file("B/X/same.txt", b"older");
        root.file("B/X/old.txt", b"kept");
        let items = vec![wp(&root.at("A/X"))];
        let (end, evs) = run_in(op, job(kind, items, Some(wp(&root.at("B"))), Conflicts::ReplaceAll), &[&root]);
        assert_eq!(end.result, OpResult::Done, "{kind:?}: {evs:?}");
        assert_eq!(root.hash("B/X/old.txt"), fnv1a64(b"kept"), "{kind:?}: merged, the older item stays");
        assert_eq!(root.hash("B/X/same.txt"), fnv1a64(b"newer"), "{kind:?}: the clash inside was replaced");
        // A move reports the folder "not handled" (its items go into the folder there one by one): the merge is done
        // all the same, and the UI keeps an undo record only with its entries, so Ctrl+Z says why it cannot undo.
        assert!(!undo_entries(&evs).is_empty(), "{kind:?}: the record reaches the UI: {evs:?}");
        let rec = record(op, &evs);
        assert_eq!((rec.replaced, end.replaced, end.items), (1, 1, 1), "{kind:?}: the merge counts: {evs:?}");
        assert_eq!(check(&rec, &OsFs), Err((Refusal::Replaced, "1".into())), "{kind:?}");
    }
}

/// A paste of a folder that merges into one of its name and of a new file beside it: the merge may have replaced what
/// the older folder held, so the whole paste counts as replacing and its undo is refused, though the new file alone
/// could go back. A move reports the folder "not handled" and moves what it holds one by one: the merge is done all the
/// same, and the journal says so.
#[test]
fn a_paste_with_a_merged_folder_and_a_new_file_refuses_its_undo() {
    for (op, kind) in [(54, OpKind::Copy), (56, OpKind::Move)] {
        let root = TempRoot::new(&format!("undo_merge_mixed_{op}"));
        root.file("A/X/img1.jpg", b"newer");
        root.file("A/y.txt", b"y");
        root.file("B/X/img1.jpg", b"older");
        let items = vec![wp(&root.at("A/X")), wp(&root.at("A/y.txt"))];
        let data = files_engine::own_files::OwnDir::open(&root.dir("data")).unwrap();
        let (mut c, rx) = ctx(&[&root]);
        c.journal = Some(JournalCtx { dir: data.clone(), pid: 4_242, created: 1 });
        let end = run(OpId(op), job(kind, items, Some(wp(&root.at("B"))), Conflicts::ReplaceAll), &c);
        let evs: Vec<OpEvt> = rx.try_iter().collect();
        assert_eq!(end.result, OpResult::Done, "{kind:?}: {evs:?}");
        assert_eq!(root.hash("B/X/img1.jpg"), fnv1a64(b"newer"), "{kind:?}: the older file inside was replaced");
        assert_eq!(root.hash("B/y.txt"), fnv1a64(b"y"), "{kind:?}");
        let rec = record(op, &evs);
        assert!(rec.replaced >= 1 && end.replaced == rec.replaced, "{kind:?}: the merge counts: {evs:?}");
        assert_eq!(check(&rec, &OsFs), Err((Refusal::Replaced, rec.replaced.to_string().into())), "{kind:?}");
        // The journal says what happened: the folder is done, at the folder of its name there.
        let j = parse(&data.read(&journal_rel(OpId(op), 4_242)).unwrap()).unwrap();
        let folder = j.latest().into_iter().find(|r| r.i == 0).cloned().expect("the folder's record");
        assert_eq!((folder.st, folder.dst), (St::Done, Some(PathRepr::of(&wp(&root.at("B/X"))))), "{kind:?}");
    }
}

/// `rel` held open as another program holds a file it works on: the handle shares only reading, so nothing may write,
/// replace or delete the file until the guard is dropped.
struct Held {
    _opened: std::fs::File,
    handle: HANDLE,
}

fn hold(root: &TempRoot, rel: &str) -> Held {
    let opened = std::fs::File::open(root.at(rel)).unwrap();
    // SAFETY: the live handle just opened; the new one is closed by Drop.
    let handle = unsafe {
        ReOpenFile(HANDLE(opened.as_raw_handle()), FILE_GENERIC_READ.0, FILE_SHARE_READ, FILE_FLAGS_AND_ATTRIBUTES(0))
    }
    .unwrap();
    Held { _opened: opened, handle }
}

impl Drop for Held {
    fn drop(&mut self) {
        // SAFETY: the handle ReOpenFile returned, closed once.
        let _ = unsafe { CloseHandle(self.handle) };
    }
}

/// A merge that stops inside (a file there is held open by another program, so the operation ends there) may already
/// have replaced older files: the paste still refuses its undo, though the new file beside it could go back.
#[test]
fn a_merge_stopped_inside_still_refuses_its_undo() {
    for (op, kind) in [(58, OpKind::Copy), (60, OpKind::Move)] {
        let root = TempRoot::new(&format!("undo_merge_stopped_{op}"));
        root.file("A/X/a.txt", b"newer a");
        root.file("A/X/b.txt", b"newer b");
        root.file("A/y.txt", b"y");
        root.file("B/X/a.txt", b"older a");
        root.file("B/X/b.txt", b"older b");
        let held = hold(&root, "B/X/b.txt");
        let items = vec![wp(&root.at("A/y.txt")), wp(&root.at("A/X"))];
        let (end, evs) = run_in(op, job(kind, items, Some(wp(&root.at("B"))), Conflicts::ReplaceAll), &[&root]);
        drop(held);
        assert_eq!(root.hash("B/X/a.txt"), fnv1a64(b"newer a"), "{kind:?}: an older file was replaced: {evs:?}");
        assert_eq!(root.hash("B/X/b.txt"), fnv1a64(b"older b"), "{kind:?}: the one held open was not");
        assert_eq!(root.hash("B/y.txt"), fnv1a64(b"y"), "{kind:?}");
        let rec = record(op, &evs);
        assert!(rec.replaced >= 1 && end.replaced == rec.replaced, "{kind:?}: {end:?} {evs:?}");
        assert_eq!(check(&rec, &OsFs), Err((Refusal::Replaced, rec.replaced.to_string().into())), "{kind:?}");
    }
}

/// A clash whose older file is held open by another program fails and leaves that file as it was: nothing was
/// replaced, so the new file pasted beside it can still be undone.
#[test]
fn a_clash_that_failed_and_left_the_older_file_as_it_was_replaced_nothing() {
    for (op, kind) in [(62, OpKind::Copy), (64, OpKind::Move)] {
        let root = TempRoot::new(&format!("undo_clash_held_{op}"));
        root.file("A/new.txt", b"new");
        root.file("A/Note.txt", b"newer");
        root.file("B/Note.txt", b"older");
        let held = hold(&root, "B/Note.txt");
        let items = vec![wp(&root.at("A/new.txt")), wp(&root.at("A/Note.txt"))];
        let (end, evs) = run_in(op, job(kind, items, Some(wp(&root.at("B"))), Conflicts::ReplaceAll), &[&root]);
        drop(held);
        assert_eq!(root.hash("B/Note.txt"), fnv1a64(b"older"), "{kind:?}: the older file is as it was: {evs:?}");
        assert_eq!(root.hash("B/new.txt"), fnv1a64(b"new"), "{kind:?}");
        assert!(end.failed >= 1, "{kind:?}: the clash failed: {end:?} {evs:?}");
        let rec = record(op, &evs);
        assert_eq!((rec.replaced, end.replaced), (0, 0), "{kind:?}: {evs:?}");
        assert!(check(&rec, &OsFs).is_ok(), "{kind:?}: the new file can be undone");
    }
}

/// A paste cancelled after its first item: the sink refuses the next item's Pre, so the engine never reaches the
/// folder of the same name there (the cancel test of the runner measured it), and nothing was replaced.
#[test]
fn a_paste_cancelled_before_a_clash_replaced_nothing() {
    use std::sync::atomic::Ordering;
    for (op, kind) in [(66, OpKind::Copy), (68, OpKind::Move)] {
        let root = TempRoot::new(&format!("undo_cancel_clash_{op}"));
        root.file("A/y.txt", b"y");
        root.file("A/X/img1.jpg", b"newer");
        root.file("B/X/img1.jpg", b"older");
        let items = vec![wp(&root.at("A/y.txt")), wp(&root.at("A/X"))];
        let (mut c, rx) = ctx(&[&root]);
        let cancel = c.cancel.clone();
        c.hook_post = Some(Arc::new(move |_, i| {
            if i == 0 {
                cancel.store(true, Ordering::Release);
            }
        }));
        let end = run(OpId(op), job(kind, items, Some(wp(&root.at("B"))), Conflicts::ReplaceAll), &c);
        let evs: Vec<OpEvt> = rx.try_iter().collect();
        assert_eq!(end.result, OpResult::Cancelled, "{kind:?}: {evs:?}");
        assert_eq!(root.hash("B/X/img1.jpg"), fnv1a64(b"older"), "{kind:?}: the folder there is untouched");
        let rec = record(op, &evs);
        assert_eq!((rec.replaced, end.replaced, end.items), (0, 0, 1), "{kind:?}: {evs:?}");
        assert!(check(&rec, &OsFs).is_ok(), "{kind:?}");
    }
}

/// What Windows reports as the item it made may name it in another form than the destination the pre-flight expected
/// (its 8.3 path beyond MAX_PATH, its path through a junction): the same item took the destination's place, so it
/// counts as replaced. "Kept beside it" needs evidence: the engine's code, or a different item still at the
/// destination.
#[test]
fn a_landing_is_kept_beside_only_on_evidence() {
    let root = TempRoot::new("undo_landing_forms");
    let ok = HRESULT(0);
    let dst = wp(&root.file("B/Older notes of the week.txt", b"older"));
    let folder = wp(&root.dir("B/Folder with a long name"));
    root.junction("J", &root.at("B"));
    let through = wp(&root.at("J/Older notes of the week.txt"));
    assert_eq!(landing(Pre::File, Some(&dst), &through, ok), Landing::Replaced, "the same file through a junction");
    let merged = wp(&root.at("J/Folder with a long name"));
    assert_eq!(landing(Pre::Dir, Some(&folder), &merged, ok), Landing::Replaced, "the same folder through a junction");
    match (short_form(&dst), short_form(&folder)) {
        (Some(file), Some(dir)) => {
            assert_eq!(landing(Pre::File, Some(&dst), &file, ok), Landing::Replaced, "its 8.3 form: {file:?}");
            assert_eq!(landing(Pre::Dir, Some(&folder), &dir, ok), Landing::Replaced, "a merge, 8.3: {dir:?}");
        }
        _ => eprintln!("this volume keeps no 8.3 names: the short forms are not tried"),
    }
    // Kept beside it: a different item, the older one still in its place.
    let kept = wp(&root.file("B/Older notes of the week (2).txt", b"newer"));
    assert_eq!(landing(Pre::File, Some(&dst), &kept, ok), Landing::KeptBoth);
    // Nothing on disk to tell them apart: replaced (the undo refuses rather than take what the paste did not make).
    let gone = wp(&root.at("B/never made.txt"));
    assert_eq!(landing(Pre::File, Some(&dst), &gone, ok), Landing::Replaced, "the reported item is not there");
    assert_eq!(landing(Pre::File, Some(&gone), &kept, ok), Landing::Replaced, "the destination is not there");
    assert_eq!(landing(Pre::Dir, None, &kept, ok), Landing::Replaced, "no destination known");
    // The engine's own codes are evidence enough.
    assert_eq!(landing(Pre::File, Some(&dst), &gone, HRESULT(0x0027_000C)), Landing::KeptBoth, "KEEP_BOTH");
    assert_eq!(landing(Pre::File, Some(&dst), &gone, HRESULT(0x0027_000E)), Landing::KeptBoth, "COLLISIONRESOLVED");
    assert_eq!(landing(Pre::Absent, Some(&dst), &dst, ok), Landing::New, "nothing was there");
}

#[test]
#[ignore = "disposable: CI files-disposable job only"]
fn disposable_undo_keep_both_copy_recycles_the_copy_alone() {
    common::disposable();
    let root = TempRoot::new("undo_disp_keep_both");
    let src = wp(&root.file("A/Note.txt", b"newer"));
    root.file("B/Note.txt", b"older");
    let (c, rx) = keep_both_ctx(&root);
    run(OpId(45), job(OpKind::Copy, vec![src], Some(wp(&root.at("B"))), Conflicts::AskSystem), &c);
    let evs: Vec<OpEvt> = rx.try_iter().collect();
    let rec = record(45, &evs);
    assert_eq!(check(&rec, &OsFs), Ok(UndoKind::RecycleCopies), "{evs:?}");
    let (end, evs) = run_plan(46, plan(OpId(46), &rec), &[&root]);
    assert_eq!(end.result, OpResult::Done, "{evs:?}");
    assert_eq!(changed(&evs, ChangeKind::Recycled), 1, "the kept copy went to the bin: {evs:?}");
    assert_eq!(root.hash_tree("B").len(), 1, "only the older file is left: {:?}", root.hash_tree("B"));
    assert_eq!(root.hash("B/Note.txt"), fnv1a64(b"older"));
    assert_eq!(root.hash("A/Note.txt"), fnv1a64(b"newer"), "the source is untouched");
}
