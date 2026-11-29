//! What the Performance page says: the resource list's items and the page of the chosen resource, as plain texts and
//! samples built from the histories, the memory reading and the processor facts. No drawing here: the page's other files
//! lay these out and paint them, and the same texts feed the data copy.

use oled_sys::i18n::subst;
use oled_sysmon::cpuinfo::{CpuArch, CpuFacts, CpuReading};
use oled_sysmon::disk::{Disk, DiskKind, DiskReport};
use oled_sysmon::fmt::{self, NumFmt};
use oled_sysmon::mem::MemSample;
use oled_sysmon::net::{Adapter, AdapterAddresses, AdapterKind, NetReport};
use oled_sysmon::ring::Ring;
use oled_ui::tokens::{RES_CPU, RES_DISK, RES_MEM, RES_NET};
use oled_ui::{Glyph, UiLang};

use super::super::strip::{bits_text, ghz_text, memory_text, pct_text, rate_text, values_of};
use crate::model::group::IdentityId;
use crate::model::history::SysHistory;
use crate::strings::{k, t};

/// The stand-in for a figure that is not known yet.
pub const DASH: &str = "\u{2014}";
/// The most processors the grid draws; the rest are counted.
pub const MAX_CORES: usize = 64;
/// The rows of the "who uses" list.
pub const WHO_ROWS: usize = 4;
/// The share of memory in use (percent) from which its stretch of the chart is drawn in attention.
pub const MEMORY_THRESHOLD: f32 = 90.0;
/// The share of one processor (percent) from which its stretch of its cell is drawn in attention.
pub const CORE_THRESHOLD: f32 = 90.0;

/// A resource of the list: the two every machine has, then each physical disk (by its number) and each adapter (by its
/// interface id), appended when the system thread first reports them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Res {
    Cpu,
    Memory,
    Disk(u32),
    Net(u64),
}

impl Res {
    /// The resources every machine has, in the order of the list.
    pub const FIXED: [Res; 2] = [Res::Cpu, Res::Memory];

    pub fn hue(self) -> (u32, u32, u32) {
        match self {
            Res::Cpu => RES_CPU,
            Res::Memory => RES_MEM,
            Res::Disk(_) => RES_DISK,
            Res::Net(_) => RES_NET,
        }
    }

    /// The glyph of the resource; an adapter's own depends on its kind (see `ListItem::glyph`).
    pub fn glyph(self) -> Glyph {
        match self {
            Res::Cpu => Glyph::ResCpu,
            Res::Memory => Glyph::ResMemory,
            Res::Disk(_) => Glyph::ResDisk,
            Res::Net(_) => Glyph::ResEthernet,
        }
    }

    /// The fixed resource a strip cell opens: 0 CPU, 1 Memory; the disk and network cells open the busiest disk and
    /// adapter (see `PerfState::open_cell`), and this page falls back to the first resource when there is none.
    pub fn of_cell(i: usize) -> Res {
        if i == 1 {
            Res::Memory
        } else {
            Res::Cpu
        }
    }

    /// The name of a fixed resource, and "Disk N" for a disk (its volumes come with the report).
    pub fn name(self, lang: UiLang) -> String {
        match self {
            Res::Cpu => t(lang, k::TASKS_STRIP_CPU).into_owned(),
            Res::Memory => t(lang, k::TASKS_STRIP_MEMORY).into_owned(),
            Res::Disk(n) => subst(&t(lang, k::TASKS_PERF_DISK_BARE), &[("n", &n.to_string())]),
            Res::Net(_) => t(lang, k::TASKS_STRIP_NETWORK).into_owned(),
        }
    }
}

/// What the page needs besides the histories.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Counts {
    pub processes: usize,
    pub threads: u64,
    pub handles: u64,
}

pub struct Inputs<'a> {
    pub lang: UiLang,
    pub nf: NumFmt,
    pub hist: &'a SysHistory,
    pub mem: Option<MemSample>,
    pub reading: Option<CpuReading>,
    pub facts: Option<CpuFacts>,
    pub counts: Counts,
    /// The ranking for the resource of the page (see `rank`).
    pub who: &'a [Who],
    /// The system thread's newest disks and adapters (None until it first reports them).
    pub disks: Option<&'a DiskReport>,
    pub nics: Option<&'a NetReport>,
    /// The addresses of the adapter whose page is open; read when the page opens and shown only on it.
    pub addrs: Option<&'a AdapterAddresses>,
}

/// One app (or process) with what it uses: percent of the machine's CPU, or bytes of private working set.
#[derive(Clone, Debug, PartialEq)]
pub struct Who {
    pub pid: u32,
    pub identity: Option<IdentityId>,
    pub name: String,
    pub value: f64,
}

/// The first `n` by value, highest first; equal values by name, then pid, so the order never flickers.
pub fn rank(mut all: Vec<Who>, n: usize) -> Vec<Who> {
    all.sort_by(|a, b| b.value.total_cmp(&a.value).then_with(|| a.name.cmp(&b.name)).then_with(|| a.pid.cmp(&b.pid)));
    all.truncate(n);
    all
}

/// One item of the resource list.
#[derive(Clone, Debug, PartialEq)]
pub struct ListItem {
    pub res: Res,
    pub glyph: Glyph,
    pub name: String,
    pub line: String,
    pub values: Vec<f32>,
    /// A rate (Mbit/s, scaled to its own peak) rather than a percentage.
    pub rate: bool,
    /// An adapter without a link: its line is dimmed and its small chart is a baseline.
    pub idle: bool,
}

pub struct Stat {
    pub label: String,
    pub value: String,
}

pub struct CoreCell {
    pub label: String,
    pub value: String,
    pub values: Vec<f32>,
    pub name: String,
}

pub struct Cores {
    pub title: String,
    pub busiest: String,
    pub cells: Vec<CoreCell>,
    pub more: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct WhoRow {
    pub pid: u32,
    pub identity: Option<IdentityId>,
    pub name: String,
    pub text: String,
    /// The bar's fill, 0.0 to 1.0: the row's value against the highest one.
    pub frac: f32,
}

/// The page of one resource.
pub struct Page {
    pub res: Res,
    pub glyph: Glyph,
    pub title: String,
    pub spec: String,
    /// The figure ("34") and what follows it ("% utilization"); the figure is the dash before the first sample.
    pub hero: String,
    pub hero_label: String,
    pub stats: Vec<Stat>,
    pub chart_title: String,
    pub chart: Vec<f32>,
    /// The second series of a network chart (sent, dashed), in Mbit/s like `chart` (received).
    pub chart2: Option<Vec<f32>>,
    pub chart_name: String,
    pub chart_value: String,
    pub threshold: Option<f32>,
    pub cores: Option<Cores>,
    /// Empty on a page without a "who uses" list (an adapter).
    pub who_title: String,
    /// What stands at the right of the list's title instead of the usual hint.
    pub who_note: Option<String>,
    pub who: Vec<WhoRow>,
    pub facts_title: String,
    pub facts: Vec<Stat>,
}

fn stat(label: String, value: String) -> Stat {
    Stat { label, value }
}

/// "34 %".
pub fn percent_label(lang: UiLang, v: f32) -> String {
    subst(&t(lang, k::TASKS_PERF_PCT), &[("n", &pct_text(v))])
}

/// "18,6 GB": three significant digits, binary units.
pub fn bytes_text(nf: NumFmt, v: u64) -> String {
    let mut c = fmt::Cell::EMPTY;
    fmt::bytes(v, nf, &mut c);
    if c.is_empty() {
        return format!("0 {}", fmt::Unit::B.as_str());
    }
    format!("{} {}", c.text(), c.unit().as_str())
}

fn count_text(nf: NumFmt, n: u64) -> String {
    let mut c = fmt::Cell::EMPTY;
    fmt::count(n, nf, &mut c);
    if c.is_empty() {
        "0".to_string()
    } else {
        c.text().to_string()
    }
}

/// "3 d 04:12:55", or "04:12:55" under a day.
pub fn uptime_text(lang: UiLang, ms: u64) -> String {
    let s = ms / 1000;
    let hms = format!("{:02}:{:02}:{:02}", s / 3600 % 24, s / 60 % 60, s % 60);
    match s / 86_400 {
        0 => hms,
        d => subst(&t(lang, k::TASKS_PERF_UPTIME_DAYS), &[("d", &d.to_string()), ("hms", &hms)]),
    }
}

/// "0,6 · 10 · 24 MB": the three cache levels in megabytes, the decimal only below 10.
pub fn cache_text(nf: NumFmt, l1: u64, l2: u64, l3: u64) -> String {
    let one = |b: u64| {
        let mb = b as f64 / 1_048_576.0;
        let s = if mb >= 10.0 { format!("{mb:.0}") } else { format!("{mb:.1}") };
        let s = s.strip_suffix(".0").map_or(s.clone(), str::to_string);
        if nf.decimal == b'.' {
            s
        } else {
            s.replace('.', &char::from(nf.decimal).to_string())
        }
    };
    format!("{} \u{b7} {} \u{b7} {} MB", one(l1), one(l2), one(l3))
}

fn arch_text(a: CpuArch) -> Option<&'static str> {
    match a {
        CpuArch::X64 => Some("x86-64"),
        CpuArch::Arm64 => Some("ARM64"),
        CpuArch::X86 => Some("x86"),
        CpuArch::Other(_) => None,
    }
}

/// "Processor x86-64 · 8 cores, 16 logical processors".
fn cpu_spec(lang: UiLang, facts: Option<&CpuFacts>, logical_seen: usize) -> String {
    let mut head = t(lang, k::TASKS_PERF_PROC_WORD).into_owned();
    if let Some(a) = facts.and_then(|f| arch_text(f.arch)) {
        head.push(' ');
        head.push_str(a);
    }
    let logical = facts.map_or(logical_seen as u32, |f| f.logical.max(1)).to_string();
    let rest = match facts.and_then(|f| f.topology) {
        Some(tp) => {
            subst(&t(lang, k::TASKS_PERF_SPEC_CORES), &[("cores", &tp.cores.to_string()), ("logical", &logical)])
        }
        None if logical != "0" => subst(&t(lang, k::TASKS_PERF_SPEC_LOGICAL), &[("logical", &logical)]),
        None => return head,
    };
    format!("{head} \u{b7} {rest}")
}

fn newest(r: &Ring) -> Option<f32> {
    r.get(0)
}

fn peak(values: &[f32]) -> f32 {
    values.iter().copied().filter(|v| !v.is_nan()).fold(0.0, f32::max)
}

/// The disk's kind as a word: "SSD", "HDD"; none when the disk does not say.
fn kind_word(lang: UiLang, kind: DiskKind) -> Option<String> {
    match kind {
        DiskKind::Ssd => Some(t(lang, k::TASKS_PERF_KIND_SSD).into_owned()),
        DiskKind::Hdd => Some(t(lang, k::TASKS_PERF_KIND_HDD).into_owned()),
        DiskKind::Unknown => None,
    }
}

/// "Disk 0 (C:)", "Disk 1 (D:, E:)", or "Disk 2" for a disk without a volume.
pub fn disk_title(lang: UiLang, n: u32, d: Option<&Disk>) -> String {
    let vols: Vec<String> = d.map_or_else(Vec::new, |d| d.volumes.iter().map(|c| format!("{c}:")).collect());
    if vols.is_empty() {
        subst(&t(lang, k::TASKS_PERF_DISK_BARE), &[("n", &n.to_string())])
    } else {
        subst(&t(lang, k::TASKS_PERF_DISK_NAME), &[("n", &n.to_string()), ("volumes", &vols.join(", "))])
    }
}

fn adapter_kind_text(lang: UiLang, kind: AdapterKind) -> String {
    t(
        lang,
        match kind {
            AdapterKind::Ethernet => k::TASKS_PERF_NET_ETHERNET,
            AdapterKind::WiFi => k::TASKS_PERF_NET_WIFI,
            AdapterKind::Mobile => k::TASKS_PERF_NET_MOBILE,
            AdapterKind::Bluetooth => k::TASKS_PERF_NET_BLUETOOTH,
            AdapterKind::Other => k::TASKS_PERF_NET_OTHER,
        },
    )
    .into_owned()
}

fn adapter_glyph(kind: AdapterKind) -> Glyph {
    match kind {
        AdapterKind::WiFi => Glyph::ResWifi,
        _ => Glyph::ResEthernet,
    }
}

/// Bytes per second as the megabits per second a network chart is drawn in.
pub fn mbit(bytes_per_s: f32) -> f32 {
    bytes_per_s * 8.0 / 1_000_000.0
}

/// A ring of bytes per second as the samples of a network chart, oldest first.
fn mbit_values(r: &Ring) -> Vec<f32> {
    values_of(r).into_iter().map(mbit).collect()
}

/// The top of a network chart's scale as text: "20 Mbit/s", "1 Gbit/s".
pub fn rate_label(max: f32) -> String {
    if max >= 1000.0 {
        format!("{:.0} Gbit/s", max / 1000.0)
    } else {
        format!("{max:.0} Mbit/s")
    }
}

/// The least top of a network chart's scale, in Mbit/s.
pub const RATE_FLOOR: f32 = 1.0;

/// The read-out of a network chart: "\u{2193} 12,4 Mbit/s  \u{2191} 1,1 Mbit/s" (the sent part when there is a sample).
pub fn net_readout(nf: NumFmt, received: f32, sent: Option<f32>) -> String {
    let mut s = format!("\u{2193} {}", mbit_text(nf, received));
    if let Some(v) = sent {
        s.push_str(&format!("  \u{2191} {}", mbit_text(nf, v)));
    }
    s
}

/// What stands at the right of the "who uses" title: the page's note, else the click hint.
pub fn who_hint(p: &Page, lang: UiLang) -> String {
    p.who_note.clone().unwrap_or_else(|| t(lang, k::TASKS_PERF_WHO_HINT).into_owned())
}

/// "12,4 Mbit/s" for a rate given in Mbit/s (the chart's unit).
pub fn mbit_text(nf: NumFmt, v: f32) -> String {
    let (n, u) = bits_text(f64::from(v) * 1_000_000.0 / 8.0, nf);
    format!("{n} {u}")
}

fn rate_in(bytes_per_s: f64, nf: NumFmt) -> String {
    let (n, u) = bits_text(bytes_per_s, nf);
    format!("{n} {u}")
}

/// The network series of an adapter in the history: (received, sent) in Mbit/s, oldest first.
fn net_series(i: &Inputs, id: u64) -> (Vec<f32>, Vec<f32>) {
    i.hist.nic(id).map_or((Vec::new(), Vec::new()), |s| (mbit_values(&s.received), mbit_values(&s.sent)))
}

/// The items of the resource list: CPU, Memory, the disks in disk order, then the adapters (connected first, as the
/// report gives them).
pub fn list_items(i: &Inputs) -> Vec<ListItem> {
    let (lang, nf) = (i.lang, i.nf);
    let mut items: Vec<ListItem> = Res::FIXED
        .iter()
        .map(|&res| {
            let (ring, line) = match res {
                Res::Cpu => {
                    let speed = i.hist.speed().get(0).map(|m| ghz_text(m, nf));
                    let line = match (newest(i.hist.cpu()), speed) {
                        (Some(p), Some(s)) => {
                            subst(&t(lang, k::TASKS_PERF_LINE_CPU), &[("pct", &pct_text(p)), ("speed", &s)])
                        }
                        (Some(p), None) => percent_label(lang, p),
                        _ => DASH.to_string(),
                    };
                    (i.hist.cpu(), line)
                }
                _ => {
                    let line = match (newest(i.hist.mem()), i.mem) {
                        (Some(p), Some(m)) if m.total_phys > 0 => subst(
                            &t(lang, k::TASKS_PERF_LINE_MEMORY),
                            &[
                                ("pct", &pct_text(p)),
                                ("used", &bytes_text(nf, m.total_phys.saturating_sub(m.avail_phys))),
                            ],
                        ),
                        (Some(p), _) => percent_label(lang, p),
                        _ => DASH.to_string(),
                    };
                    (i.hist.mem(), line)
                }
            };
            ListItem {
                res,
                glyph: res.glyph(),
                name: res.name(lang),
                line,
                values: values_of(ring),
                rate: false,
                idle: false,
            }
        })
        .collect();
    for d in i.disks.map_or(&[][..], |r| r.disks.as_slice()) {
        let series = i.hist.disk(d.number);
        let now = series.and_then(|s| newest(&s.active));
        let line = match (kind_word(lang, d.kind), now) {
            (Some(kind), Some(p)) => {
                subst(&t(lang, k::TASKS_PERF_LINE_DISK), &[("kind", &kind), ("pct", &pct_text(p))])
            }
            (None, Some(p)) => percent_label(lang, p),
            (Some(kind), None) => subst(&t(lang, k::TASKS_PERF_LINE_DISK), &[("kind", &kind), ("pct", DASH)]),
            (None, None) => DASH.to_string(),
        };
        items.push(ListItem {
            res: Res::Disk(d.number),
            glyph: Glyph::ResDisk,
            name: disk_title(lang, d.number, Some(d)),
            line,
            values: series.map_or_else(Vec::new, |s| values_of(&s.active)),
            rate: false,
            idle: false,
        });
    }
    for a in i.nics.map_or(&[][..], |r| r.adapters.as_slice()) {
        let (received, _) = net_series(i, a.id);
        let line = if !a.connected {
            t(lang, k::TASKS_PERF_NOT_CONNECTED).into_owned()
        } else {
            match received.last() {
                Some(v) => format!("\u{2193} {}", mbit_text(nf, *v)),
                None => DASH.to_string(),
            }
        };
        items.push(ListItem {
            res: Res::Net(a.id),
            glyph: adapter_glyph(a.kind),
            name: a.name.clone(),
            line,
            values: if a.connected { received } else { Vec::new() },
            rate: true,
            idle: !a.connected,
        });
    }
    items
}

/// The age of a sample, "18 seconds ago", for `age` samples before the newest.
pub fn age_text(lang: UiLang, age: usize) -> String {
    match age {
        0 => t(lang, k::TASKS_PERF_NOW).into_owned(),
        1 => t(lang, k::TASKS_PERF_AGO_ONE).into_owned(),
        n => subst(&t(lang, k::TASKS_PERF_AGO), &[("s", &n.to_string())]),
    }
}

fn who_rows(i: &Inputs, res: Res) -> Vec<WhoRow> {
    if matches!(res, Res::Net(_)) {
        return Vec::new();
    }
    let top = i.who.iter().map(|w| w.value).fold(0.0, f64::max);
    i.who
        .iter()
        .take(WHO_ROWS)
        .map(|w| {
            let text = match res {
                Res::Cpu => {
                    let mut c = fmt::Cell::EMPTY;
                    fmt::percent(w.value as f32, i.nf, &mut c);
                    let n = if c.is_empty() { "0".to_string() } else { c.text().to_string() };
                    subst(&t(i.lang, k::TASKS_PERF_PCT), &[("n", &n)])
                }
                Res::Disk(_) => rate_text(w.value, i.nf),
                _ => bytes_text(i.nf, w.value.max(0.0) as u64),
            };
            let frac = if top > 0.0 { (w.value / top).clamp(0.0, 1.0) as f32 } else { 0.0 };
            WhoRow { pid: w.pid, identity: w.identity, name: w.name.clone(), text, frac }
        })
        .collect()
}

fn cores_of(i: &Inputs) -> Option<Cores> {
    let rings = i.hist.cores();
    if rings.is_empty() {
        return None;
    }
    let lang = i.lang;
    let busiest = rings
        .iter()
        .enumerate()
        .filter_map(|(n, r)| r.get(0).map(|v| (n, v)))
        .max_by(|a, b| a.1.total_cmp(&b.1).then(b.0.cmp(&a.0)))
        .map_or_else(String::new, |(n, v)| {
            subst(&t(lang, k::TASKS_PERF_CORES_BUSIEST), &[("n", &n.to_string()), ("pct", &pct_text(v))])
        });
    let cells = rings
        .iter()
        .take(MAX_CORES)
        .enumerate()
        .map(|(n, r)| {
            let now = r.get(0).unwrap_or(0.0);
            CoreCell {
                label: format!("P{n}"),
                value: percent_label(lang, now),
                values: values_of(r),
                name: subst(&t(lang, k::TASKS_PERF_CORE_NAME), &[("n", &n.to_string()), ("pct", &pct_text(now))]),
            }
        })
        .collect();
    let more = (rings.len() > MAX_CORES)
        .then(|| subst(&t(lang, k::TASKS_PERF_CORES_MORE), &[("n", &(rings.len() - MAX_CORES).to_string())]));
    Some(Cores { title: t(lang, k::TASKS_PERF_CORES_TITLE).into_owned(), busiest, cells, more })
}

/// The page of `res`.
pub fn page(i: &Inputs, res: Res) -> Page {
    match res {
        Res::Cpu => cpu_page(i),
        Res::Memory => memory_page(i),
        Res::Disk(n) => disk_page(i, n),
        Res::Net(id) => net_page(i, id),
    }
}

/// What a screen reader says of the chart: its name, then "34 %, peak 61 % over the last 60 seconds".
fn chart_name(i: &Inputs, title: &str, values: &[f32]) -> (String, String) {
    let value = values.last().map_or_else(|| DASH.to_string(), |v| percent_label(i.lang, *v));
    let said = subst(
        &t(i.lang, k::TASKS_PERF_A11Y_CHART),
        &[("value", &value), ("max", &percent_label(i.lang, peak(values)))],
    );
    (title.to_string(), said)
}

/// What a screen reader says of a network chart: "12,4 Mbit/s, peak 20 Mbit/s over the last 60 seconds".
fn net_chart_name(i: &Inputs, title: &str, received: &[f32]) -> (String, String) {
    let value = received.last().map_or_else(|| DASH.to_string(), |v| mbit_text(i.nf, *v));
    let said =
        subst(&t(i.lang, k::TASKS_PERF_A11Y_CHART), &[("value", &value), ("max", &mbit_text(i.nf, peak(received)))]);
    (title.to_string(), said)
}

fn cpu_page(i: &Inputs) -> Page {
    let (lang, nf) = (i.lang, i.nf);
    let chart = values_of(i.hist.cpu());
    let now = newest(i.hist.cpu());
    let facts = i.facts.as_ref();
    let (name, value) = chart_name(i, &Res::Cpu.name(lang), &chart);
    let dash = || DASH.to_string();
    let base = i.reading.and_then(|r| r.speed).map(|s| format!("{} GHz", ghz_text(s.base_mhz as f32, nf)));
    let topo = facts.and_then(|f| f.topology);
    let stats = vec![
        stat(
            t(lang, k::TASKS_PERF_STAT_SPEED).into_owned(),
            i.hist.speed().get(0).map_or_else(dash, |m| format!("{} GHz", ghz_text(m, nf))),
        ),
        stat(t(lang, k::TASKS_PERF_STAT_PROCESSES).into_owned(), count_text(nf, i.counts.processes as u64)),
        stat(t(lang, k::TASKS_PERF_STAT_THREADS).into_owned(), count_text(nf, i.counts.threads)),
        stat(t(lang, k::TASKS_PERF_STAT_HANDLES).into_owned(), count_text(nf, i.counts.handles)),
        stat(
            t(lang, k::TASKS_PERF_STAT_UPTIME).into_owned(),
            i.reading.map_or_else(dash, |r| uptime_text(lang, r.uptime_ms)),
        ),
    ];
    let cores_and = |tp: &oled_sysmon::cpuinfo::Topology| {
        subst(
            &t(lang, k::TASKS_PERF_CORES_AND),
            &[("cores", &tp.cores.to_string()), ("logical", &tp.logical.to_string())],
        )
    };
    let fact_rows = vec![
        stat(t(lang, k::TASKS_PERF_FACT_BASE_SPEED).into_owned(), base.unwrap_or_else(dash)),
        stat(t(lang, k::TASKS_PERF_FACT_CORES).into_owned(), topo.as_ref().map_or_else(dash, cores_and)),
        stat(t(lang, k::TASKS_PERF_FACT_SOCKETS).into_owned(), topo.map_or_else(dash, |tp| tp.sockets.to_string())),
        stat(
            t(lang, k::TASKS_PERF_FACT_VIRTUALIZATION).into_owned(),
            facts.map_or_else(dash, |f| {
                t(lang, if f.virtualization { k::TASKS_PERF_VIRT_ON } else { k::TASKS_PERF_VIRT_OFF }).into_owned()
            }),
        ),
        stat(
            t(lang, k::TASKS_PERF_FACT_CACHE).into_owned(),
            topo.map_or_else(dash, |tp| cache_text(nf, tp.l1_bytes, tp.l2_bytes, tp.l3_bytes)),
        ),
    ];
    Page {
        res: Res::Cpu,
        glyph: Glyph::ResCpu,
        title: Res::Cpu.name(lang),
        spec: cpu_spec(lang, facts, i.hist.cores().len()),
        hero: now.map_or_else(dash, pct_text),
        hero_label: format!("% {}", t(lang, k::TASKS_PERF_HERO_CPU)),
        stats,
        chart_title: t(lang, k::TASKS_PERF_CHART_CPU).into_owned(),
        chart,
        chart2: None,
        chart_name: name,
        chart_value: value,
        threshold: None,
        cores: cores_of(i),
        who_note: None,
        who_title: t(lang, k::TASKS_PERF_WHO_CPU).into_owned(),
        who: who_rows(i, Res::Cpu),
        facts_title: t(lang, k::TASKS_PERF_FACTS_CPU).into_owned(),
        facts: fact_rows,
    }
}

fn memory_page(i: &Inputs) -> Page {
    let (lang, nf) = (i.lang, i.nf);
    let chart = values_of(i.hist.mem());
    let now = newest(i.hist.mem());
    let (name, value) = chart_name(i, &Res::Memory.name(lang), &chart);
    let dash = || DASH.to_string();
    let m = i.mem.filter(|m| m.total_phys > 0);
    let stats = vec![
        stat(
            t(lang, k::TASKS_PERF_STAT_IN_USE).into_owned(),
            m.map_or_else(dash, |m| bytes_text(nf, m.total_phys.saturating_sub(m.avail_phys))),
        ),
        stat(t(lang, k::TASKS_PERF_STAT_AVAILABLE).into_owned(), m.map_or_else(dash, |m| bytes_text(nf, m.avail_phys))),
        stat(
            t(lang, k::TASKS_PERF_STAT_COMMITTED).into_owned(),
            i.mem
                .filter(|m| m.commit_limit > 0)
                .map_or_else(dash, |m| memory_text(lang, nf, m.commit_total, m.commit_limit)),
        ),
    ];
    let facts = vec![
        stat(t(lang, k::TASKS_PERF_FACT_TOTAL).into_owned(), m.map_or_else(dash, |m| bytes_text(nf, m.total_phys))),
        stat(
            t(lang, k::TASKS_PERF_FACT_COMMIT_LIMIT).into_owned(),
            i.mem.filter(|m| m.commit_limit > 0).map_or_else(dash, |m| bytes_text(nf, m.commit_limit)),
        ),
    ];
    Page {
        res: Res::Memory,
        glyph: Glyph::ResMemory,
        title: Res::Memory.name(lang),
        spec: m.map_or_else(String::new, |m| {
            subst(&t(lang, k::TASKS_PERF_SPEC_MEMORY), &[("total", &bytes_text(nf, m.total_phys))])
        }),
        hero: now.map_or_else(dash, pct_text),
        hero_label: format!("% {}", t(lang, k::TASKS_PERF_HERO_MEMORY)),
        stats,
        chart_title: t(lang, k::TASKS_PERF_CHART_MEMORY).into_owned(),
        chart,
        chart2: None,
        chart_name: name,
        chart_value: value,
        threshold: Some(MEMORY_THRESHOLD),
        cores: None,
        who_note: None,
        who_title: t(lang, k::TASKS_PERF_WHO_MEMORY).into_owned(),
        who: who_rows(i, Res::Memory),
        facts_title: t(lang, k::TASKS_PERF_FACTS_MEMORY).into_owned(),
        facts,
    }
}

fn disk_page(i: &Inputs, n: u32) -> Page {
    let (lang, nf) = (i.lang, i.nf);
    let disk = i.disks.and_then(|r| r.disks.iter().find(|d| d.number == n));
    let series = i.hist.disk(n);
    let chart = series.map_or_else(Vec::new, |s| values_of(&s.active));
    let now = series.and_then(|s| newest(&s.active));
    let title = disk_title(lang, n, disk);
    let (name, value) = chart_name(i, &title, &chart);
    let dash = || DASH.to_string();
    let rates = disk.and_then(|d| d.rates);
    let kind = disk.and_then(|d| kind_word(lang, d.kind));
    let capacity = disk.and_then(|d| d.capacity_bytes).map(|b| bytes_text(nf, b));
    let model = disk.and_then(|d| d.model.clone()).filter(|m| !m.is_empty());
    let volumes = disk.map(|d| d.volumes.iter().map(|c| format!("{c}:")).collect::<Vec<_>>().join(", "));
    let spec =
        [kind.clone(), capacity.clone(), model.clone()].into_iter().flatten().collect::<Vec<_>>().join(" \u{b7} ");
    let stats = vec![
        stat(
            t(lang, k::TASKS_PERF_STAT_READ).into_owned(),
            rates.map_or_else(dash, |r| rate_text(r.read_bytes_per_s, nf)),
        ),
        stat(
            t(lang, k::TASKS_PERF_STAT_WRITE).into_owned(),
            rates.map_or_else(dash, |r| rate_text(r.write_bytes_per_s, nf)),
        ),
        stat(t(lang, k::TASKS_PERF_STAT_TYPE).into_owned(), kind.clone().unwrap_or_else(dash)),
        stat(t(lang, k::TASKS_PERF_STAT_CAPACITY).into_owned(), capacity.clone().unwrap_or_else(dash)),
    ];
    let facts = vec![
        stat(t(lang, k::TASKS_PERF_FACT_VOLUMES).into_owned(), volumes.filter(|v| !v.is_empty()).unwrap_or_else(dash)),
        stat(t(lang, k::TASKS_PERF_FACT_TYPE).into_owned(), kind.unwrap_or_else(dash)),
        stat(t(lang, k::TASKS_PERF_FACT_CAPACITY).into_owned(), capacity.unwrap_or_else(dash)),
        stat(t(lang, k::TASKS_PERF_FACT_MODEL).into_owned(), model.unwrap_or_else(dash)),
    ];
    Page {
        res: Res::Disk(n),
        glyph: Glyph::ResDisk,
        title,
        spec,
        hero: now.map_or_else(dash, pct_text),
        hero_label: format!("% {}", t(lang, k::TASKS_PERF_HERO_DISK)),
        stats,
        chart_title: t(lang, k::TASKS_PERF_CHART_DISK).into_owned(),
        chart,
        chart2: None,
        chart_name: name,
        chart_value: value,
        threshold: None,
        cores: None,
        who_title: t(lang, k::TASKS_PERF_WHO_DISK).into_owned(),
        who_note: Some(t(lang, k::TASKS_PERF_WHO_DISK_NOTE).into_owned()),
        who: who_rows(i, Res::Disk(n)),
        facts_title: t(lang, k::TASKS_PERF_FACTS_DISK).into_owned(),
        facts,
    }
}

/// The addresses of an adapter as the two fact values (IPv4, IPv6); the dash for none.
fn address_facts(a: Option<&Adapter>, addrs: Option<&AdapterAddresses>) -> (String, String) {
    let dash = || DASH.to_string();
    let Some(addrs) = addrs.filter(|_| a.is_some_and(|a| a.connected)) else { return (dash(), dash()) };
    let v4 = addrs.ipv4.iter().take(2).map(ToString::to_string).collect::<Vec<_>>().join(", ");
    let v6 = addrs.ipv6.first().map(ToString::to_string).unwrap_or_default();
    (if v4.is_empty() { dash() } else { v4 }, if v6.is_empty() { dash() } else { v6 })
}

fn net_page(i: &Inputs, id: u64) -> Page {
    let (lang, nf) = (i.lang, i.nf);
    let ad = i.nics.and_then(|r| r.adapters.iter().find(|a| a.id == id));
    let (received, sent) = net_series(i, id);
    let dash = || DASH.to_string();
    let title = ad.map_or_else(|| Res::Net(id).name(lang), |a| a.name.clone());
    let (name, value) = net_chart_name(i, &title, &received);
    let hero = ad.filter(|a| a.connected).and_then(|a| a.rates).map(|r| bits_text(r.received_bytes_per_s, nf));
    let sent_text = ad.filter(|a| a.connected).and_then(|a| a.rates).map(|r| rate_in(r.sent_bytes_per_s, nf));
    let link = ad
        .filter(|a| a.connected)
        .and_then(|a| a.link_rx_bits_per_s.or(a.link_tx_bits_per_s))
        .map(|bits| rate_in(bits as f64 / 8.0, nf));
    let kind = ad.map(|a| adapter_kind_text(lang, a.kind));
    let (v4, v6) = address_facts(ad, i.addrs);
    let stats = vec![
        stat(t(lang, k::TASKS_PERF_STAT_SENT).into_owned(), sent_text.unwrap_or_else(dash)),
        stat(t(lang, k::TASKS_PERF_STAT_LINK).into_owned(), link.unwrap_or_else(dash)),
        stat(t(lang, k::TASKS_PERF_STAT_TYPE).into_owned(), kind.clone().unwrap_or_else(dash)),
    ];
    let facts = vec![
        stat(t(lang, k::TASKS_PERF_FACT_ADAPTER_NAME).into_owned(), ad.map_or_else(dash, |a| a.name.clone())),
        stat(t(lang, k::TASKS_PERF_FACT_TYPE).into_owned(), kind.unwrap_or_else(dash)),
        stat(t(lang, k::TASKS_PERF_FACT_IPV4).into_owned(), v4),
        stat(t(lang, k::TASKS_PERF_FACT_IPV6).into_owned(), v6),
    ];
    let unit = hero.as_ref().map_or("Mbit/s", |h| h.1);
    Page {
        res: Res::Net(id),
        glyph: ad.map_or(Glyph::ResEthernet, |a| adapter_glyph(a.kind)),
        title,
        spec: ad.map_or_else(String::new, |a| a.description.clone()),
        hero: hero.map_or_else(dash, |h| h.0),
        hero_label: subst(&t(lang, k::TASKS_PERF_HERO_NET), &[("unit", unit)]),
        stats,
        chart_title: t(lang, k::TASKS_PERF_CHART_NET).into_owned(),
        chart: received,
        chart2: Some(sent),
        chart_name: name,
        chart_value: value,
        threshold: None,
        cores: None,
        who_title: String::new(),
        who_note: None,
        who: Vec::new(),
        facts_title: t(lang, k::TASKS_PERF_FACTS_NET).into_owned(),
        facts,
    }
}

/// What "Copy data" puts on the clipboard: the page's title and spec line, its figures, then its facts, one per line.
pub fn copy_text(p: &Page) -> String {
    let mut out = String::new();
    let mut line = |s: &str| {
        out.push_str(s);
        out.push_str("\r\n");
    };
    line(&p.title);
    if !p.spec.is_empty() {
        line(&p.spec);
    }
    line(&format!("{} {}", p.hero, p.hero_label));
    for s in &p.stats {
        line(&format!("{}: {}", s.label, s.value));
    }
    line("");
    line(&p.facts_title);
    for s in &p.facts {
        line(&format!("{}: {}", s.label, s.value));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::frame::Frame;
    use crate::engine::need::{Need, NeedSet};
    use oled_sysmon::cpu::CpuDelta;
    use oled_sysmon::cpuinfo::{CpuSpeed, Topology};
    use oled_sysmon::percore::CoreTimes;

    fn who(pid: u32, name: &str, value: f64) -> Who {
        Who { pid, identity: None, name: name.to_string(), value }
    }

    #[test]
    fn the_ranking_is_by_value_then_name_then_pid_and_keeps_four() {
        let all = vec![
            who(5, "e", 1.0),
            who(2, "b", 3.0),
            who(9, "a", 3.0),
            who(1, "c", 3.0),
            who(7, "a", 3.0),
            who(8, "z", 0.5),
        ];
        let top = rank(all, 4);
        let ids: Vec<u32> = top.iter().map(|w| w.pid).collect();
        assert_eq!(ids, vec![7, 9, 2, 1], "equal values by name, then pid; only four stay");
        assert!(rank(Vec::new(), 4).is_empty());
    }

    #[test]
    fn uptime_reads_days_and_clock() {
        assert_eq!(uptime_text(UiLang::IT, 274_375_000), "3 g 04:12:55");
        assert_eq!(uptime_text(UiLang::EN, 274_375_000), "3 d 04:12:55");
        assert_eq!(uptime_text(UiLang::EN, 3_725_000), "01:02:05", "under a day only the clock");
    }

    #[test]
    fn caches_read_in_megabytes_with_a_decimal_only_below_ten() {
        let kb = |n: u64| n * 1024;
        assert_eq!(cache_text(NumFmt::IT, kb(640), kb(10_240), kb(24_576)), "0,6 \u{b7} 10 \u{b7} 24 MB");
        assert_eq!(cache_text(NumFmt::EN, kb(1024), kb(2560), kb(0)), "1 \u{b7} 2.5 \u{b7} 0 MB");
    }

    fn pushed(frames: &[(f32, u8, &[f32])]) -> SysHistory {
        // Each frame: machine busy percent, memory load, the load of every processor (cumulative times are built).
        let mut h = SysHistory::default();
        let mut busy: Vec<u64> = Vec::new();
        for (i, (cpu, mem, cores)) in frames.iter().enumerate() {
            let mut f = Frame::default();
            f.sys.cpu = Some(CpuDelta { d_idle: (100.0 - cpu) as u64, d_total: 100 });
            f.sys.mem = Some(MemSample {
                load_pct: *mem,
                total_phys: 100,
                avail_phys: 100 - u64::from(*mem),
                ..Default::default()
            });
            busy.resize(cores.len(), 0);
            f.sys.cores = cores
                .iter()
                .enumerate()
                .map(|(j, load)| {
                    busy[j] += *load as u64;
                    CoreTimes {
                        idle: (i as u64 + 1) * 100 - busy[j],
                        kernel: (i as u64 + 1) * 100,
                        user: 0,
                        dpc: 0,
                        interrupt: 0,
                    }
                })
                .collect();
            f.need = NeedSet::EMPTY.with(Need::PerCore);
            h.push(&f, false);
        }
        h
    }

    fn inputs<'a>(hist: &'a SysHistory, who: &'a [Who], lang: UiLang) -> Inputs<'a> {
        Inputs {
            lang,
            nf: if lang.italian { NumFmt::IT } else { NumFmt::EN },
            hist,
            mem: Some(MemSample {
                load_pct: 58,
                total_phys: 34_145_000_000,
                avail_phys: 14_000_000_000,
                commit_total: 22_760_000_000,
                commit_limit: 39_300_000_000,
            }),
            reading: Some(CpuReading { speed: Some(CpuSpeed { current_mhz: 3420, base_mhz: 3000 }), uptime_ms: 5000 }),
            facts: Some(CpuFacts {
                arch: CpuArch::X64,
                topology: Some(Topology {
                    cores: 8,
                    logical: 16,
                    sockets: 1,
                    l1_bytes: 655_360,
                    l2_bytes: 10_485_760,
                    l3_bytes: 25_165_824,
                }),
                logical: 16,
                virtualization: true,
            }),
            counts: Counts { processes: 142, threads: 2318, handles: 71_204 },
            who,
            disks: None,
            nics: None,
            addrs: None,
        }
    }

    #[test]
    fn the_cpu_page_has_the_figures_and_facts_of_the_spec() {
        let hist = pushed(&[(10.0, 50, &[10.0, 20.0]), (34.0, 58, &[30.0, 92.0])]);
        let p = page(&inputs(&hist, &[], UiLang::IT), Res::Cpu);
        assert_eq!(p.spec, "Processore x86-64 \u{b7} 8 core, 16 processori logici");
        assert_eq!((p.hero.as_str(), p.hero_label.as_str()), ("34", "% utilizzo"));
        let stats: Vec<_> = p.stats.iter().map(|s| (s.label.as_str(), s.value.as_str())).collect();
        assert_eq!(
            stats,
            vec![
                ("Velocit\u{e0}", "\u{2014}"),
                ("Processi", "142"),
                ("Thread", "2.318"),
                ("Handle", "71.204"),
                ("Acceso da", "00:00:05"),
            ]
        );
        assert_eq!(p.threshold, None, "no threshold on the processor chart");
        assert_eq!(p.chart, vec![10.0, 34.0]);
        let c = p.cores.expect("the grid");
        assert_eq!(c.busiest, "Il pi\u{f9} carico: P1, 92 %");
        assert_eq!(c.cells[1].name, "Processore logico 1: 92 %");
    }

    #[test]
    fn the_memory_page_has_the_figures_and_the_threshold() {
        let hist = pushed(&[(10.0, 50, &[]), (34.0, 58, &[])]);
        let p = page(&inputs(&hist, &[], UiLang::EN), Res::Memory);
        assert_eq!(p.spec, "31.8 GB installed");
        assert_eq!(p.hero_label, "% in use");
        let stats: Vec<_> = p.stats.iter().map(|s| (s.label.as_str(), s.value.as_str())).collect();
        assert_eq!(stats, vec![("In use", "18.8 GB"), ("Available", "13.0 GB"), ("Committed", "21.2 of 36.6 GB")]);
        assert_eq!(p.threshold, Some(90.0), "memory past 90 % is drawn in attention");
        assert!(p.cores.is_none());
        let facts: Vec<_> = p.facts.iter().map(|s| (s.label.as_str(), s.value.as_str())).collect();
        assert_eq!(facts, vec![("Total", "31.8 GB"), ("Committed memory limit", "36.6 GB")]);
    }

    #[test]
    fn before_the_first_sample_the_figures_are_dashes() {
        let hist = SysHistory::default();
        let mut i = inputs(&hist, &[], UiLang::EN);
        i.mem = None;
        i.reading = None;
        i.facts = None;
        let p = page(&i, Res::Cpu);
        assert_eq!(p.hero, DASH);
        assert!(p.chart.is_empty() && p.cores.is_none());
        assert!(p.facts.iter().all(|f| f.value == DASH), "no facts are made up");
        let m = page(&i, Res::Memory);
        assert_eq!(m.spec, "", "no total, no spec line");
        let items = list_items(&i);
        assert_eq!(items.iter().map(|i| i.line.as_str()).collect::<Vec<_>>(), vec![DASH, DASH]);
    }

    #[test]
    fn a_stretch_of_equal_loads_is_busiest_at_the_lowest_processor() {
        let hist = pushed(&[(1.0, 1, &[50.0, 50.0]), (1.0, 1, &[50.0, 50.0])]);
        let c = page(&inputs(&hist, &[], UiLang::EN), Res::Cpu).cores.expect("cores");
        assert_eq!(c.busiest, "Busiest: P0, 50 %");
    }

    #[test]
    fn the_bars_count_against_the_highest_and_a_zero_value_still_reads() {
        let hist = SysHistory::default();
        let w = [who(1, "a", 20.0), who(2, "b", 10.0), who(3, "c", 0.0)];
        let p = page(&inputs(&hist, &w, UiLang::EN), Res::Cpu);
        let fr: Vec<f32> = p.who.iter().map(|r| r.frac).collect();
        assert_eq!(fr, vec![1.0, 0.5, 0.0]);
        assert_eq!(p.who[2].text, "0 %");
        let none = page(&inputs(&hist, &[who(1, "a", 0.0)], UiLang::EN), Res::Cpu);
        assert_eq!(none.who[0].frac, 0.0, "nothing busy: no bar, no division by zero");
    }

    fn disk(n: u32, kind: DiskKind, vols: &str, rates: Option<(f32, f64, f64)>) -> Disk {
        Disk {
            number: n,
            available: true,
            kind,
            model: Some("Contoso 980 2TB".to_string()),
            capacity_bytes: Some(1_999_000_000_000),
            removable: false,
            volumes: vols.chars().collect(),
            rates: rates.map(|(a, r, w)| oled_sysmon::disk::DiskRates {
                active_percent: a,
                read_bytes_per_s: r,
                write_bytes_per_s: w,
            }),
        }
    }

    fn adapter(id: u64, name: &str, kind: AdapterKind, connected: bool, rates: Option<(f64, f64)>) -> Adapter {
        Adapter {
            id,
            index: id as u32,
            name: name.to_string(),
            description: format!("{name} controller"),
            kind,
            physical: true,
            connected,
            link_tx_bits_per_s: connected.then_some(866_000_000),
            link_rx_bits_per_s: connected.then_some(866_000_000),
            rates: rates.map(|(r, s)| oled_sysmon::net::NetRates { received_bytes_per_s: r, sent_bytes_per_s: s }),
        }
    }

    /// A history that has seen these reports, one frame each.
    fn seen(reports: &[(DiskReport, NetReport)]) -> SysHistory {
        let mut h = SysHistory::default();
        for (d, n) in reports {
            let f = Frame {
                need: NeedSet::EMPTY.with(Need::Disks).with(Need::Nics),
                sys_extra: Some(std::sync::Arc::new(crate::engine::sysinfo::SysExtra {
                    seq: 1,
                    disks: Some(d.clone()),
                    nics: Some(n.clone()),
                    ..Default::default()
                })),
                ..Default::default()
            };
            h.push(&f, false);
        }
        h
    }

    fn machine() -> (DiskReport, NetReport) {
        (
            DiskReport {
                disks: vec![
                    disk(0, DiskKind::Ssd, "C", Some((12.0, 20_000_000.0, 5_000_000.0))),
                    disk(1, DiskKind::Hdd, "DE", Some((0.0, 0.0, 0.0))),
                    disk(2, DiskKind::Unknown, "", None),
                ],
            },
            NetReport {
                available: true,
                adapters: vec![
                    adapter(10, "Wi-Fi", AdapterKind::WiFi, true, Some((1_550_000.0, 137_500.0))),
                    adapter(11, "vEthernet", AdapterKind::Ethernet, true, Some((1000.0, 0.0))),
                    adapter(12, "Ethernet", AdapterKind::Ethernet, false, None),
                ],
            },
        )
    }

    fn with_machine<'a>(hist: &'a SysHistory, rep: &'a (DiskReport, NetReport), lang: UiLang) -> Inputs<'a> {
        let mut i = inputs(hist, &[], lang);
        i.disks = Some(&rep.0);
        i.nics = Some(&rep.1);
        i
    }

    #[test]
    fn disks_then_adapters_follow_cpu_and_memory_in_report_order() {
        let rep = machine();
        let hist = seen(std::slice::from_ref(&rep));
        let hist2 = seen(&[rep.clone(), rep.clone()]);
        let items = list_items(&with_machine(&hist2, &rep, UiLang::EN));
        let rows: Vec<_> = items.iter().map(|i| (i.name.as_str(), i.line.as_str())).collect();
        assert_eq!(
            rows,
            vec![
                ("CPU", DASH),
                ("Memory", DASH),
                ("Disk 0 (C:)", "SSD \u{b7} 12 %"),
                ("Disk 1 (D:, E:)", "HDD \u{b7} 0 %"),
                ("Disk 2", DASH),
                ("Wi-Fi", "\u{2193} 12.4 Mbit/s"),
                ("vEthernet", "\u{2193} 8.00 Kbit/s"),
                ("Ethernet", "Not connected"),
            ]
        );
        let res: Vec<Res> = items.iter().map(|i| i.res).collect();
        assert_eq!(res[2..], [Res::Disk(0), Res::Disk(1), Res::Disk(2), Res::Net(10), Res::Net(11), Res::Net(12)]);
        let eth = items.last().unwrap();
        assert!(eth.idle && eth.values.is_empty(), "no link: the line is dimmed and the small chart is a baseline");
        assert!(items[5].rate && !items[2].rate && !items[5].idle);
        assert_eq!(items[5].glyph, Glyph::ResWifi);
        assert_eq!(items[3].glyph, Glyph::ResDisk);
        let _ = hist;
    }

    #[test]
    fn until_the_system_thread_reports_only_cpu_and_memory_are_listed() {
        let hist = SysHistory::default();
        let none = list_items(&inputs(&hist, &[], UiLang::EN));
        assert_eq!(none.iter().map(|i| i.res).collect::<Vec<_>>(), vec![Res::Cpu, Res::Memory]);
        let rep = machine();
        let more = list_items(&with_machine(&hist, &rep, UiLang::EN));
        assert_eq!(more.len(), 8, "the rest are appended after the first two");
        assert_eq!(more[..2].iter().map(|i| i.res).collect::<Vec<_>>(), vec![Res::Cpu, Res::Memory]);
        assert!(more[2].values.is_empty(), "a first report has no samples yet");
    }

    #[test]
    fn a_network_chart_scales_to_1_2_or_5_times_a_power_of_ten_from_one_megabit() {
        use oled_ui::widgets::{ChartStyle, LineChart, LineScale, LineSeries};
        use oled_ui::{Ink, WidgetId};
        let scale_of = |bytes: &[f32]| {
            let v: Vec<f32> = bytes.iter().map(|b| mbit(*b)).collect();
            let mut c = LineChart::new(WidgetId(1), "".into(), ChartStyle::Main, LineScale::Rate { floor: RATE_FLOOR });
            c.set(&[LineSeries::new(&v, Ink::solid(1, 2, 3)).with_area()]);
            c.scale_max()
        };
        assert_eq!(scale_of(&[1_550_000.0, 300_000.0]), 20.0, "12.4 Mbit/s tops at 20");
        assert_eq!(scale_of(&[50_000.0]), 1.0, "0.4 Mbit/s keeps the floor of 1");
        assert_eq!(scale_of(&[]), 1.0);
        assert_eq!(scale_of(&[125_000.0]), 1.0, "exactly 1 Mbit/s stays 1");
        assert_eq!(scale_of(&[130_000.0]), 2.0);
        assert_eq!(scale_of(&[13_000_000.0]), 200.0, "104 Mbit/s tops at 200");
        assert_eq!(scale_of(&[125_000_000.0, 1_000.0]), 1000.0);
        assert_eq!(scale_of(&[130_000_000.0]), 2000.0);
        assert_eq!(rate_label(20.0), "20 Mbit/s");
        assert_eq!(rate_label(1000.0), "1 Gbit/s");
        assert_eq!(rate_label(2000.0), "2 Gbit/s");
    }

    #[test]
    fn the_disk_page_has_the_figures_and_facts_of_the_spec() {
        let rep = machine();
        let hist = seen(&[rep.clone(), rep.clone()]);
        let p = page(&with_machine(&hist, &rep, UiLang::EN), Res::Disk(0));
        assert_eq!(p.title, "Disk 0 (C:)");
        assert_eq!(p.spec, "SSD \u{b7} 1.82 TB \u{b7} Contoso 980 2TB");
        assert_eq!((p.hero.as_str(), p.hero_label.as_str()), ("12", "% active time"));
        let stats: Vec<_> = p.stats.iter().map(|s| (s.label.as_str(), s.value.as_str())).collect();
        assert_eq!(
            stats,
            vec![("Read", "19.1 MB/s"), ("Write", "4.77 MB/s"), ("Type", "SSD"), ("Capacity", "1.82 TB")]
        );
        assert_eq!(p.threshold, None);
        assert!(p.chart2.is_none());
        let facts: Vec<_> = p.facts.iter().map(|s| (s.label.as_str(), s.value.as_str())).collect();
        assert_eq!(
            facts,
            vec![("Volumes", "C:"), ("Type", "SSD"), ("Capacity", "1.82 TB"), ("Model", "Contoso 980 2TB")]
        );
        assert_eq!(p.who_note.as_deref(), Some("Process I/O across all disks"));
        let two = page(&with_machine(&hist, &rep, UiLang::EN), Res::Disk(1));
        assert_eq!(two.title, "Disk 1 (D:, E:)");
        let none = page(&with_machine(&hist, &rep, UiLang::IT), Res::Disk(2));
        assert_eq!(none.hero, DASH, "no rates yet: no figure");
        assert_eq!(none.stats[0].value, DASH);
        assert_eq!(none.facts[0].value, DASH, "a disk with no volume has no volumes line");
        assert_eq!(none.title, "Disco 2");
    }

    #[test]
    fn the_adapter_page_has_two_series_the_link_and_only_facts_below() {
        let rep = machine();
        let hist = seen(&[rep.clone(), rep.clone()]);
        let addrs = AdapterAddresses::from_ips([
            "192.0.2.24".parse().unwrap(),
            "2001:db8::24".parse().unwrap(),
            "fe80::24".parse().unwrap(),
        ]);
        let mut i = with_machine(&hist, &rep, UiLang::IT);
        i.addrs = Some(&addrs);
        let p = page(&i, Res::Net(10));
        assert_eq!(p.title, "Wi-Fi");
        assert_eq!(p.spec, "Wi-Fi controller");
        assert_eq!((p.hero.as_str(), p.hero_label.as_str()), ("12,4", "Mbit/s ricevuti"));
        let stats: Vec<_> = p.stats.iter().map(|s| (s.label.as_str(), s.value.as_str())).collect();
        assert_eq!(
            stats,
            vec![("Inviati", "1,10 Mbit/s"), ("Velocit\u{e0} del collegamento", "866 Mbit/s"), ("Tipo", "Wi-Fi")]
        );
        assert_eq!(p.chart.len(), 2);
        assert_eq!(p.chart2.as_ref().map(Vec::len), Some(2), "received and sent");
        assert!(p.who_title.is_empty() && p.who.is_empty(), "no per-process list");
        let facts: Vec<_> = p.facts.iter().map(|s| (s.label.as_str(), s.value.as_str())).collect();
        assert_eq!(
            facts,
            vec![
                ("Nome dell'adattatore", "Wi-Fi"),
                ("Tipo", "Wi-Fi"),
                ("Indirizzo IPv4", "192.0.2.24"),
                ("Indirizzo IPv6", "2001:db8::24"),
            ],
            "the global address comes before the link-local one"
        );
        // Not connected: no figures, no addresses, whatever was read.
        let mut off = with_machine(&hist, &rep, UiLang::EN);
        off.addrs = Some(&addrs);
        let q = page(&off, Res::Net(12));
        assert_eq!(q.hero, DASH);
        assert_eq!(q.stats[0].value, DASH);
        assert_eq!((q.facts[2].value.as_str(), q.facts[3].value.as_str()), (DASH, DASH));
    }

    #[test]
    fn the_copy_says_what_the_page_shows_for_a_disk_and_an_adapter() {
        let rep = machine();
        let hist = seen(&[rep.clone(), rep.clone()]);
        let addrs = AdapterAddresses::from_ips(["192.0.2.24".parse().unwrap()]);
        let mut i = with_machine(&hist, &rep, UiLang::EN);
        i.addrs = Some(&addrs);
        let disk_text = copy_text(&page(&i, Res::Disk(0)));
        let lines: Vec<&str> = disk_text.split("\r\n").collect();
        assert_eq!(
            &lines[..8],
            [
                "Disk 0 (C:)",
                "SSD \u{b7} 1.82 TB \u{b7} Contoso 980 2TB",
                "12 % active time",
                "Read: 19.1 MB/s",
                "Write: 4.77 MB/s",
                "Type: SSD",
                "Capacity: 1.82 TB",
                ""
            ]
        );
        assert!(lines.contains(&"Volumes: C:") && lines.contains(&"Model: Contoso 980 2TB"), "{lines:?}");
        let net_text = copy_text(&page(&i, Res::Net(10)));
        let lines: Vec<&str> = net_text.split("\r\n").collect();
        assert_eq!(&lines[..3], ["Wi-Fi", "Wi-Fi controller", "12.4 Mbit/s received"]);
        assert!(lines.contains(&"Sent: 1.10 Mbit/s") && lines.contains(&"IPv4 address: 192.0.2.24"), "{lines:?}");
        assert!(lines.contains(&"IPv6 address: \u{2014}"), "{lines:?}");
    }

    #[test]
    fn no_address_reaches_a_log_line() {
        // The kit's value never prints an address, and the page's files never call the logger or print.
        let addrs = AdapterAddresses::from_ips(["192.0.2.24".parse().unwrap(), "2001:db8::24".parse().unwrap()]);
        let shown = format!("{addrs:?}");
        assert!(!shown.contains("192") && !shown.contains("2001") && !shown.contains("db8"), "{shown}");
        let sources =
            [include_str!("mod.rs"), include_str!("layout.rs"), include_str!("paint.rs"), include_str!("data.rs")];
        let needles =
            [["logger", "::"].concat(), ["print", "ln!"].concat(), ["eprint", "ln!"].concat(), ["d", "bg!("].concat()];
        for (n, src) in sources.iter().enumerate() {
            let body = src.split("#[cfg(test)]").next().unwrap_or(src);
            for needle in &needles {
                assert!(!body.contains(needle.as_str()), "file {n} uses {needle}");
            }
        }
    }

    #[test]
    fn the_copy_is_the_title_the_spec_the_figures_then_the_facts() {
        let hist = pushed(&[(34.0, 58, &[])]);
        let text = copy_text(&page(&inputs(&hist, &[], UiLang::EN), Res::Memory));
        let lines: Vec<&str> = text.split("\r\n").collect();
        assert_eq!(&lines[..4], ["Memory", "31.8 GB installed", "58 % in use", "In use: 18.8 GB"]);
        assert!(lines.contains(&"Total: 31.8 GB") && lines.last() == Some(&""), "{lines:?}");
    }
}
