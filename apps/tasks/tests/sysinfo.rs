//! The "tasks-sys" thread under the real sampler host: it starts only on a need, stays asleep while the window is hidden,
//! minimised or paused, and the tick never waits for it. The machine is played by a fake source.
#![cfg(windows)]

use oled_sysmon::disk::DiskReport;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use tasks::engine::cadence::{Control, Refresh};
use tasks::engine::frame::{Frame, Sampler};
use tasks::engine::host::{FrameSink, SamplerHost};
use tasks::engine::need::{Need, NeedSet};
use tasks::engine::sysinfo::{SysExtra, SysSampler, SysSource, WANT_DISKS};

#[derive(Default)]
struct Probe {
    reads: AtomicUsize,
    gone: AtomicBool,
    gate: Mutex<bool>,
    open: Condvar,
    block: AtomicBool,
}

struct Fake(Arc<Probe>);

impl SysSource for Fake {
    fn read(&mut self, want: u8, out: &mut SysExtra) {
        self.0.reads.fetch_add(1, SeqCst);
        if self.0.block.load(SeqCst) {
            let mut open = self.0.gate.lock().unwrap();
            while !*open {
                open = self.0.open.wait(open).unwrap();
            }
        }
        if want & WANT_DISKS != 0 {
            out.disks = Some(DiskReport::default());
        }
    }
}

impl Drop for Fake {
    fn drop(&mut self) {
        self.0.gone.store(true, SeqCst);
    }
}

struct Sink;

impl FrameSink for Sink {
    fn ready(&self) {}
}

/// Stands in for the process sampler so every tick has something to do and the frame counts.
struct Procs;

impl Sampler for Procs {
    fn need(&self) -> Need {
        Need::Procs
    }
    fn sample(&mut self, _now_us: u64, _out: &mut Frame) -> Result<(), oled_sysmon::SysmonError> {
        Ok(())
    }
}

fn need(list: &[Need]) -> NeedSet {
    list.iter().fold(NeedSet::EMPTY, |s, n| s.with(*n))
}

fn live(n: &[Need]) -> Control {
    Control {
        visible: true,
        foreground: true,
        minimised_or_cloaked: false,
        display_off: false,
        refresh: Refresh::One,
        idle: false,
        need: need(n),
    }
}

fn start(p: &Arc<Probe>, c: Control) -> SamplerHost {
    let samplers: Vec<Box<dyn Sampler>> = vec![Box::new(Procs), Box::new(SysSampler::new(Fake(Arc::clone(p))))];
    SamplerHost::start(Box::new(Sink), samplers, c).expect("start")
}

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let t = Instant::now();
    while !f() {
        assert!(t.elapsed() < Duration::from_secs(8), "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn empty_needs_never_read() {
    let p = Arc::new(Probe::default());
    let host = start(&p, live(&[Need::Procs]));
    std::thread::sleep(Duration::from_millis(2500));
    assert!(host.stats().iterations >= 2);
    assert_eq!(p.reads.load(SeqCst), 0);
    let mut f = Frame::default();
    assert!(host.take(&mut f));
    assert!(f.sys_extra.is_none());
    host.stop();
    until("the source to be dropped", || p.gone.load(SeqCst));
}

#[test]
fn a_need_starts_the_reads_at_the_page_cadence() {
    let p = Arc::new(Probe::default());
    let host = start(&p, live(&[Need::Procs, Need::Disks]));
    std::thread::sleep(Duration::from_millis(2500));
    let n = p.reads.load(SeqCst);
    assert!((2..=4).contains(&n), "reads {n}");
    let mut f = Frame::default();
    assert!(host.take(&mut f));
    let x = f.sys_extra.expect("the thread's result reaches the frame");
    assert!(x.disks.is_some() && x.nics.is_none());
    host.stop();
    until("the thread to end", || p.gone.load(SeqCst));
}

#[test]
fn hidden_minimised_cloaked_display_off_and_paused_never_read() {
    for (name, c) in [
        ("hidden", Control { visible: false, ..live(&[Need::Procs, Need::Disks]) }),
        ("minimised", Control { minimised_or_cloaked: true, ..live(&[Need::Procs, Need::Disks]) }),
        ("display off", Control { display_off: true, ..live(&[Need::Procs, Need::Disks]) }),
        ("paused", Control { refresh: Refresh::Paused, ..live(&[Need::Procs, Need::Disks]) }),
    ] {
        let p = Arc::new(Probe::default());
        let host = start(&p, c);
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(p.reads.load(SeqCst), 0, "{name}");
        assert_eq!(host.stats().iterations, 0, "{name}");
        host.stop();
    }
}

#[test]
fn hiding_stops_the_reads_and_showing_restarts_them() {
    let p = Arc::new(Probe::default());
    let host = start(&p, live(&[Need::Procs, Need::Disks]));
    until("a read", || p.reads.load(SeqCst) >= 1);
    host.set_control(Control { visible: false, ..live(&[Need::Procs, Need::Disks]) });
    std::thread::sleep(Duration::from_millis(300));
    let at = p.reads.load(SeqCst);
    std::thread::sleep(Duration::from_millis(1800));
    assert_eq!(p.reads.load(SeqCst), at, "no reads while hidden");
    host.set_control(live(&[Need::Procs, Need::Disks]));
    until("reads again", || p.reads.load(SeqCst) > at);
    host.stop();
}

#[test]
fn dropping_the_need_stops_the_reads() {
    let p = Arc::new(Probe::default());
    let host = start(&p, live(&[Need::Procs, Need::Disks]));
    until("a read", || p.reads.load(SeqCst) >= 1);
    host.set_control(live(&[Need::Procs]));
    std::thread::sleep(Duration::from_millis(300));
    let at = p.reads.load(SeqCst);
    std::thread::sleep(Duration::from_millis(1800));
    assert_eq!(p.reads.load(SeqCst), at);
    host.stop();
}

#[test]
fn a_blocked_read_never_holds_the_tick() {
    let p = Arc::new(Probe::default());
    p.block.store(true, SeqCst);
    let c = Control { refresh: Refresh::Half, ..live(&[Need::Procs, Need::Disks]) };
    let host = start(&p, c);
    until("the read to block", || p.reads.load(SeqCst) == 1);
    let before = host.stats().iterations;
    std::thread::sleep(Duration::from_millis(2200));
    let ticks = host.stats().iterations - before;
    assert!(ticks >= 3, "the ticks went on: {ticks}");
    assert!(host.stats().last_tick_us < 100_000, "last tick {} us", host.stats().last_tick_us);
    let t = Instant::now();
    host.stop();
    assert!(t.elapsed() < Duration::from_millis(1500), "stop took {:?}", t.elapsed());
    // Let the detached thread go.
    *p.gate.lock().unwrap() = true;
    p.open.notify_all();
    until("the thread to end", || p.gone.load(SeqCst));
}
