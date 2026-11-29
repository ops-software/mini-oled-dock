//! The facts of a process that the snapshot does not carry: its user, its command line, its priority class and whether
//! it runs in efficiency mode, read on a thread of their own ("tasks-procinfo") for the rows a page shows.
//!
//! Every read opens the process with PROCESS_QUERY_LIMITED_INFORMATION and nothing more, and reads nothing from the
//! process's memory: the user comes from its token (TOKEN_QUERY), the command line from the kernel's copy
//! (NtQueryInformationProcess, ProcessCommandLineInformation), the class and the throttling from two queries. The
//! create time of the handle is checked against the key before anything is read, so a pid that names another process
//! now answers Gone, never that process's facts.
//!
//! The thread sleeps on a condition variable with no timeout: it reads only while a consumer asks. The consumer asks
//! through its ProcInfoBook with the keys of the rows it shows (visible rows go to the front of a queue of at most
//! MAX_PENDING keys); the book sends what it has no answer for and, every REFRESH_MS, the class and the throttling of
//! the keys still asked (the user and the command line are read once). A refusal is kept as not available and never
//! asked again for that key. Answers wait in an outbox; one ProcInfoDone at a time tells the window to take them.
//! Nothing here logs a command line or a user name.
//!
//! A consumer: start(proxy) after the window opens and keep the ProcInfo that Started carries; while its page shows, on
//! every frame, retain_live with the snapshot's keys and one request naming every row on screen (visible); on
//! ProcInfoDone, take_from; then read user, command_line, class and efficiency by key ("—" for None).

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use oled_sysmon::ProcKey;
use oled_ui::host::Proxy;
use windows::core::{PCWSTR, PWSTR};
use windows::Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, FILETIME, HANDLE, UNICODE_STRING};
use windows::Win32::Security::{
    GetLengthSid, GetTokenInformation, IsValidSid, LookupAccountSidW, TokenUser, PSID, SID_NAME_USE, TOKEN_QUERY,
    TOKEN_USER,
};
use windows::Win32::System::Threading::{
    GetCurrentThread, GetPriorityClass, GetProcessInformation, GetThreadTimes, OpenProcess, OpenProcessToken,
    ProcessPowerThrottling, SetThreadPriority, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_STATE, PROCESS_QUERY_LIMITED_INFORMATION, THREAD_PRIORITY_BELOW_NORMAL,
};

use super::access;
use super::exec::tune::{Class, Throttle};
use super::exec::INVALID_PARAMETER;

/// The reader thread's name.
pub const THREAD_NAME: &str = "tasks-procinfo";
/// Keys waiting at most: a background key past it is refused, a visible batch pushes the last ones out.
pub const MAX_PENDING: usize = 256;
/// Keys read between two looks at the outbox.
pub const BATCH: usize = 32;
/// Waits this long for the thread at stop, then lets it go (as the resolver).
pub const STOP_WAIT_MS: u64 = 1000;
/// The class and the throttling of a key still asked are read again after this long.
pub const REFRESH_MS: u64 = 5000;
/// A key sent and not answered after this long is sent again (the reader pushed it out of its queue).
pub const REASK_MS: u64 = 2000;
/// Processes the book knows at most; the least recently asked goes first.
pub const MAX_ENTRIES: usize = 1024;
/// Bytes the book holds at most, its texts and its entries.
pub const MAX_BOOK_BYTES: usize = 2 * 1024 * 1024;
/// A command line is cut at 32 KiB of UTF-16, as much as the admin helper's reply holds.
pub const MAX_CMDLINE_UNITS: usize = oled_trust::frame::admin::MAX_TEXT_UNITS;
/// Answers the outbox holds at most; past it the oldest go (their keys are asked again after REASK_MS).
pub const MAX_OUTBOX: usize = 1024;
/// Account names the reader keeps, by SID; past it the cache starts again.
pub const MAX_SIDS: usize = 256;

/// The longest kernel copy of a command line: 32767 units, the longest Windows takes, after its UNICODE_STRING.
const CMD_BUF_MAX: usize = 65_536 + 64;
/// Where the command line buffer starts; it grows when a process needs it, up to CMD_BUF_MAX, and stays.
const CMD_BUF_START: usize = 4096;
/// A TokenUser answer larger than this is not read.
const MAX_TOKEN_USER: usize = 1024;
/// An account or domain name longer than this is not read.
const MAX_NAME_UNITS: usize = 1024;
/// NTSTATUS values that mean "a larger buffer": STATUS_INFO_LENGTH_MISMATCH, STATUS_BUFFER_TOO_SMALL,
/// STATUS_BUFFER_OVERFLOW.
const STATUS_LARGER: [u32; 3] = [0xC000_0004, 0xC000_0023, 0x8000_0005];

// ------------------------------------------------------------------ the jobs and the answers

/// What the thread reads for a key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// Every fact: the first read of a key.
    Read,
    /// The class and the throttling only.
    Refresh,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Job {
    pub key: ProcKey,
    pub kind: Kind,
}

/// What the reader learned of one process; each part None when Windows would not say.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Facts {
    /// The account's name as Windows gives it ("SYSTEM", "SERVIZIO LOCALE"), without its domain.
    pub user: Option<Arc<str>>,
    /// At most MAX_CMDLINE_UNITS units; None also when the book had no room left for it.
    pub command_line: Option<Box<str>>,
    /// The command line was longer and is cut at MAX_CMDLINE_UNITS.
    pub command_line_cut: bool,
    pub class: Option<Class>,
    pub throttle: Option<Throttle>,
}

impl Facts {
    /// Efficiency mode: the execution speed throttled (EcoQoS).
    pub fn efficiency(&self) -> Option<bool> {
        self.throttle.map(|t| t == Throttle::On)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Answer {
    /// A Read.
    Facts(ProcKey, Facts),
    /// A Refresh.
    Tuning { key: ProcKey, class: Option<Class>, throttle: Option<Throttle> },
    /// Windows refused a query handle: not available.
    Denied(ProcKey),
    /// No live process has the key: its pid names no process, or another one now.
    Gone(ProcKey),
}

impl Answer {
    pub fn key(&self) -> ProcKey {
        match self {
            Answer::Facts(k, _) | Answer::Denied(k) | Answer::Gone(k) => *k,
            Answer::Tuning { key, .. } => *key,
        }
    }
}

/// AppMsg: answers wait in the reader's outbox; take them (ProcInfoBook::take_from). One at a time until taken.
pub struct ProcInfoDone;

/// AppMsg: the reader started after the window opened (it needs the window's proxy); the screen keeps it.
pub struct Started(pub ProcInfo);

// ------------------------------------------------------------------ the queue (pure)

fn merge(a: Kind, b: Kind) -> Kind {
    if a == Kind::Read || b == Kind::Read {
        Kind::Read
    } else {
        Kind::Refresh
    }
}

/// The keys waiting: front first, at most MAX_PENDING, each key once.
#[derive(Debug, Default)]
pub struct Queue {
    items: VecDeque<Job>,
}

impl Queue {
    /// Queues `jobs`: when `front`, at the front in their own order (a key waiting already moves there), else at the
    /// back (a key waiting already stays where it is). A Read and a Refresh of one key make one Read. Returns the keys
    /// that are not waiting after the call: a background job past MAX_PENDING is refused, a front batch pushes the last
    /// jobs out (and keeps its own first MAX_PENDING).
    pub fn push(&mut self, jobs: &[Job], front: bool) -> Vec<ProcKey> {
        let mut out = Vec::new();
        if !front {
            for j in jobs {
                if let Some(w) = self.items.iter_mut().find(|w| w.key == j.key) {
                    w.kind = merge(w.kind, j.kind);
                } else if self.items.len() >= MAX_PENDING {
                    out.push(j.key);
                } else {
                    self.items.push_back(*j);
                }
            }
            return out;
        }
        let mut index: HashMap<ProcKey, usize> = HashMap::with_capacity(jobs.len());
        let mut batch: Vec<Job> = Vec::with_capacity(jobs.len());
        for j in jobs {
            match index.get(&j.key).and_then(|&i| batch.get_mut(i)) {
                Some(b) => b.kind = merge(b.kind, j.kind),
                None => {
                    index.insert(j.key, batch.len());
                    batch.push(*j);
                }
            }
        }
        self.items.retain(|w| match index.get(&w.key).and_then(|&i| batch.get_mut(i)) {
            Some(b) => {
                b.kind = merge(b.kind, w.kind);
                false
            }
            None => true,
        });
        if batch.len() > MAX_PENDING {
            out.extend(batch.drain(MAX_PENDING..).map(|j| j.key));
        }
        for j in batch.into_iter().rev() {
            self.items.push_front(j);
        }
        while self.items.len() > MAX_PENDING {
            if let Some(j) = self.items.pop_back() {
                out.push(j.key);
            }
        }
        out
    }

    pub fn pop(&mut self) -> Option<Job> {
        self.items.pop_front()
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
}

// ------------------------------------------------------------------ the thread

/// What the thread does with a job; the real one asks Windows, a test's answers from its own rules.
pub trait Backend: Send + 'static {
    fn read(&mut self, job: Job) -> Answer;
}

/// What the thread did, for the budget and the tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Times the thread woke with work.
    pub wakes: u64,
    pub batches: u64,
    pub reads: u64,
    pub refreshes: u64,
    /// Denied or Gone answers.
    pub not_available: u64,
    /// Wall time spent inside reads, microseconds.
    pub busy_us: u64,
    /// The thread's own CPU time (kernel and user, 100 ns) after its last batch, at the clock tick's grain.
    pub cpu_100ns: u64,
}

#[derive(Default)]
struct State {
    queue: Queue,
    outbox: Vec<Answer>,
    /// A ProcInfoDone is on its way and its answers are not taken yet.
    notified: bool,
    finished: bool,
    stats: Stats,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    exit: AtomicBool,
}

fn lock(s: &Shared) -> MutexGuard<'_, State> {
    s.state.lock().unwrap_or_else(|e| e.into_inner())
}

/// The reader thread; stopped within STOP_WAIT_MS by stop (or on drop).
pub struct ProcInfo {
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl ProcInfo {
    /// Queues jobs (see Queue::push); visible rows ask at the front. Returns the keys not waiting after the call.
    pub fn request(&self, jobs: &[Job], visible: bool) -> Vec<ProcKey> {
        if jobs.is_empty() {
            return Vec::new();
        }
        let (out, waiting) = {
            let mut g = lock(&self.shared);
            let out = g.queue.push(jobs, visible);
            (out, !g.queue.is_empty())
        };
        if waiting {
            self.shared.wake.notify_all();
        }
        out
    }

    /// The answers waiting; the next answer sends a new ProcInfoDone.
    pub fn take(&self) -> Vec<Answer> {
        let mut g = lock(&self.shared);
        g.notified = false;
        std::mem::take(&mut g.outbox)
    }

    /// Jobs waiting.
    pub fn pending(&self) -> usize {
        lock(&self.shared).queue.len()
    }

    pub fn stats(&self) -> Stats {
        lock(&self.shared).stats
    }

    /// Stops the thread: at most STOP_WAIT_MS for it, then it is let go (it ends by itself when its read returns, and
    /// touches nothing on the way).
    pub fn stop(self) {
        drop(self);
    }

    fn shutdown(&mut self) {
        let Some(thread) = self.thread.take() else { return };
        {
            let _g = lock(&self.shared);
            self.shared.exit.store(true, Ordering::Release);
            self.shared.wake.notify_all();
        }
        let deadline = Instant::now() + Duration::from_millis(STOP_WAIT_MS);
        let mut g = lock(&self.shared);
        while !g.finished {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return; // the JoinHandle is dropped: the thread detaches
            }
            g = self.shared.wake.wait_timeout(g, left).unwrap_or_else(|e| e.into_inner()).0;
        }
        drop(g);
        let _ = thread.join();
    }
}

impl Drop for ProcInfo {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Runs `make` on a new thread THREAD_NAME (below normal priority: the answers are for rows on screen, never ahead of
/// the window) and serves the jobs with what it returns; `notify` tells the consumer that answers wait. None when the
/// thread cannot be created.
pub fn spawn_with<B: Backend>(
    make: impl FnOnce() -> B + Send + 'static,
    notify: impl Fn() + Send + 'static,
) -> Option<ProcInfo> {
    let shared =
        Arc::new(Shared { state: Mutex::new(State::default()), wake: Condvar::new(), exit: AtomicBool::new(false) });
    let worker = Arc::clone(&shared);
    let thread = std::thread::Builder::new()
        .name(THREAD_NAME.into())
        .spawn(move || {
            // SAFETY: lowers the priority of this thread only.
            let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL) };
            let mut backend = make();
            serve(&worker, &mut backend, &notify);
            drop(backend);
            let mut g = lock(&worker);
            g.finished = true;
            worker.wake.notify_all();
        })
        .ok()?;
    Some(ProcInfo { shared, thread: Some(thread) })
}

/// The reader over Windows, answering through the window's proxy.
pub fn start(proxy: Proxy) -> Option<ProcInfo> {
    oled_sys::log!("tasks: process facts reader started");
    spawn_with(Win32Facts::new, move || {
        let _ = proxy.send(Box::new(ProcInfoDone));
    })
}

/// The loop: wait for work (no timeout), take up to BATCH jobs, read them, put the answers in the outbox and notify
/// once until they are taken.
fn serve<B: Backend>(shared: &Shared, backend: &mut B, notify: &dyn Fn()) {
    let exit = || shared.exit.load(Ordering::Acquire);
    loop {
        let mut batch = Vec::with_capacity(BATCH);
        {
            let mut g = lock(shared);
            while g.queue.is_empty() && !exit() {
                g = shared.wake.wait(g).unwrap_or_else(|e| e.into_inner());
            }
            if exit() {
                return;
            }
            g.stats.wakes += 1;
            while batch.len() < BATCH {
                match g.queue.pop() {
                    Some(j) => batch.push(j),
                    None => break,
                }
            }
        }
        let started = Instant::now();
        let mut answers = Vec::with_capacity(batch.len());
        for job in batch {
            if exit() {
                return;
            }
            answers.push((job.kind, backend.read(job)));
        }
        let busy = u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX);
        let cpu = thread_cpu_100ns();
        let send = {
            let mut g = lock(shared);
            for (kind, a) in answers {
                match (&a, kind) {
                    (Answer::Denied(_) | Answer::Gone(_), _) => g.stats.not_available += 1,
                    (_, Kind::Read) => g.stats.reads += 1,
                    (_, Kind::Refresh) => g.stats.refreshes += 1,
                }
                g.outbox.push(a);
            }
            let over = g.outbox.len().saturating_sub(MAX_OUTBOX);
            g.outbox.drain(..over);
            g.stats.batches += 1;
            g.stats.busy_us = g.stats.busy_us.saturating_add(busy);
            g.stats.cpu_100ns = cpu;
            !std::mem::replace(&mut g.notified, true)
        };
        if send {
            notify();
        }
    }
}

fn filetime_100ns(t: FILETIME) -> u64 {
    (u64::from(t.dwHighDateTime) << 32) | u64::from(t.dwLowDateTime)
}

/// The calling thread's CPU time, kernel and user, in 100 ns; 0 when it cannot be read.
fn thread_cpu_100ns() -> u64 {
    let (mut c, mut e, mut k, mut u) =
        (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: the pseudo handle of this thread; four local out-parameters.
    if unsafe { GetThreadTimes(GetCurrentThread(), &mut c, &mut e, &mut k, &mut u) }.is_err() {
        return 0;
    }
    filetime_100ns(k).saturating_add(filetime_100ns(u))
}

// ------------------------------------------------------------------ Windows' side

/// The answer to a refused OpenProcess: no such pid is Gone, any other refusal not available (Denied).
fn refused(key: ProcKey, code: u32) -> Answer {
    if code == INVALID_PARAMETER {
        Answer::Gone(key)
    } else {
        Answer::Denied(key)
    }
}

/// The reader over Windows: one query handle per job, closed before the next; account names kept by SID.
pub struct Win32Facts {
    names: HashMap<Box<[u8]>, Option<Arc<str>>>,
    /// u64 words: aligned for the UNICODE_STRING the kernel writes first.
    cmd: Vec<u64>,
}

impl Default for Win32Facts {
    fn default() -> Win32Facts {
        Win32Facts::new()
    }
}

impl Win32Facts {
    pub fn new() -> Win32Facts {
        Win32Facts { names: HashMap::new(), cmd: vec![0; CMD_BUF_START / 8] }
    }

    fn user(&mut self, h: HANDLE) -> Option<Arc<str>> {
        let mut token = HANDLE::default();
        // SAFETY: h is an open process handle; token receives a new handle, closed below on every path.
        unsafe { OpenProcessToken(h, TOKEN_QUERY, &mut token) }.ok()?;
        let out = self.user_of_token(token);
        access::close(token);
        out
    }

    fn user_of_token(&mut self, token: HANDLE) -> Option<Arc<str>> {
        let mut len = 0u32;
        // SAFETY: a size query: no buffer; len receives the bytes needed.
        let _ = unsafe { GetTokenInformation(token, TokenUser, None, 0, &mut len) };
        let size = len as usize;
        if size < std::mem::size_of::<TOKEN_USER>() || size > MAX_TOKEN_USER {
            return None;
        }
        let mut buf = vec![0u64; size.div_ceil(8)];
        // SAFETY: buf has at least len writable bytes, aligned for the TOKEN_USER the call writes first.
        unsafe { GetTokenInformation(token, TokenUser, Some(buf.as_mut_ptr().cast()), len, &mut len) }.ok()?;
        // SAFETY: the call succeeded: buf starts with a TOKEN_USER; its SID pointer is followed only once it is found
        // to lie inside buf, below.
        let sid = unsafe { (*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid };
        let start = (sid.0 as usize).checked_sub(buf.as_ptr() as usize)?;
        // SAFETY: the same bytes of buf, read as bytes.
        let bytes = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u8>(), buf.len() * 8) };
        let head = bytes.get(start..start.checked_add(8)?)?;
        // A SID: revision, sub-authority count, a 6-byte authority, then four bytes per sub-authority.
        let sid_len = 8 + 4 * usize::from(*head.get(1)?);
        let sid_bytes = bytes.get(start..start.checked_add(sid_len)?)?;
        // SAFETY: sid points to sid_len bytes inside buf (alive here), checked above.
        if !unsafe { IsValidSid(sid) }.as_bool() || unsafe { GetLengthSid(sid) } as usize != sid_len {
            return None;
        }
        if let Some(name) = self.names.get(sid_bytes) {
            return name.clone();
        }
        let name = account_name(sid);
        if self.names.len() >= MAX_SIDS {
            self.names.clear();
        }
        self.names.insert(sid_bytes.into(), name.clone());
        name
    }

    /// The command line and whether it was cut; None when the kernel does not give it.
    fn command_line(&mut self, h: HANDLE) -> Option<(String, bool)> {
        for _ in 0..2 {
            let cap = self.cmd.len() * 8;
            let mut filled = 0u32;
            // SAFETY: cmd has cap writable bytes, 8-aligned; h has PROCESS_QUERY_LIMITED_INFORMATION, enough for this
            // class; filled receives the bytes written or needed.
            let st = unsafe {
                NtQueryInformationProcess(
                    h,
                    ProcessCommandLineInformation,
                    self.cmd.as_mut_ptr().cast(),
                    cap as u32,
                    &mut filled,
                )
            };
            if st.0 >= 0 {
                return parse_command_line(&self.cmd, filled as usize);
            }
            let need = filled as usize;
            if !STATUS_LARGER.contains(&(st.0 as u32)) || need <= cap || need > CMD_BUF_MAX {
                return None;
            }
            self.cmd.resize(need.div_ceil(8), 0);
        }
        None
    }
}

/// Opens the process of `key` for queries and checks that it is that process; the caller closes the handle.
fn open(key: ProcKey) -> Result<HANDLE, Answer> {
    // SAFETY: OpenProcess takes no pointers; the handle is closed on every path (here or by the caller).
    match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, key.pid) } {
        Ok(h) if access::creation_time(h) == Some(key.created) => Ok(h),
        Ok(h) => {
            access::close(h);
            Err(Answer::Gone(key))
        }
        Err(e) => Err(refused(key, access::win32_code(&e))),
    }
}

fn class_of(h: HANDLE) -> Option<Class> {
    // SAFETY: h is an open process handle.
    match unsafe { GetPriorityClass(h) } {
        0 => None,
        v => Class::from_win32(v),
    }
}

fn throttle_of(h: HANDLE) -> Option<Throttle> {
    let mut st =
        PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ..Default::default() };
    let size = std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32;
    let p = (&mut st as *mut PROCESS_POWER_THROTTLING_STATE).cast();
    // SAFETY: st is a local of the size passed; h is an open process handle.
    unsafe { GetProcessInformation(h, ProcessPowerThrottling, p, size) }.ok()?;
    Some(Throttle::of_masks(st.ControlMask, st.StateMask))
}

/// The name of an account (no domain); None when Windows has none for it.
fn account_name(sid: PSID) -> Option<Arc<str>> {
    let mut name = vec![0u16; 64];
    let mut domain = vec![0u16; 64];
    for _ in 0..2 {
        let (mut n, mut d) = (name.len() as u32, domain.len() as u32);
        let mut kind = SID_NAME_USE::default();
        // SAFETY: sid is a valid SID; name and domain have n and d writable units; the counts are in/out.
        let r = unsafe {
            LookupAccountSidW(
                PCWSTR::null(),
                sid,
                Some(PWSTR(name.as_mut_ptr())),
                &mut n,
                Some(PWSTR(domain.as_mut_ptr())),
                &mut d,
                &mut kind,
            )
        };
        match r {
            Ok(()) => {
                let s = String::from_utf16_lossy(name.get(..n as usize)?);
                return (!s.is_empty()).then(|| Arc::from(s));
            }
            Err(e) if access::win32_code(&e) == ERROR_INSUFFICIENT_BUFFER.0 => {
                let (n, d) = (n as usize, d as usize);
                if n > MAX_NAME_UNITS || d > MAX_NAME_UNITS {
                    return None;
                }
                name.resize(n.max(name.len()), 0);
                domain.resize(d.max(domain.len()), 0);
            }
            Err(_) => return None,
        }
    }
    None
}

/// The text of the kernel's copy in `buf` (`filled` bytes written): a UNICODE_STRING whose text follows it. Another
/// process wrote that text: it is taken only from inside the bytes the call filled, never through the pointer.
fn parse_command_line(buf: &[u64], filled: usize) -> Option<(String, bool)> {
    let cap = buf.len() * 8;
    let filled = filled.min(cap);
    let header = std::mem::size_of::<UNICODE_STRING>();
    if filled < header {
        return None;
    }
    // SAFETY: buf is 8-aligned and holds at least a header (filled <= cap); its integers are read as written and its
    // pointer only compared, never followed.
    let head = unsafe { std::ptr::read(buf.as_ptr().cast::<UNICODE_STRING>()) };
    if head.Length == 0 {
        return Some((String::new(), false));
    }
    let offset = (head.Buffer.0 as usize).checked_sub(buf.as_ptr() as usize)?;
    let span = text_span(offset, usize::from(head.Length), header, filled)?;
    // SAFETY: the same cap bytes of buf, read as u16 (cap is even, the alignment 8).
    let words = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<u16>(), cap / 2) };
    Some(cut_command_line(words.get(span)?))
}

/// The u16 range of the text from its byte `offset` and `len`: after the `header`, even, and inside the `filled`
/// bytes; None otherwise.
fn text_span(offset: usize, len: usize, header: usize, filled: usize) -> Option<std::ops::Range<usize>> {
    let end = offset.checked_add(len)?;
    (offset >= header && offset.is_multiple_of(2) && len.is_multiple_of(2) && end <= filled)
        .then_some(offset / 2..end / 2)
}

/// A command line of at most MAX_CMDLINE_UNITS units (a surrogate pair is never split) and whether it was cut.
pub fn cut_command_line(units: &[u16]) -> (String, bool) {
    if units.len() <= MAX_CMDLINE_UNITS {
        return (String::from_utf16_lossy(units), false);
    }
    let mut end = MAX_CMDLINE_UNITS;
    if units.get(end - 1).is_some_and(|u| (0xD800..0xDC00).contains(u)) {
        end -= 1;
    }
    (String::from_utf16_lossy(units.get(..end).unwrap_or_default()), true)
}

impl Backend for Win32Facts {
    fn read(&mut self, job: Job) -> Answer {
        let h = match open(job.key) {
            Ok(h) => h,
            Err(a) => return a,
        };
        let answer = match job.kind {
            Kind::Read => {
                let (command_line, command_line_cut) = match self.command_line(h) {
                    Some((text, cut)) => (Some(text.into_boxed_str()), cut),
                    None => (None, false),
                };
                let facts = Facts {
                    user: self.user(h),
                    command_line,
                    command_line_cut,
                    class: class_of(h),
                    throttle: throttle_of(h),
                };
                Answer::Facts(job.key, facts)
            }
            Kind::Refresh => Answer::Tuning { key: job.key, class: class_of(h), throttle: throttle_of(h) },
        };
        access::close(h);
        answer
    }
}

// ------------------------------------------------------------------ the book

/// What the book knows of one process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Known {
    /// Asked, not answered yet.
    Waiting,
    Facts(Facts),
    /// Windows refused a query handle, or the key names no live process: never asked again.
    NotAvailable,
}

#[derive(Debug)]
struct Entry {
    known: Known,
    /// When the facts, or their class and throttling, were last read; None: never read again (a scene's).
    read_at: Option<Instant>,
    /// When the key's job was sent and whether at the front; None: nothing waits in the reader.
    sent: Option<(Instant, bool)>,
    /// The class and the throttling are read again (false once a re-read was refused or Windows gave neither).
    refresh: bool,
    /// The ask that last named the key.
    asked: u64,
    bytes: usize,
}

impl Entry {
    fn new(sent: Option<(Instant, bool)>, asked: u64) -> Entry {
        Entry { known: Known::Waiting, read_at: None, sent, refresh: false, asked, bytes: bytes_of(&Known::Waiting) }
    }
}

fn bytes_of(k: &Known) -> usize {
    let texts = match k {
        Known::Facts(f) => f.user.as_deref().map_or(0, str::len) + f.command_line.as_deref().map_or(0, str::len),
        _ => 0,
    };
    std::mem::size_of::<(ProcKey, Entry)>() + texts
}

/// The answers the rows read, by key (pid and create time): a reused pid is another key and finds nothing of the old
/// process. At most MAX_ENTRIES entries and MAX_BOOK_BYTES; the least recently asked go first, never one the latest ask
/// named. Entries go when their process leaves the snapshot (retain_live).
#[derive(Debug, Default)]
pub struct ProcInfoBook {
    entries: HashMap<ProcKey, Entry>,
    bytes: usize,
    tick: u64,
}

impl ProcInfoBook {
    /// The jobs an ask of `keys` (the rows shown, `visible` for the ones on screen) sends now: a Read for a key not
    /// known, not sent, sent REASK_MS ago or more, or sent at the back and now visible; a Refresh, by the same rule,
    /// for facts read REFRESH_MS ago or more. Marks them sent.
    pub fn jobs_for(&mut self, keys: &[ProcKey], visible: bool, now: Instant) -> Vec<Job> {
        self.tick += 1;
        let tick = self.tick;
        let since = |t: Instant| now.saturating_duration_since(t);
        let due = |sent: Option<(Instant, bool)>| match sent {
            None => true,
            Some((at, front)) => since(at) >= Duration::from_millis(REASK_MS) || (visible && !front),
        };
        let mut jobs = Vec::new();
        for &key in keys {
            if let Some(e) = self.entries.get_mut(&key) {
                e.asked = tick;
                let kind = match e.known {
                    Known::Waiting => Kind::Read,
                    Known::Facts(_) => Kind::Refresh,
                    Known::NotAvailable => continue,
                };
                let stale = e.read_at.is_some_and(|t| since(t) >= Duration::from_millis(REFRESH_MS));
                if due(e.sent) && (kind == Kind::Read || (e.refresh && stale)) {
                    e.sent = Some((now, visible));
                    jobs.push(Job { key, kind });
                }
                continue;
            }
            if self.entries.len() >= MAX_ENTRIES && !self.evict_one(None) {
                continue; // every entry was named by this ask
            }
            let e = Entry::new(Some((now, visible)), tick);
            self.bytes += e.bytes;
            self.entries.insert(key, e);
            jobs.push(Job { key, kind: Kind::Read });
        }
        jobs
    }

    /// Keys the reader did not keep (refused, or pushed out of its queue): sent again with the next ask.
    pub fn not_waiting(&mut self, keys: &[ProcKey]) {
        for k in keys {
            if let Some(e) = self.entries.get_mut(k) {
                e.sent = None;
            }
        }
    }

    /// Asks the reader for `keys` (jobs_for, then the reader's queue), after taking the answers already waiting (so
    /// that a ProcInfoDone left unhandled never stops the notifications); true when a known fact changed. One ask names
    /// every row on screen: the latest ask's rows are the ones the caps never push out.
    pub fn request(&mut self, r: &ProcInfo, keys: &[ProcKey], visible: bool, now: Instant) -> bool {
        let changed = self.take_from(r, now);
        let jobs = self.jobs_for(keys, visible, now);
        let dropped = r.request(&jobs, visible);
        self.not_waiting(&dropped);
        changed
    }

    /// Takes the reader's answers (after a ProcInfoDone); true when a known fact changed.
    pub fn take_from(&mut self, r: &ProcInfo, now: Instant) -> bool {
        self.apply(r.take(), now)
    }

    /// Stores answers; an answer for a key the book no longer holds is dropped. True when a known fact changed.
    pub fn apply(&mut self, answers: Vec<Answer>, now: Instant) -> bool {
        let mut changed = false;
        for a in answers {
            let key = a.key();
            let Some(e) = self.entries.get_mut(&key) else { continue };
            e.sent = None;
            let next = match (a, &mut e.known) {
                (Answer::Facts(_, f), _) => {
                    e.read_at = Some(now);
                    e.refresh = f.class.is_some() || f.throttle.is_some();
                    Known::Facts(f)
                }
                (Answer::Tuning { class, throttle, .. }, Known::Facts(f)) => {
                    changed |= f.class != class || f.throttle != throttle;
                    f.class = class;
                    f.throttle = throttle;
                    e.read_at = Some(now);
                    e.refresh = class.is_some() || throttle.is_some();
                    continue;
                }
                (Answer::Tuning { .. }, _) => continue,
                (Answer::Denied(_) | Answer::Gone(_), Known::Facts(_)) => {
                    e.refresh = false;
                    continue;
                }
                (Answer::Denied(_) | Answer::Gone(_), _) => Known::NotAvailable,
            };
            changed |= e.known != next;
            self.store(key, next);
        }
        changed
    }

    /// Sets what is known of `key`, or forgets it (scenes and tests preset a book with it; nothing re-reads a set
    /// entry). A new key finds no room when every entry was named by the latest ask.
    pub fn set(&mut self, key: ProcKey, known: Option<Known>) {
        let Some(known) = known else {
            if let Some(e) = self.entries.remove(&key) {
                self.bytes -= e.bytes;
            }
            return;
        };
        if !self.entries.contains_key(&key) {
            if self.entries.len() >= MAX_ENTRIES && !self.evict_one(Some(key)) {
                return; // every entry was named by the latest ask
            }
            let e = Entry::new(None, self.tick);
            self.bytes += e.bytes;
            self.entries.insert(key, e);
        }
        if let Some(e) = self.entries.get_mut(&key) {
            e.read_at = None;
            e.refresh = false;
            e.sent = None;
        }
        self.store(key, known);
    }

    /// Keeps the entries whose process `alive` says still lives.
    pub fn retain_live(&mut self, mut alive: impl FnMut(ProcKey) -> bool) {
        let mut freed = 0;
        self.entries.retain(|k, e| {
            let keep = alive(*k);
            if !keep {
                freed += e.bytes;
            }
            keep
        });
        self.bytes -= freed;
    }

    pub fn get(&self, key: ProcKey) -> Option<&Known> {
        self.entries.get(&key).map(|e| &e.known)
    }

    pub fn facts(&self, key: ProcKey) -> Option<&Facts> {
        match self.get(key) {
            Some(Known::Facts(f)) => Some(f),
            _ => None,
        }
    }

    pub fn user(&self, key: ProcKey) -> Option<&str> {
        self.facts(key).and_then(|f| f.user.as_deref())
    }

    pub fn command_line(&self, key: ProcKey) -> Option<&str> {
        self.facts(key).and_then(|f| f.command_line.as_deref())
    }

    pub fn class(&self, key: ProcKey) -> Option<Class> {
        self.facts(key).and_then(|f| f.class)
    }

    pub fn efficiency(&self, key: ProcKey) -> Option<bool> {
        self.facts(key).and_then(Facts::efficiency)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// The bytes held, texts and entries.
    pub fn bytes(&self) -> usize {
        self.bytes
    }

    /// Puts `known` in the entry of `key` (which exists) within the byte cap: the least recently asked other entries
    /// go first; when every other one was named by the latest ask, these facts keep no command line.
    fn store(&mut self, key: ProcKey, mut known: Known) {
        let Some(old) = self.entries.get(&key).map(|e| e.bytes) else { return };
        let mut bytes = bytes_of(&known);
        while self.bytes - old + bytes > MAX_BOOK_BYTES {
            if self.evict_one(Some(key)) {
                continue;
            }
            if let Known::Facts(f) = &mut known {
                f.command_line = None;
            }
            bytes = bytes_of(&known);
            break;
        }
        if let Some(e) = self.entries.get_mut(&key) {
            self.bytes = self.bytes - e.bytes + bytes;
            e.bytes = bytes;
            e.known = known;
        }
    }

    /// Removes the least recently asked entry not named by the latest ask (and not `keep`); false when there is none.
    fn evict_one(&mut self, keep: Option<ProcKey>) -> bool {
        let tick = self.tick;
        let oldest = self
            .entries
            .iter()
            .filter(|(k, e)| e.asked < tick && Some(**k) != keep)
            .min_by_key(|(_, e)| e.asked)
            .map(|(k, _)| *k);
        match oldest.and_then(|k| self.entries.remove(&k)) {
            Some(e) => {
                self.bytes -= e.bytes;
                true
            }
            None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_open_is_gone_only_for_a_pid_that_names_nothing() {
        let k = ProcKey { pid: 9, created: 1 };
        assert_eq!(refused(k, INVALID_PARAMETER), Answer::Gone(k));
        assert_eq!(refused(k, access::ACCESS_DENIED), Answer::Denied(k));
        assert_eq!(refused(k, 1), Answer::Denied(k), "any other refusal: not available, never retried");
    }

    #[test]
    fn the_text_span_stays_inside_the_filled_bytes() {
        let h = 16;
        assert_eq!(text_span(16, 8, h, 24), Some(8..12));
        assert_eq!(text_span(16, 8, h, 23), None, "past the filled bytes");
        assert_eq!(text_span(14, 4, h, 64), None, "inside the header");
        assert_eq!(text_span(17, 4, h, 64), None, "odd offset");
        assert_eq!(text_span(16, 3, h, 64), None, "odd length");
        assert_eq!(text_span(usize::MAX - 1, 4, h, 64), None, "overflow");
    }

    /// A buffer as the kernel fills it: the UNICODE_STRING, then the text; `point` moves the text's pointer.
    fn kernel_copy(text: &str, point: impl FnOnce(usize) -> usize) -> (Vec<u64>, usize) {
        let units: Vec<u16> = text.encode_utf16().collect();
        let header = std::mem::size_of::<UNICODE_STRING>();
        let mut buf = vec![0u64; (header + units.len() * 2).div_ceil(8) + 1];
        let base = buf.as_ptr() as usize;
        let n = (units.len() * 2) as u16;
        let head = UNICODE_STRING { Length: n, MaximumLength: n, Buffer: PWSTR(point(base + header) as *mut u16) };
        // SAFETY: buf holds the header and the units after it; the pointer written is never followed.
        unsafe {
            let p = buf.as_mut_ptr().cast::<u8>();
            std::ptr::write(p.cast::<UNICODE_STRING>(), head);
            std::ptr::copy_nonoverlapping(units.as_ptr(), p.add(header).cast::<u16>(), units.len());
        }
        (buf, header + units.len() * 2)
    }

    #[test]
    fn the_kernel_copy_is_read_only_from_inside_the_buffer() {
        let (buf, filled) = kernel_copy("app.exe --x", |p| p);
        assert_eq!(parse_command_line(&buf, filled), Some(("app.exe --x".to_string(), false)));
        let (buf, filled) = kernel_copy("app.exe --x", |p| p + 4096);
        assert_eq!(parse_command_line(&buf, filled), None, "a pointer past the buffer");
        let (buf, filled) = kernel_copy("app.exe --x", |p| p - 64);
        assert_eq!(parse_command_line(&buf, filled), None, "a pointer before it");
        let (buf, filled) = kernel_copy("app.exe --x", |p| p);
        assert_eq!(parse_command_line(&buf, filled - 2), None, "the text longer than what was filled");
        assert_eq!(parse_command_line(&buf, 4), None, "less than a header");
        let (buf, filled) = kernel_copy("", |_| 0);
        assert_eq!(parse_command_line(&buf, filled), Some((String::new(), false)));
    }
}
