//! The progress sink of one operation (OP3): IFileOperationProgressSink on the operation's STA thread. A callback's
//! item is top-level when its parsing name is in the chunk's map (folded name -> index, at most CHUNK_ITEMS entries),
//! else nested (FS-3 e3: nested callbacks may or may not fire; both are handled). Top-level items are journaled
//! ("started" at Pre, "done", "failed" or "skipped" at Post) and give one change and one undo entry; a nested item
//! adds nothing but its failure, so the user learns which file failed. Nothing about nested items is held. A top-level
//! item moved out of the Recycle Bin is kept for the runner, which removes the bin's $I record of it after the chunk.
//! A folder moved onto a folder of its name is merged into it: the engine reports it "not handled" before it moves
//! what it holds one by one, and the item is done all the same.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::time::Instant;

use oled_trust::frame::files::{Change, ChangeKind, OpEvt, OpId, OpKind, UndoEntry, WidePath};
use windows::core::{implement, Ref, Result as WinResult, HRESULT, PCWSTR, PWSTR};
use windows::Win32::Foundation::ERROR_CANCELLED;
use windows::Win32::Storage::FileSystem::{
    GetFileAttributesExW, GetFileExInfoStandard, GetLongPathNameW, GetShortPathNameW, FILE_ATTRIBUTE_DIRECTORY,
    WIN32_FILE_ATTRIBUTE_DATA,
};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::UI::Shell::{
    IFileOperationProgressSink, IFileOperationProgressSink_Impl, IShellItem, SIGDN_DESKTOPABSOLUTEPARSING,
    SIGDN_FILESYSPATH,
};

use super::binrec::bin_record;
use super::checks::{folded, same_path};
use super::coalesce::Coalescer;
use super::journal::{JournalWriter, PathRepr, Pre, Record, St};
use super::places::item_key;

/// Called with (op, top-level index) after each top-level item's successful Post (tests stop or kill there).
pub type PostHook = Arc<dyn Fn(OpId, u32) + Send + Sync>;

/// What a running operation's sink and runner share (one thread: Rc and RefCell).
pub struct SinkState {
    pub op: OpId,
    kind: OpKind,
    map: HashMap<Vec<u16>, usize>,
    base: u32,
    items: Vec<WidePath>,
    pre: Vec<Pre>,
    dsts: Vec<Option<WidePath>>,
    pub journal: Option<JournalWriter>,
    pub co: Coalescer,
    pub events: Sender<OpEvt>,
    pub cancel: Arc<AtomicBool>,
    pub attached: Arc<AtomicBool>,
    pub hook_post: Option<PostHook>,
    pub slow_post_ms: u32,
    /// Top-level items done.
    pub done: u32,
    /// ItemFailed events sent (top-level and nested).
    pub failed: u32,
    /// Top-level items that failed.
    pub failed_top: u32,
    /// Top-level items of a copy or a move that took the place of what their destination held (landing): what Windows
    /// did, never what the pre-flight expected, so a clash answered "keep both" or skipped counts nothing. A folder
    /// merged into the one there counts, and so does a clash that failed or stopped once the engine was on it, unless
    /// its older file is proven as it was.
    pub replaced: u32,
    /// How far the engine got with each top-level item of this chunk.
    steps: Vec<Step>,
    /// Per top-level item of this chunk whose destination held a file: that file as it was just before the chunk ran,
    /// so a clash that failed or stopped and left it as it was counts as no replace.
    before: Vec<Option<Ident>>,
    /// The top-level items of this chunk moved out of the Recycle Bin, each with where it was going and where it
    /// went: the runner removes their bin records after the chunk.
    pub from_bin: Vec<(WidePath, Vec<WidePath>)>,
}

impl SinkState {
    pub fn new(op: OpId, events: Sender<OpEvt>, cancel: Arc<AtomicBool>, attached: Arc<AtomicBool>) -> SinkState {
        SinkState {
            op,
            kind: OpKind::Copy,
            map: HashMap::new(),
            base: 0,
            items: Vec::new(),
            pre: Vec::new(),
            dsts: Vec::new(),
            journal: None,
            co: Coalescer::new(op),
            events,
            cancel,
            attached,
            hook_post: None,
            slow_post_ms: 0,
            done: 0,
            failed: 0,
            failed_top: 0,
            replaced: 0,
            steps: Vec::new(),
            before: Vec::new(),
            from_bin: Vec::new(),
        }
    }

    /// The next chunk: its kind, the index of its first item among the operation's top-level items, its items with
    /// their pre-flight states and their expected destinations.
    pub fn begin_chunk(
        &mut self,
        kind: OpKind,
        base: u32,
        items: Vec<WidePath>,
        pre: Vec<Pre>,
        dsts: Vec<Option<WidePath>>,
    ) {
        let mut map = HashMap::with_capacity(items.len());
        for (i, p) in items.iter().enumerate() {
            map.insert(folded(p.units()), i);
            // The shell names its items by their long names: an item given with 8.3 components (a %TEMP% under
            // C:\Users\RUNNER~1, a path another program hands over) is known by its long form too.
            if let Some(long) = long_form(p) {
                map.entry(folded(long.units())).or_insert(i);
            }
            // Beyond MAX_PATH the shell names an item by its 8.3 path where the volume keeps short names.
            if p.units().len() > 259 {
                if let Some(short) = short_form(p) {
                    map.entry(folded(short.units())).or_insert(i);
                }
            }
        }
        let copies = matches!(kind, OpKind::Copy | OpKind::Move);
        self.before = (0..items.len())
            .map(|i| match (pre.get(i), dsts.get(i).and_then(Option::as_ref)) {
                (Some(Pre::File), Some(d)) if copies => ident(d),
                _ => None,
            })
            .collect();
        self.steps = vec![Step::Queued; items.len()];
        self.map = map;
        self.kind = kind;
        self.base = base;
        self.items = items;
        self.pre = pre;
        self.dsts = dsts;
    }

    /// The end of a chunk's PerformOperations: an item the engine started on and never reported (the operation
    /// stopped first) counts as replaced when its destination was there and is not proven as it was.
    pub fn end_chunk(&mut self) {
        let unreported = (0..self.steps.len()).filter(|&i| self.steps.get(i) == Some(&Step::Started));
        let n = unreported.filter(|&i| self.may_have_replaced(i)).count();
        self.replaced = self.replaced.saturating_add(n as u32);
        self.steps.clear();
    }

    /// Top-level item `i` is a copy or a move whose destination was there before the chunk ran.
    fn clash(&self, i: usize) -> bool {
        matches!(self.kind, OpKind::Copy | OpKind::Move) && self.pre.get(i).is_some_and(|p| *p != Pre::Absent)
    }

    /// Top-level item `i` clashed and its destination is not proven as it was: a folder never is (a merge may have
    /// replaced what it held); a file is when it is the same file with the same size and last-write time.
    fn may_have_replaced(&self, i: usize) -> bool {
        let same = match (self.before.get(i).copied().flatten(), self.dsts.get(i).and_then(Option::as_ref)) {
            (Some(was), Some(d)) => ident(d) == Some(was),
            _ => false,
        };
        self.clash(i) && !same
    }

    pub fn send(&self, evs: Vec<OpEvt>) {
        for e in evs {
            let _ = self.events.send(e);
        }
    }

    /// Top-level item `i` failed before the shell saw it: journaled, counted and reported.
    pub fn top_failed(&mut self, i: usize, item: WidePath, hr: i32) {
        self.failed_top = self.failed_top.saturating_add(1);
        self.journal_item(i, St::Failed, None, 0, 0);
        self.item_failed(item, hr);
    }

    /// One item failed: ItemFailed now.
    pub fn item_failed(&mut self, item: WidePath, hr: i32) {
        self.failed = self.failed.saturating_add(1);
        let _ = self.events.send(OpEvt::ItemFailed { op: self.op, item, hr });
    }

    /// Writes a journal record of chunk item `i` (an unwritable journal costs only its record).
    pub fn journal_item(&mut self, i: usize, st: St, dst: Option<&WidePath>, size: u64, mtime: i64) {
        let Some(src) = self.items.get(i) else { return };
        let rec = Record {
            i: self.base + i as u32,
            src: PathRepr::of(src),
            dst: dst.or(self.dsts.get(i).and_then(Option::as_ref)).map(PathRepr::of),
            pre: self.pre.get(i).copied().unwrap_or(Pre::Absent),
            st,
            size,
            mtime,
        };
        if let Some(j) = self.journal.as_mut() {
            let _ = j.record(&rec, Instant::now());
        }
    }

    fn index_of(&self, p: &WidePath) -> Option<usize> {
        self.map.get(&folded(p.units())).copied()
    }

    /// The top-level index of a callback's item (the shell passes its own shell items, so they are known by their
    /// path); NewItem has no source and is the chunk's one item.
    fn top(&self, src: &Src) -> Option<usize> {
        match &src.path {
            Some(p) => self.index_of(p),
            None if self.kind == OpKind::NewFolder && !src.item => Some(0),
            None => None,
        }
    }

    fn pre_item(&mut self, src: Src) -> WinResult<()> {
        let top = self.top(&src);
        if let Some(i) = top {
            self.journal_item(i, St::Started, None, 0, 0);
            if let Some(name) = self.items.get(i).and_then(WidePath::file_name) {
                self.co.current(&String::from_utf16_lossy(name));
            }
        }
        let refused = self.cancel.load(Ordering::Acquire);
        if let Some(step) = top.and_then(|i| self.steps.get_mut(i)) {
            *step = if refused { Step::Refused } else { Step::Started };
        }
        if refused {
            return Err(windows::core::Error::from_hresult(ERROR_CANCELLED.to_hresult()));
        }
        Ok(())
    }

    fn post_item(&mut self, src: Src, hr: HRESULT, created: Option<WidePath>, kind: ChangeKind) {
        let Some(i) = self.top(&src) else {
            // Nested: only a failure is reported.
            if hr.is_err() {
                if let Some(p) = src.path.or(created) {
                    self.item_failed(p, hr.0);
                }
            }
            return;
        };
        let item = self.items.get(i).cloned();
        let step = self.steps.get_mut(i).map_or(Step::Queued, |s| std::mem::replace(s, Step::Posted));
        if hr.is_err() {
            self.failed_top = self.failed_top.saturating_add(1);
            self.journal_item(i, St::Failed, None, 0, 0);
            // A clash the engine was let start on may have taken the older item's place before it failed or stopped.
            if step != Step::Refused && self.may_have_replaced(i) {
                self.replaced = self.replaced.saturating_add(1);
            }
            if let Some(p) = item.or(created) {
                self.item_failed(p, hr.0);
            }
            return;
        }
        // A folder moved onto a folder of its name: "not handled" as a whole, what it holds goes in one by one.
        let merged = hr.0 == NOT_HANDLED && self.clash(i);
        if !merged && (skipped(hr) || (kind != ChangeKind::Deleted && created.is_none())) {
            self.journal_item(i, St::Skipped, None, 0, 0);
            return;
        }
        let created = if merged { created.or_else(|| self.dsts.get(i).cloned().flatten()) } else { created };
        let (size, mtime, dir) = created.as_ref().and_then(attrs).unwrap_or((0, 0, false));
        self.journal_item(i, St::Done, created.as_ref(), size, mtime);
        self.done = self.done.saturating_add(1);
        if merged {
            self.replaced = self.replaced.saturating_add(1);
        } else if let Some(to) = created.as_ref().filter(|_| matches!(self.kind, OpKind::Copy | OpKind::Move)) {
            let pre = self.pre.get(i).copied().unwrap_or(Pre::Absent);
            let expected = self.dsts.get(i).and_then(Option::as_ref);
            if landing(pre, expected, to, hr) == Landing::Replaced {
                self.replaced = self.replaced.saturating_add(1);
            }
        }
        let from_bin = self.items.get(i).filter(|b| self.kind == OpKind::Move && bin_record(b).is_some()).cloned();
        if let (Some(bin), Some(to), false) = (from_bin, created.as_ref(), merged) {
            let restored = self.dsts.get(i).cloned().flatten().into_iter().chain([to.clone()]).collect();
            self.from_bin.push((bin, restored));
        }
        let (change, undo) = outcome(self.kind, kind, item, created, size, mtime, dir);
        let now = Instant::now();
        // A merge sends no change: the source folder leaves only once what it holds has gone, which the watcher
        // shows. Its undo entry goes, so the UI holds the record whose undo is refused (replaced) and says so.
        let mut out = if merged { Vec::new() } else { self.co.change(change, now) };
        if let Some(e) = undo {
            out.extend(self.co.undo(e, self.attached.load(Ordering::Acquire)));
        }
        self.send(out);
        if let Some(h) = &self.hook_post {
            h(self.op, self.base + i as u32);
        }
        if self.slow_post_ms > 0 {
            std::thread::sleep(std::time::Duration::from_millis(u64::from(self.slow_post_ms)));
        }
    }
}

/// Success codes of a Post callback that mean the item was left as it was (winerror.h COPYENGINE_S_*): the user
/// skipped it, or the engine did not handle it, will retry it or still has it pending. Every other success code is
/// done: a move, rename or delete reports COPYENGINE_S_DONT_PROCESS_CHILDREN (0x00270008), a merge or "keep both"
/// their own codes.
const SKIP_CODES: [i32; 4] = [0x0027_0005, NOT_HANDLED, 0x0027_0004, 0x0027_000B];

/// COPYENGINE_S_NOT_HANDLED (winerror.h): skipped, except for a folder copied or moved onto a folder of its name,
/// which a move reports so before it moves what the folder holds into the one there (a merge).
const NOT_HANDLED: i32 = 0x0027_0003;

fn skipped(hr: HRESULT) -> bool {
    SKIP_CODES.contains(&hr.0)
}

/// COPYENGINE_S_KEEP_BOTH (winerror.h): the user answered a clash "keep both", and the item got a new name.
const KEEP_BOTH: i32 = 0x0027_000C;
/// COPYENGINE_S_COLLISIONRESOLVED (winerror.h): the engine gave the item a new name beside the one it found.
const COLLISION_RESOLVED: i32 = 0x0027_000E;

/// Where a top-level item of a copy or a move landed against what its destination held before.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Landing {
    /// Nothing was there: a new item.
    New,
    /// Something was there and the item took its name: the older item is gone (a folder merged into another counts
    /// too: what it held may have been replaced).
    Replaced,
    /// Something was there and the item was put beside it under a new name (Windows' "keep both").
    KeptBoth,
}

/// What Windows did with one item, from the pre-flight state of its destination (`expected`), the item it reports
/// (`created`) and the Post code. A present destination stays replaced unless there is evidence that the item was put
/// beside it: the code says "keep both" or "renamed", or the destination still holds a different item on disk than the
/// one reported (the same item may come back in another text form, its 8.3 path beyond MAX_PATH). Anything that
/// cannot be told counts as replaced, so an undo never takes what the paste did not make. Reads the disk only when
/// the paths differ as text.
pub fn landing(pre: Pre, expected: Option<&WidePath>, created: &WidePath, hr: HRESULT) -> Landing {
    if pre == Pre::Absent {
        return Landing::New;
    }
    if hr.0 == KEEP_BOTH || hr.0 == COLLISION_RESOLVED {
        return Landing::KeptBoth;
    }
    match expected {
        Some(dst) if !same_path(created, dst) && apart(dst, created) => Landing::KeptBoth,
        _ => Landing::Replaced,
    }
}

/// How far the engine got with one top-level item of a chunk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    /// No callback yet.
    Queued,
    /// Its Pre came after a cancel and the sink refused it: the engine leaves it alone.
    Refused,
    /// Its Pre was let through and no Post came yet.
    Started,
    /// Its Post came.
    Posted,
}

/// A file as it is now: volume serial and file index, size, last-write time.
type Ident = ((u32, u64), u64, i64);

fn ident(p: &WidePath) -> Option<Ident> {
    let key = item_key(p)?;
    let (size, mtime, dir) = attrs(p)?;
    (!dir).then_some((key, size, mtime))
}

/// Whether `a` and `b` are two different items on disk now: both open and their volume serial numbers or file
/// indexes differ (places::item_key). An item that does not open, or a file system that gives no index, is no
/// evidence (false).
fn apart(a: &WidePath, b: &WidePath) -> bool {
    match (item_key(a), item_key(b)) {
        (Some(x), Some(y)) => x != y,
        _ => false,
    }
}

/// The change and the undo entry of one top-level item done.
fn outcome(
    op_kind: OpKind,
    kind: ChangeKind,
    item: Option<WidePath>,
    created: Option<WidePath>,
    size: u64,
    mtime: i64,
    dir: bool,
) -> (Change, Option<UndoEntry>) {
    let kind = match kind {
        ChangeKind::Deleted if created.is_some() => ChangeKind::Recycled,
        k => k,
    };
    let change = Change { kind, from: item.clone(), to: created.clone() };
    let undo = match (kind, item, created) {
        (ChangeKind::Deleted, _, _) => None,
        (_, _, _) if op_kind == OpKind::DeletePermanent => None,
        (ChangeKind::Created, _, Some(to)) => Some(UndoEntry { from: to.clone(), to, size, mtime, dir, bin: None }),
        (ChangeKind::Recycled, Some(from), Some(bin)) => {
            Some(UndoEntry { from, to: bin.clone(), size, mtime, dir, bin: Some(bin) })
        }
        (_, Some(from), Some(to)) => Some(UndoEntry { from, to, size, mtime, dir, bin: None }),
        _ => None,
    };
    (change, undo)
}

/// Size, last-write time (FILETIME) and folder flag of `p` (folders: size 0).
pub fn attrs(p: &WidePath) -> Option<(u64, i64, bool)> {
    let raw = p.raw();
    let mut d = WIN32_FILE_ATTRIBUTE_DATA::default();
    // SAFETY: `raw` is NUL-terminated; `d` is the structure GetFileExInfoStandard fills.
    unsafe { GetFileAttributesExW(PCWSTR(raw.as_ptr()), GetFileExInfoStandard, std::ptr::from_mut(&mut d).cast()) }
        .ok()?;
    let dir = d.dwFileAttributes & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
    let size = if dir { 0 } else { (u64::from(d.nFileSizeHigh) << 32) | u64::from(d.nFileSizeLow) };
    let mtime = (i64::from(d.ftLastWriteTime.dwHighDateTime) << 32) | i64::from(d.ftLastWriteTime.dwLowDateTime);
    Some((size, mtime, dir))
}

/// The long form of `p` (GetLongPathNameW: every 8.3 component expanded) when it exists and differs from `p`.
pub fn long_form(p: &WidePath) -> Option<WidePath> {
    let raw = p.raw();
    let mut buf = vec![0u16; raw.len() + 260];
    for _ in 0..2 {
        // SAFETY: `raw` is NUL-terminated and lives for the call; the buffer is writable for its whole length.
        let n = unsafe { GetLongPathNameW(PCWSTR(raw.as_ptr()), Some(&mut buf)) } as usize;
        if n == 0 {
            return None;
        }
        if n < buf.len() {
            let long = WidePath::new(buf.get(..n)?).ok()?;
            return (long.units() != p.units()).then_some(long);
        }
        buf.resize(n, 0);
    }
    None
}

/// The 8.3 form of `p` (GetShortPathNameW) when it exists and differs from `p`.
pub fn short_form(p: &WidePath) -> Option<WidePath> {
    let raw = p.raw();
    let mut buf = vec![0u16; raw.len() + 1];
    // SAFETY: `raw` is NUL-terminated and lives for the call; the buffer is writable for its whole length (an 8.3 form
    // is never longer than the path it shortens).
    let n = unsafe { GetShortPathNameW(PCWSTR(raw.as_ptr()), Some(&mut buf)) } as usize;
    if n == 0 || n >= buf.len() {
        return None;
    }
    let short = WidePath::new(buf.get(..n)?).ok()?;
    (short.units() != p.units()).then_some(short)
}

/// The file-system path of a shell item (its desktop parsing name when it has none), as a WidePath.
pub fn item_path(si: &IShellItem) -> Option<WidePath> {
    for form in [SIGDN_FILESYSPATH, SIGDN_DESKTOPABSOLUTEPARSING] {
        // SAFETY: a plain query of a live shell item; the string returned is freed below.
        let Ok(s) = (unsafe { si.GetDisplayName(form) }) else { continue };
        let units = pwstr_units(s);
        // SAFETY: allocated by the shell with CoTaskMemAlloc; not used afterwards.
        unsafe { CoTaskMemFree(Some(s.0 as *const std::ffi::c_void)) };
        if let Ok(p) = WidePath::new(&units) {
            return Some(p);
        }
    }
    None
}

fn pwstr_units(s: PWSTR) -> Vec<u16> {
    if s.is_null() {
        return Vec::new();
    }
    // SAFETY: a NUL-terminated string returned by the shell, read up to its NUL.
    unsafe { s.as_wide().to_vec() }
}

fn path_of(r: &Ref<IShellItem>) -> Option<WidePath> {
    r.as_ref().and_then(item_path)
}

/// A callback's source item: whether there is one, and its path.
struct Src {
    item: bool,
    path: Option<WidePath>,
}

fn src_of(r: &Ref<IShellItem>) -> Src {
    Src { item: !r.is_null(), path: path_of(r) }
}

/// NewItem's callbacks have no source item.
const NO_SRC: Src = Src { item: false, path: None };

/// The destination of a NewItem: the folder's path and the name.
fn new_item_path(folder: &Ref<IShellItem>, name: &PCWSTR) -> Option<WidePath> {
    let dir = path_of(folder)?;
    if name.is_null() {
        return None;
    }
    // SAFETY: a NUL-terminated string the shell passes for the duration of the callback.
    let units = unsafe { name.as_wide() };
    dir.join(units).ok()
}

#[implement(IFileOperationProgressSink)]
pub struct Sink {
    pub state: Rc<RefCell<SinkState>>,
}

impl Sink {
    fn with<R>(&self, f: impl FnOnce(&mut SinkState) -> R) -> R {
        f(&mut self.state.borrow_mut())
    }
}

impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn StartOperations(&self) -> WinResult<()> {
        Ok(())
    }
    fn FinishOperations(&self, _hr: HRESULT) -> WinResult<()> {
        self.with(|s| {
            if let Some(j) = s.journal.as_mut() {
                let _ = j.flush(Instant::now());
            }
        });
        Ok(())
    }
    fn PreRenameItem(&self, _f: u32, item: Ref<IShellItem>, _name: &PCWSTR) -> WinResult<()> {
        let src = src_of(&item);
        self.with(|s| s.pre_item(src))
    }
    fn PostRenameItem(
        &self,
        _f: u32,
        item: Ref<IShellItem>,
        _n: &PCWSTR,
        hr: HRESULT,
        created: Ref<IShellItem>,
    ) -> WinResult<()> {
        let (src, to) = (src_of(&item), path_of(&created));
        self.with(|s| s.post_item(src, hr, to, ChangeKind::Renamed));
        Ok(())
    }
    fn PreMoveItem(&self, _f: u32, item: Ref<IShellItem>, _d: Ref<IShellItem>, _n: &PCWSTR) -> WinResult<()> {
        let src = src_of(&item);
        self.with(|s| s.pre_item(src))
    }
    fn PostMoveItem(
        &self,
        _f: u32,
        item: Ref<IShellItem>,
        _d: Ref<IShellItem>,
        _n: &PCWSTR,
        hr: HRESULT,
        created: Ref<IShellItem>,
    ) -> WinResult<()> {
        let (src, to) = (src_of(&item), path_of(&created));
        self.with(|s| s.post_item(src, hr, to, ChangeKind::Moved));
        Ok(())
    }
    fn PreCopyItem(&self, _f: u32, item: Ref<IShellItem>, _d: Ref<IShellItem>, _n: &PCWSTR) -> WinResult<()> {
        let src = src_of(&item);
        self.with(|s| s.pre_item(src))
    }
    fn PostCopyItem(
        &self,
        _f: u32,
        item: Ref<IShellItem>,
        _d: Ref<IShellItem>,
        _n: &PCWSTR,
        hr: HRESULT,
        created: Ref<IShellItem>,
    ) -> WinResult<()> {
        let (src, to) = (src_of(&item), path_of(&created));
        self.with(|s| s.post_item(src, hr, to, ChangeKind::Copied));
        Ok(())
    }
    fn PreDeleteItem(&self, _f: u32, item: Ref<IShellItem>) -> WinResult<()> {
        let src = src_of(&item);
        self.with(|s| s.pre_item(src))
    }
    fn PostDeleteItem(&self, _f: u32, item: Ref<IShellItem>, hr: HRESULT, created: Ref<IShellItem>) -> WinResult<()> {
        let (src, bin) = (src_of(&item), path_of(&created));
        self.with(|s| s.post_item(src, hr, bin, ChangeKind::Deleted));
        Ok(())
    }
    fn PreNewItem(&self, _f: u32, _folder: Ref<IShellItem>, _name: &PCWSTR) -> WinResult<()> {
        self.with(|s| s.pre_item(NO_SRC))
    }
    fn PostNewItem(
        &self,
        _f: u32,
        folder: Ref<IShellItem>,
        name: &PCWSTR,
        _template: &PCWSTR,
        _attrs: u32,
        hr: HRESULT,
        created: Ref<IShellItem>,
    ) -> WinResult<()> {
        let to = path_of(&created).or_else(|| new_item_path(&folder, name));
        self.with(|s| s.post_item(NO_SRC, hr, to, ChangeKind::Created));
        Ok(())
    }
    fn UpdateProgress(&self, total: u32, so_far: u32) -> WinResult<()> {
        self.with(|s| {
            let out = s.co.progress(u64::from(so_far), u64::from(total), Instant::now());
            s.send(out);
        });
        Ok(())
    }
    fn ResetTimer(&self) -> WinResult<()> {
        Ok(())
    }
    fn PauseTimer(&self) -> WinResult<()> {
        Ok(())
    }
    fn ResumeTimer(&self) -> WinResult<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oled_trust::frame::files::{OpResult, UndoKind};
    use windows::Win32::Foundation::E_FAIL;

    fn p(s: &str) -> WidePath {
        WidePath::parse(s).unwrap()
    }

    #[test]
    fn post_codes() {
        assert!(!skipped(HRESULT(0)), "S_OK");
        assert!(!skipped(HRESULT(0x0027_0008)), "COPYENGINE_S_DONT_PROCESS_CHILDREN: a move, rename or delete done");
        assert!(!skipped(HRESULT(0x0027_000C)), "COPYENGINE_S_KEEP_BOTH");
        assert!(skipped(HRESULT(0x0027_0005)), "COPYENGINE_S_USER_IGNORED");
    }

    #[test]
    fn landings_follow_what_windows_did() {
        // Made-up paths, never on disk: only the codes and the text decide (the disk's evidence: tests/ops_undo.rs).
        let (dst, kept) = (p("C:\\made-up\\b\\Note.txt"), p("C:\\made-up\\b\\Note (2).txt"));
        let ok = HRESULT(0);
        assert_eq!(landing(Pre::Absent, Some(&dst), &dst, ok), Landing::New, "nothing was there");
        assert_eq!(landing(Pre::File, Some(&dst), &dst, ok), Landing::Replaced, "the older file is gone");
        assert_eq!(landing(Pre::File, Some(&dst), &p("C:\\MADE-UP\\B\\NOTE.TXT"), ok), Landing::Replaced, "any case");
        assert_eq!(landing(Pre::File, Some(&dst), &kept, ok), Landing::Replaced, "another name, no evidence");
        assert_eq!(landing(Pre::File, Some(&dst), &kept, HRESULT(KEEP_BOTH)), Landing::KeptBoth, "the code says so");
        assert_eq!(landing(Pre::File, Some(&dst), &kept, HRESULT(COLLISION_RESOLVED)), Landing::KeptBoth, "renamed");
        assert_eq!(landing(Pre::Dir, Some(&dst), &dst, ok), Landing::Replaced, "a merge may have replaced files");
        assert_eq!(landing(Pre::Reparse, None, &kept, ok), Landing::Replaced, "unknown: never undone by mistake");
    }

    /// A sink fed by hand with one chunk of `kind` from C:\made-up\a into C:\made-up\b (never on disk), each item
    /// with the pre-flight state of its destination.
    fn chunk(kind: OpKind, items: &[(&str, Pre)]) -> (SinkState, std::sync::mpsc::Receiver<OpEvt>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let mut s = SinkState::new(OpId(1), tx, Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(true)));
        let src = items.iter().map(|(n, _)| p(&format!("C:\\made-up\\a\\{n}"))).collect();
        let dst = items.iter().map(|(n, _)| Some(p(&format!("C:\\made-up\\b\\{n}")))).collect();
        s.begin_chunk(kind, 0, src, items.iter().map(|(_, pre)| *pre).collect(), dst);
        (s, rx)
    }

    fn src(s: &SinkState, i: usize) -> Src {
        Src { item: true, path: s.items.get(i).cloned() }
    }

    fn to(s: &SinkState, i: usize) -> Option<WidePath> {
        s.dsts.get(i).cloned().flatten()
    }

    #[test]
    fn a_folder_merged_by_a_move_is_done_and_counts_as_replaced() {
        let (mut s, rx) = chunk(OpKind::Move, &[("X", Pre::Dir), ("y.txt", Pre::Absent), ("Z", Pre::Absent)]);
        let moved = HRESULT(0x0027_0008);
        for (i, hr) in [(0, HRESULT(NOT_HANDLED)), (1, moved), (2, HRESULT(NOT_HANDLED))] {
            assert!(s.pre_item(src(&s, i)).is_ok());
            let created = to(&s, i);
            s.post_item(src(&s, i), hr, created, ChangeKind::Moved);
        }
        s.end_chunk();
        assert_eq!((s.done, s.replaced), (2, 1), "the merge is done and replaced; Z, not handled and no clash, is not");
        let evs: Vec<OpEvt> =
            rx.try_iter().chain(s.co.finish(OpResult::Done, Some(UndoKind::MoveBack), 1, 2, 0, true)).collect();
        let changed: Vec<_> = evs
            .iter()
            .filter_map(|e| match e {
                OpEvt::ItemsDone { changes, .. } => Some(changes.clone()),
                _ => None,
            })
            .flatten()
            .collect();
        assert_eq!(changed.len(), 1, "the merge sends no change (the watcher shows it): {changed:?}");
        assert_eq!(changed[0].to, to(&s, 1));
        let undo: Vec<UndoEntry> = evs
            .iter()
            .filter_map(|e| match e {
                OpEvt::UndoPart { entries, .. } => Some(entries.clone()),
                _ => None,
            })
            .flatten()
            .collect();
        assert_eq!(undo.len(), 2, "the merge's entry goes, so the UI holds the record whose undo is refused");
    }

    #[test]
    fn a_clash_that_failed_or_stopped_counts_as_replaced_unless_the_sink_refused_it() {
        let items = [
            ("X", Pre::Dir),
            ("Note.txt", Pre::File),
            ("new.txt", Pre::Absent),
            ("W.txt", Pre::File),
            ("Y", Pre::Dir),
            ("Z", Pre::Dir),
        ];
        let (mut s, _rx) = chunk(OpKind::Copy, &items);
        let failed = E_FAIL;
        let cancelled = ERROR_CANCELLED.to_hresult();
        for (i, hr) in [(0, failed), (1, cancelled), (2, failed), (3, HRESULT(0x0027_0005))] {
            assert!(s.pre_item(src(&s, i)).is_ok());
            s.post_item(src(&s, i), hr, None, ChangeKind::Copied);
        }
        assert_eq!(s.replaced, 2, "a folder or a file there, not proven as it was; not the new file, not the skip");
        assert!(s.pre_item(src(&s, 4)).is_ok(), "Y is started and never reported");
        s.cancel.store(true, Ordering::Release);
        assert!(s.pre_item(src(&s, 5)).is_err(), "Z is refused");
        s.post_item(src(&s, 5), cancelled, None, ChangeKind::Copied);
        s.end_chunk();
        assert_eq!(s.replaced, 3, "Y counts; Z, which the engine never reached, does not");
        assert_eq!((s.done, s.failed_top), (0, 4));
        s.end_chunk();
        assert_eq!(s.replaced, 3, "a chunk ends once");
    }

    #[test]
    fn outcomes_per_kind() {
        let (a, b) = (p("C:\\a\\x"), p("C:\\b\\x"));
        let (c, u) = outcome(OpKind::Copy, ChangeKind::Copied, Some(a.clone()), Some(b.clone()), 3, 4, false);
        assert_eq!(c, Change { kind: ChangeKind::Copied, from: Some(a.clone()), to: Some(b.clone()) });
        assert_eq!(u, Some(UndoEntry { from: a.clone(), to: b.clone(), size: 3, mtime: 4, dir: false, bin: None }));
        let (c, u) = outcome(OpKind::DeletePermanent, ChangeKind::Deleted, Some(a.clone()), None, 0, 0, false);
        assert_eq!(c.kind, ChangeKind::Deleted);
        assert_eq!(u, None, "a permanent delete has no undo");
        let bin = p("C:\\$Recycle.Bin\\S-1-5-21-1\\$R1.txt");
        let (c, u) = outcome(OpKind::Recycle, ChangeKind::Deleted, Some(a.clone()), Some(bin.clone()), 1, 2, false);
        assert_eq!(c.kind, ChangeKind::Recycled);
        assert_eq!(u.unwrap().bin, Some(bin.clone()));
        let (_, u) = outcome(OpKind::DeletePermanent, ChangeKind::Deleted, Some(a.clone()), Some(bin), 1, 2, false);
        assert_eq!(u, None, "never an undo entry for DeletePermanent");
        let (c, u) = outcome(OpKind::NewFolder, ChangeKind::Created, None, Some(b.clone()), 0, 9, true);
        assert_eq!(c, Change { kind: ChangeKind::Created, from: None, to: Some(b.clone()) });
        assert_eq!(u.unwrap().to, b);
    }
}
