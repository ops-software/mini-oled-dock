//! The places the operations host never changes and the rights it asks the disk about before IFileOperation exists:
//! through the runner inside a TempRoot with made-up places and a scripted look (plain tests, no dialog: test_no_ui),
//! and through the real host process for this machine's own places. Every request the real host gets here names a
//! place outside the test's fence too, so even a broken check could not let it through.

mod common;
mod ops_util;

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::temp::TempRoot;
use files_engine::ops::journal::StagedItems;
use files_engine::ops::places::{self, Look, Need, Places};
use files_engine::ops::runner::{run, OpJob, Work};
use files_engine::ops_client::{OpsClient, OpsConfig, OpsEvent};
use oled_trust::frame::files::{Conflicts, ItemRef, OpEvt, OpId, OpKind, OpResult, Refusal, WidePath};
use ops_util::{ctx, job, rename_job, wp};

fn new_folder_job(parent: WidePath, name: &str) -> Work {
    Work::Staged(OpJob {
        kind: OpKind::NewFolder,
        dest: Some(parent),
        name: Some(name.into()),
        conflicts: Conflicts::AskSystem,
        staged: StagedItems::from_vec(Vec::new()),
    })
}

/// The refusal a run sent, with its detail.
fn refusal(evs: &[OpEvt]) -> Option<(Refusal, String)> {
    evs.iter().find_map(|e| match e {
        OpEvt::Refused { why, detail, .. } => Some((*why, detail.to_string())),
        _ => None,
    })
}

#[test]
fn a_sealed_place_is_refused_before_any_ifileoperation() {
    let root = TempRoot::new("places_sealed");
    let file = root.file("system-made-up/a.txt", b"made-up bytes");
    let sys = wp(&root.dir("system-made-up"));
    let (mut c, rx) = ctx(&[&root]);
    c.places = Arc::new(Places { sealed: vec![sys.clone()], ..Places::default() });
    let works = [
        job(OpKind::DeletePermanent, vec![wp(&file)], None, Conflicts::AskSystem),
        rename_job(wp(&file), "b.txt"),
        new_folder_job(sys.clone(), "New folder"),
        job(OpKind::Copy, vec![wp(&root.file("elsewhere.txt", b"x"))], Some(sys.clone()), Conflicts::AskSystem),
    ];
    for (i, work) in works.into_iter().enumerate() {
        let end = run(OpId(10 + i as u32), work, &c);
        let evs: Vec<OpEvt> = rx.try_iter().collect();
        assert_eq!(end.result, OpResult::Refused, "{i}: {evs:?}");
        assert_eq!(refusal(&evs).map(|r| r.0), Some(Refusal::Root), "{i}: {evs:?}");
    }
    assert_eq!(c.stats.created.load(Ordering::Relaxed), 0, "no IFileOperation was made");
    assert!(file.exists(), "the item is where it was");
    assert!(!root.at("system-made-up/b.txt").exists() && !root.at("system-made-up/New folder").exists());
    assert!(!root.at("system-made-up/elsewhere.txt").exists());
}

/// The real path of every item lies in the made-up system folder (an 8.3 alias, a substituted drive or a link).
fn into_system(_: &WidePath, _: Option<Need>) -> Look {
    Look { real: WidePath::parse(r"C:\made-up-system\x").ok(), ..Look::default() }
}

#[test]
fn the_real_path_of_an_item_is_checked_too() {
    let root = TempRoot::new("places_real");
    let file = root.file("plain/a.txt", b"made-up bytes");
    let (mut c, rx) = ctx(&[&root]);
    c.places = Arc::new(Places { sealed: vec![WidePath::parse(r"C:\made-up-system").unwrap()], ..Places::default() });
    c.look = into_system;
    for (i, work) in [
        job(OpKind::DeletePermanent, vec![wp(&file)], None, Conflicts::AskSystem),
        rename_job(wp(&file), "b.txt"),
        new_folder_job(wp(&root.dir("plain")), "New folder"),
    ]
    .into_iter()
    .enumerate()
    {
        let end = run(OpId(20 + i as u32), work, &c);
        let evs: Vec<OpEvt> = rx.try_iter().collect();
        assert_eq!((end.result, refusal(&evs).map(|r| r.0)), (OpResult::Refused, Some(Refusal::Root)), "{i}");
    }
    assert_eq!(c.stats.created.load(Ordering::Relaxed), 0);
    assert!(file.exists() && !root.at("plain/New folder").exists());
}

fn a_volume_root(_: &WidePath, _: Option<Need>) -> Look {
    Look { volume_root: true, ..Look::default() }
}

#[test]
fn a_volume_root_on_disk_is_never_removed() {
    // A folder that is the root of a volume mounted in it reads as a plain folder by its text.
    let root = TempRoot::new("places_mount");
    let mounted = root.dir("mounted");
    let (mut c, rx) = ctx(&[&root]);
    c.places = Arc::new(Places::default());
    c.look = a_volume_root;
    for (i, work) in [
        job(OpKind::DeletePermanent, vec![wp(&mounted)], None, Conflicts::AskSystem),
        rename_job(wp(&mounted), "other"),
    ]
    .into_iter()
    .enumerate()
    {
        let end = run(OpId(30 + i as u32), work, &c);
        let evs: Vec<OpEvt> = rx.try_iter().collect();
        assert_eq!((end.result, refusal(&evs).map(|r| r.0)), (OpResult::Refused, Some(Refusal::Root)), "{i}");
    }
    assert!(mounted.exists() && !root.at("other").exists());
    // Something new may appear in it.
    let end = run(OpId(32), new_folder_job(wp(&mounted), "New folder"), &c);
    assert_eq!(end.result, OpResult::Done, "{:?}", rx.try_iter().collect::<Vec<_>>());
    assert!(mounted.join("New folder").is_dir());
}

fn no_right_to_remove(_: &WidePath, need: Option<Need>) -> Look {
    Look { denied: need == Some(Need::Remove), ..Look::default() }
}

fn no_right_to_add(_: &WidePath, need: Option<Need>) -> Look {
    Look { denied: need == Some(Need::Add), ..Look::default() }
}

#[test]
fn rights_the_user_lacks_refuse_the_operation_before_windows_could_ask_for_them() {
    let root = TempRoot::new("places_rights");
    let file = root.file("folder/report-final-v2.pdf", b"made-up bytes");
    let folder = wp(&root.dir("folder"));
    let (mut c, rx) = ctx(&[&root]);
    c.places = Arc::new(Places::default());
    let mut check = |op: u32, look: places::LookFn, work: Work, name: &str| {
        c.look = look;
        let end = run(OpId(op), work, &c);
        let evs: Vec<OpEvt> = rx.try_iter().collect();
        assert_eq!(end.result, OpResult::Refused, "{op}: {evs:?}");
        assert_eq!(refusal(&evs), Some((Refusal::Elevated, name.to_string())), "{op}");
    };
    let item = wp(&file);
    check(
        40,
        no_right_to_remove,
        job(OpKind::DeletePermanent, vec![item.clone()], None, Conflicts::AskSystem),
        "report-final-v2.pdf",
    );
    check(41, no_right_to_remove, rename_job(item.clone(), "b.pdf"), "report-final-v2.pdf");
    check(42, no_right_to_add, rename_job(item.clone(), "b.pdf"), "report-final-v2.pdf");
    check(43, no_right_to_add, new_folder_job(folder.clone(), "New folder"), "folder");
    let copied = wp(&root.file("elsewhere.txt", b"x"));
    check(44, no_right_to_add, job(OpKind::Copy, vec![copied], Some(folder), Conflicts::AskSystem), "folder");
    assert_eq!(c.stats.created.load(Ordering::Relaxed), 0, "no IFileOperation was made");
    assert!(file.exists() && !root.at("folder/b.pdf").exists() && !root.at("folder/New folder").exists());
}

#[test]
fn the_system_look_allows_the_users_own_file_and_leaves_it_alone() {
    let root = TempRoot::new("places_look");
    let file = root.file("notes.txt", b"made-up bytes");
    let item = wp(&file);
    for need in [None, Some(Need::Remove)] {
        let l = places::look(&item, need);
        assert!(!l.denied && !l.volume_root, "{need:?}: {l:?}");
        let real = l.real.expect("the real path of a file that exists");
        assert!(
            files_engine::ops::checks::same_path(
                &real,
                &files_engine::ops::sink::long_form(&item).unwrap_or(item.clone())
            ),
            "{real:?}"
        );
    }
    let l = places::look(&wp(root.path()), Some(Need::Add));
    assert!(!l.denied, "{l:?}");
    assert_eq!(std::fs::read(&file).unwrap(), b"made-up bytes", "the probe changed nothing");
    // A delete with the system's look and places: the user's own file goes.
    let (c, rx) = ctx(&[&root]);
    let end = run(OpId(50), job(OpKind::DeletePermanent, vec![item], None, Conflicts::AskSystem), &c);
    assert_eq!(end.result, OpResult::Done, "{:?}", rx.try_iter().collect::<Vec<_>>());
    assert!(!file.exists());
}

/// `real` names `p`, in its long form or as given.
fn names(real: Option<&WidePath>, p: &WidePath) -> bool {
    use files_engine::ops::checks::same_path;
    let long = files_engine::ops::sink::long_form(p).unwrap_or(p.clone());
    real.is_some_and(|r| same_path(r, &long) || same_path(r, p))
}

#[test]
fn the_system_look_follows_a_link_at_the_end_of_the_folder_that_gains_something_only() {
    let root = TempRoot::new("places_link_look");
    let target = wp(&root.dir("target"));
    root.junction("link", &root.at("target"));
    let link = wp(&root.at("link"));
    let l = places::look(&link, Some(Need::Add));
    assert!(!l.denied && !l.volume_root, "{l:?}");
    assert!(names(l.real.as_ref(), &target), "the folder a copy writes into: {l:?}");
    for need in [Some(Need::Remove), None] {
        let l = places::look(&link, need);
        assert!(!l.denied, "{need:?}: {l:?}");
        assert!(names(l.real.as_ref(), &link), "{need:?}: an item is judged as itself: {l:?}");
    }
}

#[test]
fn a_link_into_a_sealed_place_is_refused_as_a_destination() {
    let root = TempRoot::new("places_link_sealed");
    let target = root.dir("system-made-up");
    let before = root.hash_tree("system-made-up");
    root.dir("plain");
    root.junction("plain/link", &target);
    let link = wp(&root.at("plain/link"));
    let copied = root.file("elsewhere/copied.txt", b"made-up bytes");
    let moved = root.file("elsewhere/moved.txt", b"made-up bytes");
    let (mut c, rx) = ctx(&[&root]);
    c.places = Arc::new(Places { sealed: vec![wp(&target)], ..Places::default() });
    let works = [
        job(OpKind::Copy, vec![wp(&copied)], Some(link.clone()), Conflicts::AskSystem),
        job(OpKind::Move, vec![wp(&moved)], Some(link.clone()), Conflicts::AskSystem),
        new_folder_job(link.clone(), "New folder"),
    ];
    for (i, work) in works.into_iter().enumerate() {
        let end = run(OpId(60 + i as u32), work, &c);
        let evs: Vec<OpEvt> = rx.try_iter().collect();
        assert_eq!((end.result, refusal(&evs).map(|r| r.0)), (OpResult::Refused, Some(Refusal::Root)), "{i}: {evs:?}");
    }
    assert_eq!(c.stats.created.load(Ordering::Relaxed), 0, "no IFileOperation was made");
    assert_eq!(root.hash_tree("system-made-up"), before, "nothing new in the link's target");
    assert!(moved.exists() && copied.exists(), "the items are where they were");
}

#[test]
fn a_copy_through_a_link_to_an_ordinary_folder_still_lands() {
    let root = TempRoot::new("places_link_plain");
    let target = root.dir("target");
    root.junction("link", &target);
    let copied = root.file("elsewhere/copied.txt", b"made-up bytes");
    let (c, rx) = ctx(&[&root]);
    let end = run(OpId(70), job(OpKind::Copy, vec![wp(&copied)], Some(wp(&root.at("link"))), Conflicts::AskSystem), &c);
    assert_eq!(end.result, OpResult::Done, "{:?}", rx.try_iter().collect::<Vec<_>>());
    assert_eq!(std::fs::read(target.join("copied.txt")).unwrap(), b"made-up bytes", "the copy is in the target");
    assert!(copied.exists());
}

/// Drains until `op` is refused or finished; every event of the wait.
fn until_end(c: &OpsClient, op: OpId) -> Vec<OpEvt> {
    let start = Instant::now();
    let mut all = Vec::new();
    loop {
        for e in c.drain() {
            match e {
                OpsEvent::Evt(e) => all.push(e),
                OpsEvent::HostLost => panic!("the host went away after {all:?}"),
                _ => {}
            }
        }
        let end =
            all.iter().any(|e| matches!(e, OpEvt::Refused { op: o, .. } | OpEvt::Finished { op: o, .. } if *o == op));
        if end {
            return all;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "no end within 60 s: {all:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn the_real_host_refuses_this_machines_places() {
    let root = TempRoot::new("places_host");
    let cfg =
        OpsConfig { exe: common::files_exe(), data_dir: root.at("data"), owner: 0, test: Some(common::hooks(&root)) };
    let c = OpsClient::new(cfg, Arc::new(|| {}));
    let windows = WidePath::parse(&std::env::var("SystemRoot").expect("SystemRoot")).unwrap();
    let drive = WidePath::new(windows.units().get(..3).unwrap()).unwrap();
    let ini = windows.join(&"win.ini".encode_utf16().collect::<Vec<u16>>()).unwrap();
    type Ask<'a> = Box<dyn Fn() -> OpId + 'a>;
    let asks: [(Ask, &str); 4] = [
        (Box::new(|| c.rename(&windows, "made-up").unwrap()), "the Windows folder"),
        (Box::new(|| c.new_folder(&windows, "made-up").unwrap()), "a folder in it"),
        (Box::new(|| c.delete_permanent(&[ItemRef::Path(ini.clone())]).unwrap()), "a file in it"),
        (Box::new(|| c.delete_permanent(&[ItemRef::Path(drive.clone())]).unwrap()), "a drive's root"),
    ];
    for (ask, what) in asks {
        let op = ask();
        let evs = until_end(&c, op);
        let why = evs.iter().find_map(|e| match e {
            OpEvt::Refused { op: o, why, .. } if *o == op => Some(*why),
            _ => None,
        });
        // Root, not OutsideTestRoot: the places come before the test fence, so the same refusal holds in a release.
        assert_eq!(why, Some(Refusal::Root), "{what}: {evs:?}");
    }
    c.shutdown();
}
