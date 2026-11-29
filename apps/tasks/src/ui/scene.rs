//! Scenes: apps/tasks/scenes/*.json (fixture frames and names) loaded by the Harness tests from disk and embedded in
//! the preview build; they enter the screen only through InjectFrame and Deps::inert. Filled by TA-T1a (T1.6).

use std::collections::BTreeMap;
use std::sync::Arc;

use oled_sysmon::cpu::CpuDelta;
use oled_sysmon::cpuinfo::{CpuArch, CpuFacts, CpuReading, CpuSpeed, Topology};
use oled_sysmon::disk::{Disk, DiskKind, DiskRates, DiskReport};
use oled_sysmon::mem::MemSample;
use oled_sysmon::net::{Adapter, AdapterKind, NetRates, NetReport};
use oled_sysmon::percore::CoreTimes;
use oled_sysmon::{ProcKey, ProcRow, ProcTable, SysmonError};
use oled_ui::gfx::image::IconBitmap;
use oled_ui::harness::Harness;
use oled_ui::{Lang, PointL, SizeL, Tokens, UiLang};
use serde::Deserialize;

use super::grouped::HostEnv;
use super::screen::{InjectFrame, TasksScreen};
use crate::app::args::PreviewLang;
use crate::app::dock::RecordingDock;
use crate::app::exec::tune::{Class, PriorityClass, Throttle};
use crate::app::exec::Executor;
use crate::app::launch::Launcher;
use crate::app::options::ColumnPref;
use crate::app::procinfo::{Facts, Known};
use crate::app::resolver::{on_done, Answer, ResolverDone};
use crate::app::Deps;
use crate::engine::frame::{Frame, ServiceEntry, ServiceMap, WindowFact};
use crate::engine::need::{Need, NeedSet};
use crate::engine::sysinfo::SysExtra;
use crate::model::classify::{ImagePath, PathMap};
use crate::model::group::{ExeId, IdentityId};
use crate::model::view::{ColumnId, Section, ViewMode};

/// A scene file may not be larger than this.
pub const FILE_CAP: usize = 256 * 1024;
/// The sampler's period the scene's ticks stand for.
const TICK_MS: u32 = 1000;

/// The page a scene opens on.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ScenePage {
    #[default]
    Processes,
    Details,
    Performance,
}

/// The resource the Performance page shows.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SceneRes {
    #[default]
    Cpu,
    Memory,
    /// The disk whose number is `resource_id`.
    Disk,
    /// The adapter whose id is `resource_id`.
    Network,
}

/// What the process-facts reader has told of one process of a scene. A process with no entry has not been answered
/// yet; one marked unavailable is a refusal of Windows.
#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SceneFact {
    pub pid: u32,
    #[serde(default)]
    pub user: Option<String>,
    #[serde(default)]
    pub command_line: Option<String>,
    /// "high", "above", "normal", "below", "low" or "realtime".
    #[serde(default)]
    pub class: Option<String>,
    #[serde(default)]
    pub efficiency: Option<bool>,
    #[serde(default)]
    pub unavailable: bool,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SceneMode {
    #[default]
    List,
    Grouped,
    Tree,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum SceneCol {
    Name,
    Cpu,
    Memory,
    Io,
    Pid,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SceneSort {
    pub col: SceneCol,
    pub desc: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SceneMachine {
    pub logical_cpus: u32,
    pub total_phys: u64,
    pub mem_load: u8,
    #[serde(default)]
    pub commit_pct: u8,
    pub cpu_pct: f32,
    #[serde(default)]
    pub dpc_irq_pct: f32,
    /// The committed memory and its limit, bytes; the limit 0 keeps the percent above.
    #[serde(default)]
    pub commit_total: u64,
    #[serde(default)]
    pub commit_limit: u64,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SceneProc {
    pub pid: u32,
    pub created: u64,
    #[serde(default)]
    pub parent: u32,
    #[serde(default = "one")]
    pub session: u32,
    pub image: String,
    #[serde(default)]
    pub path: Option<String>,
    /// Whole-processor percent per tick; the last value repeats.
    #[serde(default)]
    pub cpu: Vec<f32>,
    pub ws_private: u64,
    /// Bytes per second per tick; the last value repeats.
    #[serde(default)]
    pub io: Vec<f32>,
    #[serde(default)]
    pub threads: u32,
    #[serde(default)]
    pub handles: u32,
    /// The base priority the snapshot reports: 4 Low, 6 Below normal, 8 Normal, 10 Above normal, 13 High, 24 Realtime.
    #[serde(default = "normal_prio")]
    pub base_prio: i32,
}

fn normal_prio() -> i32 {
    8
}

fn one() -> u32 {
    1
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SceneWindow {
    pub pid: u32,
    pub identity: String,
    #[serde(default)]
    pub hung: bool,
}

/// One physical disk of a scene: its active time (percent) and its read plus write rate (MiB/s) per tick.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SceneDisk {
    pub number: u32,
    #[serde(default)]
    pub active: Vec<f32>,
    #[serde(default)]
    pub mbps: Vec<f32>,
    /// "ssd" or "hdd"; anything else is a disk that does not say.
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub model: Option<String>,
    /// The size in GiB; 0 is unknown.
    #[serde(default)]
    pub capacity_gib: u64,
    /// The drive letters of the disk's volumes, "CD".
    #[serde(default)]
    pub volumes: String,
}

/// One network adapter of a scene: its received and sent rates (Mbit/s) per tick.
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SceneAdapter {
    pub id: u64,
    pub name: String,
    #[serde(default = "yes")]
    pub connected: bool,
    #[serde(default)]
    pub wifi: bool,
    #[serde(default)]
    pub rx_mbit: Vec<f32>,
    #[serde(default)]
    pub tx_mbit: Vec<f32>,
    /// The adapter's description; the name when empty.
    #[serde(default)]
    pub description: String,
    /// The link speed, Mbit/s; 0 is unknown.
    #[serde(default)]
    pub link_mbit: u64,
    /// The addresses its page shows (the scene never reads the machine's).
    #[serde(default)]
    pub ipv4: Vec<String>,
    #[serde(default)]
    pub ipv6: Vec<String>,
}

/// What does not change on the processor of a scene (the system thread reads it once).
#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SceneCpuFacts {
    /// "x64", "arm64" or "x86".
    #[serde(default = "x64")]
    pub arch: String,
    pub cores: u32,
    pub logical: u32,
    #[serde(default = "one")]
    pub sockets: u32,
    pub base_mhz: u32,
    #[serde(default)]
    pub l1_kb: u64,
    #[serde(default)]
    pub l2_kb: u64,
    #[serde(default)]
    pub l3_kb: u64,
    #[serde(default = "yes")]
    pub virtualization: bool,
    /// The time since the system started, seconds, at the first read.
    #[serde(default)]
    pub uptime_s: u64,
}

fn x64() -> String {
    "x64".to_string()
}

/// What the system thread reports in a scene, tick by tick (the last value repeats): the machine's CPU share and
/// memory load, the clock, the disks and the adapters.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SceneSys {
    #[serde(default)]
    pub cpu: Vec<f32>,
    #[serde(default)]
    pub mem: Vec<u8>,
    #[serde(default)]
    pub speed_mhz: Vec<u32>,
    #[serde(default)]
    pub disks: Vec<SceneDisk>,
    #[serde(default)]
    pub adapters: Vec<SceneAdapter>,
    /// The load of each logical processor (percent) per tick; empty: no per-processor times.
    #[serde(default)]
    pub cores: Vec<Vec<f32>>,
    #[serde(default)]
    pub facts: Option<SceneCpuFacts>,
}

/// A service a process hosts (the names of the service list).
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SceneService {
    pub pid: u32,
    pub name: String,
    pub display: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Scene {
    pub size: [i32; 2],
    #[serde(default)]
    pub mode: SceneMode,
    /// The page that shows once the frames are in.
    #[serde(default)]
    pub page: ScenePage,
    /// What the process-facts reader has told, once the frames are in.
    #[serde(default)]
    pub facts: Vec<SceneFact>,
    /// The Details page's columns as tasks.json holds them; empty: the page's own.
    #[serde(default)]
    pub details_columns: Vec<ColumnPref>,
    #[serde(default)]
    pub sort: Option<SceneSort>,
    pub machine: SceneMachine,
    pub procs: Vec<SceneProc>,
    #[serde(default)]
    pub windows: Vec<SceneWindow>,
    #[serde(default)]
    pub services: Vec<SceneService>,
    /// Sections that start open or closed (by name: apps, background, windows); true is collapsed.
    #[serde(default)]
    pub collapsed: BTreeMap<String, bool>,
    #[serde(default)]
    pub names: BTreeMap<String, String>,
    /// The system thread's readings.
    #[serde(default)]
    pub sys: Option<SceneSys>,
    /// How long the hung windows have not responded, seconds: the scene's clock runs this long after its first frame.
    #[serde(default)]
    pub hung_s: u32,
    /// What Run new task was given before, newest first.
    #[serde(default)]
    pub run_history: Vec<String>,
    /// The strip's cells are click targets whether or not the page they open exists.
    #[serde(default)]
    pub cells_open: bool,
    /// The resource the Performance page opens on.
    #[serde(default)]
    pub resource: SceneRes,
    /// The number of the disk or the id of the adapter the page opens on.
    #[serde(default)]
    pub resource_id: u64,
    /// The read-out of the Performance chart stands on the sample this many seconds before the newest.
    #[serde(default)]
    pub readout: Option<u32>,
    /// The icons of programs by identity key: "#rrggbb" a made-up icon of that colour, "pending" none yet, "none" the
    /// program has none. A program not named here has none.
    #[serde(default)]
    pub icons: BTreeMap<String, String>,
    /// Frames after the first one: 0 is a single unprimed frame.
    #[serde(default)]
    pub ticks: u32,
    #[serde(default)]
    pub held: bool,
    /// A failed snapshot after the frames: the Win32 code.
    #[serde(default)]
    pub read_error: Option<u32>,
    #[serde(default)]
    pub input: Vec<String>,
    /// Whether a dock runs beside this Tasks (the Settings menu's accent colour item needs one).
    #[serde(default = "yes")]
    pub dock: bool,
}

fn yes() -> bool {
    true
}

impl Scene {
    /// Parses a scene's text; unknown fields and a text over FILE_CAP are refused.
    pub fn parse(text: &str) -> Result<Scene, String> {
        if text.len() > FILE_CAP {
            return Err(format!("scene is {} bytes, the cap is {FILE_CAP}", text.len()));
        }
        serde_json::from_str(text).map_err(|e| format!("scene: {e}"))
    }

    /// Reads a scene file.
    pub fn load(path: &std::path::Path) -> Result<Scene, String> {
        let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
        if meta.len() > FILE_CAP as u64 {
            return Err(format!("{}: larger than {FILE_CAP} bytes", path.display()));
        }
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Scene::parse(&text)
    }

    /// Ticks + 1 frames whose counters advance so the engine's rates come out as the scene says at dt 1000 ms, then the
    /// failed snapshot when the scene has one.
    pub fn frames(&self) -> Vec<Frame> {
        let at = |v: &[f32], j: u32| v.get(j as usize).or_else(|| v.last()).copied().unwrap_or(0.0);
        let cpus = self.machine.logical_cpus.max(1);
        let mut out = Vec::new();
        // The counters of every process, summed tick by tick.
        let mut counters = vec![(0.0f64, 0.0f64); self.procs.len()];
        for i in 0..=self.ticks {
            let mut procs = ProcTable::new();
            let mut paths = Vec::new();
            for (p, (cpu, io)) in self.procs.iter().zip(counters.iter_mut()) {
                if i > 0 {
                    *cpu += f64::from(at(&p.cpu, i - 1)) / 100.0 * f64::from(TICK_MS) * 10_000.0 * f64::from(cpus);
                    *io += f64::from(at(&p.io, i - 1)) * f64::from(TICK_MS) / 1000.0;
                }
                let (cpu, io) = (*cpu, *io);
                let utf16: Vec<u16> = p.image.encode_utf16().collect();
                let image = procs.names.intern(&utf16);
                let key = ProcKey { pid: p.pid, created: p.created };
                procs.push(ProcRow {
                    key,
                    parent_pid: p.parent,
                    session: p.session,
                    image,
                    cpu_100ns: cpu as u64,
                    ws: p.ws_private,
                    ws_peak: p.ws_private,
                    ws_private: p.ws_private,
                    private_bytes: p.ws_private,
                    io_read: io as u64,
                    threads: p.threads,
                    handles: p.handles,
                    base_prio: p.base_prio,
                    ..ProcRow::default()
                });
                paths.push((key, p.path.as_deref().map_or(ImagePath::Unknown, |s| ImagePath::Path(Arc::from(s)))));
            }
            procs.finish();
            paths.sort_by_key(|e| e.0);
            let m = &self.machine;
            let mut f = Frame {
                seq: u64::from(i) + 1,
                t_us: (u64::from(i) + 1) * u64::from(TICK_MS) * 1000,
                dt_ms: if i == 0 { 0 } else { TICK_MS },
                procs,
                paths: Arc::new(PathMap { entries: paths }),
                ..Frame::default()
            };
            f.sys.logical_cpus = cpus;
            // One core whose interrupt and driver time is the scene's share of its busy time, tick by tick.
            let busy = u64::from(i) * u64::from(TICK_MS) * 10_000;
            f.sys.cores = vec![CoreTimes {
                idle: 0,
                kernel: busy,
                user: 0,
                dpc: (busy as f64 * f64::from(m.dpc_irq_pct) / 100.0) as u64,
                interrupt: 0,
            }];
            let sys = self.sys.as_ref();
            // Each logical processor's times, when the scene gives their loads: 1 s of 100 ns units a tick.
            if let Some(loads) = sys.map(|s| &s.cores).filter(|c| !c.is_empty()) {
                const SECOND: u64 = 10_000_000;
                f.sys.cores = loads
                    .iter()
                    .map(|series| {
                        let idle: f64 = (1..=i).map(|t| (1.0 - f64::from(at(series, t)) / 100.0) * SECOND as f64).sum();
                        CoreTimes { idle: idle as u64, kernel: u64::from(i) * SECOND, user: 0, dpc: 0, interrupt: 0 }
                    })
                    .collect();
            }
            let cpu_pct = sys.filter(|s| !s.cpu.is_empty()).map_or(m.cpu_pct, |s| at(&s.cpu, i));
            let mem_load = sys
                .filter(|s| !s.mem.is_empty())
                .map_or(m.mem_load, |s| s.mem.get(i as usize).or(s.mem.last()).copied().unwrap_or(0));
            f.sys.cpu = Some(CpuDelta { d_idle: (1000.0 - cpu_pct * 10.0).max(0.0) as u64, d_total: 1000 });
            f.sys.mem = Some(MemSample {
                load_pct: mem_load,
                total_phys: m.total_phys,
                avail_phys: m.total_phys / 100 * u64::from(100 - mem_load.min(100)),
                commit_total: if m.commit_limit > 0 { m.commit_total } else { u64::from(m.commit_pct) },
                commit_limit: if m.commit_limit > 0 { m.commit_limit } else { 100 },
            });
            let mut services: Vec<ServiceEntry> = self
                .services
                .iter()
                .map(|s| ServiceEntry { pid: s.pid, name: s.name.as_str().into(), display: s.display.as_str().into() })
                .collect();
            services.sort_by(|a, b| (a.pid, &a.name).cmp(&(b.pid, &b.name)));
            if let Some(sys) = sys {
                f.sys_extra = Some(Arc::new(sys_extra(sys, i, m.logical_cpus)));
                f.need = NeedSet::EMPTY.with(Need::Disks).with(Need::Nics).with(Need::CpuFacts);
                if !sys.cores.is_empty() {
                    f.need = f.need.with(Need::PerCore);
                }
            }
            f.services = Arc::new(ServiceMap { entries: services });
            f.services_fresh = true;
            f.windows = self
                .windows
                .iter()
                .filter_map(|w| {
                    let row = self.procs.iter().find(|p| p.pid == w.pid)?;
                    Some(WindowFact {
                        owner: ProcKey { pid: row.pid, created: row.created },
                        hwnd: 0x1000 + w.pid as isize,
                        hung: w.hung,
                    })
                })
                .collect();
            out.push(f);
        }
        if let Some(code) = self.read_error {
            let t_us = (u64::from(self.ticks) + 2) * u64::from(TICK_MS) * 1000;
            out.push(Frame {
                seq: u64::from(self.ticks) + 2,
                t_us,
                dt_ms: TICK_MS,
                error: Some(SysmonError::Status(code as i32)),
                ..Frame::default()
            });
        }
        out
    }
}

/// What the system thread would report at tick `i` of a scene: no rates on the first read.
fn sys_extra(sys: &SceneSys, i: u32, logical: u32) -> SysExtra {
    const MIB: f64 = 1024.0 * 1024.0;
    let at = |v: &[f32]| v.get(i as usize).or_else(|| v.last()).copied().unwrap_or(0.0);
    let disks = sys
        .disks
        .iter()
        .map(|d| Disk {
            number: d.number,
            available: true,
            kind: match d.kind.as_str() {
                "ssd" => DiskKind::Ssd,
                "hdd" => DiskKind::Hdd,
                _ => DiskKind::Unknown,
            },
            model: d.model.clone(),
            capacity_bytes: (d.capacity_gib > 0).then_some(d.capacity_gib << 30),
            removable: false,
            volumes: d.volumes.chars().collect(),
            rates: (i > 0).then(|| DiskRates {
                active_percent: at(&d.active),
                read_bytes_per_s: f64::from(at(&d.mbps)) * MIB / 2.0,
                write_bytes_per_s: f64::from(at(&d.mbps)) * MIB / 2.0,
            }),
        })
        .collect();
    let adapters = sys
        .adapters
        .iter()
        .map(|a| Adapter {
            id: a.id,
            index: a.id as u32,
            name: a.name.clone(),
            description: if a.description.is_empty() { a.name.clone() } else { a.description.clone() },
            kind: if a.wifi { AdapterKind::WiFi } else { AdapterKind::Ethernet },
            physical: true,
            connected: a.connected,
            link_tx_bits_per_s: (a.link_mbit > 0).then(|| a.link_mbit * 1_000_000),
            link_rx_bits_per_s: (a.link_mbit > 0).then(|| a.link_mbit * 1_000_000),
            rates: (i > 0 && a.connected).then(|| NetRates {
                received_bytes_per_s: f64::from(at(&a.rx_mbit)) * 125_000.0,
                sent_bytes_per_s: f64::from(at(&a.tx_mbit)) * 125_000.0,
            }),
        })
        .collect();
    let mhz = sys.speed_mhz.get(i as usize).or_else(|| sys.speed_mhz.last()).copied();
    let base = sys.facts.as_ref().map_or(0, |f| f.base_mhz);
    let uptime_ms = sys.facts.as_ref().map_or(0, |f| (f.uptime_s + u64::from(i)) * 1000);
    let cpu_facts = sys.facts.as_ref().map(|f| CpuFacts {
        arch: match f.arch.as_str() {
            "arm64" => CpuArch::Arm64,
            "x86" => CpuArch::X86,
            _ => CpuArch::X64,
        },
        topology: Some(Topology {
            cores: f.cores,
            logical: f.logical,
            sockets: f.sockets,
            l1_bytes: f.l1_kb * 1024,
            l2_bytes: f.l2_kb * 1024,
            l3_bytes: f.l3_kb * 1024,
        }),
        logical: f.logical.max(logical),
        virtualization: f.virtualization,
    });
    SysExtra {
        seq: u64::from(i) + 1,
        disks: Some(DiskReport { disks }),
        nics: Some(NetReport { available: true, adapters }),
        cpu: Some(CpuReading {
            speed: mhz.map(|m| CpuSpeed { current_mhz: m, base_mhz: if base > 0 { base } else { m } }),
            uptime_ms,
        }),
        cpu_facts,
    }
}

impl From<SceneCol> for ColumnId {
    fn from(c: SceneCol) -> ColumnId {
        match c {
            SceneCol::Name => ColumnId::Name,
            SceneCol::Cpu => ColumnId::Cpu,
            SceneCol::Memory => ColumnId::Memory,
            SceneCol::Io => ColumnId::Io,
            SceneCol::Pid => ColumnId::Pid,
        }
    }
}

/// The scene in a headless window at `dpi` and `lang`: frames sent through InjectFrame over Deps::inert, then the
/// input replayed. The caller keeps its own handles on the recorders to read them.
pub fn open(
    scene: &Scene,
    lang: PreviewLang,
    dpi: u32,
    launcher: Arc<dyn Launcher>,
    exec: Arc<dyn Executor>,
) -> Result<Harness<TasksScreen>, String> {
    open_with(scene, lang, dpi, Tokens::oled(), launcher, exec)
}

/// open() in a given theme (the goldens' contrast and high-contrast cells).
pub fn open_with(
    scene: &Scene,
    lang: PreviewLang,
    dpi: u32,
    tokens: Tokens,
    launcher: Arc<dyn Launcher>,
    exec: Arc<dyn Executor>,
) -> Result<Harness<TasksScreen>, String> {
    let ui = UiLang { italian: lang == PreviewLang::It, pseudo: lang == PreviewLang::Pseudo };
    let deps = Deps::inert(ui, launcher, exec);
    if !scene.details_columns.is_empty() {
        let mut o = (*deps.options.get()).clone();
        o.details_columns.clone_from(&scene.details_columns);
        deps.options.set(o);
    }
    let size = SizeL { w: scene.size[0], h: scene.size[1] };
    if size.w < 200 || size.h < 200 || size.w > 4000 || size.h > 4000 {
        return Err(format!("scene size {}x{} is out of range", size.w, size.h));
    }
    let mut h = Harness::new(TasksScreen::new(deps), size, dpi, tokens)
        .lang(if lang == PreviewLang::It { Lang::It } else { Lang::En })
        .pseudo(lang == PreviewLang::Pseudo);
    let names: Vec<(String, String)> = scene.names.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    h.screen_mut().p.names.set_fixture_names(&names);
    // The windows' identities as the resolver would have answered them, and the programs' names by exe key.
    let mut answers = Vec::new();
    for w in &scene.windows {
        answers.push(Answer::Identity {
            hwnd: 0x1000 + w.pid as isize,
            pid: w.pid,
            key: w.identity.clone(),
            aumid: None,
        });
    }
    for p in &scene.procs {
        let Some(path) = p.path.as_deref() else { continue };
        if let Some(name) = scene.names.get(&oled_shellmodel::identity::key_from_exe_path(path)) {
            let exe = ExeId(h.screen().v.intern(&path.to_ascii_lowercase()));
            answers.push(Answer::Name { identity: None, exe_id: Some(exe), name: Some(name.clone()) });
        }
    }
    on_done(&mut h.screen_mut().p.names, ResolverDone(answers));
    // Nothing runs to answer an icon: a program not listed has none, the rest as the scene says.
    h.screen_mut().p.names.set_fixture_no_icons(true);
    for (key, how) in &scene.icons {
        let id = IdentityId(h.screen().v.intern(key));
        let book = &mut h.screen_mut().p.names;
        match how.as_str() {
            "pending" => book.set_fixture_pending(id),
            "none" => book.set_fixture_icon(id, None),
            hex => {
                let rgb = u32::from_str_radix(hex.trim_start_matches('#'), 16)
                    .map_err(|_| format!("scene: icon colour {hex:?} is not #rrggbb"))?;
                book.set_fixture_icon(id, Some(fake_icon(rgb)));
            }
        }
    }
    for (name, on) in &scene.collapsed {
        let section = match name.as_str() {
            "apps" => Section::Apps,
            "background" => Section::Background,
            "windows" => Section::Windows,
            other => return Err(format!("scene: unknown section {other:?}")),
        };
        h.screen_mut().deps.state.set_collapsed(section, *on);
    }
    // The shell is the scene's explorer; no process of the scene is this one; the scene's user is session 1.
    let shell_pid = scene.procs.iter().find(|p| p.image.eq_ignore_ascii_case("explorer.exe")).map(|p| p.pid);
    let env = HostEnv { shell_pid, own_pid: u32::MAX, session: 1 };
    h.screen_mut().p.grouped.set_env(env);
    // The actions' guard is built against the same environment, and the system is never probed for the scene's pids.
    h.screen_mut().p.actions.set_env(env);
    h.screen_mut().v.set_mode(match scene.mode {
        SceneMode::List => ViewMode::List,
        SceneMode::Grouped => ViewMode::Grouped,
        SceneMode::Tree => ViewMode::Tree,
    });
    // The More menu's cost line: the figures of a quiet process, so the picture is the same on every machine.
    h.screen_mut().v.set_fixture_cost(0.3, 38 << 20);
    h.screen_mut().set_dock(Arc::new(RecordingDock::new(scene.dock)));
    h.screen_mut().strip.set_cells_open_fixture(scene.cells_open);
    if let Some(s) = scene.sort {
        h.screen_mut().v.pin_sort(s.col.into(), s.desc);
    }
    // A window that has not responded for a while: the scene's clock runs that long after the first frame.
    let hung_s = if scene.windows.iter().any(|w| w.hung) { scene.hung_s } else { 0 };
    for (n, f) in scene.frames().into_iter().enumerate() {
        if n == 1 && hung_s > 0 {
            h.advance(hung_s * 1000);
        }
        h.send(Box::new(InjectFrame(f)));
    }
    // Run new task's history, oldest first so that the newest ends up first.
    for entry in scene.run_history.iter().rev() {
        h.screen().deps.state.push_run(entry);
    }
    if !scene.facts.is_empty() {
        set_facts(&mut h, scene)?;
    }
    if scene.page == ScenePage::Details {
        h.send(Box::new(super::screen::InjectCommand(crate::ui::commands::PAGE_DETAILS)));
    }
    if scene.page == ScenePage::Performance {
        h.screen_mut().perf.select(match scene.resource {
            SceneRes::Cpu => super::perf::data::Res::Cpu,
            SceneRes::Memory => super::perf::data::Res::Memory,
            SceneRes::Disk => super::perf::data::Res::Disk(scene.resource_id as u32),
            SceneRes::Network => super::perf::data::Res::Net(scene.resource_id),
        });
        if let (SceneRes::Network, Some(a)) =
            (scene.resource, scene.sys.as_ref().and_then(|s| s.adapters.iter().find(|a| a.id == scene.resource_id)))
        {
            let ips =
                a.ipv4.iter().chain(&a.ipv6).filter_map(|s| s.parse::<std::net::IpAddr>().ok()).collect::<Vec<_>>();
            h.screen_mut().perf.set_addresses(a.id, a.connected, oled_sysmon::net::AdapterAddresses::from_ips(ips));
        }
        h.send(Box::new(super::screen::InjectCommand(crate::ui::commands::PAGE_PERFORMANCE)));
        // The page is laid out once so its chart exists; the read-out stands where the scene says.
        h.render();
        if let Some(age) = scene.readout {
            h.screen_mut().perf.pin_readout(Some(age as usize));
        }
    }
    for line in &scene.input {
        replay(&mut h, line)?;
    }
    Ok(h)
}

/// The reader's answers of a scene, put in its book by hand (nothing runs to read them), then the rows are built again.
fn set_facts(h: &mut Harness<TasksScreen>, scene: &Scene) -> Result<(), String> {
    for f in &scene.facts {
        let p = scene
            .procs
            .iter()
            .find(|p| p.pid == f.pid)
            .ok_or_else(|| format!("scene: facts for no process {}", f.pid))?;
        let key = ProcKey { pid: p.pid, created: p.created };
        let class = match f.class.as_deref() {
            None => None,
            Some("high") => Some(Class::Level(PriorityClass::High)),
            Some("above") => Some(Class::Level(PriorityClass::AboveNormal)),
            Some("normal") => Some(Class::Level(PriorityClass::Normal)),
            Some("below") => Some(Class::Level(PriorityClass::BelowNormal)),
            Some("low") => Some(Class::Level(PriorityClass::Idle)),
            Some("realtime") => Some(Class::Realtime),
            Some(other) => return Err(format!("scene: unknown class {other:?}")),
        };
        let known = if f.unavailable {
            Known::NotAvailable
        } else {
            Known::Facts(Facts {
                user: f.user.as_deref().map(Arc::from),
                command_line: f.command_line.as_deref().map(Box::from),
                command_line_cut: false,
                class,
                throttle: f.efficiency.map(|on| if on { Throttle::On } else { Throttle::Off }),
            })
        };
        h.screen_mut().p.facts.set(key, Some(known));
    }
    h.send(Box::new(crate::app::procinfo::ProcInfoDone));
    Ok(())
}

/// A made-up 32 px icon: a rounded square of one colour with a lighter heart.
fn fake_icon(rgb: u32) -> IconBitmap {
    const N: u32 = 32;
    let mut b = IconBitmap::new(N, N);
    let lighter = |c: u32| (c + (255 - c) / 2) & 255;
    let (r, g, bl) = ((rgb >> 16) & 255, (rgb >> 8) & 255, rgb & 255);
    for y in 0..N {
        for x in 0..N {
            let (dx, dy) = (x as f32 + 0.5 - 16.0, y as f32 + 0.5 - 16.0);
            // A rounded square of half-size 14 and corner radius 6.
            let (qx, qy) = ((dx.abs() - 8.0).max(0.0), (dy.abs() - 8.0).max(0.0));
            if (qx * qx + qy * qy).sqrt() > 6.0 {
                continue;
            }
            let heart = dx.abs() < 5.0 && dy.abs() < 5.0;
            let (pr, pg, pb) = if heart { (lighter(r), lighter(g), lighter(bl)) } else { (r, g, bl) };
            b.pixels[(y * N + x) as usize] = 0xFF00_0000 | (pr << 16) | (pg << 8) | pb;
        }
    }
    b
}

fn point(s: &str) -> Result<PointL, String> {
    let (x, y) = s.split_once(',').ok_or_else(|| format!("input: {s:?} is not x,y"))?;
    let n = |v: &str| v.trim().parse::<i32>().map_err(|_| format!("input: {v:?} is not a number"));
    Ok(PointL { x: n(x)?, y: n(y)? })
}

/// One line of a scene's input.
fn replay(h: &mut Harness<TasksScreen>, line: &str) -> Result<(), String> {
    let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
    match verb {
        "hover" => {
            h.hover(point(rest)?);
        }
        "click" => {
            h.click(point(rest)?);
        }
        "double_click" => {
            h.double_click(point(rest)?);
        }
        "right_click" => {
            h.right_click(point(rest)?);
        }
        "wheel" => {
            let (at, n) = rest.rsplit_once(' ').ok_or_else(|| format!("input: {line:?}"))?;
            let n: f32 = n.parse().map_err(|_| format!("input: {line:?}"))?;
            h.wheel(point(at)?, n);
        }
        "key" => {
            if oled_ui::Chord::parse(rest).is_none() {
                return Err(format!("input: {rest:?} is not a chord"));
            }
            h.key(rest);
        }
        "type" => {
            h.type_text(rest);
        }
        "advance" => {
            h.advance(rest.trim().parse().map_err(|_| format!("input: {line:?}"))?);
        }
        // A routed Updated message that finds a newer file on disk (TS3), and a command as a menu item would send it.
        "updated" => {
            h.screen_mut().p.updated.set_fixture_newer();
            h.app_message(crate::app::updated::updated_message(), 0, 0);
        }
        "command" => {
            let id = match rest.trim() {
                "about" => crate::ui::commands::ABOUT,
                "restart" => crate::ui::commands::RESTART_TO_UPDATE,
                "strip_auto" => crate::ui::commands::STRIP_AUTO,
                "strip_line" => crate::ui::commands::STRIP_LINE,
                "strip_off" => crate::ui::commands::STRIP_OFF,
                "go_details" => crate::ui::commands::GO_DETAILS,
                "page_details" => crate::ui::commands::PAGE_DETAILS,
                "page_processes" => crate::ui::commands::PAGE_PROCESSES,
                "page_performance" => crate::ui::commands::PAGE_PERFORMANCE,
                "copy_data" => crate::ui::commands::COPY_PERF_DATA,
                "run_new" => crate::ui::commands::RUN_NEW,
                "columns" => crate::ui::commands::COLUMNS,
                other => return Err(format!("input: unknown command {other:?}")),
            };
            h.send(Box::new(super::screen::InjectCommand(id)));
        }
        "active" => {
            h.set_active(rest.trim() == "on");
        }
        // The keyboard focus walks to the Performance chart with Tab.
        "focus" if rest.trim() == "chart" => {
            let chart = h.screen().perf.chart_node();
            for _ in 0..24 {
                if h.focused() == Some(chart) {
                    break;
                }
                h.key("Tab");
            }
        }
        _ => return Err(format!("input: unknown verb {verb:?}")),
    }
    Ok(())
}
