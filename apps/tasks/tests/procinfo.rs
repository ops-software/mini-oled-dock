//! The process facts reader: its queue (visible rows first, bounded), its book (keyed by pid and create time, bounded
//! in entries and bytes, a refusal kept as not available), its thread (reads only while asked, one notification until
//! the answers are taken, stops within a second) and, in CI, real reads of testee children this file starts: user,
//! command line, priority class, efficiency mode, a long command line cut, a child that refuses queries. No test reads
//! another process, and no test prints a user name or a command line.

use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use oled_sysmon::{ProcKey, ProcTable, SnapshotReader};
use tasks::app::exec::tune::{Class, PriorityClass, Throttle};
use tasks::app::procinfo::{
    self, cut_command_line, spawn_with, Answer, Backend, Facts, Job, Kind, Known, ProcInfo, ProcInfoBook, Queue,
    Win32Facts, BATCH, MAX_BOOK_BYTES, MAX_CMDLINE_UNITS, MAX_ENTRIES, MAX_PENDING, REASK_MS, REFRESH_MS, STOP_WAIT_MS,
};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::Security::{
    InitializeAcl, InitializeSecurityDescriptor, SetSecurityDescriptorDacl, ACL, ACL_REVISION, PSECURITY_DESCRIPTOR,
    SECURITY_ATTRIBUTES,
};
use windows::Win32::System::Threading::{
    CreateProcessW, GetProcessTimes, OpenProcess, ProcessPowerThrottling, SetPriorityClass, SetProcessInformation,
    TerminateProcess, ABOVE_NORMAL_PRIORITY_CLASS, BELOW_NORMAL_PRIORITY_CLASS, CREATE_NO_WINDOW,
    PROCESS_CREATION_FLAGS, PROCESS_INFORMATION, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
    PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE, PROCESS_QUERY_LIMITED_INFORMATION,
    STARTUPINFOW,
};

fn key(pid: u32) -> ProcKey {
    ProcKey { pid, created: 133_500_000_000_000_000 + u64::from(pid) * 1000 }
}

fn read(k: ProcKey) -> Job {
    Job { key: k, kind: Kind::Read }
}

fn refresh(k: ProcKey) -> Job {
    Job { key: k, kind: Kind::Refresh }
}

fn facts(user: &str, line: &str) -> Facts {
    Facts {
        user: Some(Arc::from(user)),
        command_line: Some(line.into()),
        command_line_cut: false,
        class: Some(Class::Level(PriorityClass::Normal)),
        throttle: Some(Throttle::Auto),
    }
}

fn keys_of(jobs: &[Job]) -> Vec<ProcKey> {
    jobs.iter().map(|j| j.key).collect()
}

fn drain(q: &mut Queue) -> Vec<Job> {
    std::iter::from_fn(|| q.pop()).collect()
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

// ------------------------------------------------------------------ the queue

#[test]
fn the_queue_serves_visible_rows_first_in_their_own_order() {
    let mut q = Queue::default();
    assert!(q.push(&[read(key(1)), read(key(2)), read(key(3))], false).is_empty());
    assert!(q.push(&[read(key(4)), read(key(5))], true).is_empty());
    assert_eq!(keys_of(&drain(&mut q)), [key(4), key(5), key(1), key(2), key(3)]);
    // A key waiting at the back moves to the front when it becomes visible, and is not queued twice.
    q.push(&[read(key(1)), read(key(2)), read(key(3))], false);
    q.push(&[read(key(3)), read(key(9))], true);
    assert_eq!(q.len(), 4);
    assert_eq!(keys_of(&drain(&mut q)), [key(3), key(9), key(1), key(2)]);
    assert!(q.is_empty());
}

#[test]
fn the_queue_merges_a_read_and_a_refresh_of_one_key_into_a_read() {
    let mut q = Queue::default();
    q.push(&[refresh(key(1))], false);
    q.push(&[read(key(1))], false);
    q.push(&[read(key(2))], false);
    q.push(&[refresh(key(2))], true);
    q.push(&[refresh(key(3)), refresh(key(3))], true);
    assert_eq!(drain(&mut q), [refresh(key(3)), read(key(2)), read(key(1))]);
}

#[test]
fn the_queue_holds_at_most_max_pending_keys() {
    let mut q = Queue::default();
    let many: Vec<Job> = (0..MAX_PENDING as u32 + 10).map(|p| read(key(p))).collect();
    let refused = q.push(&many, false);
    assert_eq!(q.len(), MAX_PENDING);
    assert_eq!(refused, keys_of(&many[MAX_PENDING..]), "past the cap a background key is refused");
    // A visible batch pushes the last background keys out, and says which.
    let visible: Vec<Job> = (1000..1005).map(|p| read(key(p))).collect();
    let out = q.push(&visible, true);
    assert_eq!(q.len(), MAX_PENDING);
    assert_eq!(out, keys_of(&many[MAX_PENDING - 5..MAX_PENDING]).into_iter().rev().collect::<Vec<_>>());
    assert_eq!(keys_of(&drain(&mut q)[..5]), keys_of(&visible));
    // A visible batch longer than the cap keeps its first MAX_PENDING keys.
    let huge: Vec<Job> = (0..MAX_PENDING as u32 + 3).map(|p| read(key(5000 + p))).collect();
    let out = q.push(&huge, true);
    assert_eq!(out, keys_of(&huge[MAX_PENDING..]));
    assert_eq!(keys_of(&drain(&mut q)), keys_of(&huge[..MAX_PENDING]));
}

// ------------------------------------------------------------------ the book

#[test]
fn the_book_sends_each_key_once_until_it_is_answered() {
    let mut b = ProcInfoBook::default();
    let t0 = Instant::now();
    assert_eq!(b.jobs_for(&[key(1), key(2), key(1)], false, t0), [read(key(1)), read(key(2))]);
    assert!(b.jobs_for(&[key(1), key(2)], false, t0 + ms(100)).is_empty(), "waiting: not sent again");
    assert_eq!(b.get(key(1)), Some(&Known::Waiting));
    // Asked again as visible: sent again, so that the reader moves it to the front.
    assert_eq!(b.jobs_for(&[key(2)], true, t0 + ms(200)), [read(key(2))]);
    assert!(b.jobs_for(&[key(2)], true, t0 + ms(300)).is_empty());
    // A key the reader did not keep is sent with the next ask.
    b.not_waiting(&[key(1)]);
    assert_eq!(b.jobs_for(&[key(1), key(2)], true, t0 + ms(400)), [read(key(1))]);
    // An answer that never came is asked for again after REASK_MS.
    assert_eq!(b.jobs_for(&[key(1), key(2)], true, t0 + ms(400 + REASK_MS)), [read(key(1)), read(key(2))]);
}

#[test]
fn the_book_rereads_class_and_efficiency_every_5_s_while_a_row_is_asked() {
    let mut b = ProcInfoBook::default();
    let t0 = Instant::now();
    b.jobs_for(&[key(1)], true, t0);
    assert!(b.apply(vec![Answer::Facts(key(1), facts("someone", "app.exe --a"))], t0));
    assert_eq!(b.user(key(1)), Some("someone"));
    assert!(b.jobs_for(&[key(1)], true, t0 + ms(REFRESH_MS - 1)).is_empty());
    assert_eq!(b.jobs_for(&[key(1)], true, t0 + ms(REFRESH_MS)), [refresh(key(1))]);
    assert!(b.jobs_for(&[key(1)], true, t0 + ms(REFRESH_MS + 10)).is_empty(), "a re-read in flight");
    let on =
        Answer::Tuning { key: key(1), class: Some(Class::Level(PriorityClass::Idle)), throttle: Some(Throttle::On) };
    let t1 = t0 + ms(REFRESH_MS + 20);
    assert!(b.apply(vec![on.clone()], t1));
    assert_eq!(b.class(key(1)), Some(Class::Level(PriorityClass::Idle)));
    assert_eq!(b.efficiency(key(1)), Some(true));
    assert_eq!(b.command_line(key(1)), Some("app.exe --a"), "the user and the command line are kept");
    assert!(!b.apply(vec![on], t1), "the same reading changes nothing");
    assert!(b.jobs_for(&[key(1)], true, t1 + ms(REFRESH_MS - 1)).is_empty());
    assert_eq!(b.jobs_for(&[key(1)], true, t1 + ms(REFRESH_MS)), [refresh(key(1))]);
    // A row nobody asks for is not re-read: the book only answers asks.
    b.jobs_for(&[key(2)], true, t1);
    assert!(b.jobs_for(&[], true, t1 + ms(10 * REFRESH_MS)).is_empty());
}

#[test]
fn a_reused_pid_never_shows_the_old_answer() {
    let mut b = ProcInfoBook::default();
    let t0 = Instant::now();
    let old = ProcKey { pid: 700, created: 1_000 };
    let new = ProcKey { pid: 700, created: 2_000 };
    b.jobs_for(&[old], true, t0);
    b.apply(vec![Answer::Facts(old, facts("old owner", "old.exe"))], t0);
    // The pid now names another process: another key, nothing known yet, a read sent.
    assert_eq!(b.get(new), None);
    assert_eq!(b.user(new), None);
    assert_eq!(b.jobs_for(&[new], true, t0 + ms(10)), [read(new)]);
    // A late answer for the old key does not fill the new one.
    b.apply(vec![Answer::Facts(old, facts("old owner", "old.exe"))], t0 + ms(20));
    assert_eq!(b.get(new), Some(&Known::Waiting));
    // The old process left the snapshot: its entry goes, and its bytes with it.
    let before = b.bytes();
    b.retain_live(|k| k != old);
    assert_eq!(b.get(old), None);
    assert!(b.bytes() < before);
    b.apply(vec![Answer::Facts(new, facts("new owner", "new.exe"))], t0 + ms(30));
    assert_eq!(b.user(new), Some("new owner"));
}

#[test]
fn a_refusal_is_kept_as_not_available_and_never_asked_again() {
    let mut b = ProcInfoBook::default();
    let t0 = Instant::now();
    b.jobs_for(&[key(1), key(2)], true, t0);
    assert!(b.apply(vec![Answer::Denied(key(1)), Answer::Gone(key(2))], t0));
    assert_eq!(b.get(key(1)), Some(&Known::NotAvailable));
    assert_eq!(b.get(key(2)), Some(&Known::NotAvailable), "a pid that names no live process: not asked again");
    assert_eq!(b.user(key(1)), None);
    for s in 1..100 {
        assert!(b.jobs_for(&[key(1), key(2)], true, t0 + Duration::from_secs(s * 7)).is_empty(), "{s}");
    }
    // A re-read refused keeps what was read and stops the re-reads.
    b.jobs_for(&[key(3)], true, t0);
    b.apply(vec![Answer::Facts(key(3), facts("x", "y"))], t0);
    assert_eq!(b.jobs_for(&[key(3)], true, t0 + ms(REFRESH_MS)), [refresh(key(3))]);
    b.apply(vec![Answer::Denied(key(3))], t0 + ms(REFRESH_MS));
    assert_eq!(b.user(key(3)), Some("x"));
    assert!(b.jobs_for(&[key(3)], true, t0 + ms(10 * REFRESH_MS)).is_empty());
    // A first read where Windows gave neither the class nor the throttling: not re-read either.
    let mut blind = facts("x", "y");
    blind.class = None;
    blind.throttle = None;
    b.jobs_for(&[key(4)], true, t0);
    b.apply(vec![Answer::Facts(key(4), blind)], t0);
    assert!(b.jobs_for(&[key(4)], true, t0 + ms(10 * REFRESH_MS)).is_empty());
    // The entries go when their processes leave the snapshot.
    b.retain_live(|k| k == key(3));
    assert_eq!(b.len(), 1);
}

#[test]
fn the_book_holds_at_most_max_entries_least_recently_asked_first() {
    let mut b = ProcInfoBook::default();
    let t0 = Instant::now();
    for p in 0..MAX_ENTRIES as u32 {
        b.jobs_for(&[key(p)], false, t0);
    }
    assert_eq!(b.len(), MAX_ENTRIES);
    b.jobs_for(&[key(0)], false, t0); // asked again: now the most recent
    b.jobs_for(&[key(90_000)], true, t0);
    assert_eq!(b.len(), MAX_ENTRIES);
    assert!(b.get(key(90_000)).is_some());
    assert!(b.get(key(0)).is_some(), "asked recently: kept");
    assert!(b.get(key(1)).is_none(), "the least recently asked went");
    // One ask naming more keys than the book holds keeps the first MAX_ENTRIES and sends only those.
    let mut b = ProcInfoBook::default();
    let all: Vec<ProcKey> = (0..MAX_ENTRIES as u32 + 7).map(key).collect();
    assert_eq!(b.jobs_for(&all, false, t0).len(), MAX_ENTRIES);
    assert_eq!(b.len(), MAX_ENTRIES);
}

#[test]
fn the_book_holds_at_most_max_book_bytes() {
    let mut b = ProcInfoBook::default();
    let t0 = Instant::now();
    let long = "x".repeat(MAX_CMDLINE_UNITS);
    let n = (MAX_BOOK_BYTES / MAX_CMDLINE_UNITS) as u32 + 20;
    for p in 0..n {
        b.jobs_for(&[key(p)], true, t0);
        b.apply(vec![Answer::Facts(key(p), facts("u", &long))], t0);
        assert!(b.bytes() <= MAX_BOOK_BYTES, "{p}: {}", b.bytes());
    }
    assert!(b.len() < n as usize);
    assert_eq!(b.command_line(key(n - 1)), Some(long.as_str()), "the latest answer is kept");
    assert!(b.get(key(0)).is_none(), "the least recently asked went first");
    // Rows of one ask are never pushed out by each other: past the cap the latest keeps its facts, not its text.
    let mut b = ProcInfoBook::default();
    let screen: Vec<ProcKey> = (0..n).map(key).collect();
    b.jobs_for(&screen, true, t0);
    let answers = screen.iter().map(|&k| Answer::Facts(k, facts("u", &long))).collect();
    b.apply(answers, t0);
    assert!(b.bytes() <= MAX_BOOK_BYTES);
    assert_eq!(b.len(), n as usize);
    assert_eq!(b.command_line(key(n - 1)), None);
    assert_eq!(b.user(key(n - 1)), Some("u"));
    assert!(b.jobs_for(&screen, true, t0 + ms(1)).is_empty(), "none of them is read again");
}

#[test]
fn scenes_preset_the_book_without_any_read() {
    let mut b = ProcInfoBook::default();
    b.set(key(1), Some(Known::Facts(facts("SYSTEM", "a.exe"))));
    b.set(key(2), Some(Known::NotAvailable));
    assert_eq!(b.user(key(1)), Some("SYSTEM"));
    assert_eq!(b.facts(key(1)).map(|f| f.command_line_cut), Some(false));
    assert!(b.jobs_for(&[key(1), key(2)], true, Instant::now() + ms(60_000)).is_empty());
    let with = b.bytes();
    b.set(key(1), None);
    assert!(b.bytes() < with);
    assert_eq!(b.len(), 1);
}

#[test]
fn command_lines_are_cut_at_32_kib() {
    assert_eq!(MAX_CMDLINE_UNITS * 2, 32 * 1024);
    assert_eq!(MAX_CMDLINE_UNITS, oled_trust::frame::admin::MAX_TEXT_UNITS, "the admin helper's reply holds as much");
    let fits: Vec<u16> = "a".repeat(MAX_CMDLINE_UNITS).encode_utf16().collect();
    assert_eq!(cut_command_line(&fits), ("a".repeat(MAX_CMDLINE_UNITS), false));
    let over: Vec<u16> = "b".repeat(MAX_CMDLINE_UNITS + 1).encode_utf16().collect();
    assert_eq!(cut_command_line(&over), ("b".repeat(MAX_CMDLINE_UNITS), true));
    // A surrogate pair across the cut is not split.
    let mut pair: Vec<u16> = "c".repeat(MAX_CMDLINE_UNITS - 1).encode_utf16().collect();
    pair.extend("\u{1F600}d".encode_utf16());
    let (text, cut) = cut_command_line(&pair);
    assert!(cut);
    assert_eq!(text, "c".repeat(MAX_CMDLINE_UNITS - 1));
    assert_eq!(cut_command_line(&[]), (String::new(), false));
}

/// The load of 300 rows asked at the 1 s cadence for a minute: each read once, then one re-read per row every 5 s.
#[test]
fn three_hundred_rows_at_1_s_cost_one_read_each_and_a_re_read_every_5_s() {
    let mut b = ProcInfoBook::default();
    let rows: Vec<ProcKey> = (0..300).map(key).collect();
    let t0 = Instant::now();
    let (mut reads, mut rereads) = (0u32, 0u32);
    for s in 0..60 {
        let now = t0 + Duration::from_secs(s);
        let jobs = b.jobs_for(&rows, true, now);
        let answers = jobs
            .iter()
            .map(|j| match j.kind {
                Kind::Read => {
                    reads += 1;
                    Answer::Facts(j.key, facts("u", "a.exe"))
                }
                Kind::Refresh => {
                    rereads += 1;
                    Answer::Tuning { key: j.key, class: Some(Class::Level(PriorityClass::Normal)), throttle: None }
                }
            })
            .collect();
        b.apply(answers, now);
    }
    assert_eq!(reads, 300);
    assert_eq!(rereads, 300 * 11, "at 5, 10 ... 55 s");
}

/// What the screen pays per ask, at 300 known processes and 60 rows on screen (reported, loosely bounded).
#[test]
fn an_ask_costs_little_on_the_ui_thread() {
    let r = spawn_with(Fake::default, || {}).expect("the thread starts");
    let mut b = ProcInfoBook::default();
    let all: Vec<ProcKey> = (0..300).map(key).collect();
    let t0 = Instant::now();
    b.jobs_for(&all, false, t0);
    b.apply(all.iter().map(|&k| Answer::Facts(k, facts("u", "a.exe --flag"))).collect(), t0);
    let mut us = Vec::new();
    for i in 0..1000u64 {
        let rows = &all[(i as usize % 240)..(i as usize % 240) + 60];
        let now = t0 + ms(i * 16);
        let s = Instant::now();
        b.request(&r, rows, true, now);
        b.take_from(&r, now);
        us.push(s.elapsed().as_micros() as u64);
    }
    us.sort_unstable();
    let p95 = us[us.len() * 95 / 100];
    println!("ask of 60 rows: p50 {} us, p95 {p95} us", us[us.len() / 2]);
    assert!(p95 < 2_000, "p95 {p95} us");
}

// ------------------------------------------------------------------ the thread

/// A backend that answers from its own rules and counts what it was asked.
#[derive(Default)]
struct Fake {
    calls: Arc<Mutex<Vec<Job>>>,
    /// Held while the test keeps the backend inside a read.
    gate: Option<Arc<Mutex<()>>>,
    inside: Arc<AtomicUsize>,
}

impl Backend for Fake {
    fn read(&mut self, job: Job) -> Answer {
        self.inside.fetch_add(1, Ordering::SeqCst);
        if let Some(g) = &self.gate {
            drop(g.lock());
        }
        self.calls.lock().unwrap().push(job);
        match job.kind {
            Kind::Read => Answer::Facts(job.key, facts("u", "a.exe")),
            Kind::Refresh => Answer::Tuning { key: job.key, class: None, throttle: None },
        }
    }
}

fn wait_until(what: &str, limit: Duration, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + limit;
    while !f() {
        assert!(Instant::now() < end, "{what}: not within {limit:?}");
        std::thread::sleep(ms(5));
    }
}

#[test]
fn the_thread_reads_only_while_a_consumer_asks() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let fake = Fake { calls: Arc::clone(&calls), ..Fake::default() };
    let notes = Arc::new(AtomicUsize::new(0));
    let n = Arc::clone(&notes);
    let r = spawn_with(
        move || fake,
        move || {
            n.fetch_add(1, Ordering::SeqCst);
        },
    )
    .expect("the thread starts");
    std::thread::sleep(ms(150));
    assert_eq!(r.stats().wakes, 0, "no ask, no wake");
    assert!(calls.lock().unwrap().is_empty());
    let mut b = ProcInfoBook::default();
    let t0 = Instant::now();
    b.request(&r, &[key(1), key(2)], true, t0);
    wait_until("the notification", Duration::from_secs(5), || notes.load(Ordering::SeqCst) == 1);
    assert!(b.take_from(&r, t0));
    assert_eq!(b.user(key(1)), Some("u"));
    assert_eq!(b.user(key(2)), Some("u"));
    // Asked again before the re-read is due: nothing is read.
    for i in 0..20 {
        b.request(&r, &[key(1), key(2)], true, t0 + ms(i * 50));
    }
    std::thread::sleep(ms(150));
    assert_eq!(calls.lock().unwrap().len(), 2);
    let s = r.stats();
    assert_eq!((s.reads, s.refreshes, s.not_available), (2, 0, 0));
    r.stop();
}

#[test]
fn one_notification_waits_until_the_answers_are_taken() {
    let gate = Arc::new(Mutex::new(()));
    let held = gate.lock().unwrap();
    let inside = Arc::new(AtomicUsize::new(0));
    let fake = Fake { gate: Some(Arc::clone(&gate)), inside: Arc::clone(&inside), ..Fake::default() };
    let notes = Arc::new(AtomicUsize::new(0));
    let n = Arc::clone(&notes);
    let r = spawn_with(
        move || fake,
        move || {
            n.fetch_add(1, Ordering::SeqCst);
        },
    )
    .expect("the thread starts");
    let jobs: Vec<Job> = (0..BATCH as u32 + 8).map(|p| read(key(p))).collect();
    assert!(r.request(&jobs, false).is_empty());
    wait_until("the first read", Duration::from_secs(5), || inside.load(Ordering::SeqCst) == 1);
    drop(held);
    wait_until("both batches", Duration::from_secs(5), || r.pending() == 0 && r.stats().batches == 2);
    assert_eq!(notes.load(Ordering::SeqCst), 1, "one notification for two batches not taken yet");
    assert_eq!(r.take().len(), jobs.len());
    assert!(r.take().is_empty());
    r.request(&[read(key(500))], true);
    wait_until("the next notification", Duration::from_secs(5), || notes.load(Ordering::SeqCst) == 2);
    assert_eq!(r.take(), [Answer::Facts(key(500), facts("u", "a.exe"))]);
    // A notification left unhandled: the next ask through the book takes its answers, and the one after notifies again.
    let mut b = ProcInfoBook::default();
    let t0 = Instant::now();
    assert!(!b.request(&r, &[key(600)], true, t0));
    wait_until("the third notification", Duration::from_secs(5), || notes.load(Ordering::SeqCst) == 3);
    assert!(b.request(&r, &[key(601)], true, t0), "the waiting answer is taken with the ask");
    assert_eq!(b.user(key(600)), Some("u"));
    wait_until("the fourth notification", Duration::from_secs(5), || notes.load(Ordering::SeqCst) == 4);
}

#[test]
fn stop_returns_within_a_second_even_inside_a_read() {
    // Idle.
    let r = spawn_with(Fake::default, || {}).expect("the thread starts");
    let s = Instant::now();
    r.stop();
    assert!(s.elapsed() < ms(STOP_WAIT_MS), "idle stop took {:?}", s.elapsed());
    // Inside a read that does not return.
    let gate = Arc::new(Mutex::new(()));
    let held = gate.lock().unwrap();
    let inside = Arc::new(AtomicUsize::new(0));
    let fake = Fake { gate: Some(Arc::clone(&gate)), inside: Arc::clone(&inside), ..Fake::default() };
    let r = spawn_with(move || fake, || {}).expect("the thread starts");
    r.request(&[read(key(1)), read(key(2))], true);
    wait_until("the read", Duration::from_secs(5), || inside.load(Ordering::SeqCst) == 1);
    let s = Instant::now();
    drop(r);
    let took = s.elapsed();
    assert!(took >= ms(STOP_WAIT_MS / 2) && took < ms(STOP_WAIT_MS + 500), "stop took {took:?}");
    // Let the detached read end: the thread sees the exit flag and reads nothing more.
    drop(held);
    std::thread::sleep(ms(100));
    assert_eq!(inside.load(Ordering::SeqCst), 1);
}

// ------------------------------------------------------------------ the sources

/// The code of procinfo.rs before its test module, without its comment lines.
fn source() -> String {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/app/procinfo.rs");
    let text = std::fs::read_to_string(&p).expect("procinfo.rs");
    let cut = text.find("#[cfg(test)]").unwrap_or(text.len());
    text[..cut].lines().filter(|l| !l.trim_start().starts_with("//")).collect::<Vec<_>>().join("\n")
}

#[test]
fn the_reader_opens_processes_for_limited_queries_only() {
    let src = source();
    for banned in [
        "PROCESS_VM_READ",
        "ReadProcessMemory",
        "PROCESS_QUERY_INFORMATION",
        "PROCESS_ALL_ACCESS",
        "PROCESS_SET",
        "PROCESS_TERMINATE",
        "PROCESS_DUP_HANDLE",
        "TOKEN_DUPLICATE",
        "TOKEN_ALL_ACCESS",
        "TOKEN_ADJUST",
    ] {
        assert!(!src.contains(banned), "{banned}");
    }
    let opens: Vec<&str> = src.lines().filter(|l| l.contains("OpenProcess(")).collect();
    assert_eq!(opens.len(), 1, "{opens:?}");
    assert!(opens.iter().all(|l| l.contains("PROCESS_QUERY_LIMITED_INFORMATION, false")), "{opens:?}");
    let tokens: Vec<&str> = src.lines().filter(|l| l.contains("OpenProcessToken(")).collect();
    assert!(tokens.len() == 1 && tokens.iter().all(|l| l.contains("TOKEN_QUERY,")), "{tokens:?}");
}

#[test]
fn nothing_logs_a_command_line_or_a_user_name() {
    let src = source();
    let mut logs = 0;
    for (i, _) in src.match_indices("log!(") {
        logs += 1;
        let call: String = src[i..].chars().take_while(|&c| c != ';').collect();
        for word in ["user", "command", "cmd", "name", "facts", "line", "text", "sid", "answer"] {
            let args = call.split_once("\",").map_or("", |(_, a)| a);
            assert!(!args.contains(word), "a log names {word}: {call}");
            assert!(!call.contains(&format!("{{{word}")), "a log captures {word}: {call}");
        }
    }
    assert!(logs >= 1, "the start is logged");
}

// ------------------------------------------------------------------ the system, on testee children (CI only)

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

/// A windowless testee child that ends by itself; killed by the caller.
fn testee(secs: &str) -> Child {
    Command::new(example("testee"))
        .args(["--idle", "--secs", secs])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()
        .expect("the testee starts")
}

fn key_of(child: &Child) -> ProcKey {
    let mut t = ProcTable::new();
    SnapshotReader::new().read(&mut t).expect("a snapshot");
    t.find_pid(child.id()).map(|r| r.key).expect("the testee in a snapshot")
}

fn handle_of(child: &Child) -> HANDLE {
    HANDLE(child.as_raw_handle())
}

fn set_class(child: &Child, class: PROCESS_CREATION_FLAGS) {
    // SAFETY: the child's own handle (all access), open while child lives.
    unsafe { SetPriorityClass(handle_of(child), class) }.expect("the test sets its child's class");
}

fn set_efficiency(child: &Child, on: bool) {
    let bit = PROCESS_POWER_THROTTLING_EXECUTION_SPEED;
    let st = PROCESS_POWER_THROTTLING_STATE {
        Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
        ControlMask: bit,
        StateMask: if on { bit } else { 0 },
    };
    let size = std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32;
    // SAFETY: st is a local of the size passed; the child's own handle.
    unsafe {
        SetProcessInformation(
            handle_of(child),
            ProcessPowerThrottling,
            (&st as *const PROCESS_POWER_THROTTLING_STATE).cast(),
            size,
        )
    }
    .expect("the test sets its child's throttling");
}

/// The shape of an answer, for failure messages that never show a fact.
fn shape(a: &Answer) -> &'static str {
    match a {
        Answer::Facts(..) => "facts",
        Answer::Tuning { .. } => "tuning",
        Answer::Denied(_) => "denied",
        Answer::Gone(_) => "gone",
    }
}

fn facts_of(a: Answer) -> Facts {
    match a {
        Answer::Facts(_, f) => f,
        other => panic!("{}", shape(&other)),
    }
}

/// Microseconds per call of f, over n calls.
fn per_call_us(n: u32, mut f: impl FnMut()) -> f64 {
    let s = Instant::now();
    for _ in 0..n {
        f();
    }
    s.elapsed().as_secs_f64() * 1e6 / f64::from(n)
}

#[test]
fn a_testee_child_is_read_for_real() {
    if !ci() {
        return;
    }
    let mut child = testee("57");
    set_class(&child, BELOW_NORMAL_PRIORITY_CLASS);
    set_efficiency(&child, true);
    let k = key_of(&child);
    let mut w = Win32Facts::new();
    let f = facts_of(w.read(read(k)));
    let me = std::env::var("USERNAME").expect("USERNAME");
    assert!(f.user.as_deref().is_some_and(|u| u.eq_ignore_ascii_case(&me)), "the user is the current user");
    assert!(f.command_line.as_deref().is_some_and(|c| c.contains("--idle --secs 57")), "the arguments are read");
    assert!(!f.command_line_cut);
    assert_eq!(f.class, Some(Class::Level(PriorityClass::BelowNormal)));
    assert!(f.efficiency() != Some(false), "efficiency mode on, where Windows says");
    // The test changes both; a re-read sees it.
    set_class(&child, ABOVE_NORMAL_PRIORITY_CLASS);
    set_efficiency(&child, false);
    match w.read(refresh(k)) {
        Answer::Tuning { key: got, class, throttle } => {
            assert_eq!(got, k);
            assert_eq!(class, Some(Class::Level(PriorityClass::AboveNormal)));
            assert!(throttle.is_none_or(|t| t == Throttle::Off));
        }
        other => panic!("{}", shape(&other)),
    }
    // The same pid under another create time is another process: gone, nothing read.
    let other = ProcKey { pid: k.pid, created: k.created + 1 };
    assert_eq!(w.read(read(other)), Answer::Gone(other));
    assert_eq!(w.read(refresh(other)), Answer::Gone(other));
    // What one read and one re-read cost (the budget: 300 rows re-read every 5 s at most, 60 a second).
    let read_us = per_call_us(200, || drop(w.read(read(k))));
    let reread_us = per_call_us(200, || drop(w.read(refresh(k))));
    let pct = 60.0 * reread_us / 1e4;
    println!("read {read_us:.1} us, re-read {reread_us:.1} us: 300 rows at 1 s = {pct:.3} % of a core");
    assert!(pct < 0.5, "{pct:.3} % of a core");
    // Through the thread and the book.
    let notes = Arc::new(AtomicUsize::new(0));
    let n = Arc::clone(&notes);
    let r: ProcInfo = spawn_with(Win32Facts::new, move || {
        n.fetch_add(1, Ordering::SeqCst);
    })
    .expect("the thread");
    let mut b = ProcInfoBook::default();
    let now = Instant::now();
    b.request(&r, &[k], true, now);
    wait_until("the answer", Duration::from_secs(5), || notes.load(Ordering::SeqCst) > 0);
    b.take_from(&r, now);
    assert!(b.user(k).is_some_and(|u| u.eq_ignore_ascii_case(&me)));
    assert_eq!(b.class(k), Some(Class::Level(PriorityClass::AboveNormal)));
    let s = r.stats();
    println!("the thread: {} read, {} us busy, {:.3} ms of CPU", s.reads, s.busy_us, s.cpu_100ns as f64 / 1e4);
    r.stop();
    let _ = child.kill();
    let _ = child.wait();
}

#[test]
fn a_long_command_line_is_cut_for_real() {
    if !ci() {
        return;
    }
    // u64 parsing takes leading zeros: the child runs as with --secs 57 and its command line is about 20,000 units.
    let secs = format!("{}57", "0".repeat(20_000));
    let mut child = testee(&secs);
    let k = key_of(&child);
    let f = facts_of(Win32Facts::new().read(read(k)));
    assert!(f.command_line_cut);
    let line = f.command_line.expect("a command line");
    assert_eq!(line.encode_utf16().count(), MAX_CMDLINE_UNITS);
    assert!(line.contains("--idle --secs 000"));
    let _ = child.kill();
    let _ = child.wait();
}

/// A testee whose process object grants nobody any right (an empty DACL): only this test's own handle reaches it.
struct Locked(PROCESS_INFORMATION);

impl Locked {
    fn start() -> Locked {
        let mut acl = [0u64; 2];
        let acl_p = acl.as_mut_ptr().cast::<ACL>();
        let mut sd = [0u64; 8];
        let sd_p = PSECURITY_DESCRIPTOR(sd.as_mut_ptr().cast());
        // SAFETY: both buffers are 8-aligned locals larger than an ACL header and a SECURITY_DESCRIPTOR; they outlive
        // CreateProcessW, which copies the descriptor.
        unsafe {
            InitializeAcl(acl_p, std::mem::size_of::<ACL>() as u32, ACL_REVISION).expect("an empty ACL");
            InitializeSecurityDescriptor(sd_p, 1).expect("a security descriptor");
            SetSecurityDescriptorDacl(sd_p, true, Some(acl_p.cast_const()), false).expect("the empty DACL");
        }
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: sd_p.0,
            bInheritHandle: false.into(),
        };
        let line = format!("\"{}\" --idle --secs 30", example("testee").display());
        let mut line: Vec<u16> = line.encode_utf16().chain(Some(0)).collect();
        let si = STARTUPINFOW { cb: std::mem::size_of::<STARTUPINFOW>() as u32, ..Default::default() };
        let mut pi = PROCESS_INFORMATION::default();
        // SAFETY: line is a writable NUL-terminated buffer; sa, si and pi are locals that live for the call.
        unsafe {
            CreateProcessW(
                windows::core::PCWSTR::null(),
                Some(windows::core::PWSTR(line.as_mut_ptr())),
                Some(std::ptr::from_ref(&sa)),
                None,
                false,
                CREATE_NO_WINDOW,
                None,
                windows::core::PCWSTR::null(),
                &si,
                &mut pi,
            )
        }
        .expect("the locked testee starts");
        Locked(pi)
    }

    fn key(&self) -> ProcKey {
        let (mut c, mut e, mut k, mut u) =
            (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
        // SAFETY: the creator's handle (all access); four local out-parameters.
        unsafe { GetProcessTimes(self.0.hProcess, &mut c, &mut e, &mut k, &mut u) }.expect("its create time");
        ProcKey { pid: self.0.dwProcessId, created: (u64::from(c.dwHighDateTime) << 32) | u64::from(c.dwLowDateTime) }
    }
}

impl Drop for Locked {
    fn drop(&mut self) {
        // SAFETY: the handles CreateProcessW gave this test, each closed once.
        unsafe {
            let _ = TerminateProcess(self.0.hProcess, 0);
            let _ = CloseHandle(self.0.hThread);
            let _ = CloseHandle(self.0.hProcess);
        }
    }
}

/// True when this account can open the locked child for the reader's limited query right despite its empty DACL.
fn dacl_is_bypassed(pid: u32) -> bool {
    // SAFETY: a plain OpenProcess; a handle it returns is closed at once.
    match unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) } {
        Ok(h) => {
            // SAFETY: the handle was just opened here and is closed once.
            unsafe {
                let _ = CloseHandle(h);
            }
            true
        }
        Err(_) => false,
    }
}

#[test]
fn a_child_that_refuses_queries_is_not_available() {
    if !ci() {
        return;
    }
    let child = Locked::start();
    let k = child.key();
    if dacl_is_bypassed(k.pid) {
        // An account holding an enabled SeDebugPrivilege (the hosted runner's administrator) opens any process whatever
        // its DACL says, so no child can refuse this reader there; the refusal path is checked wherever the DACL binds.
        eprintln!("skipped: this account bypasses a process DACL (debug privilege), the child cannot refuse a query");
        return;
    }
    let mut w = Win32Facts::new();
    assert_eq!(w.read(read(k)), Answer::Denied(k));
    assert_eq!(w.read(refresh(k)), Answer::Denied(k));
    let mut b = ProcInfoBook::default();
    let now = Instant::now();
    b.jobs_for(&[k], true, now);
    b.apply(vec![w.read(read(k))], now);
    assert_eq!(b.get(k), Some(&Known::NotAvailable));
    assert!(b.jobs_for(&[k], true, now + Duration::from_secs(60)).is_empty());
}

#[test]
fn the_module_names_its_thread() {
    assert_eq!(procinfo::THREAD_NAME, "tasks-procinfo");
}
