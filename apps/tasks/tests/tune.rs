//! Priority, efficiency mode, their undo and the restart of Windows Explorer (app/exec/tune.rs): every rule and the
//! restart's decision table over fake systems, which no real process or window is behind. The one test that touches
//! the system acts only on a testee child it starts, and only in CI. restart_explorer never runs for real in any test:
//! the restart is tested over FakeShell alone, and the system's ShellOs is not reachable from here.

use std::collections::HashMap;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use oled_sys::admin::policy::{HelperFacts, TargetFacts};
use oled_sys::pipe::Integrity;
use oled_sysmon::{ProcKey, ProcTable, SnapshotReader};
use oled_trust::frame::admin::DenyReason;
use oled_ui::model::RowKey;
use tasks::app::access::{self, MemberFacts, Refusal};
use tasks::app::exec::tune::{
    self, Class, PriorityClass, RestartOutcome, RestartRefusal, RestartReq, ShellOs, Throttle, TuneBatch, TuneDone,
    TuneOs, TuneOutcome, TuneRefusal, TuneTarget, TuneVerb, Tuning, UndoBook, UndoEntry, Win32Tune, BOOK_CAP,
};
use tasks::app::exec::{Batch, Executor, KillGuard, OsHandle, RecordingExecutor};
use tasks::model::classify::{PathMap, SuspendBlock};

const ROOT: &str = "C:\\Windows";
const LEVELS: [PriorityClass; 5] = [
    PriorityClass::High,
    PriorityClass::AboveNormal,
    PriorityClass::Normal,
    PriorityClass::BelowNormal,
    PriorityClass::Idle,
];

fn key(pid: u32, created: u64) -> ProcKey {
    ProcKey { pid, created }
}

/// A process the fake system has now.
struct Proc {
    key: ProcKey,
    path: String,
    session: u32,
    critical: Option<bool>,
    protected: Option<bool>,
    user: Option<bool>,
    class: Class,
    throttle: Result<Throttle, u32>,
    open_error: Option<u32>,
    set_open_error: Option<u32>,
    class_error: Option<u32>,
    throttle_error: Option<u32>,
}

/// What the fake system was asked to change, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Set {
    Class(ProcKey, PriorityClass),
    Throttle(ProcKey, Throttle),
}

#[derive(Default)]
struct FakeTune {
    procs: HashMap<u32, Proc>,
    handles: HashMap<isize, (u32, bool)>,
    next: isize,
    /// Every open asked for: (pid, with PROCESS_SET_INFORMATION).
    opened: Vec<(u32, bool)>,
    opens: u32,
    closes: u32,
    sets: Vec<Set>,
}

impl FakeTune {
    fn add(&mut self, k: ProcKey, path: &str, session: u32) -> &mut Proc {
        let p = Proc {
            key: k,
            path: path.to_string(),
            session,
            critical: Some(false),
            protected: Some(false),
            user: Some(true),
            class: Class::Level(PriorityClass::Normal),
            throttle: Ok(Throttle::Auto),
            open_error: None,
            set_open_error: None,
            class_error: None,
            throttle_error: None,
        };
        self.procs.insert(k.pid, p);
        self.procs.get_mut(&k.pid).expect("just added")
    }

    fn app(&mut self, k: ProcKey) -> &mut Proc {
        self.add(k, &format!("C:\\Apps\\p{}.exe", k.pid), 1)
    }

    fn of(&mut self, h: OsHandle) -> &mut Proc {
        let (pid, _) = *self.handles.get(&h.0).expect("an open handle");
        self.procs.get_mut(&pid).expect("a live process")
    }

    fn setter(&mut self, h: OsHandle) -> &mut Proc {
        let (_, set) = *self.handles.get(&h.0).expect("an open handle");
        assert!(set, "a change through a handle opened without PROCESS_SET_INFORMATION");
        self.of(h)
    }

    fn state(&self, pid: u32) -> (Class, Result<Throttle, u32>) {
        let p = self.procs.get(&pid).expect("a live process");
        (p.class, p.throttle)
    }

    fn set_opened(&self, pid: u32) -> bool {
        self.opened.contains(&(pid, true))
    }
}

impl TuneOs for FakeTune {
    fn open(&mut self, pid: u32, set: bool) -> Result<OsHandle, u32> {
        self.opened.push((pid, set));
        let Some(p) = self.procs.get(&pid) else { return Err(87) };
        if let Some(code) = p.open_error.or(if set { p.set_open_error } else { None }) {
            return Err(code);
        }
        self.next += 1;
        self.opens += 1;
        self.handles.insert(self.next, (pid, set));
        Ok(OsHandle(self.next))
    }
    fn created(&mut self, h: OsHandle) -> Option<u64> {
        Some(self.of(h).key.created)
    }
    fn session(&mut self, pid: u32) -> Option<u32> {
        self.procs.get(&pid).map(|p| p.session)
    }
    fn image_path(&mut self, h: OsHandle) -> Result<String, u32> {
        Ok(self.of(h).path.clone())
    }
    fn critical(&mut self, h: OsHandle) -> Option<bool> {
        self.of(h).critical
    }
    fn protected(&mut self, h: OsHandle) -> Option<bool> {
        self.of(h).protected
    }
    fn same_user(&mut self, h: OsHandle, pid: u32) -> Option<bool> {
        let p = self.of(h);
        assert_eq!(p.key.pid, pid);
        p.user
    }
    fn class(&mut self, h: OsHandle) -> Result<Class, u32> {
        Ok(self.of(h).class)
    }
    fn throttle(&mut self, h: OsHandle) -> Result<Throttle, u32> {
        self.of(h).throttle
    }
    fn set_class(&mut self, h: OsHandle, l: PriorityClass) -> Result<(), u32> {
        let p = self.setter(h);
        if let Some(code) = p.class_error {
            return Err(code);
        }
        p.class = Class::Level(l);
        let k = p.key;
        self.sets.push(Set::Class(k, l));
        Ok(())
    }
    fn set_throttle(&mut self, h: OsHandle, t: Throttle) -> Result<(), u32> {
        let p = self.setter(h);
        if let Some(code) = p.throttle_error {
            return Err(code);
        }
        p.throttle = Ok(t);
        let k = p.key;
        self.sets.push(Set::Throttle(k, t));
        Ok(())
    }
    fn close(&mut self, h: OsHandle) {
        assert!(self.handles.remove(&h.0).is_some(), "a handle closed twice or never opened");
        self.closes += 1;
    }
}

/// Tasks is pid 100 in session 1, started by 90, started by 80; the shell is 70; the dock is 60.
fn guard() -> KillGuard {
    KillGuard {
        helper: HelperFacts {
            self_pid: 100,
            parent: key(90, 90),
            session: 1,
            dock_family: [Some(key(60, 60)), None, None, None],
        },
        own_chain: vec![key(90, 90), key(80, 80)],
        shell: Some(key(70, 70)),
    }
}

fn batch(verb: TuneVerb, members: Vec<ProcKey>) -> TuneBatch {
    TuneBatch { verb, targets: vec![TuneTarget { row: RowKey(1), members }], guard: guard() }
}

fn outcomes(done: &[TuneDone]) -> Vec<(ProcKey, TuneOutcome)> {
    match done {
        [TuneDone::Process { members, .. }] => members.clone(),
        other => panic!("one process answer expected: {other:?}"),
    }
}

/// One verb on one key.
fn act(os: &mut FakeTune, book: &mut UndoBook, verb: TuneVerb, k: ProcKey) -> TuneOutcome {
    let done = tune::run(os, &batch(verb, vec![k]), book, ROOT);
    outcomes(&done)[0].1
}

fn done(class: PriorityClass, throttle: Throttle) -> TuneOutcome {
    TuneOutcome::Done(tune::Reading { class: Class::Level(class), throttle: Some(throttle) })
}

fn entry(class: PriorityClass, throttle: Throttle, before: Option<PriorityClass>) -> UndoEntry {
    UndoEntry { first: Tuning { class, throttle }, before_efficiency: before }
}

/// The processes of the refusal table: (key, the refusal every change gets).
fn refused_table(os: &mut FakeTune) -> Vec<(ProcKey, TuneOutcome)> {
    use TuneRefusal::*;
    let rule = |d| TuneOutcome::Refused(Rule(Refusal::Deny(d)));
    let mut out = Vec::new();
    // Refused by the key alone: the shell, Tasks, its parent and grandparent, the dock, the idle and system processes.
    os.add(key(70, 70), "C:\\Windows\\explorer.exe", 1);
    out.push((key(70, 70), TuneOutcome::Refused(Rule(Refusal::Shell))));
    for (pid, path) in [(100, "C:\\Apps\\tasks.exe"), (90, "C:\\Apps\\launcher.exe"), (80, "C:\\Windows\\cmd.exe")] {
        os.add(key(pid, u64::from(pid)), path, 1);
        out.push((key(pid, u64::from(pid)), rule(DenyReason::OwnProcess)));
    }
    os.add(key(60, 60), "C:\\Apps\\dock.exe", 1);
    out.push((key(60, 60), rule(DenyReason::OwnProcess)));
    for pid in [0, 4] {
        os.add(key(pid, 1), "", 0);
        out.push((key(pid, 1), rule(DenyReason::OwnProcess)));
    }
    // Another session, another user, a user that cannot be read.
    os.add(key(510, 5100), "C:\\Windows\\System32\\svchost.exe", 0);
    out.push((key(510, 5100), TuneOutcome::Refused(NotYours)));
    os.app(key(511, 5110)).session = 2;
    out.push((key(511, 5110), TuneOutcome::Refused(NotYours)));
    os.app(key(512, 5120)).user = Some(false);
    out.push((key(512, 5120), TuneOutcome::Refused(NotYours)));
    os.app(key(513, 5130)).user = None;
    out.push((key(513, 5130), TuneOutcome::Refused(NotYours)));
    // Critical by flag, by an unknown flag, by name under the Windows folder, by having no image at all.
    os.app(key(520, 5200)).critical = Some(true);
    out.push((key(520, 5200), rule(DenyReason::Critical)));
    os.app(key(521, 5210)).critical = None;
    out.push((key(521, 5210), rule(DenyReason::Critical)));
    os.add(key(522, 5220), "C:\\Windows\\System32\\csrss.exe", 1).critical = None;
    out.push((key(522, 5220), rule(DenyReason::Critical)));
    for (pid, name) in [(523, "Memory Compression"), (524, "Registry"), (525, "anything")] {
        let _ = name;
        os.add(key(pid, u64::from(pid) * 10), "", 1);
        out.push((key(pid, u64::from(pid) * 10), rule(DenyReason::Critical)));
    }
    // Protected, and a protection level that cannot be read.
    os.app(key(530, 5300)).protected = Some(true);
    out.push((key(530, 5300), rule(DenyReason::Protected)));
    os.app(key(531, 5310)).protected = None;
    out.push((key(531, 5310), rule(DenyReason::Protected)));
    // The never-touch list, wherever the file is; an explorer.exe that is not the shell is on it too.
    for (pid, path, block) in [
        (540, "C:\\Windows\\System32\\dwm.exe", SuspendBlock::DesktopFreezes),
        (541, "C:\\Windows\\System32\\ctfmon.exe", SuspendBlock::TextInputFreezes),
        (542, "C:\\Windows\\System32\\audiodg.exe", SuspendBlock::SoundStops),
        (543, "C:\\Windows\\explorer.exe", SuspendBlock::DesktopFreezes),
        (544, "D:\\Copies\\SIHOST.EXE", SuspendBlock::DesktopFreezes),
    ] {
        os.add(key(pid, u64::from(pid) * 10), path, 1);
        out.push((key(pid, u64::from(pid) * 10), TuneOutcome::Refused(NeverTouch(block))));
    }
    // At Tempo reale.
    os.app(key(550, 5500)).class = Class::Realtime;
    out.push((key(550, 5500), TuneOutcome::Refused(Realtime)));
    out
}

#[test]
fn every_refusal_comes_before_any_change() {
    let changes = [
        TuneVerb::Priority(PriorityClass::High),
        TuneVerb::Priority(PriorityClass::Idle),
        TuneVerb::Efficiency(true),
        TuneVerb::Efficiency(false),
        TuneVerb::Restore,
    ];
    for verb in changes {
        let mut os = FakeTune::default();
        let table = refused_table(&mut os);
        let ok = key(500, 5000);
        os.app(ok);
        let mut book = UndoBook::default();
        // Restore needs something to put back: every key has a first state in the book.
        if verb == TuneVerb::Restore {
            for (k, _) in table.iter().chain([(ok, TuneOutcome::Gone)].iter()) {
                book.set(*k, Some(entry(PriorityClass::Normal, Throttle::Auto, None)));
            }
            os.of_pid(ok).class = Class::Level(PriorityClass::High);
        }
        let mut members: Vec<ProcKey> = table.iter().map(|(k, _)| *k).collect();
        members.push(ok);
        let got = outcomes(&tune::run(&mut os, &batch(verb, members), &mut book, ROOT));
        let last = got[got.len() - 1].1;
        let mut want = table.clone();
        want.push((ok, if verb == TuneVerb::Restore { done(PriorityClass::Normal, Throttle::Auto) } else { last }));
        assert_eq!(got, want, "{verb:?}");
        assert!(matches!(got[got.len() - 1].1, TuneOutcome::Done(_)), "{verb:?}: the plain process is changed");
        assert!(os.sets.iter().all(|s| matches!(s, Set::Class(k, _) | Set::Throttle(k, _) if *k == ok)), "{verb:?}");
        for (k, _) in &table {
            assert!(!os.set_opened(k.pid), "{verb:?}: pid {} never opened for a change", k.pid);
        }
        assert_eq!(os.opens, os.closes, "{verb:?}: every handle closed");
    }
    // With an empty book, the keys refused by the key alone are never opened at all.
    let mut os = FakeTune::default();
    let table = refused_table(&mut os);
    let members: Vec<ProcKey> = table.iter().map(|(k, _)| *k).collect();
    let high = batch(TuneVerb::Priority(PriorityClass::High), members);
    let _ = tune::run(&mut os, &high, &mut UndoBook::default(), ROOT);
    for pid in [70, 100, 90, 80, 60, 0, 4] {
        assert!(!os.opened.iter().any(|(p, _)| *p == pid), "pid {pid} is refused by its key alone");
    }
    assert!(os.sets.is_empty());
}

impl FakeTune {
    fn of_pid(&mut self, pid_key: ProcKey) -> &mut Proc {
        self.procs.get_mut(&pid_key.pid).expect("a live process")
    }
}

#[test]
fn tempo_reale_is_shown_and_never_set() {
    for l in LEVELS {
        assert_ne!(tune::win32_class(l), 0x100, "{l:?} maps to REALTIME_PRIORITY_CLASS");
        assert_eq!(Class::from_win32(tune::win32_class(l)), Some(Class::Level(l)));
    }
    assert_eq!(Class::from_win32(0x100), Some(Class::Realtime));
    assert_eq!(Class::from_win32(0), None);
    assert_eq!(Class::from_win32(0x41), None);
    let mut os = FakeTune::default();
    let k = key(500, 5000);
    os.app(k).class = Class::Realtime;
    let mut book = UndoBook::default();
    assert_eq!(
        act(&mut os, &mut book, TuneVerb::Read, k),
        TuneOutcome::Done(tune::Reading { class: Class::Realtime, throttle: Some(Throttle::Auto) })
    );
    book.set(k, Some(entry(PriorityClass::Normal, Throttle::Auto, Some(PriorityClass::Normal))));
    for verb in [
        TuneVerb::Priority(PriorityClass::High),
        TuneVerb::Priority(PriorityClass::Normal),
        TuneVerb::Efficiency(true),
        TuneVerb::Efficiency(false),
        TuneVerb::Restore,
    ] {
        assert_eq!(act(&mut os, &mut book, verb, k), TuneOutcome::Refused(TuneRefusal::Realtime), "{verb:?}");
    }
    assert!(os.sets.is_empty() && !os.set_opened(k.pid), "nothing is changed");
    assert!(book.get(k).is_some(), "what the session can put back stays");
}

#[test]
fn restore_puts_back_exactly_what_was_there() {
    use PriorityClass::*;
    let mut os = FakeTune::default();
    let k = key(500, 5000);
    let p = os.app(k);
    p.class = Class::Level(AboveNormal);
    p.throttle = Ok(Throttle::Off);
    let mut book = UndoBook::default();
    assert_eq!(act(&mut os, &mut book, TuneVerb::Priority(High), k), done(High, Throttle::Off));
    assert_eq!(book.get(k), Some(&entry(AboveNormal, Throttle::Off, None)));
    assert_eq!(act(&mut os, &mut book, TuneVerb::Efficiency(true), k), done(Idle, Throttle::On));
    assert_eq!(book.get(k), Some(&entry(AboveNormal, Throttle::Off, Some(High))));
    assert!(book.get(k).is_some_and(UndoEntry::efficiency));
    assert_eq!(act(&mut os, &mut book, TuneVerb::Restore, k), done(AboveNormal, Throttle::Off));
    assert_eq!(os.state(500), (Class::Level(AboveNormal), Ok(Throttle::Off)));
    assert!(book.is_empty(), "nothing left to put back");
    assert_eq!(
        os.sets,
        [
            Set::Class(k, High),
            Set::Class(k, Idle),
            Set::Throttle(k, Throttle::On),
            Set::Class(k, AboveNormal),
            Set::Throttle(k, Throttle::Off),
        ]
    );
    // A second Restore has nothing to put back and changes nothing.
    assert_eq!(act(&mut os, &mut book, TuneVerb::Restore, k), TuneOutcome::Refused(TuneRefusal::NothingToRestore));
    assert_eq!(os.sets.len(), 5);
}

#[test]
fn efficiency_off_puts_back_the_class_it_had_before() {
    use PriorityClass::*;
    let k = key(500, 5000);
    // A level, efficiency on, efficiency off: the level comes back, and Restore still offers the first state.
    let mut os = FakeTune::default();
    os.app(k);
    let mut book = UndoBook::default();
    act(&mut os, &mut book, TuneVerb::Priority(BelowNormal), k);
    assert_eq!(act(&mut os, &mut book, TuneVerb::Efficiency(true), k), done(Idle, Throttle::On));
    assert_eq!(act(&mut os, &mut book, TuneVerb::Efficiency(false), k), done(BelowNormal, Throttle::Auto));
    assert_eq!(book.get(k), Some(&entry(Normal, Throttle::Auto, None)));
    assert!(!book.get(k).is_some_and(UndoEntry::efficiency));
    // A level chosen while efficiency mode is on is the class off puts back.
    let mut os = FakeTune::default();
    os.app(k);
    let mut book = UndoBook::default();
    act(&mut os, &mut book, TuneVerb::Efficiency(true), k);
    assert_eq!(act(&mut os, &mut book, TuneVerb::Priority(High), k), done(High, Throttle::On));
    assert_eq!(act(&mut os, &mut book, TuneVerb::Efficiency(false), k), done(High, Throttle::Auto));
    // On twice keeps the first earlier class.
    let mut os = FakeTune::default();
    os.app(k).class = Class::Level(AboveNormal);
    let mut book = UndoBook::default();
    act(&mut os, &mut book, TuneVerb::Efficiency(true), k);
    act(&mut os, &mut book, TuneVerb::Efficiency(true), k);
    assert_eq!(act(&mut os, &mut book, TuneVerb::Efficiency(false), k), done(AboveNormal, Throttle::Auto));
    assert!(book.is_empty(), "back where it was");
    // Efficiency set by something else (Idle and throttled, no earlier class in the book): off sets Normal, and
    // Restore puts the other program's state back.
    let mut os = FakeTune::default();
    let p = os.app(k);
    p.class = Class::Level(Idle);
    p.throttle = Ok(Throttle::On);
    let mut book = UndoBook::default();
    assert_eq!(act(&mut os, &mut book, TuneVerb::Efficiency(false), k), done(Normal, Throttle::Auto));
    assert_eq!(book.get(k), Some(&entry(Idle, Throttle::On, None)));
    assert_eq!(act(&mut os, &mut book, TuneVerb::Restore, k), done(Idle, Throttle::On));
    // On over that state keeps no earlier class: off sets Normal, not the Idle something else chose.
    let mut book = UndoBook::default();
    act(&mut os, &mut book, TuneVerb::Efficiency(true), k);
    assert_eq!(book.get(k), Some(&entry(Idle, Throttle::On, Some(Normal))));
    assert_eq!(act(&mut os, &mut book, TuneVerb::Efficiency(false), k), done(Normal, Throttle::Auto));
}

#[test]
fn back_where_it_was_leaves_nothing_to_restore() {
    use PriorityClass::*;
    let k = key(500, 5000);
    let mut os = FakeTune::default();
    os.app(k);
    let mut book = UndoBook::default();
    act(&mut os, &mut book, TuneVerb::Priority(High), k);
    assert!(book.get(k).is_some());
    act(&mut os, &mut book, TuneVerb::Priority(Normal), k);
    assert!(book.is_empty());
    act(&mut os, &mut book, TuneVerb::Efficiency(true), k);
    assert!(book.get(k).is_some_and(UndoEntry::efficiency));
    act(&mut os, &mut book, TuneVerb::Efficiency(false), k);
    assert!(book.is_empty());
    assert_eq!(act(&mut os, &mut book, TuneVerb::Restore, k), TuneOutcome::Refused(TuneRefusal::NothingToRestore));
}

#[test]
fn a_reused_pid_is_refused_and_its_entry_forgotten() {
    let mut os = FakeTune::default();
    // The row's key says pid 10 was created at 1000; pid 10 now belongs to a process created at 5000.
    os.app(key(10, 5000));
    let stale = key(10, 1000);
    let mut book = UndoBook::default();
    book.set(stale, Some(entry(PriorityClass::High, Throttle::Auto, None)));
    assert_eq!(act(&mut os, &mut book, TuneVerb::Restore, stale), TuneOutcome::Gone);
    assert!(os.sets.is_empty() && !os.set_opened(10), "the new process is never changed");
    assert!(book.is_empty());
    for verb in [TuneVerb::Read, TuneVerb::Priority(PriorityClass::Idle), TuneVerb::Efficiency(true)] {
        assert_eq!(act(&mut os, &mut book, verb, stale), TuneOutcome::Gone, "{verb:?}");
    }
    assert!(os.sets.is_empty());
    // Gone altogether.
    assert_eq!(act(&mut os, &mut book, TuneVerb::Priority(PriorityClass::High), key(11, 1100)), TuneOutcome::Gone);
    assert_eq!(os.opens, os.closes);
}

#[test]
fn entries_die_with_their_process() {
    let mut os = FakeTune::default();
    let (live, gone, reused) = (key(12, 1200), key(11, 1100), key(13, 1300));
    let (closed, other) = (key(14, 1400), key(15, 1500));
    os.app(live);
    os.app(key(13, 9999));
    os.app(closed).open_error = Some(5);
    os.app(other);
    let mut book = UndoBook::default();
    for k in [live, gone, reused, closed] {
        book.set(k, Some(entry(PriorityClass::Normal, Throttle::Auto, None)));
    }
    // Any change, on another process, drops the entries whose key names no live process; one Tasks may not open
    // keeps its entry.
    act(&mut os, &mut book, TuneVerb::Priority(PriorityClass::High), other);
    assert!(book.get(live).is_some() && book.get(closed).is_some());
    assert!(book.get(gone).is_none() && book.get(reused).is_none());
    assert_eq!(book.len(), 3, "live, closed and the new change");
    // A read changes nothing, the book included.
    let before = book.clone();
    act(&mut os, &mut book, TuneVerb::Read, live);
    assert_eq!(book, before);
    assert_eq!(os.opens, os.closes);
}

#[test]
fn a_change_is_whole_or_not_made() {
    use PriorityClass::*;
    let k = key(500, 5000);
    // The throttling fails after the class was set: the class is put back, the book is unchanged.
    let mut os = FakeTune::default();
    os.app(k).throttle_error = Some(31);
    let mut book = UndoBook::default();
    assert_eq!(act(&mut os, &mut book, TuneVerb::Efficiency(true), k), TuneOutcome::Failed(31));
    assert_eq!(os.state(500), (Class::Level(Normal), Ok(Throttle::Auto)));
    assert_eq!(os.sets, [Set::Class(k, Idle), Set::Class(k, Normal)]);
    assert!(book.is_empty());
    // Windows refuses the handle that may change it (an elevated process): needs administrator, nothing changed.
    let mut os = FakeTune::default();
    os.app(k).set_open_error = Some(5);
    assert_eq!(act(&mut os, &mut book, TuneVerb::Priority(High), k), TuneOutcome::NeedsAdmin);
    assert!(os.sets.is_empty() && book.is_empty());
    // Windows refuses the change itself.
    let mut os = FakeTune::default();
    os.app(k).class_error = Some(5);
    assert_eq!(act(&mut os, &mut book, TuneVerb::Priority(High), k), TuneOutcome::NeedsAdmin);
    os.of_pid(k).class_error = Some(1);
    assert_eq!(act(&mut os, &mut book, TuneVerb::Priority(High), k), TuneOutcome::Failed(1));
    assert!(os.sets.is_empty() && book.is_empty());
    // Not even a query handle: needs administrator; the throttling unreadable: Auto is the first state.
    let mut os = FakeTune::default();
    os.app(k).open_error = Some(5);
    assert_eq!(act(&mut os, &mut book, TuneVerb::Read, k), TuneOutcome::NeedsAdmin);
    let mut os = FakeTune::default();
    os.app(k).throttle = Err(87);
    assert_eq!(
        act(&mut os, &mut book, TuneVerb::Priority(High), k),
        TuneOutcome::Done(tune::Reading { class: Class::Level(High), throttle: None })
    );
    assert_eq!(book.get(k), Some(&entry(Normal, Throttle::Auto, None)));
    assert_eq!(os.opens, os.closes);
}

#[test]
fn members_are_judged_one_by_one() {
    let mut os = FakeTune::default();
    let (a, b, critical) = (key(500, 5000), key(501, 5010), key(502, 5020));
    os.app(a);
    os.app(b);
    os.app(critical).critical = Some(true);
    let mut book = UndoBook::default();
    let mut tb = batch(TuneVerb::Priority(PriorityClass::BelowNormal), vec![a, critical, a, b]);
    tb.targets.push(TuneTarget { row: RowKey(2), members: vec![key(503, 5030)] });
    let done = tune::run(&mut os, &tb, &mut book, ROOT);
    let below = self::done(PriorityClass::BelowNormal, Throttle::Auto);
    let critical_refused = TuneOutcome::Refused(TuneRefusal::Rule(Refusal::Deny(DenyReason::Critical)));
    assert_eq!(
        done,
        [
            TuneDone::Process {
                row: RowKey(1),
                verb: tb.verb,
                members: vec![(a, below), (critical, critical_refused), (b, below)],
            },
            TuneDone::Process { row: RowKey(2), verb: tb.verb, members: vec![(key(503, 5030), TuneOutcome::Gone)] },
        ],
        "each key once, in member order; one answer per target"
    );
    assert_eq!(book.len(), 2);
}

#[test]
fn a_read_applies_no_rule_but_the_key() {
    let mut os = FakeTune::default();
    let mut book = UndoBook::default();
    os.add(key(70, 70), "C:\\Windows\\explorer.exe", 1);
    os.add(key(510, 5100), "C:\\Windows\\System32\\svchost.exe", 0).class = Class::Level(PriorityClass::High);
    os.add(key(60, 60), "C:\\Apps\\dock.exe", 1).throttle = Ok(Throttle::On);
    let read = |c, t| TuneOutcome::Done(tune::Reading { class: Class::Level(c), throttle: Some(t) });
    assert_eq!(act(&mut os, &mut book, TuneVerb::Read, key(70, 70)), read(PriorityClass::Normal, Throttle::Auto));
    assert_eq!(act(&mut os, &mut book, TuneVerb::Read, key(510, 5100)), read(PriorityClass::High, Throttle::Auto));
    assert_eq!(act(&mut os, &mut book, TuneVerb::Read, key(60, 60)), read(PriorityClass::Normal, Throttle::On));
    assert!(os.sets.is_empty() && os.opened.iter().all(|(_, set)| !set), "a read opens nothing that may change");
    assert!(book.is_empty());
}

#[test]
fn the_book_is_capped() {
    let mut os = FakeTune::default();
    let mut book = UndoBook::default();
    for i in 0..BOOK_CAP as u32 {
        let k = key(1000 + i, 1);
        os.app(k);
        book.set(k, Some(entry(PriorityClass::Normal, Throttle::Auto, None)));
    }
    let new = key(9000, 1);
    os.app(new);
    assert_eq!(
        act(&mut os, &mut book, TuneVerb::Priority(PriorityClass::High), new),
        TuneOutcome::Refused(TuneRefusal::BookFull)
    );
    assert!(os.sets.is_empty(), "a change that could not be undone is not made");
    // A process already in the book still changes, and a change that leaves nothing to put back is made too.
    let known = key(1000, 1);
    assert!(matches!(act(&mut os, &mut book, TuneVerb::Priority(PriorityClass::High), known), TuneOutcome::Done(_)));
    assert!(matches!(act(&mut os, &mut book, TuneVerb::Priority(PriorityClass::Normal), new), TuneOutcome::Done(_)));
    assert_eq!(book.len(), BOOK_CAP);
}

fn facts(pid: u32, image: &str, session: u32) -> TargetFacts {
    TargetFacts {
        key: key(pid, u64::from(pid)),
        live_created: Some(u64::from(pid)),
        session,
        image_name: image.to_string(),
        has_image_path: true,
        under_system_root: false,
        critical_flag: None,
        protected: false,
        hosts_reboot_service: false,
    }
}

#[test]
fn the_menu_asks_the_same_rules_before_it_offers() {
    let g = guard();
    // What the frame knows: an unknown critical flag is not refused here (the act thread refuses it).
    assert_eq!(tune::refusal(&facts(500, "orbit.exe", 1), &g), None);
    assert_eq!(tune::refusal(&facts(70, "explorer.exe", 1), &g), Some(TuneRefusal::Rule(Refusal::Shell)));
    assert_eq!(tune::refusal(&facts(501, "svchost.exe", 0), &g), Some(TuneRefusal::NotYours));
    assert_eq!(tune::refusal(&facts(502, "orbit.exe", 2), &g), Some(TuneRefusal::NotYours));
    assert_eq!(
        tune::refusal(&facts(80, "cmd.exe", 1), &g),
        Some(TuneRefusal::Rule(Refusal::Deny(DenyReason::OwnProcess))),
        "our grandparent"
    );
    let own = Some(TuneRefusal::Rule(Refusal::Deny(DenyReason::OwnProcess)));
    assert_eq!(tune::refusal(&facts(60, "dock.exe", 1), &g), own, "the dock");
    assert_eq!(
        tune::refusal(&facts(503, "dwm.exe", 1), &g),
        Some(TuneRefusal::NeverTouch(SuspendBlock::DesktopFreezes))
    );
    let mut flagged = facts(504, "orbit.exe", 1);
    flagged.critical_flag = Some(true);
    assert_eq!(tune::refusal(&flagged, &g), Some(TuneRefusal::Rule(Refusal::Deny(DenyReason::Critical))));
    let mut minimal = facts(505, "Memory Compression", 1);
    minimal.has_image_path = false;
    assert_eq!(tune::refusal(&minimal, &g), Some(TuneRefusal::Rule(Refusal::Deny(DenyReason::Critical))));
    let mut gone = facts(506, "orbit.exe", 1);
    gone.live_created = None;
    assert_eq!(tune::refusal(&gone, &g), Some(TuneRefusal::Rule(Refusal::Deny(DenyReason::Gone))));
    // The menu's form adds a process a medium process may not end.
    let limited = MemberFacts { target: facts(507, "orbit.exe", 1), can_terminate: false };
    assert_eq!(tune::menu_refusal(&limited, &g), Some(TuneRefusal::Rule(Refusal::Limited)));
    let plain = MemberFacts { target: facts(507, "orbit.exe", 1), can_terminate: true };
    assert_eq!(tune::menu_refusal(&plain, &g), None);
}

#[test]
fn throttle_masks_touch_only_the_execution_speed_bit() {
    assert_eq!(Throttle::of_masks(0, 0), Throttle::Auto);
    assert_eq!(Throttle::of_masks(0, 1), Throttle::Auto);
    assert_eq!(Throttle::of_masks(1, 1), Throttle::On);
    assert_eq!(Throttle::of_masks(1, 0), Throttle::Off);
    assert_eq!(Throttle::of_masks(4, 4), Throttle::Auto, "another mechanism's bit alone");
    // IGNORE_TIMER_RESOLUTION (4) stays as it was.
    assert_eq!(Throttle::On.into_masks(4, 4), (5, 5));
    assert_eq!(Throttle::Off.into_masks(4, 4), (5, 4));
    assert_eq!(Throttle::Auto.into_masks(5, 5), (4, 4));
    for t in [Throttle::Auto, Throttle::On, Throttle::Off] {
        let (c, s) = t.into_masks(4, 0);
        assert_eq!(Throttle::of_masks(c, s), t);
    }
}

#[test]
fn the_executor_seam_records_and_answers_from_its_book() {
    let rec = RecordingExecutor::default();
    let k = key(500, 5000);
    let tb = batch(TuneVerb::Efficiency(true), vec![k]);
    rec.tune(tb.clone());
    let req = RestartReq { row: RowKey(3), shell: key(70, 70), guard: guard() };
    rec.restart_explorer(req.clone());
    assert_eq!(*rec.tunes.lock().unwrap(), [tb]);
    assert_eq!(*rec.restarts.lock().unwrap(), [req]);
    assert_eq!(rec.undo_entry(k), None);
    let e = entry(PriorityClass::High, Throttle::Auto, Some(PriorityClass::High));
    rec.book.lock().unwrap().set(k, Some(e));
    assert_eq!(rec.undo_entry(k), Some(e));
    assert_eq!(rec.undo_entry(key(500, 5001)), None, "a reused pid finds nothing");
    // An executor that only ends processes: the new calls do nothing and know nothing.
    struct EndsOnly;
    impl Executor for EndsOnly {
        fn submit(&self, _: Batch) {}
    }
    let x: &dyn Executor = &EndsOnly;
    x.tune(batch(TuneVerb::Restore, vec![k]));
    x.restart_explorer(RestartReq { row: RowKey(3), shell: key(70, 70), guard: guard() });
    assert_eq!(x.undo_entry(k), None);
}

/// The shell of the restart table: pid 70, its window and process as the clock goes.
struct FakeShell {
    now: u64,
    shell: ProcKey,
    path: String,
    session: u32,
    critical: Option<bool>,
    level: Option<Integrity>,
    open_error: Option<u32>,
    created: u64,
    terminate_error: Option<u32>,
    /// The old shell's process ends when it is ended (false: its window stays).
    exits: bool,
    /// Before the old shell is ended, the shell window's owner (Some(70) unless a test says otherwise).
    window_before: Option<u32>,
    /// From these many ms after the end, the shell window belongs to this pid.
    windows_after: Vec<(u64, u32)>,
    /// From these many ms after the end, an explorer.exe Windows started is running.
    explorer_after: Option<u64>,
    start_error: Option<u32>,
    ended_at: Option<u64>,
    started: Vec<String>,
    opens: u32,
    closes: u32,
}

impl FakeShell {
    fn new() -> FakeShell {
        FakeShell {
            now: 1_000,
            shell: key(70, 70),
            path: "C:\\Windows\\explorer.exe".into(),
            session: 1,
            critical: Some(false),
            level: Some(Integrity::Medium),
            open_error: None,
            created: 70,
            terminate_error: None,
            exits: true,
            window_before: Some(70),
            windows_after: Vec::new(),
            explorer_after: None,
            start_error: None,
            ended_at: None,
            started: Vec::new(),
            opens: 0,
            closes: 0,
        }
    }

    fn since_end(&self) -> Option<u64> {
        self.ended_at.map(|t| self.now - t)
    }
}

impl ShellOs for FakeShell {
    fn shell_pid(&mut self) -> Option<u32> {
        let Some(after) = self.since_end() else { return self.window_before };
        let newest = self.windows_after.iter().filter(|(at, _)| *at <= after).max_by_key(|(at, _)| *at);
        match newest {
            Some(&(_, pid)) => Some(pid),
            None if self.exits => None,
            None => self.window_before,
        }
    }
    fn open(&mut self, pid: u32) -> Result<OsHandle, u32> {
        assert_eq!(pid, self.shell.pid, "only the shell's pid is opened");
        if let Some(code) = self.open_error {
            return Err(code);
        }
        self.opens += 1;
        Ok(OsHandle(1))
    }
    fn created(&mut self, _: OsHandle) -> Option<u64> {
        Some(self.created)
    }
    fn session(&mut self, _: u32) -> Option<u32> {
        Some(self.session)
    }
    fn image_path(&mut self, _: OsHandle) -> Result<String, u32> {
        Ok(self.path.clone())
    }
    fn critical(&mut self, _: OsHandle) -> Option<bool> {
        self.critical
    }
    fn terminate(&mut self, _: OsHandle) -> Result<(), u32> {
        if let Some(code) = self.terminate_error {
            return Err(code);
        }
        assert!(self.ended_at.is_none(), "ended twice");
        self.ended_at = Some(self.now);
        Ok(())
    }
    fn wait_exit(&mut self, _: OsHandle, ms: u32) -> bool {
        self.now += if self.exits { 40 } else { u64::from(ms) };
        self.exits
    }
    fn close(&mut self, _: OsHandle) {
        self.closes += 1;
    }
    fn now_ms(&mut self) -> u64 {
        self.now
    }
    fn sleep_ms(&mut self, ms: u32) {
        self.now += u64::from(ms);
    }
    fn system_time(&mut self) -> u64 {
        self.now * 10_000
    }
    fn explorer_since(&mut self, exe: &str, since: u64, session: u32) -> bool {
        assert_eq!((exe, session), ("C:\\Windows\\explorer.exe", self.session));
        assert_eq!(Some(since), self.ended_at.map(|t| t * 10_000), "since: the time the shell was ended");
        match (self.explorer_after, self.since_end()) {
            (Some(at), Some(after)) => after >= at,
            _ => false,
        }
    }
    fn start_explorer(&mut self, exe: &str) -> Result<(), u32> {
        assert!(self.ended_at.is_some(), "started before the old shell was ended");
        assert_eq!(self.shell_pid(), None, "started while a shell window stands");
        self.started.push(exe.to_string());
        self.start_error.map_or(Ok(()), Err)
    }
    fn own_level(&mut self) -> Option<Integrity> {
        self.level
    }
}

fn restart_of(os: &mut FakeShell, root: &str) -> RestartOutcome {
    let r = RestartReq { row: RowKey(7), shell: key(70, 70), guard: guard() };
    let out = tune::restart(os, &r, root);
    assert_eq!(os.opens, os.closes, "every handle closed");
    out
}

#[test]
fn restart_decision_table() {
    let explorer = "C:\\Windows\\explorer.exe";
    // Windows brings the shell back in time: nothing is started.
    let mut os = FakeShell::new();
    os.windows_after = vec![(1_200, 4_242)];
    assert_eq!(restart_of(&mut os, ROOT), RestartOutcome::Back);
    assert!(os.started.is_empty() && os.ended_at.is_some());
    assert!(os.since_end().is_some_and(|t| t < tune::RESTART_WAIT_MS));
    // Never back, and nothing on its way: Tasks starts the one explorer.exe of the Windows folder, after the wait.
    let mut os = FakeShell::new();
    assert_eq!(restart_of(&mut os, ROOT), RestartOutcome::Started);
    assert_eq!(os.started, [explorer]);
    assert!(os.since_end().is_some_and(|t| t >= tune::RESTART_WAIT_MS));
    // A root with a trailing backslash names the same file.
    let mut os = FakeShell::new();
    assert_eq!(restart_of(&mut os, "C:\\Windows\\"), RestartOutcome::Started);
    assert_eq!(os.started, [explorer]);
    // Slow: Windows started explorer.exe, whose window comes after the wait: Tasks waits and starts none.
    let mut os = FakeShell::new();
    os.explorer_after = Some(3_000);
    os.windows_after = vec![(9_000, 4_242)];
    assert_eq!(restart_of(&mut os, ROOT), RestartOutcome::Back);
    assert!(os.started.is_empty());
    // Slow and never a window: still none started (never two shells), and the wait ends.
    let mut os = FakeShell::new();
    os.explorer_after = Some(3_000);
    assert_eq!(restart_of(&mut os, ROOT), RestartOutcome::Slow);
    assert!(os.started.is_empty());
    let waited = os.since_end().unwrap_or(0);
    assert!((tune::RESTART_WAIT_MS + tune::RESTART_SLOW_MS..16_000).contains(&waited), "{waited}");
    // Never back and explorer.exe cannot be started: the code, so the UI can say there is no shell.
    let mut os = FakeShell::new();
    os.start_error = Some(2);
    assert_eq!(restart_of(&mut os, ROOT), RestartOutcome::NoShell(2));
    // The old shell's window still stands (its process never ended): nothing is started.
    let mut os = FakeShell::new();
    os.exits = false;
    assert_eq!(restart_of(&mut os, ROOT), RestartOutcome::Failed(tune::WAIT_TIMEOUT));
    assert!(os.started.is_empty());
    // The shell is Tasks' own parent (started from the desktop): it restarts all the same.
    let mut os = FakeShell::new();
    os.windows_after = vec![(500, 4_242)];
    let mut g = guard();
    g.helper.parent = key(70, 70);
    let r = RestartReq { row: RowKey(7), shell: key(70, 70), guard: g };
    assert_eq!(tune::restart(&mut os, &r, ROOT), RestartOutcome::Back);
}

#[test]
fn restart_refuses_whatever_is_not_the_shell() {
    let not_shell = RestartOutcome::Refused(RestartRefusal::NotShell);
    let nothing_ended = |os: &FakeShell| os.ended_at.is_none() && os.started.is_empty();
    // Another process owns the shell window now, or there is none.
    for window in [Some(71), None] {
        let mut os = FakeShell::new();
        os.window_before = window;
        assert_eq!(restart_of(&mut os, ROOT), not_shell, "{window:?}");
        assert!(nothing_ended(&os));
    }
    // An explorer.exe that is not the Windows folder's.
    for path in ["C:\\Windows\\System32\\explorer.exe", "C:\\Apps\\explorer.exe", "D:\\Windows\\explorer.exe", ""] {
        let mut os = FakeShell::new();
        os.path = path.into();
        assert_eq!(restart_of(&mut os, ROOT), not_shell, "{path}");
        assert!(nothing_ended(&os));
    }
    let mut os = FakeShell::new();
    os.path = "c:\\windows\\EXPLORER.EXE".into();
    os.windows_after = vec![(100, 4_242)];
    assert_eq!(restart_of(&mut os, ROOT), RestartOutcome::Back, "the Windows folder in any case");
    // No Windows folder known, or a key that is not the frame's shell: nothing is even opened.
    let mut os = FakeShell::new();
    assert_eq!(restart_of(&mut os, ""), not_shell);
    let r = RestartReq { row: RowKey(7), shell: key(71, 71), guard: guard() };
    assert_eq!(tune::restart(&mut os, &r, ROOT), not_shell);
    assert_eq!(os.opens, 0);
    // Tasks with administrator rights (or unknown ones): explorer.exe would not run with the user's.
    for level in [Some(Integrity::High), Some(Integrity::System), Some(Integrity::Low), None] {
        let mut os = FakeShell::new();
        os.level = level;
        assert_eq!(restart_of(&mut os, ROOT), RestartOutcome::Refused(RestartRefusal::Elevated), "{level:?}");
        assert_eq!(os.opens, 0);
    }
    // Gone: the pid is free or names a later process.
    let mut os = FakeShell::new();
    os.open_error = Some(87);
    assert_eq!(restart_of(&mut os, ROOT), RestartOutcome::Gone);
    let mut os = FakeShell::new();
    os.created = 7_000;
    assert_eq!(restart_of(&mut os, ROOT), RestartOutcome::Gone);
    assert!(nothing_ended(&os));
    // Another session; a critical flag set or unknown.
    let mut os = FakeShell::new();
    os.session = 2;
    assert_eq!(
        restart_of(&mut os, ROOT),
        RestartOutcome::Refused(RestartRefusal::Rule(Refusal::Deny(DenyReason::OtherSession)))
    );
    for flag in [Some(true), None] {
        let mut os = FakeShell::new();
        os.critical = flag;
        assert_eq!(
            restart_of(&mut os, ROOT),
            RestartOutcome::Refused(RestartRefusal::Rule(Refusal::Deny(DenyReason::Critical))),
            "{flag:?}"
        );
        assert!(nothing_ended(&os));
    }
    // Windows refuses to end it, or ending it fails: nothing is started.
    let mut os = FakeShell::new();
    os.open_error = Some(5);
    assert_eq!(restart_of(&mut os, ROOT), RestartOutcome::NeedsAdmin);
    let mut os = FakeShell::new();
    os.terminate_error = Some(5);
    assert_eq!(restart_of(&mut os, ROOT), RestartOutcome::NeedsAdmin);
    let mut os = FakeShell::new();
    os.terminate_error = Some(1);
    assert_eq!(restart_of(&mut os, ROOT), RestartOutcome::Failed(1));
    assert!(os.started.is_empty());
}

fn ci() -> bool {
    std::env::var_os("CI").is_some()
}

/// target/<profile>/examples/<name>.exe beside this test's deps folder; the test fails when it was not built.
fn example(name: &str) -> PathBuf {
    let exe = std::env::current_exe().expect("the test's own path");
    let dir = exe.parent().and_then(|deps| deps.parent()).expect("the test's target/<profile> folder");
    let p = dir.join("examples").join(format!("{name}.exe"));
    assert!(p.is_file(), "{} is missing: cargo build -p tasks --examples --locked", p.display());
    p
}

fn snapshot() -> ProcTable {
    let mut t = ProcTable::new();
    SnapshotReader::new().read(&mut t).expect("a snapshot");
    t
}

/// The system, on a testee child this test starts and nothing else (CI only, as every test that starts a process):
/// each level set and read back, efficiency on and off, a change undone exactly, then the child is ended.
#[test]
fn a_testee_takes_every_level_and_efficiency_mode() {
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    if !ci() {
        return;
    }
    let exe = example("testee");
    let mut child = Command::new(&exe)
        .args(["--idle", "--secs", "60"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .expect("the testee starts");
    let t = snapshot();
    let k = t.find_pid(child.id()).map(|r| r.key).expect("the testee in a snapshot");
    let me = std::process::id();
    let session = t.find_pid(me).map_or(1, |r| r.session);
    let g = access::guard(&t, &PathMap::default(), me, None, session, None);
    let mut os = Win32Tune::new();
    let mut book = UndoBook::default();
    let mut act = |verb, book: &mut UndoBook| {
        let b = TuneBatch { verb, targets: vec![TuneTarget { row: RowKey(1), members: vec![k] }], guard: g.clone() };
        let done = tune::run(&mut os, &b, book, "");
        match outcomes(&done)[..] {
            [(key, TuneOutcome::Done(r))] if key == k => r,
            ref other => panic!("{verb:?}: {other:?}"),
        }
    };
    let start = act(TuneVerb::Read, &mut book);
    for level in LEVELS {
        assert_eq!(act(TuneVerb::Priority(level), &mut book).class, Class::Level(level), "{level:?}");
        assert_eq!(act(TuneVerb::Read, &mut book).class, Class::Level(level), "{level:?} read back");
    }
    let on = act(TuneVerb::Efficiency(true), &mut book);
    assert_eq!(on.class, Class::Level(PriorityClass::Idle));
    assert!(on.efficiency() != Some(false), "throttled, where Windows says");
    assert!(book.get(k).is_some_and(UndoEntry::efficiency));
    let off = act(TuneVerb::Efficiency(false), &mut book);
    assert_eq!(off.class, Class::Level(PriorityClass::Idle), "the class before: the last level set");
    assert!(off.efficiency() != Some(true));
    act(TuneVerb::Priority(PriorityClass::High), &mut book);
    act(TuneVerb::Efficiency(true), &mut book);
    act(TuneVerb::Restore, &mut book);
    assert_eq!(act(TuneVerb::Read, &mut book), start, "restored exactly");
    assert!(book.is_empty());
    let _ = child.kill();
    let _ = child.wait();
}
