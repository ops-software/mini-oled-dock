//! Priority, efficiency mode and their undo, and the restart of Windows Explorer: a pure core over two seams (TuneOs for
//! one process, ShellOs for the shell) so tests drive every rule with fakes; the Win32 forms run only on a 'tasks-act'
//! thread (exec.rs). Tempo reale is never set: PriorityClass, the only level a change can name, has no such value, and a
//! process found at it is shown and never changed. Every change is checked by its key alone before anything is opened,
//! then again on fresh facts read through a new handle just before it is made, and recorded in this session's undo
//! book so the same menu can put back what the process had.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use oled_sys::admin::policy::{check_target, HelperFacts, TargetFacts, TargetVerb};
use oled_sys::pipe::{current_user_sid, user_sid_of_pid, Integrity};
use oled_sysmon::{ProcKey, ProcTable, SnapshotReader};
use oled_trust::frame::admin::DenyReason;
pub use oled_trust::frame::admin::PriorityClass;
use oled_ui::model::RowKey;
use windows::core::{HSTRING, PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, GetLastError, FILETIME, WAIT_OBJECT_0};
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::System::Threading::{
    CreateProcessW, GetPriorityClass, GetProcessInformation, OpenProcess, ProcessPowerThrottling,
    ProcessProtectionLevelInfo, SetPriorityClass, SetProcessInformation, WaitForSingleObject,
    ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW, HIGH_PRIORITY_CLASS,
    IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS, PROCESS_ACCESS_RIGHTS, PROCESS_CREATION_FLAGS, PROCESS_INFORMATION,
    PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
    PROCESS_PROTECTION_LEVEL_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, PROTECTION_LEVEL_NONE, REALTIME_PRIORITY_CLASS, STARTUPINFOW,
};
use windows::Win32::UI::WindowsAndMessaging::GetShellWindow;

use super::{handle, thread_pid, KillGuard, Os, OsHandle, Win32Os, INVALID_PARAMETER};
use crate::app::access::{self, MemberFacts, Prober, Refusal, Win32Prober, ACCESS_DENIED};
use crate::model::classify::{never_suspend, path_class, PathClass, SuspendBlock};

/// ERROR_INVALID_DATA: a priority class outside the six Windows defines.
pub const INVALID_DATA: u32 = 13;
/// WAIT_TIMEOUT: the old shell's window still stands after the wait (its process never ended).
pub const WAIT_TIMEOUT: u32 = 258;
/// The most processes the undo book holds; a change to one more is refused (every change stays undoable).
pub const BOOK_CAP: usize = 1024;
/// How long Windows has to bring a shell window back after the old shell ended.
pub const RESTART_WAIT_MS: u64 = 5_000;
/// How much longer a new explorer.exe that Windows started has to make its window before nothing more is done.
pub const RESTART_SLOW_MS: u64 = 10_000;
/// How often the shell window is looked for while waiting.
pub const RESTART_POLL_MS: u32 = 100;
/// How long the old shell has to exit once it was ended (part of the wait).
const EXIT_WAIT_MS: u32 = 2_000;

/// A priority class as Windows reports it: one of the five levels Tasks can set, or Tempo reale, which it only shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Class {
    Level(PriorityClass),
    Realtime,
}

impl Class {
    /// GetPriorityClass's value; None for 0 (the call failed) and any value outside the six classes.
    pub fn from_win32(v: u32) -> Option<Class> {
        let level = |l| Some(Class::Level(l));
        match v {
            x if x == IDLE_PRIORITY_CLASS.0 => level(PriorityClass::Idle),
            x if x == BELOW_NORMAL_PRIORITY_CLASS.0 => level(PriorityClass::BelowNormal),
            x if x == NORMAL_PRIORITY_CLASS.0 => level(PriorityClass::Normal),
            x if x == ABOVE_NORMAL_PRIORITY_CLASS.0 => level(PriorityClass::AboveNormal),
            x if x == HIGH_PRIORITY_CLASS.0 => level(PriorityClass::High),
            x if x == REALTIME_PRIORITY_CLASS.0 => Some(Class::Realtime),
            _ => None,
        }
    }
}

/// The value SetPriorityClass takes for a level; never REALTIME_PRIORITY_CLASS, which no level maps to.
pub fn win32_class(l: PriorityClass) -> u32 {
    match l {
        PriorityClass::Idle => IDLE_PRIORITY_CLASS.0,
        PriorityClass::BelowNormal => BELOW_NORMAL_PRIORITY_CLASS.0,
        PriorityClass::Normal => NORMAL_PRIORITY_CLASS.0,
        PriorityClass::AboveNormal => ABOVE_NORMAL_PRIORITY_CLASS.0,
        PriorityClass::High => HIGH_PRIORITY_CLASS.0,
    }
}

/// The execution-speed part of a process's power throttling (ProcessPowerThrottling).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Throttle {
    /// Windows decides (the bit is not in the control mask): how every process starts.
    Auto,
    /// Throttled (EcoQoS): efficiency mode.
    On,
    /// Never throttled.
    Off,
}

impl Throttle {
    /// The state of the execution-speed bit in a PROCESS_POWER_THROTTLING_STATE's masks.
    pub fn of_masks(control: u32, state: u32) -> Throttle {
        let bit = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
        match (control & bit != 0, state & bit != 0) {
            (false, _) => Throttle::Auto,
            (true, true) => Throttle::On,
            (true, false) => Throttle::Off,
        }
    }

    /// The masks with the execution-speed bit set to this state and every other bit as it was.
    pub fn into_masks(self, control: u32, state: u32) -> (u32, u32) {
        let bit = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
        match self {
            Throttle::Auto => (control & !bit, state & !bit),
            Throttle::On => (control | bit, state | bit),
            Throttle::Off => (control | bit, state & !bit),
        }
    }
}

/// What a process runs at now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    pub class: Class,
    /// None when Windows does not say.
    pub throttle: Option<Throttle>,
}

impl Reading {
    /// Efficiency mode: throttled (EcoQoS); None when the throttling cannot be read.
    pub fn efficiency(&self) -> Option<bool> {
        self.throttle.map(|t| t == Throttle::On)
    }
}

/// A class and a throttling to put back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Tuning {
    pub class: PriorityClass,
    pub throttle: Throttle,
}

/// What this session changed on one process.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UndoEntry {
    /// The class and the throttling before this session's first change: what Restore puts back. A throttling that
    /// could not be read counts as Auto, the state every process starts in.
    pub first: Tuning,
    /// The class efficiency mode off puts back: the one before this session turned it on, or the level chosen while
    /// it was on; None when this session has not turned it on (off then sets Normal).
    pub before_efficiency: Option<PriorityClass>,
}

impl UndoEntry {
    /// This session put the process in efficiency mode and has not taken it out.
    pub fn efficiency(&self) -> bool {
        self.before_efficiency.is_some()
    }
}

/// This session's changes, by key: a pid reused by another process is another key and finds nothing here. Entries
/// die with their process (each batch drops the ones that are gone) and when the process is back where it was.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UndoBook {
    entries: HashMap<ProcKey, UndoEntry>,
}

impl UndoBook {
    pub fn get(&self, key: ProcKey) -> Option<&UndoEntry> {
        self.entries.get(&key)
    }

    /// Sets or clears the entry of `key` (scenes and tests preset a book with it).
    pub fn set(&mut self, key: ProcKey, entry: Option<UndoEntry>) {
        match entry {
            Some(e) => {
                self.entries.insert(key, e);
            }
            None => {
                self.entries.remove(&key);
            }
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Keeps the entries whose process `alive` says still lives.
    pub fn retain_live(&mut self, mut alive: impl FnMut(ProcKey) -> bool) {
        self.entries.retain(|k, _| alive(*k));
    }

    fn full(&self) -> bool {
        self.entries.len() >= BOOK_CAP
    }
}

/// What a tune batch does to each member.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TuneVerb {
    /// The class and the throttling, read; nothing is changed and no rule but the key's applies.
    Read,
    /// Sets the level (Bassa is PriorityClass::Idle).
    Priority(PriorityClass),
    /// On: throttled and the Idle class, as Windows' Task Manager does. Off: the throttling back to Auto and the class
    /// of the undo book's before_efficiency, or Normal.
    Efficiency(bool),
    /// Puts back what the process had before this session's first change.
    Restore,
}

/// One row's part of a tune batch: the processes it acts on (a group's members, each judged on its own).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TuneTarget {
    pub row: RowKey,
    pub members: Vec<ProcKey>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TuneBatch {
    pub verb: TuneVerb,
    pub targets: Vec<TuneTarget>,
    /// The keys never changed, from the latest frame when the batch is made (access::guard).
    pub guard: KillGuard,
}

/// Why a change is not made: typed for the UI's reason texts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TuneRefusal {
    /// A rule the End commands share (the shell, Tasks and its ancestors, the dock, the idle and system processes, the
    /// critical set, a protected process, needs administrator): its text is access::why's.
    Rule(Refusal),
    /// Another session's process, or another user's in this session ("Solo per i processi della tua sessione").
    NotYours,
    /// A process the desktop, text input or sound needs (classify::never_suspend).
    NeverTouch(SuspendBlock),
    /// At Tempo reale: shown, never changed.
    Realtime,
    /// Restore when this session changed nothing on the process.
    NothingToRestore,
    /// The undo book holds BOOK_CAP processes already.
    BookFull,
}

/// One member's result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TuneOutcome {
    /// Made (Read: read); what the process runs at now.
    Done(Reading),
    /// The key's process is gone (or its pid now names another process): nothing was changed.
    Gone,
    /// Windows refused the handle or the change: only an administrator may (an elevated process).
    NeedsAdmin,
    Refused(TuneRefusal),
    /// The Win32 code; nothing was changed (a half-made change is taken back).
    Failed(u32),
}

/// A restart of Windows Explorer, asked for on the row of the shell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RestartReq {
    pub row: RowKey,
    /// The shell's key in the latest frame; it must still own the shell window when the restart runs.
    pub shell: ProcKey,
    pub guard: KillGuard,
}

/// Why a restart was not started; nothing was ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestartRefusal {
    /// The key is not the process of the shell window now, not explorer.exe of the Windows folder, or not the frame's
    /// shell.
    NotShell,
    /// Tasks does not run at medium integrity: explorer.exe started by it would not run with the user's rights.
    Elevated,
    /// Another restart is running.
    Busy,
    /// A rule of the End commands (another session, the critical flag set or unknown, protected).
    Rule(Refusal),
}

/// What a restart did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RestartOutcome {
    /// The shell ended and Windows brought a new shell window within RESTART_WAIT_MS.
    Back,
    /// The shell ended, no shell window came back in time and no explorer.exe was on its way: Tasks started
    /// %SystemRoot%\explorer.exe.
    Started,
    /// The shell ended and the explorer.exe Windows started had no window yet after RESTART_SLOW_MS more: Tasks started
    /// none (never two shells).
    Slow,
    /// Nothing was ended.
    Refused(RestartRefusal),
    /// The key's process is gone: nothing was ended.
    Gone,
    /// Windows refused to end it (an elevated shell): nothing was ended.
    NeedsAdmin,
    /// Ending it failed, or its window still stands after the wait (WAIT_TIMEOUT); nothing was started.
    Failed(u32),
    /// The shell ended, none came back and explorer.exe could not be started: the Win32 code.
    NoShell(u32),
}

/// AppMsg: what a tune batch or a restart did; the screen routes it to the band.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TuneDone {
    /// One per target of a TuneBatch: each member's outcome, in member order, each key once.
    Process { row: RowKey, verb: TuneVerb, members: Vec<(ProcKey, TuneOutcome)> },
    /// The restart of Windows Explorer.
    Explorer { row: RowKey, outcome: RestartOutcome },
}

/// The system calls of a tune batch, behind a trait so the rules and their order run over a fake in tests
/// (tests/tune.rs); only an act thread uses Win32Tune.
pub trait TuneOs {
    /// OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION), with PROCESS_SET_INFORMATION too when `set`; Err is the Win32
    /// code.
    fn open(&mut self, pid: u32, set: bool) -> Result<OsHandle, u32>;
    /// GetProcessTimes: the create time.
    fn created(&mut self, h: OsHandle) -> Option<u64>;
    /// ProcessIdToSessionId (the pid cannot be reused while a handle is open).
    fn session(&mut self, pid: u32) -> Option<u32>;
    /// QueryFullProcessImageNameW.
    fn image_path(&mut self, h: OsHandle) -> Result<String, u32>;
    /// IsProcessCritical.
    fn critical(&mut self, h: OsHandle) -> Option<bool>;
    /// GetProcessInformation(ProcessProtectionLevelInfo): a protection level other than none.
    fn protected(&mut self, h: OsHandle) -> Option<bool>;
    /// The process's token user is this process's user; None when it cannot be read.
    fn same_user(&mut self, h: OsHandle, pid: u32) -> Option<bool>;
    /// GetPriorityClass.
    fn class(&mut self, h: OsHandle) -> Result<Class, u32>;
    /// GetProcessInformation(ProcessPowerThrottling).
    fn throttle(&mut self, h: OsHandle) -> Result<Throttle, u32>;
    /// SetPriorityClass: a level, never Tempo reale.
    fn set_class(&mut self, h: OsHandle, l: PriorityClass) -> Result<(), u32>;
    /// SetProcessInformation(ProcessPowerThrottling), the execution-speed bit only.
    fn set_throttle(&mut self, h: OsHandle, t: Throttle) -> Result<(), u32>;
    /// CloseHandle.
    fn close(&mut self, h: OsHandle);
}

/// The rules a frame can decide, for both verbs that change a process: check_target SetPriority and SetEfficiency with
/// the guard's helper facts, then the shell, Tasks' ancestor chain and the never-touch list. The band and the row menu
/// ask before they offer a command; the act thread asks again on fresh facts (act_refusal).
pub fn refusal(t: &TargetFacts, g: &KillGuard) -> Option<TuneRefusal> {
    let policy = check_target(TargetVerb::SetPriority, t, &g.helper)
        .and_then(|()| check_target(TargetVerb::SetEfficiency, t, &g.helper));
    match policy {
        Err(DenyReason::OwnProcess) if g.shell == Some(t.key) => return Some(TuneRefusal::Rule(Refusal::Shell)),
        Err(DenyReason::OtherSession) => return Some(TuneRefusal::NotYours),
        Err(d) => return Some(TuneRefusal::Rule(Refusal::Deny(d))),
        Ok(()) => {}
    }
    if g.shell == Some(t.key) {
        return Some(TuneRefusal::Rule(Refusal::Shell));
    }
    if g.own_chain.contains(&t.key) {
        return Some(TuneRefusal::Rule(Refusal::Deny(DenyReason::OwnProcess)));
    }
    never_suspend(&t.image_name).map(TuneRefusal::NeverTouch)
}

/// The menu's rule: refusal, then a process a medium process may not end (an elevated one: why.admin).
pub fn menu_refusal(f: &MemberFacts, g: &KillGuard) -> Option<TuneRefusal> {
    refusal(&f.target, g).or((!f.can_terminate).then_some(TuneRefusal::Rule(Refusal::Limited)))
}

/// refusal on the fresh facts of the act thread, where a fact that cannot be read refuses: an unknown critical flag
/// as critical, an unknown user as another's (protected unknown is set as protected by the caller).
fn act_refusal(t: &TargetFacts, same_user: Option<bool>, g: &KillGuard) -> Option<TuneRefusal> {
    if let Some(r) = refusal(t, g) {
        return Some(r);
    }
    if t.critical_flag != Some(false) {
        return Some(TuneRefusal::Rule(Refusal::Deny(DenyReason::Critical)));
    }
    if same_user != Some(true) {
        return Some(TuneRefusal::NotYours);
    }
    None
}

/// A change worked out from what the process runs at now and the book's entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Step {
    class: PriorityClass,
    /// None: the throttling is left as it is.
    throttle: Option<Throttle>,
    /// The book's entry after the change; None when nothing is left to put back.
    entry: Option<UndoEntry>,
}

/// The change `verb` makes on a process at `level` with `throttle`, given its book entry. The first state is kept from
/// the first change on; setting a level while this session's efficiency mode is on makes it the class off puts back.
/// Turning efficiency on over a process already throttled at Idle by something else keeps no earlier class (off sets
/// Normal). A change that brings the process back to its first state, efficiency off, leaves no entry.
fn plan(
    verb: TuneVerb,
    level: PriorityClass,
    throttle: Option<Throttle>,
    entry: Option<UndoEntry>,
) -> Result<Step, TuneRefusal> {
    let first = entry.map_or(Tuning { class: level, throttle: throttle.unwrap_or(Throttle::Auto) }, |e| e.first);
    let before = entry.and_then(|e| e.before_efficiency);
    let (class, set, before) = match verb {
        TuneVerb::Read => (level, None, before),
        TuneVerb::Priority(l) => (l, None, before.map(|_| l)),
        TuneVerb::Efficiency(true) => {
            let already = throttle == Some(Throttle::On) && level == PriorityClass::Idle;
            let earlier = if already { PriorityClass::Normal } else { level };
            (PriorityClass::Idle, Some(Throttle::On), Some(before.unwrap_or(earlier)))
        }
        TuneVerb::Efficiency(false) => (before.unwrap_or(PriorityClass::Normal), Some(Throttle::Auto), None),
        TuneVerb::Restore => {
            let e = entry.ok_or(TuneRefusal::NothingToRestore)?;
            return Ok(Step { class: e.first.class, throttle: Some(e.first.throttle), entry: None });
        }
    };
    let after = Tuning { class, throttle: set.or(throttle).unwrap_or(Throttle::Auto) };
    let entry = (after != first || before.is_some()).then_some(UndoEntry { first, before_efficiency: before });
    Ok(Step { class, throttle: set, entry })
}

fn open_error(code: u32) -> TuneOutcome {
    match code {
        ACCESS_DENIED => TuneOutcome::NeedsAdmin,
        INVALID_PARAMETER => TuneOutcome::Gone,
        code => TuneOutcome::Failed(code),
    }
}

fn read_now(os: &mut dyn TuneOs, h: OsHandle) -> Result<Reading, u32> {
    let class = os.class(h)?;
    Ok(Reading { class, throttle: os.throttle(h).ok() })
}

/// The class, then the throttling; when the throttling fails the class is put back, so a change is whole or not made.
fn apply(os: &mut dyn TuneOs, h: OsHandle, step: &Step, was: PriorityClass) -> Result<(), u32> {
    os.set_class(h, step.class)?;
    if let Some(t) = step.throttle {
        if let Err(code) = os.set_throttle(h, t) {
            let _ = os.set_class(h, was);
            return Err(code);
        }
    }
    Ok(())
}

/// One member: (1) the key alone, before anything is opened (a change only); (2) a fresh query handle, which holds
/// the pid for the rest: its create time (a mismatch is Gone), the reading, then for a change the facts and every
/// rule; (3) only then a second handle with PROCESS_SET_INFORMATION and the change. Every handle is closed on every
/// path; a key found gone loses its book entry.
fn tune_key(
    os: &mut dyn TuneOs,
    key: ProcKey,
    verb: TuneVerb,
    g: &KillGuard,
    book: &mut UndoBook,
    system_root: &str,
) -> TuneOutcome {
    if verb != TuneVerb::Read {
        if let Some(r) = access::key_refusal(key, g) {
            return TuneOutcome::Refused(TuneRefusal::Rule(r));
        }
    }
    let q = match os.open(key.pid, false) {
        Ok(h) => h,
        Err(code) => return open_error(code),
    };
    let out = judge_and_tune(os, q, key, verb, g, book, system_root);
    os.close(q);
    if out == TuneOutcome::Gone {
        book.set(key, None);
    }
    out
}

fn judge_and_tune(
    os: &mut dyn TuneOs,
    q: OsHandle,
    key: ProcKey,
    verb: TuneVerb,
    g: &KillGuard,
    book: &mut UndoBook,
    system_root: &str,
) -> TuneOutcome {
    let created = os.created(q);
    if created != Some(key.created) {
        return TuneOutcome::Gone;
    }
    let now = match read_now(os, q) {
        Ok(r) => r,
        Err(code) => return TuneOutcome::Failed(code),
    };
    if verb == TuneVerb::Read {
        return TuneOutcome::Done(now);
    }
    let path = match os.image_path(q) {
        Ok(p) => p,
        Err(code) => return TuneOutcome::Failed(code),
    };
    let facts = TargetFacts {
        key,
        live_created: created,
        // Unknown counts as session 0: refused.
        session: os.session(key.pid).unwrap_or(0),
        image_name: path.rsplit(['\\', '/']).next().unwrap_or_default().to_string(),
        has_image_path: !path.is_empty(),
        under_system_root: path_class(Some(&path), system_root) == PathClass::SystemRoot,
        critical_flag: os.critical(q),
        // Unknown counts as protected: refused.
        protected: os.protected(q).unwrap_or(true),
        hosts_reboot_service: false,
    };
    if let Some(r) = act_refusal(&facts, os.same_user(q, key.pid), g) {
        return TuneOutcome::Refused(r);
    }
    let Class::Level(level) = now.class else { return TuneOutcome::Refused(TuneRefusal::Realtime) };
    let entry = book.get(key).copied();
    let step = match plan(verb, level, now.throttle, entry) {
        Ok(s) => s,
        Err(r) => return TuneOutcome::Refused(r),
    };
    if entry.is_none() && step.entry.is_some() && book.full() {
        return TuneOutcome::Refused(TuneRefusal::BookFull);
    }
    let s = match os.open(key.pid, true) {
        Ok(h) => h,
        Err(code) => return open_error(code),
    };
    // The query handle holds the pid, so this is the same process; its create time is read again all the same.
    let applied = if os.created(s) == Some(key.created) { Some(apply(os, s, &step, level)) } else { None };
    os.close(s);
    match applied {
        None => return TuneOutcome::Gone,
        Some(Err(code)) => return open_error(code),
        Some(Ok(())) => {}
    }
    book.set(key, step.entry);
    let planned = Reading { class: Class::Level(step.class), throttle: step.throttle.or(now.throttle) };
    TuneOutcome::Done(read_now(os, q).unwrap_or(planned))
}

/// Drops the book entries whose key no longer names a live process (gone, or its pid reused); a process Tasks may
/// not open keeps its entry.
fn prune(os: &mut dyn TuneOs, book: &mut UndoBook) {
    book.retain_live(|key| match os.open(key.pid, false) {
        Ok(h) => {
            let same = os.created(h) == Some(key.created);
            os.close(h);
            same
        }
        Err(code) => code != INVALID_PARAMETER,
    });
}

/// One tune batch, in target order: one TuneDone::Process per target, each member once. `book` is this session's;
/// the entries of processes that are gone are dropped first. `system_root` is the Windows folder.
pub fn run(os: &mut dyn TuneOs, b: &TuneBatch, book: &mut UndoBook, system_root: &str) -> Vec<TuneDone> {
    if b.verb != TuneVerb::Read {
        prune(os, book);
    }
    b.targets
        .iter()
        .map(|t| {
            let mut seen = HashSet::with_capacity(t.members.len());
            let members = t
                .members
                .iter()
                .filter(|k| seen.insert(**k))
                .map(|&k| (k, tune_key(os, k, b.verb, &b.guard, book, system_root)))
                .collect();
            TuneDone::Process { row: t.row, verb: b.verb, members }
        })
        .collect()
}

/// The system calls of a restart, behind a trait so its decision table runs over a fake with its own clock in tests
/// (tests/tune.rs). Only an act thread uses Win32Shell: no test ends or starts the real shell.
pub trait ShellOs {
    /// The pid owning the shell window (GetShellWindow), None when there is none.
    fn shell_pid(&mut self) -> Option<u32>;
    /// OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE).
    fn open(&mut self, pid: u32) -> Result<OsHandle, u32>;
    fn created(&mut self, h: OsHandle) -> Option<u64>;
    fn session(&mut self, pid: u32) -> Option<u32>;
    fn image_path(&mut self, h: OsHandle) -> Result<String, u32>;
    fn critical(&mut self, h: OsHandle) -> Option<bool>;
    /// TerminateProcess(h, 1).
    fn terminate(&mut self, h: OsHandle) -> Result<(), u32>;
    /// Waits up to `ms` for the process to end; true when it has.
    fn wait_exit(&mut self, h: OsHandle, ms: u32) -> bool;
    fn close(&mut self, h: OsHandle);
    /// Milliseconds of a monotonic clock.
    fn now_ms(&mut self) -> u64;
    fn sleep_ms(&mut self, ms: u32);
    /// The system time as a create time is (100 ns since 1601).
    fn system_time(&mut self) -> u64;
    /// An explorer.exe whose image is `exe`, in `session`, created after `since`: one Windows started.
    fn explorer_since(&mut self, exe: &str, since: u64, session: u32) -> bool;
    /// CreateProcessW(exe) with this process's token.
    fn start_explorer(&mut self, exe: &str) -> Result<(), u32>;
    /// The integrity level Tasks runs at.
    fn own_level(&mut self) -> Option<Integrity>;
}

/// Restart of Windows Explorer, only for the shell: the frame's shell key, still owning the shell window, its image
/// %SystemRoot%\explorer.exe, this session, and the End rules but the parent one (Tasks started from the desktop is
/// the shell's child, and ending the shell does not end it). Tasks must run at medium so that an explorer.exe it starts
/// has the user's rights. Then: end it, wait up to RESTART_WAIT_MS for Windows to bring a new shell window; when none
/// comes and Windows has started no explorer.exe meanwhile, look once more and start %SystemRoot%\explorer.exe; when
/// Windows has started one, wait RESTART_SLOW_MS more for its window and start nothing (never two shells).
pub fn restart(os: &mut dyn ShellOs, r: &RestartReq, system_root: &str) -> RestartOutcome {
    if r.guard.shell != Some(r.shell) {
        return RestartOutcome::Refused(RestartRefusal::NotShell);
    }
    let root = system_root.trim_end_matches('\\');
    if root.is_empty() {
        return RestartOutcome::Refused(RestartRefusal::NotShell);
    }
    if os.own_level() != Some(Integrity::Medium) {
        return RestartOutcome::Refused(RestartRefusal::Elevated);
    }
    let h = match os.open(r.shell.pid) {
        Ok(h) => h,
        Err(ACCESS_DENIED) => return RestartOutcome::NeedsAdmin,
        Err(INVALID_PARAMETER) => return RestartOutcome::Gone,
        Err(code) => return RestartOutcome::Failed(code),
    };
    let out = end_and_wait(os, h, r, &format!("{root}\\explorer.exe"));
    os.close(h);
    out
}

fn end_and_wait(os: &mut dyn ShellOs, h: OsHandle, r: &RestartReq, explorer: &str) -> RestartOutcome {
    let key = r.shell;
    if os.created(h) != Some(key.created) {
        return RestartOutcome::Gone;
    }
    if os.shell_pid() != Some(key.pid) {
        return RestartOutcome::Refused(RestartRefusal::NotShell);
    }
    let path = match os.image_path(h) {
        Ok(p) => p,
        Err(code) => return RestartOutcome::Failed(code),
    };
    if !path.eq_ignore_ascii_case(explorer) {
        return RestartOutcome::Refused(RestartRefusal::NotShell);
    }
    let session = os.session(key.pid).unwrap_or(0);
    let facts = TargetFacts {
        key,
        live_created: Some(key.created),
        session,
        image_name: "explorer.exe".to_string(),
        has_image_path: true,
        under_system_root: true,
        critical_flag: os.critical(h),
        protected: false,
        hosts_reboot_service: false,
    };
    let helper = HelperFacts { parent: ProcKey { pid: 0, created: 0 }, ..r.guard.helper };
    if let Err(d) = check_target(TargetVerb::Terminate, &facts, &helper) {
        return RestartOutcome::Refused(RestartRefusal::Rule(Refusal::Deny(d)));
    }
    if facts.critical_flag != Some(false) {
        return RestartOutcome::Refused(RestartRefusal::Rule(Refusal::Deny(DenyReason::Critical)));
    }
    let since = os.system_time();
    match os.terminate(h) {
        Ok(()) => {}
        Err(ACCESS_DENIED) => return RestartOutcome::NeedsAdmin,
        Err(code) => return RestartOutcome::Failed(code),
    }
    // From here the shell is ended: the outcome says what took its place. The handle stays open, so the old pid is
    // never reused meanwhile and a shell window of another pid is a new shell.
    let _ = os.wait_exit(h, EXIT_WAIT_MS);
    let deadline = os.now_ms() + RESTART_WAIT_MS;
    if shell_back(os, key.pid, deadline) {
        return RestartOutcome::Back;
    }
    if os.explorer_since(explorer, since, session) {
        let deadline = os.now_ms() + RESTART_SLOW_MS;
        return if shell_back(os, key.pid, deadline) { RestartOutcome::Back } else { RestartOutcome::Slow };
    }
    match os.shell_pid() {
        Some(p) if p != key.pid => RestartOutcome::Back,
        Some(_) => RestartOutcome::Failed(WAIT_TIMEOUT),
        None => match os.start_explorer(explorer) {
            Ok(()) => RestartOutcome::Started,
            Err(code) => RestartOutcome::NoShell(code),
        },
    }
}

/// Looks for a shell window of a pid other than `old` every RESTART_POLL_MS until `deadline`.
fn shell_back(os: &mut dyn ShellOs, old: u32, deadline: u64) -> bool {
    loop {
        if os.shell_pid().is_some_and(|p| p != old) {
            return true;
        }
        if os.now_ms() >= deadline {
            return false;
        }
        os.sleep_ms(RESTART_POLL_MS);
    }
}

/// The system's TuneOs; only an act thread uses it (and the tests, on a testee child they started).
pub struct Win32Tune {
    own_sid: Option<String>,
}

impl Win32Tune {
    /// Reads this process's user once for the batch.
    pub fn new() -> Win32Tune {
        Win32Tune { own_sid: current_user_sid().ok() }
    }
}

impl Default for Win32Tune {
    fn default() -> Self {
        Win32Tune::new()
    }
}

/// The last Win32 error of this thread.
fn last_error() -> u32 {
    // SAFETY: no arguments; reads this thread's last-error value.
    unsafe { GetLastError() }.0
}

/// The throttling masks of an open process.
fn throttle_masks(h: OsHandle) -> Result<(u32, u32), u32> {
    let mut st =
        PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ..Default::default() };
    let size = std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32;
    let p = (&mut st as *mut PROCESS_POWER_THROTTLING_STATE).cast();
    // SAFETY: st is a local of the size passed; h is an open process handle.
    unsafe { GetProcessInformation(handle(h), ProcessPowerThrottling, p, size) }.map_err(|e| access::win32_code(&e))?;
    Ok((st.ControlMask, st.StateMask))
}

impl TuneOs for Win32Tune {
    fn open(&mut self, pid: u32, set: bool) -> Result<OsHandle, u32> {
        let set_right = if set { PROCESS_SET_INFORMATION } else { PROCESS_ACCESS_RIGHTS(0) };
        let rights = PROCESS_QUERY_LIMITED_INFORMATION | set_right;
        // SAFETY: OpenProcess takes no pointers; tune_key closes the handle on every path.
        match unsafe { OpenProcess(rights, false, pid) } {
            Ok(h) => Ok(OsHandle(h.0 as isize)),
            Err(e) => Err(access::win32_code(&e)),
        }
    }

    fn created(&mut self, h: OsHandle) -> Option<u64> {
        access::creation_time(handle(h))
    }

    fn session(&mut self, pid: u32) -> Option<u32> {
        Win32Os.session(pid)
    }

    fn image_path(&mut self, h: OsHandle) -> Result<String, u32> {
        Win32Os.image_path(h)
    }

    fn critical(&mut self, h: OsHandle) -> Option<bool> {
        Win32Os.critical(h)
    }

    fn protected(&mut self, h: OsHandle) -> Option<bool> {
        let mut info = PROCESS_PROTECTION_LEVEL_INFORMATION::default();
        let size = std::mem::size_of::<PROCESS_PROTECTION_LEVEL_INFORMATION>() as u32;
        let p = (&mut info as *mut PROCESS_PROTECTION_LEVEL_INFORMATION).cast();
        // SAFETY: info is a local of the size passed; h is an open process handle.
        unsafe { GetProcessInformation(handle(h), ProcessProtectionLevelInfo, p, size) }.ok()?;
        Some(info.ProtectionLevel != PROTECTION_LEVEL_NONE)
    }

    fn same_user(&mut self, _h: OsHandle, pid: u32) -> Option<bool> {
        // The caller's open handle holds the pid, so this reads the same process.
        let own = self.own_sid.as_deref()?;
        user_sid_of_pid(pid).ok().map(|sid| sid == own)
    }

    fn class(&mut self, h: OsHandle) -> Result<Class, u32> {
        // SAFETY: h is an open process handle.
        match unsafe { GetPriorityClass(handle(h)) } {
            0 => Err(last_error()),
            v => Class::from_win32(v).ok_or(INVALID_DATA),
        }
    }

    fn throttle(&mut self, h: OsHandle) -> Result<Throttle, u32> {
        throttle_masks(h).map(|(c, s)| Throttle::of_masks(c, s))
    }

    fn set_class(&mut self, h: OsHandle, l: PriorityClass) -> Result<(), u32> {
        // SAFETY: h is an open handle with PROCESS_SET_INFORMATION whose rules were checked just now.
        unsafe { SetPriorityClass(handle(h), PROCESS_CREATION_FLAGS(win32_class(l))) }
            .map_err(|e| access::win32_code(&e))
    }

    fn set_throttle(&mut self, h: OsHandle, t: Throttle) -> Result<(), u32> {
        // Every bit but execution speed stays as it was (as Windows reports it; none when it cannot be read).
        let (control, state) = throttle_masks(h).unwrap_or((0, 0));
        let (control, state) = t.into_masks(control, state);
        let st = PROCESS_POWER_THROTTLING_STATE {
            Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
            ControlMask: control,
            StateMask: state,
        };
        let size = std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32;
        let p = (&st as *const PROCESS_POWER_THROTTLING_STATE).cast();
        // SAFETY: st is a local of the size passed; h is an open handle with PROCESS_SET_INFORMATION.
        unsafe { SetProcessInformation(handle(h), ProcessPowerThrottling, p, size) }.map_err(|e| access::win32_code(&e))
    }

    fn close(&mut self, h: OsHandle) {
        access::close(handle(h));
    }
}

/// The system's ShellOs; only the act thread of a restart uses it.
pub(super) struct Win32Shell {
    start: Instant,
}

impl Win32Shell {
    pub(super) fn new() -> Win32Shell {
        Win32Shell { start: Instant::now() }
    }
}

impl ShellOs for Win32Shell {
    fn shell_pid(&mut self) -> Option<u32> {
        // SAFETY: GetShellWindow takes nothing.
        let w = unsafe { GetShellWindow() };
        if w.0.is_null() {
            None
        } else {
            thread_pid(w)
        }
    }

    fn open(&mut self, pid: u32) -> Result<OsHandle, u32> {
        let rights = PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE;
        // SAFETY: OpenProcess takes no pointers; restart closes the handle on every path.
        match unsafe { OpenProcess(rights, false, pid) } {
            Ok(h) => Ok(OsHandle(h.0 as isize)),
            Err(e) => Err(access::win32_code(&e)),
        }
    }

    fn created(&mut self, h: OsHandle) -> Option<u64> {
        access::creation_time(handle(h))
    }

    fn session(&mut self, pid: u32) -> Option<u32> {
        Win32Os.session(pid)
    }

    fn image_path(&mut self, h: OsHandle) -> Result<String, u32> {
        Win32Os.image_path(h)
    }

    fn critical(&mut self, h: OsHandle) -> Option<bool> {
        Win32Os.critical(h)
    }

    fn terminate(&mut self, h: OsHandle) -> Result<(), u32> {
        Win32Os.terminate(h)
    }

    fn wait_exit(&mut self, h: OsHandle, ms: u32) -> bool {
        // SAFETY: h is an open handle with SYNCHRONIZE.
        let r = unsafe { WaitForSingleObject(handle(h), ms) };
        r == WAIT_OBJECT_0
    }

    fn close(&mut self, h: OsHandle) {
        access::close(handle(h));
    }

    fn now_ms(&mut self) -> u64 {
        u64::try_from(self.start.elapsed().as_millis()).unwrap_or(u64::MAX)
    }

    fn sleep_ms(&mut self, ms: u32) {
        std::thread::sleep(Duration::from_millis(u64::from(ms)));
    }

    fn system_time(&mut self) -> u64 {
        // SAFETY: no arguments; returns the time by value.
        let t: FILETIME = unsafe { GetSystemTimeAsFileTime() };
        (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
    }

    fn explorer_since(&mut self, exe: &str, since: u64, session: u32) -> bool {
        let mut t = ProcTable::new();
        if SnapshotReader::new().read(&mut t).is_err() {
            return false;
        }
        let candidates: Vec<ProcKey> = t
            .rows
            .iter()
            .filter(|r| r.session == session && r.key.created > since)
            .filter(|r| t.names.to_string_lossy(r.image).eq_ignore_ascii_case("explorer.exe"))
            .map(|r| r.key)
            .collect();
        candidates.into_iter().any(|key| {
            let mut q = Win32Tune { own_sid: None };
            let Ok(h) = TuneOs::open(&mut q, key.pid, false) else { return false };
            let ours = q.created(h) == Some(key.created) && q.image_path(h).is_ok_and(|p| p.eq_ignore_ascii_case(exe));
            q.close(h);
            ours
        })
    }

    fn start_explorer(&mut self, exe: &str) -> Result<(), u32> {
        let app = HSTRING::from(exe);
        let dir = HSTRING::from(exe.rsplit_once('\\').map_or("", |(d, _)| d));
        // The command line is the quoted path alone; CreateProcessW may write into it, so it is a buffer of ours.
        let mut line: Vec<u16> =
            std::iter::once(u16::from(b'"')).chain(app.iter().copied()).chain([u16::from(b'"'), 0]).collect();
        let si = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..Default::default() };
        let mut pi = PROCESS_INFORMATION::default();
        // CREATE_NO_WINDOW is ignored for a program of the windows subsystem (the shell is one): it is passed so that
        // every process the suite starts carries it.
        // SAFETY: app, dir and line are NUL-terminated and live for the call; si and pi are valid for it.
        unsafe {
            CreateProcessW(
                PCWSTR(app.as_ptr()),
                Some(PWSTR(line.as_mut_ptr())),
                None,
                None,
                false,
                CREATE_NO_WINDOW,
                None,
                PCWSTR(dir.as_ptr()),
                &si,
                &mut pi,
            )
        }
        .map_err(|e| access::win32_code(&e))?;
        // SAFETY: both handles came from the successful CreateProcessW above and are closed once.
        unsafe {
            let _ = CloseHandle(pi.hThread);
            let _ = CloseHandle(pi.hProcess);
        }
        Ok(())
    }

    fn own_level(&mut self) -> Option<Integrity> {
        Win32Prober.own_level()
    }
}
