//! Disks, adapters and processor facts, read on their own thread ("tasks-sys") so the sampler tick never waits for them.
//!
//! The thread sleeps on a condition variable with no timeout: it reads once each time the sampler pokes it, which the
//! sampler does once per tick while a need asks for the data, so the page cadence is the tick's own and a hidden,
//! minimised or paused window never wakes it. The thread starts at the first poke; with empty needs it never exists.
//! The tick only takes a Mutex slot and signals the condition.
use crate::engine::frame::{Frame, Sampler};
use crate::engine::need::{Need, NeedSet};
use oled_sysmon::cpuinfo::{CpuFacts, CpuReading, CpuState};
use oled_sysmon::disk::{DiskReport, DiskState};
use oled_sysmon::net::{NetReport, NetState};
use oled_sysmon::SysmonError;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use windows::Win32::Foundation::FILETIME;
use windows::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};

pub const WANT_DISKS: u8 = 1;
pub const WANT_NICS: u8 = 2;
pub const WANT_CPU: u8 = 4;

/// Kernel plus user time of the "tasks-sys" thread in this process, 100 ns units, as of its last read (the bench reads it).
static THREAD_CPU_100NS: AtomicU64 = AtomicU64::new(0);
/// Reads completed by every "tasks-sys" thread of this process.
static READS_TOTAL: AtomicU64 = AtomicU64::new(0);

pub fn sys_thread_cpu_100ns() -> u64 {
    THREAD_CPU_100NS.load(Ordering::Relaxed)
}

pub fn sys_reads_total() -> u64 {
    READS_TOTAL.load(Ordering::Relaxed)
}

/// A result older than this when the sampler comes back (a stop in between) is dropped, not shown as current.
pub const STALE_US: u64 = 15_000_000;

/// What the thread read last. A part is None while its need was not asked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SysExtra {
    /// 1 for the first read of a thread, then up by one.
    pub seq: u64,
    pub disks: Option<DiskReport>,
    pub nics: Option<NetReport>,
    /// Current speed and uptime.
    pub cpu: Option<CpuReading>,
    /// Architecture, topology, virtualisation: read once and kept.
    pub cpu_facts: Option<CpuFacts>,
}

/// The wanted parts of a need set.
pub fn want_of(need: NeedSet) -> u8 {
    let mut w = 0;
    if need.has(Need::Disks) {
        w |= WANT_DISKS;
    }
    if need.has(Need::Nics) {
        w |= WANT_NICS;
    }
    if need.has(Need::CpuFacts) {
        w |= WANT_CPU;
    }
    w
}

/// The readers behind the thread, so tests can stand in for the machine.
pub trait SysSource: Send {
    /// Fills the parts in `want` and leaves the others None. A part that was not wanted is forgotten, so the rates
    /// of its next read never span the gap.
    fn read(&mut self, want: u8, out: &mut SysExtra);
}

/// The real readers of oled-sysmon.
#[derive(Default)]
pub struct WinSys {
    disks: Option<DiskState>,
    nets: Option<NetState>,
    cpu: Option<CpuState>,
}

impl SysSource for WinSys {
    fn read(&mut self, want: u8, out: &mut SysExtra) {
        if want & WANT_DISKS != 0 {
            out.disks = Some(self.disks.get_or_insert_with(DiskState::new).read());
        } else {
            self.disks = None;
        }
        if want & WANT_NICS != 0 {
            out.nics = Some(self.nets.get_or_insert_with(NetState::new).read());
        } else {
            self.nets = None;
        }
        if want & WANT_CPU != 0 {
            let cpu = self.cpu.get_or_insert_with(CpuState::new);
            out.cpu = Some(cpu.read());
            out.cpu_facts = Some(cpu.facts());
        } else {
            self.cpu = None;
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[derive(Default)]
struct Ctl {
    pending: bool,
    exit: bool,
    want: u8,
}

struct Shared<S> {
    /// Taken by the worker when it starts.
    src: Mutex<Option<S>>,
    ctl: Mutex<Ctl>,
    cv: Condvar,
    slot: Mutex<Option<Arc<SysExtra>>>,
    reads: AtomicU64,
    wakes: AtomicU64,
    alive: AtomicBool,
}

fn thread_cpu_100ns() -> u64 {
    let (mut c, mut e, mut k, mut u) =
        (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: the pseudo handle of this thread needs no closing; the out pointers are locals.
    let ok = unsafe { GetThreadTimes(GetCurrentThread(), &mut c, &mut e, &mut k, &mut u) };
    if ok.is_err() {
        return 0;
    }
    let join = |f: FILETIME| (u64::from(f.dwHighDateTime) << 32) | u64::from(f.dwLowDateTime);
    join(k) + join(u)
}

fn worker<S: SysSource>(shared: &Shared<S>) {
    let Some(mut src) = lock(&shared.src).take() else { return };
    shared.alive.store(true, Ordering::Release);
    let mut seq = 0u64;
    loop {
        let want = {
            let mut g = lock(&shared.ctl);
            while !g.pending && !g.exit {
                g = shared.cv.wait(g).unwrap_or_else(|e| e.into_inner());
            }
            shared.wakes.fetch_add(1, Ordering::Relaxed);
            if g.exit {
                break;
            }
            g.pending = false;
            g.want
        };
        if want == 0 {
            continue;
        }
        let mut out = SysExtra::default();
        src.read(want, &mut out);
        if lock(&shared.ctl).exit {
            break;
        }
        seq += 1;
        out.seq = seq;
        *lock(&shared.slot) = Some(Arc::new(out));
        THREAD_CPU_100NS.store(thread_cpu_100ns(), Ordering::Relaxed);
        READS_TOTAL.fetch_add(1, Ordering::Relaxed);
        shared.reads.fetch_add(1, Ordering::Relaxed);
    }
    shared.alive.store(false, Ordering::Release);
}

/// Pokes the thread once per tick and hands the latest result to the frame. need() is Disks; wanted() is any of the
/// three needs the thread serves.
pub struct SysSampler<S: SysSource + 'static> {
    shared: Arc<Shared<S>>,
    started: bool,
    /// u64::MAX before the first call.
    last_call_us: u64,
    error: Option<u32>,
}

impl<S: SysSource + 'static> SysSampler<S> {
    pub fn new(src: S) -> Self {
        SysSampler {
            shared: Arc::new(Shared {
                src: Mutex::new(Some(src)),
                ctl: Mutex::new(Ctl::default()),
                cv: Condvar::new(),
                slot: Mutex::new(None),
                reads: AtomicU64::new(0),
                wakes: AtomicU64::new(0),
                alive: AtomicBool::new(false),
            }),
            started: false,
            last_call_us: u64::MAX,
            error: None,
        }
    }

    /// Reads the thread has completed.
    pub fn reads(&self) -> u64 {
        self.shared.reads.load(Ordering::Relaxed)
    }

    /// Times the thread woke up (zero while nobody asked).
    pub fn wakes(&self) -> u64 {
        self.shared.wakes.load(Ordering::Relaxed)
    }

    /// True from the thread's start until it ends.
    pub fn thread_alive(&self) -> bool {
        self.shared.alive.load(Ordering::Acquire)
    }

    pub fn thread_started(&self) -> bool {
        self.started
    }

    /// Win32 code of the last failure to start the thread.
    pub fn start_error(&self) -> Option<u32> {
        self.error
    }

    fn start_worker(&mut self) -> Result<(), u32> {
        if self.started {
            return Ok(());
        }
        let shared = Arc::clone(&self.shared);
        std::thread::Builder::new()
            .name("tasks-sys".into())
            .stack_size(256 * 1024)
            .spawn(move || worker(&shared))
            .map_err(|e| e.raw_os_error().map_or(8, |c| c as u32))?;
        self.started = true;
        Ok(())
    }

    fn poke(&self, want: u8) {
        let mut g = lock(&self.shared.ctl);
        g.want = want;
        g.pending = true;
        drop(g);
        self.shared.cv.notify_one();
    }
}

impl<S: SysSource + 'static> Sampler for SysSampler<S> {
    fn need(&self) -> Need {
        Need::Disks
    }

    fn wanted(&self, need: NeedSet) -> bool {
        want_of(need) != 0
    }

    fn sample(&mut self, now_us: u64, out: &mut Frame) -> Result<(), SysmonError> {
        let want = want_of(out.need);
        if want == 0 {
            return Ok(());
        }
        let gap = self.last_call_us != u64::MAX && now_us.saturating_sub(self.last_call_us) >= STALE_US;
        self.last_call_us = now_us;
        {
            let mut slot = lock(&self.shared.slot);
            if gap {
                *slot = None;
            }
            out.sys_extra = slot.clone();
        }
        match self.start_worker() {
            Ok(()) => self.poke(want),
            Err(code) => self.error = Some(code),
        }
        Ok(())
    }
}

/// Tells the thread to end; never joins it (it may sit inside a slow disk call and ends with the process).
impl<S: SysSource + 'static> Drop for SysSampler<S> {
    fn drop(&mut self) {
        lock(&self.shared.ctl).exit = true;
        self.shared.cv.notify_one();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    use std::time::{Duration, Instant};

    /// Counts its reads; optionally blocks inside a read until released.
    struct Fake {
        reads: Arc<AtomicUsize>,
        wants: Arc<Mutex<Vec<u8>>>,
        gate: Option<Arc<(Mutex<bool>, Condvar)>>,
    }

    impl SysSource for Fake {
        fn read(&mut self, want: u8, out: &mut SysExtra) {
            self.reads.fetch_add(1, Ordering::SeqCst);
            lock(&self.wants).push(want);
            if let Some(g) = &self.gate {
                let mut open = lock(&g.0);
                while !*open {
                    open = g.1.wait(open).unwrap_or_else(|e| e.into_inner());
                }
            }
            if want & WANT_DISKS != 0 {
                out.disks = Some(DiskReport::default());
            }
            if want & WANT_NICS != 0 {
                out.nics = Some(NetReport::default());
            }
        }
    }

    fn fake() -> (Fake, Arc<AtomicUsize>, Arc<Mutex<Vec<u8>>>) {
        let (reads, wants) = (Arc::new(AtomicUsize::new(0)), Arc::new(Mutex::new(Vec::new())));
        (Fake { reads: Arc::clone(&reads), wants: Arc::clone(&wants), gate: None }, reads, wants)
    }

    fn until(what: &str, mut f: impl FnMut() -> bool) {
        let t = Instant::now();
        while !f() {
            assert!(t.elapsed() < Duration::from_secs(5), "timed out waiting for {what}");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn frame(need: &[Need]) -> Frame {
        Frame { need: need.iter().fold(NeedSet::EMPTY, |s, n| s.with(*n)), ..Frame::default() }
    }

    #[test]
    fn want_follows_the_three_needs() {
        let w = |n: &[Need]| want_of(n.iter().fold(NeedSet::EMPTY, |s, x| s.with(*x)));
        assert_eq!(w(&[]), 0);
        assert_eq!(w(&[Need::Procs, Need::PerCore, Need::Services]), 0);
        assert_eq!(w(&[Need::Disks]), WANT_DISKS);
        assert_eq!(w(&[Need::Nics]), WANT_NICS);
        assert_eq!(w(&[Need::CpuFacts]), WANT_CPU);
        assert_eq!(w(&[Need::Disks, Need::Nics, Need::CpuFacts]), WANT_DISKS | WANT_NICS | WANT_CPU);
    }

    #[test]
    fn wanted_is_any_of_the_three() {
        let (f, _, _) = fake();
        let s = SysSampler::new(f);
        let set = |n: Need| NeedSet::EMPTY.with(n);
        assert!(!s.wanted(NeedSet::EMPTY));
        assert!(!s.wanted(set(Need::Procs)));
        assert!(s.wanted(set(Need::Disks)) && s.wanted(set(Need::Nics)) && s.wanted(set(Need::CpuFacts)));
    }

    #[test]
    fn no_need_no_thread() {
        let (f, reads, _) = fake();
        let mut s = SysSampler::new(f);
        let mut fr = frame(&[Need::Procs]);
        for t in 0..5 {
            s.sample(t * 1_000_000, &mut fr).unwrap();
        }
        std::thread::sleep(Duration::from_millis(100));
        assert!(!s.thread_started() && !s.thread_alive());
        assert_eq!((s.wakes(), s.reads(), reads.load(Ordering::SeqCst)), (0, 0, 0));
        assert!(fr.sys_extra.is_none());
    }

    #[test]
    fn one_read_per_poke_and_the_result_arrives_a_tick_later() {
        let (f, reads, wants) = fake();
        let mut s = SysSampler::new(f);
        let mut fr = frame(&[Need::Disks, Need::Nics]);
        s.sample(0, &mut fr).unwrap();
        assert!(fr.sys_extra.is_none(), "the first tick has no result yet");
        until("the first read", || s.reads() == 1);
        let mut fr2 = frame(&[Need::Disks, Need::Nics]);
        s.sample(1_000_000, &mut fr2).unwrap();
        let x = fr2.sys_extra.clone().expect("the first read");
        assert_eq!(x.seq, 1);
        assert!(x.disks.is_some() && x.nics.is_some() && x.cpu.is_none());
        until("the second read", || s.reads() == 2);
        assert_eq!(reads.load(Ordering::SeqCst), 2);
        assert_eq!(*lock(&wants), vec![WANT_DISKS | WANT_NICS; 2]);
        // No poke: no read.
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(reads.load(Ordering::SeqCst), 2);
        assert!(s.thread_alive());
    }

    #[test]
    fn the_wanted_parts_follow_the_need() {
        let (f, _, wants) = fake();
        let mut s = SysSampler::new(f);
        s.sample(0, &mut frame(&[Need::Disks])).unwrap();
        until("a read", || s.reads() == 1);
        s.sample(1_000_000, &mut frame(&[Need::Nics])).unwrap();
        until("a second read", || s.reads() == 2);
        assert_eq!(*lock(&wants), vec![WANT_DISKS, WANT_NICS]);
    }

    #[test]
    fn the_tick_never_waits_for_the_thread() {
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (mut f, reads, _) = fake();
        f.gate = Some(Arc::clone(&gate));
        let mut s = SysSampler::new(f);
        let mut fr = frame(&[Need::Disks]);
        s.sample(0, &mut fr).unwrap();
        until("the read to be inside", || reads.load(Ordering::SeqCst) == 1);
        let t = Instant::now();
        for i in 1..=50u64 {
            let mut fr = frame(&[Need::Disks]);
            s.sample(i * 1_000, &mut fr).unwrap();
            assert!(fr.sys_extra.is_none());
        }
        assert!(t.elapsed() < Duration::from_millis(200), "50 ticks took {:?}", t.elapsed());
        assert_eq!(s.reads(), 0);
        // Release: the pokes that piled up are one read.
        *lock(&gate.0) = true;
        gate.1.notify_all();
        until("both reads", || s.reads() == 2);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(s.reads(), 2, "the pokes coalesce");
    }

    #[test]
    fn a_result_after_a_long_gap_is_dropped() {
        let (f, _, _) = fake();
        let mut s = SysSampler::new(f);
        s.sample(0, &mut frame(&[Need::Disks])).unwrap();
        until("a read", || s.reads() == 1);
        let mut fr = frame(&[Need::Disks]);
        s.sample(STALE_US - 1, &mut fr).unwrap();
        assert!(fr.sys_extra.is_some());
        until("a read", || s.reads() == 2);
        let mut fr = frame(&[Need::Disks]);
        s.sample(STALE_US - 1 + STALE_US, &mut fr).unwrap();
        assert!(fr.sys_extra.is_none(), "the old result is not current");
    }

    #[test]
    fn dropping_the_sampler_ends_the_thread() {
        let (f, _, _) = fake();
        let mut s = SysSampler::new(f);
        s.sample(0, &mut frame(&[Need::Disks])).unwrap();
        until("alive", || s.thread_alive());
        let shared = Arc::clone(&s.shared);
        drop(s);
        until("the thread to end", || !shared.alive.load(Ordering::Acquire));
    }

    #[test]
    fn the_real_readers_answer_on_this_machine() {
        let mut w = WinSys::default();
        let mut x = SysExtra::default();
        w.read(WANT_DISKS | WANT_NICS | WANT_CPU, &mut x);
        assert!(x.disks.is_some() && x.nics.is_some());
        let facts = x.cpu_facts.expect("facts");
        assert!(facts.logical >= 1);
        assert!(x.cpu.expect("reading").uptime_ms > 0);
        let mut y = SysExtra::default();
        w.read(WANT_CPU, &mut y);
        assert!(y.disks.is_none() && y.nics.is_none() && y.cpu.is_some());
    }
}
